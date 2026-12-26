//! Puppet deformation: pins on a clip's picture that bend it as if it were a sheet of rubber. The way every place moves
//! follows from the pins by "as rigid as possible" moving least squares (Schaefer, McPhail, Warren 2006), so there is
//! nothing to simulate or bake. A pin can hang on another layer, which makes that layer a bone.

use crate::anim::Prop;
use crate::layer::turn;
use crate::model::{Clip, Sequence};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use yarumi_core::ClipId;

/// A place in the clip's frame, 0..1 each way.
type Place = [f32; 2];

/// How strongly a turning pin holds its surroundings, as a squared share of the frame's height.
const TURN_HOLD: f64 = 0.01;

/// The layer a pin hangs on, and where from there (its own pixels) and how it was turned when it was hung there.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Hang {
    pub layer: ClipId,
    pub offset: [f64; 2],
    pub turn: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    /// Where it was put on the picture.
    pub rest: Place,
    /// Whether it also decides how the picture is turned around it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub turns: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<Hang>,
}

/// Where the pins are, and their degrees clockwise, at a source frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PuppetPose {
    pub frame: i64,
    pub at: Vec<Place>,
    pub turn: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Puppet {
    pub pins: Vec<Pin>,
    /// Sorted by frame, never empty; without `animated` there is one.
    pub poses: Vec<PuppetPose>,
    #[serde(default)]
    pub animated: bool,
    /// Cells of the mesh across the picture.
    pub detail: u32,
}

impl Default for Puppet {
    fn default() -> Self {
        Self {
            pins: Vec::new(),
            poses: vec![PuppetPose {
                frame: 0,
                at: Vec::new(),
                turn: Vec::new(),
            }],
            animated: false,
            detail: 32,
        }
    }
}

impl Puppet {
    pub const MAX_PINS: usize = 32;
    pub const DETAIL: std::ops::RangeInclusive<u32> = 4..=64;

    pub fn check(&self) -> Result<(), String> {
        let n = self.pins.len();
        let whole = |p: &PuppetPose| {
            let numbers = p.at.iter().flatten().chain(&p.turn);
            (p.at.len(), p.turn.len()) == (n, n) && numbers.into_iter().all(|v| v.is_finite())
        };
        let ends = self
            .pins
            .iter()
            .filter_map(|p| p.on)
            .all(|h| h.turn.is_finite() && h.offset.iter().all(|v| v.is_finite()));
        let fine = n <= Self::MAX_PINS
            && !self.poses.is_empty()
            && self.poses.iter().all(whole)
            && self.poses.is_sorted_by(|a, b| a.frame < b.frame)
            && (self.animated || self.poses.len() == 1)
            && self.pins.iter().flat_map(|p| p.rest).all(f32::is_finite)
            && ends
            && Self::DETAIL.contains(&self.detail);
        fine.then_some(())
            .ok_or_else(|| "the puppet pins do not fit together".into())
    }

    /// The pose at source frame `f`, between two keys in a straight line.
    pub fn pose(&self, f: i64) -> PuppetPose {
        let after = self.poses.partition_point(|p| p.frame <= f);
        let a = &self.poses[after.saturating_sub(1)];
        let b = self.poses.get(after).unwrap_or(a);
        let t = (f - a.frame) as f32 / (b.frame - a.frame).max(1) as f32;
        let t = t.clamp(0.0, 1.0);
        let mix = |x: f32, y: f32| x + (y - x) * t;
        PuppetPose {
            frame: f,
            at: a
                .at
                .iter()
                .zip(&b.at)
                .map(|(p, q)| [mix(p[0], q[0]), mix(p[1], q[1])])
                .collect(),
            turn: a.turn.iter().zip(&b.turn).map(|(p, q)| mix(*p, *q)).collect(),
        }
    }

    /// Changes the pose at source frame `f`: its key when animated (made if there is none), else the only one.
    pub fn edit(&mut self, f: i64, change: impl FnOnce(&mut PuppetPose)) {
        let i = match self.poses.binary_search_by_key(&f, |p| p.frame) {
            _ if !self.animated => 0,
            Ok(i) => i,
            Err(i) => {
                self.poses.insert(i, self.pose(f));
                i
            }
        };
        change(&mut self.poses[i]);
    }

    /// Adds a pin where the picture shows `rest`, without changing how it looks at any key.
    pub fn add(&mut self, rest: Place, aspect: f64) -> Result<(), String> {
        if self.pins.len() >= Self::MAX_PINS {
            return Err(format!("a layer can have at most {} pins", Self::MAX_PINS));
        }
        for i in 0..self.poses.len() {
            let bend = self.bend(&self.poses[i], aspect);
            let (at, turn) = bend.at(rest);
            self.poses[i].at.push(at);
            self.poses[i].turn.push(turn);
        }
        self.pins.push(Pin {
            rest,
            turns: false,
            on: None,
        });
        Ok(())
    }

    pub fn remove(&mut self, i: usize) {
        if i < self.pins.len() {
            self.pins.remove(i);
            for p in &mut self.poses {
                p.at.remove(i);
                p.turn.remove(i);
            }
        }
    }

    pub fn remapped(mut self, ids: &HashMap<ClipId, ClipId>) -> Self {
        for p in &mut self.pins {
            p.on = p.on.and_then(|h| {
                Some(Hang {
                    layer: *ids.get(&h.layer)?,
                    ..h
                })
            });
        }
        self
    }

    fn bend(&self, pose: &PuppetPose, aspect: f64) -> Bend {
        let pin = |(i, p): (usize, &Pin)| (p.rest, pose.at[i], p.turns.then_some(pose.turn[i]));
        Bend {
            pins: self.pins.iter().enumerate().map(pin).collect(),
            aspect,
            detail: self.detail,
        }
    }
}

/// A bent picture at one moment.
#[derive(Debug, Clone, PartialEq)]
pub struct Bend {
    /// Where each pin was put, where it is, and how it is turned if it decides that.
    pub pins: Vec<(Place, Place, Option<f32>)>,
    /// Width of the frame by its height.
    pub aspect: f64,
    pub detail: u32,
}

impl Bend {
    /// Where the place `v` of the picture goes, and how many degrees it is turned there.
    pub fn at(&self, v: Place) -> (Place, f32) {
        if self.pins.is_empty() {
            return (v, 0.0);
        }
        // In shares of the height, so that both ways count the same.
        let flat = |p: Place| (p[0] as f64 * self.aspect, p[1] as f64);
        let (x, y) = flat(v);
        let (mut sum, mut p, mut q) = (0.0, (0.0, 0.0), (0.0, 0.0));
        let weighed: Vec<_> = self
            .pins
            .iter()
            .map(|(rest, at, turned)| {
                let (a, b) = (flat(*rest), flat(*at));
                let w = 1.0 / ((a.0 - x).powi(2) + (a.1 - y).powi(2)).max(1e-9);
                sum += w;
                p = (p.0 + w * a.0, p.1 + w * a.1);
                q = (q.0 + w * b.0, q.1 + w * b.1);
                (w, a, b, *turned)
            })
            .collect();
        let (p, q) = ((p.0 / sum, p.1 / sum), (q.0 / sum, q.1 / sum));
        // The turn that suits the pins best, near ones most.
        let (mut cos, mut sin) = (0.0, 0.0);
        for (w, a, b, turned) in weighed {
            let (a, b) = ((a.0 - p.0, a.1 - p.1), (b.0 - q.0, b.1 - q.1));
            cos += w * (a.0 * b.0 + a.1 * b.1);
            sin += w * (a.0 * b.1 - a.1 * b.0);
            if let Some(t) = turned {
                let (s, c) = (t as f64).to_radians().sin_cos();
                cos += w * TURN_HOLD * c;
                sin += w * TURN_HOLD * s;
            }
        }
        let long = cos.hypot(sin);
        let (cos, sin) = if long > 1e-12 {
            (cos / long, sin / long)
        } else {
            (1.0, 0.0)
        };
        let (dx, dy) = (x - p.0, y - p.1);
        let to = (q.0 + dx * cos - dy * sin, q.1 + dx * sin + dy * cos);
        (
            [(to.0 / self.aspect) as f32, to.1 as f32],
            sin.atan2(cos).to_degrees() as f32,
        )
    }

    /// Cells of the mesh across and down.
    pub fn cells(&self) -> (usize, usize) {
        let down = (self.detail as f64 / self.aspect).round().max(1.0);
        (self.detail as usize, down as usize)
    }

    /// Where the mesh's corners go, row by row.
    pub fn mesh(&self) -> Vec<Place> {
        let (across, down) = self.cells();
        let row = |j: usize| (0..=across).map(move |i| [i as f32 / across as f32, j as f32 / down as f32]);
        (0..=down).flat_map(row).map(|v| self.at(v).0).collect()
    }

    /// The place of the picture that is seen at `at`; of several on top of each other the uppermost.
    pub fn back(&self, at: Place) -> Option<Place> {
        let (mesh, (across, down)) = (self.mesh(), self.cells());
        let cells = (0..down).rev().flat_map(|j| (0..across).rev().map(move |i| (i, j)));
        for (i, j) in cells {
            let k = j * (across + 1) + i;
            let corner = |n: usize| {
                let (dx, dy) = (n & 1, n >> 1);
                let rest = [(i + dx) as f32 / across as f32, (j + dy) as f32 / down as f32];
                (mesh[k + dx + dy * (across + 1)], rest)
            };
            for t in [[1, 2, 3], [0, 1, 2]] {
                let [(a, ra), (b, rb), (c, rc)] = t.map(corner);
                let side = |p: Place, q: Place, r: Place| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
                let whole = side(a, b, c);
                let part = [side(b, c, at), side(c, a, at), side(a, b, at)].map(|s| s / whole);
                if whole != 0.0 && part.iter().all(|s| *s >= 0.0) {
                    return Some(std::array::from_fn(|n| {
                        ra[n] * part[0] + rb[n] * part[1] + rc[n] * part[2]
                    }));
                }
            }
        }
        None
    }
}

impl Sequence {
    fn aspect(&self) -> f64 {
        self.width.max(1) as f64 / self.height.max(1) as f64
    }

    /// How the clip's pins bend its picture at sequence frame `frame`; `None` without pins.
    pub fn bend_at(&self, clip: &Clip, frame: i64) -> Option<Bend> {
        let puppet = clip.puppet.as_ref().filter(|p| !p.pins.is_empty())?;
        let mut bend = puppet.bend(&puppet.pose(clip.source_frame(frame)), self.aspect());
        let hung = puppet.pins.iter().map(|p| p.on);
        if clip.layer.space || hung.clone().all(|h| h.is_none()) {
            return Some(bend);
        }
        let here = self.placement(clip, frame);
        for (pin, hang) in bend.pins.iter_mut().zip(hung) {
            // A pin whose layer is gone goes by its own pose.
            let Some((hang, layer)) = hang.and_then(|h| Some((h, self.clip(h.layer)?))) else {
                continue;
            };
            let there = self.placement(layer, frame);
            let (x, y) = turn(
                hang.offset[0] * there.scale,
                hang.offset[1] * there.scale,
                there.rotation,
            );
            if here.scale.abs() < 1e-9 {
                continue;
            }
            let (x, y) = turn(there.x + x - here.x, there.y + y - here.y, -here.rotation);
            pin.1 = [
                (x / here.scale / self.width as f64 + 0.5) as f32,
                (y / here.scale / self.height as f64 + 0.5) as f32,
            ];
            if pin.2.is_some() {
                pin.2 = Some((there.rotation - here.rotation + hang.turn) as f32);
            }
        }
        Some(bend)
    }

    /// How pin `i` of `clip` hangs on `layer` when it stays where it is at `frame`.
    pub fn hang(&self, clip: &Clip, i: usize, layer: &Clip, frame: i64) -> Option<Hang> {
        let (_, at, turned) = *self.bend_at(clip, frame)?.pins.get(i)?;
        let (here, there) = (self.placement(clip, frame), self.placement(layer, frame));
        let (x, y) = turn(
            (at[0] as f64 - 0.5) * self.width as f64 * here.scale,
            (at[1] as f64 - 0.5) * self.height as f64 * here.scale,
            here.rotation,
        );
        if there.scale.abs() < 1e-9 {
            return None;
        }
        let (x, y) = turn(here.x + x - there.x, here.y + y - there.y, -there.rotation);
        Some(Hang {
            layer: layer.id,
            offset: [x / there.scale, y / there.scale],
            turn: turned.unwrap_or(0.0) as f64 + here.rotation - there.rotation,
        })
    }

    /// Where a null has to sit, as `Prop::PosX` and `Prop::PosY`, to be at the place `at` of `clip`'s picture.
    pub fn place_on(&self, clip: &Clip, at: Place, frame: i64) -> [(Prop, f64); 2] {
        let p = self.placement(clip, frame);
        let (x, y) = turn(
            (at[0] as f64 - 0.5) * self.width as f64 * p.scale,
            (at[1] as f64 - 0.5) * self.height as f64 * p.scale,
            p.rotation,
        );
        [(Prop::PosX, p.x + x), (Prop::PosY, p.y + y)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EditCommand, Editor, TrackKind};
    use yarumi_core::{AssetId, FrameRate};

    fn near(a: Place, b: Place) {
        assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 1e-3, "{a:?} is not {b:?}");
    }

    #[test]
    fn pins_hold_and_the_rest_follows_rigidly() {
        let mut p = Puppet::default();
        for at in [[0.2, 0.5], [0.5, 0.5], [0.8, 0.5]] {
            p.add(at, 2.0).unwrap();
        }
        // Everything moved alike moves the whole picture alike; at rest nothing moves.
        let still = p.bend(&p.poses[0], 2.0);
        near(still.at([0.3, 0.9]).0, [0.3, 0.9]);
        p.edit(0, |k| k.at.iter_mut().for_each(|a| a[1] += 0.25));
        near(p.bend(&p.poses[0], 2.0).at([0.3, 0.9]).0, [0.3, 1.15]);
        // A quarter turn round the middle pin turns the picture, with no stretching (the frame is twice as wide as high).
        p.edit(0, |k| k.at = vec![[0.5, -0.1], [0.5, 0.5], [0.5, 1.1]]);
        let (at, turned) = p.bend(&p.poses[0], 2.0).at([0.5, 0.6]);
        near(at, [0.45, 0.5]);
        assert!((turned - 90.0).abs() < 0.1);
        // One pin raised: it is exactly there, and the far end stays about where it was.
        p.edit(0, |k| k.at = vec![[0.2, 0.5], [0.5, 0.5], [0.8, 0.2]]);
        let bend = p.bend(&p.poses[0], 2.0);
        near(bend.at([0.8, 0.5]).0, [0.8, 0.2]);
        let far = bend.at([0.1, 0.5]).0;
        assert!((far[1] - 0.5).abs() < 0.05 && bend.at([0.65, 0.5]).0[1] < 0.45);
        // The way back finds the same place, and a pin added there changes nothing.
        let seen = bend.at([0.66, 0.55]).0;
        let back = bend.back(seen).unwrap();
        assert!((back[0] - 0.66).abs() < 0.01 && (back[1] - 0.55).abs() < 0.01);
        assert_eq!(bend.back([3.0, 3.0]), None);
        p.add(back, 2.0).unwrap();
        near(p.bend(&p.poses[0], 2.0).at(back).0, bend.at(back).0);
        p.check().unwrap();
        p.remove(3);
        assert_eq!(p.bend(&p.poses[0], 2.0), bend);
    }

    #[test]
    fn a_turning_pin_turns_what_is_around_it() {
        let mut p = Puppet::default();
        p.add([0.5, 0.5], 1.0).unwrap();
        p.pins[0].turns = true;
        p.edit(0, |k| k.turn[0] = 90.0);
        near(p.bend(&p.poses[0], 1.0).at([0.7, 0.5]).0, [0.5, 0.7]);
    }

    #[test]
    fn poses_are_keyed_and_pins_hang_on_layers() {
        let mut s = Sequence::composition("C", FrameRate::fps(30), 1000, 500, 100);
        let mut add = |name: &str| {
            let id = s.push_track(TrackKind::Video);
            let t = s.track_index(id).unwrap();
            let c = Clip::new(AssetId::new(), name, 0, 100, None);
            let id = c.id;
            s.tracks[t].clips.push(c);
            id
        };
        let (body, bone) = (add("Body"), add("Bone"));
        let mut ed = Editor::new(s);
        let mut p = Puppet {
            animated: true,
            ..Default::default()
        };
        for at in [[0.3, 0.5], [0.7, 0.5]] {
            p.add(at, 2.0).unwrap();
        }
        p.edit(20, |k| k.at[0][1] = 0.7);
        assert_eq!(p.poses.len(), 2);
        assert!((p.pose(10).at[0][1] - 0.6).abs() < 1e-6);
        let set = |ed: &mut Editor, puppet: Option<Puppet>| ed.execute(EditCommand::SetPuppet { clip: body, puppet });
        set(&mut ed, Some(p.clone())).unwrap();
        let mut bad = p.clone();
        bad.poses[0].at.pop();
        assert!(set(&mut ed, Some(bad)).is_err());

        // Hung on a layer that is then turned by 90° round the middle of the frame.
        let seq = ed.sequence();
        let (b, o) = (seq.clip(body).unwrap(), seq.clip(bone).unwrap());
        p.pins[1].on = seq.hang(b, 1, o, 0);
        set(&mut ed, Some(p)).unwrap();
        let pin = |ed: &Editor| {
            let s = ed.sequence();
            s.bend_at(s.clip(body).unwrap(), 0).unwrap().pins[1].1
        };
        near(pin(&ed), [0.7, 0.5]);
        let mut s = ed.sequence().clone();
        let (t, i) = s.find_clip(bone).unwrap();
        s.tracks[t].clips[i].params.rotation.value = 90.0;
        ed = Editor::new(s);
        near(pin(&ed), [0.5, 0.9]);
        // Speed keeps the poses on their moments.
        let mut c = ed.sequence().clip(body).unwrap().clone();
        c.source_len = Some(100);
        c.set_speed(2.0);
        assert_eq!(c.puppet.unwrap().poses[1].frame, 10);
    }
}
