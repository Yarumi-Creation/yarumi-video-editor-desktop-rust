//! Mask tool (timeline tool 13) on the program monitor: the selected video clip's mask is outlined in
//! place, following the clip's position, scale and rotation. Dragging inside moves it, dragging the corner
//! handle resizes it about its centre, dragging elsewhere draws a new one. One undo step per drag (one
//! per changed value when the mask is keyframed). Freeform masks also show their corners: drag one to
//! move it, drag a mid-edge dot to add a corner, drop a corner on a neighbour to remove it.

use super::App;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::rc::Rc;
use yarumi_compositor::space::{base_size, inverse_map, place};
use yarumi_compositor::{Xform, canvas_to_layer, layer_to_canvas};
use yarumi_core::ClipId;
use yarumi_timeline::{EditCommand, Mask, MaskShape, Outline, Prop, TrackKind};
use yarumi_ui::{MainWindow, MaskOverlay};

/// Tool id of the mask tool in `Tools` (timeline.slint).
pub(super) const MASK_TOOL: i32 = 13;
/// Corner handle grab radius, as a fraction of the frame height.
const GRAB: f32 = 0.03;

#[derive(Clone, Copy)]
enum Mode {
    Move,
    Resize,
    Draw,
    /// A freeform corner, by index.
    Corner(usize),
}

/// A freeform mask's corners in its clip's frame (0..1); empty for other shapes.
fn outline(m: &Mask) -> Vec<(f32, f32)> {
    m.corner_points()
        .unwrap_or_default()
        .into_iter()
        .map(|p| (p[0], p[1]))
        .collect()
}

/// The outline as drawn (along the curve when it is curved), in the clip's frame.
fn drawn(m: &Mask) -> Vec<(f32, f32)> {
    let MaskShape::Freeform(o) = m.shape else {
        return Vec::new();
    };
    let [(l, t), _, (r, b), _] = corners(m);
    o.polygon()
        .iter()
        .map(|p| (l + p[0] * (r - l), t + p[1] * (b - t)))
        .collect()
}

/// Where a new corner goes on each edge (corner `i` to `i + 1`): the middle of the drawn edge.
fn edge_middles(m: &Mask) -> Vec<(f32, f32)> {
    let (pts, line) = (outline(m), drawn(m));
    let n = pts.len();
    if line.len() == n * Outline::STEPS {
        (0..n).map(|i| line[i * Outline::STEPS + Outline::STEPS / 2]).collect()
    } else {
        (0..n)
            .map(|i| {
                (
                    (pts[i].0 + pts[(i + 1) % n].0) / 2.0,
                    (pts[i].1 + pts[(i + 1) % n].1) / 2.0,
                )
            })
            .collect()
    }
}

/// `m` with its freeform corners at `pts` (clip frame); centre and size become their bounding box.
fn with_outline(m: &Mask, pts: &[(f32, f32)]) -> Mask {
    let pts: Vec<[f32; 2]> = pts.iter().map(|p| [p.0, p.1]).collect();
    m.with_corner_points(&pts).unwrap_or(*m)
}

pub(super) struct Drag {
    clip: ClipId,
    mode: Mode,
    /// Press point in the clip's frame (0..1).
    from: (f32, f32),
    orig: Mask,
    mask: Mask,
}

/// The selected clip's placement at a frame: transform and fitted size on the `w`×`h` canvas.
pub(super) struct Placement {
    clip: ClipId,
    x: Xform,
    pub(super) base: (f32, f32),
    pub(super) w: u32,
    pub(super) h: u32,
    mask: Option<Mask>,
    /// Pinned or in space: from the canvas to the picture and back, in place of `x`.
    bent: Option<([f64; 9], [f64; 9])>,
}

/// (x, y) through a map between planes; `None` behind the viewer.
fn through(m: &[f64; 9], (x, y): (f32, f32)) -> Option<(f32, f32)> {
    let r = |i: usize| m[i] * x as f64 + m[i + 1] * y as f64 + m[i + 2];
    let s = r(6);
    (s > 1e-9).then(|| ((r(0) / s) as f32, (r(3) / s) as f32))
}

impl Placement {
    pub(super) fn to_canvas(&self, (u, v): (f32, f32)) -> (f32, f32) {
        if let Some((_, back)) = &self.bent {
            // Behind the viewer it is nowhere on the canvas.
            return through(back, (u, v)).unwrap_or((-1e3, -1e3));
        }
        let (px, py) = layer_to_canvas(&self.x, self.base, self.w, self.h, (u, v));
        (px / self.w as f32, py / self.h as f32)
    }

    pub(super) fn to_layer(&self, (fx, fy): (f32, f32)) -> Option<(f32, f32)> {
        if let Some((map, _)) = &self.bent {
            return through(map, (fx, fy));
        }
        canvas_to_layer(
            &self.x,
            self.base,
            self.w,
            self.h,
            (fx * self.w as f32, fy * self.h as f32),
        )
    }
}

/// Corners of `m` in its clip's frame (0..1): top-left, top-right, bottom-right, bottom-left.
fn corners(m: &Mask) -> [(f32, f32); 4] {
    let (cx, cy, hw, hh) = (m.x / 100.0, m.y / 100.0, m.width / 200.0, m.height / 200.0);
    [
        (cx - hw, cy - hh),
        (cx + hw, cy - hh),
        (cx + hw, cy + hh),
        (cx - hw, cy + hh),
    ]
}

/// The mask after dragging from `from` to `to` (clip frame, 0..1).
fn dragged(mode: Mode, orig: &Mask, from: (f32, f32), to: (f32, f32)) -> Mask {
    let pct = |v: f32| v * 100.0;
    let m = match mode {
        Mode::Move => Mask {
            x: orig.x + pct(to.0 - from.0),
            y: orig.y + pct(to.1 - from.1),
            ..*orig
        },
        Mode::Resize => Mask {
            width: 2.0 * (pct(to.0) - orig.x).abs(),
            height: 2.0 * (pct(to.1) - orig.y).abs(),
            ..*orig
        },
        Mode::Draw => Mask {
            x: pct((from.0 + to.0) / 2.0),
            y: pct((from.1 + to.1) / 2.0),
            width: pct((to.0 - from.0).abs()),
            height: pct((to.1 - from.1).abs()),
            ..*orig
        },
        Mode::Corner(i) => {
            let mut pts = outline(orig);
            if let Some(p) = pts.get_mut(i) {
                *p = (to.0.clamp(0.0, 1.0), to.1.clamp(0.0, 1.0));
            }
            with_outline(orig, &pts)
        }
    };
    m.clamped()
}

impl App {
    fn mask_tool_on(&self) -> bool {
        self.ui.upgrade().is_some_and(|ui| ui.get_tool() == MASK_TOOL)
    }

    /// The first selected video clip under the playhead, placed as the compositor draws it.
    fn mask_placement(&self) -> Option<Placement> {
        let seq = self.seq();
        let frame = self.playhead;
        let c = self.selection.iter().find_map(|id| {
            let (t, i) = seq.find_clip(*id)?;
            let c = &seq.tracks[t].clips[i];
            (seq.tracks[t].kind == TrackKind::Video && c.contains(frame)).then_some(c)
        })?;
        Some(self.placed(c, frame))
    }

    /// `c` placed as the compositor draws it.
    pub(super) fn placed(&self, c: &yarumi_timeline::Clip, frame: i64) -> Placement {
        let seq = self.seq();
        let (w, h) = (seq.width.max(1), seq.height.max(1));
        // Particles cover the whole frame, wherever they fly.
        let swarm = self.is_source(c.id, &yarumi_project::AssetSource::Particles {});
        let x = match swarm {
            true => Xform::IDENTITY,
            false => yarumi_compositor::clip_xform(seq, c, frame),
        };
        let base = base_size(&self.project, seq, c);
        let map = match seq.pin_at(c, frame) {
            Some(corners) => yarumi_compositor::pinned(corners),
            None if c.layer.space && !swarm => place(&self.project, seq, c, frame).map(|p| p.pin),
            None => None,
        };
        let map = map.map(|m| m.map(f64::from));
        Placement {
            clip: c.id,
            x,
            base,
            w,
            h,
            mask: seq.mask_at(c, frame),
            bent: map.and_then(|m| Some((m, inverse_map(&m)?))),
        }
    }

    pub(super) fn refresh_mask_overlay(&self, ui: &MainWindow) {
        let g = ui.global::<MaskOverlay>();
        let on = self.mask_tool_on();
        let place = on.then(|| self.mask_placement()).flatten();
        let mask = match (&self.mask_drag, &place) {
            (Some(d), Some(p)) if d.clip == p.clip => Some(d.mask),
            (_, Some(p)) => p.mask,
            _ => None,
        };
        g.set_active(on);
        g.set_hint(
            match (on, &place, mask) {
                (false, ..) => "",
                (_, None, _) => "Mask tool: select a video clip under the playhead",
                (_, Some(_), None) => "Mask tool: drag on the picture to draw a mask on the selected clip",
                (_, _, Some(Mask { shape: MaskShape::Freeform(_), .. })) => {
                    "Mask tool: drag a corner to move it, a dot to add one, a corner onto its neighbour to remove it; inside moves, the filled handle resizes"
                }
                _ => "Mask tool: drag inside to move, the square handle to resize, outside to draw a new mask",
            }
            .into(),
        );
        let shape: Vec<(f32, f32)> = match (&place, mask) {
            (Some(p), Some(m)) => outline(&m).into_iter().map(|uv| p.to_canvas(uv)).collect(),
            _ => Vec::new(),
        };
        let mids: Vec<(f32, f32)> = match (&place, mask) {
            (Some(p), Some(m)) if shape.len() < Outline::MAX => {
                edge_middles(&m).into_iter().map(|uv| p.to_canvas(uv)).collect()
            }
            _ => Vec::new(),
        };
        let line: Vec<(f32, f32)> = match (&place, mask) {
            (Some(p), Some(m)) => drawn(&m).into_iter().map(|uv| p.to_canvas(uv)).collect(),
            _ => Vec::new(),
        };
        let set = |cur: ModelRc<f32>, v: Vec<f32>, put: &dyn Fn(ModelRc<f32>)| {
            if cur.iter().ne(v.iter().copied()) {
                put(ModelRc::from(Rc::new(VecModel::from(v))));
            }
        };
        set(g.get_corner_x(), shape.iter().map(|p| p.0).collect(), &|m| {
            g.set_corner_x(m)
        });
        set(g.get_corner_y(), shape.iter().map(|p| p.1).collect(), &|m| {
            g.set_corner_y(m)
        });
        set(g.get_mid_x(), mids.iter().map(|p| p.0).collect(), &|m| g.set_mid_x(m));
        set(g.get_mid_y(), mids.iter().map(|p| p.1).collect(), &|m| g.set_mid_y(m));
        let pts: Vec<f32> = match (place, mask) {
            (Some(p), Some(m)) => {
                let c = corners(&m).map(|uv| p.to_canvas(uv));
                let centre = p.to_canvas((m.x / 100.0, m.y / 100.0));
                c.iter()
                    .flat_map(|(x, y)| [*x, *y])
                    .chain([centre.0, centre.1])
                    .collect()
            }
            _ => Vec::new(),
        };
        let path = if shape.len() >= 3 {
            let aspect = self.seq().width as f32 / self.seq().height.max(1) as f32;
            let mut d = String::new();
            for (i, (x, y)) in line.iter().enumerate() {
                let cmd = if i == 0 { "M" } else { "L" };
                d += &format!("{cmd} {} {} ", (x * 1000.0 * aspect).round(), (y * 1000.0).round());
            }
            d + "Z"
        } else if pts.len() == 10 {
            let aspect = self.seq().width as f32 / self.seq().height.max(1) as f32;
            let k = |i: usize| (pts[i] * 1000.0 * if i.is_multiple_of(2) { aspect } else { 1.0 }).round();
            format!(
                "M {} {} L {} {} L {} {} L {} {} Z",
                k(0),
                k(1),
                k(2),
                k(3),
                k(4),
                k(5),
                k(6),
                k(7)
            )
        } else {
            String::new()
        };
        g.set_path(path.into());
        if g.get_points().iter().ne(pts.iter().copied()) {
            g.set_points(ModelRc::from(Rc::new(VecModel::from(pts))));
        }
    }

    fn mask_press(&mut self, fx: f32, fy: f32) {
        let Some(p) = self.mask_placement() else {
            return self.status("Select a video clip under the playhead to draw its mask", true);
        };
        let Some(at) = p.to_layer((fx, fy)) else { return };
        let aspect = p.w as f32 / p.h as f32;
        let near_to = |uv: (f32, f32)| {
            let (cx, cy) = p.to_canvas(uv);
            ((cx - fx) * aspect).hypot(cy - fy) < GRAB / self.look.zoom
        };
        let pts = p.mask.map(|m| outline(&m)).unwrap_or_default();
        let corner = pts.iter().position(|uv| near_to(*uv));
        let middles = p.mask.map(|m| edge_middles(&m)).unwrap_or_default();
        let mid = (pts.len() < Outline::MAX)
            .then(|| (0..pts.len()).find(|&i| near_to(middles[i])))
            .flatten();
        let (mode, orig) = match (p.mask, corner, mid) {
            (Some(m), Some(i), _) => (Mode::Corner(i), m),
            (Some(m), None, Some(i)) => {
                // A new corner at the edge's middle, dragged from there.
                let mut pts = pts.clone();
                pts.insert(i + 1, middles[i]);
                (Mode::Corner(i + 1), with_outline(&m, &pts))
            }
            (Some(m), ..) => {
                let near = near_to(corners(&m)[2]);
                let [(l, t), _, (r, b), _] = corners(&m);
                let inside = (l..=r).contains(&at.0) && (t..=b).contains(&at.1);
                let mode = if near {
                    Mode::Resize
                } else if inside {
                    Mode::Move
                } else {
                    Mode::Draw
                };
                (mode, m)
            }
            (None, ..) => (Mode::Draw, Mask::new(MaskShape::Rectangle)),
        };
        self.mask_drag = Some(Drag {
            clip: p.clip,
            mode,
            from: at,
            orig,
            mask: if matches!(mode, Mode::Draw) {
                dragged(mode, &orig, at, at)
            } else {
                orig
            },
        });
        self.refresh_overlay_only();
    }

    fn mask_move(&mut self, fx: f32, fy: f32) {
        let Some(p) = self.mask_placement() else { return };
        let Some(at) = p.to_layer((fx, fy)) else { return };
        if let Some(d) = &mut self.mask_drag {
            d.mask = dragged(d.mode, &d.orig, d.from, at);
        }
        self.refresh_overlay_only();
    }

    fn mask_release(&mut self) {
        let Some(mut d) = self.mask_drag.take() else { return };
        // A corner dropped on a neighbour is removed (a polygon keeps at least three).
        if let (Mode::Corner(i), Some(p)) = (d.mode, self.mask_placement()) {
            let mut pts = outline(&d.mask);
            let n = pts.len();
            let aspect = p.w as f32 / p.h as f32;
            let close = |a: (f32, f32), b: (f32, f32)| {
                let (a, b) = (p.to_canvas(a), p.to_canvas(b));
                ((a.0 - b.0) * aspect).hypot(a.1 - b.1) < GRAB / self.look.zoom
            };
            if n > 3 && (close(pts[i], pts[(i + 1) % n]) || close(pts[i], pts[(i + n - 1) % n])) {
                pts.remove(i);
                d.mask = with_outline(&d.mask, &pts);
            }
        }
        // A click without a drag draws nothing.
        if matches!(d.mode, Mode::Draw) && (d.mask.width < 0.5 || d.mask.height < 0.5) {
            return self.refresh_overlay_only();
        }
        if d.mask == d.orig {
            return self.refresh_overlay_only();
        }
        // A keyed freeform shape gets a shape key at the playhead (moves, resizes and corner edits alike).
        if self.key_shape(d.clip, &d.mask) {
            return self.refresh();
        }
        let Some(c) = self.clip(d.clip) else { return };
        let animated: Vec<Prop> = Prop::MASK[..4]
            .iter()
            .copied()
            .filter(|p| c.params.get(*p).animated())
            .collect();
        if animated.is_empty() || c.mask.is_none() {
            self.exec(EditCommand::SetMask {
                clips: vec![d.clip],
                mask: Some(d.mask),
            });
        } else {
            // Keyframed values get a key at the playhead; the others change the stored mask.
            let frame = self.playhead.clamp(c.start, c.end() - 1);
            let value = |p: Prop| match p {
                Prop::MaskX => d.mask.x,
                Prop::MaskY => d.mask.y,
                Prop::MaskWidth => d.mask.width,
                _ => d.mask.height,
            };
            self.exec(EditCommand::SetMask {
                clips: vec![d.clip],
                mask: Some(d.mask),
            });
            for prop in animated {
                self.exec(EditCommand::SetParam {
                    clip: d.clip,
                    prop,
                    frame,
                    value: value(prop) as f64,
                });
            }
        }
        self.refresh();
    }

    /// Sets (or adds) a shape key at the playhead holding `mask`'s corners, when `clip` has shape keys.
    pub(super) fn key_shape(&mut self, clip: yarumi_core::ClipId, mask: &Mask) -> bool {
        let Some(c) = self.clip(clip).filter(|c| !c.params.shape.is_empty()) else {
            return false;
        };
        let Some(corners) = mask.corner_points().and_then(|p| Outline::new(&p)) else {
            return false;
        };
        let frame = c.source_frame(self.playhead.clamp(c.start, c.end() - 1));
        let mut params = c.params.clone();
        match params.shape.binary_search_by_key(&frame, |k| k.frame) {
            Ok(i) => params.shape[i].corners = corners,
            Err(i) => params.shape.insert(i, yarumi_timeline::ShapeKey { frame, corners }),
        }
        self.exec(EditCommand::SetParams {
            clip,
            params: Box::new(params),
        });
        true
    }

    fn refresh_overlay_only(&self) {
        if let Some(ui) = self.ui.upgrade() {
            self.refresh_mask_overlay(&ui);
        }
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<MaskOverlay>();
    let a = app.clone();
    g.on_pressed(move |x, y| a.borrow_mut().mask_press(x, y));
    let a = app.clone();
    g.on_moved(move |x, y| a.borrow_mut().mask_move(x, y));
    let a = app.clone();
    g.on_released(move || a.borrow_mut().mask_release());
    let a = app.clone();
    ui.on_tool_changed(move || {
        let mut a = a.borrow_mut();
        a.mask_drag = None;
        a.refresh_overlay_only();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_moves_resizes_and_draws() {
        let m = Mask::new(MaskShape::Ellipse);
        let moved = dragged(Mode::Move, &m, (0.5, 0.5), (0.6, 0.45));
        assert!((moved.x - 60.0).abs() < 1e-3 && (moved.y - 45.0).abs() < 1e-3);
        assert_eq!((moved.width, moved.height, moved.shape), (m.width, m.height, m.shape));
        let resized = dragged(Mode::Resize, &m, (0.8, 0.8), (0.9, 0.6));
        assert!((resized.width - 80.0).abs() < 1e-3 && (resized.height - 20.0).abs() < 1e-3);
        assert_eq!((resized.x, resized.y), (m.x, m.y));
        let drawn = dragged(Mode::Draw, &m, (0.7, 0.2), (0.1, 0.4));
        assert!((drawn.x - 40.0).abs() < 1e-3 && (drawn.y - 30.0).abs() < 1e-3);
        assert!((drawn.width - 60.0).abs() < 1e-3 && (drawn.height - 20.0).abs() < 1e-3);
        // Clamped like masks set elsewhere: centre stays in the frame.
        assert_eq!(dragged(Mode::Move, &m, (0.5, 0.5), (3.0, 0.5)).x, 100.0);
        let [tl, _, br, _] = corners(&m);
        assert!((tl.0 - 0.2).abs() < 1e-6 && (tl.1 - 0.2).abs() < 1e-6 && br == (0.8, 0.8));
    }

    #[test]
    fn freeform_corners_drag_and_the_box_follows() {
        let m = Mask::new(MaskShape::Freeform(Outline::hexagon())); // box 0.2..0.8
        let pts = outline(&m);
        assert_eq!(pts.len(), 6);
        assert!((pts[2].0 - 0.8).abs() < 1e-6 && (pts[2].1 - 0.5).abs() < 1e-6);
        // Pulling the right corner out to 0.95 widens the box; the other corners stay put.
        let d = dragged(Mode::Corner(2), &m, pts[2], (0.95, 0.5));
        assert!((d.width - 75.0).abs() < 1e-3 && (d.x - 57.5).abs() < 1e-3);
        let after = outline(&d);
        for (i, (a, b)) in pts.iter().zip(&after).enumerate() {
            let want = if i == 2 { (0.95, 0.5) } else { *a };
            assert!((b.0 - want.0).abs() < 1e-4 && (b.1 - want.1).abs() < 1e-4, "corner {i}");
        }
        // Other drags keep the polygon's shape inside its box.
        assert_eq!(dragged(Mode::Move, &d, (0.5, 0.5), (0.4, 0.5)).shape, d.shape);
    }
}
