//! Color workspace: input LUT and chroma key per clip (scopes are computed in `on_preview`, see `crate::scopes`).

use super::App;
use slint::{ComponentHandle, Model};
use std::rc::Rc;
use yarumi_core::ClipId;
use yarumi_timeline::{
    ChromaKey, ColorWheels, Curves, EditCommand, KeyBy, Mask, MaskOp, MaskShape, Prop, TrackKind, Wheel,
};
use yarumi_ui::{ColorUi, CurvePt, MainWindow, WheelVal};

impl App {
    /// Selected clips on video tracks.
    pub(super) fn lut_targets(&self) -> Vec<ClipId> {
        let seq = self.seq();
        self.selection
            .iter()
            .copied()
            .filter(|id| {
                seq.find_clip(*id)
                    .is_some_and(|(t, _)| seq.tracks[t].kind == TrackKind::Video)
            })
            .collect()
    }

    pub(super) fn refresh_color(&self, ui: &MainWindow) {
        let g = ui.global::<ColorUi>();
        let targets = self.lut_targets();
        let luts: Vec<_> = targets
            .iter()
            .filter_map(|id| self.clip(*id))
            .map(|c| c.lut.clone())
            .collect();
        g.set_lut_target(!targets.is_empty());
        g.set_lut(
            match luts.first() {
                None | Some(None) if luts.iter().all(Option::is_none) => String::new(),
                Some(first) if luts.iter().all(|l| l == first) => first
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                _ => "mixed".into(),
            }
            .into(),
        );
        let (w, mixed) = self.current_wheels();
        let val = |w: Wheel| WheelVal {
            x: w.x,
            y: w.y,
            master: w.master,
        };
        let vals = [val(w.lift), val(w.gamma), val(w.gain)];
        let model = g.get_wheels();
        // Only replace the model when the values change, so a drag in progress is not reset.
        if !(model.row_count() == 3 && (0..3).all(|i| model.row_data(i) == Some(vals[i].clone()))) {
            g.set_wheels(slint::ModelRc::from(std::rc::Rc::new(slint::VecModel::from(
                vals.to_vec(),
            ))));
        }
        g.set_wheels_mixed(mixed);
        g.set_curves_mixed(self.current_curves().1);
        self.show_curve(&g);
        let keys: Vec<Option<ChromaKey>> = targets.iter().filter_map(|id| self.clip(*id)).map(|c| c.key).collect();
        let shared = keys
            .first()
            .copied()
            .flatten()
            .filter(|k| keys.iter().all(|o| *o == Some(*k)));
        g.set_key_mixed(shared.is_none() && keys.iter().any(Option::is_some));
        g.set_key_on(shared.is_some());
        if let Some(k) = shared {
            let [r, gr, b] = k.color;
            g.set_key_hex(match k.by {
                KeyBy::Colour => super::motion::hex([r, gr, b, 255]).into(),
                KeyBy::Dark => "dark".into(),
                KeyBy::Bright => "bright".into(),
            });
            g.set_key_grow(k.grow);
            g.set_key_feather(k.feather);
            g.set_key_matte(k.show_matte);
            g.set_key_color(slint::Color::from_rgb_u8(r, gr, b));
            g.set_key_tolerance(k.tolerance);
            g.set_key_softness(k.softness);
            g.set_key_spill(k.spill);
        } else {
            g.set_key_hex("".into());
        }
        let masks: Vec<Option<Mask>> = targets.iter().filter_map(|id| self.clip(*id)).map(|c| c.mask).collect();
        let shared = masks.first().copied().filter(|m| masks.iter().all(|o| o == m));
        g.set_mask_shape(match shared {
            None => -1,
            Some(None) => 0,
            Some(Some(m)) => match m.shape {
                MaskShape::Rectangle => 1,
                MaskShape::Ellipse => 2,
                MaskShape::Freeform(_) => 3,
            },
        });
        if let Some(Some(m)) = shared {
            g.set_mask_invert(m.invert);
            g.set_mask_curved(matches!(m.shape, MaskShape::Freeform(o) if o.smooth()));
        }
        let keys = targets
            .first()
            .and_then(|id| self.clip(*id))
            .map_or(0, |c| c.params.shape.len());
        g.set_mask_shape_keys(keys as i32);
        let one = self.mask_clip();
        g.set_mask_count(one.map_or(0, |c| c.mask_count()) as i32);
        g.set_mask_index(one.map_or(0, |c| c.mask_index()) as i32);
        g.set_mask_op(one.map_or(0, |c| c.masks.op as i32));
        self.refresh_mask_values(ui);
    }

    /// The mask fields at the playhead (keyframed values move with it); cheap, so run on every frame.
    pub(super) fn refresh_mask_values(&self, ui: &MainWindow) {
        let g = ui.global::<ColorUi>();
        let Some(c) = self
            .current_mask()
            .and(self.lut_targets().first().and_then(|id| self.clip(*id)))
        else {
            return;
        };
        let mut vals = Prop::MASK.map(|p| c.param(p, self.playhead) as f32);
        // Shape keys set the box; show it as drawn.
        if !c.params.shape.is_empty()
            && let Some(m) = c.mask_at(c.source_frame(self.playhead.clamp(c.start, c.end() - 1)))
        {
            vals[..4].copy_from_slice(&[m.x, m.y, m.width, m.height]);
        }
        let model = g.get_mask_values();
        if !(model.row_count() == 5 && (0..5).all(|i| model.row_data(i) == Some(vals[i]))) {
            g.set_mask_values(slint::ModelRc::from(std::rc::Rc::new(slint::VecModel::from(
                vals.to_vec(),
            ))));
        }
    }

    /// The selected clip if it is the only one; its masks can be listed.
    fn mask_clip(&self) -> Option<&yarumi_timeline::Clip> {
        match self.lut_targets()[..] {
            [id] => self.clip(id),
            _ => None,
        }
    }

    fn add_mask(&mut self) {
        let Some((clip, m)) = self.mask_clip().and_then(|c| Some((c.id, c.mask?))) else {
            return;
        };
        self.exec(EditCommand::AddMask {
            clip,
            // Beside the one it is copied from, so that it can be seen.
            mask: Mask {
                x: if m.x > 50.0 { m.x - 20.0 } else { m.x + 20.0 },
                ..m
            },
            op: MaskOp::Add,
        });
        self.refresh();
    }

    /// Edits mask `index`; `op` below zero leaves what it does.
    fn edit_mask(&mut self, index: i32, op: i32) {
        let Some(c) = self.mask_clip() else { return };
        let (clip, index) = (c.id, index.max(0) as usize);
        let op = match op {
            0 => MaskOp::Add,
            1 => MaskOp::Subtract,
            2 => MaskOp::Intersect,
            _ => c.with_mask(index).masks.op,
        };
        if index != c.mask_index() || op != c.masks.op {
            self.exec(EditCommand::EditMask { clip, index, op });
            self.refresh();
        }
    }

    /// The selected clips' shared mask, if they have one.
    fn current_mask(&self) -> Option<Mask> {
        let targets = self.lut_targets();
        let first = self.clip(*targets.first()?)?.mask?;
        targets
            .iter()
            .all(|id| self.clip(*id).is_some_and(|c| c.mask == Some(first)))
            .then_some(first)
    }

    /// Curved or straight edges for the selected freeform masks.
    fn set_mask_curved(&mut self, on: bool) {
        if let Some(
            m @ Mask {
                shape: MaskShape::Freeform(o),
                ..
            },
        ) = self.current_mask()
        {
            self.set_mask(Some(Mask {
                shape: MaskShape::Freeform(o.with_smooth(on)),
                ..m
            }));
        }
    }

    /// Turns shape keyframes on (a first key holding the shape at the playhead) or off (the shape at the
    /// playhead stays) for the first selected clip's freeform mask.
    fn set_mask_animated(&mut self, on: bool) {
        let Some(id) = self.lut_targets().first().copied() else {
            return;
        };
        let Some(c) = self.clip(id).cloned() else { return };
        let frame = c.source_frame(self.playhead.clamp(c.start, c.end() - 1));
        let Some(now) = c.mask_at(frame) else { return };
        let Some(corners) = now.corner_points().and_then(|p| yarumi_timeline::Outline::new(&p)) else {
            return self.status("Only freeform masks have shape keys", true);
        };
        let mut params = c.params.clone();
        params.shape = if on {
            vec![yarumi_timeline::ShapeKey { frame, corners }]
        } else {
            Vec::new()
        };
        // shortcut: turning keys off is two undo steps (the baked shape, then the keys).
        if !on {
            self.exec(EditCommand::SetMask {
                clips: vec![id],
                mask: Some(now),
            });
        }
        self.exec(EditCommand::SetParams {
            clip: id,
            params: Box::new(params),
        });
        self.refresh();
    }

    fn set_mask(&mut self, mask: Option<Mask>) {
        let clips = self.lut_targets();
        if clips.is_empty() {
            return;
        }
        self.exec(EditCommand::SetMask { clips, mask });
        self.refresh();
    }

    fn set_mask_shape(&mut self, i: i32) {
        let shape = match i {
            1 => MaskShape::Rectangle,
            2 => MaskShape::Ellipse,
            3 => match self.current_mask() {
                Some(
                    m @ Mask {
                        shape: MaskShape::Freeform(_),
                        ..
                    },
                ) => return self.set_mask(Some(m)),
                _ => MaskShape::Freeform(yarumi_timeline::Outline::hexagon()),
            },
            _ => return self.set_mask(None),
        };
        // Keep the placement when only the shape changes.
        let mask = self.current_mask().map_or(Mask::new(shape), |m| Mask { shape, ..m });
        self.set_mask(Some(mask));
    }

    fn set_mask_param(&mut self, which: i32, v: f32) {
        let Some(mut m) = self.current_mask() else { return };
        if !v.is_finite() {
            return;
        }
        let prop = Prop::MASK[which.clamp(0, 4) as usize];
        let targets = self.lut_targets();
        // A keyed shape: move or resize the shape at the playhead and key it there.
        if which < 4
            && let Some(c) = targets
                .first()
                .and_then(|id| self.clip(*id))
                .filter(|c| !c.params.shape.is_empty())
            && let Some(mut now) = c.mask_at(c.source_frame(self.playhead.clamp(c.start, c.end() - 1)))
        {
            let id = c.id;
            match which {
                0 => now.x = v,
                1 => now.y = v,
                2 => now.width = v,
                _ => now.height = v,
            }
            self.key_shape(id, &now.clamped());
            return self.refresh();
        }
        if targets
            .iter()
            .any(|id| self.clip(*id).is_some_and(|c| c.params.get(prop).animated()))
        {
            // Keyframed: set (or add) a key at the playhead on each clip.
            for clip in targets {
                let Some(c) = self.clip(clip) else { continue };
                let frame = self.playhead.clamp(c.start, c.end() - 1);
                self.exec(EditCommand::SetParam {
                    clip,
                    prop,
                    frame,
                    value: v as f64,
                });
            }
            return self.refresh();
        }
        match which {
            0 => m.x = v,
            1 => m.y = v,
            2 => m.width = v,
            3 => m.height = v,
            _ => m.feather = v,
        }
        self.set_mask(Some(m));
    }

    /// The selected clips' curves, and whether they differ (then identity is shown).
    fn current_curves(&self) -> (Curves, bool) {
        let all: Vec<&Curves> = self
            .lut_targets()
            .iter()
            .filter_map(|id| self.clip(*id))
            .map(|c| &c.curves)
            .collect();
        match all.first() {
            Some(f) if all.iter().all(|c| c == f) => ((*f).clone(), false),
            Some(_) => (Curves::default(), true),
            None => (Curves::default(), false),
        }
    }

    fn curve_channel(&self) -> usize {
        self.ui
            .upgrade()
            .map_or(0, |ui| ui.global::<ColorUi>().get_curve_channel().clamp(0, 3) as usize)
    }

    /// Points of the edited curve as shown: the live drag, else the stored curve (identity = its two ends).
    fn shown_curve(&self) -> Vec<[f32; 2]> {
        if let Some((p, _)) = &self.curve_drag {
            return p.clone();
        }
        let c = self.current_curves().0.channel(self.curve_channel()).clone();
        if c.is_empty() { vec![[0.0, 0.0], [1.0, 1.0]] } else { c }
    }

    fn show_curve(&self, g: &ColorUi) {
        let pts = self.shown_curve();
        let path = (0..=64)
            .map(|i| {
                let x = i as f32 / 64.0;
                let y = yarumi_timeline::eval_curve(&pts, x);
                format!(
                    "{} {:.1} {:.1}",
                    if i == 0 { "M" } else { "L" },
                    x * 256.0,
                    (1.0 - y) * 256.0
                )
            })
            .collect::<Vec<_>>()
            .join(" ");
        g.set_curve_path(path.into());
        let model: Vec<CurvePt> = pts.iter().map(|p| CurvePt { x: p[0], y: p[1] }).collect();
        g.set_curve_points(slint::ModelRc::from(std::rc::Rc::new(slint::VecModel::from(model))));
    }

    fn commit_curve(&mut self, pts: Vec<[f32; 2]>) {
        let clips = self.lut_targets();
        if clips.is_empty() {
            return;
        }
        let (mut curves, _) = self.current_curves();
        *curves.channel_mut(self.curve_channel()) = pts;
        self.exec(EditCommand::SetCurves { clips, curves });
        self.refresh();
    }

    fn curve_down(&mut self, x: f32, y: f32) {
        let Some(drag) = grab_or_add(self.shown_curve(), x, y) else {
            return;
        };
        self.curve_drag = Some(drag);
        if let Some(ui) = self.ui.upgrade() {
            self.show_curve(&ui.global::<ColorUi>());
        }
    }

    fn curve_move(&mut self, x: f32, y: f32) {
        let Some((pts, i)) = &mut self.curve_drag else { return };
        drag_point(pts, *i, x, y);
        if let Some(ui) = self.ui.upgrade() {
            self.show_curve(&ui.global::<ColorUi>());
        }
    }

    /// The selected clips' wheels, and whether they differ (then identity is shown).
    fn current_wheels(&self) -> (ColorWheels, bool) {
        let all: Vec<ColorWheels> = self
            .lut_targets()
            .iter()
            .filter_map(|id| self.clip(*id))
            .map(|c| c.wheels)
            .collect();
        match all.first() {
            Some(f) if all.iter().all(|w| w == f) => (*f, false),
            Some(_) => (ColorWheels::default(), true),
            None => (ColorWheels::default(), false),
        }
    }

    fn set_wheels(&mut self, wheels: ColorWheels) {
        let clips = self.lut_targets();
        if !clips.is_empty() {
            self.exec(EditCommand::SetWheels { clips, wheels });
            self.refresh();
        }
    }

    /// The selected clips' shared key, if they have one.
    fn current_key(&self) -> Option<ChromaKey> {
        let targets = self.lut_targets();
        let first = self.clip(*targets.first()?)?.key?;
        targets
            .iter()
            .all(|id| self.clip(*id).is_some_and(|c| c.key == Some(first)))
            .then_some(first)
    }

    /// Whether every selected video clip has a key.
    pub(super) fn key_on(&self) -> bool {
        let targets = self.lut_targets();
        !targets.is_empty() && targets.iter().all(|id| self.clip(*id).is_some_and(|c| c.key.is_some()))
    }

    pub(super) fn set_key(&mut self, hex: &str) {
        let clips = self.lut_targets();
        if clips.is_empty() {
            return;
        }
        let by = match hex {
            "dark" => Some(KeyBy::Dark),
            "bright" => Some(KeyBy::Bright),
            _ => None,
        };
        let key = if hex.trim().is_empty() {
            None
        } else if let Some(by) = by {
            let old = self.current_key().unwrap_or(ChromaKey::new(ChromaKey::GREEN));
            Some(ChromaKey { by, ..old })
        } else {
            let Some([r, g, b, _]) = super::motion::parse_hex(hex) else {
                self.status(format!("\"{hex}\" is not a colour; use #RRGGBB"), true);
                return;
            };
            // Keep tuned tolerance / softness / spill when only the colour changes.
            Some(ChromaKey {
                color: [r, g, b],
                by: KeyBy::Colour,
                ..self.current_key().unwrap_or(ChromaKey::new([r, g, b]))
            })
        };
        self.exec(EditCommand::SetKey { clips, key });
        self.refresh();
    }

    fn set_key_param(&mut self, which: i32, v: f32) {
        let Some(mut key) = self.current_key() else { return };
        if !v.is_finite() {
            return;
        }
        match which {
            0 => key.tolerance = v,
            1 => key.softness = v,
            2 => key.spill = v,
            3 => key.grow = v,
            4 => key.feather = v,
            _ => key.show_matte = v > 0.5,
        }
        let clips = self.lut_targets();
        self.exec(EditCommand::SetKey { clips, key: Some(key) });
        self.refresh();
    }

    fn load_lut(&mut self) {
        let targets = self.lut_targets();
        if targets.is_empty() {
            return;
        }
        let Some(path) = rfd::FileDialog::new()
            .set_title("Apply LUT")
            .add_filter("3D LUT", &["cube"])
            .pick_file()
        else {
            return;
        };
        // Validate before it reaches the timeline, so a bad file is reported here and not as offline frames.
        let check = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| yarumi_compositor::parse_cube(&t));
        match check {
            Ok(lut) => {
                self.exec(EditCommand::SetLut {
                    clips: targets,
                    lut: Some(path.clone()),
                });
                self.status(format!("Applied {} ({}³ LUT)", path.display(), lut.size), false);
            }
            Err(e) => self.status(format!("Could not use {}: {e}", path.display()), true),
        }
        self.refresh();
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<ColorUi>();
    let a = app.clone();
    g.on_curve_channel_changed(move || a.borrow_mut().refresh());
    let a = app.clone();
    g.on_curve_down(move |x, y| a.borrow_mut().curve_down(x, y));
    let a = app.clone();
    g.on_curve_move(move |x, y| a.borrow_mut().curve_move(x, y));
    let a = app.clone();
    g.on_curve_up(move || {
        let mut a = a.borrow_mut();
        if let Some((pts, _)) = a.curve_drag.take() {
            a.commit_curve(pts);
        }
    });
    let a = app.clone();
    g.on_curve_remove(move |x, y| {
        let mut a = a.borrow_mut();
        a.curve_drag = None;
        let pts = a.shown_curve();
        if let Some(pts) = remove_near(pts, x, y) {
            a.commit_curve(pts);
        }
    });
    let a = app.clone();
    g.on_reset_curve(move || a.borrow_mut().commit_curve(Vec::new()));
    let a = app.clone();
    g.on_set_wheel(move |i, x, y, master| {
        let mut a = a.borrow_mut();
        let (mut w, _) = a.current_wheels();
        let wheel = Wheel { x, y, master };
        match i {
            0 => w.lift = wheel,
            1 => w.gamma = wheel,
            _ => w.gain = wheel,
        }
        a.set_wheels(w);
    });
    let a = app.clone();
    g.on_reset_wheels(move || a.borrow_mut().set_wheels(ColorWheels::default()));
    let a = app.clone();
    g.on_set_key(move |h| a.borrow_mut().set_key(&h));
    let a = app.clone();
    g.on_set_key_param(move |i, v| a.borrow_mut().set_key_param(i, v));
    let a = app.clone();
    g.on_set_mask_shape(move |i| a.borrow_mut().set_mask_shape(i));
    let a = app.clone();
    g.on_set_mask_param(move |i, v| a.borrow_mut().set_mask_param(i, v));
    let a = app.clone();
    g.on_set_mask_invert(move |on| {
        let mut a = a.borrow_mut();
        if let Some(m) = a.current_mask() {
            a.set_mask(Some(Mask { invert: on, ..m }));
        }
    });
    let a = app.clone();
    g.on_set_mask_curved(move |on| a.borrow_mut().set_mask_curved(on));
    let a = app.clone();
    g.on_add_mask(move || a.borrow_mut().add_mask());
    let a = app.clone();
    g.on_edit_mask(move |i, op| a.borrow_mut().edit_mask(i, op));
    let a = app.clone();
    g.on_set_mask_animated(move |on| a.borrow_mut().set_mask_animated(on));
    let a = app.clone();
    g.on_load_lut(move || a.borrow_mut().load_lut());
    let a = app.clone();
    g.on_clear_lut(move || {
        let mut a = a.borrow_mut();
        let clips = a.lut_targets();
        a.exec(EditCommand::SetLut { clips, lut: None });
        a.refresh();
    });
}

/// Distance within which a press grabs an existing point (in curve units).
const GRAB: f32 = 0.06;

/// Press on the curve editor: grabs the nearest point within `GRAB`, else inserts one at the press (when
/// there is room). Returns the points and the grabbed index.
fn grab_or_add(mut pts: Vec<[f32; 2]>, x: f32, y: f32) -> Option<(Vec<[f32; 2]>, usize)> {
    let near = pts
        .iter()
        .enumerate()
        .map(|(i, p)| (i, (p[0] - x).hypot(p[1] - y)))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let idx = match near {
        Some((i, d)) if d < GRAB => i,
        _ if pts.len() < Curves::MAX_POINTS && pts.iter().all(|p| (p[0] - x).abs() >= Curves::MIN_GAP) => {
            let i = pts.partition_point(|p| p[0] < x);
            pts.insert(i, [x, y.clamp(0.0, 1.0)]);
            i
        }
        _ => return None,
    };
    Some((pts, idx))
}

/// Drags point `i`: end points keep their input; others stay between their neighbours.
fn drag_point(pts: &mut [[f32; 2]], i: usize, x: f32, y: f32) {
    let last = pts.len() - 1;
    let nx = if i == 0 {
        0.0
    } else if i == last {
        1.0
    } else {
        x.clamp(pts[i - 1][0] + Curves::MIN_GAP, pts[i + 1][0] - Curves::MIN_GAP)
    };
    pts[i] = [nx, y.clamp(0.0, 1.0)];
}

/// Removes the interior point nearest the double-click, if within `GRAB`.
fn remove_near(mut pts: Vec<[f32; 2]>, x: f32, y: f32) -> Option<Vec<[f32; 2]>> {
    let (i, d) = (1..pts.len().saturating_sub(1))
        .map(|i| (i, (pts[i][0] - x).hypot(pts[i][1] - y)))
        .min_by(|p, q| p.1.total_cmp(&q.1))?;
    (d < GRAB).then(|| {
        pts.remove(i);
        pts
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_editing_adds_drags_and_removes_points() {
        let line = vec![[0.0, 0.0], [1.0, 1.0]];
        // Press in the middle adds a point there and grabs it.
        let (mut pts, i) = grab_or_add(line.clone(), 0.5, 0.5).unwrap();
        assert_eq!((pts.len(), i, pts[1]), (3, 1, [0.5, 0.5]));
        // Dragging stays between the neighbours and inside 0..1.
        drag_point(&mut pts, i, 1.5, 0.8);
        assert_eq!(pts[1], [1.0 - Curves::MIN_GAP, 0.8]);
        // Pressing near an existing point grabs it instead of adding one.
        let (pts2, j) = grab_or_add(pts.clone(), 0.97, 0.82).unwrap();
        assert_eq!((pts2.len(), j), (3, 1));
        // End points move only vertically.
        let mut ends = pts.clone();
        drag_point(&mut ends, 0, 0.3, 0.2);
        assert_eq!(ends[0], [0.0, 0.2]);
        // Double-click removes interior points only.
        assert_eq!(remove_near(pts.clone(), 0.98, 0.8).map(|p| p.len()), Some(2));
        assert_eq!(remove_near(line.clone(), 0.0, 0.0), None, "end points stay");
        assert_eq!(remove_near(pts, 0.3, 0.1), None, "nothing near");
        // No room: a press right next to an existing input (but far in output) adds nothing.
        assert!(grab_or_add(line, 0.005, 0.9).is_none());
    }
}
