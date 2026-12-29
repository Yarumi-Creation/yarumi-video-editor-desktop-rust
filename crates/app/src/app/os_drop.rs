//! Files dragged in from the system's file manager. winit says which files are over the window and when they are let go,
//! one at a time and without a place, so the pointer is asked for its place while they are there.

use super::drag::{Hover, Piece};
use super::{App, MEDIA_EXTENSIONS, post};
use slint::ComponentHandle;
use slint::winit_030::{
    EventResult, WinitWindowAccessor,
    winit::event::{ElementState, MouseButton, WindowEvent},
};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};
use yarumi_core::AssetId;
use yarumi_project::{Asset, AssetSource, EXTENSION};
use yarumi_ui::{DropUi, MainWindow, PreviewUi};

#[derive(Default)]
pub struct State {
    /// Files over the window, and those let go.
    over: Vec<PathBuf>,
    dropped: Vec<PathBuf>,
    /// When the last of them came: the end of the list is not announced.
    last: Option<Instant>,
    /// Where they are, in the window, and whether Ctrl is held.
    at: Option<(f64, f64, bool)>,
    /// The files as assets, once read; `reading` tells the answers of this drag from those of an earlier one.
    pieces: Vec<Piece>,
    asked: bool,
    reading: u64,
    /// Let go on the timeline before they had been read.
    waiting: Option<(f64, f64, bool)>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    /// With the point on the lanes.
    Lanes(f64, f64),
    Source,
    Converter,
    Bin,
}

/// Longest wait between two files of one drop.
const TOGETHER: Duration = Duration::from_millis(60);
/// Files taken from folders at once.
const MOST: usize = 5000;

/// The files themselves and, for folders, the media in them at any depth, in order of name.
fn files_in(paths: &[PathBuf]) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            // Links are not followed: one could lead back up.
            let Ok(kind) = e.file_type() else { continue };
            if out.len() >= MOST {
                return;
            }
            let path = e.path();
            if kind.is_dir() {
                walk(&path, out);
            } else if kind.is_file() {
                let ext = path.extension().map(|x| x.to_string_lossy().to_lowercase());
                if ext.is_some_and(|x| MEDIA_EXTENSIONS.contains(&x.as_str())) {
                    out.push(path);
                }
            }
        }
    }
    let mut out = Vec::new();
    for p in paths {
        if p.is_dir() {
            walk(p, &mut out);
        } else {
            out.push(p.clone());
        }
    }
    out
}

fn has_extension(p: &Path, of: &[&str]) -> bool {
    p.extension()
        .is_some_and(|e| of.iter().any(|o| e.eq_ignore_ascii_case(o)))
}

impl App {
    fn on_file_event(&mut self, event: &WindowEvent) {
        match event {
            WindowEvent::HoveredFile(p) => {
                if self.files.over.is_empty() {
                    self.files.at = None;
                    self.files.pieces.clear();
                    self.files.asked = false;
                    self.files.waiting = None;
                    self.files.reading += 1;
                }
                self.files.over.push(p.clone());
            }
            WindowEvent::HoveredFileCancelled => {
                self.files.over.clear();
                self.files.at = None;
                self.drop_note("");
                self.hover_end();
            }
            WindowEvent::DroppedFile(p) => {
                self.files.dropped.push(p.clone());
                self.files.last = Some(Instant::now());
            }
            _ => {}
        }
    }

    fn drop_note(&self, text: &str) {
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<DropUi>().set_note(text.into());
        }
    }

    fn place_of(&self, x: f64, y: f64) -> Place {
        let Some(ui) = self.ui.upgrade() else { return Place::Bin };
        let g = ui.global::<DropUi>();
        let inside = |x0: f32, y0: f32, w: f32, h: f32| {
            let (x, y) = (x - x0 as f64, y - y0 as f64);
            (x >= 0.0 && y >= 0.0 && x < w as f64 && y < h as f64).then_some((x, y))
        };
        match ui.get_workspace() {
            2 => {
                let lanes = inside(g.get_lanes_x(), g.get_lanes_y(), g.get_lanes_w(), g.get_lanes_h());
                let source = inside(g.get_source_x(), g.get_source_y(), g.get_source_w(), g.get_source_h());
                match (lanes, source) {
                    (Some((x, y)), _) => Place::Lanes(x, y),
                    (_, Some(_)) => Place::Source,
                    _ => Place::Bin,
                }
            }
            10 => Place::Converter,
            _ => Place::Bin,
        }
    }

    /// Reads the files in the background, so that the timeline can show how long they are.
    fn read_files(&mut self) {
        self.files.asked = true;
        let (paths, drag) = (self.files.over.clone(), self.files.reading);
        let known: Vec<Asset> = self.project.assets.clone();
        std::thread::spawn(move || {
            let read = |p: PathBuf| {
                let same = |a: &&Asset| matches!(&a.source, AssetSource::Media { path, .. } if *path == p);
                if let Some(a) = known.iter().find(same) {
                    return Some(Piece::whole(a.clone()));
                }
                let info = yarumi_media::probe(&p)
                    .inspect_err(|e| tracing::warn!("{}: {e}", p.display()))
                    .ok()?;
                let name = p.file_name()?.to_string_lossy().into_owned();
                Some(Piece::whole(Asset {
                    id: AssetId::new(),
                    name,
                    source: AssetSource::Media { path: p, info },
                }))
            };
            let mut pieces: Vec<Piece> = files_in(&paths).into_iter().filter_map(read).collect();
            // A file that came twice, by itself and in its folder, is one.
            let mut seen = Vec::new();
            pieces.retain(|p| {
                let new = !seen.contains(&p.asset.source);
                seen.push(p.asset.source.clone());
                new
            });
            post(move |a| {
                if a.files.reading == drag {
                    a.files.pieces = pieces;
                    if a.files.pieces.is_empty() {
                        a.status("None of the files can be placed on the timeline", true);
                    }
                    match a.files.waiting.take() {
                        Some((x, y, insert)) => a.place_files(x, y, insert),
                        None => a.files.at = None, // shown with the next tick
                    }
                }
            });
        });
    }

    fn place_files(&mut self, x: f64, y: f64, insert: bool) {
        let pieces = std::mem::take(&mut self.files.pieces);
        let before = self.project.assets.len();
        let known: Vec<AssetId> = self.project.assets.iter().map(|a| a.id).collect();
        let new = pieces.iter().filter(|p| !known.contains(&p.asset.id));
        self.project.assets.extend(new.map(|p| p.asset.clone()));
        if self.project.assets.len() > before {
            self.assets_dirty = true;
            self.scan_media();
        }
        if !pieces.is_empty() {
            self.drop_pieces(Hover {
                pieces,
                at: (x, y),
                insert,
            });
        }
    }

    pub(super) fn files_tick(&mut self) {
        if self.files.over.is_empty() && self.files.dropped.is_empty() {
            return;
        }
        let Some(ui) = self.ui.upgrade() else { return };
        if self.files.last.is_some_and(|t| t.elapsed() > TOGETHER) {
            let at = pointer(&ui).or(self.files.at);
            let paths = std::mem::take(&mut self.files.dropped);
            self.files.over.clear();
            self.files.last = None;
            self.files.at = None;
            self.drop_note("");
            return self.files_dropped(paths, at);
        }
        if !self.files.dropped.is_empty() {
            return;
        }
        let Some(at) = pointer(&ui) else {
            return self.drop_note("Drop to import");
        };
        if self.files.at == Some(at) {
            return;
        }
        self.files.at = Some(at);
        let projects = self.files.over.iter().any(|p| has_extension(p, &[EXTENSION]));
        match self.place_of(at.0, at.1) {
            _ if projects => self.drop_note("Drop to open the project"),
            Place::Lanes(x, y) => {
                self.drop_note("");
                if !self.files.asked {
                    self.read_files();
                }
                let pieces = self.files.pieces.clone();
                self.hint_at = (x, y);
                if pieces.is_empty() {
                    self.show_hint("reading the files…", false);
                } else {
                    self.hover(Hover {
                        pieces,
                        at: (x, y),
                        insert: at.2,
                    });
                }
                return;
            }
            Place::Source => self.drop_note("Drop to open in the source monitor"),
            Place::Converter => self.drop_note("Drop to convert"),
            Place::Bin => self.drop_note("Drop to import into the project"),
        }
        self.show_hint("", false);
        self.hover_end();
    }

    fn files_dropped(&mut self, paths: Vec<PathBuf>, at: Option<(f64, f64, bool)>) {
        let place = at.map_or(Place::Bin, |(x, y, _)| self.place_of(x, y));
        let media = |p: &PathBuf| {
            p.is_dir() || has_extension(p, &MEDIA_EXTENSIONS) && !has_extension(p, &["srt", "vtt", "ass", "ssa"])
        };
        match place {
            Place::Lanes(x, y) if paths.iter().all(media) => {
                let insert = at.is_some_and(|a| a.2);
                self.hovering = None;
                if self.files.pieces.is_empty() {
                    self.files.waiting = Some((x, y, insert));
                    if !self.files.asked {
                        self.files.over = paths;
                        self.read_files();
                        self.files.over.clear();
                    }
                } else {
                    self.place_files(x, y, insert);
                }
            }
            Place::Converter => {
                self.choose_inputs(files_in(&paths));
            }
            _ => {
                self.hover_end();
                let show = place == Place::Source;
                // Folders on slow drives take a while.
                std::thread::spawn(move || {
                    let files = files_in(&paths);
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(app) = super::APP.with(|a| a.borrow().clone()) else {
                            return;
                        };
                        if files.is_empty() {
                            return app.borrow().status("There are no media files in that folder", true);
                        }
                        if show {
                            app.borrow_mut().source.show_next = files.first().cloned();
                        }
                        super::open_files(&app, files);
                    });
                });
            }
        }
    }
}

/// The pointer in the window, in logical pixels, and whether Ctrl is held; `None` where the system does not say.
fn pointer(ui: &MainWindow) -> Option<(f64, f64, bool)> {
    let (x, y, ctrl) = native::pointer()?;
    ui.window()
        .with_winit_window(|w| {
            let at = w.inner_position().ok()?;
            let scale = w.scale_factor();
            Some(((x - at.x) as f64 / scale, (y - at.y) as f64 / scale, ctrl))
        })
        .flatten()
}

#[cfg(windows)]
mod native {
    #![allow(unsafe_code)]
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    /// Place on the screens in pixels.
    pub fn pointer() -> Option<(i32, i32, bool)> {
        let mut p = POINT { x: 0, y: 0 };
        // SAFETY: `p` is a valid POINT to write to; GetAsyncKeyState has no preconditions.
        let (ok, ctrl) = unsafe { (GetCursorPos(&mut p), GetAsyncKeyState(VK_CONTROL as i32)) };
        (ok != 0).then_some((p.x, p.y, ctrl < 0))
    }
}

#[cfg(target_os = "linux")]
mod native {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, KeyButMask};

    thread_local! {
        static X: Option<(x11rb::rust_connection::RustConnection, usize)> = x11rb::connect(None).ok();
    }

    pub fn pointer() -> Option<(i32, i32, bool)> {
        X.with(|x| {
            let (c, screen) = x.as_ref()?;
            let root = c.setup().roots.get(*screen)?.root;
            let p = c.query_pointer(root).ok()?.reply().ok()?;
            Some((p.root_x.into(), p.root_y.into(), p.mask.contains(KeyButMask::CONTROL)))
        })
    }
}

/// On macOS files go to the bin wherever they are dropped.
#[cfg(not(any(windows, target_os = "linux")))]
mod native {
    pub fn pointer() -> Option<(i32, i32, bool)> {
        None
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<RefCell<App>>) {
    let a = app.clone();
    let weak = ui.as_weak();
    ui.window().on_winit_window_event(move |_, event| {
        // Told before Slint sees the press: the monitor's picture is covered by areas that would take it.
        if let WindowEvent::MouseInput {
            state: ElementState::Pressed,
            button,
            ..
        } = event
            && let Some(ui) = weak.upgrade()
        {
            ui.global::<PreviewUi>().set_panning(*button == MouseButton::Middle);
        }
        if matches!(
            event,
            WindowEvent::HoveredFile(_) | WindowEvent::HoveredFileCancelled | WindowEvent::DroppedFile(_)
        ) && let Ok(mut a) = a.try_borrow_mut()
        {
            a.on_file_event(event);
        }
        EventResult::Propagate
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_give_their_media_in_order_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("yarumi-drop-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("b/deep")).unwrap();
        for f in ["c.MP4", "a.wav", "notes.txt", "b/deep/x.png"] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        let single = dir.join("notes.txt");
        let got = files_in(&[single.clone(), dir.clone()]);
        // A file dropped by itself is always tried, so that the user hears why it cannot be used.
        assert_eq!(
            got,
            [single, dir.join("a.wav"), dir.join("b/deep/x.png"), dir.join("c.MP4")]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
