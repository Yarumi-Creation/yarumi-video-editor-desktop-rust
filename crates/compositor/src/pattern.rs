//! Gradients, geometric patterns and noise. This is the reference for pattern.wgsl, which uses the same maths.

use yarumi_core::Rational;
use yarumi_media::VideoFrame;
use yarumi_timeline::{BANDS, Pattern, PatternKind};

/// A pattern at one moment, for any picture size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PatternLook {
    pub pattern: Pattern,
    /// Size of one repeat as a fraction of the picture's height.
    pub size: f32,
    /// Degrees, clockwise.
    pub angle: f32,
    /// Moves gradients and shapes by this many repeats; noise and cells change over it instead.
    pub shift: f32,
    /// 0 = two flat colours, 1 = the full transition between them.
    pub soft: f32,
    /// Height of each bar of a spectrum, 0..1.
    pub bands: [f32; BANDS],
}

impl PatternLook {
    /// The values pattern.wgsl gets, for a picture `h` pixels high.
    pub(crate) fn uniforms(&self, w: u32, h: u32) -> [f32; 36] {
        let p = &self.pattern;
        let px = (self.size * h as f32).max(1.0);
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let kind = PatternKind::ALL.iter().position(|k| *k == p.kind).unwrap_or(0);
        let mut u = [0.0; 36];
        u[..4].copy_from_slice(&p.from.map(f32::from));
        u[4..8].copy_from_slice(&p.to.map(f32::from));
        // Never sharper than about a pixel, so hard edges stay smooth.
        let soft = self.soft.clamp(0.0, 1.0).max((2.0 / px).min(1.0));
        let detail = p.detail.clamp(1, Pattern::MAX_DETAIL) as f32;
        u[8..18].copy_from_slice(&[
            w as f32 / 2.0,
            h as f32 / 2.0,
            sin,
            cos,
            px,
            self.shift,
            soft,
            kind as f32,
            detail,
            p.seed as f32,
        ]);
        u[20..].copy_from_slice(&self.bands);
        u
    }
}

/// 1 at whole numbers, 0 halfway between them.
fn tri(t: f32) -> f32 {
    ((t - t.floor()) * 2.0 - 1.0).abs()
}

pub(crate) fn hash(x: i32, y: i32, z: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h = (h ^ (h >> 16)).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

/// Gradient noise, about -1 to 1.
pub(crate) fn noise(p: [f32; 3], seed: u32) -> f32 {
    let i = p.map(|v| v.floor() as i32);
    let f = p.map(|v| v - v.floor());
    let u = f.map(|t| t * t * t * (t * (t * 6.0 - 15.0) + 10.0));
    let corner = |dx: i32, dy: i32, dz: i32| {
        let h = hash(
            i[0].wrapping_add(dx),
            i[1].wrapping_add(dy),
            i[2].wrapping_add(dz),
            seed,
        ) & 15;
        let (x, y, z) = (f[0] - dx as f32, f[1] - dy as f32, f[2] - dz as f32);
        let a = if h < 8 { x } else { y };
        let b = if h < 4 {
            y
        } else if h == 12 || h == 14 {
            x
        } else {
            z
        };
        (if h & 1 == 0 { a } else { -a }) + (if h & 2 == 0 { b } else { -b })
    };
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let plane = |dz| {
        mix(
            mix(corner(0, 0, dz), corner(1, 0, dz), u[0]),
            mix(corner(0, 1, dz), corner(1, 1, dz), u[0]),
            u[1],
        )
    };
    mix(plane(0), plane(1), u[2])
}

/// Layers of noise, each twice as fine and half as strong, scaled to about -1..1 (0..1 when `creased`).
fn fractal(x: f32, y: f32, z: f32, detail: u32, seed: u32, creased: bool) -> f32 {
    let (mut sum, mut total, mut amp, mut freq) = (0.0, 0.0, 1.0, 1.0);
    for i in 0..detail {
        let n = noise([x * freq, y * freq, z], seed.wrapping_add(i * 7919));
        sum += amp * if creased { n.abs() } else { n };
        total += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    sum / total
}

/// Distance to the nearest of the points scattered one to a cell; they circle as `shift` grows.
fn cells(x: f32, y: f32, shift: f32, seed: u32) -> f32 {
    let (cx, cy) = (x.floor(), y.floor());
    let mut best = 8.0f32;
    for dy in -1..=1 {
        for dx in -1..=1 {
            let at = |k| {
                let h = hash((cx as i32).wrapping_add(dx), (cy as i32).wrapping_add(dy), k, seed);
                let turn = (h & 0xffff) as f32 / 65536.0 + shift;
                0.5 + 0.4 * ((turn - turn.floor()) * std::f32::consts::TAU).sin()
            };
            let (px, py) = (cx + dx as f32 + at(0), cy + dy as f32 + at(1));
            best = best.min((px - x).hypot(py - y));
        }
    }
    best
}

/// Height of the tallest bar of a spectrum, in bar widths.
const BAR: f32 = 8.0;

/// Below 0.5 inside the bars, which stand side by side around the middle; above it outside.
fn bars(x: f32, y: f32, bands: &[f32]) -> f32 {
    let x = x + bands.len() as f32 / 2.0;
    let b = x.floor();
    if b < 0.0 || b >= bands.len() as f32 {
        return 1.0;
    }
    // A quiet band is still a line.
    let half = (bands[b as usize] * BAR / 2.0).max(0.05);
    let side = (x - b - 0.5).abs() - 0.4;
    0.5 + side.max((y - BAR / 2.0 + half).abs() - half)
}

/// Place between the two colours, 0..1, at (x, y) in repeats from the middle.
fn field(kind: PatternKind, x: f32, y: f32, shift: f32, detail: u32, seed: u32, bands: &[f32]) -> f32 {
    match kind {
        PatternKind::Linear => x + 0.5 + shift,
        PatternKind::Radial => x.hypot(y) * 2.0 + shift,
        PatternKind::Conical => {
            let t = y.atan2(x) / std::f32::consts::TAU + shift;
            t - t.floor()
        }
        PatternKind::Stripes => tri(x + shift),
        PatternKind::Rings => tri(x.hypot(y) - shift),
        PatternKind::Waves => tri(x + shift + 0.25 * (y * std::f32::consts::TAU).sin()),
        PatternKind::Checker => 0.5 + 0.5 * (tri(x + shift) * 2.0 - 1.0) * (tri(y) * 2.0 - 1.0),
        PatternKind::Grid => tri(x + shift).max(tri(y)).powi(8),
        PatternKind::Dots => {
            let (u, v) = (x + shift, y);
            1.0 - 2.0 * (u - u.floor() - 0.5).hypot(v - v.floor() - 0.5)
        }
        PatternKind::Noise => 0.5 + 0.8 * fractal(x, y, shift, detail, seed, false),
        PatternKind::Turbulence => 1.8 * fractal(x, y, shift, detail, seed, true),
        PatternKind::Cells => cells(x, y, shift, seed),
        PatternKind::Spectrum => bars(x + shift, y, bands),
    }
}

pub(crate) fn draw(look: &PatternLook, w: u32, h: u32) -> VideoFrame {
    let u = look.uniforms(w, h);
    let [cx, cy, sin, cos, px, shift, soft] = [u[8], u[9], u[10], u[11], u[12], u[13], u[14]];
    let (detail, seed) = (u[16] as u32, u[17] as u32);
    let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
    for row in 0..h {
        for col in 0..w {
            let (dx, dy) = (col as f32 + 0.5 - cx, row as f32 + 0.5 - cy);
            let (x, y) = ((dx * cos + dy * sin) / px, (dy * cos - dx * sin) / px);
            let v = field(look.pattern.kind, x, y, shift, detail, seed, &u[20..]).clamp(0.0, 1.0);
            let t = ((v - 0.5) / soft + 0.5).clamp(0.0, 1.0);
            rgba.extend((0..4).map(|c| (u[c] + (u[c + 4] - u[c]) * t).round() as u8));
        }
    }
    VideoFrame {
        width: w,
        height: h,
        rgba,
        time: Rational::ZERO,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(kind: PatternKind) -> PatternLook {
        PatternLook {
            pattern: Pattern {
                kind,
                from: [0, 0, 0, 255],
                to: [255, 255, 255, 255],
                ..Default::default()
            },
            size: 0.5,
            angle: 0.0,
            shift: 0.0,
            soft: 1.0,
            bands: std::array::from_fn(|i| i as f32 / 15.0),
        }
    }

    #[test]
    fn patterns_lie_where_they_should() {
        let at = |l: PatternLook, x: u32, y: u32| draw(&l, 64, 64).rgba[((y * 64 + x) * 4) as usize];
        // A gradient half the height wide: flat outside the middle.
        let l = look(PatternKind::Linear);
        assert_eq!((at(l, 2, 32), at(l, 61, 32)), (0, 255));
        assert!((at(l, 32, 5) as i32 - 128).abs() < 8);
        // Turned a quarter clockwise it runs downwards.
        let down = PatternLook { angle: 90.0, ..l };
        assert_eq!((at(down, 32, 2), at(down, 32, 61)), (0, 255));
        assert!(at(look(PatternKind::Radial), 32, 32) < 16 && at(look(PatternKind::Radial), 60, 32) == 255);
        // Hard checks: neighbours differ, and one repeat further on it is the same again.
        let l = PatternLook {
            soft: 0.0,
            ..look(PatternKind::Checker)
        };
        let (a, b, c) = (at(l, 32, 32), at(l, 48, 32), at(l, 0, 0));
        assert!(a.abs_diff(b) == 255 && a == c, "{a} {b} {c}");
    }

    #[test]
    fn bars_are_as_high_as_their_bands() {
        let mut l = look(PatternKind::Spectrum);
        (l.size, l.soft) = (1.0 / 16.0, 0.0);
        l.bands = [0.5; BANDS];
        l.bands[3] = 1.0;
        // 160 wide, 160 high: bars 10 px wide and at most 80 px high, standing on y = 120.
        let px = draw(&l, 160, 160);
        let black = |x: usize| (0..160).filter(|y| px.rgba[(y * 160 + x) * 4] < 128).count() as i32;
        assert!((black(35) - 80).abs() <= 1 && (black(75) - 40).abs() <= 1);
        assert_eq!(black(40), 0);
    }

    #[test]
    fn every_pattern_is_drawn_and_random_ones_follow_their_seed() {
        for kind in PatternKind::ALL {
            let l = look(kind);
            let a = draw(&l, 64, 36).rgba;
            let (lo, hi) = a
                .as_chunks::<4>()
                .0
                .iter()
                .fold((255, 0), |(l, h), p| (p[0].min(l), p[0].max(h)));
            assert!(hi - lo > 90, "{kind:?} spans {lo}..{hi}");
            assert_eq!(a, draw(&l, 64, 36).rgba);
            let other = PatternLook {
                pattern: Pattern { seed: 9, ..l.pattern },
                ..l
            };
            assert_eq!(a != draw(&other, 64, 36).rgba, kind.is_random(), "{kind:?}");
            let moved = PatternLook { shift: 0.3, ..l };
            assert_ne!(a, draw(&moved, 64, 36).rgba, "{kind:?}");
        }
    }
}
