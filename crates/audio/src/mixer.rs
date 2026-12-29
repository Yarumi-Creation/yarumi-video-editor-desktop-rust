use crate::denoise::{Cleaner, Noise, learn, listen_from};
use crate::fx::{Effects, TAIL_S};
use crate::stretch::{Pieces, stretch};
use crate::{BusMix, CompSettings, Compressor, Limiter, Plan, Segment, Sound, TrackEq};
use std::collections::HashMap;
use std::path::PathBuf;
use yarumi_core::TrackId;
use yarumi_media::AudioDecoder;

/// What the mix remembers from one block to the next. Cloned to render a block twice.
#[derive(Clone, Default)]
struct Memory {
    eqs: HashMap<TrackId, TrackEq>,
    fx: HashMap<TrackId, Effects>,
    /// Per track and bus.
    comps: HashMap<TrackId, Compressor>,
    limiter: Option<Limiter>,
    /// Of clips that keep their pitch, by track and start.
    pieces: HashMap<(TrackId, i64), Option<Pieces>>,
    /// Of clips whose noise is taken out, by track and start.
    cleaners: HashMap<(TrackId, i64), Cleaner>,
    /// Of the nested sequences, by track and start.
    nests: HashMap<(TrackId, i64), Memory>,
}

/// One decoder per segment, so split clips of the same file do not make a shared decoder seek back and forth on every
/// block.
#[derive(Default)]
struct Decoders {
    files: HashMap<(PathBuf, i64), AudioDecoder>,
    nests: HashMap<(TrackId, i64), Decoders>,
    /// The noise in a sound, listened to from a sample of it on.
    noises: Vec<(Sound, i64, Noise)>,
}

impl Decoders {
    /// Closes the files that `plan` does not read.
    fn keep(&mut self, plan: &Plan) {
        self.files.retain(|(p, s), _| {
            plan.segments
                .iter()
                .any(|g| g.start == *s && matches!(&g.sound, Sound::File(q) if p == q))
        });
        self.noises
            .retain(|(s, ..)| plan.segments.iter().any(|g| g.sound == *s));
        self.nests.retain(|key, d| {
            let nest = plan.segments.iter().find_map(|g| match &g.sound {
                Sound::Nest(inner) if (g.track, g.start) == *key => Some(inner),
                _ => None,
            });
            nest.map(|inner| d.keep(inner)).is_some()
        });
    }
}

struct Context<'a> {
    rate: u32,
    failed: &'a mut HashMap<PathBuf, String>,
    errors: Vec<String>,
}

/// Mixes a plan into interleaved stereo f32.
pub struct Mixer {
    rate: u32,
    plan: Plan,
    /// The plan until the last change, faded out over the next block.
    before: Option<Plan>,
    memory: Memory,
    decoders: Decoders,
    failed: HashMap<PathBuf, String>,
    /// Post-fader, post-pan peak per track (and post-fader per bus, keyed by bus id) over the last `render`.
    track_peaks: HashMap<TrackId, f32>,
    /// Timeline sample the next contiguous `render` starts at.
    next: Option<i64>,
}

impl Mixer {
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            plan: Vec::new().into(),
            before: None,
            memory: Memory::default(),
            decoders: Decoders::default(),
            failed: HashMap::new(),
            track_peaks: HashMap::new(),
            next: None,
        }
    }

    /// Changes what is played. When it is playing, the next block fades from the old mix to the new one, so that no
    /// change, whatever it is, makes a click.
    pub fn set_plan(&mut self, plan: impl Into<Plan>) {
        let old = std::mem::replace(&mut self.plan, plan.into());
        self.failed.clear();
        if self.before.is_none() && self.next.is_some() {
            self.before = Some(old);
        }
    }

    /// Fills `out` (interleaved stereo, `frames * 2` long) for timeline samples `[start, start + frames)`.
    /// Returns errors for files that could not be decoded (each reported once per plan).
    pub fn render(&mut self, start: i64, frames: usize, out: &mut [f32]) -> Vec<String> {
        let before = self.before.take();
        let changed = before.is_some();
        // After a seek what was remembered belongs to the old position, and there is nothing to fade from.
        let before = before.filter(|_| self.next == Some(start));
        if self.next != Some(start) {
            self.memory = Memory::default();
        }
        self.next = Some(start + frames as i64);
        let mut cx = Context {
            rate: self.rate,
            failed: &mut self.failed,
            errors: Vec::new(),
        };
        let mut old = before.map(|plan| {
            let (mut memory, mut old) = (self.memory.clone(), vec![0.0; out.len()]);
            mix(
                &plan,
                &mut memory,
                &mut self.decoders,
                &mut cx,
                start,
                frames,
                &mut old,
                &mut HashMap::new(),
            );
            old
        });
        self.track_peaks.clear();
        mix(
            &self.plan,
            &mut self.memory,
            &mut self.decoders,
            &mut cx,
            start,
            frames,
            out,
            &mut self.track_peaks,
        );
        if let Some(old) = &mut old {
            for (i, (o, was)) in out.iter_mut().zip(old).enumerate() {
                let w = (i / 2 + 1) as f32 / frames as f32;
                *o = *was + (*o - *was) * w;
            }
        }
        if changed {
            self.decoders.keep(&self.plan);
        }
        for s in out.iter_mut() {
            *s = s.clamp(-1.0, 1.0);
        }
        cx.errors
    }

    /// Peak per track over the last `render` (tracks with no audible clip in it are absent).
    pub fn track_peaks(&self) -> &HashMap<TrackId, f32> {
        &self.track_peaks
    }
}

/// Each track is mixed into its own buffer, run through its EQ and compressor, metered, then summed into its bus or the
/// master; each bus then runs its compressor and fader, is metered and summed; then the master fader and limiter.
#[allow(clippy::too_many_arguments)]
fn mix(
    plan: &Plan,
    memory: &mut Memory,
    decoders: &mut Decoders,
    cx: &mut Context,
    start: i64,
    frames: usize,
    out: &mut [f32],
    peaks: &mut HashMap<TrackId, f32>,
) {
    out.fill(0.0);
    // They hold a second of sound each.
    let still = |key: &(TrackId, i64)| {
        plan.segments
            .iter()
            .any(|s| (s.track, s.start) == *key && s.end > start)
    };
    memory.cleaners.retain(|key, _| still(key));
    let end = start + frames as i64;
    // Tracks heard in this block, each with a segment of it for the track's settings.
    let mut tracks: Vec<(&Segment, Vec<f32>)> = Vec::new();
    for seg in &plan.segments {
        let (from, to) = (start.max(seg.start), end.min(seg.end));
        if from >= to {
            continue;
        }
        let Some(samples) = read(seg, memory, decoders, cx, from, to) else {
            continue;
        };
        let k = tracks
            .iter()
            .position(|(s, _)| s.track == seg.track)
            .unwrap_or_else(|| {
                tracks.push((seg, vec![0.0; frames * 2]));
                tracks.len() - 1
            });
        let off = (from - start) as usize * 2;
        let [bl, br] = seg.balance;
        let dst = tracks[k].1[off..].as_chunks_mut::<2>().0;
        for (i, (o, s)) in dst.iter_mut().zip(samples.as_chunks::<2>().0).enumerate() {
            let g = seg.gain_at(from + i as i64);
            o[0] += s[0] * g * bl;
            o[1] += s[1] * g * br;
        }
    }
    // Echoes and reverb go on after the last clip.
    for seg in plan.segments.iter().filter(|s| s.fx.rings()) {
        let rings = seg.end <= start && start - seg.end < TAIL_S * cx.rate as i64;
        if rings && memory.fx.contains_key(&seg.track) && tracks.iter().all(|(s, _)| s.track != seg.track) {
            tracks.push((seg, vec![0.0; frames * 2]));
        }
    }
    let mut buses: Vec<(BusMix, Vec<f32>)> = Vec::new();
    let mut feed = |b: BusMix, buf: &[f32], gain: f32| {
        let k = buses.iter().position(|(x, _)| x.id == b.id).unwrap_or_else(|| {
            buses.push((b, vec![0.0; frames * 2]));
            buses.len() - 1
        });
        for (o, v) in buses[k].1.iter_mut().zip(buf) {
            *o += v * gain;
        }
    };
    for (seg, mut buf) in tracks {
        let mut fx = (!seg.fx.is_off()).then(|| match memory.fx.remove(&seg.track) {
            Some(old) if old.settings == seg.fx => old,
            old => {
                let mut new = Effects::new(seg.fx, cx.rate);
                if let Some(old) = old {
                    new.take_memory(old);
                }
                new
            }
        });
        if let Some(fx) = &mut fx {
            fx.clean(&mut buf);
        }
        if seg.eq != [0.0; 3] {
            let eq = memory
                .eqs
                .entry(seg.track)
                .or_insert_with(|| TrackEq::new(seg.eq, cx.rate));
            if eq.gains != seg.eq {
                *eq = TrackEq::new(seg.eq, cx.rate);
            }
            eq.process(&mut buf);
        }
        compress(memory, cx.rate, seg.track, seg.comp, &mut buf);
        if let Some(mut fx) = fx {
            fx.finish(&mut buf);
            memory.fx.insert(seg.track, fx);
        }
        peaks.insert(seg.track, peak(&buf));
        if let Some((b, g)) = seg.send {
            feed(b, &buf, g);
        }
        match seg.bus {
            Some(b) => feed(b, &buf, 1.0),
            None => out.iter_mut().zip(&buf).for_each(|(o, v)| *o += v),
        }
    }
    for (b, mut buf) in buses {
        compress(memory, cx.rate, b.id, b.comp, &mut buf);
        buf.iter_mut().for_each(|v| *v *= b.gain);
        peaks.insert(b.id, peak(&buf));
        out.iter_mut().zip(&buf).for_each(|(o, v)| *o += v);
    }
    if plan.master != 1.0 {
        out.iter_mut().for_each(|v| *v *= plan.master);
    }
    if plan.limiter {
        memory.limiter.get_or_insert_with(|| Limiter::new(cx.rate)).process(out);
    } else {
        memory.limiter = None;
    }
}

fn peak(buf: &[f32]) -> f32 {
    buf.iter().fold(0f32, |m, v| m.max(v.abs()))
}

/// Runs the compressor kept for `id` (a track or bus) over `buf`, unless `comp` is off.
fn compress(memory: &mut Memory, rate: u32, id: TrackId, comp: CompSettings, buf: &mut [f32]) {
    if comp.is_off() {
        return;
    }
    let c = memory.comps.entry(id).or_insert_with(|| Compressor::new(comp, rate));
    if c.settings != comp {
        // New settings keep the envelope so dragging a value does not pump.
        let old = std::mem::replace(c, Compressor::new(comp, rate));
        c.take_envelope(&old);
    }
    c.process(buf);
}

/// A segment's own samples for timeline samples `[from, to)`, or `None` when its file cannot be read.
fn read(
    seg: &Segment,
    memory: &mut Memory,
    decoders: &mut Decoders,
    cx: &mut Context,
    from: i64,
    to: i64,
) -> Option<Vec<f32>> {
    let n = (to - from) as usize;
    let key = (seg.track, seg.start);
    let seg_rate = cx.rate;
    let denoise = seg.fx.denoise_db as f32;
    let listen = listen_from(seg.source_offset, cx.rate);
    let known = decoders
        .noises
        .iter()
        .find(|(s, at, _)| denoise > 0.0 && *at == listen && *s == seg.sound);
    let mut noise = known.map(|k| k.2.clone());
    let path = match &seg.sound {
        Sound::File(path) => path,
        Sound::Nest(plan) => {
            let files = decoders.nests.entry(key).or_default();
            let mut inner = |memory: &mut Memory, at: i64, n: usize| {
                let mut buf = vec![0.0; n * 2];
                mix(plan, memory, files, cx, at, n, &mut buf, &mut HashMap::new());
                Ok::<_, std::convert::Infallible>(buf)
            };
            let at = seg.source_offset + (from - seg.start);
            let own = memory.nests.entry(key).or_default();
            if denoise <= 0.0 {
                return inner(own, at, n).ok();
            }
            let noise = match noise {
                Some(n) => n,
                None => {
                    let mut fresh = Memory::default();
                    let Ok(new) = learn(|at, n| inner(&mut fresh, at, n), listen, seg_rate);
                    decoders.noises.push((seg.sound.clone(), listen, new.clone()));
                    new
                }
            };
            let cleaner = cleaner(&mut memory.cleaners, key, noise, seg_rate);
            return cleaner.read(|at, n| inner(own, at, n), at, n, denoise).ok();
        }
    };
    if cx.failed.contains_key(path) {
        return None;
    }
    let mut fail = |e: yarumi_media::MediaError| {
        cx.errors.push(e.to_string());
        cx.failed.insert(path.clone(), e.to_string());
    };
    let dec = match decoders.files.entry((path.clone(), seg.start)) {
        std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
        std::collections::hash_map::Entry::Vacant(e) => match AudioDecoder::open(path, cx.rate) {
            Ok(d) => e.insert(d),
            Err(err) => {
                fail(err);
                return None;
            }
        },
    };
    if denoise > 0.0 && noise.is_none() {
        match learn(|at, n| dec.read(at, n), listen, cx.rate) {
            Ok(new) => {
                decoders.noises.push((seg.sound.clone(), listen, new.clone()));
                noise = Some(new);
            }
            Err(e) => {
                fail(e);
                return None;
            }
        }
    }
    let mut cleaner = noise
        .filter(|_| denoise > 0.0)
        .map(|noise| cleaner(&mut memory.cleaners, key, noise, cx.rate));
    let mut source = |at: i64, n: usize| match &mut cleaner {
        Some(c) => c.read(|at, n| dec.read(at, n), at, n, denoise),
        None => dec.read(at, n),
    };
    let samples = if seg.speed == 1.0 {
        source(seg.source_offset + (from - seg.start), n)
    } else if seg.keep_pitch {
        let state = memory.pieces.entry((seg.track, seg.start)).or_default();
        let second = cx.rate as i64;
        // Counted along the direction of play.
        let forwards = |at: i64, n: usize| {
            if seg.speed > 0.0 {
                return source(seg.source_offset + at, n);
            }
            let first = seg.source_offset - at - n as i64 + 1;
            let lo = first.div_euclid(second) * second;
            let all = source(lo, (first - lo) as usize + n)?;
            let frames = all.as_chunks::<2>().0;
            Ok(frames[frames.len() - n..].iter().rev().flatten().copied().collect())
        };
        stretch(forwards, state, seg.speed.abs(), (from - seg.start, n), cx.rate)
    } else if seg.speed > 0.0 {
        let a = (from - seg.start) as f64 * seg.speed;
        let base = a.floor() as i64;
        let need = ((to - seg.start) as f64 * seg.speed).floor() as i64 - base + 2;
        source(seg.source_offset + base, need as usize).map(|src| varispeed(&src, a - base as f64, seg.speed, n))
    } else {
        // Reversed: positions run downwards from `source_offset`. Reading from the start of the
        // second the block falls in keeps the decoder's buffer between blocks instead of seeking
        // back for every block.
        // shortcut: copies up to a second of samples per block; a backwards block cache would be leaner.
        let first = seg.source_offset as f64 + (from - seg.start) as f64 * seg.speed;
        let last = first + (n as f64 - 1.0) * seg.speed;
        let chunk = cx.rate as i64;
        let lo = ((last.floor() as i64 - 1).max(0)).div_euclid(chunk) * chunk;
        let hi = first.ceil() as i64 + 2;
        source(lo, (hi - lo).max(1) as usize).map(|src| varispeed(&src, (first - lo as f64).max(0.0), seg.speed, n))
    };
    samples.map_err(fail).ok()
}

/// The one kept for a clip, or a new one when the noise is another.
fn cleaner(all: &mut HashMap<(TrackId, i64), Cleaner>, key: (TrackId, i64), noise: Noise, rate: u32) -> &mut Cleaner {
    let c = all.entry(key).or_insert_with(|| Cleaner::new(noise.clone(), rate));
    if !c.knows(&noise) {
        *c = Cleaner::new(noise, rate);
    }
    c
}

/// `n` stereo frames read from interleaved `src` starting at fractional frame `at`, stepping `step` source
/// frames per output frame, with linear interpolation (no anti-alias filter: speeding up may alias).
fn varispeed(src: &[f32], at: f64, step: f64, n: usize) -> Vec<f32> {
    let frames = src.len() / 2;
    let get = |i: usize, ch: usize| {
        src.get(i.min(frames.saturating_sub(1)) * 2 + ch)
            .copied()
            .unwrap_or(0.0)
    };
    let mut out = Vec::with_capacity(n * 2);
    for i in 0..n {
        let p = at + i as f64 * step;
        let (j, t) = (p.floor() as usize, (p - p.floor()) as f32);
        for ch in 0..2 {
            out.push(get(j, ch) * (1.0 - t) + get(j + 1, ch) * t);
        }
    }
    out
}

#[cfg(test)]
mod varispeed_tests {
    #[test]
    fn steps_through_the_source_with_interpolation() {
        let src: Vec<f32> = (0..10).flat_map(|i| [i as f32, -(i as f32)]).collect();
        assert_eq!(super::varispeed(&src, 0.0, 2.0, 3), [0.0, 0.0, 2.0, -2.0, 4.0, -4.0]);
        assert_eq!(super::varispeed(&src, 0.5, 0.5, 2), [0.5, -0.5, 1.0, -1.0]);
        // Past the end, the last frame holds.
        assert_eq!(super::varispeed(&src, 8.0, 1.0, 3)[4..], [9.0, -9.0]);
    }
}
