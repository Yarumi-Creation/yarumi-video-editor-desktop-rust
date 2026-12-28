//! Versioned project file format (`.yvproj`, JSON) with atomic saves, a backup copy and migrations.
//! The format is documented in docs/PROJECT_FORMAT.md.

mod archive;
mod interchange;
pub use archive::Collected;
pub use interchange::{Imported, left_out, read_edl, read_otio, write_edl, write_otio};

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use yarumi_core::{AssetId, FrameRate, Rational};
use yarumi_media::MediaInfo;
use yarumi_timeline::Sequence;

/// 2 added adjustment layers and blend modes, 3 compositions, layer parenting, mattes, anchor points and null
/// objects, which earlier versions cannot read or would draw wrongly.
pub const FORMAT_VERSION: u32 = 3;
pub const EXTENSION: &str = "yvproj";

#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("could not access {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("project file is damaged or not a Yarumi project: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("project was saved by a newer version of Yarumi (format {found}, this build reads up to {FORMAT_VERSION})")]
    TooNew { found: u32 },
    #[error("project file has no format_version field")]
    MissingVersion,
    #[error("cancelled")]
    Cancelled,
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> ProjectError + '_ {
    move |source| ProjectError::Io {
        path: path.to_path_buf(),
        source,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)] // a project holds few assets; boxing would only add indirection
pub enum AssetSource {
    /// Generated solid colour (RGBA, 8-bit sRGB). Unbounded length.
    ColorMatte { rgba: [u8; 4] },
    /// A file decoded through FFmpeg. The file is never modified.
    Media { path: PathBuf, info: MediaInfo },
    /// Generated text; each clip carries its own text (`Clip::text`). Unbounded length.
    Title {},
    /// Many small pictures that are born, fly and fade; each clip carries its own settings (`Clip::particles`).
    Particles {},
    /// Generated gradient, geometric pattern or noise; each clip carries its own look (`Clip::pattern`).
    Pattern {},
    /// Draws nothing itself: its clips' colour, blur and sharpen settings apply to the picture below them.
    Adjustment {},
    /// Draws nothing: an invisible layer for others to follow.
    Null {},
    /// Draws nothing: how layers in space are seen.
    Camera {},
    /// Draws nothing: lights the layers in space; each clip carries its own kind and colour.
    Light {},
    /// Another sequence of this project used as a clip (nesting); its length is the sequence's length.
    Sequence { id: yarumi_core::SequenceId },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    pub id: AssetId,
    pub name: String,
    pub source: AssetSource,
}

/// A media asset rendered by Manim Studio, with the scene it came from, so it can be edited and re-rendered
/// in place (every clip that uses the asset then shows the new render).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManimLink {
    pub asset: AssetId,
    pub scene: String,
    pub script: String,
    /// Rendered with Manim's 480p15 draft preset rather than the sequence's size and rate.
    pub draft: bool,
    /// Rendered with an alpha channel instead of a background.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub transparent: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub format_version: u32,
    pub name: String,
    pub assets: Vec<Asset>,
    pub sequences: Vec<Sequence>,
    pub active_sequence: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manim_links: Vec<ManimLink>,
    /// What was marked in assets before using them.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub marks: std::collections::BTreeMap<AssetId, Marks>,
    /// Folder of the bin an asset is in, by name; the others are in none.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub folders: std::collections::BTreeMap<AssetId, String>,
}

/// In, Out and markers of an asset, in seconds from its start.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Marks {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<Rational>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<Rational>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Rational>,
}

impl Project {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            format_version: FORMAT_VERSION,
            name: name.into(),
            assets: Vec::new(),
            sequences: vec![Sequence::new("Sequence 01", FrameRate::fps(30), 1920, 1080)],
            active_sequence: 0,
            manim_links: Vec::new(),
            marks: Default::default(),
            folders: Default::default(),
        }
    }

    pub fn manim_link(&self, asset: AssetId) -> Option<&ManimLink> {
        self.manim_links.iter().find(|l| l.asset == asset)
    }

    pub fn asset(&self, id: AssetId) -> Option<&Asset> {
        self.assets.iter().find(|a| a.id == id)
    }

    pub fn sequence(&self, id: yarumi_core::SequenceId) -> Option<&Sequence> {
        self.sequences.iter().find(|s| s.id == id)
    }

    /// True when `seq` contains `target` through nested sequence clips, at any depth (or is it).
    pub fn nests(&self, seq: yarumi_core::SequenceId, target: yarumi_core::SequenceId) -> bool {
        let mut seen = Vec::new();
        let mut todo = vec![seq];
        while let Some(id) = todo.pop() {
            if id == target {
                return true;
            }
            if seen.contains(&id) {
                continue;
            }
            seen.push(id);
            let Some(s) = self.sequence(id) else { continue };
            for c in s.tracks.iter().flat_map(|t| &t.clips) {
                if let Some(Asset {
                    source: AssetSource::Sequence { id: inner },
                    ..
                }) = self.asset(c.asset)
                {
                    todo.push(*inner);
                }
            }
        }
        false
    }

    /// Points a media asset at another file (relink). The replacement must carry the same kinds of
    /// streams and be at least as long, so every clip still finds its source frames; the file itself is
    /// only read.
    pub fn relink(&mut self, id: AssetId, path: PathBuf, info: MediaInfo) -> Result<(), String> {
        let asset = self
            .assets
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or("the asset no longer exists")?;
        let AssetSource::Media { info: old, .. } = &asset.source else {
            return Err("only media files can be relinked".into());
        };
        if old.video.is_some() && info.video.is_none() {
            return Err("the replacement has no video stream".into());
        }
        if old.audio.is_some() && info.audio.is_none() {
            return Err("the replacement has no audio stream".into());
        }
        if let (Some(was), Some(now)) = (old.duration, info.duration)
            && now.to_f64() + 0.01 < was.to_f64()
        {
            return Err(format!(
                "the replacement is shorter ({:.2} s, the original was {:.2} s)",
                now.to_f64(),
                was.to_f64()
            ));
        }
        asset.source = AssetSource::Media { path, info };
        Ok(())
    }

    pub fn to_json(&self) -> Result<String, ProjectError> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    pub fn from_json(text: &str) -> Result<Self, ProjectError> {
        let mut value: serde_json::Value = serde_json::from_str(text)?;
        let found = value
            .get("format_version")
            .and_then(serde_json::Value::as_u64)
            .ok_or(ProjectError::MissingVersion)? as u32;
        if found > FORMAT_VERSION {
            return Err(ProjectError::TooNew { found });
        }
        migrate(&mut value, found);
        let mut p: Project = serde_json::from_value(value)?;
        p.format_version = FORMAT_VERSION;
        for s in &mut p.sequences {
            // A damaged graph could not be drawn; without it the composition shows its layers.
            s.graph = s.graph.take().filter(|g| g.check().is_ok());
        }
        if p.sequences.is_empty() {
            p.sequences
                .push(Sequence::new("Sequence 01", FrameRate::fps(30), 1920, 1080));
        }
        p.active_sequence = p.active_sequence.min(p.sequences.len() - 1);
        Ok(p)
    }

    /// Atomic save: writes `<file>.tmp`, flushes it to disk, keeps the previous file as `<file>.bak`,
    /// then renames the temp file over the target. A crash at any point leaves a readable project.
    /// Files inside the project's folder are stored relative to it, so the folder can be moved as a whole.
    pub fn save(&self, path: &Path) -> Result<(), ProjectError> {
        let mut stored = self.clone();
        if let Some(base) = path.parent().filter(|b| !b.as_os_str().is_empty()) {
            stored.map_paths(|p| archive::relative(p, base));
        }
        let json = stored.to_json()?;
        let tmp = path.with_extension(format!("{EXTENSION}.tmp"));
        {
            let mut f = fs::File::create(&tmp).map_err(io(&tmp))?;
            f.write_all(json.as_bytes()).map_err(io(&tmp))?;
            f.sync_all().map_err(io(&tmp))?;
        }
        if path.exists() {
            let bak = path.with_extension(format!("{EXTENSION}.bak"));
            fs::copy(path, &bak).map_err(io(&bak))?;
        }
        fs::rename(&tmp, path).map_err(io(path))?;
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Self, ProjectError> {
        let text = fs::read_to_string(path).map_err(io(path))?;
        let mut p = Self::from_json(&text)?;
        if let Some(base) = path.parent() {
            p.map_paths(|f| f.is_relative().then(|| base.join(f)));
        }
        Ok(p)
    }
}

/// Upgrades older documents in place. Version 1 is the first format, so there is nothing to migrate yet;
/// each future format bump adds a `if from < N { ... }` step here plus a test with a stored v(N-1) file.
fn migrate(_value: &mut serde_json::Value, _from: u32) {}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_timeline::{Clip, EditCommand, Editor, PlaceMode};

    fn sample() -> Project {
        let mut p = Project::new("Test");
        let asset = Asset {
            id: AssetId::new(),
            name: "Violet".into(),
            source: AssetSource::ColorMatte {
                rgba: [120, 60, 220, 255],
            },
        };
        let mut ed = Editor::new(p.sequences.remove(0));
        let track = ed.sequence().tracks[0].id;
        ed.execute(EditCommand::Place {
            track,
            clip: Clip::new(asset.id, "Violet", 10, 50, None),
            mode: PlaceMode::Overwrite,
        })
        .unwrap();
        p.sequences.push(ed.sequence().clone());
        p.assets.push(asset);
        p
    }

    #[test]
    fn relink_requires_matching_streams_and_length() {
        use yarumi_core::Rational;
        use yarumi_media::{AudioInfo, MediaInfo};
        let info = |secs: i64, audio: bool| MediaInfo {
            container: "wav".into(),
            duration: Some(Rational::new(secs, 1).unwrap()),
            bit_rate: 0,
            video: None,
            audio: audio.then(|| AudioInfo {
                codec: "pcm".into(),
                sample_rate: 48000,
                channels: 2,
            }),
        };
        let mut p = sample();
        let id = AssetId::new();
        p.assets.push(Asset {
            id,
            name: "a".into(),
            source: AssetSource::Media {
                path: "old.wav".into(),
                info: info(10, true),
            },
        });
        assert!(
            p.relink(id, "x.wav".into(), info(10, false))
                .unwrap_err()
                .contains("no audio")
        );
        assert!(
            p.relink(id, "x.wav".into(), info(9, true))
                .unwrap_err()
                .contains("shorter")
        );
        let matte = p.assets[0].id;
        assert!(p.relink(matte, "x.wav".into(), info(10, true)).is_err());
        p.relink(id, "new.wav".into(), info(12, true)).unwrap();
        assert!(
            matches!(&p.asset(id).unwrap().source, AssetSource::Media { path, .. } if path.as_path() == Path::new("new.wav"))
        );
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("yarumi-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn json_roundtrip() {
        let p = sample();
        assert_eq!(Project::from_json(&p.to_json().unwrap()).unwrap(), p);
    }

    #[test]
    fn rejects_newer_and_broken_files() {
        let mut v: serde_json::Value = serde_json::from_str(&sample().to_json().unwrap()).unwrap();
        v["format_version"] = 99.into();
        assert!(matches!(
            Project::from_json(&v.to_string()),
            Err(ProjectError::TooNew { found: 99 })
        ));
        assert!(matches!(Project::from_json("{}"), Err(ProjectError::MissingVersion)));
        assert!(matches!(Project::from_json("not json"), Err(ProjectError::Parse(_))));
    }

    #[test]
    fn save_is_atomic_and_keeps_backup() {
        let dir = temp_dir("save");
        let path = dir.join("p.yvproj");
        let mut p = sample();
        p.save(&path).unwrap();
        assert!(!dir.join("p.yvproj.bak").exists());
        p.name = "Second".into();
        p.save(&path).unwrap();
        assert_eq!(Project::load(&path).unwrap().name, "Second");
        assert_eq!(Project::load(&dir.join("p.yvproj.bak")).unwrap().name, "Test");
        assert!(!dir.join("p.yvproj.tmp").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn clamps_bad_active_sequence() {
        let mut p = sample();
        p.active_sequence = 7;
        assert_eq!(Project::from_json(&p.to_json().unwrap()).unwrap().active_sequence, 0);
    }

    #[test]
    fn nesting_is_followed_through_every_level() {
        use yarumi_timeline::{Clip, Track};
        let mut p = Project::new("n");
        let rate = p.sequences[0].rate;
        p.sequences.push(Sequence::new("B", rate, 1920, 1080));
        p.sequences.push(Sequence::new("C", rate, 1920, 1080));
        let ids: Vec<_> = p.sequences.iter().map(|s| s.id).collect();
        // A contains B, B contains C.
        for (outer, inner) in [(0, 1), (1, 2)] {
            let asset = Asset {
                id: AssetId::new(),
                name: "nest".into(),
                source: AssetSource::Sequence { id: ids[inner] },
            };
            let clip = Clip::new(asset.id, "nest", 0, 10, Some(10));
            p.assets.push(asset);
            let t: &mut Track = &mut p.sequences[outer].tracks[0];
            t.clips.push(clip);
        }
        assert!(p.nests(ids[0], ids[2]));
        assert!(p.nests(ids[1], ids[1]));
        assert!(!p.nests(ids[2], ids[0]));
        assert!(!p.nests(ids[1], ids[0]));
    }

    #[test]
    fn version_1_files_open_and_version_2_round_trips_with_the_new_features() {
        // What 0.1.x wrote: no blend mode on clips, format_version 1.
        let mut v: serde_json::Value = serde_json::from_str(&sample().to_json().unwrap()).unwrap();
        v["format_version"] = 1.into();
        assert!(!v.to_string().contains("blend_mode"));
        let mut p = Project::from_json(&v.to_string()).unwrap();
        assert_eq!(p.format_version, FORMAT_VERSION);

        let id = AssetId::new();
        p.assets.push(Asset {
            id,
            name: "Adjustment".into(),
            source: AssetSource::Adjustment {},
        });
        let mut c = Clip::new(id, "Adjustment", 0, 10, None);
        c.blend_mode = yarumi_timeline::BlendMode::Multiply;
        let t = p.sequences[0]
            .tracks
            .iter_mut()
            .find(|t| t.kind == yarumi_timeline::TrackKind::Video && t.clips.is_empty())
            .unwrap();
        t.clips.push(c);
        assert_eq!(Project::from_json(&p.to_json().unwrap()).unwrap(), p);

        // A composition with a null parent, a matte and an anchor.
        let mut s = Sequence::composition("Comp 01", FrameRate::fps(24), 640, 360, 48);
        let null = AssetId::new();
        p.assets.push(Asset {
            id: null,
            name: "Null".into(),
            source: AssetSource::Null {},
        });
        let mut clips = [id, null, id].map(|a| Clip::new(a, "layer", 0, 48, None));
        clips[0].layer.parent = Some(clips[1].id);
        clips[0].layer.matte = Some(yarumi_timeline::Matte {
            layer: clips[2].id,
            mode: yarumi_timeline::MatteMode::Luma,
        });
        clips[0].params.anchor_x.value = 12.0;
        for c in clips {
            let t = s.push_track(yarumi_timeline::TrackKind::Video);
            let t = s.track_index(t).unwrap();
            s.tracks[t].clips.push(c);
        }
        let mut g = yarumi_timeline::NodeGraph::from_layers(&s, |_| false);
        g.add(
            yarumi_timeline::NodeKind::Merge(yarumi_timeline::BlendMode::Screen),
            [5.0, 6.0],
        );
        s.graph = Some(g);
        p.sequences.push(s);
        assert_eq!(Project::from_json(&p.to_json().unwrap()).unwrap(), p);

        // A graph that runs in a circle is dropped, not followed.
        let g = p.sequences.last_mut().unwrap().graph.as_mut().unwrap();
        g.nodes[0].inputs[0] = Some(g.nodes[0].id);
        let back = Project::from_json(&p.to_json().unwrap()).unwrap();
        assert!(back.sequences.last().unwrap().graph.is_none());
    }
}
