//! FFmpeg/libav integration: probing, frame-accurate video decoding and resampled audio decoding.
//!
//! Decoders are long-lived and stateful: sequential requests decode forward without seeking, and a seek
//! only happens when the request jumps backwards or far ahead. They are not `Sync`; each worker thread
//! owns its own decoders.

mod audio;
mod colour;
mod filter;
mod hw;
mod loudness;
mod numbered;
mod probe;
mod video;

pub use audio::AudioDecoder;
pub use colour::{Yuv, set_yuv};
pub use filter::{apply_chain, validate_chain};
pub use hw::available as hardware_decoding;
pub use hw::{copy_stream, encoder_names, fits, holds, vaapi_libraries};
pub use loudness::{Loudness, LoudnessMeter};
pub use numbered::{Numbered, present};
pub use probe::{AudioInfo, MediaInfo, VideoInfo, probe};
pub use video::{VideoDecoder, VideoFrame};

use std::path::PathBuf;
use std::sync::Once;

#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("{path}: {source}")]
    Ffmpeg { path: PathBuf, source: ffmpeg_next::Error },
    #[error("{0}: no video stream")]
    NoVideo(PathBuf),
    #[error("{0}: no audio stream")]
    NoAudio(PathBuf),
    #[error("{0}: no decodable frame at the requested time")]
    NoFrame(PathBuf),
}

pub type Result<T> = std::result::Result<T, MediaError>;

/// Initializes libav once per process and keeps its logging quiet.
pub fn init() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if let Err(e) = ffmpeg_next::init() {
            tracing::error!("FFmpeg init failed: {e}");
        }
        ffmpeg_next::util::log::set_level(ffmpeg_next::util::log::Level::Error);
    });
}

/// Version string of the linked libavformat, e.g. "9.1" style "63.x.y".
pub fn backend_version() -> String {
    init();
    let v = ffmpeg_next::format::version();
    format!("libavformat {}.{}.{}", v >> 16, (v >> 8) & 0xff, v & 0xff)
}

fn ff(path: &std::path::Path) -> impl FnOnce(ffmpeg_next::Error) -> MediaError + '_ {
    move |source| MediaError::Ffmpeg {
        path: path.to_path_buf(),
        source,
    }
}

/// Converts an FFmpeg rational to an exact core rational, rejecting 0/0.
fn rational(r: ffmpeg_next::Rational) -> Option<yarumi_core::Rational> {
    (r.denominator() != 0 && r.numerator() != 0)
        .then(|| yarumi_core::Rational::new(r.numerator() as i64, r.denominator() as i64).ok())
        .flatten()
}
