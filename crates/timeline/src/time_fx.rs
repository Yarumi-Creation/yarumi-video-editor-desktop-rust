//! Effects made of a layer's picture at several moments: motion blur, echo, averaging, noise reduction and time
//! displacement. How many moments is limited, so a frame never needs more than a known number of pictures.

use crate::anim::{Interp, Prop};
use crate::model::{Clip, Sequence};
use serde::{Deserialize, Serialize};
use yarumi_core::ClipId;

/// How long the picture is exposed for layers with motion blur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shutter {
    /// 360 is a whole frame.
    pub angle: u16,
    /// Where the exposure begins, from the frame's own moment; minus half the angle puts that in the middle.
    pub offset: i16,
    pub samples: u8,
}

impl Default for Shutter {
    fn default() -> Self {
        Self {
            angle: 180,
            offset: -90,
            samples: 16,
        }
    }
}

impl Shutter {
    pub const SAMPLES: std::ops::RangeInclusive<u8> = 2..=64;

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn limited(self) -> Self {
        Self {
            angle: self.angle.min(720),
            offset: self.offset.clamp(-720, 720),
            samples: self.samples.clamp(*Self::SAMPLES.start(), *Self::SAMPLES.end()),
        }
    }

    /// `n` moments over the exposure, in frames from the frame's own.
    pub fn moments(self, n: usize) -> impl Iterator<Item = f64> {
        let (angle, offset) = (self.angle as f64 / 360.0, self.offset as f64 / 360.0);
        (0..n).map(move |i| offset + angle * (i as f64 + 0.5) / n as f64)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeKind {
    /// Fading copies of earlier moments.
    Echo,
    /// The mean of the moments around.
    Average,
    /// The mean of the moments around, only where they look alike.
    Denoise,
    /// Dark places of another layer show earlier moments than light ones.
    Displace,
}

impl TimeKind {
    pub const ALL: [Self; 4] = [Self::Echo, Self::Average, Self::Denoise, Self::Displace];

    pub fn name(self) -> &'static str {
        match self {
            Self::Echo => "Echo",
            Self::Average => "Average",
            Self::Denoise => "Denoise",
            Self::Displace => "Displace",
        }
    }

    /// Most pictures it is given (on each side for the two that look both ways).
    pub fn most(self) -> u8 {
        match self {
            Self::Echo | Self::Displace => 16,
            Self::Average | Self::Denoise => 8,
        }
    }
}

/// How the copies of an echo are put together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum EchoLook {
    #[default]
    Behind,
    InFront,
    Add,
    Screen,
}

impl EchoLook {
    pub const ALL: [Self; 4] = [Self::Behind, Self::InFront, Self::Add, Self::Screen];

    pub fn name(self) -> &'static str {
        match self {
            Self::Behind => "Behind",
            Self::InFront => "In front",
            Self::Add => "Add",
            Self::Screen => "Screen",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeFx {
    pub kind: TimeKind,
    /// How many copies (echo), moments to each side (average, denoise) or steps to choose from (displace).
    pub count: u8,
    /// Frames between them.
    pub step: u8,
    /// Per cent: what is left of an echo from copy to copy, or how unlike pictures may be to be averaged.
    pub amount: u8,
    #[serde(default)]
    pub look: EchoLook,
    /// The layer whose light displaces time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<ClipId>,
}

impl TimeFx {
    pub fn new(kind: TimeKind) -> Self {
        let (count, step, amount) = match kind {
            TimeKind::Echo => (5, 3, 60),
            TimeKind::Average => (2, 1, 100),
            TimeKind::Denoise => (2, 1, 30),
            TimeKind::Displace => (12, 2, 100),
        };
        Self {
            kind,
            count,
            step,
            amount,
            look: EchoLook::Behind,
            by: None,
        }
    }

    pub fn limited(self) -> Self {
        Self {
            count: self.count.clamp(1, self.kind.most()),
            step: self.step.clamp(1, 60),
            amount: self.amount.min(100),
            ..self
        }
    }

    /// The frames whose pictures it needs at `frame`, from early to late. Outside the clip there is no picture: an
    /// echo leaves those out, the others hold the clip's first or last one.
    pub fn moments(self, clip: &Clip, frame: i64) -> Vec<i64> {
        let fx = self.limited();
        let (n, step) = (fx.count as i64, fx.step as i64);
        let last = clip.end() - 1;
        match fx.kind {
            TimeKind::Echo => {
                let all = (0..=n).rev().map(|k| frame - k * step);
                all.filter(|f| *f >= clip.start).collect()
            }
            TimeKind::Average | TimeKind::Denoise => {
                let all = (-n..=n).map(|k| frame + k * step);
                all.map(|f| f.clamp(clip.start, last)).collect()
            }
            TimeKind::Displace => {
                let all = (0..n.max(2)).rev().map(|k| frame - k * step);
                all.map(|f| f.max(clip.start)).collect()
            }
        }
    }
}

impl Sequence {
    pub fn shutter(&self) -> Shutter {
        self.comp.map(|c| c.shutter).unwrap_or_default().limited()
    }

    /// Whether a held keyframe of the clip or a layer it follows ends right after `frame`: it jumps, and does not move.
    pub fn jumps_after(&self, clip: &Clip, frame: i64) -> bool {
        let held = |c: &Clip| {
            let (a, b) = (c.source_frame(frame), c.source_frame(frame + 1));
            Prop::all().any(|p| {
                let keys = &c.params.get(p).keys;
                let next = keys.partition_point(|k| k.frame <= a);
                next > 0 && keys[next - 1].interp == Interp::Hold && keys.get(next).is_some_and(|k| k.frame <= b)
            })
        };
        let mut at = Some(clip);
        for _ in 0..32 {
            match at {
                Some(c) if held(c) => return true,
                Some(c) => at = self.parent_of(c),
                None => break,
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::Key;
    use yarumi_core::{AssetId, FrameRate};

    #[test]
    fn moments_are_limited_and_stay_in_the_clip() {
        let c = Clip::new(AssetId::new(), "c", 10, 20, None);
        let fx = |kind, count, step| TimeFx {
            count,
            step,
            ..TimeFx::new(kind)
        };
        assert_eq!(fx(TimeKind::Echo, 3, 2).moments(&c, 14), [10, 12, 14]);
        assert_eq!(fx(TimeKind::Average, 2, 1).moments(&c, 29), [27, 28, 29, 29, 29]);
        assert_eq!(fx(TimeKind::Displace, 4, 3).moments(&c, 16), [10, 10, 13, 16]);
        assert_eq!(fx(TimeKind::Denoise, 255, 0).moments(&c, 20).len(), 17);
        let s: Vec<f64> = Shutter::default().moments(2).collect();
        assert_eq!(s, [-0.125, 0.125]);
    }

    #[test]
    fn a_held_key_jumps_for_its_children_too() {
        let mut s = Sequence::composition("C", FrameRate::fps(30), 100, 100, 50);
        let mut a = Clip::new(AssetId::new(), "a", 0, 50, None);
        let key = |frame, value, interp| Key { frame, value, interp };
        a.params.get_mut(Prop::PosX).keys = vec![key(0, 0.0, Interp::Hold), key(10, 50.0, Interp::Linear)];
        let mut b = Clip::new(AssetId::new(), "b", 0, 50, None);
        b.layer.parent = Some(a.id);
        for _ in 0..2 {
            s.push_track(crate::TrackKind::Video);
        }
        s.tracks[0].clips = vec![a.clone()];
        s.tracks[1].clips = vec![b.clone()];
        assert!(s.jumps_after(&a, 9) && s.jumps_after(&b, 9));
        assert!(!s.jumps_after(&a, 8) && !s.jumps_after(&a, 10));
    }
}
