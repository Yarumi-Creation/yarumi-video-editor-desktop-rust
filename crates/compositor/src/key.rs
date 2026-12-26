//! Chroma keying on 8-bit sRGB pixels (the GPU compositor runs the same maths in effects.wgsl): alpha from how far a pixel's BT.709 Cb/Cr vector is from the key's,
//! measured relative to the key's own chroma (so a shadowed backdrop, with the same hue but less chroma,
//! still keys), then spill suppression of the key's dominant channel.

use yarumi_media::VideoFrame;
use yarumi_timeline::{ChromaKey, KeyBy};

/// Weight of a chroma-strength difference against a hue difference: darker or paler versions of the key
/// count as closer than other hues.
const STRENGTH_WEIGHT: f32 = 0.25;

fn chroma([r, g, b]: [f32; 3]) -> [f32; 2] {
    [-0.1146 * r - 0.3854 * g + 0.5 * b, 0.5 * r - 0.4542 * g - 0.0458 * b]
}

/// Key chroma direction and length, tolerance edges, spill and dominant channel (shared with effects.wgsl).
pub(crate) struct Params {
    pub dir: [f32; 2],
    pub klen: f32,
    pub t0: f32,
    pub t1: f32,
    pub spill: f32,
    pub dom: usize,
    /// 1 colour, 2 dark, 3 bright.
    pub by: f32,
}

pub(crate) fn params(k: &ChromaKey) -> Params {
    let kc = chroma(k.color.map(|v| v as f32 / 255.0));
    let klen = (kc[0] * kc[0] + kc[1] * kc[1]).sqrt().max(1e-4);
    let t0 = k.tolerance / 100.0;
    Params {
        dir: [kc[0] / klen, kc[1] / klen],
        klen,
        t0,
        t1: t0 + (k.softness / 100.0).max(1e-4),
        // Only a coloured backdrop throws its colour on the subject.
        spill: if k.by == KeyBy::Colour { k.spill / 100.0 } else { 0.0 },
        // The channel the backdrop is strongest in (green or blue screens) carries the spill.
        dom: (0..3).max_by_key(|&i| k.color[i]).unwrap_or(1),
        by: match k.by {
            KeyBy::Colour => 1.0,
            KeyBy::Dark => 2.0,
            KeyBy::Bright => 3.0,
        },
    }
}

/// Keys `f` in place: alpha is multiplied by the key's transparency, colour channels get spill removed.
pub fn apply(f: &mut VideoFrame, k: &ChromaKey) {
    let unit = |c: [u8; 3]| c.map(|v| v as f32 / 255.0);
    let Params {
        dir,
        klen,
        t0,
        t1,
        spill,
        dom,
        by,
    } = params(k);
    let (o1, o2) = ((dom + 1) % 3, (dom + 2) % 3);
    for px in f.rgba.as_chunks_mut::<4>().0 {
        let c = chroma(unit([px[0], px[1], px[2]]));
        // In units of the key's chroma: `along` is 1 for the key, 0 for grey; `across` is the hue error.
        let along = (c[0] * dir[0] + c[1] * dir[1]) / klen;
        let across = (c[0] * dir[1] - c[1] * dir[0]).abs() / klen;
        let light = (0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32) / 255.0;
        let d = if by == 1.0 {
            (across * across + STRENGTH_WEIGHT * (along.min(1.0) - 1.0).powi(2)).sqrt()
        } else if by == 2.0 {
            light
        } else {
            1.0 - light
        };
        let t = ((d - t0) / (t1 - t0)).clamp(0.0, 1.0);
        let keep = t * t * (3.0 - 2.0 * t);
        px[3] = (px[3] as f32 * keep).round() as u8;
        let limit = (px[o1] as f32 + px[o2] as f32) / 2.0;
        if spill > 0.0 && px[dom] as f32 > limit {
            px[dom] = (limit + (px[dom] as f32 - limit) * (1.0 - spill)).round() as u8;
        }
    }
}

/// The steps after keying, in order: grow by whole pixels (below zero shrink), soften with a Gaussian of this
/// sigma, show the matte. `px` is the size of a 1080-line pixel in the frame.
pub(crate) fn edge_steps(k: &ChromaKey, px: f32) -> (i32, Option<f32>, bool) {
    let sigma = Some(k.feather * px / 2.0).filter(|s| *s >= 0.3);
    ((k.grow * px).round() as i32, sigma, k.show_matte)
}

/// `edge_steps` carried out on the alpha of `f`; colours stay.
pub fn edges(f: &mut VideoFrame, k: &ChromaKey, px: f32) {
    let (grow, sigma, show) = edge_steps(k, px);
    if grow != 0 {
        along_both(f, grow.abs(), |near| {
            let a = near.map(|(_, a)| a);
            if grow > 0 {
                a.fold(0.0, f32::max)
            } else {
                a.fold(255.0, f32::min)
            }
        });
    }
    if let Some(sigma) = sigma {
        along_both(f, (3.0 * sigma).ceil() as i32, |near| {
            let (sum, all) = near.fold((0.0, 0.0), |(sum, all), (i, a)| {
                let w = (-(i * i) as f32 / (2.0 * sigma * sigma)).exp();
                (sum + w * a, all + w)
            });
            sum / all
        });
    }
    if show {
        for p in f.rgba.as_chunks_mut::<4>().0 {
            *p = [p[3], p[3], p[3], 255];
        }
    }
}

/// Replaces each alpha by `op` of those up to `r` pixels to both sides in its row, then in its column. `op` gets
/// distances and alphas; beyond the border the last one repeats.
fn along_both(f: &mut VideoFrame, r: i32, op: impl Fn(&mut dyn Iterator<Item = (i32, f32)>) -> f32) {
    let (w, h) = (f.width as i32, f.height as i32);
    for (dx, dy) in [(1, 0), (0, 1)] {
        let old: Vec<u8> = f.rgba.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
        for (i, p) in f.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i as i32 % w, i as i32 / w);
            let at = |d: i32| {
                let (x, y) = ((x + dx * d).clamp(0, w - 1), (y + dy * d).clamp(0, h - 1));
                (d, old[(y * w + x) as usize] as f32)
            };
            p[3] = op(&mut (-r..=r).map(at)).round() as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_core::Rational;

    fn key(pixels: &[[u8; 4]], k: &ChromaKey) -> Vec<[u8; 4]> {
        let mut f = VideoFrame {
            width: pixels.len() as u32,
            height: 1,
            rgba: pixels.concat(),
            time: Rational::ZERO,
        };
        apply(&mut f, k);
        f.rgba.as_chunks::<4>().0.to_vec()
    }

    #[test]
    fn keys_the_backdrop_and_keeps_the_subject() {
        let k = ChromaKey::new(ChromaKey::GREEN);
        let out = key(
            &[
                [0, 177, 64, 255], // the backdrop
                [0, 90, 32, 255],  // the backdrop in shadow: same hue, half the chroma
                [0, 230, 40, 255], // a brighter, more saturated green
                [200, 60, 50, 255],
                [230, 200, 180, 255], // skin
                [128, 128, 128, 200],
            ],
            &k,
        );
        assert_eq!(out[0][3], 0);
        assert_eq!(out[1][3], 0, "shadowed backdrop keyed: {:?}", out[1]);
        assert_eq!(out[2][3], 0, "saturated green keyed");
        assert_eq!(out[3], [200, 60, 50, 255], "red untouched");
        assert_eq!(out[4][3], 255, "skin opaque");
        assert_eq!(out[5], [128, 128, 128, 200], "grey: no spill, alpha kept");
    }

    #[test]
    fn brightness_keys_and_edges() {
        let greys = [0, 60, 128, 255].map(|v| [v, v, v, 255]);
        let alphas = |by| {
            let mut k = ChromaKey::new(ChromaKey::GREEN);
            k.by = by;
            key(&greys, &k).iter().map(|p| p[3]).collect::<Vec<_>>()
        };
        assert_eq!(alphas(KeyBy::Dark), [0, 0, 255, 255]);
        assert_eq!(alphas(KeyBy::Bright), [255, 255, 255, 0]);

        // A dot of 3 x 3 in the middle of 9 x 9.
        let dot = |k: &ChromaKey| {
            let inside = |i: i32| (3..6).contains(&(i % 9)) && (3..6).contains(&(i / 9));
            let mut f = VideoFrame {
                width: 9,
                height: 9,
                rgba: (0..81)
                    .flat_map(|i| [9, 8, 7, if inside(i) { 255 } else { 0 }])
                    .collect(),
                time: Rational::ZERO,
            };
            edges(&mut f, k, 1.0);
            f.rgba.as_chunks::<4>().0.to_vec()
        };
        let mut k = ChromaKey::new(ChromaKey::GREEN);
        let count = |v: Vec<[u8; 4]>| v.iter().filter(|p| p[3] == 255).count();
        k.grow = 1.0;
        assert_eq!(count(dot(&k)), 25);
        k.grow = -1.0;
        assert_eq!(count(dot(&k)), 1);
        (k.grow, k.feather) = (0.0, 2.0);
        let soft = dot(&k);
        assert!(soft[40][3] < 255 && soft[40][3] > soft[38][3] && soft[38][3] > 0);
        assert_eq!(soft[38][..3], [9, 8, 7], "colours stay");
        k.show_matte = true;
        assert_eq!(dot(&k)[38], [soft[38][3], soft[38][3], soft[38][3], 255]);
    }

    #[test]
    fn softness_gives_partial_alpha_and_spill_pulls_green_down() {
        let mut k = ChromaKey::new(ChromaKey::GREEN);
        k.tolerance = 10.0;
        k.softness = 60.0;
        let out = key(&[[90, 150, 90, 255]], &k);
        assert!(out[0][3] > 0 && out[0][3] < 255, "partly transparent: {:?}", out[0]);
        assert!(out[0][1] < 150 && out[0][1] >= 90, "green spill reduced: {:?}", out[0]);
        k.spill = 0.0;
        assert_eq!(key(&[[90, 150, 90, 255]], &k)[0][1], 150, "no spill suppression at 0 %");
        k.spill = 100.0;
        assert_eq!(
            key(&[[90, 150, 90, 255]], &k)[0][1],
            90,
            "full suppression clamps to the others"
        );
    }
}
