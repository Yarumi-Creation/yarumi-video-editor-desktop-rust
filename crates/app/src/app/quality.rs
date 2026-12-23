//! Preview resolution: a fixed share of the sequence size, or Auto, which follows what playback can keep up
//! with.

use super::App;
use serde::{Deserialize, Serialize};
use slint::ComponentHandle;
use std::rc::Rc;
use yarumi_timeline::Sequence;
use yarumi_ui::{MainWindow, PreviewUi};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Quality {
    #[default]
    Auto,
    Full,
    Half,
    Quarter,
}

impl Quality {
    fn next(self) -> Self {
        match self {
            Self::Auto => Self::Full,
            Self::Full => Self::Half,
            Self::Half => Self::Quarter,
            Self::Quarter => Self::Auto,
        }
    }
}

/// Largest side of a preview picture, within what every GPU Yarumi runs on can hold in one texture.
const MAX_SIDE: u32 = 4096;

/// The sequence size divided by `div`, even, with the sequence's shape.
pub(super) fn size(seq: &Sequence, div: u32) -> (u32, u32) {
    let (w, h) = (seq.width.max(16), seq.height.max(16));
    let side = (w.max(h) / div).clamp(16, MAX_SIDE);
    let scaled = |v: u32| ((v as u64 * side as u64 / w.max(h) as u64).max(16) as u32) & !1;
    (scaled(w), scaled(h))
}

/// Slow frames in a row before Auto lowers the size: one alone is usually a file being opened.
const SLOW: u32 = 3;
/// Frames in a row with time to spare before Auto tries the next larger size.
const FAST: u32 = 60;

/// Auto's playback size: 0 = full, 1 = half, 2 = a quarter.
#[derive(Debug, Default)]
pub(super) struct AutoLevel {
    pub level: u32,
    slow: u32,
    fast: u32,
    /// Times a larger size turned out too slow; each one doubles the wait before the next try.
    failed: u32,
}

impl AutoLevel {
    /// Takes in one played frame's render time against the time a frame is shown for.
    pub fn frame(&mut self, render_ms: f64, budget_ms: f64) {
        self.slow = if render_ms > budget_ms { self.slow + 1 } else { 0 };
        // A size up takes up to twice as long (docs/BENCHMARKS.md: decoding costs the same at every size).
        self.fast = if render_ms * 2.0 < budget_ms { self.fast + 1 } else { 0 };
        if self.slow >= SLOW && self.level < 2 {
            self.level += 1;
            self.failed = (self.failed + 1).min(6);
            self.slow = 0;
        } else if self.fast >= FAST << self.failed && self.level > 0 {
            self.level -= 1;
            self.fast = 0;
        }
    }
}

impl App {
    /// Picture size for the program monitor right now.
    pub(super) fn preview_size(&self, seq: &Sequence) -> (u32, u32) {
        size(seq, self.preview_div())
    }

    fn preview_div(&self) -> u32 {
        match self.settings.preview_quality {
            Quality::Full => 1,
            Quality::Half => 2,
            Quality::Quarter => 4,
            Quality::Auto if self.transport.is_playing() => 1 << self.auto_level.level,
            Quality::Auto => 1,
        }
    }

    pub(super) fn show_quality(&self, ui: &MainWindow) {
        let share = match self.preview_div() {
            1 => "Full",
            2 => "1/2",
            _ => "1/4",
        };
        ui.global::<PreviewUi>().set_quality(
            match self.settings.preview_quality {
                Quality::Auto => format!("Auto · {share}"),
                _ => share.to_string(),
            }
            .into(),
        );
    }

    fn next_quality(&mut self) {
        self.settings.preview_quality = self.settings.preview_quality.next();
        self.auto_level = AutoLevel::default();
        self.save_settings();
        self.refresh();
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let a = app.clone();
    ui.global::<PreviewUi>()
        .on_next_quality(move || a.borrow_mut().next_quality());
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_core::FrameRate;

    #[test]
    fn sizes_keep_the_shape_and_stay_even() {
        let s = |w, h| Sequence::new("s", FrameRate::fps(25), w, h);
        assert_eq!(size(&s(1920, 1080), 1), (1920, 1080));
        assert_eq!(size(&s(1920, 1080), 4), (480, 270));
        assert_eq!(size(&s(1080, 1920), 2), (540, 960));
        assert_eq!(size(&s(7680, 4320), 1), (4096, 2304));
        let (w, h) = size(&s(1000, 562), 4);
        assert!(w % 2 == 0 && h % 2 == 0, "{w}x{h}");
    }

    #[test]
    fn auto_drops_when_slow_and_returns_only_with_room_to_spare() {
        let mut a = AutoLevel::default();
        let feed = |a: &mut AutoLevel, ms, n| (0..n).for_each(|_| a.frame(ms, 40.0));
        feed(&mut a, 90.0, 2);
        feed(&mut a, 10.0, 1);
        feed(&mut a, 90.0, 2);
        assert_eq!(a.level, 0, "single slow frames are not a trend");
        feed(&mut a, 90.0, 1);
        assert_eq!(a.level, 1);
        feed(&mut a, 90.0, 30);
        assert_eq!(a.level, 2, "a quarter is the lowest");
        // Borderline: in time, but a larger picture would not be.
        feed(&mut a, 25.0, 10_000);
        assert_eq!(a.level, 2, "no flicker between sizes");
        feed(&mut a, 5.0, 100);
        assert_eq!(a.level, 2, "waits longer after failing twice");
        feed(&mut a, 5.0, 200);
        assert_eq!(a.level, 1);
    }
}
