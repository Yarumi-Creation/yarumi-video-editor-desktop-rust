//! Ties between layers beyond parenting: a layer that points at another one, a chain of two layers that bends to
//! reach one, and a layer that moves along another one's outline.

use crate::anim::Prop;
use crate::edit::EditError;
use crate::layer::{Placement, turn};
use crate::model::{Clip, Mask, MaskShape, Sequence};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use yarumi_core::ClipId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TieKind {
    /// Its right-hand side points at the target; its rotation is added.
    LookAt,
    /// Its parent and that one's parent turn so that this layer gets to the target (inverse kinematics).
    Reach,
    /// It sits on the outline of the target's mask.
    Outline,
}

impl TieKind {
    pub const ALL: [Self; 3] = [Self::LookAt, Self::Reach, Self::Outline];

    pub fn name(self) -> &'static str {
        match self {
            Self::LookAt => "Look at",
            Self::Reach => "Reach",
            Self::Outline => "Outline",
        }
    }
}

/// How a flat layer follows `target`, as strongly as `Prop::Tie` says. Ignored for layers in space and when the target
/// no longer exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tie {
    pub kind: TieKind,
    pub target: ClipId,
    /// `Reach`: the joint bends to the other side. `Outline`: the layer turns with the outline.
    #[serde(default)]
    pub on: bool,
}

type Point = (f64, f64);

/// Degrees clockwise from a to b.
fn heading(a: Point, b: Point) -> Option<f64> {
    let (x, y) = (b.0 - a.0, b.1 - a.1);
    (x.hypot(y) > 1e-9).then(|| y.atan2(x).to_degrees())
}

/// From one angle to the other by the shorter way.
fn mix_angle(a: f64, b: f64, t: f64) -> f64 {
    a + ((b - a + 180.0).rem_euclid(360.0) - 180.0) * t
}

/// The point at `t` (0..1, going round) of the mask's outline by length, and the direction there; in the clip's frame.
fn on_outline(m: &Mask, w: f64, h: f64, t: f64) -> Option<(Point, f64)> {
    const ROUND: usize = 128;
    let shape: Vec<[f32; 2]> = match m.shape {
        MaskShape::Rectangle => vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        MaskShape::Ellipse => (0..ROUND)
            .map(|i| {
                let (s, c) = (i as f32 / ROUND as f32 * std::f32::consts::TAU).sin_cos();
                [0.5 + s / 2.0, 0.5 - c / 2.0]
            })
            .collect(),
        MaskShape::Freeform(o) => o.polygon(),
    };
    let at = |p: &[f32; 2]| {
        let x = m.x + (p[0] - 0.5) * m.width;
        let y = m.y + (p[1] - 0.5) * m.height;
        ((x as f64 / 100.0 - 0.5) * w, (y as f64 / 100.0 - 0.5) * h)
    };
    let points: Vec<Point> = shape.iter().map(at).collect();
    let edges = || (0..points.len()).map(|i| (points[i], points[(i + 1) % points.len()]));
    let long = |(a, b): (Point, Point)| (b.0 - a.0).hypot(b.1 - a.1);
    let mut left = t.rem_euclid(1.0) * edges().map(long).sum::<f64>();
    let mut last = None;
    for (a, b) in edges() {
        let l = long((a, b));
        let Some(dir) = heading(a, b) else { continue };
        let f = (left / l).min(1.0);
        last = Some(((a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f), dir));
        if left < l {
            break;
        }
        left -= l;
    }
    last
}

impl Sequence {
    fn anchor(&self, c: &Clip, frame: i64) -> Point {
        (self.param(c, Prop::AnchorX, frame), self.param(c, Prop::AnchorY, frame))
    }

    /// Where the clip's anchor is when it is placed at `p`.
    pub fn joint(&self, c: &Clip, p: Placement, frame: i64) -> Point {
        let a = self.anchor(c, frame);
        let (x, y) = turn(a.0 * p.scale, a.1 * p.scale, p.rotation);
        (p.x + x, p.y + y)
    }

    fn tie_of<'a>(&'a self, c: &Clip) -> Option<(Tie, &'a Clip)> {
        let tie = c.layer.tie.filter(|_| !c.layer.space)?;
        Some((tie, self.clip(tie.target)?))
    }

    /// The two layers that turn for `hand` to reach something: the upper and the lower one.
    fn arm(&self, hand: &Clip) -> Option<(&Clip, &Clip)> {
        let lower = self.parent_of(hand)?;
        Some((self.parent_of(lower)?, lower))
    }

    /// The reaching layer that turns `c`.
    fn hand_of(&self, c: &Clip) -> Option<&Clip> {
        let reaches = |h: &&Clip| h.layer.tie.is_some_and(|t| t.kind == TieKind::Reach) && !h.layer.space;
        let turns = |h: &&Clip| self.arm(h).is_some_and(|(u, l)| u.id == c.id || l.id == c.id);
        self.tracks.iter().flat_map(|t| &t.clips).filter(reaches).find(turns)
    }

    /// Placement of `clip` at `frame` with parents and ties applied.
    pub fn placement(&self, clip: &Clip, frame: i64) -> Placement {
        self.placed(clip, frame, &mut HashMap::new())
    }

    fn placed(&self, c: &Clip, frame: i64, seen: &mut HashMap<ClipId, Placement>) -> Placement {
        if let Some(p) = seen.get(&c.id) {
            return *p;
        }
        let p = |prop| self.param(c, prop, frame);
        let (own_scale, own_rotation) = (p(Prop::Scale) / 100.0, p(Prop::Rotation));
        let mut at = (p(Prop::PosX), p(Prop::PosY));
        let (mut scale, mut rotation) = (own_scale, own_rotation);
        // Commands refuse loops; a damaged project file finds this layer unmoved here instead of hanging.
        let ends = Placement {
            x: at.0,
            y: at.1,
            scale,
            rotation,
        };
        seen.insert(c.id, ends);
        if let Some(parent) = self.parent_of(c) {
            let parent = self.placed(parent, frame, seen);
            let (x, y) = turn(at.0 * parent.scale, at.1 * parent.scale, parent.rotation);
            at = (parent.x + x, parent.y + y);
            if !c.layer.own_size {
                scale *= parent.scale;
            }
            if !c.layer.own_turn {
                rotation += parent.rotation;
            }
        }
        if let Some(hand) = self.hand_of(c).filter(|_| !c.layer.space)
            && let Some((bent, strength)) = self.bent(c, hand, at, scale, frame, seen)
        {
            rotation = mix_angle(rotation, bent, strength);
        }
        if let Some((tie, target)) = self.tie_of(c) {
            let strength = p(Prop::Tie) / 100.0;
            match tie.kind {
                TieKind::Reach => {}
                TieKind::LookAt => {
                    let there = self.placed(target, frame, seen);
                    if let Some(to) = heading(at, self.joint(target, there, frame)) {
                        rotation = mix_angle(rotation, to + own_rotation, strength);
                    }
                }
                TieKind::Outline => {
                    let along = p(Prop::Along) / 100.0;
                    let (w, h) = (self.width as f64, self.height as f64);
                    let mask = self.masks_at(target, frame).first().map(|m| m.1);
                    if let Some((q, dir)) = mask.and_then(|m| on_outline(&m, w, h, along)) {
                        let there = self.placed(target, frame, seen);
                        let (x, y) = turn(q.0 * there.scale, q.1 * there.scale, there.rotation);
                        let to = (there.x + x, there.y + y);
                        at = (at.0 + (to.0 - at.0) * strength, at.1 + (to.1 - at.1) * strength);
                        if tie.on {
                            rotation = mix_angle(rotation, dir + there.rotation + own_rotation, strength);
                        }
                    }
                }
            }
        }
        let a = self.anchor(c, frame);
        let (ax, ay) = turn(a.0 * scale, a.1 * scale, rotation);
        let out = Placement {
            x: at.0 - ax,
            y: at.1 - ay,
            scale,
            rotation,
        };
        seen.insert(c.id, out);
        out
    }

    /// The rotation that `c`, one of the two layers above `hand`, needs for `hand` to reach its target, and how strongly.
    /// `at` and `scale` are those of `c`.
    fn bent(
        &self,
        c: &Clip,
        hand: &Clip,
        at: Point,
        scale: f64,
        frame: i64,
        seen: &mut HashMap<ClipId, Placement>,
    ) -> Option<(f64, f64)> {
        let (tie, target) = self.tie_of(hand)?;
        let (upper, lower) = self.arm(hand)?;
        let there = self.placed(target, frame, seen);
        let goal = self.joint(target, there, frame);
        let (shoulder, size) = if c.id == upper.id {
            (at, scale)
        } else {
            let p = self.placed(upper, frame, seen);
            (self.joint(upper, p, frame), p.scale)
        };
        // The bones as they lie in their own layers, from joint to joint.
        let bone = |from: &Clip, to: &Clip, size: f64| {
            let a = self.anchor(from, frame);
            let x = self.param(to, Prop::PosX, frame) - a.0;
            let y = self.param(to, Prop::PosY, frame) - a.1;
            Some((x.hypot(y) * size, heading((0.0, 0.0), (x, y))?))
        };
        let (a, a_rest) = bone(upper, lower, size)?;
        let own = self.param(lower, Prop::Scale, frame) / 100.0;
        let (b, b_rest) = bone(lower, hand, if lower.layer.own_size { own } else { own * size })?;
        if a < 1e-9 || b < 1e-9 {
            return None;
        }
        let far = (goal.0 - shoulder.0).hypot(goal.1 - shoulder.1);
        // Out of reach it is stretched out towards the target.
        let d = far.clamp((a - b).abs(), a + b);
        let to = heading(shoulder, goal)?;
        let bend = if d < 1e-9 {
            0.0
        } else {
            let cos = (a * a + d * d - b * b) / (2.0 * a * d);
            cos.clamp(-1.0, 1.0).acos().to_degrees()
        };
        let first = to + if tie.on { bend } else { -bend };
        let strength = self.param(hand, Prop::Tie, frame) / 100.0;
        if c.id == upper.id {
            return Some((first - a_rest, strength));
        }
        let (x, y) = turn(a, 0.0, first);
        let elbow = (shoulder.0 + x, shoulder.1 + y);
        let (x, y) = turn(d, 0.0, to);
        let end = (shoulder.0 + x, shoulder.1 + y);
        Some((heading(elbow, end)? - b_rest, strength))
    }

    /// The layers whose placement decides that of `id`.
    fn needs(&self, id: ClipId) -> Vec<ClipId> {
        let Some(c) = self.clip(id) else { return Vec::new() };
        let tied = c.layer.tie.filter(|t| t.kind != TieKind::Reach);
        let reached = self.hand_of(c).and_then(|h| h.layer.tie);
        let all = [c.layer.parent, tied.map(|t| t.target), reached.map(|t| t.target)];
        all.into_iter().flatten().collect()
    }

    /// Whether `clip` is `target` or follows it, directly or through other layers.
    pub fn follows(&self, clip: ClipId, target: ClipId) -> bool {
        let (mut seen, mut left) = (Vec::new(), vec![clip]);
        while let Some(id) = left.pop() {
            if id == target {
                return true;
            }
            if !seen.contains(&id) {
                seen.push(id);
                left.extend(self.needs(id));
            }
        }
        false
    }

    /// Refuses a state in which a layer around `clip` follows itself.
    pub(crate) fn check_loops(&self, clip: ClipId) -> Result<(), EditError> {
        let mut around = vec![clip];
        if let Some((u, l)) = self.clip(clip).and_then(|c| self.arm(c)) {
            around.extend([u.id, l.id]);
        }
        let itself = |id: &ClipId| self.needs(*id).into_iter().any(|n| self.follows(n, *id));
        if around.iter().any(itself) {
            return Err(EditError::Invalid(
                "that layer already follows this one, so they would chase each other".into(),
            ));
        }
        Ok(())
    }

    /// Ties `clip` to another layer, or unties it.
    pub(crate) fn set_tie(&mut self, clip: ClipId, tie: Option<Tie>) -> Result<(), EditError> {
        self.layer_pair(clip, tie.map(|t| t.target))?;
        let c = self.clip(clip).ok_or(EditError::ClipNotFound)?;
        if c.layer.tie == tie {
            return Err(EditError::NoOp);
        }
        if tie.is_some_and(|t| t.kind == TieKind::Reach) && self.arm(c).is_none() {
            return Err(EditError::Invalid(
                "Reach turns the layer's parent and the parent of that, so give it both first".into(),
            ));
        }
        let (t, i) = self.find_clip(clip).ok_or(EditError::ClipNotFound)?;
        self.tracks[t].clips[i].layer.tie = tie;
        self.check_loops(clip)
    }

    /// Whether `clip` keeps its own rotation and size instead of taking its parent's as well. Without keyframes it
    /// stays as it looks at `frame`.
    pub(crate) fn set_inherit(
        &mut self,
        clip: ClipId,
        own_turn: bool,
        own_size: bool,
        frame: i64,
    ) -> Result<(), EditError> {
        let c = self.clip(clip).ok_or(EditError::ClipNotFound)?;
        if (c.layer.own_turn, c.layer.own_size) == (own_turn, own_size) {
            return Err(EditError::NoOp);
        }
        let parent = self.parent_of(c).map(|p| self.placement(p, frame));
        let (t, i) = self.find_clip(clip).ok_or(EditError::ClipNotFound)?;
        let layer = self.tracks[t].clips[i].layer;
        let c = &mut self.tracks[t].clips[i];
        if let Some(p) = parent {
            let turned = own_turn as i32 - layer.own_turn as i32;
            let sized = own_size as i32 - layer.own_size as i32;
            for (prop, sum, factor) in [
                (Prop::Rotation, p.rotation * turned as f64, 1.0),
                (Prop::Scale, 0.0, p.scale.powi(sized)),
            ] {
                let v = c.params.get_mut(prop);
                let new = v.value * factor + sum;
                if v.is_still() && new.is_finite() {
                    let (lo, hi) = prop.range();
                    v.value = new.clamp(lo, hi);
                }
            }
        }
        (c.layer.own_turn, c.layer.own_size) = (own_turn, own_size);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EditCommand, Editor, TrackKind};
    use yarumi_core::{AssetId, FrameRate};

    fn comp(at: &[(f64, f64)]) -> (Editor, Vec<ClipId>) {
        let mut s = Sequence::composition("C", FrameRate::fps(30), 1000, 1000, 100);
        let mut ids = Vec::new();
        for (x, y) in at {
            let id = s.push_track(TrackKind::Video);
            let t = s.track_index(id).unwrap();
            let mut c = Clip::new(AssetId::new(), "L", 0, 100, None);
            (c.params.pos_x.value, c.params.pos_y.value) = (*x, *y);
            ids.push(c.id);
            s.tracks[t].clips.push(c);
        }
        (Editor::new(s), ids)
    }

    fn parent(ed: &mut Editor, clip: ClipId, parent: ClipId) -> Result<(), EditError> {
        ed.execute(EditCommand::SetParent {
            clip,
            parent: Some(parent),
            frame: 0,
        })
    }

    fn tie(ed: &mut Editor, clip: ClipId, kind: TieKind, target: ClipId, on: bool) -> Result<(), EditError> {
        let tie = Some(Tie { kind, target, on });
        ed.execute(EditCommand::SetTie { clip, tie })
    }

    fn set(ed: &mut Editor, clip: ClipId, prop: Prop, value: f64) {
        let mut s = ed.sequence().clone();
        let (t, i) = s.find_clip(clip).unwrap();
        s.tracks[t].clips[i].params.get_mut(prop).value = value;
        *ed = Editor::new(s);
    }

    fn at(ed: &Editor, id: ClipId) -> Placement {
        let s = ed.sequence();
        s.placement(s.clip(id).unwrap(), 0)
    }

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6, "{a} is not {b}");
    }

    #[test]
    fn an_arm_reaches_its_target() {
        // Shoulder, elbow and hand bent a little, and a target.
        let (mut ed, id) = comp(&[(0.0, 0.0), (100.0, 0.0), (180.0, 20.0), (60.0, 90.0)]);
        let [shoulder, elbow, hand, target] = id[..] else {
            panic!()
        };
        assert!(tie(&mut ed, hand, TieKind::Reach, target, false).is_err());
        parent(&mut ed, elbow, shoulder).unwrap();
        parent(&mut ed, hand, elbow).unwrap();
        near(at(&ed, hand).x, 180.0);
        tie(&mut ed, hand, TieKind::Reach, target, false).unwrap();
        let reached = |ed: &Editor| {
            let (h, t) = (at(ed, hand), at(ed, target));
            near(h.x, t.x);
            near(h.y, t.y);
            at(ed, elbow)
        };
        let one = reached(&ed);
        near(one.x.hypot(one.y), 100.0);
        // Bent the other way, and with the upper layer moved, turned and scaled.
        tie(&mut ed, hand, TieKind::Reach, target, true).unwrap();
        let other = reached(&ed);
        assert!((one.x - other.x).hypot(one.y - other.y) > 50.0);
        for (p, v) in [
            (Prop::PosX, 30.0),
            (Prop::Rotation, 70.0),
            (Prop::Scale, 80.0),
            (Prop::AnchorY, 9.0),
        ] {
            set(&mut ed, shoulder, p, v);
            reached(&ed);
        }
        // Too far away: stretched towards it. No strength: as if it were not there.
        set(&mut ed, target, Prop::PosX, 5000.0);
        let (s, h) = (at(&ed, elbow), at(&ed, hand));
        assert!(h.x > s.x + 50.0 && h.x < 400.0);
        set(&mut ed, hand, Prop::Tie, 0.0);
        let bent = at(&ed, shoulder).rotation;
        near(bent, 70.0);
        // The target may not hang on the arm, and nothing may close the loop later.
        assert!(parent(&mut ed, target, hand).is_err());
        assert!(tie(&mut ed, target, TieKind::LookAt, elbow, false).is_err());
        assert!(tie(&mut ed, target, TieKind::Outline, elbow, false).is_err());
    }

    #[test]
    fn looking_and_moving_along_an_outline() {
        let (mut ed, id) = comp(&[(0.0, 0.0), (0.0, 200.0), (0.0, 0.0)]);
        tie(&mut ed, id[0], TieKind::LookAt, id[1], false).unwrap();
        near(at(&ed, id[0]).rotation, 90.0);
        set(&mut ed, id[0], Prop::Rotation, 10.0);
        near(at(&ed, id[0]).rotation, 100.0);
        assert!(parent(&mut ed, id[1], id[0]).is_err());
        // A rectangle of 400 by 200 round the middle: a quarter of the way is 300 along.
        let mask = Mask {
            shape: MaskShape::Rectangle,
            x: 50.0,
            y: 50.0,
            width: 40.0,
            height: 20.0,
            feather: 0.0,
            invert: false,
        };
        ed.execute(EditCommand::SetMask {
            clips: vec![id[1]],
            mask: Some(mask),
        })
        .unwrap();
        tie(&mut ed, id[2], TieKind::Outline, id[1], true).unwrap();
        for (along, x, y, r) in [
            (0.0, -200.0, 100.0, 0.0),
            (25.0, 100.0, 100.0, 0.0),
            (50.0, 200.0, 300.0, 180.0),
            // Backwards round the corner: 300 before the start.
            (-125.0, -100.0, 300.0, 180.0),
        ] {
            set(&mut ed, id[2], Prop::Along, along);
            let p = at(&ed, id[2]);
            near(p.x, x);
            near(p.y, y);
            near((p.rotation - r + 90.0).rem_euclid(360.0), 90.0);
        }
    }

    #[test]
    fn children_can_keep_their_own_turn_and_size() {
        let (mut ed, id) = comp(&[(0.0, 0.0), (100.0, 0.0)]);
        parent(&mut ed, id[1], id[0]).unwrap();
        set(&mut ed, id[0], Prop::Rotation, 90.0);
        set(&mut ed, id[0], Prop::Scale, 200.0);
        let before = at(&ed, id[1]);
        near(before.rotation, 90.0);
        ed.execute(EditCommand::SetInherit {
            clip: id[1],
            own_turn: true,
            own_size: true,
            frame: 0,
        })
        .unwrap();
        // It looks the same, but no longer turns or grows with the parent; it still goes where the parent takes it.
        let p = at(&ed, id[1]);
        near(p.rotation, 90.0);
        near(p.scale, 2.0);
        set(&mut ed, id[0], Prop::Rotation, 180.0);
        set(&mut ed, id[0], Prop::Scale, 100.0);
        let p = at(&ed, id[1]);
        near(p.rotation, 90.0);
        near(p.scale, 2.0);
        near(p.x, -100.0);
        // Taking the parent away leaves it where it is.
        ed.execute(EditCommand::SetParent {
            clip: id[1],
            parent: None,
            frame: 0,
        })
        .unwrap();
        let q = at(&ed, id[1]);
        near(q.x, -100.0);
        near(q.rotation, 90.0);
        near(q.scale, 2.0);
    }
}
