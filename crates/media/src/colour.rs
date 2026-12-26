//! Which colours the numbers of a YUV picture stand for.

use ffmpeg_next::color::{Range, Space};
use ffmpeg_next::format::Pixel;
use ffmpeg_next::software::scaling;
use ffmpeg_next::util::frame;

/// A matrix between YUV and RGB, and whether the values use all of 0–255 (instead of 16–235).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Yuv {
    pub space: Space,
    pub full: bool,
}

impl Yuv {
    /// What `frame` says; what it leaves out is guessed from the size, as players do.
    pub(crate) fn of(frame: &frame::Video) -> Self {
        let space = match frame.color_space() {
            Space::Unspecified | Space::RGB if frame.width() >= 1280 || frame.height() > 576 => Space::BT709,
            Space::Unspecified | Space::RGB => Space::SMPTE170M,
            s => s,
        };
        let full = frame.color_range() == Range::JPEG
            || matches!(
                frame.format(),
                Pixel::YUVJ420P | Pixel::YUVJ422P | Pixel::YUVJ444P | Pixel::YUVJ440P | Pixel::YUVJ411P
            );
        Self { space, full }
    }
}

/// Has `scaler` read or write YUV as `yuv`; the RGB side always uses all values.
#[allow(unsafe_code)]
pub fn set_yuv(scaler: &mut scaling::Context, yuv: Yuv) {
    use ffmpeg_next::ffi;
    let space = ffi::AVColorSpace::from(yuv.space) as i32;
    // SAFETY: the context is valid and borrowed mutably, and the tables are constants inside FFmpeg.
    unsafe {
        let table = ffi::sws_getCoefficients(space);
        let full = yuv.full as i32;
        // It refuses where neither side is YUV, and then there is nothing to set.
        ffi::sws_setColorspaceDetails(scaler.as_mut_ptr(), table, full, table, full, 0, 1 << 16, 1 << 16);
    }
}
