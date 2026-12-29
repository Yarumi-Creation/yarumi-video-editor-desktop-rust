//! Sequence export: renders every frame through the same compositor and mixer as the preview, encodes
//! with FFmpeg and muxes into the container chosen by the file extension. Source media is only read.

mod alpha;
mod convert;
mod copy;
mod hdr;
mod registry;
mod subs;

pub use alpha::supports as supports_alpha;
pub use convert::{check as check_conversion, conversion_project};
pub use copy::{Copied, copy};
pub use hdr::{Hdr, format_for as hdr_format, supports as supports_hdr};
pub use registry::{
    EncoderInfo, Kind, containers, encoders, fits, supports_effort, supports_quality, supports_two_pass,
};
pub use subs::codec_for as subtitle_codec;

use ffmpeg_next::{Packet, encoder, format, frame, software::scaling};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Instant;
use yarumi_compositor::{Compositor, DecoderPool, plan};
use yarumi_project::Project;
use yarumi_timeline::Sequence;

#[derive(Debug, Clone)]
pub struct Settings {
    /// The extension picks the container. Audio extensions (`.mp3`, `.m4a`, `.flac`, `.wav`, `.opus`,
    /// `.ogg`) write the mix only, image extensions (`.png`, `.jpg`, `.webp`, `.bmp`, `.tif`) the
    /// range's first frame only (or every frame with a `%04d` counter in the name), `.gif` an animated
    /// GIF, each with the encoder `output_kind` names.
    pub path: PathBuf,
    /// Empty only for audio-only output.
    pub video_encoder: String,
    /// Output size; must be even for 4:2:0 formats. The sequence is letterboxed into it.
    pub width: u32,
    pub height: u32,
    pub video_bitrate: usize,
    /// Constant quality instead of the bitrate: 0 best, 1 good, 2 small (only where `supports_quality`).
    pub quality: Option<usize>,
    /// 0 encodes faster, 1 slower for a smaller or better file (only where `supports_effort`).
    pub effort: Option<usize>,
    /// Use the GPU compositor when available (otherwise the CPU reference renderer).
    pub gpu: bool,
    /// `None` exports video only.
    pub audio_encoder: Option<String>,
    pub audio_bitrate: usize,
    /// Sequence frames `[start, end)`.
    pub range: (i64, i64),
    /// Frames between key frames; `None` = two seconds. Proxies use short GOPs for fast seeking.
    pub gop: Option<u32>,
    /// Cues (sequence time) to mux as a soft subtitle track; empty = none.
    /// (Their looks are used where the container keeps styles: Matroska's ASS track.)
    pub subtitles: Vec<yarumi_timeline::AssLine>,
    /// Two-pass rate control (only where `supports_two_pass`): an analysis pass, then the real encode.
    pub two_pass: bool,
    /// 10-bit BT.2020 PQ or HLG output (only with an encoder `hdr_format` accepts); `None` = SDR BT.709.
    pub hdr: Option<Hdr>,
    /// Keep what is transparent instead of drawing over black (only where `supports_alpha`).
    pub alpha: bool,
    /// Bring the mix to this integrated loudness (LUFS) with one gain for the whole export, as far as the
    /// `PEAK_CEILING_DB` true peak allows; `None` leaves the levels as mixed.
    pub loudness: Option<f64>,
}

/// Highest true peak loudness normalisation may produce, in dBTP (EBU R128's limit).
pub const PEAK_CEILING_DB: f64 = -1.0;

/// What loudness normalisation did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Normalised {
    pub target: f64,
    /// Integrated loudness as mixed; `None` = silent or too short to measure, so nothing was changed.
    pub before: Option<f64>,
    pub gain_db: f64,
    /// The target needed more gain than the peak ceiling allows.
    pub peak_limited: bool,
}

impl Normalised {
    fn new(target: f64, mix: Option<yarumi_media::Loudness>) -> Self {
        let wanted = mix.map_or(0.0, |m| target - m.lufs);
        let allowed = mix.map_or(0.0, |m| PEAK_CEILING_DB - m.peak_db);
        Self {
            target,
            before: mix.map(|m| m.lufs),
            gain_db: wanted.min(allowed),
            peak_limited: allowed < wanted - 0.05,
        }
    }

    /// Integrated loudness of the exported mix.
    pub fn reached(&self) -> Option<f64> {
        self.before.map(|b| b + self.gain_db)
    }
}

impl std::fmt::Display for Normalised {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Some(before), Some(reached)) = (self.before, self.reached()) else {
            return write!(f, "loudness unchanged: the mix is silent or too short to measure");
        };
        write!(
            f,
            "loudness {reached:.1} LUFS (mixed at {before:.1}, gain {:+.1} dB)",
            self.gain_db
        )?;
        if self.peak_limited {
            write!(
                f,
                "; the {:.0} LUFS target was not reached because peaks would pass {PEAK_CEILING_DB:.0} dBTP",
                self.target
            )?;
        }
        Ok(())
    }
}

impl Settings {
    /// Whole sequence (or its in/out range) at sequence resolution, H.264 + AAC.
    pub fn for_sequence(seq: &Sequence, path: PathBuf) -> Self {
        let range = match (seq.in_point, seq.out_point) {
            (Some(i), Some(o)) if o > i => (i, o),
            _ => (0, seq.duration()),
        };
        let (width, height) = (seq.width & !1, seq.height & !1);
        Self {
            path,
            video_encoder: "libx264".into(),
            width,
            height,
            video_bitrate: default_bitrate(width, height, seq.rate.to_f64()),
            quality: None,
            effort: None,
            gpu: true,
            audio_encoder: Some("aac".into()),
            audio_bitrate: 192_000,
            range,
            gop: None,
            subtitles: Vec::new(),
            two_pass: false,
            hdr: None,
            alpha: false,
            loudness: None,
        }
    }
}

/// About 0.1 bits per pixel per frame: ~6 Mb/s for 1080p30.
pub fn default_bitrate(w: u32, h: u32, fps: f64) -> usize {
    ((w as f64 * h as f64 * fps * 0.1) as usize).max(500_000)
}

#[derive(Debug, Clone, Copy)]
pub struct Progress {
    pub done: i64,
    pub total: i64,
    pub elapsed_s: f64,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub path: PathBuf,
    pub frames: i64,
    pub elapsed_s: f64,
    pub video_encoder: String,
    pub hardware: bool,
    /// Compositor used, e.g. "GPU (AMD Radeon RX 6650 XT (Vulkan))".
    pub compositor: String,
    /// Media that failed to decode and was exported as the offline colour.
    pub media_errors: Vec<String>,
    pub loudness: Option<Normalised>,
}

#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error("empty export range")]
    EmptyRange,
    #[error("output size {0}×{1} must be non-zero and even")]
    BadSize(u32, u32),
    #[error("encoder '{0}' is not available in the linked FFmpeg")]
    NoEncoder(String),
    #[error("encoder '{0}' does not accept stereo float, 16-bit or 32-bit samples")]
    NoSampleFormat(String),
    #[error("{0}: {1}")]
    Ffmpeg(&'static str, ffmpeg_next::Error),
    #[error("subtitles: {0}")]
    Subtitles(String),
    #[error("{0}")]
    Loudness(String),
    #[error("{0}")]
    Copy(String),
    #[error("export cancelled")]
    Cancelled,
    #[error("encoder '{0}' has no 10-bit 4:2:0 input, so it cannot write HDR")]
    NoHdr(String),
    #[error("{0} in this kind of file has no transparency: use ProRes in .mov, FFV1 in .mkv, VP9 in .webm, or .png")]
    NoAlpha(String),
    #[error("two-pass scratch folder: {0}")]
    Io(std::io::Error),
}

fn ff(stage: &'static str) -> impl FnOnce(ffmpeg_next::Error) -> ExportError {
    move |e| ExportError::Ffmpeg(stage, e)
}

/// What an output file holds, from its extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// Video with optional audio and subtitles (the chosen encoders).
    Av,
    /// The audio mix only, with this encoder.
    Audio(&'static str),
    /// One still frame (the first of the range), with this encoder.
    Image(&'static str),
    /// Every frame of the range, picture only: an animated GIF, or numbered image files when the file
    /// name holds a `%04d`-style counter (`shot_%04d.png` → `shot_0001.png`, `shot_0002.png`, ...).
    Frames(&'static str),
}

/// True when the file name holds an FFmpeg frame counter: `%d` or `%0Nd`.
pub fn is_sequence_pattern(path: &std::path::Path) -> bool {
    sequence_file(path, 1) != path
}

/// The file FFmpeg's image2 muxer writes for frame `n` (numbered from 1) of a `%0Nd` pattern; the
/// path itself when the name holds no counter.
pub fn sequence_file(path: &std::path::Path, n: u64) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Some((head, rest)) = name.split_once('%') else {
        return path.to_path_buf();
    };
    let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
    let Some(tail) = rest[digits..].strip_prefix('d') else {
        return path.to_path_buf();
    };
    let width: usize = rest[..digits].parse().unwrap_or(0);
    path.with_file_name(format!("{head}{n:0width$}{tail}"))
}

pub fn output_kind(path: &std::path::Path) -> Output {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let kind = match ext.as_str() {
        "mp3" => Output::Audio("libmp3lame"),
        "m4a" => Output::Audio("aac"),
        "flac" => Output::Audio("flac"),
        "wav" => Output::Audio("pcm_s16le"),
        "opus" | "ogg" => Output::Audio("libopus"),
        "gif" => Output::Frames("gif"),
        "png" => Output::Image("png"),
        "jpg" | "jpeg" => Output::Image("mjpeg"),
        "webp" => Output::Image("libwebp"),
        "bmp" => Output::Image("bmp"),
        "tif" | "tiff" => Output::Image("tiff"),
        _ => Output::Av,
    };
    match kind {
        Output::Image(enc) if is_sequence_pattern(path) => Output::Frames(enc),
        k => k,
    }
}

/// Exports `seq`. `progress` is called after every frame; returning `false` cancels. On error or
/// cancellation the partial output file is removed.
pub fn export(
    project: &Project,
    seq: &Sequence,
    settings: &Settings,
    mut progress: impl FnMut(Progress) -> bool,
) -> Result<Report, ExportError> {
    let only = |video_encoder: &str, audio_encoder: Option<String>, range| Settings {
        video_encoder: video_encoder.into(),
        audio_encoder,
        range,
        subtitles: Vec::new(),
        two_pass: false,
        hdr: None,
        ..settings.clone()
    };
    let adjusted = match output_kind(&settings.path) {
        Output::Av => None,
        Output::Audio(enc) => Some(only("", Some(enc.into()), settings.range)),
        Output::Image(enc) => Some(only(enc, None, (settings.range.0, settings.range.0 + 1))),
        Output::Frames(enc) => Some(only(enc, None, settings.range)),
    };
    let settings = adjusted.as_ref().unwrap_or(settings);
    let pattern = is_sequence_pattern(&settings.path);
    let pattern_existed = pattern && settings.path.exists();
    let result =
        if settings.two_pass && settings.quality.is_none() && registry::supports_two_pass(&settings.video_encoder) {
            two_pass(project, seq, settings, progress)
        } else {
            run(project, seq, settings, None, &mut progress)
        };
    // FFmpeg opens the output path even for the image2 muxer, leaving an empty file named after the pattern.
    if pattern && !pattern_existed {
        let _ = std::fs::remove_file(&settings.path);
    }
    if result.is_err() {
        if !pattern {
            let _ = std::fs::remove_file(&settings.path);
        }
        if pattern {
            (1..)
                .map(|n| sequence_file(&settings.path, n))
                .take_while(|f| std::fs::remove_file(f).is_ok())
                .for_each(drop);
        }
    }
    result
}

/// Pass 1 encodes video only into a scratch file (deleted) to gather statistics; pass 2 is the real export.
/// Progress runs over both passes as one bar.
fn two_pass(
    project: &Project,
    seq: &Sequence,
    s: &Settings,
    mut progress: impl FnMut(Progress) -> bool,
) -> Result<Report, ExportError> {
    static RUN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("yarumi-2pass-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(ExportError::Io)?;
    let stats = dir.join("x264.log");
    let ext = s
        .path
        .extension()
        .map_or("mp4".into(), |e| e.to_string_lossy().into_owned());
    let first = Settings {
        path: dir.join(format!("pass1.{ext}")),
        audio_encoder: None,
        subtitles: Vec::new(),
        ..s.clone()
    };
    let t0 = Instant::now();
    let mut both = |p: Progress, pass: i64| {
        progress(Progress {
            done: p.done + pass * p.total,
            total: p.total * 2,
            elapsed_s: t0.elapsed().as_secs_f64(),
        })
    };
    let result = run(project, seq, &first, Some((1, &stats)), &mut |p| both(p, 0)).and_then(|_| {
        finish_stats(&stats)?;
        run(project, seq, s, Some((2, &stats)), &mut |p| both(p, 1))
    });
    // Virus scanners on Windows hold just-written files for a moment; retry briefly before giving up.
    for _ in 0..20 {
        if std::fs::remove_dir_all(&dir).is_ok() || !dir.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    result.map(|r| Report {
        elapsed_s: t0.elapsed().as_secs_f64(),
        ..r
    })
}

/// x264 writes its statistics to `<stats>.temp` (and `<stats>.mbtree.temp`) and renames them when the
/// encoder closes. On Windows that rename fails while another process (e.g. a virus scanner) has the new
/// file open, which leaves pass 2 nothing to read; finish it here, retrying for up to two seconds.
fn finish_stats(stats: &std::path::Path) -> Result<(), ExportError> {
    let mbtree = stats.with_extension("log.mbtree");
    for target in [stats.to_path_buf(), mbtree] {
        let temp = target.with_extension(format!(
            "{}.temp",
            target
                .extension()
                .map_or(String::new(), |e| e.to_string_lossy().into_owned())
        ));
        let mut tries = 0;
        while temp.exists() && !target.exists() {
            match std::fs::rename(&temp, &target) {
                Ok(()) => break,
                Err(_) if tries < 40 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(e) => return Err(ExportError::Io(e)),
            }
        }
    }
    Ok(())
}

struct Stream<E> {
    enc: E,
    index: usize,
    time_base: ffmpeg_next::Rational,
}

fn run(
    project: &Project,
    seq: &Sequence,
    s: &Settings,
    pass: Option<(u8, &std::path::Path)>,
    progress: &mut dyn FnMut(Progress) -> bool,
) -> Result<Report, ExportError> {
    yarumi_media::init();
    let _alone = registry::alone(&s.video_encoder);
    let (start, end) = s.range;
    if end <= start {
        return Err(ExportError::EmptyRange);
    }
    let (w, h) = (s.width, s.height);
    let has_video = !s.video_encoder.is_empty();
    if has_video && (w == 0 || h == 0 || w % 2 == 1 || h % 2 == 1) {
        return Err(ExportError::BadSize(w, h));
    }
    let t0 = Instant::now();
    let mut octx = format::output(&s.path).map_err(ff("create output"))?;
    let global = octx.format().flags().contains(format::Flags::GLOBAL_HEADER);

    // Video stream: time base is one frame, so pts is the frame index.
    let mut video = if !has_video {
        None
    } else {
        let vcodec =
            encoder::find_by_name(&s.video_encoder).ok_or_else(|| ExportError::NoEncoder(s.video_encoder.clone()))?;
        let rate = seq.rate.0;
        let vtb = (rate.den() as i32, rate.num() as i32);
        let clear = match s.alpha {
            true if s.hdr.is_some() => return Err(ExportError::NoAlpha("HDR".into())),
            true => {
                Some(alpha::format_for(vcodec, &s.path).ok_or_else(|| ExportError::NoAlpha(s.video_encoder.clone()))?)
            }
            false => None,
        };
        let hdr_pix = match s.hdr {
            Some(_) => Some(hdr::format_for(vcodec).ok_or_else(|| ExportError::NoHdr(s.video_encoder.clone()))?),
            None => None,
        };
        let venc = registry::open_video(
            vcodec,
            w,
            h,
            vtb,
            s.video_bitrate,
            s.quality,
            s.effort,
            global,
            s.gop,
            pass,
            s.hdr.zip(hdr_pix),
            clear,
        )
        .map_err(ff("open video encoder"))?;
        let vindex = {
            let mut st = octx.add_stream(vcodec).map_err(ff("add video stream"))?;
            st.set_parameters(&venc);
            st.set_time_base(vtb);
            // Matroska's whole milliseconds are too coarse to work the rate out from.
            st.set_avg_frame_rate((vtb.1, vtb.0));
            if clear.is_some() {
                // WebM players look for this.
                let mut tags = ffmpeg_next::Dictionary::new();
                tags.set("alpha_mode", "1");
                st.set_metadata(tags);
            }
            st.index()
        };
        Some(Stream {
            time_base: vtb.into(),
            enc: venc,
            index: vindex,
        })
    };
    if video.is_none() && s.audio_encoder.is_none() {
        return Err(ExportError::NoEncoder("(no video or audio encoder)".into()));
    }

    let mut audio = match &s.audio_encoder {
        None => None,
        Some(name) => {
            let acodec = encoder::find_by_name(name).ok_or_else(|| ExportError::NoEncoder(name.clone()))?;
            if registry::sample_format(acodec).is_none() {
                return Err(ExportError::NoSampleFormat(name.clone()));
            }
            let aenc = registry::open_audio(acodec, seq.sample_rate, s.audio_bitrate, global)
                .map_err(ff("open audio encoder"))?;
            let mut st = octx.add_stream(acodec).map_err(ff("add audio stream"))?;
            st.set_parameters(&aenc);
            st.set_time_base((1, seq.sample_rate as i32));
            let index = st.index();
            Some(Stream {
                time_base: (1, seq.sample_rate as i32).into(),
                enc: aenc,
                index,
            })
        }
    };

    // Subtitle stream: millisecond time base; cues are shifted to the export range and clipped to it.
    let range_ms = |f: i64| {
        let t = seq.rate.frame_to_seconds(f);
        (t.num() * 1000 + t.den() / 2).div_euclid(t.den())
    };
    let (from_ms, to_ms) = (range_ms(start), range_ms(end));
    let lines: Vec<yarumi_timeline::AssLine> = s
        .subtitles
        .iter()
        .filter(|l| l.cue.end_ms > from_ms && l.cue.start_ms < to_ms && !l.cue.text.trim().is_empty())
        .map(|l| {
            let mut l = l.clone();
            l.cue.start_ms = l.cue.start_ms.max(from_ms) - from_ms;
            l.cue.end_ms = l.cue.end_ms.min(to_ms) - from_ms;
            l
        })
        .collect();
    let (ass_header, ass_packets) = subs::ass_track(&lines, w, h);
    let styled = subs::codec_for(&s.path) == Ok(ffmpeg_next::codec::Id::ASS);
    let cues: Vec<(i64, i64, &str)> = lines
        .iter()
        .zip(&ass_packets)
        .map(|(l, ass)| {
            (
                l.cue.start_ms,
                l.cue.end_ms,
                if styled { ass.as_str() } else { l.cue.text.as_str() },
            )
        })
        .collect();
    let subs = if cues.is_empty() {
        None
    } else {
        let id = subs::codec_for(&s.path).map_err(ExportError::Subtitles)?;
        let codec = encoder::find(id)
            .ok_or_else(|| ExportError::Subtitles(format!("the linked FFmpeg has no {id:?} support")))?;
        let mut ctx = ffmpeg_next::codec::context::Context::new_with_codec(codec);
        match id {
            ffmpeg_next::codec::Id::MOV_TEXT => ctx.set_extradata(Some(subs::mov_text_extradata())),
            ffmpeg_next::codec::Id::ASS => ctx.set_extradata(Some(ass_header.as_bytes())),
            _ => {}
        }
        let mut st = octx.add_stream(codec).map_err(ff("add subtitle stream"))?;
        st.set_parameters(&ctx.encoder().subtitle().map_err(ff("subtitle parameters"))?);
        st.set_time_base((1, 1000));
        Some((st.index(), id))
    };

    octx.write_header().map_err(ff("write header"))?;
    let mut next_cue = 0;

    let mut frames = match &video {
        Some(v) => {
            let pix = v.enc.format();
            let mut scaler = scaling::Context::get(format::Pixel::RGBA, w, h, pix, w, h, scaling::Flags::BILINEAR)
                .map_err(ff("scaler"))?;
            let label = v.enc.codec().and_then(|c| registry::yuv(c.id(), pix));
            let label = label.filter(|_| s.hdr.is_none());
            if let Some(yuv) = label {
                yarumi_media::set_yuv(&mut scaler, yuv);
            }
            Some((
                scaler,
                frame::Video::new(format::Pixel::RGBA, w, h),
                frame::Video::new(pix, w, h),
                label,
            ))
        }
        None => None,
    };
    let ten_bit = s.hdr.map(hdr::Converter::new);
    let mut pool = DecoderPool::new(8);
    let mut comp = if s.gpu {
        Compositor::new()
    } else {
        Compositor::cpu("disabled in export settings")
    };
    let loudness = match s.loudness.filter(|_| audio.is_some()) {
        Some(target) => Some(measure(project, seq, s.range, target, &mut || {
            progress(Progress {
                done: 0,
                total: end - start,
                elapsed_s: t0.elapsed().as_secs_f64(),
            })
        })?),
        None => None,
    };
    let gain = loudness.map_or(1.0, |l| 10f64.powf(l.gain_db / 20.0) as f32);
    let mut mixer = mixer(project, seq);
    let audio_start = seq.rate.frame_to_sample(start, seq.sample_rate);
    let mut audio_pos = audio_start; // next timeline sample to encode
    let mut media_errors = BTreeSet::new();

    for f in start..end {
        if let (Some(video), Some((scaler, rgba, yuv, label))) = (video.as_mut(), frames.as_mut()) {
            // A fresh frame each time: some encoders (GIF) keep a reference to the last frame sent and
            // diff against it, so refilling the same buffer would make every frame look unchanged.
            *yuv = frame::Video::new(yuv.format(), w, h);
            if let Some(label) = *label {
                // ProRes takes its label from the frames, not from the encoder's settings.
                yuv.set_color_space(label.space);
                yuv.set_color_primaries(ffmpeg_next::color::Primaries::BT709);
                yuv.set_color_transfer_characteristic(ffmpeg_next::color::TransferCharacteristic::BT709);
            }
            let layers = plan(project, seq, f);
            let (mut pixels, errors) = if s.alpha {
                comp.render_clear(&layers, &mut pool, w, h)
            } else {
                comp.render(&layers, &mut pool, w, h)
            };
            if s.alpha && alpha::is_lossy(yuv.format()) {
                alpha::fill_hidden(&mut pixels, w as usize);
            }
            media_errors.extend(errors);
            let stride = rgba.stride(0);
            let row = w as usize * 4;
            let data = rgba.data_mut(0);
            for y in 0..h as usize {
                data[y * stride..y * stride + row].copy_from_slice(&pixels[y * row..(y + 1) * row]);
            }
            match &ten_bit {
                Some(conv) => conv.fill(&pixels, yuv),
                None => scaler.run(rgba, yuv).map_err(ff("convert to YUV"))?,
            }
            yuv.set_pts(Some(f - start));
            video.enc.send_frame(yuv).map_err(ff("encode video"))?;
            drain(video, &mut octx)?;
        }

        if let Some((index, id)) = subs {
            // Cues starting before the next frame, so packets stay roughly interleaved with the video.
            let now = range_ms(f + 1) - from_ms;
            while let Some(&(a, b, text)) = cues.get(next_cue).filter(|c| c.0 < now || f + 1 == end) {
                let mut p = Packet::copy(&subs::payload(id, text));
                p.set_stream(index);
                p.set_pts(Some(a));
                p.set_dts(Some(a));
                p.set_duration(b - a);
                let dst = octx.stream(index).expect("stream exists").time_base();
                p.rescale_ts((1, 1000), dst);
                p.write_interleaved(&mut octx).map_err(ff("write subtitle"))?;
                next_cue += 1;
            }
        }
        if let Some(a) = audio.as_mut() {
            let until = seq.rate.frame_to_sample(f + 1, seq.sample_rate);
            encode_audio(
                a,
                &mut mixer,
                gain,
                &mut audio_pos,
                until,
                audio_start,
                false,
                &mut octx,
                &mut media_errors,
            )?;
        }
        if !progress(Progress {
            done: f - start + 1,
            total: end - start,
            elapsed_s: t0.elapsed().as_secs_f64(),
        }) {
            return Err(ExportError::Cancelled);
        }
    }

    if let Some(video) = video.as_mut() {
        video.enc.send_eof().map_err(ff("flush video"))?;
        drain(video, &mut octx)?;
    }
    if let Some(a) = audio.as_mut() {
        let until = seq.rate.frame_to_sample(end, seq.sample_rate);
        encode_audio(
            a,
            &mut mixer,
            gain,
            &mut audio_pos,
            until,
            audio_start,
            true,
            &mut octx,
            &mut media_errors,
        )?;
        a.enc.send_eof().map_err(ff("flush audio"))?;
        drain(a, &mut octx)?;
    }
    octx.write_trailer().map_err(ff("write trailer"))?;

    Ok(Report {
        path: s.path.clone(),
        frames: end - start,
        elapsed_s: t0.elapsed().as_secs_f64(),
        hardware: has_video && registry::is_hardware(&s.video_encoder),
        video_encoder: s.video_encoder.clone(),
        compositor: comp.describe(),
        media_errors: media_errors.into_iter().collect(),
        loudness,
    })
}

fn mixer(project: &Project, seq: &Sequence) -> yarumi_audio::Mixer {
    let mut m = yarumi_audio::Mixer::new(seq.sample_rate);
    m.set_plan(yarumi_audio::plan(project, seq, seq.sample_rate));
    m
}

/// Mixes the range once without encoding it, to find the gain that brings it to `target` LUFS.
fn measure(
    project: &Project,
    seq: &Sequence,
    (start, end): (i64, i64),
    target: f64,
    go_on: &mut dyn FnMut() -> bool,
) -> Result<Normalised, ExportError> {
    let mut mixer = mixer(project, seq);
    let mut meter = yarumi_media::LoudnessMeter::new(seq.sample_rate).map_err(ExportError::Loudness)?;
    let mut buf = vec![0f32; seq.sample_rate as usize * 2];
    let mut pos = seq.rate.frame_to_sample(start, seq.sample_rate);
    let until = seq.rate.frame_to_sample(end, seq.sample_rate);
    while pos < until {
        let n = (until - pos).min(seq.sample_rate as i64) as usize;
        // Files that fail to decode are reported by the encoding pass, which reads them again.
        mixer.render(pos, n, &mut buf[..n * 2]);
        meter.push(&buf[..n * 2]).map_err(ExportError::Loudness)?;
        pos += n as i64;
        if !go_on() {
            return Err(ExportError::Cancelled);
        }
    }
    Ok(Normalised::new(target, meter.finish().map_err(ExportError::Loudness)?))
}

/// Writes every packet the encoder has ready.
fn drain<E: std::ops::DerefMut>(stream: &mut Stream<E>, octx: &mut format::context::Output) -> Result<(), ExportError>
where
    E::Target: std::ops::DerefMut<Target = encoder::Encoder>,
{
    let mut packet = Packet::empty();
    while stream.enc.receive_packet(&mut packet).is_ok() {
        packet.set_stream(stream.index);
        // Some encoders leave it out; then the last frame would not count. Video is counted in frames.
        if packet.duration() == 0 && stream.enc.medium() == ffmpeg_next::media::Type::Video {
            packet.set_duration(1);
        }
        let dst = octx.stream(stream.index).expect("stream exists").time_base();
        packet.rescale_ts(stream.time_base, dst);
        packet.write_interleaved(octx).map_err(ff("write packet"))?;
    }
    Ok(())
}

/// Encodes mixed audio from `*pos` up to `until` in encoder-sized frames. A trailing partial frame is
/// only sent when `last` is set (encoders accept a short frame only at the end).
#[allow(clippy::too_many_arguments)]
fn encode_audio(
    a: &mut Stream<encoder::Audio>,
    mixer: &mut yarumi_audio::Mixer,
    gain: f32,
    pos: &mut i64,
    until: i64,
    origin: i64,
    last: bool,
    octx: &mut format::context::Output,
    errors: &mut BTreeSet<String>,
) -> Result<(), ExportError> {
    let size = match a.enc.frame_size() {
        0 => 1024,
        n => n as i64,
    };
    let mut buf = vec![0f32; size as usize * 2];
    while *pos + size <= until || (last && *pos < until) {
        let n = size.min(until - *pos) as usize;
        errors.extend(mixer.render(*pos, n, &mut buf[..n * 2]));
        buf.iter_mut().for_each(|s| *s *= gain);
        let mut fr = frame::Audio::new(a.enc.format(), n, ffmpeg_next::ChannelLayout::STEREO);
        fr.set_rate(a.enc.rate());
        fill_audio(&mut fr, &buf[..n * 2]);
        fr.set_pts(Some(*pos - origin));
        a.enc.send_frame(&fr).map_err(ff("encode audio"))?;
        drain(a, octx)?;
        *pos += n as i64;
    }
    Ok(())
}

/// Copies interleaved stereo f32 into `fr` in its sample format.
fn fill_audio(fr: &mut frame::Audio, src: &[f32]) {
    use format::Sample;
    fn put<const N: usize>(fr: &mut frame::Audio, planar: bool, src: &[f32], conv: impl Fn(f32) -> [u8; N]) {
        if planar {
            for ch in 0..2 {
                let plane = fr.data_mut(ch);
                for (i, s) in src.iter().skip(ch).step_by(2).enumerate() {
                    plane[i * N..(i + 1) * N].copy_from_slice(&conv(*s));
                }
            }
        } else {
            let plane = fr.data_mut(0);
            for (i, s) in src.iter().enumerate() {
                plane[i * N..(i + 1) * N].copy_from_slice(&conv(*s));
            }
        }
    }
    let planar = fr.is_planar();
    match fr.format() {
        Sample::F32(_) => put(fr, planar, src, |s| s.to_ne_bytes()),
        Sample::I16(_) => put(fr, planar, src, |s| {
            ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_ne_bytes()
        }),
        Sample::I32(_) => put(fr, planar, src, |s| {
            ((s.clamp(-1.0, 1.0) as f64 * 2147483647.0) as i32).to_ne_bytes()
        }),
        other => unreachable!("sample_format() only selects f32/i16/i32, got {other:?}"),
    }
}
