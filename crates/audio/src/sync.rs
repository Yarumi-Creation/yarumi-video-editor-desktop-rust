//! Audio sync for multicam: finds the time offset between two recordings of the same event by
//! cross-correlating their onset envelopes (how fast the loudness rises), first in 10 ms steps over
//! ±`max_shift_s`, then in 1 ms steps around the best match. Files are only read.

use std::path::Path;

const RATE: u32 = 8000;
/// Seconds of each file analysed, from its start.
const ANALYSE_S: u32 = 120;

/// Where `b` lines up with `a`: put `b`'s start `offset_s` seconds after `a`'s (negative: before).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sync {
    pub offset_s: f64,
    /// Normalised correlation at the match, 0..1; below about 0.2 the match is doubtful.
    pub confidence: f32,
}

/// Mono samples of the first `ANALYSE_S` seconds at `RATE`.
fn mono(path: &Path) -> Result<Vec<f32>, String> {
    let name = path
        .file_name()
        .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into());
    let mut d = yarumi_media::AudioDecoder::open(path, RATE).map_err(|e| format!("{name}: {e}"))?;
    let stereo = d
        .read(0, (RATE * ANALYSE_S) as usize)
        .map_err(|e| format!("{name}: {e}"))?;
    let mut m: Vec<f32> = stereo.as_chunks::<2>().0.iter().map(|s| (s[0] + s[1]) / 2.0).collect();
    // Trailing silence is padding past the end of the file.
    while m.last() == Some(&0.0) {
        m.pop();
    }
    Ok(m)
}

/// Onset strength per `hop` samples: the rise in RMS from the previous hop, zero-mean.
fn onsets(x: &[f32], hop: usize) -> Vec<f32> {
    let rms: Vec<f32> = x
        .chunks(hop)
        .map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt())
        .collect();
    let mut o: Vec<f32> = (0..rms.len())
        .map(|i| (rms[i] - if i > 0 { rms[i - 1] } else { 0.0 }).max(0.0))
        .collect();
    let mean = o.iter().sum::<f32>() / o.len().max(1) as f32;
    o.iter_mut().for_each(|v| *v -= mean);
    o
}

/// Normalised correlation of `a[i]` with `b[i - lag]` (lag in hops).
fn corr(a: &[f32], b: &[f32], lag: i64) -> f32 {
    let norm = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>().sqrt();
    let (na, nb) = (norm(a), norm(b));
    if na == 0.0 || nb == 0.0 {
        return 0.0;
    }
    let lo = lag.max(0) as usize;
    let hi = (a.len() as i64).min(b.len() as i64 + lag).max(0) as usize;
    (lo..hi).map(|i| a[i] * b[(i as i64 - lag) as usize]).sum::<f32>() / (na * nb)
}

fn best(a: &[f32], b: &[f32], lags: impl Iterator<Item = i64>) -> (i64, f32) {
    lags.map(|l| (l, corr(a, b, l)))
        .fold((0, f32::MIN), |m, x| if x.1 > m.1 { x } else { m })
}

/// The offset that lines `b` up with `a`, searched within ±`max_shift_s`.
pub fn offset(a: &Path, b: &Path, max_shift_s: f64) -> Result<Sync, String> {
    let (xa, xb) = (mono(a)?, mono(b)?);
    if xa.is_empty() || xb.is_empty() {
        return Err("one of the files has no audio to sync by".into());
    }
    let coarse_hop = (RATE / 100) as usize; // 10 ms
    let fine_hop = (RATE / 1000) as usize; // 1 ms
    let (ca, cb) = (onsets(&xa, coarse_hop), onsets(&xb, coarse_hop));
    let max = (max_shift_s * 100.0).round() as i64;
    let (lag, _) = best(&ca, &cb, -max..=max);
    let (fa, fb) = (onsets(&xa, fine_hop), onsets(&xb, fine_hop));
    let (fine, confidence) = best(&fa, &fb, lag * 10 - 20..=lag * 10 + 20);
    // a(t) = b(t − lag): b's event at t − lag, so b starts `lag` after a.
    Ok(Sync {
        offset_s: fine as f64 / 1000.0,
        confidence: confidence.max(0.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// Irregular 800 Hz bursts with a little noise; `delay_ms` of silence in front.
    fn take(name: &str, delay_ms: u32, noise: f32) -> Option<std::path::PathBuf> {
        let p = std::env::temp_dir().join(format!("yarumi-sync-{name}-{}.wav", std::process::id()));
        let expr = format!("sin(2*PI*800*t)*gt(mod(t*7.3\\,1.9)\\,1.6)*0.5+{noise}*(random(0)-0.5)");
        let ok = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("aevalsrc={expr}:s=48000:d=8,adelay={delay_ms}|{delay_ms}"))
            .args(["-ac", "2"])
            .arg(&p)
            .status()
            .is_ok_and(|s| s.success());
        ok.then_some(p)
    }

    #[test]
    fn finds_the_delay_between_two_recordings_to_the_millisecond() {
        let (Some(a), Some(b)) = (take("a", 0, 0.02), take("b", 750, 0.05)) else {
            return eprintln!("SKIPPED: ffmpeg CLI not available");
        };
        // b recorded 0.75 s of extra lead-in: it starts 0.75 s before a.
        let s = offset(&a, &b, 5.0).unwrap();
        assert!((s.offset_s + 0.75).abs() <= 0.002, "{s:?}");
        assert!(s.confidence > 0.5, "{s:?}");
        let s = offset(&b, &a, 5.0).unwrap();
        assert!((s.offset_s - 0.75).abs() <= 0.002, "{s:?}");
        for p in [a, b] {
            let _ = std::fs::remove_file(p);
        }
    }
}
