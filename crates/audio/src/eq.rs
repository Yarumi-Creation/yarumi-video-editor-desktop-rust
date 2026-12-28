//! Three-band track EQ: low shelf (200 Hz), peaking mid (1 kHz, Q 0.7) and high shelf (5 kHz), as RBJ
//! cookbook biquads in transposed direct form II, run per channel on interleaved stereo.

use std::f32::consts::PI;

pub const LOW_HZ: f32 = 200.0;
pub const MID_HZ: f32 = 1000.0;
pub const HIGH_HZ: f32 = 5000.0;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    /// Filter memory per channel.
    z: [[f32; 2]; 2],
}

pub(crate) enum Shape {
    LowShelf,
    Peak,
    HighShelf,
    /// 12 dB per octave; these two have no gain.
    LowCut,
    HighCut,
}

impl Biquad {
    pub(crate) fn new(shape: Shape, hz: f32, db: f32, rate: u32) -> Self {
        let a = 10f32.powf(db / 40.0);
        let w = 2.0 * PI * (hz / rate as f32).min(0.49);
        let (sin, cos) = w.sin_cos();
        let (b, a2) = match shape {
            Shape::Peak => {
                let alpha = sin / (2.0 * 0.7);
                (
                    [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
                    [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
                )
            }
            Shape::LowCut | Shape::HighCut => {
                let alpha = sin / 2f32.sqrt();
                let (edge, mid) = if matches!(shape, Shape::LowCut) {
                    ((1.0 + cos) / 2.0, -(1.0 + cos))
                } else {
                    ((1.0 - cos) / 2.0, 1.0 - cos)
                };
                ([edge, mid, edge], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
            }
            Shape::LowShelf | Shape::HighShelf => {
                // Shelf slope S = 1.
                let alpha = sin / 2.0 * 2f32.sqrt();
                let k = 2.0 * a.sqrt() * alpha;
                let s = if matches!(shape, Shape::LowShelf) { 1.0 } else { -1.0 };
                (
                    [
                        a * ((a + 1.0) - s * (a - 1.0) * cos + k),
                        s * 2.0 * a * ((a - 1.0) - s * (a + 1.0) * cos),
                        a * ((a + 1.0) - s * (a - 1.0) * cos - k),
                    ],
                    [
                        (a + 1.0) + s * (a - 1.0) * cos + k,
                        -s * 2.0 * ((a - 1.0) + s * (a + 1.0) * cos),
                        (a + 1.0) + s * (a - 1.0) * cos - k,
                    ],
                )
            }
        };
        let n = a2[0];
        Self {
            b: b.map(|v| v / n),
            a: [a2[1] / n, a2[2] / n],
            z: [[0.0; 2]; 2],
        }
    }

    pub(crate) fn run(&mut self, ch: usize, x: f32) -> f32 {
        let z = &mut self.z[ch];
        let y = self.b[0] * x + z[0];
        z[0] = self.b[1] * x - self.a[0] * y + z[1];
        z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// One track's EQ with its filter memory.
#[derive(Clone)]
pub struct TrackEq {
    pub gains: [f32; 3],
    bands: Vec<Biquad>,
}

impl TrackEq {
    /// `gains` are low / mid / high in dB; flat bands are skipped.
    pub fn new(gains: [f32; 3], rate: u32) -> Self {
        let shapes = [
            (Shape::LowShelf, LOW_HZ),
            (Shape::Peak, MID_HZ),
            (Shape::HighShelf, HIGH_HZ),
        ];
        let bands = shapes
            .into_iter()
            .zip(gains)
            .filter(|(_, db)| *db != 0.0)
            .map(|((s, hz), db)| Biquad::new(s, hz, db, rate))
            .collect();
        Self { gains, bands }
    }

    /// Filters interleaved stereo in place.
    pub fn process(&mut self, buf: &mut [f32]) {
        for b in &mut self.bands {
            for f in buf.as_chunks_mut::<2>().0 {
                f[0] = b.run(0, f[0]);
                f[1] = b.run(1, f[1]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Steady-state gain in dB of a sine at `hz` through `eq`.
    fn gain_db(gains: [f32; 3], hz: f32) -> f32 {
        let rate = 48_000;
        let mut eq = TrackEq::new(gains, rate);
        let n = rate as usize; // one second; measure the second half
        let mut buf: Vec<f32> = (0..n)
            .flat_map(|i| {
                let v = (2.0 * PI * hz * i as f32 / rate as f32).sin() * 0.25;
                [v, v]
            })
            .collect();
        let rms = |b: &[f32]| (b.iter().map(|v| v * v).sum::<f32>() / b.len() as f32).sqrt();
        let before = rms(&buf[n..]);
        eq.process(&mut buf);
        20.0 * (rms(&buf[n..]) / before).log10()
    }

    #[test]
    fn bands_boost_and_cut_their_own_frequencies() {
        assert!(gain_db([0.0; 3], 1000.0).abs() < 0.01, "flat is transparent");
        assert!(
            (gain_db([12.0, 0.0, 0.0], 40.0) - 12.0).abs() < 0.5,
            "low shelf boosts the bass"
        );
        assert!(gain_db([12.0, 0.0, 0.0], 8000.0).abs() < 0.5, "and leaves the treble");
        assert!(
            (gain_db([0.0, -9.0, 0.0], 1000.0) + 9.0).abs() < 0.3,
            "mid cut at its centre"
        );
        assert!(gain_db([0.0, -9.0, 0.0], 60.0).abs() < 0.5, "mid leaves the bass");
        assert!((gain_db([0.0, 0.0, 6.0], 15_000.0) - 6.0).abs() < 0.5, "high shelf");
        assert!(gain_db([0.0, 0.0, 6.0], 100.0).abs() < 0.3);
    }
}
