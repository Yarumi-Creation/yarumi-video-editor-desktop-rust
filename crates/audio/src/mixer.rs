use crate::{BusMix, CompSettings, Compressor, Limiter, Segment, TrackEq};
use std::collections::HashMap;
use std::path::PathBuf;
use yarumi_media::AudioDecoder;

/// A track heard in one `render`: id, EQ gains, compressor, main bus, aux send.
type Used = (
    yarumi_core::TrackId,
    [f32; 3],
    CompSettings,
    Option<BusMix>,
    Option<(BusMix, f32)>,
);

/// Mixes plan segments into interleaved stereo f32. One decoder per segment, so split clips of the
/// same file do not make a shared decoder seek back and forth on every chunk.
pub struct Mixer {
    rate: u32,
    plan: Vec<Segment>,
    decoders: HashMap<(PathBuf, i64), AudioDecoder>,
    failed: HashMap<PathBuf, String>,
    /// Post-fader, post-pan peak per track (and post-fader per bus, keyed by bus id) over the last `render`.
    track_peaks: HashMap<yarumi_core::TrackId, f32>,
    /// Per-track and per-bus mix buffers, reused between calls.
    buffers: HashMap<yarumi_core::TrackId, Vec<f32>>,
    /// Per-track EQ with filter memory carried across contiguous calls.
    eqs: HashMap<yarumi_core::TrackId, TrackEq>,
    /// Per-track and per-bus compressor with its envelope.
    comps: HashMap<yarumi_core::TrackId, Compressor>,
    /// Master limiter, when on (otherwise the mix is hard-clipped at 0 dBFS).
    limiter: Option<Limiter>,
    /// Timeline sample the next contiguous `render` starts at.
    next: Option<i64>,
}

impl Mixer {
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            plan: Vec::new(),
            decoders: HashMap::new(),
            failed: HashMap::new(),
            track_peaks: HashMap::new(),
            buffers: HashMap::new(),
            eqs: HashMap::new(),
            comps: HashMap::new(),
            limiter: None,
            next: None,
        }
    }

    /// Turns the master limiter (ceiling `LIMITER_CEILING_DB`) on or off.
    pub fn set_limiter(&mut self, on: bool) {
        if on != self.limiter.is_some() {
            self.limiter = on.then(|| Limiter::new(self.rate));
        }
    }

    pub fn set_plan(&mut self, plan: Vec<Segment>) {
        self.decoders
            .retain(|(p, s), _| plan.iter().any(|g| &g.path == p && g.start == *s));
        self.failed.clear();
        let known = |t: &yarumi_core::TrackId| {
            plan.iter()
                .any(|s| s.track == *t || s.bus.is_some_and(|b| b.id == *t) || s.send.is_some_and(|(b, _)| b.id == *t))
        };
        self.eqs.retain(|t, _| known(t));
        self.comps.retain(|t, _| known(t));
        self.buffers.retain(|t, _| known(t));
        self.plan = plan;
    }

    /// Fills `out` (interleaved stereo, `frames * 2` long) for timeline samples `[start, start + frames)`.
    /// Each track is mixed into its own buffer, run through its EQ and compressor, metered, then summed
    /// into its bus or the master; each bus then runs its compressor and fader, is metered and summed.
    /// Returns errors for files that could not be decoded (each reported once per plan).
    pub fn render(&mut self, start: i64, frames: usize, out: &mut [f32]) -> Vec<String> {
        out.fill(0.0);
        self.track_peaks.clear();
        if self.next != Some(start) {
            // A seek: filter memory belongs to the old position.
            for eq in self.eqs.values_mut() {
                eq.reset();
            }
            for c in self.comps.values_mut() {
                c.reset();
            }
            if let Some(l) = &mut self.limiter {
                l.reset();
            }
        }
        self.next = Some(start + frames as i64);
        let end = start + frames as i64;
        let mut errors = Vec::new();
        let Self {
            rate,
            plan,
            decoders,
            failed,
            buffers,
            ..
        } = self;
        let mut used: Vec<Used> = Vec::new();
        for seg in plan.iter() {
            let (from, to) = (start.max(seg.start), end.min(seg.end));
            if from >= to || failed.contains_key(&seg.path) {
                continue;
            }
            let key = (seg.path.clone(), seg.start);
            if !decoders.contains_key(&key) {
                match AudioDecoder::open(&seg.path, *rate) {
                    Ok(d) => {
                        decoders.insert(key.clone(), d);
                    }
                    Err(e) => {
                        errors.push(e.to_string());
                        failed.insert(seg.path.clone(), e.to_string());
                        continue;
                    }
                }
            }
            let buf = buffers.entry(seg.track).or_default();
            if !used.iter().any(|(t, ..)| *t == seg.track) {
                used.push((seg.track, seg.eq, seg.comp, seg.bus, seg.send));
                buf.clear();
                buf.resize(frames * 2, 0.0);
            }
            let dec = decoders.get_mut(&key).expect("inserted above");
            let n = (to - from) as usize;
            let read = if seg.speed == 1.0 {
                dec.read(seg.source_offset + (from - seg.start), n)
            } else if seg.speed > 0.0 {
                let a = (from - seg.start) as f64 * seg.speed;
                let base = a.floor() as i64;
                let need = ((to - seg.start) as f64 * seg.speed).floor() as i64 - base + 2;
                dec.read(seg.source_offset + base, need as usize)
                    .map(|src| varispeed(&src, a - base as f64, seg.speed, n))
            } else {
                // Reversed: positions run downwards from `source_offset`. Reading from the start of the
                // second the block falls in keeps the decoder's buffer between blocks instead of seeking
                // back for every block.
                // shortcut: copies up to a second of samples per block; a backwards block cache would be leaner.
                let first = seg.source_offset as f64 + (from - seg.start) as f64 * seg.speed;
                let last = first + (n as f64 - 1.0) * seg.speed;
                let chunk = *rate as i64;
                let lo = ((last.floor() as i64 - 1).max(0)).div_euclid(chunk) * chunk;
                let hi = first.ceil() as i64 + 2;
                dec.read(lo, (hi - lo).max(1) as usize)
                    .map(|src| varispeed(&src, (first - lo as f64).max(0.0), seg.speed, n))
            };
            match read {
                Ok(samples) => {
                    let off = (from - start) as usize * 2;
                    let dst = &mut buf[off..off + samples.len()];
                    let [bl, br] = seg.balance;
                    for (i, (o, s)) in dst
                        .as_chunks_mut::<2>()
                        .0
                        .iter_mut()
                        .zip(samples.as_chunks::<2>().0)
                        .enumerate()
                    {
                        let g = if seg.envelope.is_some() {
                            seg.gain_at(from + i as i64)
                        } else {
                            seg.gain
                        };
                        o[0] += s[0] * g * bl;
                        o[1] += s[1] * g * br;
                    }
                }
                Err(e) => {
                    errors.push(e.to_string());
                    failed.insert(seg.path.clone(), e.to_string());
                }
            }
        }
        let mut buses: Vec<BusMix> = Vec::new();
        // The bus's buffer, cleared the first time a track feeds it in this call.
        let mut bus_buf = |buffers: &mut HashMap<yarumi_core::TrackId, Vec<f32>>, b: BusMix| {
            let bb = buffers.entry(b.id).or_default();
            if !buses.iter().any(|x| x.id == b.id) {
                buses.push(b);
                bb.clear();
                bb.resize(frames * 2, 0.0);
            }
        };
        for (track, gains, comp, bus, send) in used {
            let mut buf = self.buffers.remove(&track).expect("filled above");
            let buf = &mut buf;
            if gains != [0.0; 3] {
                let eq = self.eqs.entry(track).or_insert_with(|| TrackEq::new(gains, self.rate));
                if eq.gains != gains {
                    *eq = TrackEq::new(gains, self.rate);
                }
                eq.process(buf);
            }
            self.compress(track, comp, buf);
            let peak = buf.iter().fold(0f32, |m, v| m.max(v.abs()));
            self.track_peaks.insert(track, peak);
            if let Some((b, g)) = send {
                bus_buf(&mut self.buffers, b);
                for (o, v) in self
                    .buffers
                    .get_mut(&b.id)
                    .expect("made above")
                    .iter_mut()
                    .zip(buf.iter())
                {
                    *o += v * g;
                }
            }
            let dst: &mut [f32] = match bus {
                Some(b) => {
                    bus_buf(&mut self.buffers, b);
                    self.buffers.get_mut(&b.id).expect("made above")
                }
                None => out,
            };
            for (o, v) in dst.iter_mut().zip(buf.iter()) {
                *o += v;
            }
            self.buffers.insert(track, std::mem::take(buf));
        }
        for b in buses {
            let mut buf = self.buffers.remove(&b.id).expect("filled above");
            self.compress(b.id, b.comp, &mut buf);
            for v in buf.iter_mut() {
                *v *= b.gain;
            }
            let peak = buf.iter().fold(0f32, |m, v| m.max(v.abs()));
            self.track_peaks.insert(b.id, peak);
            for (o, v) in out.iter_mut().zip(buf.iter()) {
                *o += v;
            }
            self.buffers.insert(b.id, buf);
        }
        if let Some(l) = &mut self.limiter {
            l.process(out);
        }
        for s in out.iter_mut() {
            *s = s.clamp(-1.0, 1.0);
        }
        errors
    }

    /// Runs the compressor kept for `id` (a track or bus) over `buf`, unless `comp` is off.
    fn compress(&mut self, id: yarumi_core::TrackId, comp: CompSettings, buf: &mut [f32]) {
        if comp.is_off() {
            return;
        }
        let c = self.comps.entry(id).or_insert_with(|| Compressor::new(comp, self.rate));
        if c.settings != comp {
            // New settings keep the envelope so dragging a value does not click.
            let mut fresh = Compressor::new(comp, self.rate);
            std::mem::swap(c, &mut fresh);
            c.take_envelope(&fresh);
        }
        c.process(buf);
    }

    /// Peak per track over the last `render` (tracks with no audible clip in it are absent).
    pub fn track_peaks(&self) -> &HashMap<yarumi_core::TrackId, f32> {
        &self.track_peaks
    }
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
