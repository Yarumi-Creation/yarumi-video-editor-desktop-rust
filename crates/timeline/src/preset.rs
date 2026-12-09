//! Animation presets (motion templates): keyframes written into a clip's parameters in one go. Each
//! animates from or to the value the parameter already has at that point, so a clip at 80 % opacity
//! fades in to 80 %, and a moved clip slides in to where it was placed.

use crate::{Clip, ClipParams, Interp, Key, Prop};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    FadeIn,
    FadeOut,
    SlideIn,
    SlideOut,
    RiseIn,
    PopIn,
    SlowZoom,
}

impl Preset {
    pub const ALL: [Preset; 7] = [
        Preset::FadeIn,
        Preset::FadeOut,
        Preset::SlideIn,
        Preset::SlideOut,
        Preset::RiseIn,
        Preset::PopIn,
        Preset::SlowZoom,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Preset::FadeIn => "Fade in",
            Preset::FadeOut => "Fade out",
            Preset::SlideIn => "Slide in from the left",
            Preset::SlideOut => "Slide out to the right",
            Preset::RiseIn => "Rise in from below",
            Preset::PopIn => "Pop in",
            Preset::SlowZoom => "Slow zoom (whole clip)",
        }
    }
}

/// The clip's parameters with `preset` written in. `len` is the animation length in sequence frames
/// (capped to the clip); `size` the sequence's width and height, for slides. Keys the preset replaces
/// (inside its span on the same parameter) are removed; others stay.
pub fn apply(c: &Clip, preset: Preset, len: i64, size: (u32, u32)) -> ClipParams {
    let len = len.clamp(1, (c.duration - 1).max(1));
    let (head, tail) = (c.source_in, c.source_in + c.duration - 1);
    let (w, h) = (size.0 as f64, size.1 as f64);
    // (prop, [(source frame, value from the resting value)], interpolation)
    type Shape = (Prop, Vec<(i64, Box<dyn Fn(f64) -> f64>)>, Interp);
    let ease = Interp::Ease;
    let shapes: Vec<Shape> = match preset {
        Preset::FadeIn => vec![(
            Prop::Opacity,
            vec![(head, Box::new(|_| 0.0)), (head + len, Box::new(|v| v))],
            Interp::Linear,
        )],
        Preset::FadeOut => vec![(
            Prop::Opacity,
            vec![(tail - len, Box::new(|v| v)), (tail, Box::new(|_| 0.0))],
            Interp::Linear,
        )],
        Preset::SlideIn => vec![(
            Prop::PosX,
            vec![(head, Box::new(move |v| v - w)), (head + len, Box::new(|v| v))],
            ease,
        )],
        Preset::SlideOut => vec![(
            Prop::PosX,
            vec![(tail - len, Box::new(|v| v)), (tail, Box::new(move |v| v + w))],
            ease,
        )],
        Preset::RiseIn => vec![
            (
                Prop::PosY,
                vec![(head, Box::new(move |v| v + h * 0.25)), (head + len, Box::new(|v| v))],
                ease,
            ),
            (
                Prop::Opacity,
                vec![(head, Box::new(|_| 0.0)), (head + len, Box::new(|v| v))],
                Interp::Linear,
            ),
        ],
        Preset::PopIn => vec![(
            Prop::Scale,
            vec![
                (head, Box::new(|_| 0.0)),
                (head + len * 7 / 10, Box::new(|v| v * 1.1)),
                (head + len, Box::new(|v| v)),
            ],
            ease,
        )],
        Preset::SlowZoom => vec![(
            Prop::Scale,
            vec![(head, Box::new(|v| v * 1.2)), (tail, Box::new(|v| v))],
            Interp::Linear,
        )],
    };
    let mut params = c.params.clone();
    for (prop, keys, interp) in shapes {
        let p = params.get_mut(prop);
        let (lo, hi) = prop.range();
        let new: Vec<Key> = keys
            .iter()
            .map(|(f, to)| Key {
                frame: *f,
                value: ((to(p.at(*f)) * 1000.0).round() / 1000.0).clamp(lo, hi),
                interp,
            })
            .collect();
        let (first, last) = (new[0].frame, new[new.len() - 1].frame);
        p.keys.retain(|k| k.frame < first || k.frame > last);
        p.keys.extend(new);
        p.keys.sort_by_key(|k| k.frame);
        p.keys.dedup_by_key(|k| k.frame);
    }
    params
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_core::AssetId;

    #[test]
    fn presets_animate_to_the_resting_value_and_keep_other_keys() {
        let mut c = Clip::new(AssetId::new(), "c", 100, 50, Some(200));
        c.source_in = 10;
        c.params.opacity.value = 80.0;
        let p = apply(&c, Preset::FadeIn, 12, (1920, 1080));
        assert_eq!(p.opacity.at(10), 0.0);
        assert_eq!(p.opacity.at(22), 80.0, "fades to the clip's own opacity");
        assert_eq!(p.opacity.at(59), 80.0);
        c.params = p;
        // Fade out on top keeps the fade in.
        let p = apply(&c, Preset::FadeOut, 12, (1920, 1080));
        assert_eq!((p.opacity.at(10), p.opacity.at(30), p.opacity.at(59)), (0.0, 80.0, 0.0));
        // Slides start one frame width away from where the clip sits.
        c.params.pos_x.value = 100.0;
        let p = apply(&c, Preset::SlideIn, 12, (1920, 1080));
        assert_eq!((p.pos_x.at(10), p.pos_x.at(22)), (-1820.0, 100.0));
        // Lengths are capped to the clip; slow zoom spans it.
        let p = apply(&c, Preset::SlowZoom, 1000, (1920, 1080));
        assert_eq!((p.scale.at(10), p.scale.at(59)), (120.0, 100.0));
        let p = apply(&c, Preset::PopIn, 10, (1920, 1080));
        assert_eq!((p.scale.at(10), p.scale.at(17), p.scale.at(20)), (0.0, 110.0, 100.0));
    }
}
