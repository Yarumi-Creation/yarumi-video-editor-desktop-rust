//! Dynamics: a per-track feed-forward compressor and a master peak limiter, both stereo-linked and run
//! on interleaved stereo f32.

/// Compressor settings (dB, ms). A ratio of 1 means off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompSettings {
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
}

impl CompSettings {
    pub fn is_off(&self) -> bool {
        self.ratio <= 1.0 && self.makeup_db == 0.0
    }
}

/// One-pole smoothing coefficient for a time constant of `ms` at `rate`.
pub(crate) fn coef(ms: f32, rate: u32) -> f32 {
    1.0 - (-1.0 / (ms.max(0.01) * 0.001 * rate as f32)).exp()
}

/// Hard-knee compressor. The detected peak level is smoothed with the attack and release times, and
/// the gain follows the static curve of that level.
#[derive(Clone)]
pub struct Compressor {
    pub settings: CompSettings,
    attack: f32,
    release: f32,
    /// Smoothed peak level (linear).
    level: f32,
    /// Gain reduction in dB at the last sample.
    reduction: f32,
}

impl Compressor {
    pub fn new(settings: CompSettings, rate: u32) -> Self {
        Self {
            settings,
            attack: coef(settings.attack_ms, rate),
            release: coef(settings.release_ms, rate),
            level: 0.0,
            reduction: 0.0,
        }
    }

    /// Clears the envelope (after a seek).
    pub fn reset(&mut self) {
        self.level = 0.0;
        self.reduction = 0.0;
    }

    /// Continues from another compressor's envelope.
    pub fn take_envelope(&mut self, other: &Compressor) {
        self.level = other.level;
        self.reduction = other.reduction;
    }

    /// Gain reduction in dB at the end of the last `process`.
    pub fn reduction_db(&self) -> f32 {
        self.reduction
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        let s = self.settings;
        let slope = 1.0 - 1.0 / s.ratio.max(1.0);
        for fr in buf.as_chunks_mut::<2>().0 {
            let peak = fr[0].abs().max(fr[1].abs());
            let k = if peak > self.level { self.attack } else { self.release };
            self.level += k * (peak - self.level);
            self.reduction = ((20.0 * self.level.max(1e-9).log10()) - s.threshold_db).max(0.0) * slope;
            let g = 10f32.powf((s.makeup_db - self.reduction) / 20.0);
            fr[0] *= g;
            fr[1] *= g;
        }
    }
}

/// Peak limiter with instant attack (so the output never exceeds the ceiling) and a 50 ms release.
// shortcut: no look-ahead, so very fast transients are flattened rather than ducked smoothly; add a
// look-ahead delay if limiting artifacts are audible on percussive material.
#[derive(Clone)]
pub struct Limiter {
    ceiling: f32,
    release: f32,
    gain: f32,
}

/// Master limiter ceiling.
pub const LIMITER_CEILING_DB: f32 = -1.0;

impl Limiter {
    pub fn new(rate: u32) -> Self {
        Self {
            ceiling: 10f32.powf(LIMITER_CEILING_DB / 20.0),
            release: coef(50.0, rate),
            gain: 1.0,
        }
    }

    pub fn reset(&mut self) {
        self.gain = 1.0;
    }

    pub fn process(&mut self, buf: &mut [f32]) {
        for fr in buf.as_chunks_mut::<2>().0 {
            let peak = fr[0].abs().max(fr[1].abs());
            let need = if peak > self.ceiling { self.ceiling / peak } else { 1.0 };
            self.gain = if need < self.gain {
                need
            } else {
                self.gain + self.release * (need - self.gain)
            };
            fr[0] *= self.gain;
            fr[1] *= self.gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn sine(db: f32, secs: f32) -> Vec<f32> {
        let a = 10f32.powf(db / 20.0);
        (0..(secs * RATE as f32) as usize)
            .flat_map(|i| {
                let v = a * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / RATE as f32).sin();
                [v, v]
            })
            .collect()
    }

    /// Peak in dBFS over the last 0.1 s.
    fn tail_db(buf: &[f32]) -> f32 {
        let n = (RATE as usize / 10) * 2;
        20.0 * buf[buf.len() - n..].iter().fold(0f32, |m, v| m.max(v.abs())).log10()
    }

    #[test]
    fn compressor_follows_the_static_curve() {
        let s = CompSettings {
            threshold_db: -20.0,
            ratio: 4.0,
            attack_ms: 5.0,
            release_ms: 100.0,
            makeup_db: 0.0,
        };
        // A constant level 14 dB over the threshold at 4:1 leaves 3.5 dB over: -16.5 dBFS.
        let mut b = vec![10f32.powf(-6.0 / 20.0); RATE as usize * 2];
        Compressor::new(s, RATE).process(&mut b);
        assert!((tail_db(&b) + 16.5).abs() < 0.01, "{}", tail_db(&b));
        // A sine is compressed too (a little less: the smoothed detector sits below its peaks).
        let mut b = sine(-6.0, 1.0);
        Compressor::new(s, RATE).process(&mut b);
        assert!((-17.0..-15.0).contains(&tail_db(&b)), "{}", tail_db(&b));
        // Below the threshold: untouched; makeup adds its gain.
        let mut b = sine(-30.0, 0.5);
        Compressor::new(s, RATE).process(&mut b);
        assert!((tail_db(&b) + 30.0).abs() < 0.05, "{}", tail_db(&b));
        let mut b = sine(-30.0, 0.5);
        Compressor::new(CompSettings { makeup_db: 6.0, ..s }, RATE).process(&mut b);
        assert!((tail_db(&b) + 24.0).abs() < 0.05, "{}", tail_db(&b));
    }

    #[test]
    fn limiter_never_exceeds_the_ceiling_and_leaves_quiet_audio_alone() {
        let ceiling = 10f32.powf(LIMITER_CEILING_DB / 20.0);
        let mut loud = sine(6.0, 0.5);
        Limiter::new(RATE).process(&mut loud);
        assert!(loud.iter().all(|v| v.abs() <= ceiling + 1e-6));
        assert!(
            tail_db(&loud) > LIMITER_CEILING_DB - 0.5,
            "limited, not silenced: {}",
            tail_db(&loud)
        );
        let quiet = sine(-12.0, 0.2);
        let mut b = quiet.clone();
        Limiter::new(RATE).process(&mut b);
        assert_eq!(b, quiet);
    }
}
