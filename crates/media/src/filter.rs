//! FFmpeg filter chains run on single RGBA frames: the engine behind filter plugins. Chains come from
//! plugin manifests and project files, so they are checked against an allowlist of per-frame filters and
//! may not name files; a plugin cannot read or write anything or load code.

use crate::VideoFrame;
use ffmpeg_next::{filter, format::Pixel, frame};

/// Filters that work on one frame at a time and touch nothing outside it. None of them has an option that
/// names a file (`selectivecolor` is left out for its `psfile`, which can also be given positionally).
const ALLOWED: &[&str] = &[
    "boxblur",
    "chromashift",
    "colorbalance",
    "colorchannelmixer",
    "colorcontrast",
    "colorcorrect",
    "colorize",
    "colorlevels",
    "colortemperature",
    "convolution",
    "crop",
    "deband",
    "dilation",
    "drawbox",
    "drawgrid",
    "edgedetect",
    "erosion",
    "eq",
    "exposure",
    "format",
    "gblur",
    "geq",
    "hflip",
    "hue",
    "huesaturation",
    "lenscorrection",
    "lut",
    "lutrgb",
    "lutyuv",
    "median",
    "monochrome",
    "negate",
    "noise",
    "pad",
    "pixelize",
    "prewitt",
    "rgbashift",
    "roberts",
    "rotate",
    "scale",
    "sobel",
    "swapuv",
    "transpose",
    "unsharp",
    "vflip",
    "vibrance",
    "vignette",
];

/// Checks that `chain` is one linear chain of allowed filters with no file options.
pub fn validate_chain(chain: &str) -> Result<(), String> {
    if chain.trim().is_empty() {
        return Err("empty filter chain".into());
    }
    if chain.contains([';', '[', ']']) {
        return Err("only a single linear chain is allowed (no ';' or [labels])".into());
    }
    // FFmpeg unquotes and unescapes option text, so quotes or backslashes could spell a name the checks miss.
    if chain.contains(['\'', '"', '\\']) {
        return Err("quotes and backslashes are not allowed in plugin filter chains".into());
    }
    for part in chain.split(',') {
        let name = part.split('=').next().unwrap_or("").trim();
        if !ALLOWED.contains(&name) {
            return Err(format!("filter '{name}' is not allowed in plugins"));
        }
        if part.to_ascii_lowercase().contains("file") {
            return Err(format!("'{name}': options that name files are not allowed"));
        }
    }
    Ok(())
}

/// Runs `chain` on `f`; the result is RGBA (filters may change its size).
// shortcut: builds a new graph per frame (a few hundred µs); cache graphs per chain and size if plugin
// layers limit playback.
pub fn apply_chain(f: &VideoFrame, chain: &str) -> Result<VideoFrame, String> {
    validate_chain(chain)?;
    crate::init();
    let err = |stage: &'static str| move |e: ffmpeg_next::Error| format!("filter {stage}: {e}");
    let mut g = filter::Graph::new();
    let args = format!(
        "video_size={}x{}:pix_fmt=rgba:time_base=1/25:pixel_aspect=1/1",
        f.width, f.height
    );
    g.add(&filter::find("buffer").ok_or("no buffer filter")?, "in", &args)
        .map_err(err("source"))?;
    g.add(&filter::find("buffersink").ok_or("no buffersink filter")?, "out", "")
        .map_err(err("sink"))?;
    g.output("in", 0)
        .and_then(|p| p.input("out", 0))
        .and_then(|p| p.parse(&format!("{chain},format=rgba")))
        .map_err(err("chain"))?;
    g.validate().map_err(err("graph"))?;

    let mut input = frame::Video::new(Pixel::RGBA, f.width, f.height);
    let row = f.width as usize * 4;
    let stride = input.stride(0);
    for (y, src) in f.rgba.chunks_exact(row).enumerate() {
        input.data_mut(0)[y * stride..y * stride + row].copy_from_slice(src);
    }
    input.set_pts(Some(0));
    g.get("in")
        .ok_or("no source")?
        .source()
        .add(&input)
        .map_err(err("input"))?;
    let mut out = frame::Video::empty();
    g.get("out")
        .ok_or("no sink")?
        .sink()
        .frame(&mut out)
        .map_err(err("output"))?;
    let (w, h) = (out.width(), out.height());
    let (row, stride) = (w as usize * 4, out.stride(0));
    let mut rgba = Vec::with_capacity(row * h as usize);
    for y in 0..h as usize {
        rgba.extend_from_slice(&out.data(0)[y * stride..y * stride + row]);
    }
    Ok(VideoFrame {
        width: w,
        height: h,
        rgba,
        time: f.time,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_core::Rational;

    fn grey(v: u8) -> VideoFrame {
        VideoFrame {
            width: 4,
            height: 2,
            rgba: [v, v, v, 255].repeat(8),
            time: Rational::ZERO,
        }
    }

    #[test]
    fn chains_run_on_frames_and_unsafe_ones_are_refused() {
        let out = apply_chain(&grey(10), "negate").unwrap();
        assert_eq!((out.width, out.height), (4, 2));
        assert_eq!(&out.rgba[..4], &[245, 245, 245, 255]);
        let flipped = apply_chain(&grey(200), "hflip,lutrgb=r=0").unwrap();
        assert_eq!(&flipped.rgba[..3], &[0, 200, 200]);
        for bad in [
            "movie=secret.mp4",
            "negate;[a]null",
            "curves=psfile=x.acv",
            "drawtext=textfile=/etc/passwd",
            "signature=filename=out.bin",
            "selectivecolor=absolute:::::::::::x.acv",
            "eq=contrast=1,curves=psf'i'le=x.acv",
            "eq=contrast=1,curves=psf\\ile=x.acv",
            "",
        ] {
            assert!(validate_chain(bad).is_err(), "{bad} must be refused");
            assert!(apply_chain(&grey(1), bad).is_err());
        }
        assert!(apply_chain(&grey(1), "eq=contrast=notanumber").is_err());
    }
}
