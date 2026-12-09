//! Playback clock. Position is derived from a monotonic `Instant` with exact rational math, never by
//! counting timer ticks, so the UI refresh rate cannot make playback drift.
// shortcut: video-only clock; switch the master clock to the audio device position once audio output exists.

use std::time::Instant;
use yarumi_core::FrameRate;

#[derive(Debug, Clone, Copy)]
struct Run {
    origin: Instant,
    origin_frame: i64,
    /// Playback speed multiplier; negative plays in reverse.
    speed: i64,
}

#[derive(Debug, Default)]
pub struct Transport {
    run: Option<Run>,
}

impl Transport {
    pub fn is_playing(&self) -> bool {
        self.run.is_some()
    }

    pub fn speed(&self) -> i64 {
        self.run.map_or(0, |r| r.speed)
    }

    pub fn start(&mut self, from: i64, speed: i64) {
        self.run = Some(Run {
            origin: Instant::now(),
            origin_frame: from,
            speed,
        });
    }

    pub fn stop(&mut self) {
        self.run = None;
    }

    /// J/L shuttle: pressing the same direction again doubles speed (max 8x).
    pub fn shuttle(&mut self, now_frame: i64, dir: i64) {
        let cur = self.speed();
        let speed = if cur.signum() == dir {
            (cur * 2).clamp(-8, 8)
        } else {
            dir
        };
        self.start(now_frame, speed);
    }

    /// Current frame, or `None` when stopped.
    pub fn frame(&self, rate: FrameRate) -> Option<i64> {
        let r = self.run?;
        let ns = r.origin.elapsed().as_nanos() as i128;
        let fps = rate.0;
        let frames = ns * r.speed as i128 * fps.num() as i128 / (fps.den() as i128 * 1_000_000_000);
        Some(r.origin_frame + frames as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shuttle_doubles_and_reverses() {
        let mut t = Transport::default();
        t.shuttle(0, 1);
        assert_eq!(t.speed(), 1);
        t.shuttle(0, 1);
        t.shuttle(0, 1);
        t.shuttle(0, 1);
        t.shuttle(0, 1);
        assert_eq!(t.speed(), 8);
        t.shuttle(0, -1);
        assert_eq!(t.speed(), -1);
        t.stop();
        assert_eq!(t.frame(FrameRate::fps(30)), None);
    }

    #[test]
    fn frame_starts_at_origin() {
        let mut t = Transport::default();
        t.start(42, 1);
        let f = t.frame(FrameRate::ntsc(30)).unwrap();
        assert!((42..44).contains(&f));
    }
}
