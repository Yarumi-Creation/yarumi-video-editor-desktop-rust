//! Layers in space: x to the right, y down, z away from the viewer, in sequence pixels from the middle of the frame.
//! The picture of a layer lies in its own x-y plane.

use crate::anim::Prop;
use crate::model::{Clip, Sequence};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LightKind {
    /// From everywhere alike.
    Ambient,
    /// From its place in all directions.
    #[default]
    Point,
    /// Parallel rays the way it faces, wherever it is.
    Sun,
    /// From its place, in a cone the way it faces.
    Spot,
}

impl LightKind {
    pub const ALL: [Self; 4] = [Self::Ambient, Self::Point, Self::Sun, Self::Spot];

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Ambient => "Ambient",
            Self::Point => "Point",
            Self::Sun => "Sun",
            Self::Spot => "Spot",
        }
    }
}

pub type Vec3 = [f64; 3];

pub fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Turns, scales by the same amount every way, and moves: `rows` are those of the 3 x 4 matrix.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose(pub [[f64; 4]; 3]);

impl Pose {
    pub const HERE: Self = Self([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]);

    /// Degrees: `turn` around the y axis after `tilt` around x after `roll` around z (clockwise on screen).
    pub fn new(at: Vec3, [tilt, turn, roll]: Vec3, scale: f64) -> Self {
        let sc = |d: f64| d.to_radians().sin_cos();
        let ((sx, cx), (sy, cy), (sz, cz)) = (sc(tilt), sc(turn), sc(roll));
        let r = [
            [cy * cz + sy * sx * sz, -cy * sz + sy * sx * cz, sy * cx],
            [cx * sz, cx * cz, -sx],
            [-sy * cz + cy * sx * sz, sy * sz + cy * sx * cz, cy * cx],
        ];
        Self(std::array::from_fn(|i| {
            [r[i][0] * scale, r[i][1] * scale, r[i][2] * scale, at[i]]
        }))
    }

    pub fn at(&self) -> Vec3 {
        self.0.map(|r| r[3])
    }

    /// What its axis `i` points along, as long as the scale.
    pub fn axis(&self, i: usize) -> Vec3 {
        self.0.map(|r| r[i])
    }

    pub fn scale(&self) -> f64 {
        dot(self.axis(0), self.axis(0)).sqrt()
    }

    /// Where the point `p` of its own surroundings is.
    pub fn apply(&self, p: Vec3) -> Vec3 {
        self.0.map(|r| dot([r[0], r[1], r[2]], p) + r[3])
    }

    /// This pose, given within `outer`, in the surroundings of `outer`.
    pub fn within(&self, outer: &Self) -> Self {
        let turned = |i| {
            let a = self.axis(i);
            outer.0.map(|r| dot([r[0], r[1], r[2]], a))
        };
        let (x, y, z, at) = (turned(0), turned(1), turned(2), outer.apply(self.at()));
        Self(std::array::from_fn(|i| [x[i], y[i], z[i], at[i]]))
    }

    /// The pose that undoes this one; `None` when it is scaled to nothing.
    pub fn inverse(&self) -> Option<Self> {
        let s2 = self.scale().powi(2);
        if s2 < 1e-12 {
            return None;
        }
        let at = self.at();
        Some(Self(std::array::from_fn(|i| {
            let a = self.axis(i).map(|v| v / s2);
            [a[0], a[1], a[2], -dot(a, at)]
        })))
    }

    /// Tilt, turn and roll in degrees (see `new`).
    pub fn angles(&self) -> Vec3 {
        let s = self.scale().max(1e-12);
        let r = self.0.map(|r| r.map(|v| v / s));
        let tilt = (-r[1][2]).clamp(-1.0, 1.0).asin();
        let (turn, roll) = if tilt.cos() > 1e-6 {
            (r[0][2].atan2(r[2][2]), r[1][0].atan2(r[1][1]))
        } else {
            // Straight up or down, turning and rolling are the same movement.
            ((-r[2][0]).atan2(r[0][0]), 0.0)
        };
        [tilt, turn, roll].map(f64::to_degrees)
    }
}

impl Sequence {
    fn own_pose(&self, clip: &Clip, frame: i64) -> Pose {
        let p = |prop| self.param(clip, prop, frame);
        // Depth and turns out of the plane belong to layers in space only.
        let deep = |prop| if clip.layer.space { p(prop) } else { 0.0 };
        let pose = Pose::new(
            [p(Prop::PosX), p(Prop::PosY), deep(Prop::PosZ)],
            [deep(Prop::Tilt), deep(Prop::Turn), p(Prop::Rotation)],
            p(Prop::Scale) / 100.0,
        );
        let centre = pose.apply([-p(Prop::AnchorX), -p(Prop::AnchorY), 0.0]);
        Pose(std::array::from_fn(|i| {
            let r = pose.0[i];
            [r[0], r[1], r[2], centre[i]]
        }))
    }

    /// Where the middle of `clip` is in space at `frame` and how it is turned, with every parent applied.
    pub fn pose(&self, clip: &Clip, frame: i64) -> Pose {
        let mut out = self.own_pose(clip, frame);
        let mut at = clip;
        // Commands refuse parent loops; the bound keeps a damaged project file from hanging here.
        for _ in 0..self.tracks.iter().map(|t| t.clips.len()).sum() {
            let Some(p) = self.parent_of(at) else { break };
            out = out.within(&self.own_pose(p, frame));
            at = p;
        }
        out
    }

    /// Values for `Prop::TRANSFORM_3D` that keep `clip` where it is at `frame` when it follows `parent`; `None` when that
    /// is scaled to nothing.
    pub(crate) fn pose_values(&self, clip: &Clip, parent: Option<&Clip>, frame: i64) -> Option<[f64; 7]> {
        let mut local = self.pose(clip, frame);
        if let Some(p) = parent {
            local = local.within(&self.pose(p, frame).inverse()?);
        }
        let anchor = [Prop::AnchorX, Prop::AnchorY].map(|p| clip.param(p, frame));
        let [x, y, z] = local.apply([anchor[0], anchor[1], 0.0]);
        let [tilt, turn, roll] = local.angles();
        Some([x, y, z, tilt, turn, roll, local.scale() * 100.0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: &Pose, b: &Pose) {
        let far =
            a.0.iter()
                .flatten()
                .zip(b.0.iter().flatten())
                .any(|(a, b)| (a - b).abs() > 1e-9);
        assert!(!far, "{a:?} is not {b:?}");
    }

    #[test]
    fn poses_combine_and_come_apart() {
        let a = Pose::new([10.0, -20.0, 300.0], [25.0, -130.0, 40.0], 1.5);
        let b = Pose::new([-5.0, 7.0, 11.0], [-60.0, 15.0, 200.0], 0.5);
        near(&a.within(&b).within(&b.inverse().unwrap()), &a);
        for p in [a, b, a.within(&b), Pose::new([0.0; 3], [90.0, 30.0, 0.0], 1.0)] {
            near(&Pose::new(p.at(), p.angles(), p.scale()), &p);
        }
        // Clockwise on screen, as for flat layers; turning by 90° points the right-hand side away from the viewer's
        // front.
        let near3 = |a: Vec3, b: Vec3| assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9), "{a:?} {b:?}");
        near3(
            Pose::new([0.0; 3], [0.0, 0.0, 90.0], 1.0).apply([1.0, 0.0, 0.0]),
            [0.0, 1.0, 0.0],
        );
        near3(
            Pose::new([0.0; 3], [0.0, 90.0, 0.0], 1.0).apply([1.0, 0.0, 0.0]),
            [0.0, 0.0, -1.0],
        );
        assert!(Pose::new([0.0; 3], [0.0; 3], 0.0).inverse().is_none());
    }
}
