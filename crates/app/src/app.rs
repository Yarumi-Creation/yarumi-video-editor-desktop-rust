//! Application state and UI wiring. All edits go through `yarumi_timeline::Editor` commands.

use crate::preview::{Done, Preview};
use crate::theme::{self, ACCENTS, Settings, THEMES};
use crate::transport::Transport;
use crate::view::{self, View};
use slint::platform::Key;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use yarumi_core::{AssetId, ClipId, format_timecode};
use yarumi_project::{Asset, AssetSource, EXTENSION, Project};
use yarumi_timeline::{Clip, Edge, EditCommand, EditError, Editor, PlaceMode, Prop, Sequence, TrackKind, snap};
use yarumi_ui::{AssetRow, Choice, ClipView, ColorUi, InfoRow, KeyMark, MainWindow, Tick, TrackRow};

mod clipboard;
mod color;
mod drag;
mod effects;
mod export;
mod formula;
mod graph;
mod hearing;
mod keymap;
mod layout;
mod manim_studio;
mod mask_tool;
mod media;
mod menu;
mod mixer;
mod motion;
mod multicam;
mod nodes;
mod params;
mod particles;
mod puppet;
pub mod quality;
mod rig;
mod scene;
mod sequences;
mod shader;
mod subtitles;
mod template;
mod time_fx;
mod track;
mod update;
mod vfx;
mod web;

const WORKSPACES: [(&str, Option<&str>); 13] = [
    ("Home", None),
    ("Media", None),
    ("Editing", None),
    ("Effects", None),
    ("Color", None),
    ("Audio", None),
    ("Motion Graphics", None),
    ("Manim Studio", None),
    ("Subtitles", None),
    ("Export", None),
    ("File Converter", None),
    ("VFX Studio", None),
    ("Settings", None),
];

const MATTE_COLORS: [(&str, [u8; 3]); 6] = [
    ("Violet", [124, 77, 230]),
    ("Teal", [32, 150, 140]),
    ("Amber", [224, 150, 40]),
    ("Crimson", [200, 45, 70]),
    ("Slate", [80, 90, 110]),
    ("White", [235, 235, 235]),
];

/// Pixel distance within which edges snap.
const SNAP_PX: f64 = 8.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Select,
    TrackFwd,
    TrackBack,
    Ripple,
    Rolling,
    Rate,
    Razor,
    Slip,
    Slide,
    Hand,
    Zoom,
    Text,
    Pen,
    Range,
    Unavailable,
}

impl Tool {
    fn from_id(id: i32) -> Tool {
        match id {
            0 => Tool::Select,
            1 => Tool::TrackFwd,
            2 => Tool::TrackBack,
            3 => Tool::Ripple,
            4 => Tool::Rolling,
            5 => Tool::Rate,
            6 => Tool::Razor,
            7 => Tool::Slip,
            8 => Tool::Slide,
            10 => Tool::Hand,
            11 => Tool::Zoom,
            12 => Tool::Text,
            9 => Tool::Pen,
            14 => Tool::Range,
            // The mask tool edits on the monitor and selects like the selection tool on the timeline.
            13 => Tool::Select,
            _ => Tool::Unavailable,
        }
    }
}

struct RowGeom {
    track: usize,
    y: f64,
    h: f64,
}

struct Models {
    tracks: Rc<VecModel<TrackRow>>,
    clips: Rc<VecModel<ClipView>>,
    ticks: Rc<VecModel<Tick>>,
    markers: Rc<VecModel<f32>>,
    keymarks: Rc<VecModel<KeyMark>>,
    assets: Rc<VecModel<AssetRow>>,
    inspector: Rc<VecModel<InfoRow>>,
}

/// Updates rows in place when the length is unchanged so live repeater items (and their pointer
/// grabs) survive a refresh; otherwise replaces the contents.
fn sync<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    if model.row_count() == rows.len() {
        for (i, r) in rows.into_iter().enumerate() {
            if model.row_data(i).as_ref() != Some(&r) {
                model.set_row_data(i, r);
            }
        }
    } else {
        model.set_vec(rows);
    }
}

pub struct App {
    ui: slint::Weak<MainWindow>,
    m: Models,
    project: Project,
    editor: Editor,
    path: Option<PathBuf>,
    saved_rev: u64,
    /// Editors of the sequences not being edited, with the revision each had when last saved.
    parked: HashMap<yarumi_core::SequenceId, (Editor, u64)>,
    /// Playhead, zoom and scroll of each sequence while another one is shown (this session only).
    positions: HashMap<yarumi_core::SequenceId, (i64, f64, f64, f64)>,
    assets_dirty: bool,
    playhead: i64,
    selection: HashSet<ClipId>,
    view: View,
    snapping: bool,
    /// Where the timeline menu was opened, until something is picked.
    menu: Option<menu::At>,
    visible: Vec<ClipId>,
    rows: Vec<RowGeom>,
    transport: Transport,
    settings: Settings,
    /// Installed filter plugins and the manifests that were refused.
    plugins: (Vec<crate::plugins::Plugin>, Vec<String>),
    preview: Preview,
    /// Second renderer (own decoders) for the multicam angle grid, so it never delays the program picture.
    angles: Preview,
    /// The node selected in the node editor, and the one whose picture the viewer shows instead of the output.
    node: Option<u32>,
    viewed_node: Option<u32>,
    /// The program monitor shows every multicam angle.
    angle_view: bool,
    audio: yarumi_audio::AudioEngine,
    /// The audio engine is playing and is the master clock.
    audio_clock: bool,
    dropped_frames: u64,
    auto_level: quality::AutoLevel,
    thumbs: HashMap<AssetId, slint::Image>,
    /// Counts opened projects, so work started for an earlier one is not applied to this one.
    loaded: u64,
    /// Set while files are being collected; storing `true` cancels.
    collecting: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    offline: HashSet<AssetId>,
    export: export::ExportState,
    /// Displayed master meter levels (dBFS) with decay.
    meter: [f32; 2],
    /// Displayed per-track meter levels (dBFS) with decay.
    track_meter: std::collections::HashMap<yarumi_core::TrackId, f32>,
    manim: manim_studio::ManimState,
    /// Installed font families, once read in the background.
    motion_fonts: Option<Vec<String>>,
    mask_drag: Option<mask_tool::Drag>,
    hearing: Option<hearing::Hearing>,
    puppet: puppet::State,
    /// A running transcription: its cancel flag and progress in percent.
    transcribing: Option<(std::sync::Arc<std::sync::atomic::AtomicBool>, i32)>,
    /// Parameter shown in the Inspector's keyframe graph.
    graph: Option<yarumi_timeline::Prop>,
    /// Parameter whose formula is shown, with a text that could not be applied and its clip.
    formula: Option<(yarumi_timeline::Prop, Option<(ClipId, String)>)>,
    shader: shader::Draft,
    track: track::State,
    scene: scene::State,
    /// The user's own templates: name and project file.
    templates: Vec<(String, PathBuf)>,
    /// Pen tool: the key pressed on (clip, property, sequence frame), moved or removed on release.
    pen_grab: Option<(ClipId, Prop, i64)>,
    /// Curve editor drag in progress: the live points of the edited curve and the grabbed index.
    curve_drag: Option<(Vec<[f32; 2]>, usize)>,
    /// Workspace shown at the last tick; a change refreshes the time-dependent views (scopes, cue list).
    shown_workspace: i32,
    autosave: crate::autosave::Autosave,
    compositor_desc: String,
    /// Copied clips with the index of the track each came from, and those tracks' kinds.
    clipboard: Vec<(usize, Clip)>,
    clipboard_kinds: HashMap<usize, TrackKind>,
    /// Preview proxies by asset (see `crate::proxy`).
    proxies: HashMap<AssetId, media::Proxy>,
    /// The preview reads ready proxies in place of the original files.
    use_proxies: bool,
    /// Tells a downloaded update to go ahead; dropping it cancels the update.
    updater: Option<std::process::ChildStdin>,
    web: web::State,
}

thread_local! {
    static APP: RefCell<Option<Rc<RefCell<App>>>> = const { RefCell::new(None) };
}

/// Makes the app reachable from closures that worker threads post to the event loop.
pub fn install(app: &Rc<RefCell<App>>) {
    APP.with(|a| *a.borrow_mut() = Some(app.clone()));
}

/// Runs `f` on the UI thread with the app; retries later if the app is busy.
fn post(f: impl FnOnce(&mut App) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || run_posted(f));
}

fn run_posted(f: impl FnOnce(&mut App) + Send + 'static) {
    let app = APP.with(|a| a.borrow().clone());
    let Some(app) = app else { return };
    match app.try_borrow_mut() {
        Ok(mut a) => f(&mut a),
        Err(_) => post(f),
    }
}

const STILLS: [&str; 10] = ["png", "jpg", "jpeg", "exr", "dpx", "tif", "tiff", "tga", "bmp", "webp"];
const MEDIA_EXTENSIONS: [&str; 35] = [
    "mp4", "mov", "mkv", "webm", "avi", "m4v", "mxf", "ts", "mts", "m2ts", "flv", "wmv", "mpg", "mpeg", "wav", "mp3",
    "flac", "aac", "m4a", "ogg", "opus", "png", "jpg", "jpeg", "exr", "dpx", "tif", "tiff", "tga", "bmp", "webp",
    "srt", "vtt", "ass", "ssa",
];

impl App {
    pub fn new(ui: &MainWindow) -> Self {
        let m = Models {
            tracks: Rc::new(VecModel::default()),
            clips: Rc::new(VecModel::default()),
            ticks: Rc::new(VecModel::default()),
            markers: Rc::new(VecModel::default()),
            keymarks: Rc::new(VecModel::default()),
            assets: Rc::new(VecModel::default()),
            inspector: Rc::new(VecModel::default()),
        };
        ui.set_tracks(ModelRc::from(m.tracks.clone()));
        ui.set_clips(ModelRc::from(m.clips.clone()));
        ui.set_ticks(ModelRc::from(m.ticks.clone()));
        ui.set_markers(ModelRc::from(m.markers.clone()));
        ui.set_keymarks(ModelRc::from(m.keymarks.clone()));
        ui.set_assets(ModelRc::from(m.assets.clone()));
        ui.set_inspector(ModelRc::from(m.inspector.clone()));

        let strings = |f: fn(&(&str, Option<&str>)) -> SharedString| {
            ModelRc::new(VecModel::from(WORKSPACES.iter().map(f).collect::<Vec<_>>()))
        };
        ui.set_workspaces(strings(|w| w.0.into()));
        ui.set_workspace_detail(strings(|w| w.1.unwrap_or_default().into()));
        ui.set_workspace_ready(ModelRc::new(VecModel::from(
            WORKSPACES.iter().map(|w| w.1.is_none()).collect::<Vec<_>>(),
        )));

        let settings = Settings::load();
        ui.set_themes(ModelRc::new(VecModel::from(
            THEMES
                .iter()
                .map(|t| Choice {
                    name: t.name.into(),
                    swatch: theme::rgb(if t.name == "Light" {
                        0xf3f1f6
                    } else if t.name == "Dark" {
                        0x18161e
                    } else {
                        0x000000
                    }),
                })
                .collect::<Vec<_>>(),
        )));
        ui.set_accents(ModelRc::new(VecModel::from(
            ACCENTS
                .iter()
                .map(|(n, c)| Choice {
                    name: (*n).into(),
                    swatch: theme::rgb(*c),
                })
                .collect::<Vec<_>>(),
        )));
        theme::apply(ui, settings.theme, settings.accent);
        ui.set_theme_index(settings.theme as i32);
        ui.set_accent_index(settings.accent as i32);

        let backend = yarumi_media::backend_version();
        ui.set_media_import_available(true);
        ui.set_media_status(format!("FFmpeg: {backend}").into());
        ui.set_gpu_status("GPU: detecting…".into());
        ui.set_system_info(ModelRc::new(VecModel::from(vec![
            InfoRow {
                key: "Version".into(),
                value: env!("CARGO_PKG_VERSION").into(),
            },
            InfoRow {
                key: "GPU".into(),
                value: "detecting…".into(),
            },
            InfoRow {
                key: "Media backend".into(),
                value: format!("FFmpeg ({backend}) — checking hardware decoding…").into(),
            },
            InfoRow {
                key: "Preview".into(),
                value: "starting…".into(),
            },
            InfoRow {
                key: "Audio".into(),
                value: "Not implemented yet".into(),
            },
        ])));
        spawn_gpu_probe(ui.as_weak());
        // Opening the hardware device takes a moment; report it when known.
        std::thread::spawn(move || {
            let hw = yarumi_media::hardware_decoding();
            post(move |a| {
                let Some(ui) = a.ui.upgrade() else { return };
                let info = ui.get_system_info();
                if info.row_count() > 2 {
                    let value = match hw {
                        Ok(api) => format!(
                            "FFmpeg ({}) — hardware decoding through {api} where the codec supports it, software otherwise; the program monitor shows which one decoded the frame",
                            yarumi_media::backend_version()
                        ),
                        Err(why) => format!(
                            "FFmpeg ({}) — software decoding: {why}",
                            yarumi_media::backend_version()
                        ),
                    };
                    info.set_row_data(
                        2,
                        InfoRow {
                            key: "Media backend".into(),
                            value: value.into(),
                        },
                    );
                }
            });
        });
        export::spawn_probe();

        let audio = yarumi_audio::AudioEngine::start();
        let audio_info = match audio.device() {
            Ok(d) => format!(
                "{} · {} Hz · {} ch · {} — master playback clock",
                d.name, d.sample_rate, d.channels, d.format
            ),
            Err(e) => format!("No output device ({e}); playback uses the system clock without sound"),
        };
        if let Some(row) = ui.get_system_info().row_count().checked_sub(1) {
            ui.get_system_info().set_row_data(
                row,
                InfoRow {
                    key: "Audio".into(),
                    value: audio_info.into(),
                },
            );
        }
        let project = Project::new("Untitled");
        let editor = Editor::new(project.sequences[project.active_sequence].clone());
        let mut app = App {
            ui: ui.as_weak(),
            m,
            project,
            editor,
            path: None,
            saved_rev: 0,
            parked: HashMap::new(),
            positions: HashMap::new(),
            menu: None,
            assets_dirty: false,
            playhead: 0,
            selection: HashSet::new(),
            view: View::default(),
            snapping: true,
            visible: Vec::new(),
            rows: Vec::new(),
            transport: Transport::default(),
            settings,
            plugins: crate::plugins::load(),
            preview: Preview::spawn(|done| post(move |a| a.on_preview(done))),
            angles: Preview::spawn(|done| post(move |a| a.on_angles(done))),
            node: None,
            viewed_node: None,
            angle_view: false,
            audio,
            audio_clock: false,
            dropped_frames: 0,
            auto_level: quality::AutoLevel::default(),
            thumbs: HashMap::new(),
            loaded: 0,
            collecting: None,
            offline: HashSet::new(),
            clipboard: Vec::new(),
            clipboard_kinds: HashMap::new(),
            proxies: HashMap::new(),
            use_proxies: true,
            updater: None,
            web: web::State::default(),
            export: export::ExportState::default(),
            meter: [-60.0; 2],
            track_meter: Default::default(),
            manim: Default::default(),
            motion_fonts: None,
            mask_drag: None,
            transcribing: None,
            hearing: None,
            puppet: Default::default(),
            graph: None,
            formula: None,
            shader: shader::Draft::default(),
            track: track::State::new(),
            scene: scene::State::default(),
            templates: template::load(),
            pen_grab: None,
            curve_drag: None,
            shown_workspace: -1,
            autosave: crate::autosave::Autosave::start(),
            compositor_desc: String::new(),
        };
        app.status("Ready", false);
        app.refresh();
        app
    }

    fn seq(&self) -> &Sequence {
        self.editor.sequence()
    }

    fn dirty(&self) -> bool {
        self.assets_dirty || self.editor.revision() != self.saved_rev || self.parked_dirty()
    }

    fn status(&self, text: impl Into<SharedString>, error: bool) {
        if let Some(ui) = self.ui.upgrade() {
            let text = text.into();
            if error {
                tracing::warn!("{text}");
            }
            ui.set_status(text);
            ui.set_status_error(error);
        }
    }

    fn exec(&mut self, cmd: EditCommand) -> bool {
        let label = cmd.label();
        match self.editor.execute(cmd) {
            Ok(()) => {
                self.status(label, false);
                // Drop selection entries that no longer exist.
                let seq = self.editor.sequence();
                self.selection.retain(|id| seq.find_clip(*id).is_some());
                self.sequence_changed();
                true
            }
            Err(EditError::NoOp) => false,
            Err(e) => {
                self.status(format!("{label}: {e}"), true);
                false
            }
        }
    }

    // ---------------------------------------------------------------- refresh

    fn refresh(&mut self) {
        let Some(ui) = self.ui.upgrade() else { return };
        self.sync_shader();
        let seq = self.editor.sequence();
        let rate = seq.rate;

        // Track rows: video top-down (highest first), then audio.
        let mut order: Vec<usize> = (0..seq.tracks.len())
            .filter(|&i| seq.tracks[i].kind == TrackKind::Video)
            .rev()
            .collect();
        order.extend((0..seq.tracks.len()).filter(|&i| seq.tracks[i].kind == TrackKind::Audio));
        let content_h: f64 = order.iter().map(|&i| seq.tracks[i].height as f64).sum::<f64>() + 4.0;
        // Keep 28 px free at the bottom for the add-track buttons.
        let max_scroll = (content_h + 28.0 - self.view.lane_h).max(0.0);
        self.view.scroll_y = self.view.scroll_y.clamp(0.0, max_scroll);
        let mut y = -self.view.scroll_y;
        self.rows.clear();
        let mut rows = Vec::with_capacity(order.len());
        for (gap_after_video, &ti) in order.iter().enumerate().map(|(n, ti)| {
            (
                n > 0 && seq.tracks[*ti].kind == TrackKind::Audio && seq.tracks[order[n - 1]].kind == TrackKind::Video,
                ti,
            )
        }) {
            if gap_after_video {
                y += 4.0; // divider between video and audio sections
            }
            let t = &seq.tracks[ti];
            let h = t.height as f64;
            self.rows.push(RowGeom { track: ti, y, h });
            rows.push(TrackRow {
                name: t.name.as_str().into(),
                video: t.kind == TrackKind::Video,
                locked: t.locked,
                hidden: t.hidden,
                muted: t.muted,
                solo: t.solo,
                targeted: t.targeted,
                y: y as f32,
                h: h as f32,
            });
            y += h;
        }
        sync(&self.m.tracks, rows);

        // Visible clips only (virtualized).
        let (from, to) = self.view.visible_frames();
        self.visible.clear();
        let mut clips = Vec::new();
        let mut keymarks = Vec::new();
        for (ri, row) in self.rows.iter().enumerate() {
            if row.y + row.h < 0.0 || row.y > self.view.lane_h {
                continue;
            }
            let t = &seq.tracks[row.track];
            for c in t.clips_in_range(from, to) {
                let x0 = self.view.x_of(c.start).max(-4.0);
                let x1 = self.view.x_of(c.end()).min(self.view.lane_w + 4.0);
                let i = t.clips.iter().position(|o| o.id == c.id).unwrap_or(0);
                let fade_in = t
                    .dissolve(i)
                    .map_or(0.0, |(s, len)| (self.view.x_of(s + len).min(x1) - x0).max(0.0));
                let fade_out = t
                    .dissolve(i + 1)
                    .map_or(0.0, |(s, _)| (x1 - self.view.x_of(s).max(x0)).max(0.0));
                let swatch = match self.project.asset(c.asset).map(|a| &a.source) {
                    Some(AssetSource::ColorMatte { rgba }) => slint::Color::from_rgb_u8(rgba[0], rgba[1], rgba[2]),
                    Some(AssetSource::Media { .. }) if !self.offline.contains(&c.asset) => {
                        slint::Color::from_argb_u8(0, 0, 0, 0)
                    }
                    Some(AssetSource::Title {}) => slint::Color::from_rgb_u8(235, 235, 235),
                    Some(AssetSource::Adjustment {}) => slint::Color::from_rgb_u8(0x3A, 0x5A, 0x8C),
                    Some(AssetSource::Particles {}) => {
                        slint::Color::from_rgb_u8(c.particles.start[0], c.particles.start[1], c.particles.start[2])
                    }
                    Some(AssetSource::Pattern {}) => {
                        slint::Color::from_rgb_u8(c.pattern.from[0], c.pattern.from[1], c.pattern.from[2])
                    }
                    Some(AssetSource::Null {} | AssetSource::Camera {} | AssetSource::Light {}) => {
                        slint::Color::from_rgb_u8(60, 60, 70)
                    }
                    Some(AssetSource::Sequence { id }) if self.project.sequence(*id).is_some() => {
                        slint::Color::from_rgb_u8(0x5B, 0x3D, 0xB8)
                    }
                    _ => slint::Color::from_rgb_u8(229, 72, 77), // missing / offline
                };
                let mut keys: Vec<i64> = c
                    .params
                    .all()
                    .flat_map(|p| p.keys.iter().map(|k| c.start + k.frame - c.source_in))
                    .filter(|f| c.contains(*f))
                    .collect();
                keys.sort_unstable();
                keys.dedup();
                keymarks.extend(keys.into_iter().map(|f| KeyMark {
                    x: self.view.x_of(f) as f32,
                    y: (row.y + row.h - 6.0) as f32,
                }));
                self.visible.push(c.id);
                let label: slint::SharedString = match (c.speed == 1.0, c.reversed) {
                    (true, false) => c.name.as_str().into(),
                    (true, true) => format!("{} (reversed)", c.name).into(),
                    (false, r) => format!(
                        "{} ({:.0} %{})",
                        c.name,
                        c.speed * 100.0,
                        if r { ", reversed" } else { "" }
                    )
                    .into(),
                };
                let spoken = format!(
                    "{}: {label}, {} to {}{}{}",
                    t.name,
                    format_timecode(c.start, rate),
                    format_timecode(c.start + c.duration, rate),
                    if self.selection.contains(&c.id) {
                        ", selected"
                    } else {
                        ""
                    },
                    if c.enabled { "" } else { ", disabled" }
                );
                clips.push(ClipView {
                    track_row: ri as i32,
                    x: x0 as f32,
                    y: row.y as f32,
                    w: (x1 - x0).max(2.0) as f32,
                    h: row.h as f32,
                    label,
                    spoken: spoken.into(),
                    swatch,
                    video: t.kind == TrackKind::Video,
                    selected: self.selection.contains(&c.id),
                    enabled: c.enabled,
                    locked: t.locked,
                    fade_in: fade_in as f32,
                    fade_out: fade_out as f32,
                });
            }
        }
        sync(&self.m.clips, clips);
        sync(&self.m.keymarks, keymarks);

        sync(
            &self.m.ticks,
            view::ticks(&self.view, rate)
                .into_iter()
                .map(|t| Tick {
                    x: t.x as f32,
                    label: t.label.into(),
                    major: t.major,
                })
                .collect(),
        );
        sync(
            &self.m.markers,
            seq.markers.iter().map(|m| self.view.x_of(m.frame) as f32).collect(),
        );
        let ix = |f: Option<i64>| f.map_or(-1.0, |f| self.view.x_of(f).max(0.0) as f32);
        ui.set_in_x(ix(seq.in_point));
        ui.set_out_x(ix(seq.out_point));

        sync(
            &self.m.assets,
            self.project
                .assets
                .iter()
                .map(|a| {
                    let thumb = self.thumbs.get(&a.id).cloned();
                    let (swatch, info, offline) = match &a.source {
                        AssetSource::ColorMatte { rgba } => (
                            slint::Color::from_rgb_u8(rgba[0], rgba[1], rgba[2]),
                            format!("Colour matte · #{:02X}{:02X}{:02X}", rgba[0], rgba[1], rgba[2]),
                            false,
                        ),
                        AssetSource::Media { path, info } => {
                            let offline = self.offline.contains(&a.id);
                            let text = if offline {
                                format!("Offline: {}", path.display())
                            } else {
                                info.summary()
                            };
                            (slint::Color::from_rgb_u8(20, 20, 26), text, offline)
                        }
                        AssetSource::Title {} => (
                            slint::Color::from_rgb_u8(235, 235, 235),
                            "Title · text is edited per clip in the Inspector".into(),
                            false,
                        ),
                        AssetSource::Adjustment {} => (
                            slint::Color::from_rgb_u8(0x3A, 0x5A, 0x8C),
                            "Adjustment layer · changes the tracks below it".into(),
                            false,
                        ),
                        AssetSource::Particles {} => (
                            slint::Color::from_rgb_u8(255, 160, 60),
                            "Particles · their look is edited per clip in the Inspector".into(),
                            false,
                        ),
                        AssetSource::Pattern {} => (
                            slint::Color::from_rgb_u8(0x8B, 0x5C, 0xF6),
                            "Pattern · its look is edited per clip in the Inspector".into(),
                            false,
                        ),
                        AssetSource::Camera {} => (
                            slint::Color::from_rgb_u8(60, 60, 70),
                            "Camera · 3D layers are seen through it".into(),
                            false,
                        ),
                        AssetSource::Light {} => (
                            slint::Color::from_rgb_u8(60, 60, 70),
                            "Light · lights the 3D layers".into(),
                            false,
                        ),
                        AssetSource::Null {} => (
                            slint::Color::from_rgb_u8(60, 60, 70),
                            "Null object · an invisible layer for others to follow".into(),
                            false,
                        ),
                        AssetSource::Sequence { id } => match self.sequence_by_id(*id) {
                            Some(s) => (
                                slint::Color::from_rgb_u8(0x5B, 0x3D, 0xB8),
                                format!(
                                    "{} · {}×{} · {}",
                                    if s.comp.is_some() {
                                        "Composition"
                                    } else {
                                        "Nested sequence"
                                    },
                                    s.width,
                                    s.height,
                                    yarumi_core::format_timecode(s.duration(), s.rate)
                                ),
                                false,
                            ),
                            None => (
                                slint::Color::from_rgb_u8(20, 20, 26),
                                "Sequence no longer exists".into(),
                                true,
                            ),
                        },
                    };
                    AssetRow {
                        name: a.name.as_str().into(),
                        swatch,
                        has_thumb: thumb.is_some(),
                        thumb: thumb.unwrap_or_default(),
                        info: info.into(),
                        offline,
                    }
                })
                .collect(),
        );

        ui.set_snapping(self.snapping);
        ui.set_sequence_name(seq.name.as_str().into());
        self.refresh_sequences(&ui);
        ui.set_sequence_aspect(seq.width as f32 / seq.height.max(1) as f32);
        ui.set_sequence_size(format!("{}×{}", seq.width, seq.height).into());
        let name = self
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map_or(self.project.name.clone(), |s| s.to_string_lossy().into_owned());
        ui.set_window_title(format!("{}{} — Yarumi", name, if self.dirty() { " •" } else { "" }).into());

        self.refresh_inspector(&ui);
        self.refresh_time(&ui);
    }

    /// Playhead-dependent state only (cheap; called every playback frame).
    fn refresh_time(&mut self, ui: &MainWindow) {
        self.refresh_scene(ui);
        let seq = self.seq();
        ui.set_playhead_x(self.view.x_of(self.playhead) as f32);
        ui.set_timecode(format_timecode(self.playhead, seq.rate).into());
        ui.set_duration(format_timecode(seq.duration(), seq.rate).into());
        ui.set_playing(self.transport.is_playing());
        self.refresh_params(ui);
        self.refresh_applied(ui);
        self.refresh_mask_values(ui);
        self.refresh_mask_overlay(ui);
        self.refresh_track(ui);
        self.refresh_puppet(ui);
        self.refresh_vfx_playhead(ui);
        if ui.get_workspace() == subtitles::SUBTITLES_WORKSPACE {
            self.refresh_subtitles(ui);
        }
        let layers = self.preview_layers(seq);
        let (w, h) = self.preview_size(seq);
        self.show_quality(ui);
        self.preview.request(layers, w, h);
        self.refresh_angles(ui);
    }

    /// The layers at the playhead for the preview: like export's, but reading ready proxies when enabled.
    fn preview_layers(&self, seq: &Sequence) -> Vec<yarumi_compositor::Layer> {
        let viewed = self.viewed_sequence(seq);
        let mut layers = yarumi_compositor::plan(&self.project, viewed.as_ref().unwrap_or(seq), self.playhead);
        if self.use_proxies {
            let proxies: HashMap<&Path, &Path> = self
                .project
                .assets
                .iter()
                .filter_map(|a| match (&a.source, self.proxies.get(&a.id)) {
                    (AssetSource::Media { path, .. }, Some(media::Proxy::Ready(p))) => {
                        Some((path.as_path(), p.as_path()))
                    }
                    _ => None,
                })
                .collect();
            for l in &mut layers {
                l.visit(&mut |l| {
                    if let yarumi_compositor::Source::Media { path, .. } = &mut l.source
                        && let Some(p) = proxies.get(path.as_path())
                    {
                        *path = p.to_path_buf();
                    }
                });
            }
        }
        self.quicker(&mut layers);
        layers
    }

    fn on_preview(&mut self, done: Done) {
        let Some(ui) = self.ui.upgrade() else { return };
        let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&done.rgba, done.width, done.height);
        ui.set_frame(slint::Image::from_rgba8(buf));
        if ui.get_workspace() == 4 {
            let image =
                |rgba: Vec<u8>, w, h| slint::Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(&rgba, w, h));
            let color = ui.global::<ColorUi>();
            color.set_waveform(image(
                crate::scopes::waveform(&done.rgba, done.width, done.height, 256, 128),
                256,
                128,
            ));
            color.set_histogram(image(crate::scopes::histogram(&done.rgba, 128), 256, 128));
            color.set_vectorscope(image(crate::scopes::vectorscope(&done.rgba, 192), 192, 192));
        }
        if self.transport.is_playing() {
            self.dropped_frames += done.skipped;
            // Frames of another size were asked for before the last change and say nothing about this one.
            if (done.width, done.height) == self.preview_size(self.seq()) {
                self.auto_level.frame(done.render_ms, 1000.0 / self.seq().rate.to_f64());
            }
        }
        ui.set_monitor_note(
            format!(
                "Preview {}×{} · decode {} · {} render {:.1} ms · dropped {}{}",
                done.width,
                done.height,
                done.hw_decode.unwrap_or("CPU"),
                if done.gpu { "GPU" } else { "CPU" },
                done.render_ms,
                self.dropped_frames,
                if self.use_proxies && self.proxies.values().any(|p| matches!(p, media::Proxy::Ready(_))) {
                    " · proxies on"
                } else {
                    ""
                }
            )
            .into(),
        );
        if let Some(e) = done.errors.first() {
            self.status(format!("Preview: {e}"), true);
        }
        if self.compositor_desc != done.compositor {
            let info = ui.get_system_info();
            if info.row_count() > 3 {
                let value = format!("{} compositor on a background thread", done.compositor);
                info.set_row_data(
                    3,
                    InfoRow {
                        key: "Preview".into(),
                        value: value.into(),
                    },
                );
            }
            self.compositor_desc = done.compositor;
        }
        tracing::trace!(id = done.id, ms = done.render_ms, "preview frame");
    }

    /// Keeps audible output in step with edits made during playback.
    /// Keeps the audio plan and the export summary in step with the edited sequence.
    fn sequence_changed(&mut self) {
        self.refresh_export();
        self.update_audio_plan();
    }

    fn update_audio_plan(&self) {
        self.audio.set_limiter(self.editor.sequence().limiter);
        if let (true, Some(sr)) = (self.audio_clock, self.audio.sample_rate()) {
            self.audio
                .set_plan(yarumi_audio::plan(&self.project, self.editor.sequence(), sr));
        }
    }

    fn refresh_inspector(&self, ui: &MainWindow) {
        let seq = self.seq();
        let rate = seq.rate;
        // One clip, or one linked video+audio group (shown through its video clip).
        let one = self.param_rows().first().and_then(|(id, _)| seq.find_clip(*id));
        let rows = match one {
            Some((ti, ci)) => {
                let c = &seq.tracks[ti].clips[ci];
                let tc = |f| format_timecode(f, rate);
                let kv = |k: &str, v: String| InfoRow {
                    key: k.into(),
                    value: v.into(),
                };
                vec![
                    kv("Name", c.name.clone()),
                    kv("Track", seq.tracks[ti].name.clone()),
                    kv("Start", tc(c.start)),
                    kv("End", tc(c.end())),
                    kv("Duration", tc(c.duration)),
                    kv("Source in", tc(c.source_in)),
                    kv("Source", c.source_len.map_or("unbounded (generated)".into(), tc)),
                    kv("Linked", if c.link.is_some() { "yes".into() } else { "no".into() }),
                    kv("Output", if c.enabled { "enabled".into() } else { "disabled".into() }),
                    kv(
                        "Direction",
                        if c.reversed {
                            "reversed".into()
                        } else {
                            "forwards".into()
                        },
                    ),
                    kv(
                        "Motion",
                        if c.blend && c.flow {
                            "optical flow".into()
                        } else if c.blend {
                            "frame blending".into()
                        } else {
                            "frame sampling".into()
                        },
                    ),
                ]
            }
            None if self.selection.len() > 1 => {
                vec![InfoRow {
                    key: "Selection".into(),
                    value: format!("{} clips", self.selection.len()).into(),
                }]
            }
            None => Vec::new(),
        };
        ui.set_has_selection(!rows.is_empty());
        sync(&self.m.inspector, rows);
        self.refresh_params(ui);
        self.refresh_mixer(ui);
        self.refresh_effects(ui);
        self.refresh_shader(ui);
        self.refresh_templates(ui);
        self.refresh_color(ui);
        self.refresh_media(ui);
        self.refresh_motion(ui);
        self.refresh_vfx(ui);
        self.refresh_nodes(ui);
    }

    // ---------------------------------------------------------------- playback

    pub fn tick(&mut self) {
        self.maybe_autosave();
        self.tick_meter();
        if let Some(ui) = self.ui.upgrade()
            && ui.get_workspace() != self.shown_workspace
        {
            self.shown_workspace = ui.get_workspace();
            self.preview.invalidate();
            self.refresh_time(&ui); // re-requests the preview frame (scopes) and the cue list
        }
        for e in self.audio.take_errors() {
            self.status(format!("Audio: {e}"), true);
        }
        let rate = self.seq().rate;
        let audio_frame = match (self.audio_clock, self.audio.position(), self.audio.sample_rate()) {
            (true, Some(pos), Some(sr)) => yarumi_core::Rational::new(pos, sr as i64)
                .ok()
                .map(|t| rate.seconds_to_frame(t)),
            _ => None,
        };
        let Some(frame) = audio_frame.or_else(|| self.transport.frame(rate)) else {
            return;
        };
        let end = self.seq().duration();
        let clamped = frame.clamp(0, end);
        if clamped != frame {
            self.transport.stop();
            self.sync_audio();
        }
        if clamped == self.playhead && self.transport.is_playing() {
            return;
        }
        self.playhead = clamped;
        if self.view.follow(self.playhead) {
            self.refresh();
        } else if let Some(ui) = self.ui.upgrade() {
            self.refresh_time(&ui);
        }
    }

    /// Starts or stops audio so it follows the transport: sound only at normal forward speed.
    fn sync_audio(&mut self) {
        let want = self.transport.is_playing() && self.transport.speed() == 1;
        if want && !self.audio_clock {
            if let Some(sr) = self.audio.sample_rate() {
                let seq = self.editor.sequence();
                let plan = yarumi_audio::plan(&self.project, seq, sr);
                self.audio.set_limiter(seq.limiter);
                self.audio.play(seq.rate.frame_to_sample(self.playhead, sr), plan);
                self.audio_clock = true;
            }
        } else if !want && self.audio_clock {
            self.audio.stop();
            self.audio_clock = false;
        }
    }

    fn transport(&mut self, action: &str) {
        self.transport_inner(action);
        self.sync_audio();
    }

    fn transport_inner(&mut self, action: &str) {
        let end = self.seq().duration();
        match action {
            "toggle" => {
                if self.transport.is_playing() {
                    self.transport.stop();
                } else {
                    if self.playhead >= end {
                        self.playhead = 0;
                    }
                    self.transport.start(self.playhead, 1);
                }
            }
            "stop" => self.transport.stop(),
            "fwd-shuttle" | "back-shuttle" => {
                // Restart audio from the current position when the speed changes.
                self.audio.stop();
                self.audio_clock = false;
                self.transport
                    .shuttle(self.playhead, if action == "fwd-shuttle" { 1 } else { -1 });
            }
            "start" => self.seek(0),
            "end" => self.seek(end),
            "back" => self.seek(self.playhead - 1),
            "fwd" => self.seek(self.playhead + 1),
            "back5" => self.seek(self.playhead - 5),
            "fwd5" => self.seek(self.playhead + 5),
            "prev-edit" => {
                let p = self.playhead;
                let f = self.edit_points().into_iter().filter(|&f| f < p).max().unwrap_or(0);
                self.seek(f);
            }
            "next-edit" => {
                let p = self.playhead;
                let f = self.edit_points().into_iter().find(|&f| f > p).unwrap_or(end);
                self.seek(f);
            }
            _ => {}
        }
        if let Some(ui) = self.ui.upgrade() {
            self.refresh_time(&ui);
        }
    }

    fn seek(&mut self, frame: i64) {
        self.transport.stop();
        self.sync_audio();
        self.playhead = frame.max(0);
        if self.view.follow(self.playhead) {
            self.refresh();
        } else if let Some(ui) = self.ui.upgrade() {
            self.refresh_time(&ui);
        }
    }

    /// Sorted, de-duplicated clip edges on all tracks.
    fn edit_points(&self) -> Vec<i64> {
        let mut v: Vec<i64> = self
            .seq()
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .flat_map(|c| [c.start, c.end()])
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    // ---------------------------------------------------------------- snapping

    fn snap_candidates(&self, exclude: &HashSet<ClipId>) -> Vec<i64> {
        let seq = self.seq();
        let mut v = vec![0, self.playhead];
        v.extend(seq.markers.iter().map(|m| m.frame));
        v.extend(seq.in_point);
        v.extend(seq.out_point);
        v.extend(
            seq.tracks
                .iter()
                .flat_map(|t| &t.clips)
                .filter(|c| !exclude.contains(&c.id))
                .flat_map(|c| [c.start, c.end()]),
        );
        v
    }

    fn snap(&self, frame: i64, exclude: &HashSet<ClipId>) -> i64 {
        if !self.snapping {
            return frame;
        }
        snap(
            frame,
            self.snap_candidates(exclude),
            (SNAP_PX / self.view.ppf).ceil() as i64,
        )
    }

    // ---------------------------------------------------------------- timeline interaction

    fn tool(&self) -> Tool {
        self.ui
            .upgrade()
            .map_or(Tool::Select, |ui| Tool::from_id(ui.get_tool()))
    }

    fn row_at(&self, y: f64) -> Option<&RowGeom> {
        self.rows.iter().find(|r| y >= r.y && y < r.y + r.h)
    }

    fn select_from(&mut self, track: Option<usize>, frame: i64, forward: bool, all_tracks: bool) {
        let seq = self.editor.sequence();
        self.selection = seq
            .tracks
            .iter()
            .enumerate()
            .filter(|(ti, _)| all_tracks || Some(*ti) == track)
            .flat_map(|(_, t)| &t.clips)
            .filter(|c| if forward { c.end() > frame } else { c.start <= frame })
            .map(|c| c.id)
            .collect();
    }

    /// Pen tool: toggles a keyframe of the clip's opacity (video) or volume (audio) at `frame`, holding
    /// the value it has there; the clip is selected so the Inspector shows the keyframes.
    /// Pen press: grabs a key within a few pixels (moved or removed on release), else adds one here.
    fn pen_key(&mut self, id: ClipId, frame: i64, x: f64) {
        let Some((ti, ci)) = self.seq().find_clip(id) else {
            return;
        };
        let (kind, c) = (self.seq().tracks[ti].kind, self.seq().tracks[ti].clips[ci].clone());
        let prop = if kind == TrackKind::Video {
            Prop::Opacity
        } else {
            Prop::Volume
        };
        let p = c.params.get(prop);
        let near = p
            .keys
            .iter()
            .map(|k| c.start + k.frame - c.source_in)
            .filter(|f| c.contains(*f))
            .min_by(|a, b| {
                (self.view.x_of(*a) - x)
                    .abs()
                    .total_cmp(&(self.view.x_of(*b) - x).abs())
            })
            .filter(|f| (self.view.x_of(*f) - x).abs() <= 6.0);
        if let Some(f) = near {
            self.pen_grab = Some((id, prop, f));
            return;
        }
        let frame = frame.clamp(c.start, c.end() - 1);
        let cmd = if p.animated() {
            EditCommand::SetParam {
                clip: id,
                prop,
                frame,
                value: c.param(prop, frame),
            }
        } else {
            EditCommand::SetAnimated {
                clip: id,
                prop,
                frame,
                on: true,
            }
        };
        if self.exec(cmd) {
            self.selection = self.seq().link_group(id).into_iter().collect();
            self.transport.stop();
            self.sync_audio();
            self.playhead = frame;
            self.status(
                format!("{} keyframe toggled — set its value in the Inspector", prop.label()),
                false,
            );
        }
    }

    fn clip_pressed(&mut self, index: usize, x: f64, shift: bool, ctrl: bool) {
        let Some(&id) = self.visible.get(index) else {
            return;
        };
        let frame = self.view.frame_at(x);
        match self.tool() {
            Tool::Razor => {
                let at = self.snap(frame, &HashSet::new());
                if shift {
                    self.exec(EditCommand::RazorAll { at });
                } else {
                    self.exec(EditCommand::Razor { clip: id, at });
                }
            }
            Tool::TrackFwd | Tool::TrackBack => {
                let track = self.seq().find_clip(id).map(|(t, _)| t);
                self.select_from(track, frame, self.tool() == Tool::TrackFwd, shift);
            }
            Tool::Pen => self.pen_key(id, frame, x),
            _ => {
                let group = self.seq().link_group(id);
                if ctrl {
                    if self.selection.contains(&id) {
                        for g in group {
                            self.selection.remove(&g);
                        }
                    } else {
                        self.selection.extend(group);
                    }
                } else if shift {
                    self.selection.extend(group);
                } else if !self.selection.contains(&id) {
                    self.selection = group.into_iter().collect();
                }
            }
        }
        self.refresh();
    }

    fn clip_dragged(&mut self, index: usize, zone: &str, dx: f64, dy: f64) {
        let Some(&id) = self.visible.get(index) else {
            return;
        };
        let Some(clip) = self.seq().clip(id).cloned() else {
            return;
        };
        let delta = self.view.frames_for(dx);
        if let Some((clip, prop, from)) = self.pen_grab.take() {
            let cmd = if delta == 0 {
                EditCommand::RemoveKey {
                    clip,
                    prop,
                    frame: from,
                }
            } else {
                let to = self.snap(from + delta, &HashSet::new());
                EditCommand::MoveKey { clip, prop, from, to }
            };
            if self.exec(cmd) {
                self.status(
                    format!(
                        "{} keyframe {}",
                        prop.label(),
                        if delta == 0 { "removed" } else { "moved" }
                    ),
                    false,
                );
            }
            return self.refresh();
        }
        let me: HashSet<ClipId> = self.seq().link_group(id).into_iter().collect();
        let tool = self.tool();
        let cmd = match (zone, tool) {
            ("body", Tool::Select) => {
                // Snap whichever edge lands closer to a snap point.
                let start = clip.start + delta;
                let s1 = self.snap(start, &me);
                let s2 = self.snap(start + clip.duration, &me) - clip.duration;
                let start = if (s1 - start).abs() <= (s2 - start).abs() {
                    s1
                } else {
                    s2
                };
                let (ti, _) = self.seq().find_clip(id).unwrap_or_default();
                let cur_row = self.rows.iter().find(|r| r.track == ti);
                let target = cur_row
                    .and_then(|r| self.row_at(r.y + r.h / 2.0 + dy))
                    .map(|r| r.track)
                    .filter(|&t| self.seq().tracks[t].kind == self.seq().tracks[ti].kind)
                    .unwrap_or(ti);
                Some(EditCommand::Move {
                    clip: id,
                    track: self.seq().tracks[target].id,
                    start,
                })
            }
            ("body", Tool::Slip) => Some(EditCommand::Slip {
                clip: id,
                delta: -delta,
            }),
            ("body", Tool::Slide) => {
                let s = self.snap(clip.start + delta, &me);
                Some(EditCommand::Slide {
                    clip: id,
                    delta: s - clip.start,
                })
            }
            ("head", Tool::Select | Tool::Ripple) => {
                let d = self.snap(clip.start + delta, &me) - clip.start;
                Some(EditCommand::Trim {
                    clip: id,
                    edge: Edge::Head,
                    delta: d,
                    ripple: tool == Tool::Ripple,
                })
            }
            ("head", Tool::Rolling) => {
                // Roll the cut on the left of this clip: that is the previous adjacent clip's tail.
                let (ti, ci) = self.seq().find_clip(id).unwrap_or_default();
                let prev = ci
                    .checked_sub(1)
                    .map(|p| &self.seq().tracks[ti].clips[p])
                    .filter(|p| p.end() == clip.start);
                let d = self.snap(clip.start + delta, &me) - clip.start;
                Some(match prev {
                    Some(p) => EditCommand::Roll { clip: p.id, delta: d },
                    None => EditCommand::Trim {
                        clip: id,
                        edge: Edge::Head,
                        delta: d,
                        ripple: false,
                    },
                })
            }
            ("tail", Tool::Select | Tool::Ripple) => {
                let d = self.snap(clip.end() + delta, &me) - clip.end();
                Some(EditCommand::Trim {
                    clip: id,
                    edge: Edge::Tail,
                    delta: d,
                    ripple: tool == Tool::Ripple,
                })
            }
            ("tail", Tool::Rate) => {
                let media = matches!(
                    self.project.asset(clip.asset).map(|a| &a.source),
                    Some(AssetSource::Media { .. })
                );
                let len = self.snap(clip.end() + delta, &me) - clip.start;
                if !media || clip.source_len.is_none() {
                    self.status("Rate stretch works on video and audio file clips", true);
                    None
                } else if len < 1 || len == clip.duration {
                    None
                } else {
                    Some(EditCommand::SetSpeed {
                        clip: id,
                        speed: clip.speed * clip.duration as f64 / len as f64,
                    })
                }
            }
            ("tail", Tool::Rolling) => {
                let d = self.snap(clip.end() + delta, &me) - clip.end();
                Some(EditCommand::Roll { clip: id, delta: d })
            }
            _ => None,
        };
        if let Some(cmd) = cmd {
            self.exec(cmd);
        }
        self.refresh();
    }

    fn lane_pressed(&mut self, x: f64, y: f64, modifier: bool) {
        let frame = self.view.frame_at(x);
        let track = self.row_at(y).map(|r| r.track);
        match self.tool() {
            Tool::Zoom => self.view.zoom_at(if modifier { 0.5 } else { 2.0 }, x),
            Tool::TrackFwd | Tool::TrackBack => self.select_from(track, frame, self.tool() == Tool::TrackFwd, modifier),
            Tool::Hand => {}
            Tool::Text => return self.add_title(frame.max(0), track),
            // Shift keeps the selection so a box drag can add to it.
            _ if modifier => {}
            _ => self.selection.clear(),
        }
        self.refresh();
    }

    /// Selects the clips touching the rectangle (lane coordinates) and their linked partners.
    fn box_select(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, add: bool) {
        let (f0, f1) = (self.view.frame_at(x0.min(x1)), self.view.frame_at(x0.max(x1)));
        if self.tool() == Tool::Range {
            // The dragged span becomes the In/Out range (snapped), ready for Lift / Extract or export.
            let none = HashSet::new();
            let (s, e) = (self.snap(f0.max(0), &none), self.snap(f1.max(0), &none));
            if e > s {
                self.exec(EditCommand::SetInOut {
                    in_point: Some(s),
                    out_point: Some(e),
                });
                self.status(
                    "Range set as In/Out — ; lifts it, ' extracts it (unlocked tracks)",
                    false,
                );
            }
            return self.refresh();
        }
        let (ya, yb) = (y0.min(y1), y0.max(y1));
        let tracks: HashSet<usize> = self
            .rows
            .iter()
            .filter(|r| r.y < yb && r.y + r.h > ya)
            .map(|r| r.track)
            .collect();
        let seq = self.editor.sequence();
        let hit: Vec<ClipId> = seq
            .tracks
            .iter()
            .enumerate()
            .filter(|(t, _)| tracks.contains(t))
            .flat_map(|(_, t)| t.clips_in_range(f0, f1 + 1))
            .flat_map(|c| seq.link_group(c.id))
            .collect();
        if !add {
            self.selection.clear();
        }
        self.selection.extend(hit);
        self.refresh();
    }

    fn wheel(&mut self, dx: f64, dy: f64, ctrl: bool, shift: bool, x: f64) -> bool {
        if ctrl {
            self.view.zoom_at(if dy > 0.0 { 1.25 } else { 0.8 }, x);
        } else if shift {
            self.view.scroll_y -= dy;
        } else {
            self.view.scroll_by_px(-(if dx != 0.0 { dx } else { dy }));
        }
        self.refresh();
        true
    }

    // ---------------------------------------------------------------- bin

    /// Places each cue of an .srt, .vtt or .ass / .ssa file as a title clip in the lower third of a new top video track
    /// (or the top one when it is empty).
    fn import_subtitles(&mut self, path: &std::path::Path) {
        let name = path
            .file_name()
            .map_or("subtitles".into(), |n| n.to_string_lossy().into_owned());
        let cues = match std::fs::read(path)
            .map_err(|e| e.to_string())
            .and_then(|b| String::from_utf8(b).map_err(|_| "the file is not UTF-8 text".to_string()))
            .and_then(|t| {
                let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase());
                let plain = |c: Vec<yarumi_timeline::Cue>| c.into_iter().map(|c| (c, None)).collect::<Vec<_>>();
                if ext.as_deref() == Some("vtt") {
                    yarumi_timeline::parse_vtt(&t).map(plain)
                } else if matches!(ext.as_deref(), Some("ass" | "ssa")) {
                    yarumi_timeline::parse_ass_styled(&t)
                } else {
                    yarumi_timeline::parse_srt(&t).map(plain)
                }
            }) {
            Ok(c) if !c.is_empty() => c,
            Ok(_) => return self.status(format!("{name} contains no subtitles"), true),
            Err(e) => return self.status(format!("Could not read {name}: {e}"), true),
        };
        self.place_subtitles(name, &cues);
    }

    /// Places `cues` (sequence time) as title clips named `name` on the top video track, or a new one
    /// above it when that track is in use or locked.
    pub(super) fn place_subtitles(
        &mut self,
        name: String,
        cues: &[(yarumi_timeline::Cue, Option<yarumi_timeline::TextStyle>)],
    ) {
        let top = |s: &yarumi_timeline::Sequence| s.tracks.iter().rev().find(|t| t.kind == TrackKind::Video).cloned();
        if top(self.seq()).is_none_or(|t| !t.clips.is_empty() || t.locked) {
            self.exec(EditCommand::AddTrack { kind: TrackKind::Video });
        }
        let Some(track) = top(self.seq()) else { return };
        let asset = Asset {
            id: AssetId::new(),
            name: name.clone(),
            source: AssetSource::Title {},
        };
        let (rate, height) = (self.seq().rate, self.seq().height as f64);
        let frame = |ms| rate.seconds_to_frame(yarumi_core::Rational::new(ms, 1000).expect("non-zero"));
        const SCALE: f64 = 60.0;
        let items = cues
            .iter()
            .map(|(c, style)| {
                let start = frame(c.start_ms);
                let mut clip = Clip::new(asset.id, name.clone(), start, (frame(c.end_ms) - start).max(1), None);
                clip.text = c.text.clone();
                clip.params.pos_y = yarumi_timeline::Param::constant(height * 0.36);
                clip.params.scale = yarumi_timeline::Param::constant(SCALE);
                if let Some(s) = style {
                    // ASS sizes are on-screen sizes; the clip is drawn at SCALE %, so compensate.
                    let (lo, hi) = yarumi_timeline::TextStyle::SIZE_RANGE;
                    clip.style = yarumi_timeline::TextStyle {
                        size: (s.size * 100.0 / SCALE).clamp(lo, hi),
                        ..s.clone()
                    };
                }
                (track.id, clip)
            })
            .collect();
        self.project.assets.push(asset);
        self.assets_dirty = true;
        if self.exec(EditCommand::PlaceMany {
            items,
            mode: PlaceMode::Overwrite,
        }) {
            self.status(
                format!("Placed {} subtitle(s) from {name} on {}", cues.len(), track.name),
                false,
            );
        }
        self.refresh();
    }

    fn new_title(&mut self) {
        let n = self
            .project
            .assets
            .iter()
            .filter(|a| matches!(a.source, AssetSource::Title {}))
            .count()
            + 1;
        self.project.assets.push(Asset {
            id: AssetId::new(),
            name: format!("Title {n}"),
            source: AssetSource::Title {},
        });
        self.assets_dirty = true;
        if let Some(ui) = self.ui.upgrade() {
            ui.set_selected_asset(self.project.assets.len() as i32 - 1);
        }
        self.status(
            format!("Created Title {n} — press , or . to edit it into the timeline"),
            false,
        );
        self.refresh();
    }

    fn new_adjustment(&mut self) {
        let index = self
            .project
            .assets
            .iter()
            .position(|a| a.source == AssetSource::Adjustment {});
        let index = index.unwrap_or_else(|| {
            self.project.assets.push(Asset {
                id: AssetId::new(),
                name: "Adjustment".into(),
                source: AssetSource::Adjustment {},
            });
            self.assets_dirty = true;
            self.project.assets.len() - 1
        });
        if let Some(ui) = self.ui.upgrade() {
            ui.set_selected_asset(index as i32);
        }
        self.status(
            "Adjustment layer: drag it onto a track above your clips, then grade it like any clip",
            false,
        );
        self.refresh();
    }

    fn new_matte(&mut self) {
        let n = self.project.assets.len();
        let (cname, rgb) = MATTE_COLORS[n % MATTE_COLORS.len()];
        let asset = Asset {
            id: AssetId::new(),
            name: format!("{cname} Matte"),
            source: AssetSource::ColorMatte {
                rgba: [rgb[0], rgb[1], rgb[2], 255],
            },
        };
        self.project.assets.push(asset);
        self.assets_dirty = true;
        if let Some(ui) = self.ui.upgrade() {
            ui.set_selected_asset(n as i32);
        }
        self.status(
            format!("Created {cname} Matte — press , or . to edit it into the timeline"),
            false,
        );
        self.refresh();
    }

    fn place_asset(&mut self, index: usize, mode: PlaceMode) {
        self.place_asset_at(index, mode, None);
    }

    /// Whether an asset has picture and sound to place in the active sequence, and its length in frames (`None`
    /// = any length); an error says why it cannot be placed.
    fn asset_streams(&self, asset: &Asset) -> Result<(bool, bool, Option<i64>), String> {
        let rate = self.seq().rate;
        Ok(match &asset.source {
            AssetSource::ColorMatte { .. }
            | AssetSource::Title {}
            | AssetSource::Adjustment {}
            | AssetSource::Null {}
            | AssetSource::Camera {}
            | AssetSource::Light {}
            | AssetSource::Particles {}
            | AssetSource::Pattern {} => (true, false, None),
            AssetSource::Sequence { id } => {
                let here = self.seq().id;
                let Some(inner) = self.sequence_by_id(*id) else {
                    return Err(format!("{} no longer exists", asset.name));
                };
                if *id == here || self.project_snapshot().nests(*id, here) {
                    return Err(format!(
                        "{} contains this sequence, so it cannot be nested in it",
                        asset.name
                    ));
                }
                if inner.rate != rate {
                    return Err(format!(
                        "{} has a different frame rate; nesting needs the same rate",
                        asset.name
                    ));
                }
                let len = inner.duration();
                if len < 1 {
                    return Err(format!("{} is empty", asset.name));
                }
                let has = |k| inner.tracks.iter().any(|t| t.kind == k && !t.clips.is_empty());
                (
                    has(TrackKind::Video) || inner.comp.is_some(),
                    has(TrackKind::Audio),
                    Some(len),
                )
            }
            AssetSource::Media { info, .. } => {
                let still = info.video.as_ref().is_some_and(|v| v.still);
                let len = if still {
                    None
                } else {
                    info.duration.map(|d| rate.seconds_to_frame(d))
                };
                if !still && len.is_none_or(|l| l < 1) {
                    return Err(format!("{} has no usable duration", asset.name));
                }
                (info.video.is_some(), info.audio.is_some() && !still, len)
            }
        })
    }

    /// Places an asset at a frame on a track (its index), or at the playhead on the targeted tracks. The half
    /// that the track cannot hold (the sound of a video file) goes to its targeted track either way.
    fn place_asset_at(&mut self, index: usize, mode: PlaceMode, dropped: Option<(i64, usize)>) {
        let Some(asset) = self.project.assets.get(index).cloned() else {
            return;
        };
        let seq = self.seq();
        let rate = seq.rate;
        let on = dropped.and_then(|(_, t)| seq.tracks.get(t)).map(|t| (t.kind, t.id));
        let start = dropped.map_or(self.playhead, |(f, _)| f);
        let target = |kind| {
            let targeted = || seq.tracks.iter().find(|t| t.kind == kind && t.targeted).map(|t| t.id);
            on.filter(|(k, _)| *k == kind).map(|(_, id)| id).or_else(targeted)
        };
        let (wants_video, wants_audio, length) = match self.asset_streams(&asset) {
            Ok(s) => s,
            Err(e) => return self.status(e, true),
        };
        if let Some((kind, _)) = on
            && !(if kind == TrackKind::Video {
                wants_video
            } else {
                wants_audio
            })
        {
            let what = if kind == TrackKind::Video { "picture" } else { "sound" };
            return self.status(format!("{} has no {what} for that track", asset.name), true);
        }
        // Stills and mattes get a 5 second default; media is placed whole.
        let duration = length.unwrap_or_else(|| rate.seconds_to_frame(yarumi_core::Rational::integer(5)));
        let link = (wants_video && wants_audio).then(yarumi_timeline::LinkId::new);
        let mut items = Vec::new();
        for (wanted, kind) in [(wants_video, TrackKind::Video), (wants_audio, TrackKind::Audio)] {
            if !wanted {
                continue;
            }
            if let Some(track) = target(kind) {
                let mut clip = Clip::new(asset.id, asset.name.clone(), start, duration, length);
                clip.link = link;
                if kind == TrackKind::Video && self.stretches(&asset.source) {
                    clip.source_len = None;
                }
                scene::stand(&asset.source, &mut clip, (self.seq().width, self.seq().height));
                if matches!(asset.source, AssetSource::Title {}) {
                    clip.text = "Your title".into();
                }
                items.push((track, clip));
            }
        }
        if items.is_empty() {
            self.status(
                "No targeted track for this item — click a track's V/A label to target it",
                true,
            );
            return;
        }
        if items.len() == 1 {
            items[0].1.link = None;
        }
        let ids: HashSet<ClipId> = items.iter().map(|(_, c)| c.id).collect();
        if self.exec(EditCommand::PlaceMany { items, mode }) {
            self.selection = ids;
            if dropped.is_none() {
                self.playhead = start + duration;
                self.view.follow(self.playhead);
            }
        }
        self.refresh();
    }

    fn on_imported(&mut self, path: PathBuf, result: Result<yarumi_media::MediaInfo, String>, thumb: Option<Thumb>) {
        match result {
            Ok(info) => {
                let name = path
                    .file_name()
                    .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
                let asset = Asset {
                    id: AssetId::new(),
                    name: name.clone(),
                    source: AssetSource::Media { path, info },
                };
                if let Some(t) = thumb {
                    self.thumbs.insert(asset.id, t.image());
                }
                self.project.assets.push(asset);
                self.assets_dirty = true;
                if let Some(ui) = self.ui.upgrade() {
                    ui.set_selected_asset(self.project.assets.len() as i32 - 1);
                }
                self.status(
                    format!("Imported {name} — press , or . to edit it into the timeline"),
                    false,
                );
            }
            Err(e) => self.status(format!("Could not import {}: {e}", path.display()), true),
        }
        self.refresh();
    }

    fn on_thumb(&mut self, id: AssetId, thumb: Thumb) {
        self.thumbs.insert(id, thumb.image());
        self.refresh();
    }

    /// Checks which media files exist and regenerates bin thumbnails in the background.
    fn scan_media(&mut self) {
        self.offline.clear();
        let mut jobs = Vec::new();
        for a in &self.project.assets {
            if let AssetSource::Media { path, info } = &a.source {
                let making = matches!(self.proxies.get(&a.id), Some(media::Proxy::Making { .. }));
                if !making {
                    match crate::proxy::existing(path) {
                        Some(p) => self.proxies.insert(a.id, media::Proxy::Ready(p)),
                        None => self.proxies.remove(&a.id),
                    };
                }
                if !yarumi_media::present(path) {
                    self.offline.insert(a.id);
                } else if info.video.is_some() && !self.thumbs.contains_key(&a.id) {
                    jobs.push((a.id, path.clone(), info.duration));
                }
            }
        }
        if !self.offline.is_empty() {
            self.status(
                format!("{} media file(s) are offline (moved or deleted)", self.offline.len()),
                true,
            );
        }
        if jobs.is_empty() {
            return;
        }
        std::thread::spawn(move || {
            for (id, path, duration) in jobs {
                if let Some(t) = make_thumb(&path, duration) {
                    post(move |a| a.on_thumb(id, t));
                }
            }
        });
    }

    // ---------------------------------------------------------------- commands

    fn delete_selection(&mut self, ripple: bool) {
        if self.selection.is_empty() {
            return;
        }
        let clips = self.selection.iter().copied().collect();
        if self.exec(EditCommand::Delete { clips, ripple }) {
            self.selection.clear();
        }
        self.refresh();
    }

    fn razor_targeted(&mut self, all: bool) {
        let at = self.playhead;
        let cmd = if all {
            EditCommand::RazorAll { at }
        } else {
            let tracks = self.seq().tracks.iter().filter(|t| t.targeted).map(|t| t.id).collect();
            EditCommand::RazorTracks { tracks, at }
        };
        if !self.exec(cmd) {
            self.status("Nothing to cut at the playhead on the targeted tracks", false);
        }
        self.refresh();
    }

    fn toggle_enabled(&mut self) {
        let Some(&id) = self.selection.iter().next() else {
            return;
        };
        let enabled = !self.seq().clip(id).is_some_and(|c| c.enabled);
        for id in self.selection.clone() {
            self.exec(EditCommand::SetClipEnabled { clip: id, enabled });
        }
        self.refresh();
    }

    /// Reverses the first selected clip (with its linked partners), or plays it forwards again.
    fn toggle_reversed(&mut self) {
        let Some(c) = self.selection.iter().find_map(|id| self.seq().clip(*id)).cloned() else {
            return self.status("Select a clip to reverse", true);
        };
        if matches!(
            self.project.asset(c.asset).map(|a| &a.source),
            Some(AssetSource::Sequence { .. })
        ) {
            return self.status(
                "Nested sequences cannot be reversed (their sound cannot play backwards yet)",
                true,
            );
        }
        if self.exec(EditCommand::SetReversed {
            clip: c.id,
            on: !c.reversed,
        }) {
            self.status(if c.reversed { "Playing forwards" } else { "Reversed" }, false);
        }
        self.refresh();
    }

    /// Turns frame blending or optical flow on or off for the selected clips (on when any is off).
    fn toggle_blend(&mut self, flow: bool) {
        let ids: Vec<ClipId> = self
            .selection
            .iter()
            .copied()
            .filter(|id| self.seq().clip(*id).is_some())
            .collect();
        if ids.is_empty() {
            return self.status("Select a clip to blend its frames", true);
        }
        let is = |c: &Clip| c.blend && c.flow == flow;
        let on = ids.iter().any(|id| self.seq().clip(*id).is_some_and(|c| !is(c)));
        let flow = on && flow;
        if self.exec(EditCommand::SetFrameBlend { clips: ids, on, flow }) {
            self.status(
                match (on, flow) {
                    (true, true) => {
                        "Optical flow: slow and ramped motion gets new frames that follow what moves, in stills and export; while playing they are blended"
                    }
                    (true, false) => "Frame blending: slow and ramped motion mixes neighbouring frames",
                    _ => "Frame sampling: slow motion repeats frames",
                },
                false,
            );
        }
        self.refresh();
    }

    fn track_toggle(&mut self, what: &str, row: usize) {
        let Some(geom) = self.rows.get(row) else {
            return;
        };
        let t = &self.seq().tracks[geom.track];
        let (mut locked, mut hidden, mut muted, mut solo, mut targeted) = (None, None, None, None, None);
        match what {
            "lock" => locked = Some(!t.locked),
            "visible" => hidden = Some(!t.hidden),
            "mute" => muted = Some(!t.muted),
            "solo" => solo = Some(!t.solo),
            "target" => targeted = Some(!t.targeted),
            _ => return,
        }
        let track = t.id;
        self.exec(EditCommand::SetTrackFlags {
            track,
            locked,
            hidden,
            muted,
            solo,
            targeted,
        });
        self.refresh();
    }

    fn set_in_out(&mut self, in_point: Option<Option<i64>>, out_point: Option<Option<i64>>) {
        let seq = self.seq();
        let mut i = in_point.unwrap_or(seq.in_point);
        let mut o = out_point.unwrap_or(seq.out_point);
        if let (Some(a), Some(b)) = (i, o)
            && b <= a
        {
            // Setting one end past the other clears the other end, like most NLEs.
            if in_point.is_some() { o = None } else { i = None }
        }
        self.exec(EditCommand::SetInOut {
            in_point: i,
            out_point: o,
        });
        self.refresh();
    }

    fn undo(&mut self, redo: bool) {
        let label = if redo { self.editor.redo() } else { self.editor.undo() };
        match label {
            Some(l) => self.status(format!("{} {l}", if redo { "Redo" } else { "Undo" }), false),
            None => self.status(if redo { "Nothing to redo" } else { "Nothing to undo" }, false),
        }
        let seq = self.editor.sequence();
        self.selection.retain(|id| seq.find_clip(*id).is_some());
        self.sequence_changed();
        self.refresh();
    }

    fn maybe_autosave(&mut self) {
        let key = (self.editor.revision(), self.project.assets.len());
        if !self.dirty() || !self.autosave.due(key) {
            return;
        }
        self.write_autosave();
    }

    fn write_autosave(&mut self) {
        let key = (self.editor.revision(), self.project.assets.len());
        let project = self.project_snapshot();
        if let Err(e) = self.autosave.write(&project, key) {
            self.status(format!("Autosave failed: {e}"), true);
        }
    }

    fn sync_project(&mut self) {
        self.project = self.project_snapshot();
    }

    fn mark_saved(&mut self) {
        self.saved_rev = self.editor.revision();
        for (e, saved) in self.parked.values_mut() {
            *saved = e.revision();
        }
        self.assets_dirty = false;
        self.autosave.clear();
    }

    fn save_to(&mut self, path: PathBuf) {
        self.sync_project();
        if let Some(stem) = path.file_stem() {
            self.project.name = stem.to_string_lossy().into_owned();
        }
        match self.project.save(&path) {
            Ok(()) => {
                self.status(format!("Saved {}", path.display()), false);
                self.add_recent(path.clone());
                self.path = Some(path);
                self.mark_saved();
            }
            Err(e) => self.status(format!("Save failed: {e}"), true),
        }
        self.refresh();
    }

    fn load(&mut self, project: Project, path: Option<PathBuf>) {
        self.transport.stop();
        self.sync_audio();
        self.thumbs.clear();
        self.preview.invalidate();
        self.editor = Editor::new(project.sequences[project.active_sequence].clone());
        self.parked.clear();
        self.positions.clear();
        self.project = project;
        self.loaded += 1;
        (self.node, self.viewed_node) = (None, None);
        if let Some(p) = &path {
            self.add_recent(p.clone());
        }
        self.path = path;
        self.mark_saved();
        self.playhead = 0;
        self.selection.clear();
        self.view.scroll = 0.0;
        self.view.scroll_y = 0.0;
        self.scan_media();
        self.sequence_changed();
        self.refresh();
    }

    fn add_recent(&mut self, path: PathBuf) {
        self.settings.add_recent(path);
        self.save_settings();
        if let Some(ui) = self.ui.upgrade() {
            self.show_recent(&ui);
        }
    }

    // shortcut: looks for each file on the UI thread; move to a worker if projects on slow network drives
    // delay opening or saving.
    pub fn show_recent(&self, ui: &MainWindow) {
        let row = |p: &PathBuf| yarumi_ui::RecentRow {
            name: p.file_stem().unwrap_or_default().to_string_lossy().as_ref().into(),
            path: p.to_string_lossy().as_ref().into(),
            missing: !p.is_file(),
        };
        let rows: Vec<_> = self.settings.recent.iter().map(row).collect();
        ui.set_recent(ModelRc::new(VecModel::from(rows)));
    }

    fn set_theme(&mut self, theme: Option<usize>, accent: Option<usize>) {
        if let Some(t) = theme {
            self.settings.theme = t;
        }
        if let Some(a) = accent {
            self.settings.accent = a;
        }
        if let Some(ui) = self.ui.upgrade() {
            theme::apply(&ui, self.settings.theme, self.settings.accent);
            ui.set_theme_index(self.settings.theme as i32);
            ui.set_accent_index(self.settings.accent as i32);
        }
        if let Err(e) = self.settings.save() {
            self.status(format!("Could not save settings: {e}"), true);
        }
    }

    fn zoom_key(&mut self, factor: f64) {
        let x = self.view.x_of(self.playhead).clamp(0.0, self.view.lane_w);
        self.view.zoom_at(factor, x);
        self.refresh();
    }

    fn set_tool(&self, id: i32) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_tool(id);
        }
    }

    /// Keyboard shortcuts for the editing workspace. Returns whether the key was handled.
    // Single-key shortcuts come from the remappable keymap (keymap.rs); the rest are fixed.
    fn key(&mut self, text: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
        let k = |key: Key| SharedString::from(key) == text;
        let lower = text.to_lowercase();
        if ctrl {
            match lower.as_str() {
                "z" if shift => self.undo(true),
                "z" => self.undo(false),
                "y" => self.undo(true),
                "k" => self.razor_targeted(shift),
                "d" => self.toggle_dissolve(),
                "c" => {
                    self.copy_selection();
                }
                "x" => self.cut_selection(),
                "v" if alt => self.paste_attributes(),
                "v" => self.paste(),
                "a" => self.select_all(),
                _ => return false, // file commands are handled by the caller (they need dialogs)
            }
            return true;
        }
        if k(Key::Delete) || k(Key::Backspace) {
            self.delete_selection(shift);
        } else if k(Key::LeftArrow) {
            self.transport(if shift { "back5" } else { "back" });
        } else if k(Key::RightArrow) {
            self.transport(if shift { "fwd5" } else { "fwd" });
        } else if k(Key::UpArrow) {
            self.transport("prev-edit");
        } else if k(Key::DownArrow) {
            self.transport("next-edit");
        } else if k(Key::Home) {
            self.transport("start");
        } else if k(Key::End) {
            self.transport("end");
        } else if k(Key::Escape) {
            self.selection.clear();
            self.refresh();
        } else if text == " " {
            self.transport("toggle");
        } else if alt {
            return false;
        } else if let Some(n) = text.parse::<u8>().ok().filter(|n| (1..=9).contains(n))
            && self.switch_angle(n - 1)
        {
        } else if let Some(id) = keymap::action_for(&self.settings.shortcuts, &keymap::chord(text, shift)) {
            return self.run_action(id);
        } else {
            return false;
        }
        true
    }

    fn select_all(&mut self) {
        self.selection = self.seq().tracks.iter().flat_map(|t| &t.clips).map(|c| c.id).collect();
        self.refresh();
    }

    fn add_marker(&mut self, frame: i64) {
        let n = self.seq().markers.len() + 1;
        self.exec(EditCommand::AddMarker {
            frame,
            name: format!("Marker {n}"),
        });
        self.refresh();
    }
}

/// RGBA thumbnail produced on a worker thread (slint::Image itself is not Send).
pub struct Thumb {
    w: u32,
    h: u32,
    rgba: Vec<u8>,
}

impl Thumb {
    fn image(&self) -> slint::Image {
        slint::Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(&self.rgba, self.w, self.h))
    }
}

fn make_thumb(path: &Path, duration: Option<yarumi_core::Rational>) -> Option<Thumb> {
    // 10% into the clip, which skips black lead-in frames more often than frame 0.
    let t = duration.map_or(yarumi_core::Rational::ZERO, |d| {
        d * yarumi_core::Rational::new(1, 10).expect("non-zero")
    });
    let mut dec = yarumi_media::VideoDecoder::open(path).ok()?;
    let f = dec.frame_at(t, 108, 60).ok()?;
    Some(Thumb {
        w: f.width,
        h: f.height,
        rgba: f.rgba,
    })
}

fn import_files(app: &Rc<RefCell<App>>) {
    let Some(paths) = rfd::FileDialog::new()
        .add_filter("Media", &[&MEDIA_EXTENSIONS[..], &["otio", "edl"]].concat())
        .add_filter("Timeline (OTIO, EDL)", &["otio", "edl"])
        .add_filter("All files", &["*"])
        .set_title("Import media")
        .pick_files()
    else {
        return;
    };
    import_paths(app, paths);
}

/// Imports the numbered pictures one of them was picked from, at the open sequence's frame rate.
fn import_sequence(app: &Rc<RefCell<App>>) {
    let Some(picked) = rfd::FileDialog::new()
        .add_filter("Pictures", &STILLS)
        .set_title("Choose any picture of the sequence")
        .pick_file()
    else {
        return;
    };
    let rate = app.borrow().seq().rate;
    match yarumi_media::Numbered::find(&picked, rate) {
        Some(n) => import_paths(app, vec![n.path()]),
        None => app.borrow().status(
            format!(
                "{} is not one of several numbered pictures, such as shot_0001.png and shot_0002.png",
                picked.display()
            ),
            true,
        ),
    }
}

/// Opens files given on the command line, such as "Open with Yarumi" in a file manager: a project is opened,
/// anything else imported.
pub fn open_files(app: &Rc<RefCell<App>>, paths: Vec<PathBuf>) {
    let (projects, media): (Vec<_>, Vec<_>) = paths
        .into_iter()
        .map(|p| std::path::absolute(&p).unwrap_or(p))
        .partition(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION)));
    if let Some(p) = projects.first()
        && confirm_discard(app)
    {
        open_project(app, p);
    }
    if !media.is_empty() {
        if let Some(ui) = app.borrow().ui.upgrade() {
            ui.set_workspace(2);
        }
        import_paths(app, media);
    }
}

fn open_project(app: &Rc<RefCell<App>>, path: &std::path::Path) {
    match Project::load(path) {
        Ok(p) => {
            let mut a = app.borrow_mut();
            a.load(p, Some(path.to_path_buf()));
            a.status(format!("Opened {}", path.display()), false);
            if let Some(ui) = a.ui.upgrade() {
                ui.set_workspace(2);
            }
        }
        Err(e) => app
            .borrow()
            .status(format!("Could not open {}: {e}", path.display()), true),
    }
}

fn import_paths(app: &Rc<RefCell<App>>, paths: Vec<PathBuf>) {
    let existing: HashSet<PathBuf> = app
        .borrow()
        .project
        .assets
        .iter()
        .filter_map(|a| match &a.source {
            AssetSource::Media { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect();
    let (subs, paths): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| {
        p.extension()
            .is_some_and(|e| ["srt", "vtt", "ass", "ssa"].iter().any(|x| e.eq_ignore_ascii_case(x)))
    });
    for p in subs {
        app.borrow_mut().import_subtitles(&p);
    }
    let (timelines, paths): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| {
        p.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("otio") || e.eq_ignore_ascii_case("edl"))
    });
    for p in timelines {
        app.borrow_mut().import_timeline(&p);
    }
    if paths.is_empty() {
        return;
    }
    let (dupes, paths): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| existing.contains(p));
    let msg = if dupes.is_empty() {
        format!("Importing {} file(s)…", paths.len())
    } else {
        format!(
            "Importing {} file(s), skipping {} already in the project…",
            paths.len(),
            dupes.len()
        )
    };
    app.borrow().status(msg, false);
    std::thread::Builder::new()
        .name("import".into())
        .spawn(move || {
            for path in paths {
                let result = yarumi_media::probe(&path).map_err(|e| e.to_string());
                let thumb = match &result {
                    Ok(info) if info.video.is_some() => make_thumb(&path, info.duration),
                    _ => None,
                };
                post(move |a| a.on_imported(path, result, thumb));
            }
        })
        .expect("spawn import thread");
}

fn spawn_gpu_probe(ui: slint::Weak<MainWindow>) {
    std::thread::spawn(move || {
        let adapters = yarumi_gpu::adapters();
        let best = yarumi_gpu::preferred(&adapters).cloned();
        tracing::info!("wgpu adapters: {adapters:?}");
        let _ = ui.upgrade_in_event_loop(move |ui| {
            let (short, long) = match best {
                Some(a) => (
                    format!("GPU: {} ({})", a.name, a.backend),
                    format!("{} via {} — {} adapter(s) found", a.name, a.backend, adapters.len()),
                ),
                None => (
                    "GPU: none found".into(),
                    "No wgpu adapter found; CPU rendering only".into(),
                ),
            };
            ui.set_gpu_status(short.into());
            let info = ui.get_system_info();
            if info.row_count() > 1 {
                info.set_row_data(
                    1,
                    InfoRow {
                        key: "GPU".into(),
                        value: long.into(),
                    },
                );
            }
        });
    });
}

// -------------------------------------------------------------------- file dialogs (no borrow held)

fn confirm_discard(app: &Rc<RefCell<App>>) -> bool {
    if !app.borrow().dirty() {
        return true;
    }
    let r = rfd::MessageDialog::new()
        .set_title("Unsaved changes")
        .set_description("Save changes to the current project first?")
        .set_buttons(rfd::MessageButtons::YesNoCancel)
        .show();
    match r {
        rfd::MessageDialogResult::Yes => save(app, false),
        rfd::MessageDialogResult::No => true,
        _ => false,
    }
}

fn save(app: &Rc<RefCell<App>>, save_as: bool) -> bool {
    let existing = app.borrow().path.clone();
    let path = match existing {
        Some(p) if !save_as => p,
        _ => {
            let name = app.borrow().project.name.clone();
            match rfd::FileDialog::new()
                .add_filter("Yarumi project", &[EXTENSION])
                .set_file_name(format!("{name}.{EXTENSION}"))
                .save_file()
            {
                Some(p) => p,
                None => return false,
            }
        }
    };
    let mut a = app.borrow_mut();
    a.save_to(path);
    !a.dirty()
}

fn file_command(app: &Rc<RefCell<App>>, cmd: &str) {
    match cmd {
        "new" => {
            if let Some(ui) = app.borrow().ui.upgrade() {
                let g = ui.global::<yarumi_ui::NewUi>();
                g.set_error("".into());
                g.set_open(true);
            }
        }
        "open" => {
            if !confirm_discard(app) {
                return;
            }
            let Some(path) = rfd::FileDialog::new()
                .add_filter("Yarumi project", &[EXTENSION])
                .pick_file()
            else {
                return;
            };
            open_project(app, &path);
        }
        "save" => {
            save(app, false);
        }
        "saveas" => {
            save(app, true);
        }
        _ => {
            let mut a = app.borrow_mut();
            match cmd {
                "undo" => a.undo(false),
                "redo" => a.undo(true),
                "snapping" => {
                    a.snapping = !a.snapping;
                    a.refresh();
                }
                "toggle-enabled" => a.toggle_enabled(),
                "toggle-reversed" => a.toggle_reversed(),
                "toggle-blend" => a.toggle_blend(false),
                "toggle-flow" => a.toggle_blend(true),
                _ => tracing::warn!("unknown command {cmd}"),
            }
        }
    }
}

/// Offers to restore the newest autosave left by an instance that did not exit normally.
pub fn offer_recovery(app: &Rc<RefCell<App>>) {
    let Some(dir) = crate::autosave::dir() else { return };
    let Some((file, when)) = crate::autosave::orphans(&dir).into_iter().next() else {
        return;
    };
    let project = match Project::load(&file) {
        Ok(p) => p,
        Err(e) => {
            app.borrow().status(
                format!(
                    "Found an autosave but could not read it ({e}); it was kept at {}",
                    file.display()
                ),
                true,
            );
            return;
        }
    };
    let mins = when.elapsed().map(|d| d.as_secs() / 60).unwrap_or(0);
    let answer = rfd::MessageDialog::new()
        .set_title("Recover unsaved work?")
        .set_description(format!(
            "Yarumi did not close normally. An autosave of \"{}\" from {mins} minute(s) ago was found.

Recover it? Choosing No deletes the autosave.",
            project.name
        ))
        .set_buttons(rfd::MessageButtons::YesNo)
        .show();
    if answer == rfd::MessageDialogResult::Yes {
        let mut a = app.borrow_mut();
        a.load(project, None);
        a.assets_dirty = true; // not saved to a project file yet
        a.write_autosave(); // protected again before the old file goes away
        a.status("Recovered unsaved work — save it to keep it (Ctrl+S)", false);
        if let Some(ui) = a.ui.upgrade() {
            ui.set_workspace(2);
        }
        drop(a);
        app.borrow_mut().refresh();
    }
    crate::autosave::discard(&file);
}

pub fn wire(ui: &MainWindow, app: &Rc<RefCell<App>>) {
    export::wire(ui, app);
    color::wire(ui, app);
    drag::wire(ui, app);
    effects::wire(ui, app);
    manim_studio::wire(ui, app);
    media::wire(ui, app);
    menu::wire(ui, app);
    web::wire(ui, app);
    mixer::wire(ui, app);
    sequences::wire(ui, app);
    keymap::wire(ui, app);
    layout::wire(ui, app);
    motion::wire(ui, app);
    vfx::wire(ui, app);
    nodes::wire(ui, app);
    mask_tool::wire(ui, app);
    subtitles::wire(ui, app);
    params::wire(ui, app);
    quality::wire(ui, app);
    graph::wire(ui, app);
    formula::wire(ui, app);
    shader::wire(ui, app);
    template::wire(ui, app);
    track::wire(ui, app);
    scene::wire(ui, app);
    particles::wire(ui, app);
    hearing::wire(ui, app);
    puppet::wire(ui, app);
    time_fx::wire(ui, app);
    rig::wire(ui, app);
    update::wire(ui, app);
    let a = app.clone();
    ui.on_command(move |c| file_command(&a, &c));
    app.borrow().show_recent(ui);
    let a = app.clone();
    ui.on_open_recent(move |i| {
        let path = usize::try_from(i)
            .ok()
            .and_then(|i| a.borrow().settings.recent.get(i).cloned());
        if let Some(p) = path.filter(|_| confirm_discard(&a)) {
            open_project(&a, &p);
        }
    });
    let a = app.clone();
    ui.on_key(move |text, ctrl, shift, alt| {
        if ctrl {
            let cmd = match text.to_lowercase().as_str() {
                "i" => {
                    import_files(&a);
                    return true;
                }
                "n" => Some("new"),
                "o" => Some("open"),
                "s" if shift => Some("saveas"),
                "s" => Some("save"),
                _ => None,
            };
            if let Some(cmd) = cmd {
                file_command(&a, cmd);
                return true;
            }
        }
        a.borrow_mut().key(&text, ctrl, shift, alt)
    });
    let a = app.clone();
    ui.on_import(move || import_files(&a));
    let a = app.clone();
    ui.on_new_matte(move || a.borrow_mut().new_matte());
    let a = app.clone();
    ui.on_new_title(move || a.borrow_mut().new_title());
    let a = app.clone();
    ui.on_new_adjustment(move || a.borrow_mut().new_adjustment());
    let a = app.clone();
    ui.on_insert_asset(move |i| a.borrow_mut().place_asset(i as usize, PlaceMode::Insert));
    let a = app.clone();
    ui.on_overwrite_asset(move |i| a.borrow_mut().place_asset(i as usize, PlaceMode::Overwrite));
    let a = app.clone();
    ui.on_transport(move |t| a.borrow_mut().transport(&t));
    let a = app.clone();
    ui.on_scrub(move |x| {
        let mut a = a.borrow_mut();
        let f = a.view.frame_at(x as f64);
        let f = a.snap(f, &HashSet::new());
        a.transport.stop();
        a.sync_audio();
        a.playhead = f;
        if let Some(ui) = a.ui.upgrade() {
            a.refresh_time(&ui);
        }
    });
    let a = app.clone();
    ui.on_clip_pressed(move |i, x, shift, ctrl| a.borrow_mut().clip_pressed(i as usize, x as f64, shift, ctrl));
    let a = app.clone();
    ui.on_clip_dragged(move |i, zone, dx, dy| a.borrow_mut().clip_dragged(i as usize, &zone, dx as f64, dy as f64));
    let a = app.clone();
    ui.on_lane_pressed(move |x, y, m| a.borrow_mut().lane_pressed(x as f64, y as f64, m));
    let a = app.clone();
    ui.on_lane_dragged(move |dx, dy| {
        let mut a = a.borrow_mut();
        a.view.scroll_by_px(-dx as f64);
        a.view.scroll_y -= dy as f64;
        a.refresh();
    });
    let a = app.clone();
    ui.on_box_select(move |x0, y0, x1, y1, add| {
        a.borrow_mut()
            .box_select(x0 as f64, y0 as f64, x1 as f64, y1 as f64, add)
    });
    let a = app.clone();
    ui.on_wheel(move |dx, dy, ctrl, shift, x| a.borrow_mut().wheel(dx as f64, dy as f64, ctrl, shift, x as f64));
    let a = app.clone();
    ui.on_track_toggle(move |what, row| a.borrow_mut().track_toggle(&what, row as usize));
    let a = app.clone();
    ui.on_add_track(move |video| {
        let mut a = a.borrow_mut();
        a.exec(EditCommand::AddTrack {
            kind: if video { TrackKind::Video } else { TrackKind::Audio },
        });
        a.refresh();
    });
    let a = app.clone();
    ui.on_viewport_changed(move |w, h| {
        if let Ok(mut a) = a.try_borrow_mut() {
            a.view.lane_w = w as f64;
            a.view.lane_h = h as f64;
            a.refresh();
        }
    });
    let a = app.clone();
    ui.on_set_theme(move |i| a.borrow_mut().set_theme(Some(i as usize), None));
    let a = app.clone();
    ui.on_set_accent(move |i| a.borrow_mut().set_theme(None, Some(i as usize)));

    let a = app.clone();
    ui.window().on_close_requested(move || {
        if confirm_discard(&a) {
            a.borrow_mut().autosave.clear();
            slint::CloseRequestResponse::HideWindow
        } else {
            slint::CloseRequestResponse::KeepWindowShown
        }
    });
}
