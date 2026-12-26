//! Settings of a particles clip. What a particle does follows from its number, its birth and its age alone, so every
//! frame can be drawn on its own and always comes out the same; the compositor draws it (`compositor/src/particles.rs`).

use crate::anim::{Param, Prop};
use serde::{Deserialize, Serialize};
use yarumi_core::ClipId;

/// Where particles are born.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Emitter {
    #[default]
    Point,
    /// Along the width.
    Line,
    /// In width, height and depth.
    Box,
    /// In the ellipsoid of that width, height and depth.
    Sphere,
    /// Where another layer has a picture.
    Layer,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Look {
    #[default]
    Soft,
    Disc,
    Square,
    Ring,
    Sparkle,
    /// Another layer's picture.
    Layer,
}

/// What the first and the last colour mean.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Colours {
    /// From the first to the last over a particle's life.
    #[default]
    Life,
    /// Each particle keeps one between them.
    Random,
    /// The emitting layer's colour where the particle was born, times the first to the last over its life.
    Layer,
}

impl Emitter {
    pub const ALL: [Self; 5] = [Self::Point, Self::Line, Self::Box, Self::Sphere, Self::Layer];

    pub fn name(self) -> &'static str {
        match self {
            Self::Point => "Point",
            Self::Line => "Line",
            Self::Box => "Box",
            Self::Sphere => "Sphere",
            Self::Layer => "Layer",
        }
    }
}

impl Look {
    pub const ALL: [Self; 6] = [
        Self::Soft,
        Self::Disc,
        Self::Square,
        Self::Ring,
        Self::Sparkle,
        Self::Layer,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Soft => "Soft",
            Self::Disc => "Disc",
            Self::Square => "Square",
            Self::Ring => "Ring",
            Self::Sparkle => "Sparkle",
            Self::Layer => "Layer",
        }
    }
}

impl Colours {
    pub const ALL: [Self; 3] = [Self::Life, Self::Random, Self::Layer];

    pub fn name(self) -> &'static str {
        match self {
            Self::Life => "Over life",
            Self::Random => "Random",
            Self::Layer => "Of the layer",
        }
    }
}

/// The settings that take no keyframes; the others are `Prop::PARTICLES`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Particles {
    pub emitter: Emitter,
    /// The layer they come from, for `Emitter::Layer`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<ClipId>,
    pub look: Look,
    /// The layer they look like, for `Look::Layer`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sprite: Option<ClipId>,
    pub colours: Colours,
    /// First and last colour (RGBA, 8-bit sRGB).
    pub start: [u8; 4],
    pub end: [u8; 4],
    /// Their light adds up instead of covering what is behind.
    pub add: bool,
    /// As if it had been running before the clip starts.
    pub running: bool,
    /// Particles born at once at the start, besides the steady stream.
    pub burst: u32,
    pub seed: u16,
}

impl Default for Particles {
    fn default() -> Self {
        Self {
            emitter: Emitter::Point,
            from: None,
            look: Look::Soft,
            sprite: None,
            colours: Colours::Life,
            start: [255; 4],
            end: [0x8b, 0x5c, 0xf6, 255],
            add: false,
            running: false,
            burst: 0,
            seed: 1,
        }
    }
}

macro_rules! numbers {
    ($($(#[$doc:meta])* $field:ident $prop:ident $label:literal $lo:literal .. $hi:literal = $default:literal,)*) => {
        /// The parameters of particles clips, each used as it is when a particle is born.
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(default)]
        pub struct ParticleParams {
            $($(#[$doc])* pub $field: Param,)*
        }

        impl Default for ParticleParams {
            fn default() -> Self {
                Self { $($field: Param::constant($default),)* }
            }
        }

        impl ParticleParams {
            pub(crate) const INFO: &[(Prop, &str, &str, (f64, f64))] =
                &[$((Prop::$prop, stringify!($field), $label, ($lo, $hi)),)*];

            pub(crate) fn get(&self, p: Prop) -> Option<&Param> {
                match p { $(Prop::$prop => Some(&self.$field),)* _ => None }
            }

            pub(crate) fn get_mut(&mut self, p: Prop) -> Option<&mut Param> {
                match p { $(Prop::$prop => Some(&mut self.$field),)* _ => None }
            }
        }

        impl Prop {
            /// Shown only for particles clips.
            pub const PARTICLES: [Prop; [$($default),*].len()] = [$(Prop::$prop),*];
        }
    };
}

numbers! {
    /// Born each second.
    rate Rate "Per second" 0.0..5000.0 = 100.0,
    /// Seconds.
    life Life "Lifetime" 0.05..30.0 = 2.0,
    /// Pixels per second.
    speed Speed "Speed" 0.0..20000.0 = 300.0,
    /// Degrees clockwise from straight up.
    direction Direction "Direction" -36000.0..36000.0 = 0.0,
    /// The angle they spread over.
    spread Spread "Spread" 0.0..360.0 = 40.0,
    /// By how much of the lifetime, speed, size and spin they may differ, in percent.
    vary Vary "Variation" 0.0..100.0 = 50.0,
    /// Size of the emitter, in pixels.
    emit_width EmitWidth "Emitter width" 0.0..100000.0 = 600.0,
    emit_height EmitHeight "Emitter height" 0.0..100000.0 = 300.0,
    emit_depth EmitDepth "Emitter depth" 0.0..100000.0 = 0.0,
    /// Pixels per second, per second.
    gravity Gravity "Gravity" -20000.0..20000.0 = 0.0,
    wind Wind "Wind" -20000.0..20000.0 = 0.0,
    /// The share of its speed a particle loses per second, roughly.
    drag Drag "Drag" 0.0..20.0 = 0.0,
    /// How far they are blown about, in pixels.
    turbulence Turbulence "Turbulence" 0.0..5000.0 = 0.0,
    /// Pixels.
    dot_size DotSize "Particle size" 0.1..5000.0 = 16.0,
    /// Percent of that at the end.
    end_size EndSize "Size at the end" 0.0..1000.0 = 100.0,
    /// Degrees per second.
    spin Spin "Spin" -3600.0..3600.0 = 0.0,
    /// Drawn as far as it flew in this many seconds.
    streak Streak "Streak" 0.0..2.0 = 0.0,
    /// Percent of the lifetime.
    fade_in FadeIn "Fade in" 0.0..100.0 = 10.0,
    fade_out FadeOut "Fade out" 0.0..100.0 = 40.0,
}

impl ParticleParams {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    fn with(values: &[(Prop, f64)]) -> Self {
        let mut out = Self::default();
        for (prop, v) in values {
            if let Some(p) = out.get_mut(*prop) {
                p.value = *v;
            }
        }
        out
    }
}

impl Particles {
    pub const MAX_BURST: u32 = 10_000;

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// With the layers it names replaced as `ids` says; layers without a new id are left out.
    pub fn remapped(self, ids: &std::collections::HashMap<ClipId, ClipId>) -> Self {
        let new = |id: Option<ClipId>| id.and_then(|id| ids.get(&id).copied());
        Self {
            from: new(self.from),
            sprite: new(self.sprite),
            ..self
        }
    }

    pub const PRESETS: [&str; 12] = [
        "Fountain",
        "Rain",
        "Snow",
        "Dust",
        "Sparks",
        "Embers",
        "Smoke-like",
        "Confetti",
        "Stars",
        "Fireflies",
        "Energy",
        "Rings",
    ];

    /// Ready-made settings for a 1920 × 1080 frame; other sizes scale the clip.
    pub fn preset(name: &str) -> Option<(Self, ParticleParams)> {
        use Prop::*;
        let base = Self::default();
        let area = |p: Self| Self {
            emitter: Emitter::Box,
            running: true,
            ..p
        };
        let (p, v): (Self, &[(Prop, f64)]) = match name {
            "Fountain" => (
                base,
                &[(Speed, 1100.0), (Gravity, 1200.0), (Spread, 30.0), (Rate, 300.0)],
            ),
            "Rain" => (
                area(Self {
                    look: Look::Disc,
                    start: [190, 210, 235, 120],
                    end: [190, 210, 235, 120],
                    ..base
                }),
                &[
                    (Rate, 700.0),
                    (Life, 1.1),
                    (Speed, 1900.0),
                    (Direction, 186.0),
                    (Spread, 1.0),
                    (Vary, 25.0),
                    (EmitWidth, 2600.0),
                    (EmitHeight, 2200.0),
                    (EmitDepth, 1200.0),
                    (DotSize, 3.0),
                    (Streak, 0.03),
                    (FadeOut, 10.0),
                ],
            ),
            "Snow" => (
                area(Self {
                    start: [255; 4],
                    end: [255; 4],
                    ..base
                }),
                &[
                    (Rate, 90.0),
                    (Life, 9.0),
                    (Speed, 130.0),
                    (Direction, 180.0),
                    (Spread, 20.0),
                    (EmitWidth, 2400.0),
                    (EmitHeight, 1900.0),
                    (EmitDepth, 1200.0),
                    (Turbulence, 90.0),
                    (DotSize, 16.0),
                    (FadeOut, 15.0),
                ],
            ),
            "Dust" => (
                area(Self {
                    start: [255, 236, 205, 110],
                    end: [255, 236, 205, 110],
                    add: true,
                    ..base
                }),
                &[
                    (Rate, 25.0),
                    (Life, 10.0),
                    (Speed, 15.0),
                    (Spread, 360.0),
                    (Vary, 80.0),
                    (EmitWidth, 2200.0),
                    (EmitHeight, 1300.0),
                    (EmitDepth, 1400.0),
                    (Turbulence, 160.0),
                    (DotSize, 14.0),
                    (FadeIn, 30.0),
                ],
            ),
            "Sparks" => (
                Self {
                    start: [255, 236, 190, 255],
                    end: [255, 90, 20, 255],
                    add: true,
                    ..base
                },
                &[
                    (Rate, 350.0),
                    (Life, 1.1),
                    (Speed, 1300.0),
                    (Spread, 80.0),
                    (Vary, 80.0),
                    (Gravity, 1500.0),
                    (Drag, 0.8),
                    (DotSize, 7.0),
                    (EndSize, 30.0),
                    (Streak, 0.04),
                    (FadeIn, 0.0),
                ],
            ),
            "Embers" => (
                Self {
                    emitter: Emitter::Box,
                    start: [255, 190, 90, 255],
                    end: [230, 40, 10, 255],
                    add: true,
                    running: true,
                    ..base
                },
                &[
                    (Rate, 45.0),
                    (Life, 5.0),
                    (Speed, 200.0),
                    (Spread, 40.0),
                    (EmitWidth, 1700.0),
                    (EmitHeight, 700.0),
                    (EmitDepth, 600.0),
                    (Turbulence, 220.0),
                    (DotSize, 11.0),
                    (EndSize, 20.0),
                ],
            ),
            "Smoke-like" => (
                Self {
                    start: [150, 150, 158, 60],
                    end: [70, 70, 78, 0],
                    running: true,
                    ..base
                },
                &[
                    (Rate, 45.0),
                    (Life, 5.0),
                    (Speed, 190.0),
                    (Spread, 25.0),
                    (Turbulence, 170.0),
                    (DotSize, 130.0),
                    (EndSize, 420.0),
                    (FadeIn, 15.0),
                ],
            ),
            "Confetti" => (
                Self {
                    look: Look::Square,
                    colours: Colours::Random,
                    start: [255, 92, 138, 255],
                    end: [60, 200, 255, 255],
                    burst: 350,
                    ..base
                },
                &[
                    (Rate, 0.0),
                    (Life, 6.0),
                    (Speed, 2600.0),
                    (Spread, 100.0),
                    (Vary, 85.0),
                    (Gravity, 650.0),
                    (Drag, 2.2),
                    (Turbulence, 90.0),
                    (DotSize, 20.0),
                    (Spin, 500.0),
                    (FadeIn, 0.0),
                    (FadeOut, 15.0),
                ],
            ),
            "Stars" => (
                area(Self {
                    look: Look::Sparkle,
                    end: [190, 205, 255, 255],
                    add: true,
                    ..base
                }),
                &[
                    (Rate, 45.0),
                    (Life, 4.0),
                    (Speed, 0.0),
                    (Vary, 85.0),
                    (EmitWidth, 2000.0),
                    (EmitHeight, 1150.0),
                    (DotSize, 34.0),
                    (FadeIn, 45.0),
                    (FadeOut, 45.0),
                ],
            ),
            "Fireflies" => (
                area(Self {
                    start: [225, 255, 130, 255],
                    end: [150, 230, 70, 255],
                    add: true,
                    ..base
                }),
                &[
                    (Rate, 12.0),
                    (Life, 5.0),
                    (Speed, 25.0),
                    (Spread, 360.0),
                    (EmitWidth, 1800.0),
                    (EmitHeight, 900.0),
                    (EmitDepth, 500.0),
                    (Turbulence, 420.0),
                    (DotSize, 26.0),
                    (FadeIn, 35.0),
                ],
            ),
            "Energy" => (
                Self {
                    emitter: Emitter::Sphere,
                    start: [200, 170, 255, 200],
                    end: [90, 40, 255, 255],
                    add: true,
                    running: true,
                    ..base
                },
                &[
                    (Rate, 900.0),
                    (Life, 1.6),
                    (Speed, 60.0),
                    (Spread, 360.0),
                    (EmitWidth, 420.0),
                    (EmitHeight, 420.0),
                    (EmitDepth, 420.0),
                    (Turbulence, 520.0),
                    (DotSize, 9.0),
                    (EndSize, 20.0),
                    (Streak, 0.08),
                ],
            ),
            "Rings" => (
                area(Self {
                    look: Look::Ring,
                    start: [0x8b, 0x5c, 0xf6, 255],
                    end: [0x3b, 0x82, 0xf6, 255],
                    ..base
                }),
                &[
                    (Rate, 5.0),
                    (Life, 4.0),
                    (Speed, 0.0),
                    (EmitWidth, 1700.0),
                    (EmitHeight, 900.0),
                    (DotSize, 60.0),
                    (EndSize, 600.0),
                    (FadeOut, 80.0),
                ],
            ),
            _ => return None,
        };
        Some((p, ParticleParams::with(v)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_exist_and_stay_in_range() {
        for name in Particles::PRESETS {
            let (_, params) = Particles::preset(name).unwrap();
            for prop in Prop::PARTICLES {
                let v = params.get(prop).unwrap().value;
                let (lo, hi) = prop.range();
                assert!((lo..=hi).contains(&v), "{name}: {} = {v}", prop.label());
            }
        }
        assert!(Particles::preset("Nothing").is_none());
    }
}
