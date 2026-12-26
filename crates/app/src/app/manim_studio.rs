//! Manim Studio: edit a Manim scene script, render it with the user's Python + Manim as a separate
//! process, and import the result into the project bin.

use super::{App, post};
use crate::manim::{self, ParamKind, Quality};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use yarumi_core::{AssetId, ClipId};
use yarumi_project::ManimLink;
use yarumi_ui::{CodeToken, MainWindow, ManimUi, SceneSetting};

const LOG_LINES: usize = 200;

/// A Manim or pip process run from the studio; cancelling kills it and stops the steps after it.
#[derive(Default)]
struct Run {
    cancelled: bool,
    child: Option<Child>,
}

#[derive(Default)]
pub(super) struct ManimState {
    script: String,
    available: bool,
    running: Option<Arc<Mutex<Run>>>,
    log: VecDeque<String>,
    /// The script a template replaced, until it is restored.
    previous: Option<String>,
    /// Bin asset whose scene is being edited: a render re-points it instead of importing a new asset.
    target: Option<AssetId>,
    /// The script in the editor came with a project or an earlier version, and was never allowed to run here.
    unknown: bool,
    /// Scripts of bin assets with settings changed in the Inspector, until they are rendered.
    changed: HashMap<AssetId, String>,
}

/// What to render, and what to do with it.
struct Order {
    link: ManimLink,
    /// Point this asset at the render instead of importing it.
    target: Option<AssetId>,
    /// Add the imported render to the open composition.
    layer: bool,
    /// Sequence frame the scene starts at, for its sound.
    start: i64,
}

// shortcut: one script per machine (not per project); store it in the project when scenes need to
// travel with it.
fn studio_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "Yarumi", "Yarumi").map(|d| d.data_local_dir().join("manim"))
}

/// The virtual environment "Set up Manim" creates.
fn env_dir() -> Option<PathBuf> {
    studio_dir().map(|d| d.join("env"))
}

/// Scripts, without their settings' values, that may run on this computer.
fn trusted_file() -> Option<PathBuf> {
    studio_dir().map(|d| d.join("trusted.json"))
}

fn trusted() -> Vec<String> {
    trusted_file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn is_trusted(script: &str) -> bool {
    let code = manim::code_only(script);
    let ours = [manim::DEFAULT_SCRIPT]
        .into_iter()
        .chain(manim::TEMPLATES.iter().map(|t| t.1));
    ours.map(manim::code_only).any(|t| t == code) || trusted().contains(&code)
}

fn trust(script: &str) {
    if is_trusted(script) {
        return;
    }
    let mut all = trusted();
    all.push(manim::code_only(script));
    // Every version of a script that is being written ends up here; old ones are only asked about again.
    all.drain(..all.len().saturating_sub(300));
    if let (Some(file), Ok(json)) = (trusted_file(), serde_json::to_vec(&all)) {
        let _ = file.parent().map(std::fs::create_dir_all);
        if let Err(e) = std::fs::write(&file, json) {
            tracing::warn!("could not write {}: {e}", file.display());
        }
    }
}

/// Asks before a script that came with a project runs for the first time. No borrow is held: the dialog keeps the
/// window's timers running.
fn may_run(script: &str, unknown: bool) -> bool {
    let ok = !unknown
        || is_trusted(script)
        || rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title("Run this script?")
            .set_description(
                "This scene's Python script has not run on this computer before. It can do anything you can: read, \
                 change and send files.\n\nRun it only if you trust whoever wrote it. You can read it with Edit in Manim.",
            )
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            == rfd::MessageDialogResult::Yes;
    if ok {
        trust(script);
    }
    ok
}

fn rows(script: &str) -> Vec<SceneSetting> {
    manim::params(script)
        .into_iter()
        .map(|p| SceneSetting {
            label: p.label.into(),
            kind: p.kind as i32,
            value: p.value.into(),
        })
        .collect()
}

/// `None` when nothing changed: replacing the rows would take the keyboard from the field being typed in.
fn new_rows(shown: &ModelRc<SceneSetting>, script: &str) -> Option<ModelRc<SceneSetting>> {
    let rows = rows(script);
    (!shown.iter().eq(rows.iter().cloned())).then(|| ModelRc::from(Rc::new(VecModel::from(rows))))
}

/// Runs each (program, args) in turn in `cwd`, streaming its output to the log, until one fails or the run is
/// cancelled.
fn run_steps(run: &Mutex<Run>, cwd: &Path, steps: &[(String, Vec<String>)]) -> Result<(), String> {
    for (program, args) in steps {
        let line = format!("> {program} {}", args.join(" "));
        post(move |a| a.manim_log(line));
        let readers: Vec<Box<dyn Read + Send>> = {
            let mut r = run.lock().map_err(|_| "process lock poisoned")?;
            if r.cancelled {
                return Err("cancelled".into());
            }
            let mut child = manim::command(program)
                .args(args)
                .current_dir(cwd)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .env("PYTHONIOENCODING", "utf-8")
                .env("COLUMNS", "400") // one log record per line instead of Rich's 80-column layout
                .spawn()
                .map_err(|e| format!("could not start {program}: {e}"))?;
            let pipes = [
                child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
                child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
            ];
            r.child = Some(child);
            pipes.into_iter().flatten().collect()
        };
        let pipes: Vec<_> = readers
            .into_iter()
            .map(|r| std::thread::spawn(move || stream(r)))
            .collect();
        for p in pipes {
            let _ = p.join();
        }
        let child = run.lock().ok().and_then(|mut r| r.child.take());
        match child.map(|mut c| c.wait()) {
            Some(Ok(s)) if s.success() => {}
            Some(Ok(s)) => return Err(format!("{program} failed ({s}); see the output panel")),
            Some(Err(e)) => return Err(format!("{program} did not finish: {e}")),
            None => return Err("cancelled".into()),
        }
    }
    Ok(())
}

/// Padded with spaces up to its column, as the code editor needs it.
pub(super) fn code_token(t: manim::Token) -> CodeToken {
    CodeToken {
        text: format!("{}{}", " ".repeat(t.col), t.text).into(),
        line: t.line as i32,
        col: t.col as i32,
        kind: t.kind as i32,
    }
}

impl App {
    fn manim_log(&mut self, line: impl Into<String>) {
        let log = &mut self.manim.log;
        log.push_back(line.into());
        while log.len() > LOG_LINES {
            log.pop_front();
        }
        if let Some(ui) = self.ui.upgrade() {
            let text: Vec<&str> = log.iter().map(String::as_str).collect();
            ui.global::<ManimUi>().set_log(text.join("\n").into());
        }
    }

    fn set_scenes(&self, ui: &MainWindow) {
        let g = ui.global::<ManimUi>();
        let tokens: Vec<CodeToken> = manim::highlight(&self.manim.script)
            .into_iter()
            .map(code_token)
            .collect();
        g.set_tokens(ModelRc::from(Rc::new(VecModel::from(tokens))));
        g.set_line_count(self.manim.script.matches('\n').count() as i32 + 1);
        if let Some(rows) = new_rows(&g.get_settings(), &self.manim.script) {
            g.set_settings(rows);
        }
        let names: Vec<SharedString> = manim::scene_names(&self.manim.script)
            .into_iter()
            .map(Into::into)
            .collect();
        let current = g.get_scenes();
        if current.iter().eq(names.iter().cloned()) {
            return;
        }
        let keep = usize::try_from(g.get_scene())
            .ok()
            .and_then(|i| current.row_data(i))
            .and_then(|s| names.iter().position(|n| *n == s))
            .unwrap_or(0);
        g.set_scenes(ModelRc::from(Rc::new(VecModel::from(names))));
        g.set_scene(keep as i32);
    }

    fn manim_edited(&mut self, text: &str) {
        self.manim.script = text.to_string();
        if let Some(dir) = studio_dir()
            && std::fs::create_dir_all(&dir).is_ok()
        {
            let _ = std::fs::write(dir.join("scene.py"), text);
        }
        if let Some(ui) = self.ui.upgrade() {
            self.set_scenes(&ui);
        }
    }

    fn manim_template(&mut self, i: usize) {
        let Some((name, src)) = manim::TEMPLATES.get(i) else {
            return;
        };
        if self.manim.script != *src {
            let old = std::mem::replace(&mut self.manim.script, src.to_string());
            // Templates are always available again; only a script of the user's is worth keeping.
            if !manim::TEMPLATES.iter().any(|(_, t)| *t == old) {
                self.manim.previous = Some(old);
            }
        }
        self.manim_script_changed();
        self.status(format!("Manim: started from the \"{name}\" template"), false);
    }

    fn manim_restore(&mut self) {
        if let Some(old) = self.manim.previous.take() {
            self.manim.script = old;
            self.manim_script_changed();
        }
    }

    /// After the script is replaced from outside the editor: show, save and rescan it.
    fn manim_script_changed(&mut self) {
        self.manim.unknown = !is_trusted(&self.manim.script);
        let text = self.manim.script.clone();
        if let Some(ui) = self.ui.upgrade() {
            let g = ui.global::<ManimUi>();
            g.set_script(text.as_str().into());
            g.set_can_restore(self.manim.previous.is_some());
        }
        self.manim_edited(&text);
    }

    fn on_manim_detected(&mut self, python: String, result: Result<String, String>) {
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<ManimUi>();
        self.manim.available = result.is_ok();
        g.set_available(result.is_ok());
        g.set_checked(true);
        g.set_status(
            match result {
                Ok(v) => format!("Manim Community v{v} · {python}"),
                Err(e) => format!(
                    "Manim is not available for \"{python}\" ({e}). Pick an interpreter that has it, or let \
                     Set up Manim create an environment for it."
                ),
            }
            .into(),
        );
    }

    /// The interpreter Manim runs with (see `manim::python`).
    fn manim_python(&self) -> String {
        manim::python(
            self.settings.manim_python.as_deref(),
            env_dir().map(|d| manim::env_python(&d)).as_deref(),
        )
    }

    /// Checks in the background whether the interpreter can import Manim.
    fn detect_manim(&mut self) {
        self.manim.available = false;
        if let Some(ui) = self.ui.upgrade() {
            let g = ui.global::<ManimUi>();
            g.set_available(false);
            g.set_checked(false);
            g.set_status("Looking for Manim… (its first import can take a minute)".into());
        }
        let python = self.manim_python();
        std::thread::spawn(move || {
            let out = manim::command(&python)
                .args(["-c", "import manim; print(manim.__version__)"])
                .stdin(Stdio::null())
                .output();
            let result = match out {
                Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).trim().to_string()),
                Ok(o) => Err(String::from_utf8_lossy(&o.stderr)
                    .lines()
                    .rev()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("import failed")
                    .trim()
                    .to_string()),
                Err(e) => Err(e.to_string()),
            };
            post(move |a| a.on_manim_detected(python, result));
        });
    }

    fn choose_interpreter(&mut self) {
        let mut dialog = rfd::FileDialog::new().set_title("Python interpreter with Manim");
        if cfg!(windows) {
            dialog = dialog.add_filter("Python", &["exe"]);
        }
        let Some(path) = dialog.pick_file() else { return };
        self.settings.manim_python = Some(path);
        self.save_settings();
        self.detect_manim();
    }

    /// Creates a virtual environment in Yarumi's data folder with the system Python and installs Manim
    /// Community into it from PyPI, then uses it.
    fn manim_setup(&mut self) {
        if self.manim.running.is_some() {
            return;
        }
        let (Some(dir), Some(env)) = (studio_dir(), env_dir()) else {
            return self.status("Manim: no data folder on this system", true);
        };
        if let Err(e) = std::fs::create_dir_all(&dir) {
            return self.status(format!("Manim: could not create {}: {e}", dir.display()), true);
        }
        let py = manim::env_python(&env);
        let mut steps = Vec::new();
        if !py.exists() {
            let args = ["-m", "venv", &env.display().to_string()].map(String::from).to_vec();
            steps.push((manim::system_python().to_string(), args));
        }
        let pip = ["-m", "pip", "install", "--upgrade", "manim"]
            .map(String::from)
            .to_vec();
        steps.push((py.display().to_string(), pip));
        self.manim.log.clear();
        self.manim_log(format!("Setting up Manim in {} (downloads from PyPI)", env.display()));
        let run = self.start_run();
        std::thread::spawn(move || {
            let result = run_steps(&run, &dir, &steps);
            post(move |a| {
                a.manim_finished(result.as_ref().err().cloned());
                if result.is_ok() {
                    a.settings.manim_python = Some(py);
                    a.save_settings();
                    a.status("Manim is set up in Yarumi's own environment", false);
                    a.detect_manim();
                }
            });
        });
    }

    fn start_run(&mut self) -> Arc<Mutex<Run>> {
        let run = Arc::new(Mutex::new(Run::default()));
        self.manim.running = Some(run.clone());
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<ManimUi>().set_rendering(true);
        }
        run
    }

    /// Loads a rendered asset's scene into the studio; the next render re-points that asset.
    pub(super) fn edit_manim(&mut self, asset: AssetId) {
        let Some(mut link) = self.project.manim_link(asset).cloned() else {
            return;
        };
        link.script = self.manim.changed.get(&asset).cloned().unwrap_or(link.script);
        if self.manim.script != link.script {
            self.manim.previous = Some(std::mem::replace(&mut self.manim.script, link.script.clone()));
        }
        self.manim.target = Some(asset);
        self.manim_script_changed();
        if let Some(ui) = self.ui.upgrade() {
            let g = ui.global::<ManimUi>();
            if let Some(i) = g.get_scenes().iter().position(|s| s == link.scene.as_str()) {
                g.set_scene(i as i32);
            }
            g.set_quality(if link.draft { 0 } else { 1 });
            g.set_transparent(link.transparent);
            ui.set_workspace(7);
        }
        self.refresh_manim_target();
    }

    fn refresh_manim_target(&self) {
        let name = self
            .manim
            .target
            .and_then(|id| self.project.asset(id))
            .map(|a| a.name.clone());
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<ManimUi>().set_target(name.unwrap_or_default().into());
        }
    }

    /// The selected clip and the scene it was rendered from, with the changes not rendered yet.
    fn scene_clip(&self) -> Option<(ClipId, ManimLink, bool)> {
        let id = *self.selection.iter().next().filter(|_| self.selection.len() == 1)?;
        let mut link = self.project.manim_link(self.clip(id)?.asset)?.clone();
        let changed = self.manim.changed.get(&link.asset);
        let is_changed = changed.is_some();
        link.script = changed.cloned().unwrap_or(link.script);
        Some((id, link, is_changed))
    }

    pub(super) fn refresh_clip_scene(&self, ui: &MainWindow) {
        let g = ui.global::<ManimUi>();
        g.set_can_layer(self.seq().comp.is_some());
        let clip = self.scene_clip();
        g.set_has_clip(clip.is_some());
        let Some((_, link, changed)) = clip else { return };
        g.set_clip_scene(link.scene.as_str().into());
        g.set_clip_changed(changed);
        if let Some(rows) = new_rows(&g.get_clip_settings(), &link.script) {
            g.set_clip_settings(rows);
        }
    }

    fn set_studio_setting(&mut self, i: usize, value: &str) {
        match manim::with_param(&self.manim.script, i, value) {
            Ok(new) => {
                self.manim.script = new;
                if let Some(ui) = self.ui.upgrade() {
                    ui.global::<ManimUi>().set_script(self.manim.script.as_str().into());
                }
                let text = self.manim.script.clone();
                self.manim_edited(&text);
            }
            Err(e) => self.status(e, true),
        }
    }

    fn set_clip_setting(&mut self, i: usize, value: &str) {
        let Some((_, link, _)) = self.scene_clip() else { return };
        match manim::with_param(&link.script, i, value) {
            Ok(new) => {
                let rendered = self.project.manim_link(link.asset).is_some_and(|l| l.script == new);
                if rendered {
                    self.manim.changed.remove(&link.asset);
                } else {
                    self.manim.changed.insert(link.asset, new);
                }
            }
            Err(e) => self.status(e, true),
        }
        self.refresh();
    }

    /// A finished render: re-points the asset it was made for, or imports a new linked asset.
    fn manim_rendered(
        &mut self,
        path: PathBuf,
        probed: Result<yarumi_media::MediaInfo, String>,
        thumb: Option<super::Thumb>,
        order: Order,
    ) {
        let link = order.link;
        if let (Some(id), Ok(info)) = (order.target, &probed) {
            let Some(name) = self.project.asset(id).map(|a| a.name.clone()) else {
                return self.status(
                    "The render is done, but what it was for is no longer in the project",
                    true,
                );
            };
            match self.project.relink(id, path.clone(), info.clone()) {
                Ok(()) => {
                    if self.manim.changed.get(&id).is_some_and(|s| *s == link.script) {
                        self.manim.changed.remove(&id);
                    }
                    let link = ManimLink { asset: id, ..link };
                    self.project.manim_links.retain(|l| l.asset != id);
                    self.project.manim_links.push(link);
                    self.thumbs.remove(&id);
                    if let Some(t) = thumb {
                        self.thumbs.insert(id, t.image());
                    }
                    self.assets_dirty = true;
                    self.scan_media();
                    self.sync_audio();
                    self.status(
                        format!("Updated {name}: every clip that uses it shows the new render"),
                        false,
                    );
                    return self.refresh();
                }
                Err(e) => self.status(
                    format!("Could not update {name} ({e}); imported the render as a new asset"),
                    true,
                ),
            }
        }
        let before = self.project.assets.len();
        self.on_imported(path, probed, thumb);
        if let Some(a) = self.project.assets.get_mut(before) {
            // The file's name also says what it was made from.
            a.name.clone_from(&link.scene);
            self.project.manim_links.push(ManimLink { asset: a.id, ..link });
            if order.layer {
                self.add_asset_layer(before);
            }
            self.refresh();
        }
    }

    /// The scene chosen in the studio.
    fn studio_order(&mut self, layer: bool) -> Option<Order> {
        let ui = self.ui.upgrade()?;
        let g = ui.global::<ManimUi>();
        let Some(scene) = usize::try_from(g.get_scene())
            .ok()
            .and_then(|i| g.get_scenes().row_data(i))
        else {
            self.status("Manim: the script has no scene to render", true);
            return None;
        };
        let target = self
            .manim
            .target
            .filter(|id| !layer && self.project.asset(*id).is_some());
        let shows = |c: &&yarumi_timeline::Clip| Some(c.asset) == target;
        let clip = self.seq().tracks.iter().flat_map(|t| &t.clips).find(shows);
        Some(Order {
            link: ManimLink {
                asset: AssetId::new(),
                scene: scene.to_string(),
                script: self.manim.script.clone(),
                draft: g.get_quality() == 0,
                transparent: g.get_transparent(),
            },
            target,
            layer,
            start: match clip {
                Some(c) => c.start - c.source_in,
                None if layer => self.playhead,
                None => 0,
            },
        })
    }

    /// Writes the measured sound from frame `start` on, one value per frame, and returns the text.
    fn sound_data(&self, start: i64) -> Result<String, String> {
        let seq = self.seq();
        if !seq.has_sound() {
            return Err("this scene follows sound: select the clip with the sound and use Measure sound first".into());
        }
        let end = seq.comp.map_or(seq.duration(), |c| c.duration);
        // Half an hour is as far as sound is measured.
        let end = end.min(start + (seq.rate.to_f64() * 1800.0) as i64);
        let levels: Vec<_> = (start..end).map(|f| seq.sound_at(f)).collect();
        let of = |get: fn(&yarumi_timeline::Levels) -> f32| levels.iter().map(get).collect::<Vec<_>>();
        Ok(serde_json::json!({
            "fps": seq.rate.to_f64(),
            "loudness": of(|l| l.loudness),
            "bass": of(|l| l.bass()),
            "mids": of(|l| l.mids()),
            "treble": of(|l| l.treble()),
            "beat": of(|l| l.beat),
        })
        .to_string())
    }

    fn manim_render(&mut self, order: Order) {
        if !self.manim.available || self.manim.running.is_some() {
            return;
        }
        let Some(dir) = studio_dir() else {
            return self.status("Manim: no data folder for renders on this system", true);
        };
        let link = &order.link;
        let settings = manim::params(&link.script);
        let sound = if settings.iter().any(|p| p.kind == ParamKind::Sound) {
            match self.sound_data(order.start) {
                Ok(s) => Some(s),
                Err(e) => return self.status(format!("Manim: {e}"), true),
            }
        } else {
            None
        };
        let seq = self.seq();
        let quality = if link.draft {
            Quality::Draft
        } else {
            Quality::Sequence {
                width: seq.width,
                height: seq.height,
                fps: seq.rate.to_f64(),
            }
        };
        let current = order.target.and_then(|id| match &self.project.asset(id)?.source {
            yarumi_project::AssetSource::Media { path, .. } => Some(path.clone()),
            _ => None,
        });
        let python = self.manim_python();
        self.manim.log.clear();
        let run = self.start_run();
        self.status(format!("Rendering {} with Manim…", link.scene), false);

        std::thread::Builder::new()
            .name("manim".into())
            .spawn(move || {
                let made = rendered(&run, &dir, python, &order.link, quality, sound, current.as_deref());
                match made {
                    Ok((path, probed)) => {
                        let thumb = match &probed {
                            Ok(info) if info.video.is_some() => super::make_thumb(&path, info.duration),
                            _ => None,
                        };
                        post(move |a| {
                            a.manim_finished(None);
                            a.manim_rendered(path, probed, thumb, order);
                        });
                    }
                    Err(e) => post(move |a| a.manim_finished(Some(e))),
                }
            })
            .expect("spawn manim thread");
    }

    fn manim_finished(&mut self, error: Option<String>) {
        self.manim.running = None;
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<ManimUi>().set_rendering(false);
        }
        if let Some(e) = error {
            self.manim_log(format!("! {e}"));
            self.status(format!("Manim: {e}"), true);
        }
    }

    fn manim_cancel(&mut self) {
        if let Some(running) = &self.manim.running
            && let Ok(mut r) = running.lock()
        {
            r.cancelled = true;
            if let Some(mut child) = r.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

type Rendered = (PathBuf, Result<yarumi_media::MediaInfo, String>);

/// Renders a scene, or finds the render made from the same script, settings, data and size. Asking again for the one
/// that is shown already (`current`) renders anew, for scripts that read something Yarumi does not know of.
fn rendered(
    run: &Mutex<Run>,
    dir: &Path,
    python: String,
    link: &ManimLink,
    quality: Quality,
    sound: Option<String>,
    current: Option<&Path>,
) -> Result<Rendered, String> {
    let settings = manim::params(&link.script);
    let mut hash = std::hash::DefaultHasher::new();
    let format = format!("{quality:?} {}", link.transparent);
    (&link.script, format, &sound).hash(&mut hash);
    for p in settings
        .iter()
        .filter(|p| p.kind == ParamKind::File && !p.value.is_empty())
    {
        let data = std::fs::read(&p.value).map_err(|e| format!("could not read {}: {e}", p.value))?;
        data.hash(&mut hash);
    }
    let name = format!("{}_{:016x}_", link.scene, hash.finish());
    let media = dir.join("media");
    if let Some(path) = manim::find_render(&media, &name).filter(|p| Some(p.as_path()) != current)
        // One cut short by a cancelled render cannot be read.
        && let Ok(info) = yarumi_media::probe(&path)
    {
        post(|a| a.manim_log("Nothing changed since an earlier render; using that one."));
        return Ok((path, Ok(info)));
    }

    let mut script = link.script.clone();
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let write = |file: &Path, text: &str| {
        std::fs::write(file, text).map_err(|e| format!("could not write {}: {e}", file.display()))
    };
    if let Some(sound) = sound {
        let file = dir.join("sound.json");
        write(&file, &sound)?;
        for (i, _) in settings.iter().enumerate().filter(|(_, p)| p.kind == ParamKind::Sound) {
            script = manim::with_param(&script, i, &file.display().to_string())?;
        }
    }
    // Beside scene.py, which holds what the studio's editor shows.
    let file = dir.join("render.py");
    write(&file, &script)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let name = format!("{name}{stamp}");
    let args = manim::render_args(&file, &link.scene, quality, link.transparent, &media, &name);
    run_steps(run, dir, &[(python, args)])?;
    let path = manim::find_render(&media, &name).ok_or("Manim finished but its video file was not found")?;
    let probed = yarumi_media::probe(&path).map_err(|e| e.to_string());
    Ok((path, probed))
}

/// Forwards a pipe to the output panel line by line (progress bars redraw with `\r`).
fn stream(mut r: Box<dyn Read + Send>) {
    let mut buf = [0u8; 4096];
    let mut line = Vec::new();
    while let Ok(n) = r.read(&mut buf) {
        if n == 0 {
            break;
        }
        for &b in &buf[..n] {
            if b == b'\n' || b == b'\r' {
                let text = String::from_utf8_lossy(&line).trim_end().to_string();
                line.clear();
                if !text.is_empty() {
                    post(move |a| a.manim_log(text));
                }
            } else {
                line.push(b);
            }
        }
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<ManimUi>();
    {
        let mut a = app.borrow_mut();
        a.manim.script = studio_dir()
            .and_then(|d| std::fs::read_to_string(d.join("scene.py")).ok())
            .unwrap_or_else(|| manim::DEFAULT_SCRIPT.to_string());
        a.manim.unknown = !is_trusted(&a.manim.script);
        g.set_script(a.manim.script.as_str().into());
        a.set_scenes(ui);
    }
    g.set_output_dir(
        studio_dir()
            .map_or("(no data folder)".into(), |d| d.join("media").display().to_string())
            .into(),
    );
    let a = app.clone();
    g.on_edited(move |t| a.borrow_mut().manim_edited(&t));
    g.set_templates(ModelRc::from(Rc::new(VecModel::from(
        manim::TEMPLATES
            .iter()
            .map(|(n, _)| SharedString::from(*n))
            .collect::<Vec<_>>(),
    ))));
    let a = app.clone();
    g.on_use_template(move |i| a.borrow_mut().manim_template(i.max(0) as usize));
    let a = app.clone();
    g.on_restore(move || a.borrow_mut().manim_restore());
    let studio = |app: &Rc<std::cell::RefCell<App>>, layer: bool| {
        let a = app.clone();
        move || {
            let (script, unknown) = {
                let a = a.borrow();
                (a.manim.script.clone(), a.manim.unknown)
            };
            if may_run(&script, unknown) {
                let mut a = a.borrow_mut();
                a.manim.unknown = false;
                if let Some(order) = a.studio_order(layer) {
                    a.manim_render(order);
                }
            }
        }
    };
    g.on_render(studio(app, false));
    g.on_render_layer(studio(app, true));
    let a = app.clone();
    g.on_update_clip(move || {
        let Some((id, link, _)) = a.borrow().scene_clip() else {
            return;
        };
        // Scripts in a project can come from anyone.
        if !may_run(&link.script, true) {
            return;
        }
        let mut a = a.borrow_mut();
        let start = a.clip(id).map_or(0, |c| c.start - c.source_in);
        let target = Some(link.asset);
        a.manim_render(Order {
            link,
            target,
            layer: false,
            start,
        });
    });
    let a = app.clone();
    g.on_edit_clip(move || {
        let mut a = a.borrow_mut();
        if let Some((_, link, _)) = a.scene_clip() {
            a.edit_manim(link.asset);
        }
    });
    let a = app.clone();
    g.on_set_setting(move |i, t| a.borrow_mut().set_studio_setting(i.max(0) as usize, &t));
    let a = app.clone();
    g.on_set_clip_setting(move |i, t| a.borrow_mut().set_clip_setting(i.max(0) as usize, &t));
    let pick = || {
        let dialog = rfd::FileDialog::new().set_title("Data for the scene");
        let dialog = dialog
            .add_filter("Data", &["csv", "json"])
            .add_filter("All files", &["*"]);
        dialog.pick_file().map(|p| p.display().to_string())
    };
    let a = app.clone();
    g.on_choose_file(move |i| {
        if let Some(p) = pick() {
            a.borrow_mut().set_studio_setting(i.max(0) as usize, &p);
        }
    });
    let a = app.clone();
    g.on_choose_clip_file(move |i| {
        if let Some(p) = pick() {
            a.borrow_mut().set_clip_setting(i.max(0) as usize, &p);
        }
    });
    g.on_color(|t| {
        let c = u32::from_str_radix(t.trim_start_matches('#'), 16).unwrap_or(0);
        slint::Color::from_argb_encoded(0xff00_0000 | c)
    });
    let a = app.clone();
    g.on_cancel(move || a.borrow_mut().manim_cancel());

    let a = app.clone();
    g.on_choose_interpreter(move || a.borrow_mut().choose_interpreter());
    let a = app.clone();
    g.on_set_up(move || a.borrow_mut().manim_setup());
    let a = app.clone();
    g.on_detach(move || {
        let mut a = a.borrow_mut();
        a.manim.target = None;
        a.refresh_manim_target();
    });
    app.borrow_mut().detect_manim();
}
