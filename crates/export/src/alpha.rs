//! Transparent output.

use ffmpeg_next::format::Pixel;
use std::path::Path;

/// Exact ones first.
const FORMATS: [Pixel; 4] = [Pixel::RGBA, Pixel::BGRA, Pixel::YUVA420P, Pixel::YUVA444P10LE];

/// The pixel format with alpha that `codec` takes, when files such as `path` keep it.
pub(crate) fn format_for(codec: ffmpeg_next::Codec, path: &Path) -> Option<Pixel> {
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    let kept = match codec.name() {
        "prores_ks" => matches!(ext.as_str(), "mov" | "mkv"),
        "ffv1" => matches!(ext.as_str(), "mov" | "mkv" | "avi"),
        "libvpx-vp9" => matches!(ext.as_str(), "webm" | "mkv"),
        "png" | "tiff" | "libwebp" => true,
        _ => false,
    };
    let list: Vec<Pixel> = codec.video().ok()?.formats()?.collect();
    FORMATS.into_iter().find(|p| kept && list.contains(p))
}

/// Whether an export to `path` with this video encoder (or the one its extension asks for) can be transparent.
pub fn supports(encoder: &str, path: &Path) -> bool {
    let name = match crate::output_kind(path) {
        crate::Output::Av => encoder,
        crate::Output::Image(e) | crate::Output::Frames(e) => e,
        crate::Output::Audio(_) => return false,
    };
    ffmpeg_next::encoder::find_by_name(name).is_some_and(|c| format_for(c, path).is_some())
}

pub(crate) fn is_lossy(format: Pixel) -> bool {
    !matches!(format, Pixel::RGBA | Pixel::BGRA)
}

/// Gives pixels nobody sees the mean colour of the visible ones in their 16×16 block. Lossy codecs mix neighbouring
/// colours, so the black there would darken the edges of what is seen.
pub(crate) fn fill_hidden(rgba: &mut [u8], w: usize) {
    let px = rgba.as_chunks_mut::<4>().0;
    let h = px.len() / w;
    for (y0, x0) in (0..h).step_by(16).flat_map(|y| (0..w).step_by(16).map(move |x| (y, x))) {
        let rows = y0..(y0 + 16).min(h);
        let cols = x0..(x0 + 16).min(w);
        let (mut sum, mut seen) = ([0u32; 3], 0u32);
        for y in rows.clone() {
            for p in px[y * w..][cols.clone()].iter().filter(|p| p[3] > 0) {
                sum.iter_mut().zip(p).for_each(|(s, v)| *s += *v as u32);
                seen += 1;
            }
        }
        if seen > 0 && seen < (rows.len() * cols.len()) as u32 {
            let mean = sum.map(|s| (s / seen) as u8);
            for y in rows {
                for p in px[y * w..][cols.clone()].iter_mut().filter(|p| p[3] == 0) {
                    p[..3].copy_from_slice(&mean);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn hidden_pixels_take_the_colour_beside_them() {
        let (w, h) = (20, 18);
        let mut px = [0u8; 4].repeat(w * h);
        px[..4].copy_from_slice(&[200, 100, 50, 128]);
        super::fill_hidden(&mut px, w);
        let at = |x: usize, y: usize| px[(y * w + x) * 4..][..4].to_vec();
        assert_eq!(at(0, 0), [200, 100, 50, 128]);
        assert_eq!(at(15, 15), [200, 100, 50, 0]);
        assert_eq!(
            (at(16, 0), at(0, 16)),
            (vec![0; 4], vec![0; 4]),
            "blocks with nothing to see"
        );
    }
}
