//! The colour a layer's and the picture's colour below it make together (W3C Compositing and Blending Level 1), where both
//! cover fully. composite.wgsl holds the same maths.

use yarumi_timeline::BlendMode;

type Rgb = [f32; 3];

/// Modes that ordinary drawing on the GPU cannot do, as it has to know what is below.
pub(crate) fn needs_below(mode: BlendMode) -> bool {
    use BlendMode::*;
    !matches!(mode, Normal | Multiply | Screen | Add)
}

/// `s` of the layer with `d` below it, for modes of `needs_below`; other modes give `s`.
pub(crate) fn mix(mode: BlendMode, s: Rgb, d: Rgb) -> Rgb {
    let each = |f: fn(f32, f32) -> f32| std::array::from_fn(|i| f(s[i], d[i]));
    match mode {
        BlendMode::Darken => each(f32::min),
        BlendMode::Lighten => each(f32::max),
        BlendMode::Overlay => each(|s, d| hard(d, s)),
        BlendMode::HardLight => each(hard),
        BlendMode::SoftLight => each(soft),
        BlendMode::Dodge => each(|s, d| match () {
            _ if d <= 0.0 => 0.0,
            _ if s >= 1.0 => 1.0,
            _ => (d / (1.0 - s)).min(1.0),
        }),
        BlendMode::Burn => each(|s, d| match () {
            _ if d >= 1.0 => 1.0,
            _ if s <= 0.0 => 0.0,
            _ => 1.0 - ((1.0 - d) / s).min(1.0),
        }),
        BlendMode::Difference => each(|s, d| (s - d).abs()),
        BlendMode::Exclusion => each(|s, d| s + d - 2.0 * s * d),
        BlendMode::Subtract => each(|s, d| (d - s).max(0.0)),
        BlendMode::Hue => set_light(set_saturation(s, saturation(d)), light(d)),
        BlendMode::Saturation => set_light(set_saturation(d, saturation(s)), light(d)),
        BlendMode::Color => set_light(s, light(d)),
        BlendMode::Luminosity => set_light(d, light(s)),
        BlendMode::Normal | BlendMode::Multiply | BlendMode::Screen | BlendMode::Add => s,
    }
}

fn hard(s: f32, d: f32) -> f32 {
    if s <= 0.5 {
        2.0 * s * d
    } else {
        1.0 - 2.0 * (1.0 - s) * (1.0 - d)
    }
}

fn soft(s: f32, d: f32) -> f32 {
    if s <= 0.5 {
        return d - (1.0 - 2.0 * s) * d * (1.0 - d);
    }
    let curve = if d <= 0.25 {
        ((16.0 * d - 12.0) * d + 4.0) * d
    } else {
        d.sqrt()
    };
    d + (2.0 * s - 1.0) * (curve - d)
}

fn light([r, g, b]: Rgb) -> f32 {
    0.3 * r + 0.59 * g + 0.11 * b
}

fn ends(c: Rgb) -> (f32, f32) {
    (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]))
}

fn saturation(c: Rgb) -> f32 {
    let (low, high) = ends(c);
    high - low
}

fn set_saturation(c: Rgb, to: f32) -> Rgb {
    let (low, high) = ends(c);
    c.map(|v| if high > low { (v - low) * to / (high - low) } else { 0.0 })
}

/// `c` as bright as `to`, less colourful where it would leave 0 to 1.
fn set_light(c: Rgb, to: f32) -> Rgb {
    let by = to - light(c);
    let c = c.map(|v| v + by);
    let (low, high) = ends(c);
    let l = light(c);
    let mut k = 1.0f32;
    if low < 0.0 {
        k = k.min(l / (l - low));
    }
    if high > 1.0 {
        k = k.min((1.0 - l) / (high - l));
    }
    c.map(|v| l + (v - l) * k)
}
