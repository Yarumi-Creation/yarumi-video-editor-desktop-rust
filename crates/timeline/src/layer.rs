//! Compositions: sequences whose tracks are layers. A layer can follow another one (parenting) and be cut
//! out by another one's picture (track matte). Everything else about a layer is an ordinary clip.

use crate::anim::Prop;
use crate::edit::EditError;
use crate::model::{Clip, Sequence, TrackKind};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use yarumi_core::{ClipId, FrameRate};

/// What makes a sequence a composition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Composition {
    /// Drawn below every layer; alpha 0 leaves the composition transparent where it is nested.
    pub background: [u8; 4],
    /// Length in frames, whatever the layers' lengths; nothing is drawn after it.
    pub duration: i64,
    /// Where a clip longer or shorter than this waits or skips (see `Sequence::held_frame`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<i64>,
}

/// Which part of the matte layer's picture decides how much of a layer is seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MatteMode {
    Alpha,
    AlphaInverted,
    Luma,
    LumaInverted,
}

impl MatteMode {
    pub const ALL: [Self; 4] = [Self::Alpha, Self::AlphaInverted, Self::Luma, Self::LumaInverted];

    pub fn name(self) -> &'static str {
        match self {
            Self::Alpha => "Alpha",
            Self::AlphaInverted => "Alpha inverted",
            Self::Luma => "Luma",
            Self::LumaInverted => "Luma inverted",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Matte {
    pub layer: ClipId,
    pub mode: MatteMode,
}

/// A clip's relations to other layers of its sequence. Ids of layers that no longer exist are ignored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayerProps {
    /// Position, scale and rotation are relative to this layer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<ClipId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matte: Option<Matte>,
    /// Colour label, an index into the app's palette.
    pub label: u8,
    /// In space: it has a depth, turns every way and is seen through the camera. Cameras and lights always are.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub space: bool,
    /// Which light it is (unused by other clips).
    #[serde(skip_serializing_if = "crate::LightKind::is_default")]
    pub light: crate::LightKind,
}

impl LayerProps {
    pub const LABELS: u8 = 8;

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The same relations among copies: `ids` maps old ids to new ones, others are dropped.
    pub fn remapped(self, ids: &HashMap<ClipId, ClipId>) -> Self {
        Self {
            parent: self.parent.and_then(|p| ids.get(&p).copied()),
            matte: self.matte.and_then(|m| {
                Some(Matte {
                    layer: *ids.get(&m.layer)?,
                    ..m
                })
            }),
            ..self
        }
    }
}

/// Where a layer's centre is drawn: sequence pixels from the frame centre, scale (1 = fitted) and degrees
/// clockwise.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    pub rotation: f64,
}

/// (x, y) turned clockwise on screen by `deg`.
fn turn(x: f64, y: f64, deg: f64) -> (f64, f64) {
    let (sin, cos) = deg.to_radians().sin_cos();
    (x * cos - y * sin, x * sin + y * cos)
}

impl Placement {
    /// This placement, given relative to `parent`, in the parent's own surroundings.
    pub fn within(self, parent: Placement) -> Placement {
        let (x, y) = turn(self.x * parent.scale, self.y * parent.scale, parent.rotation);
        Placement {
            x: parent.x + x,
            y: parent.y + y,
            scale: self.scale * parent.scale,
            rotation: self.rotation + parent.rotation,
        }
    }

    /// The inverse of `within`; `None` for a parent scaled to nothing.
    pub fn relative_to(self, parent: Placement) -> Option<Placement> {
        if parent.scale.abs() < 1e-9 {
            return None;
        }
        let (x, y) = turn(self.x - parent.x, self.y - parent.y, -parent.rotation);
        Some(Placement {
            x: x / parent.scale,
            y: y / parent.scale,
            scale: self.scale / parent.scale,
            rotation: self.rotation - parent.rotation,
        })
    }
}

const TRANSFORM: [Prop; 4] = [Prop::PosX, Prop::PosY, Prop::Scale, Prop::Rotation];

impl Sequence {
    /// The clip's own placement at `frame`: it turns and scales around its anchor, which sits at its position.
    fn own_placement(&self, clip: &Clip, frame: i64) -> Placement {
        let p = |prop| self.param(clip, prop, frame);
        let (scale, rotation) = (p(Prop::Scale) / 100.0, p(Prop::Rotation));
        let (ax, ay) = turn(p(Prop::AnchorX) * scale, p(Prop::AnchorY) * scale, rotation);
        Placement {
            x: p(Prop::PosX) - ax,
            y: p(Prop::PosY) - ay,
            scale,
            rotation,
        }
    }
}

impl Clip {
    /// Whether position, scale or rotation has keyframes or a formula.
    pub fn moves(&self) -> bool {
        TRANSFORM.iter().any(|p| !self.params.get(*p).is_still())
    }
}

impl Sequence {
    /// An empty composition.
    pub fn composition(name: impl Into<String>, rate: FrameRate, width: u32, height: u32, duration: i64) -> Self {
        let mut s = Self::new(name, rate, width, height);
        s.tracks.clear();
        s.comp = Some(Composition {
            background: [0; 4],
            duration: duration.max(1),
            hold: None,
        });
        s
    }

    /// The layer `clip` follows, if it still exists.
    pub fn parent_of(&self, clip: &Clip) -> Option<&Clip> {
        self.clip(clip.layer.parent?)
    }

    /// Placement of `clip` at `frame` with every parent applied.
    pub fn placement(&self, clip: &Clip, frame: i64) -> Placement {
        let mut out = self.own_placement(clip, frame);
        let mut at = clip;
        // Commands refuse parent loops; the bound keeps a damaged project file from hanging here.
        for _ in 0..self.tracks.iter().map(|t| t.clips.len()).sum() {
            let Some(p) = self.parent_of(at) else { break };
            out = out.within(self.own_placement(p, frame));
            at = p;
        }
        out
    }

    /// The corners a pinned clip's picture is drawn between at `frame` (see `ClipParams::pin`).
    pub fn pin_at(&self, clip: &Clip, frame: i64) -> Option<[[f32; 2]; 4]> {
        let corners = crate::shape_at(&clip.params.pin, clip.source_frame(frame))?;
        corners.try_into().ok()
    }

    /// Whether `clip` is `target` or follows it, directly or through other layers.
    pub fn follows(&self, clip: ClipId, target: ClipId) -> bool {
        let mut seen = Vec::new();
        let mut at = Some(clip);
        while let Some(id) = at.filter(|id| !seen.contains(id)) {
            if id == target {
                return true;
            }
            seen.push(id);
            at = self.clip(id).and_then(|c| c.layer.parent);
        }
        false
    }

    /// Whether another layer uses `id` as its matte; such a layer is not drawn itself.
    pub fn is_matte(&self, id: ClipId) -> bool {
        self.tracks
            .iter()
            .flat_map(|t| &t.clips)
            .any(|c| c.layer.matte.is_some_and(|m| m.layer == id))
    }

    /// Checks that `clip` may refer to `other`: both on video tracks, not the same, the first one unlocked.
    fn layer_pair(&self, clip: ClipId, other: Option<ClipId>) -> Result<(), EditError> {
        let track = |id| {
            let (t, _) = self.find_clip(id).ok_or(EditError::ClipNotFound)?;
            Ok(&self.tracks[t])
        };
        let t = track(clip)?;
        if t.locked {
            return Err(EditError::TrackLocked(t.name.clone()));
        }
        if t.kind != TrackKind::Video {
            return Err(EditError::KindMismatch);
        }
        match other {
            Some(o) if o == clip => Err(EditError::Invalid("a layer cannot refer to itself".into())),
            Some(o) if track(o)?.kind != TrackKind::Video => Err(EditError::KindMismatch),
            _ => Ok(()),
        }
    }

    /// Makes `clip` follow `parent` (or nothing). A layer without transform keyframes stays where it is at
    /// `frame`; keyframes keep their values and are read relative to the new parent.
    pub(crate) fn set_parent(&mut self, clip: ClipId, parent: Option<ClipId>, frame: i64) -> Result<(), EditError> {
        self.layer_pair(clip, parent)?;
        if parent.is_some_and(|p| self.follows(p, clip)) {
            return Err(EditError::Invalid("that layer already follows this one".into()));
        }
        let c = self.clip(clip).ok_or(EditError::ClipNotFound)?;
        if c.layer.parent == parent {
            return Err(EditError::NoOp);
        }
        if c.layer.space {
            let to = parent.and_then(|p| self.clip(p));
            let values = self
                .pose_values(c, to, frame)
                .ok_or_else(|| EditError::Invalid("that layer is scaled to nothing".into()))?;
            let keep = Prop::TRANSFORM_3D.iter().all(|p| c.params.get(*p).is_still());
            let (t, i) = self.find_clip(clip).ok_or(EditError::ClipNotFound)?;
            let c = &mut self.tracks[t].clips[i];
            c.layer.parent = parent;
            if keep {
                for (prop, v) in Prop::TRANSFORM_3D.into_iter().zip(values) {
                    let (lo, hi) = prop.range();
                    c.params.get_mut(prop).value = v.clamp(lo, hi);
                }
            }
            return Ok(());
        }
        let world = self.placement(c, frame);
        let local = match parent.and_then(|p| self.clip(p)) {
            Some(p) => world
                .relative_to(self.placement(p, frame))
                .ok_or_else(|| EditError::Invalid(format!("{} is scaled to nothing", p.name)))?,
            None => world,
        };
        let keep = !c.moves();
        let (t, i) = self.find_clip(clip).ok_or(EditError::ClipNotFound)?;
        let c = &mut self.tracks[t].clips[i];
        c.layer.parent = parent;
        if keep {
            // Back from the drawn centre to the position, which is where the anchor sits.
            let (ax, ay) = (c.param(Prop::AnchorX, frame), c.param(Prop::AnchorY, frame));
            let (ax, ay) = turn(ax * local.scale, ay * local.scale, local.rotation);
            let values = [local.x + ax, local.y + ay, local.scale * 100.0, local.rotation];
            for (prop, v) in TRANSFORM.into_iter().zip(values) {
                let (lo, hi) = prop.range();
                c.params.get_mut(prop).value = v.clamp(lo, hi);
            }
        }
        Ok(())
    }

    pub(crate) fn set_matte(&mut self, clip: ClipId, matte: Option<Matte>) -> Result<(), EditError> {
        self.layer_pair(clip, matte.map(|m| m.layer))?;
        // A matte is drawn without its own matte, so chains would silently do nothing.
        if let Some(m) = matte {
            if self.is_matte(clip) {
                return Err(EditError::Invalid("this layer is itself used as a matte".into()));
            }
            if self.clip(m.layer).is_some_and(|c| c.layer.matte.is_some()) {
                return Err(EditError::Invalid("that layer has a matte of its own".into()));
            }
        }
        let (t, i) = self.find_clip(clip).ok_or(EditError::ClipNotFound)?;
        let c = &mut self.tracks[t].clips[i];
        if c.layer.matte == matte {
            return Err(EditError::NoOp);
        }
        c.layer.matte = matte;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EditCommand, Editor};
    use yarumi_core::AssetId;

    fn near(a: Placement, b: Placement) {
        let d = [a.x - b.x, a.y - b.y, a.scale - b.scale, a.rotation - b.rotation];
        assert!(d.iter().all(|v| v.abs() < 1e-6), "{a:?} is not {b:?}");
    }

    fn comp(names: &[&str]) -> (Editor, Vec<ClipId>) {
        let mut ed = Editor::new(Sequence::composition("C", FrameRate::fps(30), 640, 360, 100));
        let ids = names
            .iter()
            .map(|n| {
                let clip = Clip::new(AssetId::new(), *n, 0, 100, None);
                let id = clip.id;
                ed.execute(EditCommand::AddLayers {
                    items: vec![(TrackKind::Video, n.to_string(), clip)],
                    above: None,
                })
                .unwrap();
                id
            })
            .collect();
        (ed, ids)
    }

    fn set(ed: &mut Editor, clip: ClipId, prop: Prop, value: f64) {
        ed.execute(EditCommand::SetParam {
            clip,
            prop,
            frame: 0,
            value,
        })
        .unwrap();
    }

    fn drawn(ed: &Editor, id: ClipId) -> Placement {
        let s = ed.sequence();
        s.placement(s.clip(id).unwrap(), 0)
    }

    #[test]
    fn placements_combine_and_undo_each_other() {
        let parent = Placement {
            x: 100.0,
            y: 0.0,
            scale: 2.0,
            rotation: 90.0,
        };
        let child = Placement {
            x: 10.0,
            y: 0.0,
            scale: 0.5,
            rotation: 15.0,
        };
        // A quarter turn clockwise sends the child's right (doubled) straight down.
        let world = child.within(parent);
        near(
            world,
            Placement {
                x: 100.0,
                y: 20.0,
                scale: 1.0,
                rotation: 105.0,
            },
        );
        near(world.relative_to(parent).unwrap(), child);
        assert!(child.relative_to(Placement { scale: 0.0, ..parent }).is_none());
    }

    #[test]
    fn parenting_keeps_the_layer_in_place_then_makes_it_follow() {
        let (mut ed, ids) = comp(&["child", "parent"]);
        let (child, parent) = (ids[0], ids[1]);
        for (id, prop, v) in [
            (child, Prop::PosX, 50.0),
            (child, Prop::AnchorX, 7.0),
            (child, Prop::Rotation, 30.0),
            (parent, Prop::PosX, 20.0),
            (parent, Prop::PosY, -10.0),
            (parent, Prop::Scale, 50.0),
            (parent, Prop::Rotation, 90.0),
        ] {
            set(&mut ed, id, prop, v);
        }
        let before = drawn(&ed, child);
        let parented = EditCommand::SetParent {
            clip: child,
            parent: Some(parent),
            frame: 0,
        };
        ed.execute(parented).unwrap();
        near(drawn(&ed, child), before);
        set(&mut ed, parent, Prop::PosX, 120.0);
        near(
            drawn(&ed, child),
            Placement {
                x: before.x + 100.0,
                ..before
            },
        );
        // Letting go keeps the new place.
        let after = drawn(&ed, child);
        ed.execute(EditCommand::SetParent {
            clip: child,
            parent: None,
            frame: 0,
        })
        .unwrap();
        near(drawn(&ed, child), after);
        // A deleted parent is ignored.
        ed.undo();
        let track = ed.sequence().tracks[1].id;
        ed.execute(EditCommand::RemoveTrack { track }).unwrap();
        assert!(ed.sequence().parent_of(ed.sequence().clip(child).unwrap()).is_none());
    }

    #[test]
    fn loops_and_matte_chains_are_refused() {
        let (mut ed, ids) = comp(&["a", "b", "c"]);
        let parent = |clip, parent| EditCommand::SetParent {
            clip,
            parent: Some(parent),
            frame: 0,
        };
        ed.execute(parent(ids[0], ids[1])).unwrap();
        ed.execute(parent(ids[1], ids[2])).unwrap();
        for (a, b) in [(2, 0), (2, 1), (1, 0), (0, 0)] {
            assert!(matches!(ed.execute(parent(ids[a], ids[b])), Err(EditError::Invalid(_))));
        }
        let matte = |clip, layer| EditCommand::SetMatte {
            clip,
            matte: Some(Matte {
                layer,
                mode: MatteMode::Alpha,
            }),
        };
        ed.execute(matte(ids[0], ids[1])).unwrap();
        assert!(ed.sequence().is_matte(ids[1]) && !ed.sequence().is_matte(ids[0]));
        for (a, b) in [(1, 2), (2, 0), (2, 2)] {
            assert!(matches!(ed.execute(matte(ids[a], ids[b])), Err(EditError::Invalid(_))));
        }
        // Two layers may share a matte.
        ed.execute(matte(ids[2], ids[1])).unwrap();
    }

    #[test]
    fn layers_are_added_above_and_reordered() {
        let (mut ed, _) = comp(&["a", "b"]);
        let names = |ed: &Editor| -> Vec<String> { ed.sequence().tracks.iter().map(|t| t.name.clone()).collect() };
        let first = ed.sequence().tracks[0].id;
        let clip = Clip::new(AssetId::new(), "x", 0, 10, None);
        let sound = Clip::new(AssetId::new(), "s", 0, 10, None);
        ed.execute(EditCommand::AddLayers {
            items: vec![
                (TrackKind::Video, "x".into(), clip),
                (TrackKind::Audio, "s".into(), sound),
            ],
            above: Some(first),
        })
        .unwrap();
        assert_eq!(names(&ed), ["a", "x", "b", "s"]);
        ed.execute(EditCommand::MoveTrack { track: first, up: true }).unwrap();
        assert_eq!(names(&ed), ["x", "a", "b", "s"]);
        ed.execute(EditCommand::MoveTrack { track: first, up: true }).unwrap();
        // The top picture layer does not move into the sound layers.
        let top = EditCommand::MoveTrack { track: first, up: true };
        assert_eq!(ed.execute(top), Err(EditError::NoOp));
        // The composition keeps its own length.
        assert_eq!(ed.sequence().duration(), 100);
        ed.execute(EditCommand::SetComposition {
            comp: Composition {
                background: [1, 2, 3, 255],
                duration: 0,
                hold: None,
            },
        })
        .unwrap();
        assert_eq!(ed.sequence().duration(), 1);
    }

    #[test]
    fn copies_keep_relations_among_themselves_only() {
        let (a, b, new_a) = (ClipId::new(), ClipId::new(), ClipId::new());
        let props = LayerProps {
            space: true,
            light: crate::LightKind::Sun,
            parent: Some(a),
            matte: Some(Matte {
                layer: b,
                mode: MatteMode::Luma,
            }),
            label: 3,
        };
        let got = props.remapped(&HashMap::from([(a, new_a)]));
        assert_eq!((got.parent, got.matte, got.label), (Some(new_a), None, 3));
    }
}
