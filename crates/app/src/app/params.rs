//! Inspector parameter editing: transform / opacity of the selected video clip and volume of the selected
//! audio clip, with keyframes at the playhead. Drags preview live and commit one undo step on release.

use super::App;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::rc::Rc;
use yarumi_core::ClipId;
use yarumi_timeline::{Clip, EditCommand, Pattern, PatternKind, Prop, TrackKind};
use yarumi_ui::{MainWindow, ParamRow, ParamsUi};

pub(super) fn unit(p: Prop) -> (&'static str, f32, i32) {
    // (unit, drag step per pixel, decimals)
    match p {
        Prop::PosX | Prop::PosY | Prop::AnchorX | Prop::AnchorY => ("px", 1.0, 0),
        Prop::Scale | Prop::Opacity | Prop::Brightness | Prop::Contrast | Prop::Saturation => ("%", 0.5, 1),
        Prop::Rotation => ("°", 0.5, 1),
        Prop::Volume => ("dB", 0.1, 1),
        Prop::Blur => ("px", 0.5, 1),
        Prop::Sharpen => ("%", 1.0, 0),
        Prop::MaskX | Prop::MaskY | Prop::MaskWidth | Prop::MaskHeight | Prop::MaskFeather => ("%", 0.25, 1),
        Prop::Ramp => ("%", 1.0, 0),
        Prop::PatternSize | Prop::PatternSoft => ("%", 0.25, 1),
        Prop::PatternAngle => ("°", 0.5, 1),
        Prop::PatternShift => ("×", 0.01, 2),
        Prop::Rate | Prop::Streak => (
            "",
            if p == Prop::Rate { 1.0 } else { 0.002 },
            if p == Prop::Rate { 0 } else { 3 },
        ),
        Prop::Life => ("s", 0.02, 2),
        Prop::Drag => ("", 0.01, 2),
        Prop::Speed | Prop::Gravity | Prop::Wind | Prop::Turbulence => ("px", 2.0, 0),
        Prop::EmitWidth | Prop::EmitHeight | Prop::EmitDepth => ("px", 2.0, 0),
        Prop::DotSize => ("px", 0.2, 1),
        Prop::Direction | Prop::Spread | Prop::Spin => ("°", 0.5, 0),
        Prop::Vary | Prop::EndSize | Prop::FadeIn | Prop::FadeOut => ("%", 0.5, 0),
        Prop::PosZ | Prop::Reach => ("px", 2.0, 0),
        Prop::Tilt | Prop::Turn | Prop::ViewAngle | Prop::Cone => ("°", 0.5, 1),
        Prop::Distance | Prop::Intensity | Prop::ConeSoft | Prop::Tie | Prop::Along => ("%", 0.5, 1),
    }
}

impl App {
    /// (clip, prop) for each Inspector row, when the selection is one clip or one linked group.
    pub(super) fn param_rows(&self) -> Vec<(ClipId, Prop)> {
        let seq = self.seq();
        let Some(&first) = self.selection.iter().next() else {
            return Vec::new();
        };
        let group = seq.link_group(first);
        if self.selection.len() != group.len() || !group.iter().all(|id| self.selection.contains(id)) {
            return Vec::new();
        }
        let of_kind = |k| {
            group
                .iter()
                .copied()
                .find(|id| seq.find_clip(*id).is_some_and(|(t, _)| seq.tracks[t].kind == k))
        };
        let mut rows = Vec::new();
        if let Some(v) = of_kind(TrackKind::Video) {
            if self.pattern_clip(v).is_some() {
                rows.extend(Prop::PATTERN.map(|p| (v, p)));
            }
            if self.particles_clip(v).is_some() {
                rows.extend(Prop::PARTICLES.map(|p| (v, p)));
            }
            use yarumi_project::AssetSource::{Camera, Light};
            let (camera, light) = (self.is_source(v, &Camera {}), self.is_source(v, &Light {}));
            if camera {
                rows.extend(Prop::CAMERA.map(|p| (v, p)));
            }
            if light {
                rows.extend(Prop::LIGHT.map(|p| (v, p)));
            }
            if let Some(tie) = self.clip(v).and_then(|c| c.layer.tie) {
                rows.push((v, Prop::Tie));
                if tie.kind == yarumi_timeline::TieKind::Outline {
                    rows.push((v, Prop::Along));
                }
            }
            let unseen = camera || light;
            let space = self.clip(v).is_some_and(|c| c.layer.space);
            // An adjustment layer always covers the whole frame.
            let placed = !self.is_adjustment(v);
            rows.extend(
                Prop::VIDEO
                    .into_iter()
                    .filter(|p| {
                        use Prop::{AnchorX, AnchorY, PosX, PosY, Rotation, Scale};
                        let place = matches!(p, PosX | PosY | Rotation);
                        (!unseen || place) && (placed || !place && !matches!(p, Scale | AnchorX | AnchorY))
                    })
                    // Depth and the turns out of the plane go beside what they belong to.
                    .flat_map(|p| match p {
                        Prop::PosY if space => vec![p, Prop::PosZ],
                        Prop::Rotation if space => vec![p, Prop::Tilt, Prop::Turn],
                        _ => vec![p],
                    })
                    .map(|p| (v, p)),
            );
            if self.clip(v).is_some_and(|c| c.mask.is_some()) {
                rows.extend(Prop::MASK.map(|p| (v, p)));
            }
        }
        if let Some(a) = of_kind(TrackKind::Audio) {
            rows.push((a, Prop::Volume));
        }
        // Speed ramp: media clips with a known length (linked partners share it).
        if let Some(&(id, _)) = rows.first()
            && self.clip(id).is_some_and(|c| {
                c.source_len.is_some()
                    && self
                        .project
                        .asset(c.asset)
                        .is_some_and(|a| matches!(a.source, yarumi_project::AssetSource::Media { .. }))
            })
        {
            rows.push((id, Prop::Ramp));
        }
        rows
    }

    /// Clips among `ids` that directly follow another clip on their track (a dissolve can go there).
    pub(super) fn dissolvable(&self, ids: impl IntoIterator<Item = ClipId>) -> Vec<ClipId> {
        let seq = self.seq();
        ids.into_iter()
            .filter(|id| {
                seq.find_clip(*id).is_some_and(|(t, c)| {
                    let clips = &seq.tracks[t].clips;
                    c > 0 && clips[c - 1].end() == clips[c].start
                })
            })
            .collect()
    }

    /// The clip whose speed the Inspector's speed row shows: the selection's media clip (generated and
    /// nested clips have no media time to retime).
    fn speed_row(&self) -> Option<(ClipId, f64)> {
        let (id, _) = *self.param_rows().first()?;
        let c = self.clip(id)?;
        let media = matches!(
            self.project.asset(c.asset)?.source,
            yarumi_project::AssetSource::Media { .. }
        );
        (media && c.source_len.is_some()).then_some((id, c.speed))
    }

    /// Targets and current length of the Inspector's dissolve row, shown after the parameter rows.
    fn dissolve_row(&self) -> Option<(Vec<ClipId>, i64, &'static str)> {
        let rows = self.param_rows();
        let (first, _) = rows.first()?;
        let targets = self.dissolvable(self.selection.iter().copied());
        let shown = if targets.contains(first) {
            *first
        } else {
            *targets.first()?
        };
        let c = self.clip(shown)?;
        let label = if c.dissolve_in > 0 {
            c.transition.name()
        } else {
            "Transition"
        };
        Some((targets, c.dissolve_in, label))
    }

    /// Ctrl+D: adds a one-second cross dissolve at the head of the selected clips, or removes it when they
    /// all have one.
    pub(super) fn toggle_dissolve(&mut self) {
        let targets = self.dissolvable(self.selection.iter().copied());
        if targets.is_empty() {
            self.status(
                "Cross dissolve: select a clip that directly follows another clip on its track",
                true,
            );
            return;
        }
        let all_on = targets
            .iter()
            .all(|id| self.clip(*id).is_some_and(|c| c.dissolve_in > 0));
        let second = self
            .seq()
            .rate
            .seconds_to_frame(yarumi_core::Rational::new(1, 1).expect("non-zero"));
        self.exec(if all_on {
            EditCommand::SetDissolve {
                clips: targets,
                frames: 0,
            }
        } else {
            EditCommand::SetTransition {
                clips: targets,
                kind: yarumi_timeline::Transition::CrossDissolve,
                frames: second,
            }
        });
        self.refresh();
    }

    /// The selected clips that have a blend mode: those on video tracks, except adjustment layers.
    fn blendable(&self) -> Vec<ClipId> {
        let seq = self.seq();
        self.selection
            .iter()
            .copied()
            .filter(|id| {
                seq.find_clip(*id)
                    .is_some_and(|(t, _)| seq.tracks[t].kind == TrackKind::Video)
                    && !self.is_adjustment(*id)
            })
            .collect()
    }

    fn is_adjustment(&self, id: ClipId) -> bool {
        self.clip(id)
            .and_then(|c| self.project.asset(c.asset))
            .is_some_and(|a| a.source == yarumi_project::AssetSource::Adjustment {})
    }

    fn set_blend_mode(&mut self, i: i32) {
        let mode = usize::try_from(i)
            .ok()
            .and_then(|i| yarumi_timeline::BlendMode::ALL.get(i).copied());
        if let Some(mode) = mode {
            self.exec(EditCommand::SetBlendMode {
                clips: self.blendable(),
                mode,
            });
            self.refresh();
        }
    }

    fn pattern_clip(&self, id: ClipId) -> Option<yarumi_timeline::Pattern> {
        let c = self.clip(id)?;
        let asset = self.project.asset(c.asset)?;
        matches!(asset.source, yarumi_project::AssetSource::Pattern {}).then_some(c.pattern)
    }

    /// The selected clip and its look when it is a pattern.
    fn selected_pattern(&self) -> Option<(ClipId, yarumi_timeline::Pattern)> {
        let (id, _) = *self.param_rows().first()?;
        Some((id, self.pattern_clip(id)?))
    }

    /// Changes one part of the selected pattern: "kind" (its number), "from", "to", "detail" or "seed".
    fn set_pattern(&mut self, what: &str, value: &str) {
        let Some((clip, mut p)) = self.selected_pattern() else {
            return;
        };
        let text = value.trim();
        let ok = match what {
            "kind" => text
                .parse()
                .ok()
                .and_then(|i: usize| PatternKind::ALL.get(i))
                .map(|k| p.kind = *k)
                .is_some(),
            "from" => super::motion::parse_hex(text).map(|c| p.from = c).is_some(),
            "to" => super::motion::parse_hex(text).map(|c| p.to = c).is_some(),
            "detail" => match text.parse() {
                Ok(n) if (1..=Pattern::MAX_DETAIL).contains(&n) => {
                    p.detail = n;
                    true
                }
                _ => false,
            },
            _ => text.parse().map(|n| p.seed = n).is_ok(),
        };
        if ok {
            self.exec(EditCommand::SetPattern { clip, pattern: p });
        } else {
            let wanted = match what {
                "detail" => "a whole number from 1 to 8",
                "seed" => "a whole number from 0 to 65535",
                _ => "a colour as #RRGGBB or #RRGGBBAA",
            };
            self.status(format!("\"{text}\" is not {wanted}"), true);
        }
        self.refresh();
    }

    /// The selected clip when it is a title.
    pub(super) fn title_clip(&self) -> Option<ClipId> {
        let (id, _) = *self.param_rows().first()?;
        let asset = self.project.asset(self.clip(id)?.asset)?;
        matches!(asset.source, yarumi_project::AssetSource::Title {}).then_some(id)
    }

    pub(super) fn clip(&self, id: ClipId) -> Option<&Clip> {
        let seq = self.seq();
        seq.find_clip(id).map(|(t, c)| &seq.tracks[t].clips[c])
    }

    /// Keyframe positions of `prop` that fall inside the clip, as sequence frames.
    fn key_frames(c: &Clip, prop: Prop) -> Vec<i64> {
        c.params
            .get(prop)
            .keys
            .iter()
            .map(|k| c.start + k.frame - c.source_in)
            .filter(|f| c.contains(*f))
            .collect()
    }

    pub(super) fn refresh_params(&self, ui: &MainWindow) {
        let g = ui.global::<ParamsUi>();
        let f = self.playhead;
        let rows: Vec<ParamRow> = self
            .param_rows()
            .into_iter()
            .filter_map(|(id, p)| {
                let c = self.clip(id)?;
                let keys = Self::key_frames(c, p);
                let (unit, step, decimals) = unit(p);
                Some(ParamRow {
                    keyable: true,
                    label: p.label().into(),
                    value: c.param(p, f) as f32,
                    unit: unit.into(),
                    step,
                    decimals,
                    animated: c.params.get(p).animated(),
                    formula: c.params.get(p).expr.is_some(),
                    has_key: keys.contains(&f),
                    has_prev: keys.iter().any(|k| *k < f),
                    has_next: keys.iter().any(|k| *k > f),
                })
            })
            .chain(self.speed_row().map(|(_, speed)| ParamRow {
                label: "Speed".into(),
                value: (speed * 100.0) as f32,
                unit: "%".into(),
                step: 1.0,
                decimals: 1,
                keyable: false,
                ..Default::default()
            }))
            .chain(self.dissolve_row().map(|(_, frames, label)| ParamRow {
                label: label.into(),
                value: frames as f32,
                unit: "f".into(),
                step: 0.25,
                decimals: 0,
                keyable: false,
                ..Default::default()
            }))
            .collect();
        let in_range = self
            .param_rows()
            .first()
            .and_then(|(id, _)| self.clip(*id))
            .is_some_and(|c| c.contains(f));
        g.set_in_range(in_range);
        let title = self.title_clip().and_then(|id| self.clip(id)).map(|c| c.text.clone());
        g.set_has_text(title.is_some());
        let pattern = self.selected_pattern();
        g.set_has_pattern(pattern.is_some());
        if let Some((_, p)) = pattern {
            g.set_pattern_kind(
                PatternKind::ALL
                    .iter()
                    .position(|k| *k == p.kind)
                    .map_or(-1, |i| i as i32),
            );
            g.set_pattern_random(p.kind.is_random());
            g.set_pattern_from(super::motion::hex(p.from).into());
            g.set_pattern_to(super::motion::hex(p.to).into());
            let cells = p.kind == PatternKind::Cells;
            g.set_pattern_detail(if cells { String::new() } else { p.detail.to_string() }.into());
            g.set_pattern_seed(p.seed.to_string().into());
        }
        self.refresh_fill(&g);
        self.refresh_particles(&g);
        self.refresh_hearing(&g);
        self.refresh_rig(&g);
        self.refresh_time_fx(&g);
        self.refresh_clip_scene(ui);
        let modes: Vec<_> = self
            .blendable()
            .iter()
            .filter_map(|id| self.clip(*id))
            .map(|c| c.blend_mode)
            .collect();
        g.set_blend_mode(match modes.first() {
            None => -1,
            Some(m) if modes.iter().all(|x| x == m) => *m as i32,
            _ => -2,
        });
        g.set_text(text_to_field(&title.unwrap_or_default()).into());
        // Update in place so an active drag in a row keeps its pointer grab.
        let current = g.get_rows();
        match current.as_any().downcast_ref::<VecModel<ParamRow>>() {
            Some(m) if m.row_count() == rows.len() => {
                for (i, r) in rows.into_iter().enumerate() {
                    if m.row_data(i).as_ref() != Some(&r) {
                        m.set_row_data(i, r);
                    }
                }
            }
            _ => g.set_rows(ModelRc::from(Rc::new(VecModel::from(rows)))),
        }
        self.refresh_graph(ui);
        self.refresh_formula(ui);
    }

    pub(super) fn row(&self, i: i32) -> Option<(ClipId, Prop)> {
        self.param_rows().get(usize::try_from(i).ok()?).copied()
    }

    /// Frame used for keyframe operations: the playhead, clamped into the clip.
    fn key_frame_for(&self, id: ClipId) -> Option<i64> {
        let c = self.clip(id)?;
        Some(self.playhead.clamp(c.start, c.end() - 1))
    }

    fn param_preview(&mut self, i: i32, value: f32) {
        let Some((id, prop)) = self.row(i) else { return };
        let Some(frame) = self.key_frame_for(id) else { return };
        if prop == Prop::Volume {
            return; // audible only after commit
        }
        let mut seq = self.seq().clone();
        let Some((t, c)) = seq.find_clip(id) else { return };
        let clip = &mut seq.tracks[t].clips[c];
        let (lo, hi) = prop.range();
        let sf = clip.source_frame(frame);
        clip.edit_param(prop, |p| p.set(sf, (value as f64).clamp(lo, hi)));
        let layers = self.preview_layers(&seq);
        let (w, h) = self.preview_size(&seq);
        self.preview.request(layers, w, h);
    }

    fn param_commit(&mut self, i: i32, value: f64) {
        let n = self.param_rows().len();
        let speed = self.speed_row();
        if let Some((clip, _)) = speed.filter(|_| usize::try_from(i).ok() == Some(n)) {
            if self.exec(EditCommand::SetSpeed {
                clip,
                speed: value / 100.0,
            }) {
                self.status(format!("Speed {value:.1} % (pitch follows the speed)"), false);
            }
            self.refresh();
            return;
        }
        if usize::try_from(i).ok() == Some(n + usize::from(speed.is_some())) {
            let Some((clips, _, _)) = self.dissolve_row() else {
                return;
            };
            let frames = value.round().clamp(0.0, 10_000.0) as i64;
            self.exec(EditCommand::SetDissolve { clips, frames });
            self.refresh();
            return;
        }
        let Some((clip, prop)) = self.row(i) else { return };
        let Some(frame) = self.key_frame_for(clip) else { return };
        self.exec(EditCommand::SetParam {
            clip,
            prop,
            frame,
            value,
        });
        self.refresh();
    }

    fn param_toggle_animated(&mut self, i: i32) {
        let Some((clip, prop)) = self.row(i) else { return };
        let Some(frame) = self.key_frame_for(clip) else { return };
        let on = !self.clip(clip).is_some_and(|c| c.params.get(prop).animated());
        self.exec(EditCommand::SetAnimated { clip, prop, frame, on });
        self.refresh();
    }

    fn param_toggle_key(&mut self, i: i32) {
        let Some((clip, prop)) = self.row(i) else { return };
        let Some(c) = self.clip(clip) else { return };
        let frame = self.playhead;
        if !c.contains(frame) {
            return;
        }
        let cmd = if Self::key_frames(c, prop).contains(&frame) {
            EditCommand::RemoveKey { clip, prop, frame }
        } else if c.params.get(prop).animated() {
            EditCommand::SetParam {
                clip,
                prop,
                frame,
                value: c.param(prop, frame),
            }
        } else {
            EditCommand::SetAnimated {
                clip,
                prop,
                frame,
                on: true,
            }
        };
        self.exec(cmd);
        self.refresh();
    }

    fn param_goto_key(&mut self, i: i32, next: bool) {
        let Some((clip, prop)) = self.row(i) else { return };
        let Some(c) = self.clip(clip) else { return };
        let keys = Self::key_frames(c, prop);
        let f = self.playhead;
        let target = if next {
            keys.into_iter().find(|k| *k > f)
        } else {
            keys.into_iter().rev().find(|k| *k < f)
        };
        if let Some(t) = target {
            self.transport.stop();
            self.sync_audio();
            self.playhead = t;
            self.refresh();
        }
    }

    fn param_reset(&mut self) {
        let ids: Vec<ClipId> = self
            .param_rows()
            .into_iter()
            .map(|(id, _)| id)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        for clip in ids {
            self.exec(EditCommand::ResetParams { clip });
        }
        self.refresh();
    }
}

/// Title text for a single-line field: line breaks shown as a typed `\n`.
pub(super) fn text_to_field(text: &str) -> String {
    text.replace('\n', "\\n")
}

/// Inverse of `text_to_field`.
pub(super) fn field_to_text(field: &str) -> String {
    field.replace("\\n", "\n")
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<ParamsUi>();
    let a = app.clone();
    g.on_preview(move |i, v| a.borrow_mut().param_preview(i, v));
    let a = app.clone();
    g.on_commit(move |i, v| a.borrow_mut().param_commit(i, v as f64));
    let a = app.clone();
    g.on_commit_text(move |i, text| {
        let cleaned: String = text
            .chars()
            .filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))
            .collect();
        match cleaned.parse::<f64>() {
            Ok(v) if v.is_finite() => a.borrow_mut().param_commit(i, v),
            _ => {
                let mut a = a.borrow_mut();
                a.status(format!("\"{text}\" is not a number"), true);
                a.refresh();
            }
        }
    });
    let a = app.clone();
    g.on_set_text(move |text| {
        let mut a = a.borrow_mut();
        if let Some(clip) = a.title_clip() {
            a.exec(EditCommand::SetText {
                clip,
                text: field_to_text(&text),
            });
        }
        a.refresh();
    });
    let a = app.clone();
    g.on_toggle_animated(move |i| a.borrow_mut().param_toggle_animated(i));
    let a = app.clone();
    g.on_toggle_key(move |i| a.borrow_mut().param_toggle_key(i));
    let a = app.clone();
    g.on_goto_key(move |i, next| a.borrow_mut().param_goto_key(i, next));
    let a = app.clone();
    g.on_reset(move || a.borrow_mut().param_reset());
    let a = app.clone();
    g.on_set_pattern(move |what, value| a.borrow_mut().set_pattern(&what, &value));
    let names: Vec<slint::SharedString> = PatternKind::ALL.iter().map(|k| k.name().into()).collect();
    g.set_pattern_kinds(slint::ModelRc::new(VecModel::from(names)));
    let names: Vec<slint::SharedString> = yarumi_timeline::BlendMode::ALL
        .iter()
        .map(|m| m.name().into())
        .collect();
    g.set_blend_modes(slint::ModelRc::new(VecModel::from(names)));
    let a = app.clone();
    g.on_set_blend_mode(move |i| a.borrow_mut().set_blend_mode(i));
    let a = app.clone();
    g.on_paste_attributes(move || a.borrow_mut().paste_attributes());
}
