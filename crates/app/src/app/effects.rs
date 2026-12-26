//! Effects workspace: transition browser (applied to the selection) and a list of the built-in clip
//! effects, which are edited in the Inspector.

use super::App;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::rc::Rc;
use yarumi_timeline::{EditCommand, Transition};
use yarumi_ui::{AppliedPlugin, EffectItem, EffectsUi, MainWindow, PluginParamRow, PluginRow};

/// Built-in effects every clip carries: (heading, name, detail).
const BUILT_IN: [(&str, &str, &str); 14] = [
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
        "Chroma key",
        "Green / blue screen or any colour, in the Color workspace",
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
        let g = ui.global::<EffectsUi>();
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
                .map(|p| PluginRow {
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
        let applied = target.and_then(|id| self.clip(id)).map_or(Vec::new(), |c| {
            c.effects
                .iter()
                .map(|e| AppliedPlugin {
                    name: e.name.as_str().into(),
                    shader: !e.shader.is_empty(),
                    params: model(
                        e.params
                            .iter()
                            .map(|p| PluginParamRow {
                                label: p.label.as_str().into(),
                                value: format!("{}", p.value).into(),
                                range: format!("{}–{}", p.min, p.max).into(),
                            })
                            .collect(),
                    ),
                })
                .collect()
        });
        g.set_applied(model(applied));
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
    g.on_add_plugin(move |i| a.borrow_mut().add_plugin(i));
    let a = app.clone();
    g.on_remove_plugin(move |i| {
        a.borrow_mut().edit_effects(|list| {
            let i = usize::try_from(i)
                .ok()
                .filter(|i| *i < list.len())
                .ok_or("no such effect")?;
            list.remove(i);
            Ok(())
        });
    });
    let a = app.clone();
    g.on_set_plugin_param(move |e, p, text| {
        a.borrow_mut().edit_effects(|list| {
            let param = usize::try_from(e)
                .ok()
                .and_then(|e| list.get_mut(e))
                .and_then(|eff| usize::try_from(p).ok().and_then(|p| eff.params.get_mut(p)))
                .ok_or("no such parameter")?;
            let v: f64 = text.trim().parse().map_err(|_| format!("\"{text}\" is not a number"))?;
            if !v.is_finite() {
                return Err("not a number".into());
            }
            param.value = v.clamp(param.min, param.max);
            Ok(())
        });
    });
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
