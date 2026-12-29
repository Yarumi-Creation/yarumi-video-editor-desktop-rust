//! Theme palettes and the persisted user settings that select them.

use serde::{Deserialize, Serialize};
use slint::{Color, ComponentHandle};
use std::path::PathBuf;
use yarumi_ui::{MainWindow, Theme};

pub struct Palette {
    pub name: &'static str,
    bg: u32,
    panel: u32,
    panel_alt: u32,
    raised: u32,
    border: u32,
    text: u32,
    text_dim: u32,
    text_faint: u32,
}

pub const THEMES: [Palette; 3] = [
    Palette {
        name: "AMOLED",
        bg: 0x000000,
        panel: 0x050407,
        panel_alt: 0x0c0a11,
        raised: 0x14111b,
        border: 0x1d1928,
        text: 0xe7e3f0,
        text_dim: 0x8b8499,
        text_faint: 0x4f4a5c,
    },
    Palette {
        name: "Dark",
        bg: 0x111015,
        panel: 0x18161e,
        panel_alt: 0x1f1c27,
        raised: 0x29252f,
        border: 0x2f2a39,
        text: 0xe7e3f0,
        text_dim: 0x9690a3,
        text_faint: 0x5c5669,
    },
    Palette {
        name: "Light",
        bg: 0xf3f1f6,
        panel: 0xffffff,
        panel_alt: 0xebe8f0,
        raised: 0xdfdae7,
        border: 0xcdc6d9,
        text: 0x1b1724,
        text_dim: 0x5a5366,
        text_faint: 0x9a93a6,
    },
];

pub const ACCENTS: [(&str, u32); 5] = [
    ("Violet", 0x8b5cf6),
    ("Purple", 0xa855f7),
    ("Indigo", 0x6366f1),
    ("Magenta", 0xd946ef),
    ("Blue", 0x3b82f6),
];

pub fn rgb(hex: u32) -> Color {
    Color::from_rgb_u8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

fn mix(a: u32, b: u32, t: f32) -> Color {
    let ch = |hex: u32, s: u32| ((hex >> s) & 0xff) as f32;
    let m = |s| (ch(a, s) * (1.0 - t) + ch(b, s) * t).round() as u8;
    Color::from_rgb_u8(m(16), m(8), m(0))
}

pub fn apply(ui: &MainWindow, theme: usize, accent: usize) {
    let p = &THEMES[theme.min(THEMES.len() - 1)];
    let a = ACCENTS[accent.min(ACCENTS.len() - 1)].1;
    let light = p.name == "Light";
    let g = ui.global::<Theme>();
    g.set_bg(rgb(p.bg));
    g.set_panel(rgb(p.panel));
    g.set_panel_alt(rgb(p.panel_alt));
    g.set_raised(rgb(p.raised));
    g.set_border(rgb(p.border));
    g.set_text(rgb(p.text));
    g.set_text_dim(rgb(p.text_dim));
    g.set_text_faint(rgb(p.text_faint));
    g.set_accent(rgb(a));
    g.set_accent_dim(mix(a, p.bg, if light { 0.55 } else { 0.6 }));
    g.set_video_clip(mix(a, p.bg, if light { 0.3 } else { 0.45 }));
    g.set_audio_clip(mix(0x2a9d8f, p.bg, if light { 0.3 } else { 0.5 }));
    g.set_playhead(mix(a, if light { 0x000000 } else { 0xffffff }, 0.45));
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub theme: usize,
    pub accent: usize,
    /// Remapped single-key shortcuts: action id → key (only the ones changed from the default).
    #[serde(default)]
    pub shortcuts: std::collections::BTreeMap<String, String>,
    /// Saved title looks (motion templates): name → font, size, weight, colour and alignment.
    #[serde(default)]
    pub title_looks: std::collections::BTreeMap<String, yarumi_timeline::TextStyle>,
    /// Editing workspace panel sizes; `None` = defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<PanelLayout>,
    /// Saved panel layouts: name → sizes.
    #[serde(default)]
    pub layouts: std::collections::BTreeMap<String, PanelLayout>,
    /// whisper.cpp model file for transcription, as last picked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whisper_model: Option<std::path::PathBuf>,
    /// Python interpreter picked for Manim Studio (or the environment it set up).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manim_python: Option<std::path::PathBuf>,
    /// Where videos from the web are saved, and the quality last chosen for them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_folder: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_quality: Option<usize>,
    /// Output device by name; `None` = the system's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_device: Option<String>,
    /// No sound while the playhead is dragged or stepped.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub silent_scrub: bool,
    /// Device to record from, likewise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_input: Option<String>,
    /// Projects opened or saved last, newest first.
    #[serde(default)]
    pub recent: Vec<PathBuf>,
    #[serde(default)]
    pub preview_quality: crate::app::quality::Quality,
    #[serde(default)]
    pub no_update_check: bool,
    /// When GitHub was last asked for the latest version (Unix seconds), and its answer.
    #[serde(default)]
    pub update_checked: u64,
    #[serde(default)]
    pub latest_version: String,
}

/// Bin and Inspector widths (logical pixels) and the timeline's share of the window height.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PanelLayout {
    pub bin: f32,
    pub inspector: f32,
    pub timeline: f32,
}

impl Default for PanelLayout {
    fn default() -> Self {
        Self {
            bin: 280.0,
            inspector: 300.0,
            timeline: 0.45,
        }
    }
}

impl PanelLayout {
    /// Within the splitters' limits, so a hand-edited settings file cannot hide a panel.
    pub fn clamped(self) -> Self {
        Self {
            bin: self.bin.clamp(160.0, 640.0),
            inspector: self.inspector.clamp(220.0, 640.0),
            timeline: self.timeline.clamp(0.2, 0.8),
        }
    }
}

fn settings_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "Yarumi", "Yarumi").map(|d| d.config_dir().join("settings.json"))
}

/// Projects listed on the Home page.
const RECENT: usize = 8;

impl Settings {
    pub fn add_recent(&mut self, path: PathBuf) {
        self.recent.retain(|p| *p != path);
        self.recent.insert(0, path);
        self.recent.truncate(RECENT);
    }

    pub fn load() -> Self {
        settings_path().map_or_else(Self::default, |p| Self::load_from(&p))
    }

    fn load_from(path: &std::path::Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                tracing::warn!("ignoring unreadable settings {}: {e}", path.display());
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let path = settings_path().ok_or_else(|| anyhow::anyhow!("no user config directory on this system"))?;
        self.save_to(&path)
    }

    fn save_to(&self, path: &std::path::Path) -> anyhow::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Settings;

    #[test]
    fn settings_round_trip_and_tolerate_damage() {
        let dir = std::env::temp_dir().join(format!("yarumi-settings-test-{}", std::process::id()));
        let path = dir.join("settings.json");
        let mut s = Settings {
            theme: 2,
            accent: 3,
            ..Settings::default()
        };
        s.shortcuts.insert("tool.mask".into(), "shift+k".into());
        s.layout = Some(super::PanelLayout {
            bin: 400.0,
            inspector: 250.0,
            timeline: 0.6,
        });
        s.layouts.insert("wide".into(), super::PanelLayout::default());
        s.save_to(&path).unwrap();
        let back = Settings::load_from(&path);
        assert_eq!((back.theme, back.accent), (2, 3));
        assert_eq!(back.shortcuts.get("tool.mask").map(String::as_str), Some("shift+k"));
        assert_eq!((back.layout, back.layouts.len()), (s.layout, 1));
        // A hand-edited size outside the splitter limits cannot hide a panel.
        let tiny = super::PanelLayout {
            bin: 0.0,
            inspector: 9_999.0,
            timeline: -5.0,
        };
        assert_eq!(
            (tiny.clamped().bin, tiny.clamped().inspector, tiny.clamped().timeline),
            (160.0, 640.0, 0.2)
        );
        // A damaged or missing file falls back to defaults instead of failing start-up.
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(Settings::load_from(&path).theme, 0);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(Settings::load_from(&path).accent, 0);
    }

    #[test]
    fn recent_projects_are_newest_first_without_repeats() {
        let mut s = Settings::default();
        for n in (0..10).chain([5]) {
            s.add_recent(format!("{n}.yvproj").into());
        }
        let names: Vec<_> = s.recent.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        assert_eq!(names.len(), super::RECENT);
        assert_eq!(names[..3], ["5.yvproj", "9.yvproj", "8.yvproj"]);
        // Settings written by 0.1.x have neither recent projects nor a preview quality.
        let old: Settings = serde_json::from_str(r#"{"theme":0,"accent":0}"#).unwrap();
        assert!(old.recent.is_empty());
    }
}
