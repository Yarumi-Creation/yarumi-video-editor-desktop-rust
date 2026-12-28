//! Effects workspace: transition browser (applied to the selection) and a list of the built-in clip
//! effects, which are edited in the Inspector.

use super::App;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::rc::Rc;
use yarumi_timeline::{EditCommand, Transition};
use yarumi_ui::{AppliedPlugin, EffectItem, EffectsUi, MainWindow, PluginParamRow, PluginRow};

/// Built-in effects every clip carries: (heading, name, detail).
const BUILT_IN: [(&str, &str, &str); 13] = [
    (
        "VIDEO — on every clip, keyframable in the Inspector",
        "Transform",
        "Position, scale and rotation",
    ),
    ("", "Opacity", "Blends the clip over the tracks below"),
    (
        "",
        "Blend mode",
        "How a clip's colours mix with what is below: multiply, screen, overlay, difference and others, in the Inspector",
    ),
    (
        "",
        "Brightness & Contrast",
        "Contrast around mid-grey, then brightness (8-bit sRGB)",
    ),
    (
        "",
        "Saturation",
        "0 % is greyscale, 400 % the maximum; scopes in the Color workspace",
    ),
    ("", "Gaussian blur", "Radius in sequence pixels (0 = sharp)"),
    ("", "Sharpen", "Unsharp mask, 4.5 px radius at 1080p; amount in %"),
    (
        "",
        "3D LUT (.cube)",
        "Load or remove in the Color workspace; applied before the grade",
    ),
    (
        "",
        "Colour wheels",
        "Lift, gamma and gain in the Color workspace; after the LUT, before the grade",
    ),
    (
        "",
        "Curves",
        "Master and R / G / B tone curves in the Color workspace; after the wheels",
    ),
    (
        "",
        "Mask",
        "Rectangle or ellipse with feather and invert, in the Color workspace; follows the clip's transform",
    ),
    ("AUDIO", "Volume", "Clip gain in dB, keyframable in the Inspector"),
    (
        "",
        "Track fader, balance & EQ",
        "Per audio track, in the Audio workspace",
    ),
];

fn item(heading: &str, name: &str, detail: &str) -> EffectItem {
    EffectItem {
        heading: heading.into(),
        name: name.into(),
        detail: detail.into(),
        ..Default::default()
    }
}

impl App {
    /// Whether a row of the effect lists is found by what was typed.
    fn finds(&self, name: &str, detail: &str) -> bool {
        let has = |s: &str| s.to_lowercase().contains(&self.find_effect);
        has(name) || has(detail)
    }

    pub(super) fn refresh_effects(&self, ui: &MainWindow) {
        let targets = self.dissolvable(self.selection.iter().copied());
        let clips: Vec<_> = targets.iter().filter_map(|id| self.clip(*id)).collect();
        let on = |kind| !clips.is_empty() && clips.iter().all(|c| c.dissolve_in > 0 && c.transition == kind);
        let heading = if targets.is_empty() {
            "TRANSITIONS — select a clip that directly follows another clip"
        } else {
            "TRANSITIONS — at the head of the selected clip"
        };
        let mut items: Vec<EffectItem> = Transition::ALL
            .iter()
            .enumerate()
            .map(|(i, kind)| EffectItem {
                action: "Apply".into(),
                enabled: !targets.is_empty(),
                active: on(*kind),
                ..item(
                    if i == 0 { heading } else { "" },
                    kind.name(),
                    match kind {
                        Transition::CrossDissolve => "Overlaps both clips; constant-power audio crossfade (Ctrl+D)",
                        Transition::DipToBlack => "Fades out to black, then in; audio dips through silence",
                        Transition::DipToWhite => "Fades out to white, then in; audio dips through silence",
                        Transition::WipeRight | Transition::WipeLeft | Transition::WipeDown | Transition::WipeUp => {
                            "Soft edge reveals the incoming clip; needs handles like a dissolve; audio crossfades"
                        }
                        Transition::Iris => {
                            "A circle opens from the centre onto the incoming clip; needs handles; audio crossfades"
                        }
                        Transition::ClockWipe => {
                            "A hand sweeps clockwise from 12 o'clock; needs handles; audio crossfades"
                        }
                        Transition::WipeDiagonal => {
                            "Soft edge from the top-left corner to the bottom-right; needs handles; audio crossfades"
                        }
                        Transition::BoxWipe => "A rectangle opens from the centre; needs handles; audio crossfades",
                        Transition::BarnDoor => "Two doors open from the centre line; needs handles; audio crossfades",
                    },
                )
            })
            .collect();
        items.push(EffectItem {
            action: "Remove".into(),
            enabled: clips.iter().any(|c| c.dissolve_in > 0),
            ..item(
                "",
                "No transition",
                "Straight cut; the length is editable in the Inspector",
            )
        });
        items.extend(BUILT_IN.iter().map(|(h, n, d)| item(h, n, d)));
        for (i, item) in items.iter_mut().enumerate() {
            item.index = i as i32;
        }
        items.retain(|i| self.finds(&i.name, &i.detail));
        let g = ui.global::<EffectsUi>();
        g.set_keyed(self.key_on());
        g.set_can_key(!self.lut_targets().is_empty());
        g.set_items(ModelRc::from(Rc::new(VecModel::from(items))));
        self.refresh_plugins(ui);
    }

    /// The one selected video clip that plugin effects go on.
    pub(super) fn plugin_target(&self) -> Option<yarumi_core::ClipId> {
        let seq = self.seq();
        let video: Vec<_> = self
            .selection
            .iter()
            .copied()
            .filter(|id| {
                seq.find_clip(*id)
                    .is_some_and(|(t, _)| seq.tracks[t].kind == yarumi_timeline::TrackKind::Video)
            })
            .collect();
        (video.len() == 1).then(|| video[0])
    }

    fn refresh_plugins(&self, ui: &MainWindow) {
        let g = ui.global::<EffectsUi>();
        fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
            ModelRc::from(Rc::new(VecModel::from(v)))
        }
        g.set_plugins(model(
            self.plugins
                .0
                .iter()
                .enumerate()
                .filter(|(_, p)| self.finds(&p.name, &p.description))
                .map(|(i, p)| PluginRow {
                    index: i as i32,
                    name: p.name.as_str().into(),
                    detail: format!(
                        "{}{}",
                        p.description,
                        if p.builtin {
                            " · built in"
                        } else {
                            " · from your plugins folder"
                        }
                    )
                    .into(),
                })
                .collect(),
        ));
        let target = self.plugin_target();
        g.set_can_add_plugin(target.is_some());
        self.refresh_applied(ui);
        let folder = crate::plugins::folder().map_or("no user config folder on this system".into(), |p| {
            p.display().to_string()
        });
        let mut note = format!(
            "Your plugins folder: {folder}. It takes .json manifests (allowed FFmpeg filters only) and .wgsl shaders, which cannot reach files, programs or the network."
        );
        for e in &self.plugins.1 {
            note.push_str(&format!("\nRefused {e}"));
        }
        g.set_plugin_note(note.into());
    }

    /// The selected clip's effects with their values at the playhead.
    pub(super) fn refresh_applied(&self, ui: &MainWindow) {
        let g = ui.global::<EffectsUi>();
        let clip = self.plugin_target().and_then(|id| self.clip(id));
        let effects = clip.map_or(&[][..], |c| &c.effects);
        let rows = clip.map_or(Vec::new(), |c| {
            let f = c.source_frame(self.playhead);
            // Keyframes in the part that is cut off cannot be gone to.
            let shown = c.source_in..c.source_in + c.duration;
            let row = |p: &yarumi_timeline::PluginParam| {
                let any = |is: &dyn Fn(i64) -> bool| p.value.keys.iter().any(|k| is(k.frame));
                PluginParamRow {
                    label: p.label.as_str().into(),
                    value: format!("{}", (p.at(f) * 10_000.0).round() / 10_000.0).into(),
                    range: format!("{}–{}", p.min, p.max).into(),
                    animated: p.value.animated(),
                    has_key: any(&|k| k == f),
                    has_prev: any(&|k| k < f && shown.contains(&k)),
                    has_next: any(&|k| k > f && shown.contains(&k)),
                }
            };
            effects.iter().map(|e| e.params.iter().map(row).collect()).collect()
        });
        let shown = g.get_applied();
        let same = |(a, e, r): (AppliedPlugin, &yarumi_timeline::PluginEffect, &Vec<PluginParamRow>)| {
            a.name == e.name.as_str()
                && a.off == e.off
                && a.shader != e.shader.is_empty()
                && a.params.row_count() == r.len()
        };
        let all = || shown.iter().zip(effects).zip(&rows).map(|((a, e), r)| (a, e, r));
        if shown.row_count() == effects.len() && all().all(same) {
            // In place, as this runs for every frame that is played.
            for (a, _, r) in all() {
                for (i, r) in r.iter().enumerate() {
                    if a.params.row_data(i).as_ref() != Some(r) {
                        a.params.set_row_data(i, r.clone());
                    }
                }
            }
            return;
        }
        let list = effects.iter().zip(rows).map(|(e, r)| AppliedPlugin {
            name: e.name.as_str().into(),
            shader: !e.shader.is_empty(),
            off: e.off,
            params: ModelRc::new(VecModel::from(r)),
        });
        g.set_applied(ModelRc::new(VecModel::from_iter(list)));
    }

    /// Replaces the target clip's plugin list through one undoable command.
    fn edit_effects(&mut self, f: impl FnOnce(&mut Vec<yarumi_timeline::PluginEffect>) -> Result<(), String>) {
        let Some(id) = self.plugin_target() else {
            return self.status("Plugins: select one video clip", true);
        };
        let Some(mut effects) = self.clip(id).map(|c| c.effects.clone()) else {
            return;
        };
        if let Err(e) = f(&mut effects) {
            return self.status(e, true);
        }
        // They run on the decoded picture, before shaders get it.
        effects.sort_by_key(|e| !e.shader.is_empty());
        // No filter chain runs on these; a colour matte is one flat colour.
        let bare = self
            .clip(id)
            .and_then(|c| self.project.asset(c.asset))
            .is_some_and(|a| {
                use yarumi_project::AssetSource::{Adjustment, Camera, ColorMatte, Light, Null};
                matches!(
                    a.source,
                    Adjustment {} | Null {} | Camera {} | Light {} | ColorMatte { .. }
                )
            });
        if bare && effects.first().is_some_and(|e| e.shader.is_empty()) {
            return self.status(
                "This effect works on footage, text, patterns and nested sequences; here only shader effects do",
                true,
            );
        }
        self.exec(EditCommand::SetEffects { clip: id, effects });
        self.refresh();
    }

    /// Changes the clip's effect `i` as a whole: "off", "up", "down", "copy" or "remove".
    fn effect_action(&mut self, i: i32, what: &str) {
        let Ok(i) = usize::try_from(i) else { return };
        // Settings a template offers name an effect by its place.
        let offered = self.plugin_target().is_some_and(|id| {
            let mut fields = self.seq().controls.iter().filter(|c| c.layer == id);
            fields.any(|c| matches!(c.field, yarumi_timeline::Field::Effect(..)))
        });
        if offered && what != "off" {
            return self.status(
                "A setting of an effect on this layer is offered by the composition; take it off its list first",
                true,
            );
        }
        self.edit_effects(|list| {
            let effect = list.get_mut(i).ok_or("no such effect")?;
            let to = match what {
                "off" => {
                    effect.off = !effect.off;
                    return Ok(());
                }
                "copy" => {
                    let copy = effect.clone();
                    list.insert(i + 1, copy);
                    return Ok(());
                }
                "remove" => {
                    list.remove(i);
                    return Ok(());
                }
                "up" => i.checked_sub(1),
                _ => Some(i + 1),
            };
            let to = to.filter(|t| *t < list.len()).ok_or("It is at the end already")?;
            if list[to].shader.is_empty() != list[i].shader.is_empty() {
                return Err("Filters always run before shaders".into());
            }
            list.swap(i, to);
            Ok(())
        });
    }

    /// A setting of the target clip's effects, and the source frame at the playhead (held to the clip).
    fn plugin_param(&self, e: i32, p: i32) -> Option<(&yarumi_timeline::PluginParam, &yarumi_timeline::Clip, i64)> {
        let c = self.clip(self.plugin_target()?)?;
        let at = |i: i32| usize::try_from(i).ok();
        let p = c.effects.get(at(e)?)?.params.get(at(p)?)?;
        let f = c.source_frame(self.playhead.clamp(c.start, c.end() - 1));
        Some((p, c, f))
    }

    fn change_plugin_param(&mut self, e: i32, p: i32, change: impl FnOnce(&mut yarumi_timeline::Param, i64)) {
        let Some((_, _, f)) = self.plugin_param(e, p) else {
            return;
        };
        self.edit_effects(|list| {
            change(&mut list[e as usize].params[p as usize].value, f);
            Ok(())
        });
    }

    /// Adds or takes away the keyframe at the playhead ("key"), or goes to the one before or after it.
    fn plugin_param_key(&mut self, e: i32, p: i32, what: &str) {
        let Some((param, c, f)) = self.plugin_param(e, p) else {
            return;
        };
        let keys = &param.value.keys;
        let to = match what {
            "prev" => keys.iter().rev().find(|k| k.frame < f),
            "next" => keys.iter().find(|k| k.frame > f),
            _ => {
                let (v, has) = (param.at(f), keys.iter().any(|k| k.frame == f));
                return self.change_plugin_param(e, p, |q, f| {
                    if has {
                        q.remove_key(f);
                    } else {
                        q.set_animated(f, true);
                        q.set(f, v);
                    }
                });
            }
        };
        if let Some(t) = to.map(|k| c.start + k.frame - c.source_in).filter(|t| c.contains(*t)) {
            self.transport.stop();
            self.sync_audio();
            self.playhead = t;
            self.refresh();
        }
    }

    pub(super) fn add_plugin(&mut self, i: i32) {
        let Some(p) = usize::try_from(i)
            .ok()
            .and_then(|i| self.plugins.0.get(i))
            .map(|p| p.effect())
        else {
            return;
        };
        self.add_effect(p);
    }

    pub(super) fn add_effect(&mut self, effect: yarumi_timeline::PluginEffect) {
        if !effect.shader.is_empty() {
            // Shaders come last, so the new one's code is what the editor shows next.
            self.pick_shader(
                self.plugin_target()
                    .and_then(|id| self.clip(id))
                    .map_or(0, |c| c.effects.len()),
            );
        }
        self.edit_effects(|list| {
            list.push(effect);
            Ok(())
        });
    }

    pub(super) fn apply_effect(&mut self, i: i32) {
        let targets = self.dissolvable(self.selection.iter().copied());
        if targets.is_empty() {
            self.status(
                "Transitions: select a clip that directly follows another clip on its track",
                true,
            );
            return;
        }
        let Some(kind) = usize::try_from(i).ok().and_then(|i| Transition::ALL.get(i).copied()) else {
            if usize::try_from(i).ok() == Some(Transition::ALL.len()) {
                self.exec(EditCommand::SetDissolve {
                    clips: targets,
                    frames: 0,
                });
                self.refresh();
            }
            return;
        };
        self.set_transition(targets, kind);
    }

    /// Applies `kind`, keeping the current length or using one second.
    fn set_transition(&mut self, targets: Vec<yarumi_core::ClipId>, kind: Transition) {
        let current = targets
            .iter()
            .filter_map(|id| self.clip(*id))
            .map(|c| c.dissolve_in)
            .max()
            .unwrap_or(0);
        let second = self
            .seq()
            .rate
            .seconds_to_frame(yarumi_core::Rational::new(1, 1).expect("non-zero"));
        let frames = if current > 0 { current } else { second };
        self.exec(EditCommand::SetTransition {
            clips: targets,
            kind,
            frames,
        });
        self.refresh();
    }
}

/// Opens a folder or web page in the system's own program.
pub(super) fn open_external(what: &std::ffi::OsStr) -> std::io::Result<()> {
    let opener = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(opener).arg(what).spawn().map(|_| ())
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<EffectsUi>();
    let a = app.clone();
    g.on_apply(move |i| a.borrow_mut().apply_effect(i));
    let a = app.clone();
    g.on_toggle_key(move || {
        let mut a = a.borrow_mut();
        let hex = if a.key_on() { "" } else { "#00B140" };
        a.set_key(hex);
    });
    let a = app.clone();
    g.on_add_plugin(move |i| a.borrow_mut().add_plugin(i));
    let a = app.clone();
    g.on_effect_action(move |i, what| a.borrow_mut().effect_action(i, &what));
    let a = app.clone();
    g.on_find(move |text| {
        let mut a = a.borrow_mut();
        a.find_effect = text.trim().to_lowercase();
        if let Some(ui) = a.ui.upgrade() {
            a.refresh_effects(&ui);
        }
    });
    let a = app.clone();
    g.on_set_plugin_param(move |e, p, text| {
        let mut a = a.borrow_mut();
        let Some((param, ..)) = a.plugin_param(e, p) else {
            return;
        };
        let (min, max) = (param.min, param.max);
        match text.trim().parse::<f64>() {
            Ok(v) if v.is_finite() => a.change_plugin_param(e, p, |q, f| q.set(f, v.clamp(min, max))),
            _ => a.status(format!("\"{text}\" is not a number"), true),
        }
    });
    let a = app.clone();
    g.on_key_plugin_param(move |e, p, what| a.borrow_mut().plugin_param_key(e, p, &what));
    let a = app.clone();
    g.on_open_plugin_folder(move || {
        let a = a.borrow();
        let Some(dir) = crate::plugins::folder() else {
            return a.status("No user config folder on this system", true);
        };
        if let Err(e) = std::fs::create_dir_all(&dir) {
            return a.status(format!("Could not create {}: {e}", dir.display()), true);
        }
        if let Err(e) = open_external(dir.as_os_str()) {
            a.status(format!("Could not open {}: {e}", dir.display()), true);
        }
    });
    let (a, w) = (app.clone(), ui.as_weak());
    g.on_reload_plugins(move || {
        let mut a = a.borrow_mut();
        a.plugins = crate::plugins::load();
        let (n, bad) = (a.plugins.0.len(), a.plugins.1.len());
        a.status(
            format!(
                "{n} plugin(s) loaded{}",
                if bad > 0 {
                    format!(", {bad} refused")
                } else {
                    String::new()
                }
            ),
            bad > 0,
        );
        if let Some(ui) = w.upgrade() {
            a.refresh_plugins(&ui);
        }
    });
}
