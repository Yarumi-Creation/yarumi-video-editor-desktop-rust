//! 3D panel of the VFX Studio: the layers in space seen from the front, above and the side, to be moved there, and
//! control of the camera in the viewer. Drags show live and commit one undo step on release.

use super::App;
use super::motion::{hex, parse_hex};
use super::vfx::{LABELS, layer_name, put};
use slint::{Color, ComponentHandle};
use std::rc::Rc;
use yarumi_compositor::space::{Camera, base_size, place};
use yarumi_core::ClipId;
use yarumi_project::AssetSource;
use yarumi_timeline::{Clip, EditCommand, Emitter, LightKind, Pose, Prop, Sequence, TrackKind, space::Vec3};
use yarumi_ui::{MainWindow, ParamsUi, SpaceItem, SpaceUi};

/// A drag in progress: the timeline as it would be on release, and the scale the views keep meanwhile.
#[derive(Default)]
pub(super) struct State {
    live: Option<Sequence>,
    /// Sequence pixels over the height of a view, and what is in its middle.
    scale: f64,
    middle: Vec3,
}

/// The axes of space that views show to the right and downwards, with their direction.
const VIEWS: [[(usize, f64); 2]; 3] = [[(0, 1.0), (1, 1.0)], [(0, 1.0), (2, -1.0)], [(2, -1.0), (1, 1.0)]];

/// Width of a view as a multiple of its height.
const WIDE: f64 = 1.5;

/// Prepares a new clip of a camera or a light: always in space, a light to the upper left in front of the picture.
pub(super) fn stand(source: &AssetSource, c: &mut Clip, (w, h): (u32, u32)) {
    c.layer.space |= matches!(source, AssetSource::Camera {} | AssetSource::Light {});
    if *source == (AssetSource::Light {}) {
        let (w, h) = (w as f64, h as f64);
        let at = [(Prop::PosX, -w / 4.0), (Prop::PosY, -h / 2.0), (Prop::PosZ, -h)];
        for (prop, v) in at {
            c.params.get_mut(prop).value = v.round();
        }
    }
}

impl App {
    fn source_of(&self, c: &Clip) -> Option<&AssetSource> {
        self.project.asset(c.asset).map(|a| &a.source)
    }

    /// The camera or light kind of clip, or neither.
    pub(super) fn is_source(&self, id: ClipId, source: &AssetSource) -> bool {
        self.clip(id).and_then(|c| self.source_of(c)) == Some(source)
    }

    /// The layers in space at the playhead.
    fn in_space<'a>(&self, seq: &'a Sequence) -> Vec<(usize, &'a Clip)> {
        let video = |t: &yarumi_timeline::Track| t.kind == TrackKind::Video && !t.hidden;
        let tracks = seq.tracks.iter().enumerate().filter(|(_, t)| video(t));
        let clips = tracks.flat_map(|(i, t)| t.clips.iter().map(move |c| (i, c)));
        clips
            .filter(|(_, c)| c.layer.space && c.enabled && c.contains(self.playhead))
            .collect()
    }

    fn camera_clip(&self) -> Option<ClipId> {
        let seq = self.seq();
        let mut all = self.in_space(seq).into_iter().rev().map(|(_, c)| c);
        all.find(|c| self.source_of(c) == Some(&AssetSource::Camera {}))
            .map(|c| c.id)
    }

    /// Lines that draw `c` in space, each a list of points.
    fn wires(&self, seq: &Sequence, c: &Clip) -> Vec<Vec<Vec3>> {
        let frame = self.playhead;
        let pose = seq.pose(c, frame);
        let size = seq.height as f64 / 15.0;
        match self.source_of(c) {
            Some(AssetSource::Camera {}) => {
                // The viewer, and the part of the plane it looks at that fills the picture.
                let camera = Camera::of(&self.project, seq, frame);
                let eye = camera.pose.at();
                let far = self.project_scale(&camera, &pose);
                let (w, h) = (seq.width as f64 * far / 2.0, seq.height as f64 * far / 2.0);
                let flat = Pose(pose.0.map(|r| {
                    let s = pose.scale().max(1e-9);
                    [r[0] / s, r[1] / s, r[2] / s, r[3]]
                }));
                let corners = [[-w, -h], [w, -h], [w, h], [-w, h]].map(|[x, y]| flat.apply([x, y, 0.0]));
                let mut lines: Vec<_> = corners.iter().map(|p| vec![eye, *p]).collect();
                lines.push(corners.into_iter().chain([corners[0]]).collect());
                lines
            }
            Some(AssetSource::Light {}) => {
                let at = pose.at();
                let s = pose.scale().max(1e-9);
                let to = pose.axis(2).map(|v| v / s * size * 3.0);
                let mut lines: Vec<Vec<Vec3>> = (0..3)
                    .map(|i| {
                        let end = |d: f64| std::array::from_fn(|k| at[k] + if k == i { d * size } else { 0.0 });
                        vec![end(-1.0), end(1.0)]
                    })
                    .collect();
                if matches!(c.layer.light, LightKind::Sun | LightKind::Spot) {
                    lines.push(vec![at, std::array::from_fn(|k| at[k] + to[k])]);
                }
                lines
            }
            Some(AssetSource::Particles {})
                if matches!(c.particles.emitter, Emitter::Line | Emitter::Box | Emitter::Sphere) =>
            {
                // The box they are born in.
                let half = |p| seq.param(c, p, frame) / 2.0;
                let flat = c.particles.emitter == Emitter::Line;
                let [w, h, d] = [Prop::EmitWidth, Prop::EmitHeight, Prop::EmitDepth].map(half);
                let (h, d) = if flat { (0.0, 0.0) } else { (h, d) };
                let at = |x: f64, y: f64, z: f64| pose.apply([x * w, y * h, z * d]);
                let round =
                    |z| [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0)].map(|(x, y)| at(x, y, z));
                let mut lines = vec![round(-1.0).to_vec(), round(1.0).to_vec()];
                lines.extend(
                    [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
                        .map(|(x, y)| vec![at(x, y, -1.0), at(x, y, 1.0)]),
                );
                lines
            }
            Some(AssetSource::Null {} | AssetSource::Particles {}) => (0..3)
                .map(|i| {
                    let end = |d: f64| pose.apply(std::array::from_fn(|k| if k == i { d * size } else { 0.0 }));
                    vec![end(-1.0), end(1.0)]
                })
                .collect(),
            _ => {
                let (w, h) = base_size(&self.project, seq, c);
                let (w, h) = (w as f64 / 2.0, h as f64 / 2.0);
                let around = [[-w, -h], [w, -h], [w, h], [-w, h], [-w, -h]];
                vec![around.map(|[x, y]| pose.apply([x, y, 0.0])).to_vec()]
            }
        }
    }

    /// Sequence pixels in space per pixel of the picture where the camera `pose` looks.
    fn project_scale(&self, camera: &Camera, pose: &Pose) -> f64 {
        let step = |i: usize| camera.pose.axis(i);
        let at = pose.at();
        let beside = std::array::from_fn(|k| at[k] + step(0)[k]);
        let x = |p| camera.project(p).map(|(p, _)| p[0]);
        match (x(at), x(beside)) {
            (Some(a), Some(b)) if (b - a).abs() > 1e-12 => 1.0 / ((b - a) * self.seq().width.max(1) as f64),
            _ => 1.0,
        }
    }

    pub(super) fn refresh_scene(&mut self, ui: &MainWindow) {
        let g = ui.global::<SpaceUi>();
        if !g.get_open() {
            return;
        }
        let live = self.scene.live.take();
        let seq = live.as_ref().unwrap_or(self.seq());
        let all = self.in_space(seq);
        let wires: Vec<_> = all.iter().map(|(_, c)| self.wires(seq, c)).collect();
        let (mut scale, mut middle) = (self.scene.scale, self.scene.middle);
        if live.is_none() || scale <= 0.0 {
            // Everything fits, and so does the frame at depth 0.
            let frame = [seq.width as f64 / 2.0, seq.height as f64 / 2.0, 0.0];
            let points = || wires.iter().flatten().flatten().copied();
            let ends = |i: usize| {
                let (lo, hi) = points().fold((-frame[i], frame[i]), |(lo, hi), p| (lo.min(p[i]), hi.max(p[i])));
                ((lo + hi) / 2.0, hi - lo)
            };
            let [x, y, z] = [ends(0), ends(1), ends(2)];
            middle = [x.0, y.0, z.0];
            scale = (x.1 / WIDE).max(y.1).max(z.1).max(1.0) * 1.15;
        }
        let mut items = Vec::new();
        for (view, axes) in VIEWS.iter().enumerate() {
            let at = |p: Vec3| {
                let v = |k: usize| {
                    let (i, way) = axes[k];
                    (p[i] - middle[i]) * way / scale
                };
                (v(0) / WIDE + 0.5, v(1) + 0.5)
            };
            for ((t, c), lines) in all.iter().zip(&wires) {
                let mut path = String::new();
                for line in lines {
                    for (i, p) in line.iter().enumerate() {
                        let (x, y) = at(*p);
                        let step = if i == 0 { "M" } else { "L" };
                        path += &format!("{step} {:.1} {:.1} ", x * 1500.0, y * 1000.0);
                    }
                }
                let (x, y) = at(seq.pose(c, self.playhead).at());
                let (r, gr, b) = LABELS[c.layer.label as usize % LABELS.len()];
                let place = seq.find_clip(c.id).unwrap_or((*t, 0));
                items.push(SpaceItem {
                    view: view as i32,
                    layer: *t as i32,
                    name: layer_name(seq, place).into(),
                    path: path.into(),
                    x: x as f32,
                    y: y as f32,
                    color: Color::from_rgb_u8(r, gr, b),
                    selected: self.selection.contains(&c.id),
                });
            }
        }
        let count = |s: &AssetSource| all.iter().filter(|(_, c)| self.source_of(c) == Some(s)).count();
        let (cameras, lights) = (count(&AssetSource::Camera {}), count(&AssetSource::Light {}));
        let layers = all.len() - cameras - lights;
        let summary = format!("Here: {layers} 3D layer(s), {cameras} camera(s), {lights} light(s).");
        let has_camera = cameras > 0;
        (self.scene.scale, self.scene.middle, self.scene.live) = (scale, middle, live);
        g.set_summary(summary.into());
        g.set_has_camera(has_camera);
        put(g.get_items(), items, |m| g.set_items(m));
    }

    /// Changes clip `id` by `change`, which gets it with the frame to set keys at: shown only, or as an edit when `over`.
    fn change_in_space(&mut self, id: ClipId, over: bool, change: impl FnOnce(&Self, &mut Clip, i64)) {
        let Some(mut c) = self.clip(id).cloned() else { return };
        let frame = c.source_frame(self.playhead.clamp(c.start, c.end() - 1));
        change(self, &mut c, frame);
        self.scene.live = None;
        if over {
            self.exec(EditCommand::SetParams {
                clip: id,
                params: Box::new(c.params),
            });
            return self.refresh();
        }
        let mut seq = self.seq().clone();
        let Some((t, i)) = seq.find_clip(id) else { return };
        seq.tracks[t].clips[i] = c;
        let layers = self.preview_layers(&seq);
        let (w, h) = self.preview_size(&seq);
        self.preview.request(layers, w, h);
        self.scene.live = Some(seq);
        if let Some(ui) = self.ui.upgrade() {
            self.refresh_scene(&ui);
        }
    }

    /// Moves `c` by `by` in space, whatever it follows.
    fn shift(&self, c: &mut Clip, frame: i64, by: Vec3) {
        let seq = self.seq();
        let outer = seq.parent_of(c).map(|p| seq.pose(p, self.playhead));
        let by = match outer.and_then(|p| p.inverse()) {
            Some(p) => {
                let zero = p.apply([0.0; 3]);
                let end = p.apply(by);
                std::array::from_fn(|i| end[i] - zero[i])
            }
            None => by,
        };
        for (prop, d) in [Prop::PosX, Prop::PosY, Prop::PosZ].into_iter().zip(by) {
            if d.abs() > 1e-6 {
                add(c, prop, frame, d, 1.0);
            }
        }
    }

    fn drag_in_view(&mut self, view: usize, track: usize, dx: f64, dy: f64, over: bool) {
        let Some(axes) = VIEWS.get(view) else { return };
        let of_track = |(t, _): &(usize, &Clip)| *t == track;
        let id = self.in_space(self.seq()).into_iter().find(of_track).map(|(_, c)| c.id);
        let Some(id) = id else { return };
        if over && dx == 0.0 && dy == 0.0 {
            return;
        }
        let mut by = [0.0; 3];
        by[axes[0].0] = dx * WIDE * self.scene.scale * axes[0].1;
        by[axes[1].0] = dy * self.scene.scale * axes[1].1;
        self.change_in_space(id, over, |app, c, frame| app.shift(c, frame, by));
    }

    /// Turns, moves or closes in the camera; distances are fractions of the picture (scrolled pixels for "distance").
    fn look(&mut self, how: &str, dx: f64, dy: f64, over: bool) {
        let Some(id) = self.camera_clip() else {
            return self.status("Add a camera to look around", true);
        };
        self.change_in_space(id, over, |app, c, frame| match how {
            "turn" => {
                add(c, Prop::Turn, frame, dx * 180.0, 10.0);
                add(c, Prop::Tilt, frame, -dy * 120.0, 10.0);
            }
            "move" => {
                let seq = app.seq();
                let camera = Camera::of(&app.project, seq, app.playhead);
                let far = app.project_scale(&camera, &seq.pose(c, app.playhead));
                let (x, y) = (camera.pose.axis(0), camera.pose.axis(1));
                let (w, h) = (seq.width as f64 * far, seq.height as f64 * far);
                app.shift(c, frame, std::array::from_fn(|i| -x[i] * dx * w - y[i] * dy * h));
            }
            _ => {
                let old = c.params.get(Prop::Distance).at(frame);
                let new = (old * (-dy * 0.0015).exp() * 10.0).round() / 10.0;
                set(c, Prop::Distance, frame, new);
            }
        });
    }

    /// Selects the nearest layer in space at a point of the picture.
    fn pick_at(&mut self, x: f32, y: f32) {
        let seq = self.seq();
        let hit = |c: &Clip| {
            let drawn = !matches!(
                self.source_of(c),
                Some(AssetSource::Camera {} | AssetSource::Light {} | AssetSource::Null {} | AssetSource::Particles {})
            );
            let p = place(&self.project, seq, c, self.playhead).filter(|_| drawn)?;
            let row = |i: usize| p.pin[i] * x + p.pin[i + 1] * y + p.pin[i + 2];
            let (u, v, s) = (row(0), row(3), row(6));
            let inside = s > 0.0 && (0.0..s).contains(&u) && (0.0..s).contains(&v);
            inside.then_some((p.depth, c.id))
        };
        let all = self.in_space(seq);
        let nearest = all
            .into_iter()
            .filter_map(|(_, c)| hit(c))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, id)) = nearest {
            self.selection = std::iter::once(id).collect();
            self.refresh();
        }
    }

    fn scene_action(&mut self, what: &str) {
        match what {
            "camera" => self.add_generated(AssetSource::Camera {}, "Camera", |_| {}),
            "light" => {
                self.add_generated(AssetSource::Light {}, "Light", |_| {});
                self.status(
                    "Lights shine on 3D layers only; everything else keeps its brightness",
                    false,
                );
            }
            _ => match self.selected_layer() {
                Some((t, c)) if self.seq().tracks[t].kind == TrackKind::Video => {
                    let id = self.seq().tracks[t].clips[c].id;
                    self.toggle_space(id);
                }
                _ => self.status("Select one picture layer first", true),
            },
        }
    }

    pub(super) fn toggle_space(&mut self, clip: ClipId) {
        let Some(c) = self.clip(clip) else { return };
        if self.is_fixed_kind(c) {
            return self.status("Cameras and lights are always 3D, adjustment layers never", true);
        }
        let on = !c.layer.space;
        self.exec(EditCommand::SetSpace { clip, on });
        self.refresh();
    }

    /// Whether `c` cannot be switched between 2D and 3D.
    pub(super) fn is_fixed_kind(&self, c: &Clip) -> bool {
        matches!(
            self.source_of(c),
            Some(AssetSource::Camera {} | AssetSource::Light {} | AssetSource::Adjustment {}) | None
        )
    }

    /// The selected solid or light, whose colour the Inspector shows, and that colour.
    fn filled(&self) -> Option<(ClipId, [u8; 4], Option<LightKind>)> {
        let (id, _) = *self.param_rows().first()?;
        let c = self.clip(id)?;
        match self.source_of(c)? {
            AssetSource::ColorMatte { rgba } => Some((id, c.fill.unwrap_or(*rgba), None)),
            AssetSource::Light {} => Some((id, c.fill.unwrap_or([255; 4]), Some(c.layer.light))),
            _ => None,
        }
    }

    pub(super) fn refresh_fill(&self, g: &ParamsUi) {
        let filled = self.filled();
        g.set_has_fill(filled.is_some());
        let light = filled.and_then(|(_, _, l)| l);
        g.set_light_kind(
            light
                .and_then(|l| LightKind::ALL.iter().position(|k| *k == l))
                .map_or(-1, |i| i as i32),
        );
        if let Some((_, c, _)) = filled {
            g.set_fill(hex(c).into());
        }
    }

    fn set_fill(&mut self, text: &str) {
        let Some((clip, ..)) = self.filled() else { return };
        match parse_hex(text) {
            Some(fill) => {
                self.exec(EditCommand::SetFill { clip, fill });
            }
            None => self.status(format!("\"{text}\" is not a colour as #RRGGBB"), true),
        }
        self.refresh();
    }

    fn set_light(&mut self, i: i32) {
        let kind = usize::try_from(i).ok().and_then(|i| LightKind::ALL.get(i));
        if let (Some((clip, _, Some(_))), Some(kind)) = (self.filled(), kind) {
            self.exec(EditCommand::SetLight { clip, kind: *kind });
            self.refresh();
        }
    }
}

fn set(c: &mut Clip, prop: Prop, frame: i64, value: f64) {
    let (lo, hi) = prop.range();
    c.params.get_mut(prop).set(frame, value.clamp(lo, hi));
}

/// Adds to a parameter at `frame`, rounded to 1 / `parts`.
fn add(c: &mut Clip, prop: Prop, frame: i64, by: f64, parts: f64) {
    let v = c.params.get(prop).at(frame) + by;
    set(c, prop, frame, (v * parts).round() / parts);
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<SpaceUi>();
    let a = app.clone();
    g.on_opened(move || a.borrow_mut().refresh());
    let a = app.clone();
    g.on_action(move |w| a.borrow_mut().scene_action(&w));
    let a = app.clone();
    g.on_pick(move |track| {
        let mut a = a.borrow_mut();
        let id = a
            .in_space(a.seq())
            .into_iter()
            .find(|(t, _)| *t as i32 == track)
            .map(|(_, c)| c.id);
        a.selection = id.into_iter().collect();
        a.refresh();
    });
    let a = app.clone();
    g.on_drag(move |v, t, x, y, over| {
        let (v, t) = (v.max(0) as usize, t.max(0) as usize);
        a.borrow_mut().drag_in_view(v, t, x as f64, y as f64, over);
    });
    let a = app.clone();
    g.on_pick_at(move |x, y| a.borrow_mut().pick_at(x, y));
    let a = app.clone();
    g.on_look(move |how, x, y, over| a.borrow_mut().look(&how, x as f64, y as f64, over));
    let g = ui.global::<ParamsUi>();
    let a = app.clone();
    g.on_set_fill(move |t| a.borrow_mut().set_fill(&t));
    let a = app.clone();
    g.on_set_light(move |i| a.borrow_mut().set_light(i));
}
