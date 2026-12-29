//! Export and File Converter workspaces (one UI, two sources): encoder choice from the probed registry,
//! output settings, and a background job with real progress and cancellation. The converter wraps the
//! input file in a one-clip project and runs the same export path.

use super::{App, post};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use yarumi_core::format_timecode;
use yarumi_export::{EncoderInfo, Kind, Settings, default_bitrate};
use yarumi_project::{AssetSource, Project};
use yarumi_timeline::{Sequence, TrackKind};
use yarumi_ui::{ExportUi, MainWindow, OptionRow};

/// Loudness targets of the export panel, after "Off": streaming, podcasts, European broadcast.
const LOUDNESS_LUFS: [f64; 3] = [-14.0, -16.0, -23.0];

const BITRATES_MBPS: [usize; 5] = [4, 8, 16, 32, 64];
/// Offered after the bitrates, in the order of `Settings::quality`.
const QUALITIES: [&str; 3] = ["Best quality", "Good quality", "Small file"];

/// Sound bitrates of the panel; its first choice is the usual one.
const AUDIO_KBPS: [usize; 4] = [192, 256, 320, 128];

const TRANSPARENT: &str = "Transparent: ProRes 4444 .mov";

/// Export presets: (label, video encoder, audio encoder, container extension).
const PRESETS: [(&str, &str, &str, &str); 5] = [
    ("Web: H.264 .mp4", "libx264", "aac", "mp4"),
    ("Master: ProRes .mov", "prores_ks", "pcm_s24le", "mov"),
    ("Archive: FFV1 .mkv", "ffv1", "flac", "mkv"),
    ("WebM: VP9", "libvpx-vp9", "libopus", "webm"),
    (TRANSPARENT, "prores_ks", "pcm_s24le", "mov"),
];

#[derive(Default)]
pub(super) struct ExportState {
    video: Vec<EncoderInfo>,
    audio: Vec<EncoderInfo>,
    path: Option<PathBuf>,
    /// File extension of the preset chosen last, for a file not named yet.
    ext: Option<&'static str>,
    cancel: Option<Arc<AtomicBool>>,
    /// The File Converter workspace is showing (otherwise Export).
    converter: bool,
    input: Option<Input>,
    convert_path: Option<PathBuf>,
    /// Batch conversion: every chosen input (two or more) with its status line.
    batch: Vec<(PathBuf, String)>,
    /// Export queue: sequence exports captured with their settings, rendered in order.
    queue: Vec<Queued>,
}

struct Queued {
    project: Project,
    seq: Sequence,
    settings: Settings,
    status: String,
}

impl Queued {
    fn waiting(&self) -> bool {
        self.status == "queued"
    }
}

/// Output for `src` in a batch: `<stem>-converted.<ext>` in `dir`, numbered when that name exists, and
/// never the source itself.
fn batch_output(
    dir: &std::path::Path,
    src: &std::path::Path,
    ext: &str,
    exists: impl Fn(&std::path::Path) -> bool,
) -> PathBuf {
    let stem = src
        .file_stem()
        .map_or("output".into(), |s| s.to_string_lossy().into_owned());
    (1..)
        .map(|n| {
            let suffix = if n == 1 { String::new() } else { format!("-{n}") };
            dir.join(format!("{stem}-converted{suffix}.{ext}"))
        })
        .find(|p| p != src && !exists(p))
        .expect("an unused name exists")
}

/// "; left out: …" when a copy could not take everything.
fn left_out(c: &yarumi_export::Copied) -> String {
    if c.left_out.is_empty() {
        String::new()
    } else {
        format!("; left out: {}", c.left_out.join(", "))
    }
}

/// Choices of the converter, applied to each file of a batch.
struct Choices {
    /// As made for the first file.
    first: Settings,
    audio: Option<String>,
    half: bool,
    auto_bitrate: bool,
    keys: i32,
}

impl Choices {
    fn settings(&self, seq: &Sequence, path: PathBuf, has_audio: bool) -> Settings {
        let own = Settings::for_sequence(seq, path);
        let (width, height) = if self.half {
            ((seq.width / 2) & !1, (seq.height / 2) & !1)
        } else {
            (own.width, own.height)
        };
        Settings {
            path: own.path,
            range: own.range,
            width,
            height,
            video_bitrate: if self.auto_bitrate {
                default_bitrate(width, height, seq.rate.to_f64())
            } else {
                self.first.video_bitrate
            },
            gop: gop(self.keys, seq.rate.to_f64()),
            audio_encoder: self.audio.clone().filter(|_| has_audio),
            ..self.first.clone()
        }
    }
}

/// Frames between key frames for the choices of the panel: every two seconds (the default), every second,
/// twice a second, every frame.
fn gop(choice: i32, fps: f64) -> Option<u32> {
    match choice {
        1 => Some(fps.round().max(1.0) as u32),
        2 => Some((fps / 2.0).round().max(1.0) as u32),
        3 => Some(1),
        _ => None,
    }
}

struct Input {
    path: PathBuf,
    project: Project,
    seq: Sequence,
    info: String,
    media: yarumi_media::MediaInfo,
}

/// Probes encoders off the UI thread (hardware encoders open real sessions, which takes a moment).
pub(super) fn spawn_probe() {
    std::thread::Builder::new()
        .name("encoder-probe".into())
        .spawn(|| {
            let list = yarumi_export::encoders();
            post(move |a| a.on_encoders(list));
        })
        .expect("spawn encoder probe");
}

fn row(e: &EncoderInfo) -> OptionRow {
    OptionRow {
        label: e.label.as_str().into(),
        detail: if e.usable {
            format!("{} · {}", e.name, yarumi_export::containers(e.name).join(" "))
        } else {
            format!("{} — {}", e.name, e.note)
        }
        .into(),
        enabled: e.usable,
        badge: if e.usable && e.hardware { "GPU" } else { "" }.into(),
    }
}

fn strings(v: Vec<String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
    ))
}

impl ExportState {
    pub(super) fn running(&self) -> bool {
        self.cancel.is_some()
    }
}

impl App {
    fn on_encoders(&mut self, list: Vec<EncoderInfo>) {
        let (video, audio): (Vec<_>, Vec<_>) = list.into_iter().partition(|e| e.kind == Kind::Video);
        // Usable first, keeping the registry's preference order within each group.
        let sort = |mut v: Vec<EncoderInfo>| {
            v.sort_by_key(|e| !e.usable);
            v
        };
        self.export.video = sort(video);
        self.export.audio = sort(audio);
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<ExportUi>();
        g.set_video(ModelRc::new(VecModel::from(
            self.export.video.iter().map(row).collect::<Vec<_>>(),
        )));
        let mut audio_rows = vec![OptionRow {
            label: "No audio".into(),
            detail: "Export video only".into(),
            enabled: true,
            badge: "".into(),
        }];
        audio_rows.extend(self.export.audio.iter().map(row));
        g.set_audio(ModelRc::new(VecModel::from(audio_rows)));
        g.set_video_index(0);
        g.set_audio_index(if self.export.audio.first().is_some_and(|e| e.usable) {
            1
        } else {
            0
        });
        g.set_probing(false);
        self.refresh_export();
    }

    /// Sequence being exported: the timeline, or the converter's one-clip sequence.
    fn job_seq(&self) -> Option<&Sequence> {
        if self.export.converter {
            self.export.input.as_ref().map(|i| &i.seq)
        } else {
            Some(self.seq())
        }
    }

    fn out_path(&mut self) -> &mut Option<PathBuf> {
        if self.export.converter {
            &mut self.export.convert_path
        } else {
            &mut self.export.path
        }
    }

    fn set_export_mode(&mut self, converter: bool) {
        self.export.converter = converter;
        if let Some(ui) = self.ui.upgrade() {
            let g = ui.global::<ExportUi>();
            g.set_converter(converter);
            g.set_range_index(0);
        }
        self.refresh_export();
    }

    /// One file is converted to the chosen output file; two or more become a batch.
    pub(super) fn choose_inputs(&mut self, paths: Vec<PathBuf>) {
        let Some(first) = paths.first().cloned() else { return };
        self.export.batch = if paths.len() > 1 {
            paths.into_iter().map(|p| (p, "queued".to_string())).collect()
        } else {
            Vec::new()
        };
        self.choose_input(first);
    }

    fn show_batch(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<ExportUi>();
        g.set_batch(strings(
            self.export
                .batch
                .iter()
                .map(|(p, st)| format!("{} — {st}", p.file_name().map_or("?".into(), |n| n.to_string_lossy())))
                .collect(),
        ));
    }

    fn choose_input(&mut self, path: PathBuf) {
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<ExportUi>();
        let made = yarumi_media::probe(&path).map_err(|e| e.to_string()).and_then(|info| {
            let (project, seq) = yarumi_export::conversion_project(&path, &info)?;
            Ok(Input {
                info: info.summary(),
                path: path.clone(),
                project,
                seq,
                media: info,
            })
        });
        match made {
            Ok(input) => {
                let stem = path
                    .file_stem()
                    .map_or("output".into(), |s| s.to_string_lossy().into_owned());
                // Audio-only files and stills keep their kind by default.
                let ext = match &input.media.video {
                    None => "m4a",
                    Some(v) if v.still => "png",
                    _ => "mp4",
                };
                self.export.convert_path = Some(path.with_file_name(format!("{stem}-converted.{ext}")));
                self.export.input = Some(input);
                g.set_result("".into());
                g.set_result_error(false);
                g.set_progress(0.0);
                g.set_progress_text("".into());
            }
            Err(e) => {
                self.export.input = None;
                g.set_result(format!("Cannot convert {}: {e}", path.display()).into());
                g.set_result_error(true);
            }
        }
        self.refresh_export();
    }

    /// Builds export settings from the workspace controls.
    fn export_settings(&self, g: &ExportUi) -> Result<Settings, String> {
        let seq = self.job_seq().ok_or("Choose a file to convert")?;
        let path = if self.export.converter {
            self.export.convert_path.clone()
        } else {
            self.export.path.clone()
        }
        .ok_or("Choose an output file first")?;
        if let (true, Some(input)) = (self.export.converter, &self.export.input) {
            yarumi_export::check_conversion(&input.media, yarumi_export::output_kind(&path))?;
        }
        let mut s = Settings::for_sequence(seq, path);
        let video = self
            .export
            .video
            .get(g.get_video_index() as usize)
            .filter(|e| e.usable)
            .ok_or("No usable video encoder selected")?;
        s.video_encoder = video.name.into();
        s.audio_encoder = match g.get_audio_index() {
            0 => None,
            i => Some(
                self.export
                    .audio
                    .get(i as usize - 1)
                    .filter(|e| e.usable)
                    .ok_or("Selected audio encoder is not usable")?
                    .name
                    .into(),
            ),
        };
        let has_audio = seq
            .tracks
            .iter()
            .any(|t| t.kind == TrackKind::Audio && !t.clips.is_empty());
        if self.export.converter && !has_audio {
            s.audio_encoder = None; // no silent track for a video-only input
        }
        s.loudness = usize::try_from(g.get_loudness_index() - 1)
            .ok()
            .and_then(|i| LOUDNESS_LUFS.get(i).copied());
        if g.get_size_index() == 1 {
            s.width = (seq.width / 2) & !1;
            s.height = (seq.height / 2) & !1;
        }
        s.video_bitrate = match g.get_bitrate_index() {
            0 => default_bitrate(s.width, s.height, seq.rate.to_f64()),
            i => BITRATES_MBPS[(i as usize - 1).min(BITRATES_MBPS.len() - 1)] * 1_000_000,
        };
        s.quality = (g.get_bitrate_index() as usize)
            .checked_sub(1 + BITRATES_MBPS.len())
            .filter(|_| yarumi_export::supports_quality(&s.video_encoder));
        if yarumi_export::output_kind(&s.path) == yarumi_export::Output::Av {
            let ext = s.path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
            for name in std::iter::once(&s.video_encoder).chain(&s.audio_encoder) {
                if !yarumi_export::fits(name, &ext) {
                    let others = yarumi_export::containers(name).join(", .");
                    return Err(format!("A .{ext} file cannot hold {name}; it fits .{others}"));
                }
            }
        }
        s.gop = gop(g.get_keys_index(), seq.rate.to_f64());
        s.effort = usize::try_from(g.get_effort_index() - 1)
            .ok()
            .filter(|_| yarumi_export::supports_effort(&s.video_encoder));
        s.audio_bitrate = AUDIO_KBPS[(g.get_sound_index() as usize).min(AUDIO_KBPS.len() - 1)] * 1000;
        s.two_pass = s.quality.is_none()
            && !self.export.converter
            && g.get_two_pass()
            && yarumi_export::supports_two_pass(&s.video_encoder);
        s.hdr = match g.get_hdr_index() {
            1 => Some(yarumi_export::Hdr::Pq),
            2 => Some(yarumi_export::Hdr::Hlg),
            _ => None,
        }
        .filter(|_| !self.export.converter && yarumi_export::supports_hdr(&s.video_encoder));
        s.alpha = !self.export.converter && g.get_alpha() && yarumi_export::supports_alpha(&s.video_encoder, &s.path);
        if s.alpha {
            s.hdr = None;
        }
        if g.get_range_index() == 0 {
            s.range = (0, seq.duration());
        }
        if s.range.1 <= s.range.0 {
            return Err("The sequence is empty — nothing to export".into());
        }
        if !self.export.converter && g.get_subs_index() == 1 {
            s.subtitles = self.subtitle_lines();
            if s.subtitles.is_empty() {
                return Err("The sequence has no title clips for a subtitle track".into());
            }
            yarumi_export::subtitle_codec(&s.path)?;
        }
        Ok(s)
    }

    /// Refreshes option labels and the summary line; called after edits and setting changes.
    pub(super) fn refresh_export(&mut self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<ExportUi>();
        g.set_input(
            self.export
                .input
                .as_ref()
                .map(|i| i.path.display().to_string())
                .unwrap_or_default()
                .into(),
        );
        g.set_input_info(
            self.export
                .input
                .as_ref()
                .map(|i| i.info.clone())
                .unwrap_or_default()
                .into(),
        );
        let path = self.out_path().clone();
        let shown = path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        g.set_path(shown.into());
        let Some(seq) = self.job_seq() else {
            g.set_sizes(strings(Vec::new()));
            g.set_bitrates(strings(Vec::new()));
            g.set_summary("Choose a file to convert.".into());
            g.set_can_start(false);
            return;
        };
        let fps = seq.rate.to_f64();
        g.set_sizes(strings(vec![
            format!(
                "{} ({}×{})",
                if self.export.converter { "Source" } else { "Sequence" },
                seq.width & !1,
                seq.height & !1
            ),
            format!("Half ({}×{})", (seq.width / 2) & !1, (seq.height / 2) & !1),
        ]));
        let auto = default_bitrate(seq.width, seq.height, fps) as f64 / 1e6;
        let mut rates = vec![format!("Auto ({auto:.1} Mb/s)")];
        rates.extend(BITRATES_MBPS.iter().map(|m| format!("{m} Mb/s")));
        let encoder = usize::try_from(g.get_video_index())
            .ok()
            .and_then(|i| self.export.video.get(i));
        if encoder.is_some_and(|e| yarumi_export::supports_quality(e.name)) {
            rates.extend(QUALITIES.map(String::from));
        } else if g.get_bitrate_index() as usize > BITRATES_MBPS.len() {
            g.set_bitrate_index(0);
        }
        g.set_bitrates(strings(rates));
        let has_io = matches!((seq.in_point, seq.out_point), (Some(i), Some(o)) if o > i);
        let whole = if self.export.converter {
            "Entire file"
        } else {
            "Entire sequence"
        };
        let mut ranges = vec![whole.to_string()];
        if has_io {
            ranges.push("In to Out".into());
        } else if g.get_range_index() == 1 {
            g.set_range_index(0);
        }
        g.set_ranges(strings(ranges));

        let video = usize::try_from(g.get_video_index())
            .ok()
            .and_then(|i| self.export.video.get(i));
        g.set_effort_ok(video.is_some_and(|v| yarumi_export::supports_effort(v.name)));
        g.set_two_pass_ok(video.is_some_and(|v| yarumi_export::supports_two_pass(v.name)));
        g.set_hdr_ok(video.is_some_and(|v| yarumi_export::supports_hdr(v.name)));
        g.set_alpha_ok(
            video
                .zip(path.or(self.export.ext.map(|e| format!("a.{e}").into())))
                .is_some_and(|(v, p)| yarumi_export::supports_alpha(v.name, &p)),
        );
        if self.export.converter && g.get_copy() {
            use yarumi_export::Output;
            let kind = self.export.convert_path.as_ref().map(|p| yarumi_export::output_kind(p));
            let (what, ok) = match kind {
                Some(Output::Av) => (
                    "Picture, sound and fitting subtitles move into the new file as they are: no loss, and quick",
                    true,
                ),
                Some(Output::Audio(_)) => (
                    "The sound moves into the new file as it is: no loss, and quick. Its format must fit the file type",
                    true,
                ),
                _ => (
                    "Only video and audio files can be copied as they are; choose another file type",
                    false,
                ),
            };
            g.set_summary(what.into());
            g.set_can_start(ok);
            return;
        }
        match self.export_settings(&g) {
            Ok(s) => {
                let frames = s.range.1 - s.range.0;
                let secs = frames as f64 / fps;
                let audio_bps = if s.audio_encoder.is_some() { s.audio_bitrate } else { 0 };
                let mb = (s.video_bitrate + audio_bps) as f64 * secs / 8e6;
                let enc = &self.export.video[g.get_video_index() as usize];
                match yarumi_export::output_kind(&s.path) {
                    yarumi_export::Output::Audio(a) => {
                        g.set_summary(
                            format!(
                                "Audio only: the mix as {a}, {} ({secs:.1} s); the video encoder is not used",
                                format_timecode(frames, seq.rate)
                            )
                            .into(),
                        );
                        g.set_can_start(true);
                        return;
                    }
                    yarumi_export::Output::Image(i) => {
                        g.set_summary(
                            format!(
                                "One still image: the first frame of the range at {}×{}, as {i}",
                                s.width, s.height
                            )
                            .into(),
                        );
                        g.set_can_start(true);
                        return;
                    }
                    yarumi_export::Output::Frames(i) => {
                        let what = if i == "gif" {
                            "Animated GIF".to_string()
                        } else {
                            format!(
                                "Image sequence: {} … {}",
                                yarumi_export::sequence_file(&s.path, 1)
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy(),
                                yarumi_export::sequence_file(&s.path, frames as u64)
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                            )
                        };
                        g.set_summary(
                            format!(
                                "{what}: {frames} frames at {}×{}, {fps:.3} fps, as {i}; no audio{}",
                                s.width,
                                s.height,
                                if i == "gif" {
                                    " (fixed 256-colour palette with dithering)"
                                } else {
                                    ""
                                }
                            )
                            .into(),
                        );
                        g.set_can_start(true);
                        return;
                    }
                    yarumi_export::Output::Av => {}
                }
                g.set_summary(
                    (format!(
                        "{}×{} · {:.3} fps · {} frames ({}) · {}{} · {}",
                        s.width,
                        s.height,
                        fps,
                        frames,
                        format_timecode(frames, seq.rate),
                        enc.label,
                        s.audio_encoder
                            .as_deref()
                            .map(|a| format!(" + {a}"))
                            .unwrap_or_default()
                            + &if s.subtitles.is_empty() {
                                String::new()
                            } else {
                                format!(" + {} subtitle cue(s)", s.subtitles.len())
                            },
                        match s.quality {
                            Some(q) => format!(
                                "{} at a constant level; the size depends on the picture",
                                QUALITIES[q.min(2)].to_lowercase()
                            ),
                            None =>
                                format!("about {mb:.0} MB at the target bitrate (lossless and intra codecs ignore it)"),
                        }
                    ) + if s.two_pass {
                        " · two-pass (renders the sequence twice)"
                    } else {
                        ""
                    } + if s.alpha { " · transparent" } else { "" }
                        + &s.hdr.map_or(String::new(), |h| {
                            format!(
                                " · {}, 10-bit BT.2020 (the SDR picture at 203 nits reference white)",
                                h.label()
                            )
                        }))
                        .into(),
                );
                g.set_can_start(true);
            }
            Err(e) => {
                g.set_summary(e.into());
                g.set_can_start(false);
            }
        }
    }

    /// Selects a preset's encoders (full size, automatic bitrate) and gives the output file its container
    /// extension; refused when this machine's FFmpeg cannot open one of the encoders.
    fn apply_preset(&mut self, i: usize) {
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<ExportUi>();
        let Some(&(label, video, audio, ext)) = PRESETS.get(i) else {
            return;
        };
        let v = self.export.video.iter().position(|e| e.name == video && e.usable);
        let a = self.export.audio.iter().position(|e| e.name == audio && e.usable);
        let (Some(v), Some(a)) = (v, a) else {
            g.set_result(format!("{label}: this FFmpeg build cannot open {video} or {audio}").into());
            g.set_result_error(true);
            return;
        };
        g.set_video_index(v as i32);
        g.set_audio_index(a as i32 + 1);
        g.set_size_index(0);
        g.set_bitrate_index(0);
        g.set_alpha(label == TRANSPARENT);
        self.export.ext = Some(ext);
        if let Some(p) = self.export.path.as_mut() {
            p.set_extension(ext);
        }
        g.set_result(format!("Preset: {label}").into());
        g.set_result_error(false);
        self.refresh_export();
    }

    /// Never write over source media (of the timeline, of the file being converted, or of `project`).
    pub(super) fn check_target(&self, out: &std::path::Path, project: &Project) -> Result<(), String> {
        let target = out.canonicalize().ok();
        // A numbered image sequence writes `head0001tail`, `head0002tail`, ...: any such file clashes.
        let numbered = yarumi_export::is_sequence_pattern(out).then(|| {
            let ext = out
                .extension()
                .map(|e| e.to_string_lossy().into_owned())
                .unwrap_or_default();
            let head = out
                .file_name()
                .map(|n| n.to_string_lossy().split('%').next().unwrap_or("").to_string())
                .unwrap_or_default();
            (out.parent().map(|p| p.to_path_buf()), head, ext)
        });
        let clash = self
            .project
            .assets
            .iter()
            .chain(&project.assets)
            .any(|a| match &a.source {
                AssetSource::Media { path, .. } => {
                    path == out
                        || (target.is_some() && path.canonicalize().ok() == target)
                        || numbered.as_ref().is_some_and(|(dir, head, ext)| {
                            path.parent().map(|p| p.to_path_buf()) == *dir
                                && path.file_name().is_some_and(|n| {
                                    let n = n.to_string_lossy();
                                    n.starts_with(head.as_str())
                                        && n[head.len()..].starts_with(|c: char| c.is_ascii_digit())
                                })
                                && path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
                        })
                }
                _ => false,
            });
        if clash {
            Err("The output file is a source media file in this project; choose another name".into())
        } else {
            Ok(())
        }
    }

    fn show_queue(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        ui.global::<ExportUi>().set_queue(strings(
            self.export
                .queue
                .iter()
                .map(|q| {
                    let name = q.settings.path.file_name().map_or("?".into(), |n| n.to_string_lossy());
                    format!("{} · {name} · {} — {}", q.seq.name, q.settings.video_encoder, q.status)
                })
                .collect(),
        ));
    }

    /// Captures the current sequence (as edited now) with the current settings as a queued export.
    fn enqueue(&mut self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<ExportUi>();
        let result = self.export_settings(&g).and_then(|settings| {
            let project = self.project_snapshot();
            self.check_target(&settings.path, &project)?;
            if self
                .export
                .queue
                .iter()
                .any(|q| q.waiting() && q.settings.path == settings.path)
            {
                return Err("Another queued export writes that file; choose another output file".into());
            }
            Ok((project, settings))
        });
        match result {
            Ok((project, settings)) => {
                let name = settings.path.display().to_string();
                self.export.queue.push(Queued {
                    project,
                    seq: self.seq().clone(),
                    settings,
                    status: "queued".into(),
                });
                g.set_result(
                    format!("Queued {name}. Later edits do not change it; render the queue when ready.").into(),
                );
                g.set_result_error(false);
                self.show_queue();
            }
            Err(e) => {
                g.set_result(e.into());
                g.set_result_error(true);
            }
        }
    }

    /// Renders every waiting queue item in order on one background thread.
    fn run_queue(&mut self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<ExportUi>();
        if self.export.cancel.is_some() {
            return;
        }
        let jobs: Vec<(usize, Project, Sequence, Settings)> = self
            .export
            .queue
            .iter()
            .enumerate()
            .filter(|(_, q)| q.waiting())
            .map(|(i, q)| (i, q.project.clone(), q.seq.clone(), q.settings.clone()))
            .collect();
        if jobs.is_empty() {
            g.set_result("Nothing is waiting in the queue".into());
            g.set_result_error(true);
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.export.cancel = Some(cancel.clone());
        g.set_running(true);
        g.set_progress(0.0);
        g.set_result("".into());
        g.set_result_error(false);
        let total = jobs.len();
        self.status(format!("Rendering {total} queued export(s)"), false);
        std::thread::Builder::new()
            .name("export-queue".into())
            .spawn(move || {
                let set = |i: usize, st: String| {
                    post(move |a| {
                        if let Some(q) = a.export.queue.get_mut(i) {
                            q.status = st;
                        }
                        a.show_queue();
                    })
                };
                let (mut ok, mut failed) = (0, 0);
                for (n, (i, project, seq, settings)) in jobs.into_iter().enumerate() {
                    if cancel.load(Ordering::Relaxed) {
                        set(i, "queued".into()); // stays waiting for the next run
                        continue;
                    }
                    set(i, "rendering…".into());
                    let mut last = Instant::now();
                    let result = yarumi_export::export(&project, &seq, &settings, |p| {
                        if last.elapsed().as_millis() >= 150 {
                            last = Instant::now();
                            let frac = (n as f32 + p.done as f32 / p.total.max(1) as f32) / total as f32;
                            post(move |a| {
                                if let Some(ui) = a.ui.upgrade() {
                                    let g = ui.global::<ExportUi>();
                                    g.set_progress(frac);
                                    g.set_progress_text(
                                        format!("Job {} / {total} · frame {} / {}", n + 1, p.done, p.total).into(),
                                    );
                                }
                            });
                        }
                        !cancel.load(Ordering::Relaxed)
                    });
                    match result {
                        Ok(r) => {
                            ok += 1;
                            let warn = if r.media_errors.is_empty() {
                                String::new()
                            } else {
                                format!(", {} media file(s) failed to decode", r.media_errors.len())
                            };
                            let loud = r.loudness.map_or(String::new(), |l| format!(", {l}"));
                            set(
                                i,
                                format!("done in {:.1} s ({}){loud}{warn}", r.elapsed_s, r.compositor),
                            );
                        }
                        Err(yarumi_export::ExportError::Cancelled) => {
                            set(i, "queued".into());
                        }
                        Err(e) => {
                            failed += 1;
                            set(i, format!("failed: {e}"));
                        }
                    }
                }
                let cancelled = cancel.load(Ordering::Relaxed);
                post(move |a| {
                    a.export.cancel = None;
                    let Some(ui) = a.ui.upgrade() else { return };
                    let g = ui.global::<ExportUi>();
                    g.set_running(false);
                    g.set_progress(if cancelled { 0.0 } else { 1.0 });
                    g.set_progress_text("".into());
                    let msg = format!(
                        "Queue {}: {ok} exported, {failed} failed{}.",
                        if cancelled { "stopped" } else { "finished" },
                        if cancelled {
                            "; the interrupted job's partial file was removed and it is queued again"
                        } else {
                            ""
                        }
                    );
                    g.set_result_error(failed > 0);
                    g.set_result(msg.as_str().into());
                    a.status(msg, failed > 0);
                });
            })
            .expect("spawn export queue thread");
    }

    fn start_export(&mut self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<ExportUi>();
        if self.export.cancel.is_some() {
            return;
        }
        if self.export.converter && g.get_copy() {
            return self.start_copy(&g);
        }
        let settings = match self.export_settings(&g) {
            Ok(s) => s,
            Err(e) => {
                g.set_result(e.into());
                g.set_result_error(true);
                return;
            }
        };
        let (project, seq) = match (&self.export.input, self.export.converter) {
            (Some(i), true) => (i.project.clone(), i.seq.clone()),
            _ => (self.project_snapshot(), self.seq().clone()),
        };
        if let Err(e) = self.check_target(&settings.path, &project) {
            g.set_result(e.into());
            g.set_result_error(true);
            return;
        }
        if self.export.converter && self.export.batch.len() > 1 {
            return self.start_batch(&g, &settings);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.export.cancel = Some(cancel.clone());
        g.set_running(true);
        g.set_progress(0.0);
        g.set_progress_text("Starting…".into());
        g.set_result("".into());
        g.set_result_error(false);
        self.status(format!("Exporting to {}", settings.path.display()), false);
        std::thread::Builder::new()
            .name("export".into())
            .spawn(move || {
                let mut last = Instant::now();
                let result = yarumi_export::export(&project, &seq, &settings, |p| {
                    if last.elapsed().as_millis() >= 100 || p.done == p.total {
                        last = Instant::now();
                        post(move |a| a.on_export_progress(p));
                    }
                    !cancel.load(Ordering::Relaxed)
                });
                post(move |a| a.on_export_done(result));
            })
            .expect("spawn export thread");
    }

    /// Converts every batch input in turn on one background thread, with the encoder and size choices
    /// `first` was built with (sizes and automatic bitrates follow each file).
    fn start_batch(&mut self, g: &ExportUi, first: &Settings) {
        let Some(seq) = self.job_seq() else { return };
        let choices = Choices {
            first: first.clone(),
            audio: first.audio_encoder.clone().or_else(|| {
                // The first file may simply have no audio; keep the chosen encoder for the others.
                usize::try_from(g.get_audio_index() - 1)
                    .ok()
                    .and_then(|i| self.export.audio.get(i))
                    .filter(|e| e.usable)
                    .map(|e| e.name.to_string())
            }),
            half: first.width < seq.width & !1,
            auto_bitrate: g.get_bitrate_index() == 0,
            keys: g.get_keys_index(),
        };
        self.run_batch(g, &first.path, move |src, out, progress| {
            let info = yarumi_media::probe(src).map_err(|e| e.to_string())?;
            let (project, seq) = yarumi_export::conversion_project(src, &info)?;
            yarumi_export::check_conversion(&info, yarumi_export::output_kind(out))?;
            let s = choices.settings(&seq, out.to_path_buf(), info.audio.is_some());
            yarumi_export::export(&project, &seq, &s, progress)
                .map(|r| format!("{:.1} s", r.elapsed_s))
                .map_err(|e| e.to_string())
        });
    }

    /// Runs `convert` (source, new file, progress; gives a remark) for every batch input in turn on one background
    /// thread. `path` is the output of the first file: its folder and extension serve them all.
    fn run_batch(
        &mut self,
        g: &ExportUi,
        path: &std::path::Path,
        convert: impl Fn(
            &std::path::Path,
            &std::path::Path,
            &mut dyn FnMut(yarumi_export::Progress) -> bool,
        ) -> Result<String, String>
        + Send
        + 'static,
    ) {
        let dir = path.parent().map(PathBuf::from).unwrap_or_default();
        let ext = path
            .extension()
            .map_or("mp4".into(), |e| e.to_string_lossy().into_owned());
        let inputs: Vec<PathBuf> = self.export.batch.iter().map(|(p, _)| p.clone()).collect();
        for item in &mut self.export.batch {
            item.1 = "queued".into();
        }
        self.show_batch();
        let cancel = Arc::new(AtomicBool::new(false));
        self.export.cancel = Some(cancel.clone());
        g.set_running(true);
        g.set_progress(0.0);
        g.set_result("".into());
        g.set_result_error(false);
        self.status(
            format!("Converting {} files into {}", inputs.len(), dir.display()),
            false,
        );
        let total = inputs.len();
        std::thread::Builder::new()
            .name("batch-convert".into())
            .spawn(move || {
                let set = |i: usize, st: String| {
                    post(move |a| {
                        if let Some(item) = a.export.batch.get_mut(i) {
                            item.1 = st;
                        }
                        a.show_batch();
                    })
                };
                let (mut ok, mut failed) = (0, 0);
                for (i, src) in inputs.iter().enumerate() {
                    if cancel.load(Ordering::Relaxed) {
                        set(i, "cancelled".into());
                        continue;
                    }
                    set(i, "converting…".into());
                    let out = batch_output(&dir, src, &ext, |p| p.exists());
                    let mut last = Instant::now();
                    let result = convert(src, &out, &mut |p| {
                        if last.elapsed().as_millis() >= 150 {
                            last = Instant::now();
                            let part = p.done as f32 / p.total.max(1) as f32;
                            post(move |a| {
                                if let Some(ui) = a.ui.upgrade() {
                                    let g = ui.global::<ExportUi>();
                                    g.set_progress((i as f32 + part) / total as f32);
                                    g.set_progress_text(
                                        format!("File {} / {total} · {:.0} %", i + 1, part * 100.0).into(),
                                    );
                                }
                            });
                        }
                        !cancel.load(Ordering::Relaxed)
                    })
                    .map(|remark| format!("done → {} ({remark})", out.display()));
                    match result {
                        Ok(st) => {
                            ok += 1;
                            set(i, st);
                        }
                        Err(e) if cancel.load(Ordering::Relaxed) => {
                            set(i, format!("cancelled ({e}); partial file removed"))
                        }
                        Err(e) => {
                            failed += 1;
                            set(i, format!("failed: {e}"));
                        }
                    }
                }
                let cancelled = cancel.load(Ordering::Relaxed);
                post(move |a| {
                    a.export.cancel = None;
                    let Some(ui) = a.ui.upgrade() else { return };
                    let g = ui.global::<ExportUi>();
                    g.set_running(false);
                    g.set_progress(if cancelled { 0.0 } else { 1.0 });
                    g.set_progress_text("".into());
                    let msg = format!(
                        "Batch {}: {ok} converted, {failed} failed{}.",
                        if cancelled { "cancelled" } else { "finished" },
                        if cancelled {
                            format!(", {} not converted", total - ok - failed)
                        } else {
                            String::new()
                        }
                    );
                    g.set_result_error(failed > 0);
                    g.set_result(msg.as_str().into());
                    a.status(msg, failed > 0);
                });
            })
            .expect("spawn batch thread");
    }

    /// The converter's "Copy as is": new container, same streams.
    fn start_copy(&mut self, g: &ExportUi) {
        let (Some(input), Some(path)) = (&self.export.input, self.export.convert_path.clone()) else {
            return;
        };
        if let Err(e) = self.check_target(&path, &input.project) {
            g.set_result(e.into());
            g.set_result_error(true);
            return;
        }
        let src = input.path.clone();
        if self.export.batch.len() > 1 {
            return self.run_batch(g, &path, |src, out, progress| {
                yarumi_export::copy(src, out, progress)
                    .map(|c| format!("{:.1} s{}", c.elapsed_s, left_out(&c)))
                    .map_err(|e| e.to_string())
            });
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.export.cancel = Some(cancel.clone());
        g.set_running(true);
        g.set_progress(0.0);
        g.set_progress_text("Starting…".into());
        g.set_result("".into());
        g.set_result_error(false);
        self.status(format!("Copying into {}", path.display()), false);
        std::thread::Builder::new()
            .name("copy".into())
            .spawn(move || {
                let mut last = Instant::now();
                let result = yarumi_export::copy(&src, &path, |p| {
                    if last.elapsed().as_millis() >= 100 {
                        last = Instant::now();
                        let part = p.done as f32 / p.total.max(1) as f32;
                        post(move |a| {
                            if let Some(ui) = a.ui.upgrade() {
                                let g = ui.global::<ExportUi>();
                                g.set_progress(part);
                                g.set_progress_text(format!("{:.0} % copied", part * 100.0).into());
                            }
                        });
                    }
                    !cancel.load(Ordering::Relaxed)
                });
                post(move |a| a.on_copied(result));
            })
            .expect("spawn copy thread");
    }

    fn on_copied(&mut self, result: Result<yarumi_export::Copied, yarumi_export::ExportError>) {
        self.export.cancel = None;
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<ExportUi>();
        g.set_running(false);
        g.set_progress_text("".into());
        let (msg, error) = match result {
            Ok(c) => {
                g.set_progress(1.0);
                let what = c.streams.join(", ");
                let to = c.path.display();
                (
                    format!("Copied {what} to {to} in {:.1} s{}.", c.elapsed_s, left_out(&c)),
                    false,
                )
            }
            Err(e) => {
                g.set_progress(0.0);
                match e {
                    yarumi_export::ExportError::Cancelled => ("Cancelled; the partial file was removed.".into(), false),
                    e => (format!("Could not copy: {e}."), true),
                }
            }
        };
        g.set_result_error(error);
        g.set_result(msg.as_str().into());
        self.status(msg, error);
    }

    /// Enabled title clips on visible video tracks, in time order, with their look.
    fn subtitle_lines(&self) -> Vec<yarumi_timeline::AssLine> {
        let seq = self.seq();
        let ms = |f: i64| {
            let t = seq.rate.frame_to_seconds(f);
            (t.num() * 1000 + t.den() / 2).div_euclid(t.den())
        };
        let mut cues: Vec<_> = seq
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Video && !t.hidden)
            .flat_map(|t| &t.clips)
            .filter(|c| c.enabled && !c.text.trim().is_empty())
            .filter(|c| {
                self.project
                    .asset(c.asset)
                    .is_some_and(|a| matches!(a.source, AssetSource::Title {}))
            })
            .map(|c| yarumi_timeline::AssLine {
                cue: yarumi_timeline::Cue {
                    start_ms: ms(c.start),
                    end_ms: ms(c.end()),
                    text: c.text.clone(),
                },
                style: c.style.clone(),
                scale: seq.param(c, yarumi_timeline::Prop::Scale, c.start),
            })
            .collect();
        cues.sort_by_key(|l| l.cue.start_ms);
        cues
    }

    fn export_timeline(&mut self, path: PathBuf) {
        let is = |ext| path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext));
        let (edl, csv) = (is("edl"), is("csv"));
        let text = if csv {
            yarumi_compositor::motion_table(&self.project, self.seq()).ok_or("nothing in the sequence moves")
        } else if edl {
            Ok(yarumi_project::write_edl(&self.project, self.seq()))
        } else {
            Ok(yarumi_project::write_otio(&self.project, self.seq()))
        };
        let written = text
            .map_err(str::to_string)
            .and_then(|t| std::fs::write(&path, t).map_err(|e| e.to_string()));
        let (msg, error) = match written {
            Ok(()) if csv => (format!("Wrote the motion data to {}", path.display()), false),
            Ok(()) => {
                let lost = yarumi_project::left_out(&self.project, self.seq(), edl);
                let mut msg = format!("Wrote the timeline to {}", path.display());
                if !lost.is_empty() {
                    msg += &format!(". This format cannot hold: {}", lost.join("; "));
                }
                (msg, false)
            }
            Err(e) => (format!("Could not write {}: {e}", path.display()), true),
        };
        if let Some(ui) = self.ui.upgrade() {
            let g = ui.global::<ExportUi>();
            g.set_result(msg.as_str().into());
            g.set_result_error(error);
        }
        self.status(msg, error);
    }

    fn export_srt(&mut self, path: PathBuf) {
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<ExportUi>();
        let lines = self.subtitle_lines();
        let cues: Vec<_> = lines.iter().map(|l| l.cue.clone()).collect();
        let (msg, error) = if cues.is_empty() {
            (
                "The sequence has no title clips to write as subtitles".to_string(),
                true,
            )
        } else {
            let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase());
            let text = if ext.as_deref() == Some("vtt") {
                yarumi_timeline::write_vtt(&cues)
            } else if ext.as_deref() == Some("ass") {
                let seq = self.seq();
                yarumi_timeline::write_ass(&lines, seq.width, seq.height)
            } else {
                yarumi_timeline::write_srt(&cues)
            };
            match std::fs::write(&path, text) {
                Ok(()) => (format!("Wrote {} subtitle(s) to {}", cues.len(), path.display()), false),
                Err(e) => (format!("Could not write {}: {e}", path.display()), true),
            }
        };
        g.set_result(msg.as_str().into());
        g.set_result_error(error);
        self.status(msg, error); // also visible from the Subtitles workspace
    }

    fn on_export_progress(&mut self, p: yarumi_export::Progress) {
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<ExportUi>();
        let fps = p.done as f64 / p.elapsed_s.max(1e-6);
        let remaining = (p.total - p.done) as f64 / fps.max(1e-6);
        g.set_progress(p.done as f32 / p.total.max(1) as f32);
        g.set_progress_text(
            format!(
                "Frame {} / {} · {fps:.1} fps · {remaining:.1} s remaining",
                p.done, p.total
            )
            .into(),
        );
    }

    fn on_export_done(&mut self, result: Result<yarumi_export::Report, yarumi_export::ExportError>) {
        self.export.cancel = None;
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<ExportUi>();
        g.set_running(false);
        match result {
            Ok(r) => {
                let mut msg = format!(
                    "Exported {} frames to {} in {:.1} s with {}{} · compositor: {}.",
                    r.frames,
                    r.path.display(),
                    r.elapsed_s,
                    r.video_encoder,
                    if r.hardware { " (GPU encoder)" } else { "" },
                    r.compositor
                );
                if let Some(l) = r.loudness {
                    msg += &format!(" Sound: {l}.");
                }
                if !r.media_errors.is_empty() {
                    msg += &format!(
                        " Warning: {} media file(s) failed to decode and were exported as the offline colour: {}",
                        r.media_errors.len(),
                        r.media_errors.join("; ")
                    );
                }
                g.set_progress(1.0);
                g.set_result_error(!r.media_errors.is_empty());
                g.set_result(msg.into());
                self.status("Export finished", false);
            }
            Err(e) => {
                let cancelled = matches!(e, yarumi_export::ExportError::Cancelled);
                g.set_progress(0.0);
                g.set_progress_text("".into());
                g.set_result_error(!cancelled);
                g.set_result(if cancelled {
                    "Export cancelled; the partial file was removed.".into()
                } else {
                    format!("Export failed: {e}. The partial file was removed.").into()
                });
                self.status(format!("Export: {e}"), !cancelled);
            }
        }
    }
}

pub(super) fn wire(ui: &MainWindow, app: &std::rc::Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<ExportUi>();
    let a = app.clone();
    g.on_changed(move || a.borrow_mut().refresh_export());
    let a = app.clone();
    g.on_start(move || a.borrow_mut().start_export());
    g.set_presets(strings(PRESETS.iter().map(|p| p.0.to_string()).collect()));
    let a = app.clone();
    g.on_apply_preset(move |i| {
        if let Ok(i) = usize::try_from(i) {
            a.borrow_mut().apply_preset(i);
        }
    });
    let a = app.clone();
    g.on_enqueue(move || a.borrow_mut().enqueue());
    let a = app.clone();
    g.on_run_queue(move || a.borrow_mut().run_queue());
    let a = app.clone();
    g.on_clear_queue(move || {
        let mut a = a.borrow_mut();
        if a.export.cancel.is_none() {
            a.export.queue.retain(Queued::waiting);
            a.show_queue();
        }
    });
    let a = app.clone();
    g.on_cancel(move || {
        if let Some(c) = &a.borrow().export.cancel {
            c.store(true, Ordering::Relaxed);
        }
    });
    let a = app.clone();
    g.on_choose_path(move || {
        let (name, ext) = {
            let a = a.borrow();
            let name = match (&a.export.convert_path, a.export.converter) {
                (Some(p), true) => p
                    .file_name()
                    .map_or("output.mp4".into(), |n| n.to_string_lossy().into_owned()),
                _ => {
                    let chosen = a.export.path.as_ref().and_then(|p| p.extension()?.to_str());
                    let ext = chosen.or(a.export.ext).unwrap_or("mp4");
                    format!("{}.{ext}", a.project.name)
                }
            };
            let ext = name.rsplit_once('.').map_or("mp4", |(_, e)| e).to_string();
            (name, ext)
        };
        let mut kinds: [(&str, &[&str]); 7] = [
            ("MP4", &["mp4"]),
            ("QuickTime", &["mov"]),
            ("Matroska", &["mkv"]),
            ("WebM", &["webm"]),
            (
                "Audio only (MP3, AAC, FLAC, WAV, Opus)",
                &["mp3", "m4a", "flac", "wav", "opus"],
            ),
            (
                "Still image, first frame (PNG, JPEG, WebP, BMP, TIFF; name_%04d.png for every frame)",
                &["png", "jpg", "webp", "bmp", "tif"],
            ),
            ("Animated GIF", &["gif"]),
        ];
        // The dialog starts with the first one and shows only such files.
        kinds.sort_by_key(|(_, k)| !k.contains(&ext.as_str()));
        let dialog = kinds
            .iter()
            .fold(rfd::FileDialog::new(), |d, (label, k)| d.add_filter(*label, k));
        let Some(mut path) = dialog.set_file_name(name).save_file() else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension(ext);
        }
        let mut a = a.borrow_mut();
        *a.out_path() = Some(path);
        a.refresh_export();
    });
    let a = app.clone();
    g.on_export_srt(move || {
        let name = a.borrow().project.name.clone();
        let Some(mut path) = rfd::FileDialog::new()
            .add_filter("SubRip subtitles", &["srt"])
            .add_filter("WebVTT subtitles", &["vtt"])
            .add_filter("Advanced SubStation Alpha (keeps font, size, colour)", &["ass"])
            .set_file_name(format!("{name}.srt"))
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("srt");
        }
        a.borrow_mut().export_srt(path);
    });
    let a = app.clone();
    g.on_export_timeline(move || {
        let name = a.borrow().seq().name.clone();
        let Some(mut path) = rfd::FileDialog::new()
            .add_filter("OpenTimelineIO", &["otio"])
            .add_filter("CMX 3600 EDL", &["edl"])
            .add_filter("Motion data: layers, cameras, tracks (CSV)", &["csv"])
            .set_file_name(format!("{name}.otio"))
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("otio");
        }
        a.borrow_mut().export_timeline(path);
    });
    let a = app.clone();
    g.on_set_mode(move |converter| a.borrow_mut().set_export_mode(converter));
    let a = app.clone();
    g.on_choose_input(move || {
        let Some(paths) = rfd::FileDialog::new()
            .add_filter(
                "Video",
                &[
                    "mp4", "mov", "mkv", "webm", "avi", "m4v", "mxf", "ts", "mts", "flv", "wmv",
                ],
            )
            .add_filter("All files", &["*"])
            .pick_files()
        else {
            return;
        };
        let mut a = a.borrow_mut();
        a.choose_inputs(paths);
        a.show_batch();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn a_batch_keeps_every_choice_and_fits_each_file() {
        let mut first = Settings::for_sequence(
            &Sequence::new("a", yarumi_core::FrameRate::fps(25), 640, 360),
            "a.mp4".into(),
        );
        (first.loudness, first.effort, first.audio_bitrate) = (Some(-14.0), Some(1), 320_000);
        let choices = Choices {
            first,
            audio: Some("aac".into()),
            half: true,
            auto_bitrate: true,
            keys: 1,
        };
        let seq = Sequence::new("b", yarumi_core::FrameRate::fps(50), 1920, 1080);
        let s = choices.settings(&seq, "b.mp4".into(), false);
        assert_eq!((s.loudness, s.effort, s.audio_bitrate), (Some(-14.0), Some(1), 320_000));
        assert_eq!((s.width, s.height, s.gop), (960, 540, Some(50)));
        assert_eq!((s.path, s.audio_encoder), ("b.mp4".into(), None));
        assert_eq!(s.video_bitrate, default_bitrate(960, 540, 50.0));
    }

    #[test]
    fn batch_outputs_never_overwrite() {
        let dir = Path::new("/out");
        let taken = [
            Path::new("/out/clip-converted.mp4"),
            Path::new("/out/clip-converted-2.mp4"),
        ];
        let exists = |p: &Path| taken.contains(&p);
        assert_eq!(
            batch_output(dir, Path::new("/in/a.mov"), "mp4", exists),
            Path::new("/out/a-converted.mp4")
        );
        assert_eq!(
            batch_output(dir, Path::new("/in/clip.mov"), "mp4", exists),
            Path::new("/out/clip-converted-3.mp4")
        );
        // A source that is itself named like an output is skipped too.
        let src = Path::new("/out/x-converted.mkv");
        assert_eq!(
            batch_output(dir, src, "mkv", |_| false),
            Path::new("/out/x-converted-converted.mkv")
        );
    }
}
