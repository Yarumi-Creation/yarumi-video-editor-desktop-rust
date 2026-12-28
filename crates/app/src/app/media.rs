//! Media workspace: every asset with its stream details, usage, offline state and relinking.

use super::App;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use yarumi_project::AssetSource;
use yarumi_ui::{MainWindow, MediaRow, MediaUi};

/// Preview proxy of one asset.
pub(super) enum Proxy {
    Ready(PathBuf),
    Making { progress: f32, cancel: Arc<AtomicBool> },
    Failed(String),
}

fn details(info: &yarumi_media::MediaInfo) -> String {
    let mut lines = Vec::new();
    if let Some(v) = &info.video {
        let fps = match (v.still, v.frame_rate) {
            (true, _) => " · still image".to_string(),
            (false, Some(r)) => format!(" · {:.3} fps", r.to_f64()),
            (false, None) => " · unknown frame rate".to_string(),
        };
        lines.push(format!(
            "Video: {} {}×{}{} · {}",
            v.codec, v.width, v.height, fps, v.pixel_format
        ));
    }
    if let Some(a) = &info.audio {
        lines.push(format!("Audio: {} · {} Hz · {} ch", a.codec, a.sample_rate, a.channels));
    }
    let mut file = vec![format!("Container: {}", info.container)];
    if let Some(d) = info.duration.filter(|_| !info.video.as_ref().is_some_and(|v| v.still)) {
        file.push(format!("{:.2} s", d.to_f64()));
    }
    if info.bit_rate > 0 {
        file.push(format!("{:.0} kb/s", info.bit_rate as f64 / 1000.0));
    }
    lines.push(file.join(" · "));
    lines.join("\n")
}

/// Whether a file a project names may be copied along with it: media and LUTs only.
pub(super) fn collectable(p: &std::path::Path) -> bool {
    p.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .is_some_and(|e| e == "cube" || super::MEDIA_EXTENSIONS.contains(&e.as_str()))
}

impl App {
    pub(super) fn refresh_media(&self, ui: &MainWindow) {
        let seq = self.seq();
        let uses = |id| {
            seq.tracks
                .iter()
                .flat_map(|t| &t.clips)
                .filter(|c| c.asset == id)
                .count() as i32
        };
        let rows: Vec<MediaRow> = self
            .project
            .assets
            .iter()
            .map(|a| {
                let thumb = self.thumbs.get(&a.id).cloned();
                let (proxy_state, proxy_note) = match (&a.source, self.proxies.get(&a.id)) {
                    (AssetSource::Media { info, .. }, None) => match crate::proxy::unsupported(info) {
                        Some(why) => (0, why.to_string()),
                        None => (1, "none — the preview decodes the original".into()),
                    },
                    (_, Some(Proxy::Making { progress, .. })) => (2, format!("making… {:.0} %", progress * 100.0)),
                    (_, Some(Proxy::Ready(p))) => (3, format!("ready · {}", p.display())),
                    (_, Some(Proxy::Failed(e))) => (4, format!("failed: {e}")),
                    _ => (0, String::new()),
                };
                let (kind, details, path, relinkable) = match &a.source {
                    AssetSource::ColorMatte { rgba } => (
                        "Colour matte".into(),
                        format!("#{:02X}{:02X}{:02X} · generated, any length", rgba[0], rgba[1], rgba[2]),
                        String::new(),
                        false,
                    ),
                    AssetSource::Title {} => (
                        "Title".into(),
                        "Generated text; each clip carries its own text".into(),
                        String::new(),
                        false,
                    ),
                    AssetSource::Adjustment {} => (
                        "Adjustment layer".into(),
                        "Its colour, blur and sharpen settings apply to the tracks below".into(),
                        String::new(),
                        false,
                    ),
                    AssetSource::Particles {} => (
                        "Particles".into(),
                        "Generated; each clip carries its own settings".into(),
                        String::new(),
                        false,
                    ),
                    AssetSource::Pattern {} => (
                        "Pattern".into(),
                        "Generated gradient, shapes or noise; each clip carries its own look".into(),
                        String::new(),
                        false,
                    ),
                    AssetSource::Camera {} => (
                        "Camera".into(),
                        "Draws nothing; 3D layers are seen through it".into(),
                        String::new(),
                        false,
                    ),
                    AssetSource::Light {} => (
                        "Light".into(),
                        "Draws nothing; it lights the 3D layers".into(),
                        String::new(),
                        false,
                    ),
                    AssetSource::Null {} => (
                        "Null object".into(),
                        "Draws nothing; other layers can follow it".into(),
                        String::new(),
                        false,
                    ),
                    AssetSource::Sequence { id } => (
                        "Nested sequence".into(),
                        self.sequence_by_id(*id)
                            .map_or("the sequence no longer exists".into(), |s| {
                                format!("{} · {}×{}", s.name, s.width, s.height)
                            }),
                        String::new(),
                        false,
                    ),
                    AssetSource::Media { path, info } => {
                        let kind = match (&info.video, &info.audio) {
                            (Some(v), _) if v.still => "Image",
                            (Some(_), Some(_)) => "Video + audio",
                            (Some(_), None) => "Video",
                            (None, _) => "Audio",
                        };
                        (kind.to_string(), details(info), path.display().to_string(), true)
                    }
                };
                MediaRow {
                    name: a.name.as_str().into(),
                    kind: kind.into(),
                    details: details.into(),
                    path: path.into(),
                    uses: uses(a.id),
                    offline: self.offline.contains(&a.id),
                    relinkable,
                    manim: self.project.manim_link(a.id).is_some(),
                    has_thumb: thumb.is_some(),
                    thumb: thumb.unwrap_or_default(),
                    proxy_state,
                    proxy_note: proxy_note.into(),
                }
            })
            .collect();
        let offline = self.offline.len();
        let g = ui.global::<MediaUi>();
        g.set_summary(
            format!(
                "{} asset(s){}",
                rows.len(),
                if offline > 0 {
                    format!(", {offline} offline")
                } else {
                    String::new()
                }
            )
            .into(),
        );
        g.set_rows(ModelRc::from(Rc::new(VecModel::from(rows))));
        g.set_use_proxies(self.use_proxies);
    }

    /// Makes, cancels or deletes the proxy of asset `i`, by its current state.
    fn proxy_action(&mut self, i: i32) {
        let Some(asset) = usize::try_from(i).ok().and_then(|i| self.project.assets.get(i)) else {
            return;
        };
        let AssetSource::Media { path, info } = &asset.source else {
            return;
        };
        // Proxies are H.264, which has no alpha.
        let see_through = |f: &str| {
            ["argb", "rgba", "abgr", "bgra", "yuva", "gbrap", "ya"]
                .iter()
                .any(|a| f.starts_with(a))
        };
        if info.video.as_ref().is_some_and(|v| see_through(&v.pixel_format)) {
            return self.status(
                "Files with transparency get no proxy: it would lose the transparency",
                true,
            );
        }
        let (id, name) = (asset.id, asset.name.clone());
        match self.proxies.get(&id) {
            Some(Proxy::Making { cancel, .. }) => cancel.store(true, Ordering::Relaxed),
            Some(Proxy::Ready(p)) => {
                // Stop the preview reading it first; the worker closes the file with its next request.
                let p = p.clone();
                self.proxies.remove(&id);
                self.preview.release(p.clone());
                std::thread::spawn(move || {
                    let mut result = std::fs::remove_file(&p);
                    for _ in 0..20 {
                        if result.is_ok() {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        result = std::fs::remove_file(&p);
                    }
                    super::post(move |a| {
                        match result {
                            Ok(()) => a.status(format!("Deleted the proxy of {name}"), false),
                            Err(e) => {
                                a.status(format!("Could not delete the proxy of {name}: {e}"), true);
                                a.proxies.insert(id, Proxy::Ready(p));
                            }
                        }
                        a.refresh();
                    });
                });
            }
            _ => {
                let Some(out) = crate::proxy::dir().and_then(|d| crate::proxy::path_in(&d, path)) else {
                    self.status(format!("Cannot make a proxy of {name}: the file cannot be read"), true);
                    return;
                };
                let cancel = Arc::new(AtomicBool::new(false));
                self.proxies.insert(
                    id,
                    Proxy::Making {
                        progress: 0.0,
                        cancel: cancel.clone(),
                    },
                );
                let (path, info) = (path.clone(), info.clone());
                std::thread::spawn(move || {
                    let mut shown = 0;
                    let result = crate::proxy::make(&path, &info, &out, &cancel, |p| {
                        let pct = (p * 100.0) as i32;
                        if pct != shown {
                            shown = pct;
                            super::post(move |a| {
                                if let Some(Proxy::Making { progress, .. }) = a.proxies.get_mut(&id) {
                                    *progress = p;
                                    a.refresh();
                                }
                            });
                        }
                    });
                    let cancelled = cancel.load(Ordering::Relaxed);
                    super::post(move |a| {
                        match result {
                            Ok(()) => {
                                a.proxies.insert(id, Proxy::Ready(out));
                                a.status(format!("Proxy of {name} is ready"), false);
                            }
                            Err(_) if cancelled => {
                                a.proxies.remove(&id);
                                a.status(format!("Cancelled the proxy of {name}"), false);
                            }
                            Err(e) => {
                                a.status(format!("Proxy of {name} failed: {e}"), true);
                                a.proxies.insert(id, Proxy::Failed(e));
                            }
                        }
                        a.refresh();
                    });
                });
            }
        }
        self.refresh();
    }

    /// Copies the project with its media and LUTs into a folder, in the background.
    fn collect_files(&mut self) {
        if let Some(c) = &self.collecting {
            c.store(true, std::sync::atomic::Ordering::Relaxed);
            return;
        }
        let Some(dir) = rfd::FileDialog::new()
            .set_title("Collect the project and its files into a folder")
            .pick_folder()
        else {
            return;
        };
        self.sync_project();
        let project = self.project.clone();
        self.status(format!("Collecting {} into {}…", project.name, dir.display()), false);
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.collecting = Some(cancel.clone());
        self.show_collecting("0 %");
        std::thread::spawn(move || {
            let mut shown = 0;
            let result = project.collect(&dir, collectable, |done, total| {
                let percent = (done * 100).checked_div(total).unwrap_or(100);
                if percent != shown {
                    shown = percent;
                    super::post(move |a| a.show_collecting(&format!("{percent} %")));
                }
                !cancel.load(std::sync::atomic::Ordering::Relaxed)
            });
            super::post(move |a| {
                a.collecting = None;
                a.show_collecting("");
                a.on_collected(result);
            });
        });
    }

    /// Progress on the Collect button, which cancels while it is shown; "" = idle.
    fn show_collecting(&self, text: &str) {
        // Progress that arrives after the end must not bring the Cancel button back.
        let text = if self.collecting.is_some() { text } else { "" };
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<MediaUi>().set_collecting(text.into());
        }
    }

    fn on_collected(&self, result: Result<yarumi_project::Collected, yarumi_project::ProjectError>) {
        let a = self;
        {
            match result {
                Ok(c) => {
                    let mut missing = match c.missing.len() {
                        0 => String::new(),
                        n => format!("; {n} missing file(s) keep their old paths"),
                    };
                    if !c.skipped.is_empty() {
                        missing += &format!("; {} non-media file(s) were not copied", c.skipped.len());
                    }
                    a.status(
                        format!(
                            "Collected {} file(s), {:.1} MB, into {}{missing}",
                            c.copied,
                            c.bytes as f64 / 1e6,
                            c.project.display()
                        ),
                        !c.missing.is_empty() || !c.skipped.is_empty(),
                    );
                }
                Err(yarumi_project::ProjectError::Cancelled) => {
                    a.status("Collecting cancelled; the copies it had made were removed", false)
                }
                Err(e) => a.status(format!("Could not collect the project: {e}"), true),
            }
        }
    }

    fn relink(&mut self, i: i32) {
        let Some(asset) = usize::try_from(i).ok().and_then(|i| self.project.assets.get(i)) else {
            return;
        };
        let (id, name) = (asset.id, asset.name.clone());
        let Some(path) = rfd::FileDialog::new()
            .set_title(format!("Relink {name}"))
            .add_filter("Media", &super::MEDIA_EXTENSIONS)
            .pick_file()
        else {
            return;
        };
        // One picture stands for its sequence when a sequence is replaced.
        let rate = match &asset.source {
            AssetSource::Media { path, .. } => yarumi_media::Numbered::parse(path).map(|n| n.rate),
            _ => None,
        };
        let path = rate
            .and_then(|r| yarumi_media::Numbered::find(&path, r))
            .map_or(path, |n| n.path());
        self.status(format!("Reading {}…", path.display()), false);
        std::thread::spawn(move || {
            let info = yarumi_media::probe(&path).map_err(|e| e.to_string());
            super::post(move |a| a.on_relink(id, name, path, info));
        });
    }

    /// Looks for all missing files, by name, in one folder and the folders in it.
    fn relink_folder(&mut self) {
        self.scan_media();
        let missing = |a: &&yarumi_project::Asset| self.offline.contains(&a.id);
        let lost: Vec<_> = self.project.assets.iter().filter(missing).cloned().collect();
        if lost.is_empty() {
            return self.status("No media file is missing", false);
        }
        let Some(folder) = rfd::FileDialog::new()
            .set_title(format!("Folder to look in for {} missing file(s)", lost.len()))
            .pick_folder()
        else {
            return;
        };
        self.status(format!("Looking in {}…", folder.display()), false);
        std::thread::spawn(move || {
            let files = files_in(&folder);
            let mut found = Vec::new();
            let mut not = Vec::new();
            for a in lost {
                let AssetSource::Media { path, .. } = &a.source else {
                    continue;
                };
                match best_match(path, &files) {
                    Some(new) => found.push((
                        a.id,
                        a.name,
                        new.clone(),
                        yarumi_media::probe(new).map_err(|e| e.to_string()),
                    )),
                    None => not.push(a.name),
                }
            }
            super::post(move |app| {
                let mut linked = 0;
                for (id, name, path, info) in found {
                    match info.and_then(|info| app.project.relink(id, path, info)) {
                        Ok(()) => {
                            app.thumbs.remove(&id);
                            linked += 1;
                        }
                        Err(e) => not.push(format!("{name} ({e})")),
                    }
                }
                if linked > 0 {
                    app.assets_dirty = true;
                    app.scan_media();
                    app.sync_audio();
                }
                let rest = if not.is_empty() {
                    String::new()
                } else {
                    format!("; still missing: {}", not.join(", "))
                };
                app.status(format!("Relinked {linked} file(s){rest}"), !not.is_empty());
                app.refresh();
            });
        });
    }

    /// The asset is found by its id, so a project opened meanwhile is left alone.
    fn on_relink(
        &mut self,
        id: yarumi_core::AssetId,
        name: String,
        path: std::path::PathBuf,
        info: Result<yarumi_media::MediaInfo, String>,
    ) {
        let result = info.and_then(|info| self.project.relink(id, path.clone(), info));
        match result {
            Ok(()) => {
                self.assets_dirty = true;
                self.thumbs.remove(&id);
                self.scan_media();
                self.sync_audio();
                self.status(format!("Relinked {name} to {}", path.display()), false);
            }
            Err(e) => self.status(format!("Could not relink {name}: {e}"), true),
        }
        self.refresh();
    }
}

fn files_in(folder: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(dir) = folders.pop() {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            // Links are not followed: they can lead round in circles.
            match e.file_type() {
                Ok(t) if t.is_dir() => folders.push(e.path()),
                Ok(t) if t.is_file() => files.push(e.path()),
                _ => {}
            }
        }
    }
    files
}

/// The file with the name of `lost`; of several, the one whose folders are named most alike.
fn best_match<'a>(lost: &std::path::Path, files: &'a [std::path::PathBuf]) -> Option<&'a std::path::PathBuf> {
    let names = |p: &std::path::Path| -> Vec<String> {
        // Projects can come from another system, where the other slash is used.
        let text = p.to_string_lossy().to_lowercase().replace('\\', "/");
        text.rsplit('/').map(String::from).collect()
    };
    let want = names(lost);
    let alike = |p: &std::path::Path| names(p).iter().zip(&want).take_while(|(a, b)| a == b).count();
    files.iter().filter(|p| alike(p) > 0).max_by_key(|p| alike(p))
}

#[cfg(test)]
#[test]
fn missing_files_are_found_by_name_and_folder() {
    let files = ["/new/b/take.mp4", "/new/a/take.mp4", "/new/a/other.mp4"].map(std::path::PathBuf::from);
    let find = |p: &str| best_match(std::path::Path::new(p), &files);
    assert_eq!(find("D:\\old\\a\\Take.mp4"), Some(&files[1]));
    assert_eq!(find("/old/c/other.mp4"), Some(&files[2]));
    assert_eq!(find("/old/take.mov"), None);
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<MediaUi>();
    let a = app.clone();
    g.on_relink(move |i| a.borrow_mut().relink(i));
    let a = app.clone();
    g.on_import_sequence(move || super::import_sequence(&a));
    let a = app.clone();
    g.on_collect(move || a.borrow_mut().collect_files());
    let a = app.clone();
    g.on_edit_manim(move |i| {
        let mut a = a.borrow_mut();
        if let Some(id) = usize::try_from(i)
            .ok()
            .and_then(|i| a.project.assets.get(i))
            .map(|a| a.id)
        {
            a.edit_manim(id);
        }
    });
    let a = app.clone();
    g.on_proxy(move |i| a.borrow_mut().proxy_action(i));
    let a = app.clone();
    g.on_set_use_proxies(move |on| {
        let mut a = a.borrow_mut();
        a.use_proxies = on;
        a.status(
            if on {
                "The preview reads proxies where they are ready"
            } else {
                "The preview reads the original files"
            },
            false,
        );
        a.refresh();
    });
    let a = app.clone();
    g.on_relink_folder(move || a.borrow_mut().relink_folder());
    let a = app.clone();
    g.on_rescan(move || {
        let mut a = a.borrow_mut();
        a.scan_media();
        if a.offline.is_empty() {
            a.status("All media files are where the project expects them", false);
        }
        a.refresh();
    });
}
