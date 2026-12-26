//! Look of a pattern clip: two colours laid out by a gradient, a geometric pattern or noise. Its size, angle,
//! shift and softness are clip parameters, so they take keyframes and formulas; the compositor draws it.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PatternKind {
    /// From the first colour to the second.
    #[default]
    Linear,
    /// The first colour in the middle, the second outside.
    Radial,
    /// Once around the middle.
    Conical,
    Stripes,
    Rings,
    Waves,
    Checker,
    Grid,
    Dots,
    /// Smooth clouds.
    Noise,
    /// Creased clouds, like smoke or marble.
    Turbulence,
    /// Distance to scattered points (Voronoi / cellular noise).
    Cells,
    /// A bar for every frequency band of the measured sound.
    Spectrum,
}

impl PatternKind {
    pub const ALL: [Self; 13] = [
        Self::Linear,
        Self::Radial,
        Self::Conical,
        Self::Stripes,
        Self::Rings,
        Self::Waves,
        Self::Checker,
        Self::Grid,
        Self::Dots,
        Self::Noise,
        Self::Turbulence,
        Self::Cells,
        Self::Spectrum,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::Radial => "Radial",
            Self::Conical => "Conical",
            Self::Stripes => "Stripes",
            Self::Rings => "Rings",
            Self::Waves => "Waves",
            Self::Checker => "Checker",
            Self::Grid => "Grid",
            Self::Dots => "Dots",
            Self::Noise => "Noise",
            Self::Turbulence => "Turbulence",
            Self::Cells => "Cells",
            Self::Spectrum => "Spectrum",
        }
    }

    /// Whether the seed changes it.
    pub fn is_random(self) -> bool {
        matches!(self, Self::Noise | Self::Turbulence | Self::Cells)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pattern {
    pub kind: PatternKind,
    /// The two colours (RGBA, 8-bit sRGB).
    pub from: [u8; 4],
    pub to: [u8; 4],
    /// Layers of ever finer noise, 1 to `MAX_DETAIL`.
    pub detail: u8,
    /// Which of the random patterns.
    pub seed: u16,
}

impl Default for Pattern {
    fn default() -> Self {
        Self {
            kind: PatternKind::Linear,
            from: [0x8b, 0x5c, 0xf6, 255],
            to: [0, 0, 0, 255],
            detail: 4,
            seed: 1,
        }
    }
}

impl Pattern {
    pub const MAX_DETAIL: u8 = 8;

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}
