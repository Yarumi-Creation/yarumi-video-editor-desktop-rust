//! Timeline interchange for other editors: CMX 3600 EDL (one video and up to two audio tracks, cuts
//! and speed changes) and OpenTimelineIO JSON (every track, gaps, dissolves, speed), written from and
//! read into a project. Media files are only named (and probed on import), never copied or changed.

use crate::{Asset, AssetSource, Project};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use yarumi_core::{AssetId, FrameRate, format_timecode, parse_timecode};
use yarumi_media::MediaInfo;
use yarumi_timeline::{Clip, Sequence, TrackKind};

/// Where a clip's media frames come from: start and end (exclusive) in media frames at the sequence
/// rate, in playback direction order (`start > end` when reversed).
fn media_range(c: &Clip) -> (f64, f64) {
    let (a, b) = (
        c.source_in as f64 * c.speed,
        (c.source_in + c.duration) as f64 * c.speed,
    );
    match c.source_len {
        Some(len) if c.reversed => {
            let len = len as f64 * c.speed;
            (len - a, len - b)
        }
        _ => (a, b),
    }
}

/// `file://` URL of a local path, with the characters URLs reserve escaped.
fn file_url(path: &std::path::Path) -> String {
    let p = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from(if p.starts_with('/') { "file://" } else { "file:///" });
    for ch in p.chars() {
        match ch {
            '%' => out += "%25",
            ' ' => out += "%20",
            '#' => out += "%23",
            '?' => out += "%3F",
            c => out.push(c),
        }
    }
    out
}

/// CMX 3600 EDL of `seq`: its first video track (V) and first two audio tracks (A, A2). Events are
/// cuts; speed changes add an M2 line. Reels are `AX` with the file named in comments; mattes and
/// titles use the `BL` (black) reel. Dissolves and wipes are written as cuts (noted in a comment).
pub fn write_edl(project: &Project, seq: &Sequence) -> String {
    let rate = seq.rate;
    let fps = rate.to_f64();
    let tc = |f: i64| format_timecode(f, rate).replace(';', ":");
    let drop = rate.is_drop_frame_rate();
    let mut out = format!(
        "TITLE: {}\nFCM: {}\n",
        seq.name.replace(['\r', '\n'], " "),
        if drop { "DROP FRAME" } else { "NON-DROP FRAME" }
    );
    let video = seq
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Video)
        .take(1)
        .map(|t| (t, "V"));
    let audio = seq
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio)
        .take(2)
        .zip(["A", "A2"]);
    let mut events: Vec<(i64, &str, &Clip)> = video
        .chain(audio)
        .flat_map(|(t, ch)| t.clips.iter().filter(|c| c.enabled).map(move |c| (c.start, ch, c)))
        .collect();
    events.sort_by_key(|(start, ch, _)| (*start, *ch != "V"));
    for (n, (_, ch, c)) in events.iter().enumerate() {
        let n = n + 1;
        let source = project.asset(c.asset).map(|a| &a.source);
        let reel = match source {
            Some(AssetSource::Media { .. }) | Some(AssetSource::Sequence { .. }) => "AX",
            _ => "BL",
        };
        let (a, b) = media_range(c);
        let (src_in, src_out) = if a <= b { (a, b) } else { (b, a) };
        let src_in = src_in.round() as i64;
        let src_out = (src_out.round() as i64).max(src_in + 1);
        out += &format!(
            "\n{n:03}  {reel:<8} {ch:<5} C        {} {} {} {}\n",
            tc(src_in),
            tc(src_out),
            tc(c.start),
            tc(c.end())
        );
        let speed = if c.reversed { -c.speed } else { c.speed };
        if speed != 1.0 {
            out += &format!("M2   {reel:<8} {:>05.1}                {}\n", speed * fps, tc(src_in));
        }
        out += &format!("* FROM CLIP NAME: {}\n", c.name.replace(['\r', '\n'], " "));
        match source {
            Some(AssetSource::Media { path, .. }) => out += &format!("* SOURCE FILE: {}\n", path.display()),
            Some(AssetSource::Sequence { .. }) => out += "* NESTED SEQUENCE\n",
            Some(AssetSource::Title {}) => out += &format!("* TITLE: {}\n", c.text.replace(['\r', '\n'], " ")),
            Some(AssetSource::Adjustment {}) => out += "* ADJUSTMENT LAYER\n",
            Some(AssetSource::Null {}) => out += "* NULL OBJECT\n",
            Some(AssetSource::Pattern {}) => out += "* GENERATED PATTERN\n",
            Some(AssetSource::Particles {}) => out += "* PARTICLES\n",
            Some(AssetSource::Camera {}) => out += "* CAMERA\n",
            Some(AssetSource::Light {}) => out += "* LIGHT\n",
            _ => out += "* GENERATED COLOUR MATTE\n",
        }
        if c.dissolve_in > 0 {
            out += &format!(
                "* {} OF {} FRAMES WRITTEN AS A CUT\n",
                c.transition.name().to_uppercase(),
                c.dissolve_in
            );
        }
    }
    out
}

fn rt(frames: f64, fps: f64) -> Value {
    json!({ "OTIO_SCHEMA": "RationalTime.1", "rate": fps, "value": frames })
}

fn range(start: f64, len: f64, fps: f64) -> Value {
    json!({ "OTIO_SCHEMA": "TimeRange.1", "start_time": rt(start, fps), "duration": rt(len, fps) })
}

/// OpenTimelineIO (`.otio`) JSON of `seq`: every track bottom-up with gaps, clips referencing their
/// files, cross dissolves and other transitions as `Transition.1` centred on the cut, and speed as a
/// `LinearTimeWarp` (negative when reversed). Mattes and titles are generator references.
pub fn write_otio(project: &Project, seq: &Sequence) -> String {
    let fps = seq.rate.to_f64();
    let tracks: Vec<Value> = seq
        .tracks
        .iter()
        .map(|t| {
            let mut clips: Vec<&Clip> = t.clips.iter().collect();
            clips.sort_by_key(|c| c.start);
            let mut children = Vec::new();
            let mut at = 0;
            for c in clips {
                if c.start > at {
                    children.push(json!({
                        "OTIO_SCHEMA": "Gap.1", "name": "", "source_range": range(0.0, (c.start - at) as f64, fps),
                        "effects": [], "markers": [], "metadata": {}
                    }));
                } else if c.dissolve_in > 0 && c.start == at && !children.is_empty() {
                    let half = c.dissolve_in / 2;
                    children.push(json!({
                        "OTIO_SCHEMA": "Transition.1", "name": c.transition.name(),
                        "transition_type": if c.transition == yarumi_timeline::Transition::CrossDissolve { "SMPTE_Dissolve" } else { "Custom_Transition" },
                        "in_offset": rt(half as f64, fps), "out_offset": rt((c.dissolve_in - half) as f64, fps),
                        "metadata": { "yarumi": { "transition": c.transition } }
                    }));
                }
                let numbered = |p: &Path| yarumi_media::Numbered::parse(p);
                let reference = match project.asset(c.asset).map(|a| &a.source) {
                    Some(AssetSource::Media { path, .. }) if let Some(n) = numbered(path) => json!({
                        "OTIO_SCHEMA": "ImageSequenceReference.1", "target_url_base": file_url(&n.dir) + "/",
                        "name_prefix": n.prefix, "name_suffix": n.extension, "start_frame": n.first, "frame_step": 1,
                        "rate": n.rate.to_f64(), "frame_zero_padding": n.digits, "missing_frame_policy": "error",
                        "available_range": range(0.0, (n.last - n.first + 1) as f64, n.rate.to_f64()), "metadata": {}
                    }),
                    Some(AssetSource::Media { path, .. }) => json!({
                        "OTIO_SCHEMA": "ExternalReference.1", "target_url": file_url(path),
                        "available_range": c.source_len.map(|l| range(0.0, l as f64 * c.speed, fps)),
                        "metadata": {}
                    }),
                    Some(AssetSource::ColorMatte { rgba }) => json!({
                        "OTIO_SCHEMA": "GeneratorReference.1", "name": "", "generator_kind": "SolidColor",
                        "parameters": { "color": rgba }, "available_range": null, "metadata": {}
                    }),
                    Some(AssetSource::Title {}) => json!({
                        "OTIO_SCHEMA": "GeneratorReference.1", "name": "", "generator_kind": "Title",
                        "parameters": { "text": c.text }, "available_range": null, "metadata": {}
                    }),
                    Some(AssetSource::Pattern {}) => json!({
                        "OTIO_SCHEMA": "GeneratorReference.1", "name": "", "generator_kind": "Pattern",
                        "parameters": { "pattern": c.pattern }, "available_range": null, "metadata": {}
                    }),
                    Some(AssetSource::Adjustment {}) => json!({
                        "OTIO_SCHEMA": "GeneratorReference.1", "name": "", "generator_kind": "Adjustment",
                        "parameters": {}, "available_range": null, "metadata": {}
                    }),
                    _ => json!({ "OTIO_SCHEMA": "MissingReference.1", "name": "", "available_range": null, "metadata": {} }),
                };
                let (a, b) = media_range(c);
                let effects: Vec<Value> = if c.speed != 1.0 || c.reversed {
                    let scalar = if c.reversed { -c.speed } else { c.speed };
                    vec![json!({
                        "OTIO_SCHEMA": "LinearTimeWarp.1", "name": "", "effect_name": "LinearTimeWarp",
                        "time_scalar": scalar, "metadata": {}
                    })]
                } else {
                    Vec::new()
                };
                children.push(json!({
                    "OTIO_SCHEMA": "Clip.2", "name": c.name,
                    "source_range": range(a.min(b).round(), c.duration as f64, fps),
                    "media_references": { "DEFAULT_MEDIA": reference },
                    "active_media_reference_key": "DEFAULT_MEDIA",
                    "effects": effects, "markers": [], "enabled": c.enabled, "metadata": {}
                }));
                at = c.end();
            }
            json!({
                "OTIO_SCHEMA": "Track.1", "name": t.name,
                "kind": if t.kind == TrackKind::Video { "Video" } else { "Audio" },
                "source_range": null, "children": children, "effects": [], "markers": [],
                "enabled": !(t.hidden || t.muted), "metadata": {}
            })
        })
        .collect();
    let timeline = json!({
        "OTIO_SCHEMA": "Timeline.1", "name": seq.name, "global_start_time": null,
        "tracks": {
            "OTIO_SCHEMA": "Stack.1", "name": "tracks", "source_range": null, "children": tracks,
            "effects": [], "markers": [], "enabled": true, "metadata": {}
        },
        "metadata": { "yarumi": { "width": seq.width, "height": seq.height } }
    });
    serde_json::to_string_pretty(&timeline).expect("JSON values serialize")
}

/// What clips of `seq` hold that an OTIO file (or, with `edl`, an EDL) cannot carry, in plain words.
pub fn left_out(project: &Project, seq: &Sequence, edl: bool) -> Vec<&'static str> {
    // Field of a clip in the project file, whether only an EDL loses it, and its name for people.
    const FIELDS: [(&str, bool, &str); 23] = [
        ("params", false, "position, size, opacity, volume and keyframes"),
        ("effects", false, "effects"),
        ("lut", false, "colour"),
        ("key", false, "keying"),
        ("wheels", false, "colour"),
        ("curves", false, "colour"),
        ("mask", false, "masks"),
        ("masks", false, "masks"),
        ("blend", false, "frame blending"),
        ("blend_mode", false, "blend modes"),
        ("style", false, "title looks"),
        ("angle", false, "multicam angles"),
        ("layer", false, "layer settings"),
        ("fill", false, "layer colours"),
        ("settings", false, "template settings"),
        ("trackers", false, "motion tracks"),
        ("puppet", false, "puppet pins"),
        ("sound", false, "measured sound"),
        ("particles", false, "particles"),
        ("text", true, "title texts"),
        ("pattern", true, "patterns"),
        ("dissolve_in", true, "transitions"),
        ("transition", true, "transitions"),
    ];
    let mut out = Vec::new();
    let mut add = |what: &'static str| {
        if !out.contains(&what) {
            out.push(what);
        }
    };
    let clips = || seq.tracks.iter().flat_map(|t| &t.clips);
    let source = |c: &Clip| project.asset(c.asset).map(|a| &a.source);
    if clips().any(|c| matches!(source(c), Some(AssetSource::Sequence { .. }))) {
        add("what is inside compositions and nested sequences");
    }
    if seq.graph.as_ref().is_some_and(|g| g.on) {
        add("the node graph");
    }
    if seq.comp.is_some_and(|c| c.background[3] > 0) {
        add("the background");
    }
    let count = |kind| {
        seq.tracks
            .iter()
            .filter(|t| t.kind == kind && !t.clips.is_empty())
            .count()
    };
    if edl && (count(TrackKind::Video) > 1 || count(TrackKind::Audio) > 2) {
        add("tracks above V1 and A2");
    }
    for c in clips() {
        if let Ok(Value::Object(fields)) = serde_json::to_value(c) {
            for (_, _, what) in FIELDS
                .iter()
                .filter(|(f, only, _)| (edl || !only) && fields.contains_key(*f))
            {
                add(what);
            }
        }
    }
    out
}

/// A timeline read from another editor: the new sequence, the assets it adds to the project, and what
/// could not be brought over.
pub struct Imported {
    pub sequence: Sequence,
    pub assets: Vec<Asset>,
    pub warnings: Vec<String>,
}

/// Builds assets and clips while importing: reuses the project's media assets for the same file and
/// probes new files once.
struct Builder<'a, P: FnMut(&Path) -> Option<MediaInfo>> {
    project: &'a Project,
    probe: P,
    seq: Sequence,
    assets: Vec<Asset>,
    warnings: Vec<String>,
    black: Option<AssetId>,
}

impl<P: FnMut(&Path) -> Option<MediaInfo>> Builder<'_, P> {
    /// Media asset for `path` and its length in sequence frames at normal speed.
    fn media(&mut self, path: &Path) -> Option<(AssetId, Option<i64>)> {
        let rate = self.seq.rate;
        let len = |info: &MediaInfo| match &info.video {
            Some(v) if v.still => None,
            _ => info.duration.map(|d| rate.seconds_to_frame(d)),
        };
        for a in self.project.assets.iter().chain(&self.assets) {
            if let AssetSource::Media { path: p, info } = &a.source
                && p == path
            {
                return Some((a.id, len(info)));
            }
        }
        let Some(info) = (self.probe)(path) else {
            self.warnings.push(format!(
                "{} could not be opened; its clips were left out",
                path.display()
            ));
            return None;
        };
        let l = len(&info);
        let asset = Asset {
            id: AssetId::new(),
            name: path
                .file_name()
                .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned()),
            source: AssetSource::Media {
                path: path.to_path_buf(),
                info,
            },
        };
        let id = asset.id;
        self.assets.push(asset);
        Some((id, l))
    }

    fn generated(&mut self, name: &str, source: AssetSource) -> AssetId {
        let asset = Asset {
            id: AssetId::new(),
            name: name.into(),
            source,
        };
        let id = asset.id;
        self.assets.push(asset);
        id
    }

    fn black(&mut self) -> AssetId {
        if let Some(id) = self.black {
            return id;
        }
        let id = self.generated("Black", AssetSource::ColorMatte { rgba: [0, 0, 0, 255] });
        self.black = Some(id);
        id
    }

    /// The `n`th track of `kind` (0-based), adding tracks as needed.
    fn track(&mut self, kind: TrackKind, n: usize) -> usize {
        loop {
            let found: Vec<usize> = (0..self.seq.tracks.len())
                .filter(|&i| self.seq.tracks[i].kind == kind)
                .collect();
            if let Some(&i) = found.get(n) {
                return i;
            }
            self.seq.push_track(kind);
        }
    }

    /// Places a clip of `asset` playing `duration` frames at `speed` (negative: reversed) from the media
    /// range starting at `media_low` (the lowest media frame used, at the sequence rate, as both formats
    /// write it).
    #[allow(clippy::too_many_arguments)] // one call per format
    fn place(
        &mut self,
        track: usize,
        asset: AssetId,
        len: Option<i64>,
        name: &str,
        start: i64,
        duration: i64,
        media_low: f64,
        speed: f64,
    ) -> usize {
        let s = speed.abs().clamp(0.1, 10.0);
        let source_len = len.map(|l| ((l as f64) / s).floor() as i64);
        let mut c = Clip::new(asset, name, start, duration.max(1), source_len);
        c.speed = s;
        c.reversed = speed < 0.0 && source_len.is_some();
        // The first media frame played: the top of the range when reversed.
        let first = if speed < 0.0 {
            media_low + duration as f64 * s
        } else {
            media_low
        };
        let retimed = (first / s).round() as i64;
        c.source_in = match source_len {
            // Reversed: `source_in` counts from the media's end; media_start is the first frame played.
            Some(l) if c.reversed => (l - retimed).clamp(0, (l - c.duration).max(0)),
            Some(l) => retimed.clamp(0, (l - c.duration).max(0)),
            None => 0,
        };
        let clips = &mut self.seq.tracks[track].clips;
        clips.push(c);
        clips.len() - 1
    }

    fn finish(mut self) -> Imported {
        for t in &mut self.seq.tracks {
            t.clips.sort_by_key(|c| c.start);
        }
        Imported {
            sequence: self.seq,
            assets: self.assets,
            warnings: self.warnings,
        }
    }
}

/// Local path of a `file://` URL (or a plain path), with `%XX` escapes decoded.
fn url_path(url: &str) -> PathBuf {
    let rest = url.strip_prefix("file://").unwrap_or(url);
    // file:///C:/x → C:/x on Windows-style paths; file:///home/x keeps its slash.
    let rest = match rest.strip_prefix('/') {
        Some(r) if r.as_bytes().get(1) == Some(&b':') => r,
        _ => rest,
    };
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(b) = rest.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    PathBuf::from(String::from_utf8_lossy(&out).into_owned())
}

/// The pictures an OTIO image sequence reference names, when none are left out between them.
fn numbered(r: &Value) -> Option<PathBuf> {
    let text = |k: &str| r[k].as_str();
    let first = u32::try_from(r["start_frame"].as_i64()?).ok()?;
    let count = r["available_range"]["duration"]["value"].as_f64()?.round();
    let n = yarumi_media::Numbered {
        dir: url_path(text("target_url_base")?.trim_end_matches('/')),
        prefix: text("name_prefix")?.into(),
        first,
        last: first.checked_add((count as u32).checked_sub(1)?)?,
        digits: r["frame_zero_padding"].as_u64()?.min(9) as usize,
        extension: text("name_suffix")?.into(),
        rate: rate_of(r["rate"].as_f64()?)?,
    };
    // Read back, so that only a path that can be opened is made.
    (r["frame_step"].as_i64() == Some(1)).then_some(())?;
    Some(yarumi_media::Numbered::parse(&n.path())?.path())
}

/// Frame rate for an OTIO rate number: NTSC rates (29.97, 23.976, 59.94) as exact x/1001.
fn rate_of(fps: f64) -> Option<FrameRate> {
    if !(fps.is_finite() && fps > 0.0) {
        return None;
    }
    let ntsc = (fps * 1.001).round();
    if (ntsc / 1.001 - fps).abs() < 0.005 && (fps - fps.round()).abs() > 0.005 {
        return Some(FrameRate::ntsc(ntsc as i64));
    }
    if (fps - fps.round()).abs() < 1e-6 {
        return Some(FrameRate::fps(fps.round() as i64));
    }
    FrameRate::new((fps * 1000.0).round() as i64, 1000).ok()
}

/// Reads an OpenTimelineIO JSON timeline (`Timeline.1` with `Track.1` children of clips, gaps and
/// transitions). Media references become media assets (probed with `probe`; files that cannot be opened
/// are reported and left out), solid colours become mattes, titles become title clips, linear time warps
/// set the speed. Nested stacks, other effects and markers are reported and skipped.
pub fn read_otio(
    text: &str,
    project: &Project,
    probe: impl FnMut(&Path) -> Option<MediaInfo>,
) -> Result<Imported, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("not OpenTimelineIO JSON: {e}"))?;
    if !v["OTIO_SCHEMA"].as_str().is_some_and(|s| s.starts_with("Timeline.")) {
        return Err("not an OpenTimelineIO timeline (no Timeline schema at the top)".into());
    }
    let tracks = v["tracks"]["children"].as_array().ok_or("the timeline has no tracks")?;
    // The first rate found sets the sequence rate. Media has rates of its own, so it is asked last.
    fn first_rate(v: &Value, media: bool) -> Option<f64> {
        if v["OTIO_SCHEMA"]
            .as_str()
            .is_some_and(|s| s.starts_with("RationalTime."))
        {
            return v["rate"].as_f64();
        }
        match v {
            Value::Array(a) => a.iter().find_map(|v| first_rate(v, media)),
            Value::Object(o) => {
                let asked = o.iter().filter(|(k, _)| media || !k.starts_with("media_reference"));
                asked.map(|(_, v)| v).find_map(|v| first_rate(v, media))
            }
            _ => None,
        }
    }
    let stack = &v["tracks"];
    let fps = first_rate(stack, false)
        .or_else(|| first_rate(stack, true))
        .unwrap_or(25.0);
    let rate = rate_of(fps).ok_or("the timeline's frame rate is not usable")?;
    let (w, h) = (
        v["metadata"]["yarumi"]["width"].as_u64().unwrap_or(1920) as u32,
        v["metadata"]["yarumi"]["height"].as_u64().unwrap_or(1080) as u32,
    );
    let mut seq = Sequence::new(v["name"].as_str().unwrap_or("Imported timeline"), rate, w, h);
    for t in &mut seq.tracks {
        t.clips.clear();
    }
    let mut b = Builder {
        project,
        probe,
        seq,
        assets: Vec::new(),
        warnings: Vec::new(),
        black: None,
    };
    // RationalTime value converted to sequence frames.
    let frames = |t: &Value| -> f64 {
        let (val, r) = (t["value"].as_f64().unwrap_or(0.0), t["rate"].as_f64().unwrap_or(fps));
        if r > 0.0 { val * fps / r } else { val }
    };
    let (mut nv, mut na) = (0, 0);
    for t in tracks {
        let kind = if t["kind"] == "Audio" {
            TrackKind::Audio
        } else {
            TrackKind::Video
        };
        let n = if kind == TrackKind::Video { &mut nv } else { &mut na };
        let ti = b.track(kind, *n);
        *n += 1;
        let mut at = 0i64;
        let mut dissolve = 0i64;
        for c in t["children"].as_array().map_or(&[][..], |a| a.as_slice()) {
            let schema = c["OTIO_SCHEMA"].as_str().unwrap_or("");
            let dur = frames(&c["source_range"]["duration"]).round() as i64;
            if schema.starts_with("Gap.") {
                at += dur;
            } else if schema.starts_with("Transition.") {
                dissolve = (frames(&c["in_offset"]) + frames(&c["out_offset"])).round() as i64;
            } else if schema.starts_with("Clip.") {
                let name = c["name"].as_str().unwrap_or("clip").to_string();
                let r = if schema == "Clip.1" {
                    &c["media_reference"]
                } else {
                    let key = c["active_media_reference_key"].as_str().unwrap_or("DEFAULT_MEDIA");
                    &c["media_references"][key]
                };
                let rs = r["OTIO_SCHEMA"].as_str().unwrap_or("");
                let speed = c["effects"]
                    .as_array()
                    .and_then(|e| {
                        e.iter().find(|e| {
                            e["OTIO_SCHEMA"]
                                .as_str()
                                .is_some_and(|s| s.starts_with("LinearTimeWarp."))
                        })
                    })
                    .and_then(|e| e["time_scalar"].as_f64())
                    .filter(|s| *s != 0.0)
                    .unwrap_or(1.0);
                if c["effects"].as_array().is_some_and(|e| {
                    e.iter().any(|e| {
                        !e["OTIO_SCHEMA"]
                            .as_str()
                            .is_some_and(|s| s.starts_with("LinearTimeWarp."))
                    })
                }) {
                    b.warnings
                        .push(format!("{name}: effects other than speed were skipped"));
                }
                let pictures = numbered(r).filter(|_| rs.starts_with("ImageSequenceReference."));
                let target = if rs.starts_with("ExternalReference.") || pictures.is_some() {
                    let path = pictures.unwrap_or_else(|| url_path(r["target_url"].as_str().unwrap_or("")));
                    b.media(&path)
                } else if rs.starts_with("GeneratorReference.") && r["generator_kind"] == "SolidColor" {
                    let rgba = r["parameters"]["color"]
                        .as_array()
                        .filter(|a| a.len() >= 3)
                        .map(|a| {
                            let ch = |i: usize| {
                                a.get(i).and_then(Value::as_f64).map_or(255, |v| {
                                    if v <= 1.0 && a.iter().all(|x| x.as_f64().is_some_and(|x| x <= 1.0)) {
                                        (v * 255.0).round() as u8
                                    } else {
                                        v.clamp(0.0, 255.0) as u8
                                    }
                                })
                            };
                            [ch(0), ch(1), ch(2), ch(3)]
                        })
                        .unwrap_or([0, 0, 0, 255]);
                    Some((b.generated(&name, AssetSource::ColorMatte { rgba }), None))
                } else if rs.starts_with("GeneratorReference.") && r["generator_kind"] == "Title" {
                    Some((b.generated(&name, AssetSource::Title {}), None))
                } else if rs.starts_with("GeneratorReference.") && r["generator_kind"] == "Pattern" {
                    Some((b.generated(&name, AssetSource::Pattern {}), None))
                } else if rs.starts_with("GeneratorReference.") && r["generator_kind"] == "Adjustment" {
                    Some((b.generated(&name, AssetSource::Adjustment {}), None))
                } else {
                    b.warnings
                        .push(format!("{name}: no media file is referenced; left out"));
                    None
                };
                if let Some((asset, len)) = target {
                    let media_start = frames(&c["source_range"]["start_time"]);
                    let i = b.place(ti, asset, len, &name, at, dur, media_start, speed);
                    let clip = &mut b.seq.tracks[ti].clips[i];
                    clip.enabled = c["enabled"].as_bool().unwrap_or(true);
                    clip.dissolve_in = std::mem::take(&mut dissolve);
                    if rs.starts_with("GeneratorReference.") && r["generator_kind"] == "Title" {
                        clip.text = r["parameters"]["text"].as_str().unwrap_or(&name).to_string();
                    }
                    if let Ok(p) = serde_json::from_value(r["parameters"]["pattern"].clone()) {
                        clip.pattern = p;
                    }
                }
                at += dur;
            } else if !schema.is_empty() {
                b.warnings
                    .push(format!("{schema} items (nested stacks) are not imported"));
                at += dur;
            }
        }
    }
    Ok(b.finish())
}

/// Reads a CMX 3600 EDL at `rate`: V events go to the first video track, A / A2 to the first two audio
/// tracks (B and AA to both); `* SOURCE FILE:` or `* FROM CLIP NAME:` (next to `base`) names the file,
/// BL events are black, M2 lines set speed, D events become dissolves into the clip. Other transitions
/// (wipes, keys) come in as cuts and are reported.
pub fn read_edl(
    text: &str,
    rate: FrameRate,
    base: &Path,
    project: &Project,
    probe: impl FnMut(&Path) -> Option<MediaInfo>,
) -> Result<Imported, String> {
    struct Event {
        reel: String,
        channels: String,
        kind: String,
        frames: i64,
        src_in: i64,
        rec_in: i64,
        rec_out: i64,
        file: Option<PathBuf>,
        name: Option<String>,
        speed: f64,
    }
    let fps = rate.to_f64();
    let mut title = "Imported EDL".to_string();
    let mut events: Vec<Event> = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if let Some(t) = l.strip_prefix("TITLE:") {
            title = t.trim().to_string();
            continue;
        }
        if let Some(rest) = l.strip_prefix('*') {
            let rest = rest.trim();
            if let Some(e) = events.last_mut() {
                if let Some(f) = rest.strip_prefix("SOURCE FILE:") {
                    e.file = Some(PathBuf::from(f.trim()));
                } else if let Some(n) = rest.strip_prefix("FROM CLIP NAME:") {
                    e.name = Some(n.trim().to_string());
                }
            }
            continue;
        }
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.first() == Some(&"M2") && f.len() >= 3 {
            if let Ok(v) = f[2].parse::<f64>()
                && let Some(e) = events.last_mut().filter(|e| e.reel == f[1])
            {
                e.speed = v / fps;
            }
            continue;
        }
        if f.len() < 8 || !f[0].chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        // NNN REEL CH C|D|Wnnn|K [frames] srcIn srcOut recIn recOut
        let tc = |s: &str| parse_timecode(s, rate).ok_or_else(|| format!("bad timecode {s:?} in: {l}"));
        let has_len = f.len() >= 9;
        let o = if has_len { 5 } else { 4 };
        events.push(Event {
            reel: f[1].to_string(),
            channels: f[2].to_string(),
            kind: f[3].to_string(),
            frames: if has_len { f[4].parse().unwrap_or(0) } else { 0 },
            src_in: tc(f[o])?,
            rec_in: tc(f[o + 2])?,
            rec_out: tc(f[o + 3])?,
            file: None,
            name: None,
            speed: 1.0,
        });
    }
    if events.is_empty() {
        return Err("no edit events found (is this a CMX 3600 EDL?)".into());
    }
    let mut seq = Sequence::new(&title, rate, 1920, 1080);
    for t in &mut seq.tracks {
        t.clips.clear();
    }
    let mut b = Builder {
        project,
        probe,
        seq,
        assets: Vec::new(),
        warnings: Vec::new(),
        black: None,
    };
    for e in &events {
        let dur = e.rec_out - e.rec_in;
        if dur <= 0 {
            continue; // the outgoing half of a dissolve
        }
        let targets: Vec<(TrackKind, usize)> = match e.channels.as_str() {
            "V" => vec![(TrackKind::Video, 0)],
            "A" | "A1" => vec![(TrackKind::Audio, 0)],
            "A2" => vec![(TrackKind::Audio, 1)],
            "AA" | "A1A2" => vec![(TrackKind::Audio, 0), (TrackKind::Audio, 1)],
            "B" | "AA/V" => vec![(TrackKind::Video, 0), (TrackKind::Audio, 0)],
            other => {
                b.warnings
                    .push(format!("channel {other:?} is not supported; event left out"));
                continue;
            }
        };
        let name = e.name.clone().unwrap_or_else(|| e.reel.clone());
        let source = if matches!(e.reel.as_str(), "BL" | "BLACK") {
            Some((b.black(), None))
        } else {
            let path = e.file.clone().or_else(|| e.name.as_ref().map(|n| base.join(n)));
            match path {
                Some(p) => b.media(&p),
                None => {
                    b.warnings.push(format!(
                        "event at {}: no file named; left out",
                        format_timecode(e.rec_in, rate)
                    ));
                    None
                }
            }
        };
        let Some((asset, len)) = source else { continue };
        if e.kind.starts_with('W') || e.kind.starts_with('K') {
            b.warnings
                .push(format!("{name}: {} transition imported as a cut", e.kind));
        }
        for (kind, n) in targets {
            if kind == TrackKind::Video
                && b.project
                    .asset(asset)
                    .or(b.assets.iter().find(|a| a.id == asset))
                    .is_some_and(|a| matches!(&a.source, AssetSource::Media { info, .. } if info.video.is_none()))
            {
                b.warnings
                    .push(format!("{name}: the file has no picture; video event left out"));
                continue;
            }
            let ti = b.track(kind, n);
            let i = b.place(ti, asset, len, &name, e.rec_in, dur, e.src_in as f64, e.speed);
            if e.kind == "D" {
                b.seq.tracks[ti].clips[i].dissolve_in = e.frames;
            }
        }
    }
    Ok(b.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    use yarumi_core::{AssetId, FrameRate};

    fn project() -> (Project, Sequence) {
        let media = Asset {
            id: AssetId::new(),
            name: "shot".into(),
            source: AssetSource::Media {
                path: "C:\\clips\\my shot.mp4".into(),
                info: yarumi_media::MediaInfo {
                    container: "mp4".into(),
                    duration: None,
                    bit_rate: 0,
                    video: None,
                    audio: None,
                },
            },
        };
        let matte = Asset {
            id: AssetId::new(),
            name: "matte".into(),
            source: AssetSource::ColorMatte { rgba: [0, 0, 0, 255] },
        };
        let mut seq = Sequence::new("Cut", FrameRate::fps(25), 1920, 1080);
        let mut a = Clip::new(media.id, "shot", 0, 50, Some(250));
        a.source_in = 25;
        let mut b = Clip::new(matte.id, "matte", 50, 25, None);
        b.dissolve_in = 10;
        let mut c = Clip::new(media.id, "slow", 100, 50, Some(500));
        c.speed = 0.5;
        seq.tracks[0].clips.extend([a, b, c]);
        let mut p = Project::new("p");
        p.assets.extend([media, matte]);
        (p, seq)
    }

    #[test]
    fn edl_lists_cuts_with_source_and_record_timecode() {
        let (p, seq) = project();
        let edl = write_edl(&p, &seq);
        assert!(edl.starts_with("TITLE: Cut\nFCM: NON-DROP FRAME\n"), "{edl}");
        assert!(
            edl.contains("001  AX       V     C        00:00:01:00 00:00:03:00 00:00:00:00 00:00:02:00\n"),
            "{edl}"
        );
        assert!(edl.contains("* SOURCE FILE: C:\\clips\\my shot.mp4"));
        assert!(edl.contains("002  BL       V     C        00:00:00:00 00:00:01:00 00:00:02:00 00:00:03:00\n"));
        assert!(edl.contains("* CROSS DISSOLVE OF 10 FRAMES WRITTEN AS A CUT"));
        // Half speed: 50 record frames use 25 media frames, and M2 gives 12.5 fps.
        assert!(
            edl.contains("003  AX       V     C        00:00:00:00 00:00:01:00 00:00:04:00 00:00:06:00\n"),
            "{edl}"
        );
        assert!(
            edl.contains("M2   AX       012.5                00:00:00:00\n"),
            "{edl}"
        );
    }

    #[test]
    fn otio_has_gaps_transitions_references_and_time_warps() {
        let (p, seq) = project();
        let v: Value = serde_json::from_str(&write_otio(&p, &seq)).unwrap();
        assert_eq!(v["OTIO_SCHEMA"], "Timeline.1");
        let kids = v["tracks"]["children"][0]["children"].as_array().unwrap();
        let kinds: Vec<&str> = kids.iter().map(|k| k["OTIO_SCHEMA"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["Clip.2", "Transition.1", "Clip.2", "Gap.1", "Clip.2"]);
        assert_eq!(kids[0]["source_range"]["start_time"]["value"], 25.0);
        assert_eq!(
            kids[0]["media_references"]["DEFAULT_MEDIA"]["target_url"],
            "file:///C:/clips/my%20shot.mp4"
        );
        assert_eq!(kids[1]["in_offset"]["value"], 5.0);
        assert_eq!(
            kids[2]["media_references"]["DEFAULT_MEDIA"]["generator_kind"],
            "SolidColor"
        );
        assert_eq!(kids[3]["source_range"]["duration"]["value"], 25.0);
        assert_eq!(kids[4]["effects"][0]["time_scalar"], 0.5);
    }
    #[test]
    fn what_a_format_cannot_carry_is_named() {
        let (mut p, mut seq) = project();
        assert_eq!(left_out(&p, &seq, false), [""; 0]);
        assert_eq!(left_out(&p, &seq, true), ["transitions"]);
        let inner = Asset {
            id: AssetId::new(),
            name: "comp".into(),
            source: AssetSource::Sequence {
                id: yarumi_core::SequenceId::new(),
            },
        };
        let mut c = Clip::new(inner.id, "comp", 200, 10, Some(10));
        c.params.scale = yarumi_timeline::Param::constant(50.0);
        c.layer.motion_blur = true;
        p.assets.push(inner);
        seq.push_track(TrackKind::Video);
        seq.tracks.last_mut().unwrap().clips.push(c);
        let lost = left_out(&p, &seq, false).join(", ");
        assert_eq!(
            lost,
            "what is inside compositions and nested sequences, position, size, opacity, volume and keyframes, layer \
             settings"
        );
    }

    fn probe(_: &Path) -> Option<MediaInfo> {
        Some(MediaInfo {
            container: "mp4".into(),
            duration: Some(yarumi_core::Rational::new(20, 1).unwrap()),
            bit_rate: 0,
            video: Some(yarumi_media::VideoInfo {
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                frame_rate: Some(FrameRate::fps(25)),
                pixel_format: "yuv420p".into(),
                still: false,
            }),
            audio: None,
        })
    }

    fn starts(seq: &Sequence) -> Vec<(i64, i64, i64, f64, i64)> {
        seq.tracks[0]
            .clips
            .iter()
            .map(|c| (c.start, c.duration, c.source_in, c.speed, c.dissolve_in))
            .collect()
    }

    #[test]
    fn otio_round_trip_keeps_cuts_speed_and_dissolves() {
        let (p, seq) = project();
        let empty = Project::new("q");
        let got = read_otio(&write_otio(&p, &seq), &empty, probe).unwrap();
        assert_eq!(got.sequence.rate, seq.rate);
        assert_eq!(starts(&got.sequence), starts(&seq), "{:?}", got.warnings);
        // One media file and one generated matte; the file is found once.
        assert_eq!(got.assets.len(), 2);
        assert!(
            matches!(&got.assets[0].source, AssetSource::Media { path, .. } if path == Path::new("C:/clips/my shot.mp4"))
        );
    }

    #[test]
    fn otio_round_trip_keeps_numbered_pictures() {
        let (mut p, seq) = project();
        let AssetSource::Media { path, .. } = &mut p.assets[0].source else {
            panic!()
        };
        *path = "C:/my renders/shot_[0101-0220@23.976].exr".into();
        let want = path.clone();
        let text = write_otio(&p, &seq);
        assert!(text.contains("ImageSequenceReference.1") && text.contains("file:///C:/my%20renders/\""));
        let got = read_otio(&text, &Project::new("q"), probe).unwrap();
        assert_eq!(starts(&got.sequence), starts(&seq), "{:?}", got.warnings);
        assert!(matches!(&got.assets[0].source, AssetSource::Media { path, .. } if *path == want));
        // Every second picture is something else.
        let skipping = text.replace("\"frame_step\": 1", "\"frame_step\": 2");
        assert!(
            !read_otio(&skipping, &Project::new("q"), probe)
                .unwrap()
                .warnings
                .is_empty()
        );
    }

    #[test]
    fn otio_round_trip_keeps_a_pattern() {
        let (mut p, mut seq) = project();
        let asset = Asset {
            id: AssetId::new(),
            name: "Pattern".into(),
            source: AssetSource::Pattern {},
        };
        let mut c = Clip::new(asset.id, "Clouds", 150, 25, None);
        c.pattern = yarumi_timeline::Pattern {
            kind: yarumi_timeline::PatternKind::Noise,
            seed: 7,
            ..Default::default()
        };
        seq.tracks[0].clips.push(c.clone());
        p.assets.push(asset);
        let got = read_otio(&write_otio(&p, &seq), &Project::new("q"), probe).unwrap();
        assert_eq!(got.sequence.tracks[0].clips[3].pattern, c.pattern);
        assert!(got.assets.iter().any(|a| a.source == AssetSource::Pattern {}));
    }

    #[test]
    fn edl_round_trip_keeps_cuts_and_speed_and_warns_on_wipes() {
        let (p, seq) = project();
        let empty = Project::new("q");
        let got = read_edl(&write_edl(&p, &seq), seq.rate, Path::new("C:/"), &empty, probe).unwrap();
        // EDL writes dissolves as cuts, so only that field differs.
        let mut want = starts(&seq);
        want[1].4 = 0;
        assert_eq!(starts(&got.sequence), want, "{:?}", got.warnings);
        let wipe = "TITLE: W
001  AX       V     W001 010 00:00:00:00 00:00:01:00 00:00:00:00 00:00:01:00
* FROM CLIP NAME: a.mp4
";
        let got = read_edl(wipe, seq.rate, Path::new("C:/media"), &empty, probe).unwrap();
        assert_eq!(got.sequence.tracks[0].clips.len(), 1);
        assert_eq!(got.warnings.len(), 1, "{:?}", got.warnings);
    }
}
