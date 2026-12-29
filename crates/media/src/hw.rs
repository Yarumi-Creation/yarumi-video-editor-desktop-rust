//! Hardware video decoding through FFmpeg's hwaccel API. A decoder uses it only when the platform's
//! device opens and the codec has a matching hardware configuration; FFmpeg itself falls back to software
//! when the hardware rejects a stream (profile, size), and `VideoDecoder::hardware` reports what each
//! decoder really does. `YARUMI_HWDEC=0` turns it off.
//!
//! ffmpeg-next has no safe hwaccel API, so this is the one module allowed to call FFmpeg's C functions;
//! it exposes only safe functions.
#![allow(unsafe_code)]

use ffmpeg_next::ffi::{
    AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX, AVBufferRef, AVCodec, AVCodecContext, AVCodecID, AVHWDeviceType,
    AVPixelFormat, FF_COMPLIANCE_NORMAL, av_buffer_ref, av_codec_is_encoder, av_codec_iterate, av_guess_format,
    av_hwdevice_ctx_create, avcodec_get_hw_config, avformat_query_codec,
};
use std::sync::{Mutex, OnceLock};

/// Device types tried in order on this platform, with their display names.
#[cfg(windows)]
const TYPES: &[(AVHWDeviceType, &str)] = &[
    (AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA, "D3D11VA"),
    (AVHWDeviceType::AV_HWDEVICE_TYPE_DXVA2, "DXVA2"),
];
#[cfg(target_os = "macos")]
const TYPES: &[(AVHWDeviceType, &str)] = &[(AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX, "VideoToolbox")];
#[cfg(all(unix, not(target_os = "macos")))]
const TYPES: &[(AVHWDeviceType, &str)] = &[
    (AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI, "VAAPI"),
    (AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA, "CUDA"),
];

/// Whether the libraries VA-API (and Quick Sync on Linux) needs are installed. The bundled FFmpeg loads them
/// on first use and aborts the whole program when one is missing, so ask before touching either.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn vaapi_libraries() -> bool {
    use std::ffi::{CStr, c_char, c_int, c_void};
    unsafe extern "C" {
        fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
    }
    const RTLD_LAZY: c_int = 1;
    const LIBS: [&CStr; 5] = [
        c"libva.so.2",
        c"libva-drm.so.2",
        c"libva-x11.so.2",
        c"libdrm.so.2",
        c"libX11.so.6",
    ];
    // SAFETY: valid C strings; these system libraries stay loaded, as they do when FFmpeg uses them.
    LIBS.iter().all(|l| unsafe { !dlopen(l.as_ptr(), RTLD_LAZY).is_null() })
}
#[cfg(not(all(unix, not(target_os = "macos"))))]
pub fn vaapi_libraries() -> bool {
    true
}

/// Names of all encoders in the linked FFmpeg.
pub fn encoder_names() -> Vec<&'static str> {
    let mut at = std::ptr::null_mut();
    // SAFETY: `at` belongs to this walk alone; the codecs and their names live as long as the program.
    std::iter::from_fn(|| unsafe { av_codec_iterate(&mut at).as_ref() })
        .filter(|c| unsafe { av_codec_is_encoder(*c) } != 0)
        .filter_map(|c| unsafe { std::ffi::CStr::from_ptr(c.name) }.to_str().ok())
        .collect()
}

/// Whether a file with the extension `ext` can hold what `encoder` writes, as far as FFmpeg knows.
pub fn fits(encoder: &str, ext: &str) -> bool {
    ffmpeg_next::encoder::find_by_name(encoder).is_some_and(|codec| holds(codec.id(), ext))
}

/// Whether a file with the extension `ext` can hold a stream of this codec, as far as FFmpeg knows.
pub fn holds(codec: ffmpeg_next::codec::Id, ext: &str) -> bool {
    let Ok(name) = std::ffi::CString::new(format!("a.{ext}")) else {
        return false;
    };
    // SAFETY: valid C strings, and a format that was found is static.
    unsafe {
        let format = av_guess_format(std::ptr::null(), name.as_ptr(), std::ptr::null());
        !format.is_null() && avformat_query_codec(format, codec.into(), FF_COMPLIANCE_NORMAL) != 0
    }
}

/// Makes `to` a stream like `from` in another kind of file, for copying packets over. `mp4`: the new file is an MP4
/// or MOV, whose HEVC Apple's players only take under the name `hvc1`. Returns by how many frames the decoding order
/// runs ahead of the picture (B-frames).
pub fn copy_stream(from: &ffmpeg_next::Stream, to: &mut ffmpeg_next::StreamMut, mp4: bool) -> i32 {
    to.set_parameters(from.parameters());
    // SAFETY: both streams are borrowed for the call; plain fields are written, before the header is.
    unsafe {
        let (from, to) = (&*from.as_ptr(), &mut *to.as_mut_ptr());
        let hevc = from
            .codecpar
            .as_ref()
            .is_some_and(|p| p.codec_id == AVCodecID::AV_CODEC_ID_HEVC);
        // The old container's name for the codec means nothing in the new one; 0 lets FFmpeg choose.
        (*to.codecpar).codec_tag = if mp4 && hevc { u32::from_le_bytes(*b"hvc1") } else { 0 };
        to.disposition = from.disposition;
        to.sample_aspect_ratio = from.sample_aspect_ratio;
        to.avg_frame_rate = from.avg_frame_rate;
        to.time_base = from.time_base;
        (*to.codecpar).video_delay
    }
}

fn disabled() -> bool {
    std::env::var("YARUMI_HWDEC").is_ok_and(|v| matches!(v.trim(), "0" | "off" | "false" | "no"))
}

/// Shared device reference per type (created once; `None` if it failed to open).
struct Device(*mut AVBufferRef);
// SAFETY: hwdevice contexts are reference counted and FFmpeg locks the device where decoding needs it;
// the pointer is only used to take new references.
unsafe impl Send for Device {}

fn device(i: usize) -> Option<*mut AVBufferRef> {
    static DEVICES: OnceLock<Mutex<Vec<Option<Option<Device>>>>> = OnceLock::new();
    let mut devices = DEVICES
        .get_or_init(|| Mutex::new((0..TYPES.len()).map(|_| None).collect()))
        .lock()
        .ok()?;
    devices[i]
        .get_or_insert_with(|| {
            if TYPES[i].1 == "VAAPI" && !vaapi_libraries() {
                tracing::info!("VAAPI unavailable (libva is not installed)");
                return None;
            }
            let mut dev = std::ptr::null_mut();
            // SAFETY: plain FFI call with a valid out-pointer; null device name and options mean defaults.
            let r = unsafe { av_hwdevice_ctx_create(&mut dev, TYPES[i].0, std::ptr::null(), std::ptr::null_mut(), 0) };
            if r < 0 {
                tracing::info!("{} device unavailable ({})", TYPES[i].1, ffmpeg_next::Error::from(r));
            }
            (r >= 0).then_some(Device(dev))
        })
        .as_ref()
        .map(|d| d.0)
}

/// Name of the first hardware decoding API whose device opens here, or why there is none.
pub fn available() -> Result<&'static str, String> {
    crate::init();
    if disabled() {
        return Err("turned off with YARUMI_HWDEC".into());
    }
    (0..TYPES.len())
        .find(|&i| device(i).is_some())
        .map(|i| TYPES[i].1)
        .ok_or_else(|| {
            format!(
                "no {} device opened",
                TYPES.iter().map(|t| t.1).collect::<Vec<_>>().join(" / ")
            )
        })
}

unsafe extern "C" fn get_format(ctx: *mut AVCodecContext, mut fmts: *const AVPixelFormat) -> AVPixelFormat {
    // SAFETY: FFmpeg passes a list terminated by AV_PIX_FMT_NONE; `opaque` holds the wanted format.
    unsafe {
        let want = (*ctx).opaque as isize as i32;
        let first = *fmts;
        while *fmts != AVPixelFormat::AV_PIX_FMT_NONE {
            if *fmts as i32 == want {
                return *fmts;
            }
            fmts = fmts.add(1);
        }
        first // hardware not offered (or its setup failed): the software format
    }
}

/// Attaches a hardware device to a decoder context that is not opened yet. Returns the API name and the
/// hardware pixel format frames will have when it is used.
pub fn attach(ctx: &mut ffmpeg_next::codec::context::Context) -> Option<(&'static str, AVPixelFormat)> {
    let codec = ffmpeg_next::decoder::find(ctx.id())?;
    // SAFETY: a registered decoder; FFmpeg's codec descriptors are static.
    let codec: *const AVCodec = unsafe { codec.as_ptr() };
    if disabled() {
        return None;
    }
    // SAFETY: `Context` owns a valid codec context; ffmpeg-next opens it only in `decoder()`, later.
    let ctx: *mut AVCodecContext = unsafe { ctx.as_mut_ptr() };
    for (i, (kind, name)) in TYPES.iter().enumerate() {
        let mut n = 0;
        let fmt = loop {
            // SAFETY: valid codec; returns null past the last configuration.
            let cfg = unsafe { avcodec_get_hw_config(codec, n) };
            if cfg.is_null() {
                break None;
            }
            // SAFETY: non-null configuration owned by the codec.
            let cfg = unsafe { &*cfg };
            if cfg.methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX as i32 != 0 && cfg.device_type == *kind {
                break Some(cfg.pix_fmt);
            }
            n += 1;
        };
        let (Some(fmt), Some(dev)) = (fmt, fmt.and_then(|_| device(i))) else {
            continue;
        };
        // SAFETY: `ctx` is valid and unopened; it takes its own device reference (freed with the context).
        unsafe {
            let r = av_buffer_ref(dev);
            if r.is_null() {
                return None;
            }
            (*ctx).hw_device_ctx = r;
            (*ctx).opaque = fmt as i32 as isize as *mut _;
            (*ctx).get_format = Some(get_format);
        }
        return Some((name, fmt));
    }
    None
}

/// Copies a hardware frame to system memory (NV12 or similar, by the device).
pub fn download(
    frame: &ffmpeg_next::util::frame::Video,
) -> Result<ffmpeg_next::util::frame::Video, ffmpeg_next::Error> {
    let mut sw = ffmpeg_next::util::frame::Video::empty();
    // SAFETY: both frames are valid; the destination is empty, so FFmpeg allocates its buffers.
    let r = unsafe { ffmpeg_next::ffi::av_hwframe_transfer_data(sw.as_mut_ptr(), frame.as_ptr(), 0) };
    if r < 0 {
        Err(ffmpeg_next::Error::from(r))
    } else {
        Ok(sw)
    }
}
