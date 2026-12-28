//! A track's filters, gate, de-esser, echo and reverb, on interleaved stereo.

use crate::dynamics::coef;
use crate::eq::{Biquad, Shape};
use yarumi_timeline::TrackFx;

/// Loud sound above this makes the de-esser turn the track down.
const ESS_HZ: f32 = 5500.0;
/// How long an echo or reverb can still be heard after its track's last sound, in seconds.
pub(crate) const TAIL_S: i64 = 8;
/// Of each echo, how much comes back again.
const FEEDBACK: f32 = 0.45;

/// Moves `level` towards the louder channel, at once when it rises.
fn follow(level: &mut f32, frame: &[f32; 2], release: f32) -> f32 {
    let peak = frame[0].abs().max(frame[1].abs());
    *level = if peak > *level {
        peak
    } else {
        *level + release * (peak - *level)
    };
    20.0 * level.max(1e-9).log10()
}

#[derive(Clone)]
struct Delay {
    buf: Vec<f32>,
    at: usize,
}

impl Delay {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)],
            at: 0,
        }
    }

    fn out(&self) -> f32 {
        self.buf[self.at]
    }

    fn push(&mut self, v: f32) {
        // Values this small slow the processor down and cannot be heard.
        self.buf[self.at] = if v.abs() < 1e-15 { 0.0 } else { v };
        self.at = (self.at + 1) % self.buf.len();
    }
}

/// One channel of a Schroeder reverb: four damped combs side by side, then two all-passes.
#[derive(Clone)]
struct Room {
    combs: Vec<(Delay, f32)>,
    passes: Vec<Delay>,
}

impl Room {
    /// `spread` samples (at 44.1 kHz) longer, so that the two channels differ.
    fn new(rate: u32, spread: usize) -> Self {
        let delay = |n: usize| Delay::new((n + spread) * rate as usize / 44_100);
        Self {
            combs: [1116, 1188, 1277, 1356].map(|n| (delay(n), 0.0)).to_vec(),
            passes: [556, 225].map(delay).to_vec(),
        }
    }

    fn run(&mut self, x: f32) -> f32 {
        let mut y = 0.0;
        for (d, low) in &mut self.combs {
            let o = d.out();
            *low += 0.7 * (o - *low);
            d.push(x * 0.25 + *low * 0.84);
            y += o;
        }
        for d in &mut self.passes {
            let o = d.out();
            d.push(y + o * 0.5);
            y = o - y * 0.5;
        }
        y
    }
}

#[derive(Clone)]
pub struct Effects {
    pub settings: TrackFx,
    cuts: Vec<Biquad>,
    ess: Biquad,
    gate_level: f32,
    gate_gain: f32,
    ess_level: f32,
    release: f32,
    open: f32,
    close: f32,
    echo: Option<[Delay; 2]>,
    room: Option<[Room; 2]>,
}

impl Effects {
    pub fn new(fx: TrackFx, rate: u32) -> Self {
        let mut cuts = Vec::new();
        if fx.low_cut > 0.0 {
            cuts.push(Biquad::new(Shape::LowCut, fx.low_cut as f32, 0.0, rate));
        }
        if fx.high_cut > 0.0 {
            cuts.push(Biquad::new(Shape::HighCut, fx.high_cut as f32, 0.0, rate));
        }
        let echo = Delay::new((fx.echo_ms * 0.001 * rate as f64) as usize);
        Self {
            settings: fx,
            cuts,
            ess: Biquad::new(Shape::LowCut, ESS_HZ, 0.0, rate),
            gate_level: 0.0,
            gate_gain: 1.0,
            ess_level: 0.0,
            release: coef(60.0, rate),
            open: coef(1.0, rate),
            close: coef(40.0, rate),
            echo: (fx.echo > 0.0).then(|| [echo.clone(), echo]),
            room: (fx.reverb > 0.0).then(|| [Room::new(rate, 0), Room::new(rate, 23)]),
        }
    }

    /// Continues what the same track sounded like with other settings, as far as it still fits.
    pub fn take_memory(&mut self, old: Effects) {
        (self.gate_level, self.gate_gain, self.ess_level) = (old.gate_level, old.gate_gain, old.ess_level);
        if old.settings.echo_ms == self.settings.echo_ms && self.echo.is_some() && old.echo.is_some() {
            self.echo = old.echo;
        }
        if self.room.is_some() && old.room.is_some() {
            self.room = old.room;
        }
    }

    /// Cuts and gate, which come before the EQ and the compressor.
    pub fn clean(&mut self, buf: &mut [f32]) {
        for f in buf.as_chunks_mut::<2>().0 {
            for b in &mut self.cuts {
                *f = [b.run(0, f[0]), b.run(1, f[1])];
            }
            if self.settings.gate_db < 0.0 {
                let open = follow(&mut self.gate_level, f, self.release) >= self.settings.gate_db as f32;
                let (goal, k) = if open { (1.0, self.open) } else { (0.0, self.close) };
                self.gate_gain += k * (goal - self.gate_gain);
                *f = f.map(|v| v * self.gate_gain);
            }
        }
    }

    /// De-esser, echo and reverb, which come after them.
    pub fn finish(&mut self, buf: &mut [f32]) {
        let fx = self.settings;
        for f in buf.as_chunks_mut::<2>().0 {
            if fx.deess_db < 0.0 {
                let high = [self.ess.run(0, f[0]), self.ess.run(1, f[1])];
                let over = (follow(&mut self.ess_level, &high, self.release) - fx.deess_db as f32).max(0.0);
                // Four to one, on all of the sound for that moment: taking the high part out alone would leave
                // it, as a filter shifts its phase.
                let g = 10f32.powf(-over * 0.75 / 20.0);
                *f = f.map(|v| v * g);
            }
            if let Some(echo) = &mut self.echo {
                for (v, d) in f.iter_mut().zip(echo) {
                    let o = d.out();
                    d.push(*v + o * FEEDBACK);
                    *v += o * fx.echo as f32 / 100.0;
                }
            }
            if let Some(room) = &mut self.room {
                for (v, r) in f.iter_mut().zip(room) {
                    *v += r.run(*v) * fx.reverb as f32 / 100.0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn tone(hz: f32, level: f32, n: usize) -> Vec<f32> {
        let v = |i: usize| (std::f32::consts::TAU * hz * i as f32 / RATE as f32).sin() * level;
        (0..n).flat_map(|i| [v(i), v(i)]).collect()
    }

    /// What is left of a tone after half a second, in dB.
    fn left(fx: TrackFx, hz: f32, level: f32) -> f32 {
        let rms = |b: &[f32]| (b.iter().map(|v| v * v).sum::<f32>() / b.len() as f32).sqrt();
        let mut buf = tone(hz, level, RATE as usize);
        let before = rms(&buf[RATE as usize..]);
        let mut e = Effects::new(fx, RATE);
        e.clean(&mut buf);
        e.finish(&mut buf);
        20.0 * (rms(&buf[RATE as usize..]) / before).max(1e-9).log10()
    }

    #[test]
    fn cuts_gate_and_deesser_turn_down_only_what_they_are_for() {
        let off = TrackFx::default();
        assert_eq!(left(off, 1000.0, 0.5), 0.0, "off is transparent");
        let low = TrackFx { low_cut: 100.0, ..off };
        assert!((left(low, 100.0, 0.5) + 3.0).abs() < 0.2 && left(low, 25.0, 0.5) < -20.0);
        assert!(left(low, 2000.0, 0.5).abs() < 0.1);
        let high = TrackFx {
            high_cut: 5000.0,
            ..off
        };
        assert!(left(high, 18_000.0, 0.5) < -20.0 && left(high, 300.0, 0.5).abs() < 0.1);
        let gate = TrackFx { gate_db: -40.0, ..off };
        assert!(left(gate, 500.0, 0.001) < -60.0 && left(gate, 500.0, 0.1).abs() < 0.1);
        let deess = TrackFx { deess_db: -30.0, ..off };
        assert!(left(deess, 9000.0, 0.5) < -10.0 && left(deess, 300.0, 0.5).abs() < 0.3);
    }

    #[test]
    fn echo_repeats_and_reverb_dies_away() {
        let click = |fx| {
            let mut buf = vec![0.0; RATE as usize * 2 * TAIL_S as usize];
            (buf[0], buf[1]) = (1.0, 1.0);
            Effects::new(fx, RATE).finish(&mut buf);
            buf
        };
        let off = TrackFx::default();
        let echo = click(TrackFx {
            echo_ms: 250.0,
            echo: 50.0,
            ..off
        });
        assert_eq!(echo[24_000], 0.5, "a quarter of a second later");
        assert!((echo[48_000] - 0.225).abs() < 1e-6);
        let room = click(TrackFx { reverb: 100.0, ..off });
        let peak = |s: &[f32]| s.iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(peak(&room[4000..48_000]) > 0.01);
        assert!(
            peak(&room[room.len() - 9600..]) < 1e-4,
            "nothing is cut off at the end of the tail"
        );
        assert!(room.iter().all(|v| v.abs() <= 1.0));
        assert_ne!(
            room[6001..9001].iter().step_by(2).sum::<f32>(),
            room[6000..9000].iter().step_by(2).sum::<f32>()
        );
    }
}
