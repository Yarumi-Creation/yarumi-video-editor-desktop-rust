//! Video scopes computed from the preview frame: luma waveform, RGB histogram and vectorscope, as RGBA
//! images.
// shortcut: scopes read the preview frame (up to 960 px wide, 8-bit sRGB), not the full-resolution
// render; compute them from the export-size frame when scope accuracy matters.

/// Rec.709 luma of an sRGB pixel, 0..=255.
fn luma(p: &[u8; 4]) -> usize {
    ((p[0] as u32 * 2126 + p[1] as u32 * 7152 + p[2] as u32 * 722) / 10_000) as usize
}

/// Luma waveform: column x of the image shows the luma distribution of the matching source columns,
/// bright where many pixels share a level. Row 0 is white (255), the last row black (0).
pub fn waveform(rgba: &[u8], w: u32, h: u32, out_w: u32, out_h: u32) -> Vec<u8> {
    let (w, h, ow, oh) = (w as usize, h as usize, out_w as usize, out_h as usize);
    let mut counts = vec![0u32; ow * oh];
    let px = rgba.as_chunks::<4>().0;
    for y in 0..h {
        for x in 0..w {
            let col = x * ow / w.max(1);
            let row = (255 - luma(&px[y * w + x])) * (oh - 1) / 255;
            counts[row * ow + col] += 1;
        }
    }
    // Normalise so a level held by every pixel of a column saturates.
    let per_col = (h * w.div_ceil(ow)).max(1) as f32;
    let mut out = vec![0u8; ow * oh * 4];
    for (o, c) in out.as_chunks_mut::<4>().0.iter_mut().zip(&counts) {
        let v = if *c == 0 {
            0.0
        } else {
            (*c as f32 / per_col * 8.0).sqrt().min(1.0)
        };
        let g = (v * 255.0) as u8;
        *o = [g / 2, g, g / 2 + g / 4, 255];
    }
    out
}

/// Per-channel 256-bin histogram.
pub fn histogram_bins(rgba: &[u8]) -> [[u32; 256]; 3] {
    let mut bins = [[0u32; 256]; 3];
    for p in rgba.as_chunks::<4>().0 {
        for c in 0..3 {
            bins[c][p[c] as usize] += 1;
        }
    }
    bins
}

/// Histogram drawn additively (R, G, B) into a 256×`out_h` image, scaled to the tallest bin.
pub fn histogram(rgba: &[u8], out_h: u32) -> Vec<u8> {
    let bins = histogram_bins(rgba);
    let max = bins.iter().flatten().copied().max().unwrap_or(1).max(1) as f32;
    let oh = out_h as usize;
    let mut out = vec![0u8; 256 * oh * 4];
    for (c, ch) in bins.iter().enumerate() {
        for (x, &n) in ch.iter().enumerate() {
            let bar = ((n as f32 / max).sqrt() * oh as f32).round() as usize;
            for y in oh - bar.min(oh)..oh {
                let i = (y * 256 + x) * 4;
                out[i + c] = 220;
                out[i + 3] = 255;
            }
        }
    }
    for px in out.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    out
}

/// Rec.709 colour-difference of an sRGB pixel: (Cb, Cr), each in -0.5..=0.5.
fn chroma(p: &[u8; 4]) -> (f32, f32) {
    let [r, g, b] = [p[0], p[1], p[2]].map(|v| v as f32 / 255.0);
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    ((b - y) / 1.8556, (r - y) / 1.5748)
}

/// Vectorscope: a `size`×`size` plot of Cb (right) against Cr (up), brighter where more pixels fall, with
/// a 100 % saturation circle, the centre cross and dots at the six 100 % primaries and secondaries.
pub fn vectorscope(rgba: &[u8], size: u32) -> Vec<u8> {
    let n = size as usize;
    let at = |cb: f32, cr: f32| {
        let x = ((0.5 + cb) * (n - 1) as f32).round().clamp(0.0, (n - 1) as f32) as usize;
        let y = ((0.5 - cr) * (n - 1) as f32).round().clamp(0.0, (n - 1) as f32) as usize;
        y * n + x
    };
    let mut counts = vec![0u32; n * n];
    let px = rgba.as_chunks::<4>().0;
    for p in px {
        let (cb, cr) = chroma(p);
        counts[at(cb, cr)] += 1;
    }
    let total = px.len().max(1) as f32;
    let mut out = vec![0u8; n * n * 4];
    for (o, c) in out.as_chunks_mut::<4>().0.iter_mut().zip(&counts) {
        let v = if *c == 0 {
            0.0
        } else {
            (*c as f32 / total * 2000.0).sqrt().clamp(0.25, 1.0)
        };
        let g = (v * 255.0) as u8;
        *o = [g / 2, g, g / 2 + g / 4, 255];
    }
    // Graticule (drawn under the trace: only where the trace is dark).
    let mut mark = |i: usize, c: [u8; 4]| {
        let o = &mut out[i * 4..i * 4 + 4];
        if o[1] < 40 {
            o.copy_from_slice(&c);
        }
    };
    let dim = [60, 60, 70, 255];
    for k in 0..720 {
        let a = k as f32 / 720.0 * std::f32::consts::TAU;
        mark(at(0.5 * a.cos(), 0.5 * a.sin()), dim);
    }
    for d in -4i32..=4 {
        mark(at(d as f32 / (n - 1) as f32, 0.0), dim);
        mark(at(0.0, d as f32 / (n - 1) as f32), dim);
    }
    for c in [
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
        [0, 255, 255],
        [255, 0, 255],
        [255, 255, 0],
    ] {
        let (cb, cr) = chroma(&[c[0], c[1], c[2], 255]);
        for (dx, dy) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
            let step = 1.0 / (n - 1) as f32;
            mark(
                at(cb + dx as f32 * step, cr + dy as f32 * step),
                [c[0] / 2 + 40, c[1] / 2 + 40, c[2] / 2 + 40, 255],
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(c: [u8; 4], n: usize) -> Vec<u8> {
        c.repeat(n)
    }

    #[test]
    fn waveform_places_levels_by_luma() {
        // Left half black, right half white, 8x4 → 4x256 scope.
        let mut img = Vec::new();
        for _ in 0..4 {
            img.extend(solid([0, 0, 0, 255], 4));
            img.extend(solid([255, 255, 255, 255], 4));
        }
        let s = waveform(&img, 8, 4, 4, 256);
        let at = |x: usize, y: usize| s[(y * 4 + x) * 4 + 1];
        assert!(
            at(0, 255) > 0 && at(0, 0) == 0,
            "black at the bottom of the left columns"
        );
        assert!(at(3, 0) > 0 && at(3, 255) == 0, "white at the top of the right columns");
        assert_eq!(luma(&[255, 255, 255, 255]), 255);
    }

    #[test]
    fn vectorscope_places_neutral_at_the_centre_and_red_up_left() {
        let n = 65usize;
        let trace = |img: &[u8]| {
            let s = vectorscope(img, n as u32);
            // Brightest pixel = where the trace is.
            let i = (0..n * n).max_by_key(|i| s[i * 4 + 1]).unwrap();
            (i % n, i / n)
        };
        assert_eq!(trace(&solid([128, 128, 128, 255], 100)), (32, 32), "grey has no chroma");
        let (x, y) = trace(&solid([255, 0, 0, 255], 100));
        // Red: Cb ≈ -0.115, Cr = +0.5 → left of centre, top edge.
        assert!(x < 32 && x > 20 && y == 0, "{x} {y}");
        let (cb, cr) = chroma(&[0, 0, 255, 255]);
        assert!(
            (cb - 0.5).abs() < 1e-3 && cr < 0.0,
            "blue is right of centre: {cb} {cr}"
        );
    }

    #[test]
    fn histogram_counts_channels() {
        let img = [solid([10, 20, 30, 255], 3), solid([10, 200, 30, 255], 1)].concat();
        let b = histogram_bins(&img);
        assert_eq!((b[0][10], b[1][20], b[1][200], b[2][30]), (4, 3, 1, 4));
        let h = histogram(&img, 50);
        assert_eq!(h.len(), 256 * 50 * 4);
        assert_eq!(
            h[(49 * 256 + 10) * 4],
            220,
            "red bar at level 10 reaches the bottom row"
        );
    }
}
