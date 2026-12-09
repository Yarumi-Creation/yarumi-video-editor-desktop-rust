//! Gaussian blur approximated by three box blurs per axis (running sums, so the cost does not grow with
//! the radius). The CPU compositor's blur; the GPU compositor runs its own pass (effects.wgsl).

use yarumi_media::VideoFrame;

/// Box widths whose three passes approximate a Gaussian of `sigma` (Kutskir's "boxes for Gauss").
fn boxes(sigma: f32) -> [usize; 3] {
    let n = 3.0;
    let w_ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
    let mut wl = w_ideal.floor() as i64;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wu = wl + 2;
    let wlf = wl as f32;
    let m = ((12.0 * sigma * sigma - n * wlf * wlf - 4.0 * n * wlf - 3.0 * n) / (-4.0 * wlf - 4.0)).round() as i64;
    std::array::from_fn(|i| (if (i as i64) < m { wl } else { wu }).max(1) as usize)
}

/// One box pass over `lines` lines of `len` pixels; pixel `i` of line `l` is at `l * line + i * step`
/// (in pixels). Edges repeat the border pixel.
fn box_pass(src: &[u8], dst: &mut [u8], lines: usize, len: usize, line: usize, step: usize, r: usize) {
    let div = (2 * r + 1) as u32;
    for l in 0..lines {
        let at = |i: isize, c: usize| src[(l * line + i.clamp(0, len as isize - 1) as usize * step) * 4 + c] as u32;
        for c in 0..4 {
            let mut sum: u32 = (-(r as isize)..=r as isize).map(|i| at(i, c)).sum();
            for i in 0..len {
                dst[(l * line + i * step) * 4 + c] = ((sum + div / 2) / div) as u8;
                sum += at(i as isize + r as isize + 1, c);
                sum -= at(i as isize - r as isize, c);
            }
        }
    }
}

/// Below this sigma the three boxes are too coarse (at sigma 1 they collapse to one 3-tap box), so the
/// exact kernel is used; it is cheap at these sizes and is what effects.wgsl computes at every size.
const EXACT_BELOW: f32 = 2.0;

/// One pass of the exact Gaussian kernel (taps out to 3 sigma), laid out like `box_pass`.
fn kernel_pass(src: &[u8], dst: &mut [u8], lines: usize, len: usize, line: usize, step: usize, sigma: f32) {
    let r = (3.0 * sigma).ceil() as isize;
    let weights: Vec<f32> = (-r..=r)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let total: f32 = weights.iter().sum();
    for l in 0..lines {
        for i in 0..len as isize {
            for c in 0..4 {
                let sum: f32 = (-r..=r)
                    .zip(&weights)
                    .map(|(k, w)| {
                        w * src[(l * line + (i + k).clamp(0, len as isize - 1) as usize * step) * 4 + c] as f32
                    })
                    .sum();
                dst[(l * line + i as usize * step) * 4 + c] = (sum / total).round() as u8;
            }
        }
    }
}

/// Blurs `f` with a Gaussian of radius ≈ 3 sigma, in pixels of `f`.
pub fn gaussian(mut f: VideoFrame, radius: f32) -> VideoFrame {
    let sigma = radius / 3.0;
    let (w, h) = (f.width as usize, f.height as usize);
    if sigma < 0.3 || w == 0 || h == 0 {
        return f;
    }
    let mut tmp = vec![0u8; f.rgba.len()];
    if sigma < EXACT_BELOW {
        kernel_pass(&f.rgba, &mut tmp, h, w, w, 1, sigma); // rows
        kernel_pass(&tmp, &mut f.rgba, w, h, 1, w, sigma); // columns
        return f;
    }
    for b in boxes(sigma) {
        let r = (b - 1) / 2;
        if r == 0 {
            continue;
        }
        box_pass(&f.rgba, &mut tmp, h, w, w, 1, r); // rows
        box_pass(&tmp, &mut f.rgba, w, h, 1, w, r); // columns
    }
    f
}

/// Unsharp mask: adds `amount` × (pixel − Gaussian-blurred pixel) to the colour channels; alpha is kept.
pub fn unsharp(f: VideoFrame, radius: f32, amount: f32) -> VideoFrame {
    // Below sigma 1 the three-box approximation degenerates to a no-op, so small previews keep a 3 px
    // floor (slightly wider than the full-resolution render).
    let blurred = gaussian(f.clone(), radius.max(3.0));
    let mut f = f;
    for (px, b) in f
        .rgba
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(blurred.rgba.as_chunks::<4>().0)
    {
        for c in 0..3 {
            let v = px[c] as f32 + amount * (px[c] as f32 - b[c] as f32);
            px[c] = v.round().clamp(0.0, 255.0) as u8;
        }
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_core::Rational;

    fn frame(w: u32, h: u32, rgba: Vec<u8>) -> VideoFrame {
        VideoFrame {
            width: w,
            height: h,
            rgba,
            time: Rational::ZERO,
        }
    }

    #[test]
    fn spreads_a_point_symmetrically_and_keeps_flat_areas() {
        let (w, h) = (41u32, 41u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        let centre = ((20 * w + 20) * 4) as usize;
        rgba[centre..centre + 4].copy_from_slice(&[255, 255, 255, 255]);
        let flat = frame(w, h, vec![90; (w * h * 4) as usize]);
        assert_eq!(gaussian(flat.clone(), 12.0).rgba, flat.rgba, "uniform image unchanged");

        // A bright square so the blurred values stay well above 8-bit rounding.
        for y in 15..26 {
            for x in 15..26 {
                let i = ((y * w + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let before: u32 = rgba.iter().step_by(4).map(|&v| v as u32).sum();
        let b = gaussian(frame(w, h, rgba), 9.0);
        let v = |x: u32, y: u32| b.rgba[((y * w + x) * 4) as usize];
        assert!(v(20, 20) < 255 && v(20, 20) > 150, "centre softened: {}", v(20, 20));
        assert_eq!(v(12, 20), v(28, 20), "symmetric left/right");
        assert_eq!(v(20, 12), v(20, 28), "symmetric up/down");
        assert!(v(12, 20) > 0 && v(3, 20) < v(12, 20), "falls off with distance");
        let after: u32 = b.rgba.iter().step_by(4).map(|&v| v as u32).sum();
        assert!(
            (after as f32 - before as f32).abs() / (before as f32) < 0.03,
            "{before} -> {after}"
        );
    }

    #[test]
    fn unsharp_raises_edge_contrast_and_keeps_flat_areas() {
        let flat = frame(8, 8, vec![120; 8 * 8 * 4]);
        assert_eq!(unsharp(flat.clone(), 3.0, 2.0).rgba, flat.rgba);
        // Vertical edge: dark left half, light right half.
        let (w, h) = (20u32, 4u32);
        let rgba = (0..w * h).flat_map(|i| {
            let v = if i % w < w / 2 { 80 } else { 160 };
            [v, v, v, 255]
        });
        let s = unsharp(frame(w, h, rgba.collect()), 3.0, 1.0);
        let v = |x: u32| s.rgba[((w + x) * 4) as usize];
        assert!(v(9) < 80 && v(10) > 160, "overshoot at the edge: {} {}", v(9), v(10));
        assert_eq!((v(0), v(19)), (80, 160), "far from the edge unchanged");
        assert_eq!(s.rgba[3], 255, "alpha kept");
        // A sub-pixel radius (small previews) still sharpens instead of collapsing to a no-op.
        let rgba: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                let v = if i % w < w / 2 { 80 } else { 160 };
                [v, v, v, 255]
            })
            .collect();
        let t = unsharp(frame(w, h, rgba), 0.5, 1.0);
        assert!(t.rgba[((w + 9) * 4) as usize] < 80, "small radius sharpens");
    }

    #[test]
    fn tiny_radius_is_a_no_op() {
        let f = frame(2, 1, vec![0, 0, 0, 255, 255, 255, 255, 255]);
        assert_eq!(gaussian(f.clone(), 0.5).rgba, f.rgba);
    }
}
