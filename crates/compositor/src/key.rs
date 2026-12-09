//! Chroma keying on 8-bit sRGB pixels (the GPU compositor runs the same maths in effects.wgsl): alpha from how far a pixel's BT.709 Cb/Cr vector is from the key's,
//! measured relative to the key's own chroma (so a shadowed backdrop, with the same hue but less chroma,
//! still keys), then spill suppression of the key's dominant channel.

use yarumi_media::VideoFrame;
use yarumi_timeline::ChromaKey;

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
        spill: k.spill / 100.0,
        // The channel the backdrop is strongest in (green or blue screens) carries the spill.
        dom: (0..3).max_by_key(|&i| k.color[i]).unwrap_or(1),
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
    } = params(k);
    let (o1, o2) = ((dom + 1) % 3, (dom + 2) % 3);
    for px in f.rgba.as_chunks_mut::<4>().0 {
        let c = chroma(unit([px[0], px[1], px[2]]));
        // In units of the key's chroma: `along` is 1 for the key, 0 for grey; `across` is the hue error.
        let along = (c[0] * dir[0] + c[1] * dir[1]) / klen;
        let across = (c[0] * dir[1] - c[1] * dir[0]).abs() / klen;
        let d = (across * across + STRENGTH_WEIGHT * (along.min(1.0) - 1.0).powi(2)).sqrt();
        let t = ((d - t0) / (t1 - t0)).clamp(0.0, 1.0);
        let keep = t * t * (3.0 - 2.0 * t);
        px[3] = (px[3] as f32 * keep).round() as u8;
        let limit = (px[o1] as f32 + px[o2] as f32) / 2.0;
        if spill > 0.0 && px[dom] as f32 > limit {
            px[dom] = (limit + (px[dom] as f32 - limit) * (1.0 - spill)).round() as u8;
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
