//! Encoder capability registry. An encoder is listed as usable only after it actually opened with a small
//! test configuration in this process, so hardware encoders are never claimed without a working driver.

use ffmpeg_next::{codec, encoder, format};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Video,
    Audio,
}

#[derive(Debug, Clone)]
pub struct EncoderInfo {
    pub name: &'static str,
    pub label: String,
    pub kind: Kind,
    /// Uses a GPU/fixed-function backend (AMF, NVENC, Quick Sync, Media Foundation, VA-API, VideoToolbox).
    pub hardware: bool,
    /// Compiled into the linked FFmpeg.
    pub compiled: bool,
    /// Opened successfully with a test configuration.
    pub usable: bool,
    /// Why it is not usable, if it is not.
    pub note: String,
}

const VIDEO: &[(&str, &str)] = &[
    ("libx264", "H.264 (x264)"),
    ("h264_amf", "H.264 (AMD AMF)"),
    ("h264_nvenc", "H.264 (NVIDIA NVENC)"),
    ("h264_qsv", "H.264 (Intel Quick Sync)"),
    ("h264_mf", "H.264 (Windows Media Foundation, GPU or software)"),
    ("h264_vaapi", "H.264 (VA-API)"),
    ("h264_videotoolbox", "H.264 (VideoToolbox)"),
    ("libx265", "HEVC (x265)"),
    ("hevc_amf", "HEVC (AMD AMF)"),
    ("hevc_nvenc", "HEVC (NVIDIA NVENC)"),
    ("hevc_qsv", "HEVC (Intel Quick Sync)"),
    ("hevc_videotoolbox", "HEVC (VideoToolbox)"),
    ("libsvtav1", "AV1 (SVT-AV1)"),
    ("libaom-av1", "AV1 (libaom)"),
    ("av1_amf", "AV1 (AMD AMF)"),
    ("av1_nvenc", "AV1 (NVIDIA NVENC)"),
    ("av1_qsv", "AV1 (Intel Quick Sync)"),
    ("libvpx-vp9", "VP9 (libvpx)"),
    ("prores_ks", "Apple ProRes (prores_ks)"),
    ("dnxhd", "Avid DNxHR"),
    ("ffv1", "FFV1 (lossless)"),
    ("mpeg4", "MPEG-4 Part 2"),
    ("mjpeg", "Motion JPEG"),
];

const AUDIO: &[(&str, &str)] = &[
    ("aac", "AAC"),
    ("libopus", "Opus"),
    ("libmp3lame", "MP3 (LAME)"),
    ("flac", "FLAC"),
    ("pcm_s16le", "PCM 16-bit"),
    ("pcm_s24le", "PCM 24-bit"),
];

// `_mf` is excluded: Media Foundation may pick a software transform, so we cannot claim GPU use.
const HW_SUFFIXES: &[&str] = &["_amf", "_nvenc", "_qsv", "_vaapi", "_videotoolbox"];

pub(crate) fn is_hardware(name: &str) -> bool {
    HW_SUFFIXES.iter().any(|s| name.ends_with(s))
}

/// Probes every candidate encoder. Takes up to a few seconds (hardware sessions are opened), so call it
/// off the UI thread.
pub fn encoders() -> Vec<EncoderInfo> {
    // Once: the answer stays the same, and some drivers do not like to be opened by several threads.
    static FOUND: std::sync::OnceLock<Vec<EncoderInfo>> = std::sync::OnceLock::new();
    FOUND.get_or_init(probe_all).clone()
}

fn probe_all() -> Vec<EncoderInfo> {
    use ffmpeg_next::util::log;
    yarumi_media::init();
    // Failed opens are expected here and reported through `note`; keep libav from printing them.
    log::set_level(log::Level::Fatal);
    let list = VIDEO
        .iter()
        .map(|&(n, l)| probe(n, l, Kind::Video))
        .chain(AUDIO.iter().map(|&(n, l)| probe(n, l, Kind::Audio)))
        .chain(others())
        .collect();
    log::set_level(log::Level::Error);
    list
}

/// Whether a file with the extension `ext` can hold what `encoder` writes.
pub fn fits(encoder: &str, ext: &str) -> bool {
    use codec::Id;
    let refused: &[Id] = match ext {
        // FFmpeg lists these as possible and then refuses to write them.
        "mov" => &[Id::OPUS, Id::FLAC, Id::AV1, Id::VP9],
        "mp4" => &[Id::VORBIS],
        _ => &[],
    };
    encoder::find_by_name(encoder).is_some_and(|c| !refused.contains(&c.id())) && yarumi_media::fits(encoder, ext)
}

/// Extensions of the video files that can hold what `encoder` writes.
pub fn containers(encoder: &str) -> Vec<&'static str> {
    let all = ["mp4", "mov", "mkv", "webm"].into_iter();
    all.filter(|ext| fits(encoder, ext)).collect()
}

/// Encoders whose files came out broken, in wrong colours or not at all in this crate's tests.
const BROKEN: &[&str] = &[
    "qtrle",
    "vc2",
    "libvpx",
    "libtheora",
    "rv10",
    "rv20",
    "libxavs2",
    "rawvideo",
    "libshine",
];

/// What else the linked FFmpeg can write and opens here, under FFmpeg's own names. Left out: what FFmpeg
/// calls experimental, formats without full colour, such as palettes, and what no usual video file can hold.
fn others() -> Vec<EncoderInfo> {
    // Media Foundation's others double what is there, and its AV1 can lock up while it opens.
    let known = |n: &str| n.ends_with("_mf") || BROKEN.contains(&n) || VIDEO.iter().chain(AUDIO).any(|(k, _)| *k == n);
    let names = yarumi_media::encoder_names().into_iter().filter(|n| !known(n));
    let found = names.filter_map(|name| {
        let codec = encoder::find_by_name(name)?;
        if codec.capabilities().contains(codec::Capabilities::EXPERIMENTAL) {
            return None;
        }
        let kind = match codec.medium() {
            ffmpeg_next::media::Type::Video => Kind::Video,
            ffmpeg_next::media::Type::Audio => Kind::Audio,
            _ => return None,
        };
        let colour = || {
            let pix = pixel_format(codec).descriptor().map_or("", |d| d.name());
            [
                "yuv", "nv12", "gbr", "rgb24", "bgr24", "rgb48", "rgba", "bgra", "argb", "rgb0", "bgr0", "0rgb",
                "x2rgb",
            ]
            .iter()
            .any(|n| pix.starts_with(n))
        };
        if kind == Kind::Video && !colour() || containers(name).is_empty() {
            return None;
        }
        let label = Some(codec.description()).filter(|d| !d.is_empty()).unwrap_or(name);
        Some(probe(name, label, kind)).filter(|e| e.usable)
    });
    found.collect()
}

/// Holds others of a kind back while an encoder is in use that does not bear company: SVT-AV1 2.3 (Ubuntu's) crashes or
/// never finishes when two of it run at once in one process. Guarding only its opening is not enough.
pub(crate) fn alone(encoder: &str) -> Option<std::sync::MutexGuard<'static, ()>> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    (encoder == "libsvtav1").then(|| ONE.lock().unwrap_or_else(|e| e.into_inner()))
}

fn probe(name: &'static str, label: &str, kind: Kind) -> EncoderInfo {
    let hardware = is_hardware(name);
    let mut info = EncoderInfo {
        name,
        label: label.into(),
        kind,
        hardware,
        compiled: false,
        usable: false,
        note: String::new(),
    };
    let Some(codec) = encoder::find_by_name(name) else {
        info.note = "not compiled into the linked FFmpeg".into();
        return info;
    };
    info.compiled = true;
    if (name.ends_with("_vaapi") || name.ends_with("_qsv")) && !yarumi_media::vaapi_libraries() {
        info.note = "libva is not installed".into();
        return info;
    }
    let _alone = alone(name);
    let opened = match kind {
        Kind::Video => open_video(
            codec,
            256,
            144,
            (1, 30),
            1_000_000,
            None,
            None,
            false,
            None,
            None,
            None,
            None,
        )
        .map(|_| ()),
        Kind::Audio => open_audio(codec, 48_000, 128_000, false).map(|_| ()),
    };
    match opened {
        Ok(()) => info.usable = true,
        Err(e) => info.note = format!("failed to open: {e}"),
    }
    info
}

/// Preferred pixel format for `codec`: yuv420p when supported (widest player compatibility).
pub(crate) fn pixel_format(codec: ffmpeg_next::Codec) -> format::Pixel {
    if codec.id() == codec::Id::MJPEG && codec.name() == "mjpeg" {
        return format::Pixel::YUVJ420P; // it rejects limited-range yuv420p
    }
    if codec.id() == codec::Id::TIFF {
        return format::Pixel::RGB24; // lossless, and its YUV carries no label
    }
    let list: Vec<format::Pixel> = codec
        .video()
        .ok()
        .and_then(|v| v.formats().map(|f| f.collect()))
        .unwrap_or_default();
    [
        format::Pixel::YUV420P,
        format::Pixel::NV12,
        format::Pixel::YUV422P, // DNxHR HQ
        format::Pixel::YUV422P10LE,
    ]
    .into_iter()
    .find(|p| list.contains(p))
    .or_else(|| list.first().copied())
    .unwrap_or(format::Pixel::YUV420P)
}

/// How `codec` stores `pix`: BT.709 for video, BT.601 for pictures as their formats demand; none for RGB.
pub(crate) fn yuv(codec: codec::Id, pix: format::Pixel) -> Option<yarumi_media::Yuv> {
    use ffmpeg_next::color::Space;
    let name = pix.descriptor()?.name();
    let picture = matches!(codec, codec::Id::MJPEG | codec::Id::WEBP);
    ["yuv", "nv", "p0"]
        .iter()
        .any(|n| name.starts_with(n))
        .then_some(yarumi_media::Yuv {
            space: if picture { Space::BT470BG } else { Space::BT709 },
            full: codec == codec::Id::MJPEG,
        })
}

/// Sample format we can fill from f32 stereo, in order of preference.
pub(crate) fn sample_format(codec: ffmpeg_next::Codec) -> Option<format::Sample> {
    use format::sample::Type::{Packed, Planar};
    let list: Vec<format::Sample> = codec.audio().ok()?.formats()?.collect();
    [
        format::Sample::F32(Planar),
        format::Sample::F32(Packed),
        format::Sample::I16(Packed),
        format::Sample::I16(Planar),
        format::Sample::I32(Packed),
        format::Sample::I32(Planar),
    ]
    .into_iter()
    .find(|s| list.contains(s))
}

/// Whether `encoder` can do two-pass rate control here: libx264, which takes the statistics file
/// through FFmpeg's pass flags and its `stats` option.
// shortcut: libx265 / libvpx / libaom two-pass need x265-params or stats_out buffers; add them when asked.
pub fn supports_two_pass(encoder: &str) -> bool {
    encoder == "libx264"
}

/// The `crf` of `encoder` for the levels 0 (best), 1 (good) and 2 (small).
// shortcut: no hardware encoders, whose options differ; add them once tried on such hardware.
pub(crate) fn quality(encoder: &str, level: usize) -> Option<u32> {
    let values = match encoder {
        "libx264" => [18, 23, 28],
        "libx265" => [20, 25, 30],
        "libsvtav1" => [25, 32, 40],
        "libaom-av1" | "libvpx-vp9" => [24, 31, 38],
        _ => return None,
    };
    values.get(level).copied()
}

pub fn supports_quality(encoder: &str) -> bool {
    quality(encoder, 0).is_some()
}

/// Options that make `encoder` faster (0) or more thorough, for a smaller file (1).
// shortcut: no hardware encoders, as for `quality`.
pub(crate) fn effort(encoder: &str, level: usize) -> Option<(&'static str, &'static str)> {
    let (key, values) = match encoder {
        "libx264" | "libx265" => ("preset", ["veryfast", "slow"]),
        "libsvtav1" => ("preset", ["12", "5"]),
        "libvpx-vp9" => ("cpu-used", ["5", "0"]),
        // Already as thorough as is bearable without it.
        "libaom-av1" => ("cpu-used", ["8", "1"]),
        _ => return None,
    };
    values.get(level).map(|v| (key, *v))
}

pub fn supports_effort(encoder: &str) -> bool {
    effort(encoder, 0).is_some()
}

#[allow(clippy::too_many_arguments)] // plain encoder parameters, one call site each
pub(crate) fn open_video(
    codec: ffmpeg_next::Codec,
    w: u32,
    h: u32,
    time_base: (i32, i32),
    bit_rate: usize,
    level: Option<usize>,
    effort: Option<usize>,
    global_header: bool,
    gop: Option<u32>,
    pass: Option<(u8, &std::path::Path)>,
    hdr: Option<(crate::Hdr, format::Pixel)>,
    alpha: Option<format::Pixel>,
) -> Result<encoder::Video, ffmpeg_next::Error> {
    use ffmpeg_next::color;
    let mut enc = codec::context::Context::new_with_codec(codec).encoder().video()?;
    enc.set_width(w);
    enc.set_height(h);
    match hdr {
        Some((kind, pix)) => {
            enc.set_format(pix);
            enc.set_color_primaries(color::Primaries::BT2020);
            enc.set_colorspace(color::Space::BT2020NCL);
            enc.set_color_range(color::Range::MPEG);
            enc.set_color_transfer_characteristic(match kind {
                crate::Hdr::Pq => color::TransferCharacteristic::SMPTE2084,
                crate::Hdr::Hlg => color::TransferCharacteristic::ARIB_STD_B67,
            });
        }
        None => {
            let pix = alpha.unwrap_or_else(|| pixel_format(codec));
            enc.set_format(pix);
            if let Some(yuv) = yuv(codec.id(), pix) {
                enc.set_colorspace(yuv.space);
                enc.set_color_range(if yuv.full {
                    color::Range::JPEG
                } else {
                    color::Range::MPEG
                });
                enc.set_color_primaries(color::Primaries::BT709);
                enc.set_color_transfer_characteristic(color::TransferCharacteristic::BT709);
            }
        }
    }
    enc.set_time_base(time_base);
    enc.set_frame_rate(Some((time_base.1, time_base.0)));
    let quality = level.and_then(|l| quality(codec.name(), l));
    // The bitrate would be a limit for some encoders and the goal for others.
    enc.set_bit_rate(if quality.is_some() { 0 } else { bit_rate });
    // Default: a key frame every two seconds.
    enc.set_gop(gop.unwrap_or(time_base.1.unsigned_abs() / time_base.0.unsigned_abs().max(1) * 2));
    let mut flags = codec::Flags::empty();
    if global_header {
        flags |= codec::Flags::GLOBAL_HEADER;
    }
    let mut opts = ffmpeg_next::Dictionary::new();
    // Two-pass rate control (libx264 only, see `supports_two_pass`): the encoder writes or reads its
    // statistics file itself.
    if let Some((n, stats)) = pass {
        flags |= if n == 1 {
            codec::Flags::PASS1
        } else {
            codec::Flags::PASS2
        };
        opts.set("stats", &stats.to_string_lossy());
    }
    enc.set_flags(flags);
    if let Some(crf) = quality {
        opts.set("crf", &crf.to_string());
    }
    if let Some((key, value)) = effort.and_then(|l| self::effort(codec.name(), l)) {
        opts.set(key, value);
    }
    if codec.name() == "dnxhd" {
        opts.set("profile", "dnxhr_hq");
    }
    if alpha.is_some() && codec.name() == "libvpx-vp9" {
        // libvpx cannot keep alpha together with frames made for later reference.
        opts.set("auto-alt-ref", "0");
    }
    enc.open_as_with(codec, opts)
}

pub(crate) fn open_audio(
    codec: ffmpeg_next::Codec,
    rate: u32,
    bit_rate: usize,
    global_header: bool,
) -> Result<encoder::Audio, ffmpeg_next::Error> {
    let format = sample_format(codec).ok_or(ffmpeg_next::Error::InvalidData)?;
    let mut enc = codec::context::Context::new_with_codec(codec).encoder().audio()?;
    enc.set_rate(rate as i32);
    enc.set_format(format);
    enc.set_channel_layout(ffmpeg_next::ChannelLayout::STEREO);
    enc.set_time_base((1, rate as i32));
    enc.set_bit_rate(bit_rate);
    if global_header {
        enc.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    enc.open_as(codec)
}
