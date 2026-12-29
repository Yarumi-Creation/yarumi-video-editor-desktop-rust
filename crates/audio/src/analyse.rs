//! Measures how loud a sound is, in which frequencies, and where it has hits, for motion that follows it.
//! The file is only read.

use std::f32::consts::TAU;
use std::path::Path;
use yarumi_timeline::{BANDS, Levels, Sound};

/// Samples between two measurements, and in one.
const HOP: usize = 1024;
const WINDOW: usize = 2048;
const RATE: u32 = Sound::RATE * HOP as u32;
/// Lowest and highest frequency looked at, in Hz.
const LOW: f32 = 40.0;
const HIGH: f32 = 14_000.0;
/// Seconds until a hit has faded.
const FADE_S: f32 = 0.25;

/// Fourier transform in place (radix 2); the length is a power of two.
pub(crate) fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let bits = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut half = 1;
    while half < n {
        for k in 0..half {
            let (s, c) = (-TAU * k as f32 / (2 * half) as f32).sin_cos();
            for a in (k..n).step_by(2 * half) {
                let b = a + half;
                let (x, y) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                (re[b], im[b]) = (re[a] - x, im[a] - y);
                (re[a], im[a]) = (re[a] + x, im[a] + y);
            }
        }
        half *= 2;
    }
}

/// First bin of band `b` (and end of the one before).
fn edge(b: usize) -> usize {
    let hz = LOW * (HIGH / LOW).powf(b as f32 / BANDS as f32);
    (hz * WINDOW as f32 / RATE as f32).round() as usize
}

/// Root mean square of the window's middle, and the strength of each band.
fn measure(window: &[f32]) -> (f32, [f32; BANDS]) {
    let mid = &window[HOP / 2..HOP / 2 + HOP];
    let rms = (mid.iter().map(|v| v * v).sum::<f32>() / HOP as f32).sqrt();
    let hann = |i: usize| 0.5 - 0.5 * (TAU * i as f32 / WINDOW as f32).cos();
    let mut re: Vec<f32> = window.iter().enumerate().map(|(i, v)| v * hann(i)).collect();
    let mut im = vec![0.0; WINDOW];
    fft(&mut re, &mut im);
    let power = |i: usize| re[i] * re[i] + im[i] * im[i];
    (
        rms,
        std::array::from_fn(|b| (edge(b)..edge(b + 1)).map(power).sum::<f32>().sqrt()),
    )
}

/// Moments where the bands rise suddenly, with their strength 0..1.
fn hits(bands: &[[f32; BANDS]]) -> Vec<f32> {
    let rise: Vec<f32> = (0..bands.len())
        .map(|i| {
            let before = if i > 0 { bands[i - 1] } else { [0.0; BANDS] };
            bands[i].iter().zip(before).map(|(a, b)| (a - b).max(0.0)).sum()
        })
        .collect();
    let top = rise.iter().copied().fold(0.0, f32::max);
    let near = |i: usize, n: usize| &rise[i.saturating_sub(n)..(i + n + 1).min(rise.len())];
    (0..rise.len())
        .map(|i| {
            let around = near(i, Sound::RATE as usize / 2);
            let mean = around.iter().sum::<f32>() / around.len() as f32;
            let highest = near(i, 3).iter().all(|v| *v <= rise[i]);
            let hit = highest && rise[i] > mean * 1.8 && rise[i] > top * 0.1;
            // Even a soft hit is seen.
            if hit { 0.4 + 0.6 * rise[i] / top } else { 0.0 }
        })
        .collect()
}

/// Levels of the first `seconds` of the file at `path`, at most `Sound::MAX_SECONDS`. `go_on` hears how much is
/// done (0..1) and stops the work by returning false, which gives `None`.
pub fn analyse(path: &Path, seconds: f64, go_on: &mut dyn FnMut(f64) -> bool) -> Result<Option<Sound>, String> {
    let mut d = yarumi_media::AudioDecoder::open(path, RATE).map_err(|e| e.to_string())?;
    let count = (seconds.clamp(0.0, Sound::MAX_SECONDS as f64) * Sound::RATE as f64).ceil() as usize + 1;
    // Every window has its moment in the middle.
    let mut window = vec![0.0; WINDOW];
    let (mut loud, mut bands) = (Vec::with_capacity(count), Vec::with_capacity(count));
    for i in 0..count {
        let stereo = d.read((i * HOP) as i64, HOP).map_err(|e| e.to_string())?;
        window.copy_within(HOP.., 0);
        for (w, s) in window[HOP..].iter_mut().zip(stereo.as_chunks::<2>().0) {
            *w = (s[0] + s[1]) / 2.0;
        }
        let (l, b) = measure(&window);
        loud.push(l);
        bands.push(b);
        if i % 64 == 0 && !go_on(i as f64 / count as f64) {
            return Ok(None);
        }
    }
    let loudest = loud.iter().copied().fold(0.0, f32::max);
    if loudest < 1e-4 {
        return Err("it is silent".into());
    }
    // Each band by its own loudest moment, as high ones are always weaker; but noise far below the rest stays low.
    let peak = |b: usize| bands.iter().map(|v| v[b]).fold(0.0, f32::max);
    let peaks: [f32; BANDS] = std::array::from_fn(peak);
    let floor = peaks.iter().copied().fold(0.0, f32::max) / 100.0;
    for v in &mut bands {
        for (v, p) in v.iter_mut().zip(peaks) {
            *v /= p.max(floor);
        }
    }
    let mut beat = 0.0f32;
    let levels: Vec<_> = hits(&bands)
        .iter()
        .zip(loud.iter().zip(&bands))
        .map(|(hit, (l, bands))| {
            beat = hit.max(beat - 1.0 / (FADE_S * Sound::RATE as f32));
            Levels {
                loudness: l / loudest,
                beat,
                bands: *bands,
            }
        })
        .collect();
    Ok(Some(Sound::new(&levels)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 60 Hz thumps every half second from 0.5 s, with a soft 6 kHz tone from 2 s on.
    fn wav() -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("yarumi-analyse-{}.wav", std::process::id()));
        let rate = 48_000u32;
        let tone = |hz: f32, t: f32| (TAU * hz * t).sin();
        let mut data = Vec::new();
        for i in 0..rate * 4 {
            let t = i as f32 / rate as f32;
            let since = t % 0.5;
            let thump = if t >= 0.5 {
                tone(60.0, since) * (-since * 14.0).exp() * 0.8
            } else {
                0.0
            };
            let hiss = if t >= 2.0 { tone(6000.0, t) * 0.1 } else { 0.0 };
            data.extend((((thump + hiss) * 32767.0) as i16).to_le_bytes());
        }
        let mut f = Vec::new();
        f.extend(b"RIFF");
        f.extend((36 + data.len() as u32).to_le_bytes());
        f.extend(b"WAVEfmt ");
        f.extend(16u32.to_le_bytes());
        f.extend([1, 0, 1, 0]);
        f.extend(rate.to_le_bytes());
        f.extend((rate * 2).to_le_bytes());
        f.extend([2, 0, 16, 0]);
        f.extend(b"data");
        f.extend((data.len() as u32).to_le_bytes());
        f.extend(data);
        std::fs::write(&p, f).unwrap();
        p
    }

    #[test]
    fn finds_frequencies_and_hits_where_they_are() {
        let p = wav();
        let s = analyse(&p, 4.0, &mut |_| true).unwrap().unwrap();
        assert_eq!(analyse(&p, 4.0, &mut |_| false), Ok(None));
        std::fs::remove_file(&p).unwrap();
        assert!((s.seconds() - 4.0).abs() < 0.1);
        assert!(s.at(0.2).loudness < 0.01 && s.at(0.2).beat == 0.0);
        for k in 1..8 {
            let t = k as f64 * 0.5;
            // The hit is there at its moment, not a step before, and gone before the next.
            assert!(s.at(t).beat > 0.8 && s.at(t - 1.0 / 30.0).beat == 0.0, "no hit at {t}");
            assert_eq!(s.at(t + 0.4).beat, 0.0, "a hit after {t}");
            assert!(s.at(t).bass() > 0.7);
        }
        assert!(s.at(1.8).treble() < 0.1 && s.at(2.9).treble() > 0.8);
        assert!(s.at(2.9).bass() < 0.1);
    }
}
