//! Moving, scaling, turning and cropping the selected clip on the program monitor, and moving its anchor, with the
//! selection tool.

use super::App;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use yarumi_core::ClipId;
use yarumi_project::AssetSource;
use yarumi_timeline::{Clip, ClipParams, EditCommand, Prop, TrackKind};
use yarumi_ui::{MainWindow, TransformOverlay};

/// How near a handle holds the pointer, and how far the turning handle stands from the edge, in frame heights.
const GRAB: f32 = 0.03;
const STALK: f32 = 0.08;
/// Dragged this near the middle of the frame, in frame heights, a clip stays there.
const CENTRE: f64 = 0.012;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Move,
    Scale,
    Turn,
    /// The point it turns and scales around; the picture stays.
    Anchor,
    /// An edge, in the order of `Prop::CROP`.
    Crop(usize),
}

pub struct Drag {
    clip: ClipId,
    mode: Mode,
    /// Where it was pressed, in pixels of the sequence.
    from: (f64, f64),
    moved: bool,
    cmd: Option<EditCommand>,
}

/// Position, scale and rotation after a drag from `from` to `to`; the clip turns and grows around its position.
fn dragged(
    mode: Mode,
    old: [f64; 4],
    size: (f64, f64),
    from: (f64, f64),
    to: (f64, f64),
    steady: bool,
    hold: f64,
) -> [f64; 4] {
    let [x, y, scale, turn] = old;
    let pivot = (size.0 / 2.0 + x, size.1 / 2.0 + y);
    let arm = |p: (f64, f64)| (p.0 - pivot.0, p.1 - pivot.1);
    let (a, b) = (arm(from), arm(to));
    match mode {
        Mode::Move => {
            let (mut dx, mut dy) = (to.0 - from.0, to.1 - from.1);
            if steady && dx.abs() > dy.abs() {
                dy = 0.0;
            } else if steady {
                dx = 0.0;
            }
            let centred = |v: f64, d: f64| {
                if d != 0.0 && (v + d).abs() < hold * size.1 {
                    0.0
                } else {
                    (v + d).round()
                }
            };
            [centred(x, dx), centred(y, dy), scale, turn]
        }
        Mode::Scale => {
            let grown = scale * b.0.hypot(b.1) / a.0.hypot(a.1).max(1.0);
            [x, y, (grown * 10.0).round() / 10.0, turn]
        }
        Mode::Turn => {
            // The short way round.
            let by = (b.1.atan2(b.0) - a.1.atan2(a.0)).to_degrees();
            let turned = turn + (by + 540.0).rem_euclid(360.0) - 180.0;
            let turned = if steady {
                (turned / 15.0).round() * 15.0
            } else {
                turned.round()
            };
            [x, y, scale, turned]
        }
        Mode::Anchor | Mode::Crop(_) => old,
    }
}

/// The sides of what a crop leaves of the picture (0..1): left, top, right, bottom.
fn left_by_crop(crop: Option<[f64; 4]>) -> [f32; 4] {
    let [l, t, r, b] = crop.unwrap_or_default().map(|v| v as f32);
    [l, t, 1.0 - r, 1.0 - b]
}

/// The crop of `side` after dragging by `by` (shares of the picture) from `old`, all in percent.
fn cropped(old: [f64; 4], side: usize, by: (f64, f64)) -> f64 {
    let by = [by.0, by.1, -by.0, -by.1][side] * 100.0;
    let v = (old[side] + by).clamp(0.0, (99.0 - old[(side + 2) % 4]).max(0.0));
    // Near the edge nothing is cut.
    if v < 1.0 { 0.0 } else { (v * 10.0).round() / 10.0 }
}

/// Moves the anchor of `params` by (dx, dy) sequence pixels of the frame, and the position with it, so that the
/// picture stays where it is. `size`: the picture's size in sequence pixels before scaling, whose middle, corners and
/// edges hold the anchor.
fn anchored(params: &mut ClipParams, f: i64, (dx, dy): (f64, f64), size: (f64, f64), hold: f64) {
    let old = [Prop::AnchorX, Prop::AnchorY].map(|p| params.value(p, f));
    let (scale, turn) = (params.value(Prop::Scale, f) / 100.0, params.value(Prop::Rotation, f));
    if scale <= 0.0 {
        return;
    }
    let (sin, cos) = turn.to_radians().sin_cos();
    let held = |v: f64, half: f64| {
        let near = |to: &f64| (v - to).abs() * scale < 2.0 * hold * size.1;
        [0.0, -half, half].into_iter().find(near).unwrap_or(v.round())
    };
    let new = [
        held(old[0] + (dx * cos + dy * sin) / scale, size.0 / 2.0),
        held(old[1] + (dy * cos - dx * sin) / scale, size.1 / 2.0),
    ];
    let (ax, ay) = (new[0] - old[0], new[1] - old[1]);
    let still = !params.anchor_x.animated() && !params.anchor_y.animated();
    let before = params.clone();
    // How far that moves the picture at a frame.
    let by = |f: i64| {
        let scale = before.value(Prop::Scale, f) / 100.0;
        let (sin, cos) = before.value(Prop::Rotation, f).to_radians().sin_cos();
        [(ax * cos - ay * sin) * scale, (ax * sin + ay * cos) * scale]
    };
    for (i, p) in [Prop::PosX, Prop::PosY].into_iter().enumerate() {
        let pos = params.get_mut(p);
        if still && pos.animated() {
            // The anchor changes for the whole clip, so every key follows.
            for k in &mut pos.keys {
                k.value += by(k.frame)[i];
            }
        } else {
            pos.set(f, pos.at(f) + by(f)[i]);
        }
    }
    params.anchor_x.set(f, new[0]);
    params.anchor_y.set(f, new[1]);
}

const PROPS: [Prop; 4] = [Prop::PosX, Prop::PosY, Prop::Scale, Prop::Rotation];

impl App {
    /// As fractions of the frame: the clip's corners from the top left clockwise, the turning handle, the middles of
    /// the left, top, right and bottom edge of what the crop leaves, and the anchor.
    fn handles(&self, c: &Clip, at: i64) -> [(f32, f32); 10] {
        let p = self.placed(c, at);
        let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|uv| p.to_canvas(uv));
        let [l, t, r, b] = left_by_crop(self.seq().crop_at(c, at));
        let (x, y) = ((l + r) / 2.0, (t + b) / 2.0);
        let [left, top, right, bottom] = [(l, y), (x, t), (r, y), (x, b)].map(|uv| p.to_canvas(uv));
        let aspect = p.w as f32 / p.h as f32;
        let up = ((corners[0].0 - corners[3].0) * aspect, corners[0].1 - corners[3].1);
        let long = up.0.hypot(up.1).max(1e-4);
        // Inside when there is no room above.
        let stalk = STALK / self.look.zoom;
        let away = if top.1 + up.1 / long * stalk < 0.0 {
            -stalk
        } else {
            stalk
        };
        let turn = (top.0 + up.0 / long * away / aspect, top.1 + up.1 / long * away);
        // The anchor is drawn at the clip's position.
        let anchor = (
            (0.5 + c.param(Prop::PosX, at) / p.w as f64) as f32,
            (0.5 + c.param(Prop::PosY, at) / p.h as f64) as f32,
        );
        let [a, b, c, d] = corners;
        [a, b, c, d, turn, left, top, right, bottom, anchor]
    }

    /// What is held at a point of the frame.
    fn grabbed(points: &[(f32, f32); 10], aspect: f32, (fx, fy): (f32, f32), grab: f32) -> Option<Mode> {
        let away = |p: (f32, f32), q: (f32, f32)| ((p.0 - q.0) * aspect).hypot(p.1 - q.1);
        // Small pictures keep some room between their handles, to be moved by.
        let small = away(points[5], points[7]).min(away(points[6], points[8])) / 4.0;
        let near = points.iter().enumerate().filter_map(|(i, p)| {
            let (mode, reach) = match i {
                0..4 => (Mode::Scale, grab),
                4 => (Mode::Turn, grab),
                // Its middle is also where one takes a picture to move it.
                9 => (Mode::Anchor, small.min(grab / 2.0)),
                _ => (Mode::Crop(i - 5), small.min(grab)),
            };
            let d = away(*p, (fx, fy));
            (d < reach).then_some((mode, d))
        });
        near.min_by(|a, b| a.1.total_cmp(&b.1)).map(|n| n.0)
    }

    fn can_transform(&self, c: &Clip) -> bool {
        let plain = |s: &AssetSource| {
            !matches!(
                s,
                AssetSource::Adjustment {} | AssetSource::Camera {} | AssetSource::Light {} | AssetSource::Particles {}
            )
        };
        // Layers in space, pinned ones and those that hang on another have tools of their own.
        !c.layer.space
            && c.layer.parent.is_none()
            && self.seq().pin_at(c, self.playhead).is_none()
            && self.project.asset(c.asset).is_some_and(|a| plain(&a.source))
    }

    /// The selected picture under the playhead, as it is shown.
    fn transformed(&self) -> Option<Clip> {
        let real = self.seq();
        let seq = self.shown.as_ref().unwrap_or(real);
        let mut tracks = seq
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Video && !t.hidden && !t.locked);
        let c = tracks.find_map(|t| {
            let mut clips = t.clips.iter();
            clips.find(|c| self.selection.contains(&c.id) && c.contains(self.playhead))
        })?;
        (c.enabled && self.can_transform(c)).then(|| c.clone())
    }

    pub(super) fn refresh_transform(&self, ui: &MainWindow) {
        let g = ui.global::<TransformOverlay>();
        let on = ui.get_tool() == 0 && ui.get_workspace() == 2 && !self.transport.is_playing();
        g.set_active(on);
        let pts: Vec<f32> = match self.transformed().filter(|_| on) {
            Some(c) => self
                .handles(&c, self.playhead)
                .iter()
                .flat_map(|p| [p.0, p.1])
                .collect(),
            None => Vec::new(),
        };
        let aspect = self.seq().width as f32 / self.seq().height.max(1) as f32;
        let mut path = String::new();
        for (i, p) in pts.as_chunks::<2>().0.iter().take(4).enumerate() {
            let step = if i == 0 { "M" } else { "L" };
            path += &format!("{step} {:.1} {:.1} ", p[0] * 1000.0 * aspect, p[1] * 1000.0);
        }
        if !path.is_empty() {
            path += "Z";
        }
        // What a crop leaves.
        if let Some(c) = self.transformed().filter(|_| on)
            && let crop @ Some(_) = self.seq().crop_at(&c, self.playhead)
        {
            let ([l, t, r, b], p) = (left_by_crop(crop), self.placed(&c, self.playhead));
            for (i, uv) in [(l, t), (r, t), (r, b), (l, b)].into_iter().enumerate() {
                let (x, y) = p.to_canvas(uv);
                let step = if i == 0 { " M" } else { " L" };
                path += &format!("{step} {:.1} {:.1}", x * 1000.0 * aspect, y * 1000.0);
            }
            path += " Z";
        }
        g.set_path(path.into());
        g.set_points(ModelRc::new(VecModel::from(pts)));
    }

    fn transform_press(&mut self, fx: f32, fy: f32) {
        self.focus_program();
        let (w, h) = (self.seq().width as f64, self.seq().height as f64);
        let from = (fx as f64 * w, fy as f64 * h);
        let held = self.transformed().and_then(|c| {
            let points = self.handles(&c, self.playhead);
            Some((
                c.id,
                Self::grabbed(&points, (w / h) as f32, (fx, fy), GRAB / self.look.zoom)?,
            ))
        });
        let inside = |c: &Clip| {
            let at = self.placed(c, self.playhead).to_layer((fx, fy));
            let [l, t, r, b] = left_by_crop(self.seq().crop_at(c, self.playhead));
            at.is_some_and(|(u, v)| (l..=r).contains(&u) && (t..=b).contains(&v))
        };
        // The picture that is seen there: the topmost.
        let hit = || {
            let tracks = self.seq().tracks.iter().rev();
            let mut seen = tracks.filter(|t| t.kind == TrackKind::Video && !t.hidden && !t.locked);
            seen.find_map(|t| {
                let c = t.clips.iter().find(|c| c.contains(self.playhead) && c.enabled)?;
                (self.can_transform(c) && inside(c)).then_some((c.id, Mode::Move))
            })
        };
        let Some((clip, mode)) = held.or_else(hit) else {
            self.selection.clear();
            return self.refresh();
        };
        if !self.selection.contains(&clip) {
            self.selection = self.seq().together(clip).into_iter().collect();
        }
        self.transforming = Some(Drag {
            clip,
            mode,
            from,
            moved: false,
            cmd: None,
        });
        self.refresh();
    }

    fn transform_move(&mut self, fx: f32, fy: f32, steady: bool) {
        let Some(d) = &self.transforming else { return };
        let Some(c) = self.clip(d.clip) else { return };
        let size = (self.seq().width as f64, self.seq().height as f64);
        let to = (fx as f64 * size.0, fy as f64 * size.1);
        if !d.moved && (to.0 - d.from.0).hypot(to.1 - d.from.1) < size.1 * 0.006 / self.look.zoom as f64 {
            return;
        }
        let at = self.playhead.clamp(c.start, c.end() - 1);
        let f = c.source_frame(at);
        let old = PROPS.map(|p| c.param(p, at));
        let hold = CENTRE / self.look.zoom as f64;
        let new = dragged(d.mode, old, size, d.from, to, steady, hold);
        let mut params: ClipParams = c.params.clone();
        for (i, p) in PROPS.into_iter().enumerate() {
            if new[i] != old[i] {
                let (lo, hi) = p.range();
                params.get_mut(p).set(f, new[i].clamp(lo, hi));
            }
        }
        let place = self.placed(c, at);
        match d.mode {
            Mode::Anchor => {
                // `base` is in pixels of the sequence.
                let picture = (place.base.0 as f64, place.base.1 as f64);
                anchored(&mut params, f, (to.0 - d.from.0, to.1 - d.from.1), picture, hold);
            }
            Mode::Crop(side) => {
                let uv = |p: (f64, f64)| place.to_layer(((p.0 / size.0) as f32, (p.1 / size.1) as f32));
                let (Some(a), Some(b)) = (uv(d.from), uv(to)) else {
                    return;
                };
                let now = Prop::CROP.map(|p| c.param(p, at));
                let by = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
                params.get_mut(Prop::CROP[side]).set(f, cropped(now, side, by));
            }
            _ => {}
        }
        let cmd = EditCommand::SetParams {
            clip: d.clip,
            params: Box::new(params),
        };
        if let Some(d) = &mut self.transforming {
            d.moved = true;
            d.cmd = Some(cmd.clone());
        }
        self.live(cmd);
        if let Some(ui) = self.ui.upgrade() {
            self.refresh_transform(&ui);
        }
    }

    fn transform_release(&mut self) {
        let Some(d) = self.transforming.take() else { return };
        if let Some(cmd) = d.cmd {
            self.exec(cmd);
        }
        self.end_shown();
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<RefCell<App>>) {
    let g = ui.global::<TransformOverlay>();
    let a = app.clone();
    g.on_pressed(move |x, y| a.borrow_mut().transform_press(x, y));
    let a = app.clone();
    g.on_moved(move |x, y, steady| a.borrow_mut().transform_move(x, y, steady));
    let a = app.clone();
    g.on_released(move || a.borrow_mut().transform_release());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_moves_scales_and_turns() {
        let size = (1920.0, 1080.0);
        let old = [100.0, 0.0, 50.0, 0.0];
        let go = |mode, from, to, steady| dragged(mode, old, size, from, to, steady, CENTRE);
        assert_eq!(
            go(Mode::Move, (0.0, 0.0), (30.0, 40.0), false),
            [130.0, 40.0, 50.0, 0.0]
        );
        assert_eq!(go(Mode::Move, (0.0, 0.0), (30.0, 40.0), true), [100.0, 40.0, 50.0, 0.0]);
        assert_eq!(
            go(Mode::Move, (0.0, 0.0), (-95.0, 0.0), false)[0],
            0.0,
            "holds in the middle"
        );
        // Its middle is at (1060, 540).
        assert_eq!(go(Mode::Scale, (1160.0, 540.0), (1260.0, 540.0), false)[2], 100.0);
        assert_eq!(go(Mode::Turn, (1060.0, 440.0), (1160.0, 540.0), false)[3], 90.0);
        assert_eq!(go(Mode::Turn, (1060.0, 440.0), (960.0, 540.0), false)[3], -90.0);
        assert_eq!(
            go(Mode::Turn, (1060.0, 440.0), (1160.0, 530.0), true)[3],
            90.0,
            "in steps of 15"
        );
    }

    #[test]
    fn edges_crop_and_hold_at_nothing() {
        let old = [10.0, 0.0, 20.0, 0.0];
        assert_eq!(cropped(old, 0, (0.15, 0.4)), 25.0);
        assert_eq!(cropped(old, 2, (0.15, 0.0)), 5.0);
        assert_eq!(cropped(old, 0, (-0.095, 0.0)), 0.0, "holds at the edge");
        assert_eq!(cropped(old, 0, (2.0, 0.0)), 79.0, "something stays");
        assert_eq!(cropped(old, 3, (0.0, -0.3)), 30.0);
    }

    #[test]
    fn moving_the_anchor_leaves_the_picture() {
        let mut p = ClipParams::default();
        for (prop, v) in [
            (Prop::PosX, 100.0),
            (Prop::PosY, -40.0),
            (Prop::Scale, 150.0),
            (Prop::Rotation, 30.0),
        ] {
            p.get_mut(prop).value = v;
        }
        // Where the middle of the picture is drawn, as the timeline works it out.
        let middle = |p: &ClipParams, f| {
            let mut seq = yarumi_timeline::Sequence::new("s", yarumi_core::FrameRate::fps(25), 1920, 1080);
            let mut c = Clip::new(yarumi_core::AssetId::new(), "c", 0, 100, None);
            c.params = p.clone();
            seq.tracks[0].clips.push(c);
            let at = seq.placement(&seq.tracks[0].clips[0], f);
            (at.x, at.y)
        };
        let same = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1) < 1e-6;
        let was = middle(&p, 0);
        anchored(&mut p, 0, (333.0, 120.0), (1920.0, 1080.0), CENTRE);
        assert!(p.anchor_x.value > 100.0 && same(was, middle(&p, 0)));
        // It lands under the pointer.
        assert!((p.pos_x.value - 433.0).abs() < 2.0 && (p.pos_y.value - 80.0).abs() < 2.0);
        // With position keys the picture stays at each of them.
        p.pos_x.set_animated(0, true);
        p.pos_x.set(50, 900.0);
        let was = (middle(&p, 0), middle(&p, 50));
        anchored(&mut p, 50, (-200.0, 90.0), (1920.0, 1080.0), CENTRE);
        assert!(same(was.0, middle(&p, 0)) && same(was.1, middle(&p, 50)));
        // Near a corner it goes there.
        let mut p = ClipParams::default();
        anchored(&mut p, 0, (-950.0, -545.0), (1920.0, 1080.0), CENTRE);
        assert_eq!((p.anchor_x.value, p.pos_y.value), (-960.0, -540.0));
    }
}
