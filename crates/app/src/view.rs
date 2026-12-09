//! Pure timeline view math: pixel <-> frame mapping, zoom, ruler ticks. No UI types here.

use yarumi_core::{FrameRate, format_timecode};

pub const MIN_PPF: f64 = 0.01;
pub const MAX_PPF: f64 = 60.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Pixels per frame.
    pub ppf: f64,
    /// Frame at the left edge of the lanes (fractional while scrolling).
    pub scroll: f64,
    /// Vertical scroll of the track area in pixels.
    pub scroll_y: f64,
    pub lane_w: f64,
    pub lane_h: f64,
}

impl Default for View {
    fn default() -> Self {
        Self {
            ppf: 4.0,
            scroll: 0.0,
            scroll_y: 0.0,
            lane_w: 1000.0,
            lane_h: 300.0,
        }
    }
}

impl View {
    pub fn x_of(&self, frame: i64) -> f64 {
        (frame as f64 - self.scroll) * self.ppf
    }

    /// Frame under pixel `x` (floor), never negative.
    pub fn frame_at(&self, x: f64) -> i64 {
        (self.scroll + x / self.ppf).floor().max(0.0) as i64
    }

    /// Frames spanned by `dx` pixels, rounded to the nearest frame.
    pub fn frames_for(&self, dx: f64) -> i64 {
        (dx / self.ppf).round() as i64
    }

    pub fn visible_frames(&self) -> (i64, i64) {
        let from = self.scroll.floor() as i64;
        (from, from + (self.lane_w / self.ppf).ceil() as i64 + 1)
    }

    /// Zooms by `factor`, keeping the frame under pixel `x` fixed.
    pub fn zoom_at(&mut self, factor: f64, x: f64) {
        let anchor = self.scroll + x / self.ppf;
        self.ppf = (self.ppf * factor).clamp(MIN_PPF, MAX_PPF);
        self.scroll = (anchor - x / self.ppf).max(0.0);
    }

    pub fn scroll_by_px(&mut self, dx: f64) {
        self.scroll = (self.scroll + dx / self.ppf).max(0.0);
    }

    /// Fits `[0, frames)` into the lane width.
    pub fn fit(&mut self, frames: i64) {
        let frames = frames.max(1) as f64;
        self.ppf = (self.lane_w * 0.95 / frames).clamp(MIN_PPF, MAX_PPF);
        self.scroll = 0.0;
    }

    /// Keeps `frame` visible, paging like a classic NLE during playback.
    pub fn follow(&mut self, frame: i64) -> bool {
        let x = self.x_of(frame);
        if x < 0.0 || x > self.lane_w * 0.97 {
            self.scroll = (frame as f64 - self.lane_w * 0.05 / self.ppf).max(0.0);
            return true;
        }
        false
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tick {
    pub x: f64,
    pub label: String,
    pub major: bool,
}

/// Ruler ticks: labelled majors at least ~90 px apart, minors between them when there is room.
pub fn ticks(view: &View, rate: FrameRate) -> Vec<Tick> {
    let fps = rate.timecode_base().max(1);
    let candidates = [
        1,
        2,
        5,
        10,
        fps,
        2 * fps,
        5 * fps,
        10 * fps,
        15 * fps,
        30 * fps,
        60 * fps,
        120 * fps,
        300 * fps,
        600 * fps,
        1800 * fps,
        3600 * fps,
    ];
    let major = candidates
        .iter()
        .copied()
        .find(|s| *s as f64 * view.ppf >= 90.0)
        .unwrap_or(7200 * fps);
    let minor = [10, 5, 4, 2]
        .iter()
        .map(|d| major / d)
        .find(|m| *m >= 1 && major % m == 0 && *m as f64 * view.ppf >= 9.0)
        .unwrap_or(major);
    let (from, to) = view.visible_frames();
    let mut out = Vec::new();
    let mut f = from.div_euclid(minor) * minor;
    while f <= to {
        if f >= 0 {
            let is_major = f % major == 0;
            out.push(Tick {
                x: view.x_of(f),
                label: if is_major {
                    format_timecode(f, rate)
                } else {
                    String::new()
                },
                major: is_major,
            });
        }
        f += minor;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_keeps_anchor_frame_fixed() {
        let mut v = View {
            ppf: 2.0,
            scroll: 100.0,
            ..View::default()
        };
        let before = v.scroll + 300.0 / v.ppf;
        v.zoom_at(2.0, 300.0);
        assert!((v.scroll + 300.0 / v.ppf - before).abs() < 1e-9);
        assert_eq!(v.ppf, 4.0);
        v.zoom_at(1e9, 0.0);
        assert_eq!(v.ppf, MAX_PPF);
    }

    #[test]
    fn frame_mapping() {
        let v = View {
            ppf: 10.0,
            scroll: 5.0,
            ..View::default()
        };
        assert_eq!(v.frame_at(0.0), 5);
        assert_eq!(v.frame_at(19.9), 6);
        assert_eq!(v.frames_for(-14.0), -1);
        assert_eq!(v.x_of(7), 20.0);
        assert_eq!(View { scroll: 0.0, ..v }.frame_at(-50.0), 0);
    }

    #[test]
    fn ticks_are_spaced_and_labelled() {
        let v = View {
            ppf: 4.0,
            scroll: 0.0,
            lane_w: 1000.0,
            ..View::default()
        };
        let t = ticks(&v, FrameRate::fps(25));
        let majors: Vec<_> = t.iter().filter(|t| t.major).collect();
        assert!(majors.windows(2).all(|w| w[1].x - w[0].x >= 90.0));
        assert_eq!(majors[0].label, "00:00:00:00");
        assert_eq!(majors[1].label, "00:00:01:00"); // 25 frames * 4 px = 100 px
        assert!(t.len() > majors.len());
    }

    #[test]
    fn follow_pages_forward() {
        let mut v = View {
            ppf: 1.0,
            scroll: 0.0,
            lane_w: 100.0,
            ..View::default()
        };
        assert!(!v.follow(50));
        assert!(v.follow(99));
        assert_eq!(v.scroll, 94.0);
    }
}
