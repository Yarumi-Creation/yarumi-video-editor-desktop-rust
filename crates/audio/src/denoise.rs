//! Takes steady noise (hum, hiss, a fan) out of a recording. What the noise is like is learned from the quietest moments
//! around the clip; then every frequency is turned down by as much of it as is noise at that moment.
//! Works on the source itself and reads a little ahead in it, so nothing comes later than without it.

use crate::analyse::fft;
use std::collections::VecDeque;
use std::f32::consts::TAU;
use std::sync::Arc;

/// Samples in one window, and between two.
const WINDOW: usize = 2048;
const HOP: usize = WINDOW / 4;
/// Windows worked out before the first that is heard, to settle.
const WARM: i64 = 8;
/// Seconds listened to for the noise, and how far their start is rounded, so that the pieces of a cut clip agree.
const LISTEN_S: i64 = 8;
const GRID_S: i64 = 4;
/// Windows whose power is averaged, the share of those averages taken to be noise alone, and how far below the mean
/// of the noise that share lies.
const AVERAGED: usize = 4;
const QUIET: f32 = 0.2;
const BELOW_MEAN: f32 = 0.66;
/// How much of the last estimate is kept; less makes what is left of the noise warble.
const SMOOTH: f32 = 0.98;

/// Power of the noise at each frequency; 0 where there is none.
pub(crate) type Noise = Arc<[f32]>;

/// Root of a Hann window; used before and after, it adds up to 2.
fn window(i: usize) -> f32 {
    (TAU / 2.0 * i as f32 / WINDOW as f32).sin()
}

/// Both channels at once: the left is the real part, the right the imaginary one.
fn spectrum(frames: impl Iterator<Item = [f32; 2]>) -> (Vec<f32>, Vec<f32>) {
    let (mut re, mut im): (Vec<f32>, Vec<f32>) = frames
        .enumerate()
        .map(|(i, f)| (f[0] * window(i), f[1] * window(i)))
        .unzip();
    fft(&mut re, &mut im);
    (re, im)
}

/// Power of both channels at frequency `k`.
fn power(re: &[f32], im: &[f32], k: usize) -> f32 {
    let m = (WINDOW - k) % WINDOW;
    re[k] * re[k] + im[k] * im[k] + re[m] * re[m] + im[m] * im[m]
}

/// Where the listening starts for a clip that begins at sample `at` of its source.
pub(crate) fn listen_from(at: i64, rate: u32) -> i64 {
    let grid = GRID_S * rate as i64;
    (at.div_euclid(grid) * grid - grid / 2).max(0)
}

/// The noise in `source` from sample `from` on.
pub(crate) fn learn<E>(
    mut source: impl FnMut(i64, usize) -> Result<Vec<f32>, E>,
    from: i64,
    rate: u32,
) -> Result<Noise, E> {
    // shortcut: noise that changes later in a clip is not followed; listen again every so often if that is missed.
    let half = WINDOW / 2;
    let mut powers: Vec<Vec<f32>> = Vec::new();
    let mut held = source(from, half)?;
    for i in 1..(LISTEN_S * rate as i64) as usize / half {
        let next = source(from + (i * half) as i64, half)?;
        held.extend_from_slice(&next);
        // Pure silence, such as after the end, says nothing about the noise.
        if held.iter().any(|v| v.abs() > 1e-6) {
            let (re, im) = spectrum(held.as_chunks::<2>().0.iter().copied());
            powers.push((0..=half).map(|k| power(&re, &im, k)).collect());
        }
        held = next;
    }
    let count = (powers.len() + 1).saturating_sub(AVERAGED);
    if count < AVERAGED {
        return Ok(vec![0.0; half + 1].into());
    }
    let quiet = |k: usize| {
        let mean = |w: &[Vec<f32>]| w.iter().map(|p| p[k]).sum::<f32>() / AVERAGED as f32;
        let mut means: Vec<f32> = powers.windows(AVERAGED).map(mean).collect();
        *means
            .select_nth_unstable_by((count as f32 * QUIET) as usize, f32::total_cmp)
            .1
            / BELOW_MEAN
    };
    Ok((0..=half).map(quiet).collect())
}

/// Reads a source without its noise.
#[derive(Clone)]
pub(crate) struct Cleaner {
    noise: Noise,
    rate: u32,
    /// What the next window sees, and the sample it starts at.
    input: VecDeque<[f32; 2]>,
    from: i64,
    /// Windows already added up, from `from` on.
    sum: Vec<[f32; 2]>,
    /// Per frequency, the share of the last window that was not noise; `None` before the first.
    last: Option<Vec<f32>>,
    /// Finished sound that ends at `from`.
    done: VecDeque<[f32; 2]>,
    /// Hops still to be left out, as not all windows over them were added.
    partial: usize,
}

impl Cleaner {
    pub fn new(noise: Noise, rate: u32) -> Self {
        Self {
            noise,
            rate,
            input: VecDeque::new(),
            from: i64::MIN,
            sum: Vec::new(),
            last: None,
            done: VecDeque::new(),
            partial: 0,
        }
    }

    pub fn knows(&self, noise: &Noise) -> bool {
        Arc::ptr_eq(&self.noise, noise)
    }

    /// `n` frames from sample `at` on, with the noise turned down by `db`. `source` is read in order, a little ahead.
    pub fn read<E>(
        &mut self,
        mut source: impl FnMut(i64, usize) -> Result<Vec<f32>, E>,
        at: i64,
        n: usize,
        db: f32,
    ) -> Result<Vec<f32>, E> {
        // Sound played backwards is read by the second.
        let keep = self.rate as i64 * 5 / 4;
        let known = self.from != i64::MIN;
        if !known || at < self.from - self.done.len() as i64 || at > self.from + keep {
            self.from = (at.div_euclid(HOP as i64) - 3 - WARM) * HOP as i64;
            self.input.clear();
            self.done.clear();
            self.sum = vec![[0.0; 2]; WINDOW];
            self.last = None;
            self.partial = 3;
        }
        while self.from < at + n as i64 {
            let next = self.from + self.input.len() as i64;
            let more = source(next, WINDOW - self.input.len())?;
            self.input.extend(more.as_chunks::<2>().0);
            self.step(10f32.powf(-db / 20.0));
        }
        let first = self.from - self.done.len() as i64;
        let skip = (at - first) as usize;
        let out = self.done.range(skip..skip + n).flatten().copied().collect();
        let old = (self.done.len() as i64 - keep).min(at - first).max(0);
        self.done.drain(..old as usize);
        Ok(out)
    }

    /// Cleans one window and finishes the hop at its start.
    fn step(&mut self, floor: f32) {
        let (mut re, mut im) = spectrum(self.input.iter().copied());
        let first = self.last.is_none();
        let last = self.last.get_or_insert_with(|| vec![0.0; WINDOW / 2 + 1]);
        for (k, (last, &noise)) in last.iter_mut().zip(&*self.noise).enumerate() {
            if noise <= 0.0 {
                continue;
            }
            // Wiener filter with the "decision-directed" estimate of Ephraim and Malah.
            let loud = power(&re, &im, k) / noise;
            let now = (loud - 1.0).max(0.0);
            let clean = if first {
                now
            } else {
                SMOOTH * *last + (1.0 - SMOOTH) * now
            };
            let gain = clean / (1.0 + clean);
            *last = gain * gain * loud;
            let gain = gain.max(floor);
            let m = (WINDOW - k) % WINDOW;
            for i in [k, m].into_iter().take(if k == m { 1 } else { 2 }) {
                re[i] *= gain;
                im[i] *= gain;
            }
        }
        // Parts swapped, the same transform goes back.
        fft(&mut im, &mut re);
        for (i, s) in self.sum.iter_mut().enumerate() {
            let w = window(i) / (2 * WINDOW) as f32;
            s[0] += re[i] * w;
            s[1] += im[i] * w;
        }
        let whole = self.partial == 0;
        self.partial = self.partial.saturating_sub(1);
        let hop = self.sum.drain(..HOP);
        if whole {
            self.done.extend(hop);
        } else {
            drop(hop);
        }
        self.sum.resize(WINDOW, [0.0; 2]);
        self.input.drain(..HOP);
        self.from += HOP as i64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::convert::Infallible;

    const RATE: u32 = 48_000;

    /// Steady noise that is the same at every reading, on both channels alike or not.
    fn hiss(i: i64, channel: i64) -> f32 {
        let mut x = (i * 2 + channel) as u64 ^ 0x9E37_79B9_7F4A_7C15;
        for _ in 0..2 {
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        }
        (x >> 40) as f32 / (1u64 << 23) as f32 - 1.0
    }

    /// Like syllables: a buzz of many overtones that is there for 0.3 of every 0.5 seconds.
    fn voice(i: i64) -> f32 {
        let t = i as f32 / RATE as f32;
        let within = (t % 0.5) / 0.3;
        if i < 0 || within >= 1.0 {
            return 0.0;
        }
        let tones = (1..20).map(|h| (TAU * 140.0 * h as f32 * t).sin() / h as f32);
        tones.sum::<f32>() * 0.15 * (within * TAU / 2.0).sin()
    }

    fn source(wide: bool, voiced: bool) -> impl Fn(i64, usize) -> Result<Vec<f32>, Infallible> {
        move |at, n| {
            let frame = |i| {
                let v = if voiced { voice(i) } else { 0.0 };
                [0, i64::from(wide)].map(|c| v + 0.01 * hiss(i, c))
            };
            Ok((at..at + n as i64).flat_map(frame).collect())
        }
    }

    fn db(s: impl Iterator<Item = f32>) -> f32 {
        let (n, sum) = s.fold((0, 0.0), |(n, sum), v| (n + 1, sum + v * v));
        10.0 * (sum / n as f32).max(1e-12).log10()
    }

    #[test]
    fn noise_goes_and_the_voice_stays() {
        for wide in [false, true] {
            let noisy = source(wide, true);
            let noise = learn(&noisy, 0, RATE).unwrap();
            let mut c = Cleaner::new(noise, RATE);
            let n = 4 * RATE as usize;
            let (raw, out) = (noisy(0, n).unwrap(), c.read(&noisy, 0, n, 20.0).unwrap());
            let left = |s: &[f32]| -> Vec<f32> { s.iter().step_by(2).copied().collect() };
            let (raw, out) = (left(&raw), left(&out));
            let pause = |s: &[f32]| db((0..8).flat_map(|k| s[k * 24_000 + 18_000..][..4000].to_vec()));
            let error = |s: &[f32]| db(s.iter().enumerate().map(|(i, v)| v - voice(i as i64)));
            let said = db((0..n as i64).map(voice));
            eprintln!(
                "wide {wide}: pauses {:.1} -> {:.1} dB, all that is not voice {:.1} -> {:.1} dB, voice {said:.1} dB",
                pause(&raw),
                pause(&out),
                error(&raw),
                error(&out)
            );
            assert!(pause(&out) < pause(&raw) - 15.0, "the pauses get quiet");
            assert!(
                error(&out) < error(&raw) - 3.0,
                "nearer to the voice alone, also in time"
            );
            assert!((db(out.iter().copied()) - said).abs() < 0.5, "as loud as it was");
        }
    }

    #[test]
    fn it_is_the_same_however_it_is_read_and_off_changes_nothing() {
        let noisy = source(true, true);
        let noise = learn(&noisy, 0, RATE).unwrap();
        let read = |c: &mut Cleaner, at, n, db| c.read(&noisy, at, n, db).unwrap();
        let near =
            |a: &[f32], b: &[f32], by: f32| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < by);
        let mut c = Cleaner::new(noise.clone(), RATE);
        let whole = read(&mut c, 0, 60_000, 12.0);
        let mut c = Cleaner::new(noise.clone(), RATE);
        let mut at = 0;
        while at < 59_000 {
            // Blocks of any size, each going back over the end of the one before, as when the speed is changed.
            let n = 300 + at % 700;
            assert_eq!(read(&mut c, at as i64, n, 12.0), whole[at * 2..(at + n) * 2]);
            at += n - 2;
        }
        // Begun in the middle, or by the second as when played backwards.
        for from in [48_000, 24_000] {
            let mut c = Cleaner::new(noise.clone(), RATE);
            let part = read(&mut c, from as i64, 10_000, 12.0);
            assert!(near(&part, &whole[from * 2..(from + 10_000) * 2], 0.01));
            assert_eq!(read(&mut c, from as i64, 5000, 12.0), part[..10_000]);
        }
        let mut c = Cleaner::new(noise, RATE);
        assert!(near(&read(&mut c, 777, 9000, 0.0), &noisy(777, 9000).unwrap(), 1e-4));
    }

    #[test]
    fn too_little_to_learn_from_leaves_the_sound_alone() {
        let short = |at: i64, n: usize| -> Result<Vec<f32>, Infallible> {
            let on = |i: i64| if (0..3000).contains(&i) { voice(i + 3000) } else { 0.0 };
            Ok((at..at + n as i64).flat_map(|i| [on(i), on(i)]).collect())
        };
        let noise = learn(short, 0, RATE).unwrap();
        assert!(noise.iter().all(|p| *p == 0.0));
        let out = Cleaner::new(noise, RATE).read(short, 0, 3000, 40.0).unwrap();
        assert!(
            out.iter()
                .zip(short(0, 3000).unwrap())
                .all(|(a, b)| (a - b).abs() < 1e-4)
        );
    }
}
