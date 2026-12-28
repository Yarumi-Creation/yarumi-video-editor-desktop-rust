//! Moving, scaling and turning the selected clip on the program monitor, with the selection tool.

use super::{App, mask_tool::Placement};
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
fn dragged(mode: Mode, old: [f64; 4], size: (f64, f64), from: (f64, f64), to: (f64, f64), steady: bool) -> [f64; 4] {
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
                if d != 0.0 && (v + d).abs() < CENTRE * size.1 {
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
    }
}

const PROPS: [Prop; 4] = [Prop::PosX, Prop::PosY, Prop::Scale, Prop::Rotation];

impl App {
    /// The clip's corners from the top left clockwise, then the turning handle, as fractions of the frame.
    fn handles(p: &Placement) -> [(f32, f32); 5] {
        let c = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|uv| p.to_canvas(uv));
        let aspect = p.w as f32 / p.h as f32;
        let top = ((c[0].0 + c[1].0) / 2.0, (c[0].1 + c[1].1) / 2.0);
        let up = (
            (top.0 - (c[2].0 + c[3].0) / 2.0) * aspect,
            top.1 - (c[2].1 + c[3].1) / 2.0,
        );
        let long = up.0.hypot(up.1).max(1e-4);
        // Inside when there is no room above.
        let away = if top.1 + up.1 / long * STALK < 0.0 {
            -STALK
        } else {
            STALK
        };
        let handle = (top.0 + up.0 / long * away / aspect, top.1 + up.1 / long * away);
        [c[0], c[1], c[2], c[3], handle]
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
            Some(c) => Self::handles(&self.placed(&c, self.playhead))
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
        g.set_path(path.into());
        g.set_points(ModelRc::new(VecModel::from(pts)));
    }

    fn transform_press(&mut self, fx: f32, fy: f32) {
        self.focus_program();
        let (w, h) = (self.seq().width as f64, self.seq().height as f64);
        let from = (fx as f64 * w, fy as f64 * h);
        let near = |p: (f32, f32)| ((p.0 - fx) * (w / h) as f32).hypot(p.1 - fy) < GRAB;
        let held = self.transformed().and_then(|c| {
            let points = Self::handles(&self.placed(&c, self.playhead));
            if near(points[4]) {
                Some((c.id, Mode::Turn))
            } else {
                points[..4].iter().any(|p| near(*p)).then_some((c.id, Mode::Scale))
            }
        });
        let inside = |c: &Clip| {
            let at = self.placed(c, self.playhead).to_layer((fx, fy));
            at.is_some_and(|(u, v)| (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v))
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
        if !d.moved && (to.0 - d.from.0).hypot(to.1 - d.from.1) < size.1 * 0.006 {
            return;
        }
        let at = self.playhead.clamp(c.start, c.end() - 1);
        let old = PROPS.map(|p| c.param(p, at));
        let new = dragged(d.mode, old, size, d.from, to, steady);
        let mut params: ClipParams = c.params.clone();
        for (i, p) in PROPS.into_iter().enumerate() {
            if new[i] != old[i] {
                let (lo, hi) = p.range();
                params.get_mut(p).set(c.source_frame(at), new[i].clamp(lo, hi));
            }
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
        let go = |mode, from, to, steady| dragged(mode, old, size, from, to, steady);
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
}
