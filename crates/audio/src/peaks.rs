//! Lowest and highest sample of short stretches of a file, at several resolutions, for drawing its waveform at any zoom
//! without decoding it again.

use crate::Segment;
use std::path::Path;
use yarumi_media::AudioDecoder;

/// Rate the peaks are counted at; segments that index them must come from a plan at this rate.
pub const PEAK_RATE: u32 = 48_000;
/// Samples per entry of the finest level; each next level has a quarter of the entries.
const FINEST: usize = 128;
const STEP: usize = 4;
const MAGIC: &[u8; 8] = b"YRMPEAK1";

pub struct Peaks {
    levels: Vec<Vec<[i16; 2]>>,
}

impl Peaks {
    /// Decodes `seconds` of the file. `go_on` is asked for every second of sound; `None` when it said no.
    pub fn make(path: &Path, seconds: f64, go_on: &mut dyn FnMut() -> bool) -> Result<Option<Self>, String> {
        let mut dec = AudioDecoder::open(path, PEAK_RATE).map_err(|e| e.to_string())?;
        let total = (seconds * PEAK_RATE as f64).ceil() as i64;
        // A whole number of entries, so none straddles two reads.
        let block = PEAK_RATE as usize / FINEST * FINEST;
        let mut finest = Vec::with_capacity(total as usize / FINEST + 1);
        let mut at = 0;
        while at < total {
            if !go_on() {
                return Ok(None);
            }
            let samples = dec.read(at, block).map_err(|e| e.to_string())?;
            finest.extend(samples.chunks(FINEST * 2).map(span));
            at += block as i64;
        }
        finest.truncate((total as usize).div_ceil(FINEST));
        Ok(Some(Self::from_finest(finest)))
    }

    fn from_finest(finest: Vec<[i16; 2]>) -> Self {
        let mut levels = vec![finest];
        while levels[levels.len() - 1].len() > STEP {
            let next = levels[levels.len() - 1].chunks(STEP).map(join).collect();
            levels.push(next);
        }
        Self { levels }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend(self.levels[0].iter().flatten().flat_map(|v| v.to_le_bytes()));
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (entries, rest) = bytes.strip_prefix(MAGIC)?.as_chunks::<4>();
        let finest = entries
            .iter()
            .map(|b| [i16::from_le_bytes([b[0], b[1]]), i16::from_le_bytes([b[2], b[3]])])
            .collect();
        rest.is_empty().then(|| Self::from_finest(finest))
    }

    /// Lowest and highest sample between two source positions (samples at `PEAK_RATE`), either way round.
    pub fn between(&self, a: f64, b: f64) -> [f32; 2] {
        let (a, b) = (a.min(b).max(0.0), a.max(b).max(0.0));
        let mut size = FINEST as f64;
        let mut level = 0;
        while level + 1 < self.levels.len() && b - a >= size * STEP as f64 {
            size *= STEP as f64;
            level += 1;
        }
        let l = &self.levels[level];
        let from = (a / size) as usize;
        let to = ((b / size).ceil() as usize).max(from + 1).min(l.len());
        if from >= to {
            return [0.0; 2];
        }
        join(&l[from..to]).map(|v| v as f32 / i16::MAX as f32)
    }
}

fn span(samples: &[f32]) -> [i16; 2] {
    let (lo, hi) = samples
        .iter()
        .fold((0f32, 0f32), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    [lo, hi].map(|v| (v.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16)
}

fn join(of: &[[i16; 2]]) -> [i16; 2] {
    of.iter().fold([0; 2], |[lo, hi], [l, h]| [lo.min(*l), hi.max(*h)])
}

/// Draws what the segments sound like (see `clip_sound`): column x covers `step` timeline samples from
/// `from + x * step`. RGBA, `rgb` on nothing; what goes over full scale is red.
pub fn draw_wave(
    segments: &[Segment],
    peaks: &Peaks,
    from: f64,
    step: f64,
    w: usize,
    h: usize,
    rgb: [u8; 3],
) -> Vec<u8> {
    let mut out = vec![0; w * h * 4];
    let mid = h as f32 / 2.0;
    for x in 0..w {
        let (t0, t1) = (from + x as f64 * step, from + (x + 1) as f64 * step);
        let Some(s) = segments.iter().find(|s| t0 < s.end as f64 && t1 > s.start as f64) else {
            continue;
        };
        let at = |t: f64| s.source_offset as f64 + (t.clamp(s.start as f64, s.end as f64) - s.start as f64) * s.speed;
        let g = s.gain_at(((t0 + t1) / 2.0) as i64);
        let [lo, hi] = peaks.between(at(t0), at(t1)).map(|v| v * g);
        let over = lo < -1.0 || hi > 1.0;
        let y = |v: f32| mid - v.clamp(-1.0, 1.0) * (mid - 1.0);
        let top = y(hi).floor() as usize;
        let bottom = (y(lo).ceil() as usize).max(top + 1).min(h);
        for row in top..bottom {
            let c = if over { [229, 72, 77] } else { rgb };
            out[(row * w + x) * 4..][..4].copy_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_level_keeps_the_extremes() {
        // One loud entry among a thousand quiet ones.
        let mut finest = vec![[-100i16, 100]; 1000];
        finest[637] = [-20_000, 30_000];
        let p = Peaks::from_finest(finest);
        assert!(p.levels.len() > 3);
        let at = 637.0 * FINEST as f64;
        for wide in [1.0, 600.0, 5_000.0, 60_000.0] {
            let [lo, hi] = p.between(at - wide / 2.0, at + wide);
            assert!(
                (hi - 30_000.0 / 32_767.0).abs() < 1e-4 && lo < -0.6,
                "{wide}: {lo} {hi}"
            );
            assert_eq!(p.between(at + wide, at - wide / 2.0), [lo, hi], "backwards");
        }
        assert!(p.between(0.0, 20_000.0)[1] < 0.01, "the quiet part stays quiet");
        assert_eq!(p.between(1e9, 2e9), [0.0; 2], "past the end");
        let back = Peaks::from_bytes(&p.to_bytes()).unwrap();
        assert_eq!(back.levels, p.levels);
        assert!(Peaks::from_bytes(b"something else").is_none());
        let mut cut = p.to_bytes();
        cut.pop();
        assert!(Peaks::from_bytes(&cut).is_none(), "a file cut short is not used");
    }
}
