//! Motion tracks: where points or the corners of a region of a clip's picture are, frame by frame, and what they
//! can drive: another clip's position, a mask, or the clip itself, held steady.

use crate::anim::{ClipParams, Interp, Key, Param, Prop};
use crate::layer::Placement;
use crate::model::{Clip, MaskShape, Outline, Sequence, ShapeKey};
use serde::{Deserialize, Serialize};
use yarumi_track::{Model, Motion, Point};

/// One frame of a track. Points are fractions of the clip's picture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub points: Vec<Point>,
    /// How well the picture matched, 0 to 1; 1 where placed by hand.
    pub score: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionTrack {
    pub name: String,
    /// The points are the four corners of a flat region, followed as one; otherwise each is followed alone.
    pub region: bool,
    /// Half the side of the pattern around a point and how far to look for it, in percent of the picture's height.
    pub pattern: f32,
    pub search: f32,
    /// Source frame of the first sample; the others follow without gaps.
    pub start: i64,
    pub samples: Vec<Sample>,
}

impl MotionTrack {
    pub fn at(&self, source_frame: i64) -> Option<&Sample> {
        let i = usize::try_from(source_frame.checked_sub(self.start)?).ok()?;
        self.samples.get(i)
    }

    /// First and last source frame.
    pub fn span(&self) -> (i64, i64) {
        (self.start, self.start + self.samples.len() as i64 - 1)
    }

    /// Whether everything stored makes sense.
    pub fn check(&self) -> Result<(), String> {
        let n = self.samples.first().map_or(0, |s| s.points.len());
        let ok = |s: &Sample| s.points.len() == n && s.points.iter().flatten().all(|v| v.is_finite());
        if n == 0 || n > 64 || (self.region && n != 4) || !self.samples.iter().all(ok) {
            return Err("the motion track is damaged".into());
        }
        Ok(())
    }

    /// Averages each point over `radius` frames to both sides, less with distance.
    pub fn smooth(&mut self, radius: i64) {
        let old = self.samples.clone();
        let n = old.len() as i64;
        for (i, s) in self.samples.iter_mut().enumerate() {
            for (k, p) in s.points.iter_mut().enumerate() {
                let i = i as i64;
                // The same number of frames on both sides, so the ends do not move.
                let r = radius.min(i).min(n - 1 - i);
                let near = (-r..=r).map(|d| ((radius + 1 - d.abs()) as f64, old[(i + d) as usize].points[k]));
                *p = weighted(near.map(|(w, p)| (w, p.map(|v| v as f64)))).map(|v| v as f32);
            }
        }
    }
}

fn weighted<const N: usize>(items: impl Iterator<Item = (f64, [f64; N])>) -> [f64; N] {
    let (mut sum, mut all) = ([0.0; N], 0.0);
    for (w, v) in items {
        all += w;
        for (s, v) in sum.iter_mut().zip(v) {
            *s += w * v;
        }
    }
    sum.map(|s| s / all)
}

/// What a track gives to what follows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Follow {
    Position,
    /// Needs two points or a region.
    PositionRotationScale,
}

/// How a clip is held steady.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Steady {
    /// Frames over which movement is evened out; 0 = no movement at all.
    pub smooth: i64,
    pub rotation_and_scale: bool,
    /// Enlarges the picture until its borders stay outside the frame.
    pub crop: bool,
}

/// Turn, growth and shift: (x, y) becomes scale·turned(x, y) + shift.
#[derive(Debug, Clone, Copy)]
struct Similar {
    scale: f64,
    deg: f64,
    x: f64,
    y: f64,
}

impl Similar {
    fn of(m: &Motion) -> Self {
        let m = &m.0;
        Self {
            scale: m[0].hypot(m[3]),
            deg: m[3].atan2(m[0]).to_degrees(),
            x: m[2],
            y: m[5],
        }
    }

    fn placement(self) -> Placement {
        Placement {
            x: self.x,
            y: self.y,
            scale: self.scale,
            rotation: self.deg,
        }
    }

    fn inverse(self) -> Self {
        let at = Placement {
            x: -self.x,
            y: -self.y,
            scale: 1.0,
            rotation: 0.0,
        };
        let turn = Placement {
            x: 0.0,
            y: 0.0,
            scale: 1.0 / self.scale,
            rotation: -self.deg,
        };
        let p = at.within(turn);
        Self {
            scale: p.scale,
            deg: p.rotation,
            x: p.x,
            y: p.y,
        }
    }
}

/// The canvas position (pixels from the middle) of a place `uv` in a picture of size `base` placed at `at`.
fn on_canvas(at: &Placement, base: (f64, f64), uv: Point) -> Point {
    let p = Placement {
        x: (uv[0] as f64 - 0.5) * base.0,
        y: (uv[1] as f64 - 0.5) * base.1,
        scale: 1.0,
        rotation: 0.0,
    }
    .within(*at);
    [p.x as f32, p.y as f32]
}

fn in_picture(at: &Placement, base: (f64, f64), p: Point) -> Point {
    let back = Similar {
        scale: at.scale.max(1e-9),
        deg: at.rotation,
        x: at.x,
        y: at.y,
    }
    .inverse();
    let q = Placement {
        x: p[0] as f64,
        y: p[1] as f64,
        scale: 1.0,
        rotation: 0.0,
    }
    .within(back.placement());
    [(q.x / base.0 + 0.5) as f32, (q.y / base.1 + 0.5) as f32]
}

impl Sequence {
    /// The track's points on the canvas at `frame`, in pixels from its middle.
    pub fn tracked(&self, clip: &Clip, track: &MotionTrack, base: (f64, f64), frame: i64) -> Option<Vec<Point>> {
        let s = track.at(clip.source_frame(frame)).filter(|_| clip.contains(frame))?;
        let at = self.placement(clip, frame);
        Some(s.points.iter().map(|p| on_canvas(&at, base, *p)).collect())
    }

    /// How what is tracked moved on the canvas from `from` to `to`.
    fn moved(
        &self,
        (clip, track, base): (&Clip, &MotionTrack, (f64, f64)),
        model: Model,
        from: i64,
        to: i64,
    ) -> Option<Motion> {
        let (a, b) = (
            self.tracked(clip, track, base, from)?,
            self.tracked(clip, track, base, to)?,
        );
        let pairs: Vec<_> = a.into_iter().zip(b).collect();
        Motion::fit(&pairs, model)
    }

    /// Frames where both the tracked clip and `target` exist and the track has a sample.
    fn shared(&self, clip: &Clip, track: &MotionTrack, target: &Clip) -> std::ops::RangeInclusive<i64> {
        let (a, b) = track.span();
        let on_timeline = |s: i64| s - clip.source_in + clip.start;
        let first = on_timeline(a).max(clip.start).max(target.start);
        first..=on_timeline(b).min(clip.end() - 1).min(target.end() - 1)
    }

    /// `target`'s parameters with keyframes that make it follow the track. It keeps the place it has at `frame`.
    pub fn follow_track(
        &self,
        source: (&Clip, &MotionTrack, (f64, f64)),
        target: &Clip,
        how: Follow,
        frame: i64,
    ) -> Result<ClipParams, String> {
        let (clip, track, _) = source;
        if target.layer.parent.is_some() {
            return Err("it follows a parent layer; give the parent the track, or remove the parent".into());
        }
        let turning = how == Follow::PositionRotationScale;
        if turning && track.samples[0].points.len() < 2 {
            return Err("rotation and scale need a track with two points or a region".into());
        }
        let model = if turning { Model::Similar } else { Model::Shift };
        let moves: Option<Vec<_>> = self
            .shared(clip, track, target)
            .map(|f| Some((f, Similar::of(&self.moved(source, model, frame, f)?))))
            .collect();
        let moves = moves.filter(|m| !m.is_empty());
        let moves = moves.ok_or("put the playhead where the track and both layers are")?;
        Ok(driven(target, frame, &moves, turning))
    }

    /// The clip's own parameters with keyframes that even out the tracked movement, and how much it had to be
    /// enlarged (1 = not at all).
    pub fn steady(
        &self,
        source: (&Clip, &MotionTrack, (f64, f64)),
        how: Steady,
        frame: i64,
    ) -> Result<(ClipParams, f64), String> {
        let (clip, track, base) = source;
        if clip.layer.parent.is_some() {
            return Err("the layer follows a parent layer; remove the parent first".into());
        }
        if how.rotation_and_scale && track.samples[0].points.len() < 2 {
            return Err("rotation and scale need a track with two points or a region".into());
        }
        // The clip as it stands at the playhead, so doing it again starts from the same.
        let sf = clip.source_frame(frame);
        let mut still = clip.clone();
        for p in [Prop::PosX, Prop::PosY, Prop::Scale, Prop::Rotation] {
            *still.params.get_mut(p) = Param::constant(clip.params.value(p, sf));
        }
        let model = if how.rotation_and_scale {
            Model::Similar
        } else {
            Model::Shift
        };
        let path: Option<Vec<_>> = self
            .shared(clip, track, clip)
            .map(|f| Some((f, Similar::of(&self.moved((&still, track, base), model, frame, f)?))))
            .collect();
        let path = path
            .filter(|m| !m.is_empty())
            .ok_or("put the playhead where the track is")?;
        let wanted = |i: usize| -> Similar {
            if how.smooth == 0 {
                return Similar {
                    scale: 1.0,
                    deg: 0.0,
                    x: 0.0,
                    y: 0.0,
                };
            }
            let r = how.smooth.min(i as i64).min((path.len() - 1 - i) as i64);
            let near = (-r..=r).map(|d| {
                let m = path[(i as i64 + d) as usize].1;
                ((how.smooth + 1 - d.abs()) as f64, [m.scale.ln(), m.deg, m.x, m.y])
            });
            let [s, deg, x, y] = weighted(near);
            Similar {
                scale: s.exp(),
                deg,
                x,
                y,
            }
        };
        let mut moves: Vec<(i64, Similar)> = Vec::with_capacity(path.len());
        for (i, (f, m)) in path.iter().enumerate() {
            let p = m.inverse().placement().within(wanted(i).placement());
            moves.push((
                *f,
                Similar {
                    scale: p.scale,
                    deg: p.rotation,
                    x: p.x,
                    y: p.y,
                },
            ));
        }
        let mut zoom = 1.0f64;
        if how.crop {
            let (hw, hh) = (self.width as f64 / 2.0, self.height as f64 / 2.0);
            let at = self.placement(&still, frame);
            let covers = |m: &Similar, z: f64| {
                let grown = Placement {
                    x: 0.0,
                    y: 0.0,
                    scale: z,
                    rotation: 0.0,
                };
                let at = at.within(m.placement()).within(grown);
                [(-hw, -hh), (hw, -hh), (hw, hh), (-hw, hh)].into_iter().all(|(x, y)| {
                    let uv = in_picture(&at, base, [x as f32, y as f32]);
                    uv.iter().all(|v| (-0.0005..=1.0005).contains(v))
                })
            };
            const MOST: f64 = 2.0;
            for (_, m) in &moves {
                while zoom < MOST && !covers(m, zoom) {
                    zoom = (zoom + 0.005).min(MOST);
                }
            }
            for (_, m) in &mut moves {
                *m = Similar {
                    scale: m.scale * zoom,
                    deg: m.deg,
                    x: m.x * zoom,
                    y: m.y * zoom,
                };
            }
        }
        Ok((driven(clip, frame, &moves, how.rotation_and_scale || zoom > 1.0), zoom))
    }

    /// `target`'s parameters with its picture's corners on those of a tracked region.
    pub fn pin_to(&self, source: (&Clip, &MotionTrack, (f64, f64)), target: &Clip) -> Result<ClipParams, String> {
        let (clip, track, base) = source;
        if !track.region {
            return Err("pinning needs a tracked region".into());
        }
        let size = [self.width.max(1) as f32, self.height.max(1) as f32];
        let key = |f| {
            let corners = self.tracked(clip, track, base, f)?;
            let corners: Vec<Point> = corners
                .iter()
                .map(|p| [p[0] / size[0] + 0.5, p[1] / size[1] + 0.5])
                .collect();
            Some(ShapeKey {
                frame: target.source_frame(f),
                corners: Outline::new(&corners)?,
            })
        };
        let keys: Option<Vec<_>> = self.shared(clip, track, target).map(key).collect();
        let mut out = target.params.clone();
        out.pin = keys
            .filter(|k| !k.is_empty())
            .ok_or("the track and the layer share no time")?;
        Ok(out)
    }

    /// `target`'s parameters with keyframes that move its mask with the track.
    pub fn mask_follows(
        &self,
        source: (&Clip, &MotionTrack, (f64, f64)),
        target: &Clip,
        target_base: (f64, f64),
        frame: i64,
    ) -> Result<ClipParams, String> {
        let (clip, track, _) = source;
        let sf = target.source_frame(frame);
        let mask = target.mask_at(sf).ok_or("the layer has no mask; draw one first")?;
        let several = track.samples[0].points.len() > 1;
        let model = match (track.region, several, mask.shape) {
            (true, _, MaskShape::Freeform(_)) => Model::Planar,
            (_, true, _) => Model::Similar,
            _ => Model::Shift,
        };
        let here = self.placement(target, frame);
        let mut out = target.params.clone();
        let props = [Prop::MaskX, Prop::MaskY, Prop::MaskWidth, Prop::MaskHeight];
        let mut keys: [Vec<Key>; 4] = Default::default();
        let mut shapes = Vec::new();
        for f in self.shared(clip, track, target) {
            let m = self
                .moved(source, model, frame, f)
                .ok_or("put the playhead where the track and both layers are")?;
            let there = self.placement(target, f);
            let go = |uv: Point| in_picture(&there, target_base, m.apply(on_canvas(&here, target_base, uv)));
            let at = target.source_frame(f);
            if let Some(corners) = mask.corner_points() {
                let moved: Vec<_> = corners.into_iter().map(go).collect();
                let corners = Outline::new(&moved).ok_or("the mask leaves the picture too far")?;
                shapes.push(ShapeKey { frame: at, corners });
            } else {
                let c = go([mask.x / 100.0, mask.y / 100.0]);
                let grow = Similar::of(&m).scale * here.scale / there.scale.max(1e-9);
                let values = [
                    c[0] as f64 * 100.0,
                    c[1] as f64 * 100.0,
                    mask.width as f64 * grow,
                    mask.height as f64 * grow,
                ];
                for (k, value) in keys.iter_mut().zip(values) {
                    k.push(Key {
                        frame: at,
                        value,
                        interp: Interp::Linear,
                    });
                }
            }
        }
        if shapes.is_empty() && keys[0].is_empty() {
            return Err("the track and the layer share no time".into());
        }
        if shapes.is_empty() {
            for (prop, keys) in props.into_iter().zip(keys) {
                let p = out.get_mut(prop);
                *p = Param::constant(keys[0].value);
                if several || matches!(prop, Prop::MaskX | Prop::MaskY) {
                    p.keys = keys;
                }
            }
        } else {
            out.shape = shapes;
        }
        Ok(out)
    }
}

/// `c`'s place at `frame`, moved by each of `moves`, as keyframes.
fn driven(c: &Clip, frame: i64, moves: &[(i64, Similar)], turning: bool) -> ClipParams {
    let sf = c.source_frame(frame);
    let v = |p: Prop| c.params.value(p, sf);
    // The position is where the anchor point is drawn, so moving that moves the clip, whatever its anchor.
    let own = Placement {
        x: v(Prop::PosX),
        y: v(Prop::PosY),
        scale: v(Prop::Scale),
        rotation: v(Prop::Rotation),
    };
    let mut out = c.params.clone();
    let mut set = |prop: Prop, value: &dyn Fn(&Placement) -> f64| {
        let keys = moves.iter().map(|(f, m)| Key {
            frame: c.source_frame(*f),
            value: value(&own.within(m.placement())),
            interp: Interp::Linear,
        });
        *out.get_mut(prop) = Param {
            value: v(prop),
            keys: keys.collect(),
            expr: None,
        };
    };
    set(Prop::PosX, &|p| p.x);
    set(Prop::PosY, &|p| p.y);
    if turning {
        set(Prop::Scale, &|p| p.scale);
        set(Prop::Rotation, &|p| p.rotation);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Mask, TrackKind};
    use yarumi_core::{AssetId, FrameRate};

    const BASE: (f64, f64) = (1000.0, 500.0);

    /// A clip whose content moves by `m(frame)` in picture fractions, tracked at two points, and another clip.
    fn scene(m: impl Fn(i64) -> Motion) -> (Sequence, MotionTrack) {
        let mut s = Sequence::new("S", FrameRate::fps(30), 1000, 500);
        let mut a = Clip::new(AssetId::new(), "video", 10, 40, None);
        a.source_in = 5;
        let b = Clip::new(AssetId::new(), "label", 0, 100, None);
        for (t, c) in [a, b].into_iter().enumerate() {
            assert_eq!(s.tracks[t].kind, TrackKind::Video);
            s.tracks[t].clips.push(c);
        }
        let points = [[0.3, 0.4], [0.6, 0.7]];
        let samples = (0..40).map(|i| {
            // Fractions of a picture twice as wide as high: turned in pixels.
            let px = |p: Point| [p[0] * 1000.0, p[1] * 500.0];
            Sample {
                points: points
                    .map(|p| m(i).apply(px(p)))
                    .map(|p| [p[0] / 1000.0, p[1] / 500.0])
                    .to_vec(),
                score: 1.0,
            }
        });
        let t = MotionTrack {
            name: "T".into(),
            region: false,
            pattern: 2.0,
            search: 5.0,
            start: 5,
            samples: samples.collect(),
        };
        t.check().unwrap();
        (s, t)
    }

    fn turning(i: i64) -> Motion {
        let (sin, cos) = (i as f64 * 0.01).sin_cos();
        let k = 1.0 + i as f64 * 0.002;
        Motion([
            k * cos,
            -k * sin,
            i as f64 * 2.0,
            k * sin,
            k * cos,
            i as f64,
            0.0,
            0.0,
            1.0,
        ])
    }

    fn near(a: Point, b: Point, by: f32) {
        assert!((a[0] - b[0]).hypot(a[1] - b[1]) < by, "{a:?} is not {b:?}");
    }

    #[test]
    fn a_clip_stays_on_what_it_was_put_on() {
        let (mut s, t) = scene(turning);
        // The video itself is placed somewhere else, smaller and turned.
        for (p, v) in [(Prop::PosX, 60.0), (Prop::Scale, 70.0), (Prop::Rotation, 20.0)] {
            *s.tracks[0].clips[0].params.get_mut(p) = Param::constant(v);
        }
        let (video, mut label) = (s.tracks[0].clips[0].clone(), s.tracks[1].clips[0].clone());
        let there = |s: &Sequence, c: &Clip, f| {
            let p = s.placement(c, f);
            [p.x as f32, p.y as f32]
        };
        let spot = |f| s.tracked(&video, &t, BASE, f).unwrap()[0];
        // Put on the first point at frame 20, with an anchor away from its middle.
        let at = spot(20);
        label.params.pos_x = Param::constant(at[0] as f64);
        label.params.pos_y = Param::constant(at[1] as f64);
        let source = (&video, &t, BASE);
        label.params = s
            .follow_track(source, &label, Follow::PositionRotationScale, 20)
            .unwrap();
        for f in [10, 20, 33, 49] {
            near(there(&s, &label, f), spot(f), 0.05);
        }
        assert!((s.placement(&label, 49).rotation - (29.0f64 * 0.01).to_degrees()).abs() < 0.01);
        // Doing it again changes nothing.
        let again = s
            .follow_track(source, &label, Follow::PositionRotationScale, 20)
            .unwrap();
        assert!((again.pos_x.at(40) - label.params.pos_x.at(40)).abs() < 1e-3);
        assert!(
            s.follow_track(source, &label, Follow::Position, 90).is_err(),
            "outside the track"
        );
        let mut one = t.clone();
        one.samples.iter_mut().for_each(|s| s.points.truncate(1));
        assert!(
            s.follow_track((&video, &one, BASE), &label, Follow::PositionRotationScale, 20)
                .is_err()
        );
    }

    #[test]
    fn a_steady_clip_stands_still_and_covers_the_frame() {
        let (mut s, t) = scene(turning);
        let video = s.tracks[0].clips[0].clone();
        let how = Steady {
            smooth: 0,
            rotation_and_scale: true,
            crop: false,
        };
        let (params, zoom) = s.steady((&video, &t, BASE), how, 10).unwrap();
        assert_eq!(zoom, 1.0);
        s.tracks[0].clips[0].params = params;
        let c = s.tracks[0].clips[0].clone();
        let at = |s: &Sequence, c: &Clip, f| s.tracked(c, &t, BASE, f).unwrap();
        for f in [10, 25, 49] {
            near(at(&s, &c, f)[0], at(&s, &c, 10)[0], 0.05);
            near(at(&s, &c, f)[1], at(&s, &c, 10)[1], 0.05);
        }
        // Not steadier than can be covered.
        let small = |i: i64| {
            Motion([
                1.0,
                0.0,
                (i as f64 * 0.7).sin() * 40.0,
                0.0,
                1.0,
                (i as f64).cos() * 20.0,
                0.0,
                0.0,
                1.0,
            ])
        };
        let (s, t) = scene(small);
        let video = s.tracks[0].clips[0].clone();
        let (params, zoom) = s.steady((&video, &t, BASE), Steady { crop: true, ..how }, 10).unwrap();
        assert!(zoom > 1.1 && zoom < 2.0, "{zoom}");
        let mut c = video.clone();
        c.params = params;
        for f in 10..50 {
            let p = s.placement(&c, f);
            for (x, y) in [(-500.0, -250.0), (500.0, -250.0), (500.0, 250.0), (-500.0, 250.0)] {
                let uv = in_picture(&p, BASE, [x, y]);
                assert!(uv.iter().all(|v| (-0.001..=1.001).contains(v)), "frame {f}: {uv:?}");
            }
        }
        // Shaking on top of a steady move: the shake goes, the move stays.
        let shaky = |i: i64| {
            Motion([
                1.0,
                0.0,
                i as f64 * 5.0 + if i % 2 == 0 { 6.0 } else { -6.0 },
                0.0,
                1.0,
                0.0,
                0.0,
                0.0,
                1.0,
            ])
        };
        let (s, t) = scene(shaky);
        let mut c = s.tracks[0].clips[0].clone();
        let how = Steady {
            smooth: 8,
            rotation_and_scale: false,
            crop: false,
        };
        c.params = s.steady((&c, &t, BASE), how, 10).unwrap().0;
        let x = |f| s.tracked(&c, &t, BASE, f).unwrap()[0][0];
        for f in 22..38 {
            assert!((x(f + 1) - x(f) - 5.0).abs() < 1.0, "frame {f}: {}", x(f + 1) - x(f));
        }
    }

    #[test]
    fn a_picture_is_pinned_to_a_region_and_tracks_survive_retiming() {
        let (mut s, mut t) = scene(turning);
        let video = s.tracks[0].clips[0].clone();
        assert!(
            s.pin_to((&video, &t, BASE), &s.tracks[1].clips[0]).is_err(),
            "points are no region"
        );
        t.region = true;
        for s in &mut t.samples {
            let [a, b] = [s.points[0], s.points[1]];
            s.points = vec![a, [b[0], a[1]], b, [a[0], b[1]]];
        }
        s.tracks[1].clips[0].params = s.pin_to((&video, &t, BASE), &s.tracks[1].clips[0]).unwrap();
        let got = s.pin_at(&s.tracks[1].clips[0], 30).unwrap()[2];
        let want = s.tracked(&video, &t, BASE, 30).unwrap()[2];
        near([(got[0] - 0.5) * 1000.0, (got[1] - 0.5) * 500.0], want, 0.01);

        let mut c = video;
        c.source_len = Some(100);
        c.trackers = vec![t.clone()];
        let shown = |c: &Clip, f: i64| c.trackers[0].at(c.source_frame(f)).cloned();
        assert!(c.set_reversed(true));
        assert_eq!(shown(&c, 10), t.samples.last().cloned(), "the last picture comes first");
        assert_eq!(shown(&c, 49), t.samples.first().cloned());
        c.set_speed(2.0);
        assert_eq!(c.duration, 20);
        c.trackers[0].check().unwrap();
        // Rounding to whole frames may move it by one.
        let half = shown(&c, 20).unwrap().points[0];
        assert!(t.samples[17..=21].iter().any(|s| s.points[0] == half));
    }

    #[test]
    fn masks_follow_and_tracks_smooth() {
        let (s, t) = scene(turning);
        let mut video = s.tracks[0].clips[0].clone();
        video.mask = Some(Mask {
            x: 30.0,
            y: 40.0,
            width: 10.0,
            height: 10.0,
            ..Mask::new(MaskShape::Ellipse)
        });
        video.params = s.mask_follows((&video, &t, BASE), &video, BASE, 10).unwrap();
        for f in [10, 30, 49] {
            let m = video.mask_at(video.source_frame(f)).unwrap();
            near(
                [m.x / 100.0, m.y / 100.0],
                t.at(video.source_frame(f)).unwrap().points[0],
                1e-3,
            );
        }
        assert!(video.mask_at(44).unwrap().width > 10.5, "it grows with the picture");
        // A freeform on another layer that is half the size.
        let mut other = s.tracks[1].clips[0].clone();
        other.params.scale = Param::constant(50.0);
        let shape = MaskShape::Freeform(Outline::new(&[[0.2, 0.2], [0.8, 0.2], [0.5, 0.8]]).unwrap());
        other.mask = Some(Mask {
            x: 50.0,
            y: 50.0,
            width: 50.0,
            height: 50.0,
            ..Mask::new(shape)
        });
        other.params = s.mask_follows((&video, &t, BASE), &other, BASE, 10).unwrap();
        assert_eq!(other.params.shape.len(), 40);

        let mut rough = t.clone();
        for (i, s) in rough.samples.iter_mut().enumerate() {
            s.points[0][0] = if i % 2 == 0 { 0.4 } else { 0.5 };
        }
        rough.smooth(4);
        assert!((rough.samples[20].points[0][0] - 0.45).abs() < 0.01);
        assert_eq!(rough.samples[0].points[0][0], 0.4, "the ends stay");
        rough.samples[3].points.pop();
        assert!(rough.check().is_err());
    }
}
