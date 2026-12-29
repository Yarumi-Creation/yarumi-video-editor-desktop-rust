use crate::anim::{ClipParams, Prop};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use yarumi_core::{AssetId, ClipId, FrameRate, SequenceId, TrackId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LinkId(pub Uuid);

impl LinkId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}
impl Default for LinkId {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    Video,
    Audio,
}

/// How the dissolve window at a clip's head blends from the previous clip.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Transition {
    /// Outgoing and incoming clips overlap, the incoming one fading in.
    #[default]
    CrossDissolve,
    /// Outgoing clip fades to black over the first half, incoming clip fades up from black.
    DipToBlack,
    DipToWhite,
    /// Both clips overlap like a cross dissolve; the incoming clip is revealed behind a moving soft edge.
    WipeRight,
    WipeLeft,
    WipeDown,
    WipeUp,
    /// A circle opening from the centre reveals the incoming clip.
    Iris,
    /// A hand sweeping clockwise from 12 o'clock reveals the incoming clip.
    ClockWipe,
    /// A soft edge travelling from the top-left corner to the bottom-right.
    WipeDiagonal,
    /// A rectangle opening from the centre.
    BoxWipe,
    /// Two doors opening from a vertical centre line.
    BarnDoor,
}

/// How a clip's colours combine with the picture below it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BlendMode {
    #[default]
    Normal,
    /// Darkens: white leaves the picture below unchanged.
    Multiply,
    /// Lightens: black leaves the picture below unchanged.
    Screen,
    /// Adds light, clipping at white.
    Add,
    /// The darker or the lighter of the two, for red, green and blue alone.
    Darken,
    Lighten,
    /// Multiply where the picture below is dark, screen where it is light.
    Overlay,
    /// The same decided by the layer, gently or fully.
    SoftLight,
    HardLight,
    /// Brightens or darkens the picture below towards the layer's colours, with strong contrast.
    Dodge,
    Burn,
    Difference,
    /// Difference with less contrast.
    Exclusion,
    /// The picture below less the layer.
    Subtract,
    /// The layer's hue, saturation, both or brightness; the rest from below.
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl BlendMode {
    pub const ALL: [Self; 18] = [
        Self::Normal,
        Self::Multiply,
        Self::Screen,
        Self::Add,
        Self::Darken,
        Self::Lighten,
        Self::Overlay,
        Self::SoftLight,
        Self::HardLight,
        Self::Dodge,
        Self::Burn,
        Self::Difference,
        Self::Exclusion,
        Self::Subtract,
        Self::Hue,
        Self::Saturation,
        Self::Color,
        Self::Luminosity,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Multiply => "Multiply",
            Self::Screen => "Screen",
            Self::Add => "Add",
            Self::Darken => "Darken",
            Self::Lighten => "Lighten",
            Self::Overlay => "Overlay",
            Self::SoftLight => "Soft light",
            Self::HardLight => "Hard light",
            Self::Dodge => "Color dodge",
            Self::Burn => "Color burn",
            Self::Difference => "Difference",
            Self::Exclusion => "Exclusion",
            Self::Subtract => "Subtract",
            Self::Hue => "Hue",
            Self::Saturation => "Saturation",
            Self::Color => "Color",
            Self::Luminosity => "Luminosity",
        }
    }
    fn is_normal(&self) -> bool {
        *self == Self::Normal
    }
}

/// How a wipe's reveal grows across the frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WipeShape {
    /// A straight edge travelling in this direction (x right, y down; |x| + |y| = 1, so a diagonal
    /// crosses the frame in the same time as a straight wipe).
    Edge([f32; 2]),
    /// A rectangle opening from the centre; `true` per axis it opens along (only x: a barn door).
    Box([bool; 2]),
    /// A circle growing from the centre to the corners.
    Iris,
    /// A sweep clockwise from 12 o'clock around the centre.
    Clock,
}

impl Transition {
    pub const ALL: [Transition; 12] = [
        Self::CrossDissolve,
        Self::DipToBlack,
        Self::DipToWhite,
        Self::WipeRight,
        Self::WipeLeft,
        Self::WipeDown,
        Self::WipeUp,
        Self::Iris,
        Self::ClockWipe,
        Self::WipeDiagonal,
        Self::BoxWipe,
        Self::BarnDoor,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::CrossDissolve => "Cross Dissolve",
            Self::DipToBlack => "Dip to Black",
            Self::DipToWhite => "Dip to White",
            Self::WipeRight => "Wipe Right",
            Self::WipeLeft => "Wipe Left",
            Self::WipeDown => "Wipe Down",
            Self::WipeUp => "Wipe Up",
            Self::Iris => "Iris",
            Self::ClockWipe => "Clock Wipe",
            Self::WipeDiagonal => "Diagonal Wipe",
            Self::BoxWipe => "Box Wipe",
            Self::BarnDoor => "Barn Door",
        }
    }
    /// The reveal shape, for wipes.
    pub fn wipe_shape(self) -> Option<WipeShape> {
        match self {
            Self::WipeRight => Some(WipeShape::Edge([1.0, 0.0])),
            Self::WipeLeft => Some(WipeShape::Edge([-1.0, 0.0])),
            Self::WipeDown => Some(WipeShape::Edge([0.0, 1.0])),
            Self::WipeUp => Some(WipeShape::Edge([0.0, -1.0])),
            Self::Iris => Some(WipeShape::Iris),
            Self::ClockWipe => Some(WipeShape::Clock),
            Self::WipeDiagonal => Some(WipeShape::Edge([0.5, 0.5])),
            Self::BoxWipe => Some(WipeShape::Box([true, true])),
            Self::BarnDoor => Some(WipeShape::Box([true, false])),
            _ => None,
        }
    }
    /// Colour a dip passes through (opaque sRGB).
    pub fn dip_colour(self) -> Option<[u8; 4]> {
        match self {
            Self::DipToBlack => Some([0, 0, 0, 255]),
            Self::DipToWhite => Some([255, 255, 255, 255]),
            _ => None,
        }
    }
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Horizontal placement of title lines.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
}

/// Look of a title clip's text (position, scale and opacity are the clip's transform parameters).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    /// Font family; empty means the system sans-serif.
    pub font: String,
    pub bold: bool,
    /// Line height in % of the frame height.
    pub size: f64,
    /// sRGB colour with alpha.
    pub color: [u8; 4],
    pub align: TextAlign,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font: String::new(),
            bold: false,
            size: 10.0,
            color: [255, 255, 255, 255],
            align: TextAlign::Center,
        }
    }
}

impl TextStyle {
    pub const SIZE_RANGE: (f64, f64) = (1.0, 50.0);
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: ClipId,
    pub asset: AssetId,
    pub name: String,
    /// First frame on the sequence timeline.
    pub start: i64,
    /// Length in sequence frames (>= 1).
    pub duration: i64,
    /// Offset into the source, in sequence frames.
    pub source_in: i64,
    /// Total usable source length in sequence frames; `None` for stills and generators (unbounded).
    pub source_len: Option<i64>,
    /// Playback speed (1 = normal, 0.5 = half speed). `source_in`, `source_len` and keyframes count
    /// retimed frames, so edits work the same at any speed; the media frame is the source frame × speed.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub speed: f64,
    /// Plays the media backwards. The source range is mirrored over the whole media: `source_in` then
    /// counts from the media's end, so trims and slips keep working on what is shown.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reversed: bool,
    /// Slow or ramped motion mixes the two nearest media frames instead of repeating one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub blend: bool,
    /// With `blend`: the frames in between are made by following the motion instead of fading.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flow: bool,
    /// How the clip combines with the tracks below it.
    #[serde(default, skip_serializing_if = "BlendMode::is_normal")]
    pub blend_mode: BlendMode,
    /// Filter-plugin effects, applied in order to the clip's pixels.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<PluginEffect>,
    pub link: Option<LinkId>,
    /// Clips of one group are selected, and so moved and deleted, together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<LinkId>,
    pub enabled: bool,
    /// Sound: gain in dB before the volume line (what normalising sets).
    #[serde(default, skip_serializing_if = "is_zero_f")]
    pub gain: f64,
    /// Sound: silent, while its volume and fades stay.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    /// Sound: played faster or slower, it keeps its pitch.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_pitch: bool,
    /// Sound: frames from silence at the clip's start, and to silence at its end.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fade_in: i64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fade_out: i64,
    #[serde(default, skip_serializing_if = "FadeShape::is_default")]
    pub fade_shape: FadeShape,
    /// Transform, opacity and volume; missing in projects written before they existed.
    #[serde(default, skip_serializing_if = "ClipParams::is_default")]
    pub params: ClipParams,
    /// Cross dissolve from the previous adjacent clip into this one, in frames, centred on the cut.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub dissolve_in: i64,
    /// Kind of the head transition (meaningful only while `dissolve_in` > 0).
    #[serde(default, skip_serializing_if = "Transition::is_default")]
    pub transition: Transition,
    /// Text of a title clip (unused by other clips).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Text look of a title clip.
    #[serde(default, skip_serializing_if = "TextStyle::is_default")]
    pub style: TextStyle,
    /// Settings of a particles clip (unused by other clips).
    #[serde(default, skip_serializing_if = "crate::Particles::is_default")]
    pub particles: crate::Particles,
    /// Look of a pattern clip (unused by other clips).
    #[serde(default, skip_serializing_if = "crate::Pattern::is_default")]
    pub pattern: crate::Pattern,
    /// 3D LUT (.cube) applied to the clip's pixels before its grade; the file is only read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lut: Option<std::path::PathBuf>,
    /// Chroma key: pixels near the key colour become transparent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<ChromaKey>,
    /// Shape mask: only the inside (or, inverted, the outside) of the shape is drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<Mask>,
    /// The clip's other masks, when it has several.
    #[serde(default, skip_serializing_if = "MaskStack::is_default")]
    pub masks: MaskStack,
    /// Lift / gamma / gain colour wheels, applied after the LUT and before the grade.
    #[serde(default, skip_serializing_if = "ColorWheels::is_identity")]
    pub wheels: ColorWheels,
    /// Tone curves, applied after the wheels and before the grade.
    #[serde(default, skip_serializing_if = "Curves::is_identity")]
    pub curves: Curves,
    /// Multicam angle: for a nested sequence, only its video track of this index (V1 = 0) is drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<u8>,
    /// Parent layer, track matte and colour label.
    #[serde(default, skip_serializing_if = "crate::LayerProps::is_default")]
    pub layer: crate::LayerProps,
    /// Colour of a solid or shape, in place of its asset's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<[u8; 4]>,
    /// Values for the controls of the composition this clip shows, by control id.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub settings: std::collections::BTreeMap<u32, crate::Setting>,
    /// Motion tracks of its picture.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trackers: Vec<crate::MotionTrack>,
    /// Pins that bend its picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub puppet: Option<crate::Puppet>,
    /// What was measured in its sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<crate::Sound>,
}

/// Master and per-channel tone curves. Each curve is a list of `[input, output]` points in 0..1, sorted by
/// input, starting at input 0 and ending at input 1; an empty list is the identity. Points are joined by a
/// monotone cubic (Fritsch–Carlson), so the curve never overshoots between points.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Curves {
    pub master: Vec<[f32; 2]>,
    pub r: Vec<[f32; 2]>,
    pub g: Vec<[f32; 2]>,
    pub b: Vec<[f32; 2]>,
}

impl Curves {
    pub const MAX_POINTS: usize = 16;
    /// Closest two points may be in input.
    pub const MIN_GAP: f32 = 0.02;

    pub fn is_identity(&self) -> bool {
        [&self.master, &self.r, &self.g, &self.b]
            .iter()
            .all(|c| is_identity_curve(c))
    }

    /// Curve 0 = master, 1..=3 = R, G, B.
    pub fn channel(&self, i: usize) -> &Vec<[f32; 2]> {
        [&self.master, &self.r, &self.g, &self.b][i.min(3)]
    }

    pub fn channel_mut(&mut self, i: usize) -> &mut Vec<[f32; 2]> {
        match i {
            0 => &mut self.master,
            1 => &mut self.r,
            2 => &mut self.g,
            _ => &mut self.b,
        }
    }

    /// Every curve made valid: values in 0..1, sorted, end points at inputs 0 and 1, points closer than
    /// `MIN_GAP` merged, at most `MAX_POINTS`; identity curves become empty.
    pub fn clamped(&self) -> Self {
        let fix = |c: &Vec<[f32; 2]>| {
            let mut p: Vec<[f32; 2]> = c
                .iter()
                .filter(|p| p.iter().all(|v| v.is_finite()))
                .map(|p| p.map(|v| v.clamp(0.0, 1.0)))
                .collect();
            p.sort_by(|a, b| a[0].total_cmp(&b[0]));
            if p.first().is_none_or(|f| f[0] > 0.0) {
                p.insert(0, [0.0, if p.is_empty() { 0.0 } else { eval(&p, 0.0) }]);
            }
            if p.last().is_some_and(|l| l[0] < 1.0) {
                let y = if p.len() == 1 {
                    1.0
                } else {
                    p.last().map_or(1.0, |l| l[1].max(l[0]))
                };
                p.push([1.0, y]);
            }
            p[0][0] = 0.0;
            let mut out: Vec<[f32; 2]> = Vec::new();
            for q in p {
                match out.last() {
                    Some(l) if q[0] - l[0] < Self::MIN_GAP && q[0] < 1.0 => {}
                    Some(l) if q[0] - l[0] < Self::MIN_GAP && out.len() > 1 => {
                        let n = out.len();
                        out[n - 1] = q;
                    }
                    _ => out.push(q),
                }
            }
            out.truncate(Self::MAX_POINTS);
            if let Some(l) = out.last_mut() {
                l[0] = 1.0;
            }
            if is_identity_curve(&out) { Vec::new() } else { out }
        };
        Self {
            master: fix(&self.master),
            r: fix(&self.r),
            g: fix(&self.g),
            b: fix(&self.b),
        }
    }

    /// Output of colour channel `c` (0 R, 1 G, 2 B) for input `v`: the master curve, then the channel's.
    pub fn map(&self, c: usize, v: f32) -> f32 {
        eval(self.channel(c + 1), eval(&self.master, v))
    }
}

fn is_identity_curve(c: &[[f32; 2]]) -> bool {
    c.is_empty() || (c.len() == 2 && c[0] == [0.0, 0.0] && c[1] == [1.0, 1.0])
}

/// Monotone cubic interpolation of `points` (sorted by input) at `x`; the identity for no points.
pub fn eval(points: &[[f32; 2]], x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    match points {
        [] => return x,
        [p] => return p[1],
        _ => {}
    }
    let n = points.len();
    if x <= points[0][0] {
        return points[0][1];
    }
    if x >= points[n - 1][0] {
        return points[n - 1][1];
    }
    let slope = |i: usize| {
        let (a, b) = (points[i], points[i + 1]);
        (b[1] - a[1]) / (b[0] - a[0]).max(1e-6)
    };
    // Fritsch–Carlson tangents.
    let tangent = |i: usize| -> f32 {
        if i == 0 {
            return slope(0);
        }
        if i == n - 1 {
            return slope(n - 2);
        }
        let (d0, d1) = (slope(i - 1), slope(i));
        if d0 * d1 <= 0.0 {
            0.0
        } else {
            let (h0, h1) = (points[i][0] - points[i - 1][0], points[i + 1][0] - points[i][0]);
            let (w1, w2) = (2.0 * h1 + h0, h1 + 2.0 * h0);
            (w1 + w2) / (w1 / d0 + w2 / d1)
        }
    };
    let i = points.partition_point(|p| p[0] <= x).saturating_sub(1).min(n - 2);
    let (a, b) = (points[i], points[i + 1]);
    let h = (b[0] - a[0]).max(1e-6);
    let t = (x - a[0]) / h;
    let (t2, t3) = (t * t, t * t * t);
    let y = (2.0 * t3 - 3.0 * t2 + 1.0) * a[1]
        + (t3 - 2.0 * t2 + t) * h * tangent(i)
        + (-2.0 * t3 + 3.0 * t2) * b[1]
        + (t3 - t2) * h * tangent(i + 1);
    y.clamp(0.0, 1.0)
}

/// One colour wheel: the puck position (`x`, `y` inside the unit circle; angle is the hue, 0° = red,
/// counter-clockwise through green to blue) and a master offset (-1..1) for all channels.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Wheel {
    pub x: f32,
    pub y: f32,
    pub master: f32,
}

impl Wheel {
    /// Per-channel offsets (R, G, B): the master plus the puck's colour direction.
    pub fn offsets(self) -> [f32; 3] {
        use std::f32::consts::TAU;
        std::array::from_fn(|c| {
            let phi = c as f32 * TAU / 3.0;
            self.master + self.x * phi.cos() + self.y * phi.sin()
        })
    }

    fn clamped(self) -> Self {
        let f = |v: f32| if v.is_finite() { v } else { 0.0 };
        let (x, y) = (f(self.x), f(self.y));
        let r = (x * x + y * y).sqrt();
        let s = if r > 1.0 { 1.0 / r } else { 1.0 };
        Self {
            x: x * s,
            y: y * s,
            master: f(self.master).clamp(-1.0, 1.0),
        }
    }
}

/// Lift (shadows), gamma (mid-tones) and gain (highlights) wheels.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ColorWheels {
    pub lift: Wheel,
    pub gamma: Wheel,
    pub gain: Wheel,
}

impl ColorWheels {
    pub fn is_identity(&self) -> bool {
        *self == Self::default()
    }

    /// Pucks inside the unit circle, masters in -1..1, non-finite values zeroed.
    pub fn clamped(self) -> Self {
        Self {
            lift: self.lift.clamped(),
            gamma: self.gamma.clamped(),
            gain: self.gain.clamped(),
        }
    }

    /// Maps one channel value (0..1) of channel `c`: `gain · (v + lift · (1 − v))`, then the gamma power.
    /// Lift moves the blacks by up to ±0.25, gain scales by 0..2, gamma raises to 2^(−offset).
    pub fn map(&self, c: usize, v: f32) -> f32 {
        let (l, g, k) = (self.lift.offsets()[c], self.gamma.offsets()[c], self.gain.offsets()[c]);
        let v = ((1.0 + k).max(0.0) * (v + 0.25 * l * (1.0 - v))).clamp(0.0, 1.0);
        v.powf(2f32.powf(-g))
    }
}

/// What a key takes away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum KeyBy {
    /// Pixels like the key colour.
    #[default]
    Colour,
    /// The dark parts, for light on black such as fire and sparks.
    Dark,
    /// The bright parts, for dark drawings on white.
    Bright,
}

/// Chroma key settings. Distances are measured in the BT.709 Cb/Cr plane, so brightness changes in the
/// backdrop (shadows, uneven light) do not matter.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ChromaKey {
    pub color: [u8; 3],
    /// Percent; chroma closer than this to the key is fully transparent.
    pub tolerance: f32,
    /// Percent; width of the partly transparent edge beyond the tolerance.
    pub softness: f32,
    /// Percent; how much of the key colour's excess is removed from what remains (spill suppression).
    pub spill: f32,
    #[serde(default)]
    pub by: KeyBy,
    /// Moves the edge of what remains outwards, or inwards below zero, in pixels of a 1080-line picture.
    #[serde(default)]
    pub grow: f32,
    /// Softens that edge over about this many pixels of a 1080-line picture.
    #[serde(default)]
    pub feather: f32,
    /// Shows what remains as white on black instead of the picture, to check the key.
    #[serde(default)]
    pub show_matte: bool,
}

impl ChromaKey {
    /// Largest `grow` (either way) and `feather`.
    pub const MAX_EDGE: f32 = 30.0;
    pub const GREEN: [u8; 3] = [0, 177, 64];
    pub const BLUE: [u8; 3] = [0, 71, 187];

    pub fn new(color: [u8; 3]) -> Self {
        Self {
            color,
            tolerance: 30.0,
            softness: 10.0,
            spill: 50.0,
            by: KeyBy::Colour,
            grow: 0.0,
            feather: 0.0,
            show_matte: false,
        }
    }

    /// The same key with each value in its range.
    pub fn clamped(self) -> Self {
        let c = |v: f32| if v.is_finite() { v.clamp(0.0, 100.0) } else { 0.0 };
        Self {
            tolerance: c(self.tolerance),
            softness: c(self.softness),
            spill: c(self.spill),
            grow: if self.grow.is_finite() {
                self.grow.clamp(-Self::MAX_EDGE, Self::MAX_EDGE)
            } else {
                0.0
            },
            feather: c(self.feather).min(Self::MAX_EDGE),
            ..self
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum MaskShape {
    Rectangle,
    Ellipse,
    /// A polygon; the mask's centre and size are its bounding box, so it moves, scales and animates
    /// like the other shapes.
    Freeform(Outline),
}

/// Corners of a freeform mask (3 to `Outline::MAX`), in its bounding box (0..1 each way), in order.
/// `smooth` draws a closed curve through the corners (Catmull-Rom, i.e. cubic Béziers whose handles
/// follow the neighbouring corners) instead of straight edges. Fixed storage keeps masks `Copy`; saved as
/// a plain list of `[x, y]`, or `{ "points": [...], "smooth": true }` when curved.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "OutlineRepr", into = "OutlineRepr")]
pub struct Outline {
    n: u8,
    p: [[f32; 2]; Outline::MAX],
    smooth: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum OutlineRepr {
    Straight(Vec<[f32; 2]>),
    Curved { points: Vec<[f32; 2]>, smooth: bool },
}

impl Outline {
    pub const MAX: usize = 12;
    /// Line segments drawn per curved edge.
    pub const STEPS: usize = 8;
    /// Most points `polygon` returns.
    pub const MAX_POLYGON: usize = Self::MAX * Self::STEPS;

    pub fn smooth(&self) -> bool {
        self.smooth
    }

    pub fn with_smooth(self, smooth: bool) -> Self {
        Self { smooth, ..self }
    }

    /// The outline as drawn: the corners, or `STEPS` points per edge along the curve when smooth.
    pub fn polygon(&self) -> Vec<[f32; 2]> {
        let p = self.points();
        if !self.smooth {
            return p.to_vec();
        }
        let n = p.len();
        let mut out = Vec::with_capacity(n * Self::STEPS);
        for i in 0..n {
            let [p0, p1, p2, p3] = [p[(i + n - 1) % n], p[i], p[(i + 1) % n], p[(i + 2) % n]];
            for s in 0..Self::STEPS {
                let t = s as f32 / Self::STEPS as f32;
                let (t2, t3) = (t * t, t * t * t);
                out.push(std::array::from_fn(|c| {
                    0.5 * (2.0 * p1[c]
                        + (p2[c] - p0[c]) * t
                        + (2.0 * p0[c] - 5.0 * p1[c] + 4.0 * p2[c] - p3[c]) * t2
                        + (3.0 * p1[c] - p0[c] - 3.0 * p2[c] + p3[c]) * t3)
                }));
            }
        }
        out
    }

    /// `None` unless there are 3..=MAX finite points.
    pub fn new(points: &[[f32; 2]]) -> Option<Self> {
        if !(3..=Self::MAX).contains(&points.len()) || points.iter().flatten().any(|v| !v.is_finite()) {
            return None;
        }
        let mut p = [[0.0; 2]; Self::MAX];
        p[..points.len()].copy_from_slice(points);
        Some(Self {
            n: points.len() as u8,
            p,
            smooth: false,
        })
    }

    /// A hexagon filling its box: the starting shape before its corners are dragged.
    pub fn hexagon() -> Self {
        Self::new(&[
            [0.25, 0.0],
            [0.75, 0.0],
            [1.0, 0.5],
            [0.75, 1.0],
            [0.25, 1.0],
            [0.0, 0.5],
        ])
        .expect("valid")
    }

    pub fn points(&self) -> &[[f32; 2]] {
        &self.p[..self.n as usize]
    }
}

impl TryFrom<OutlineRepr> for Outline {
    type Error = String;
    fn try_from(r: OutlineRepr) -> Result<Self, String> {
        let (v, smooth) = match r {
            OutlineRepr::Straight(v) => (v, false),
            OutlineRepr::Curved { points, smooth } => (points, smooth),
        };
        Self::new(&v)
            .map(|o| o.with_smooth(smooth))
            .ok_or_else(|| format!("a freeform mask needs 3 to {} finite points", Self::MAX))
    }
}

impl From<Outline> for OutlineRepr {
    fn from(o: Outline) -> Self {
        let points = o.points().to_vec();
        if o.smooth {
            OutlineRepr::Curved { points, smooth: true }
        } else {
            OutlineRepr::Straight(points)
        }
    }
}

/// A keyframe of a freeform mask's whole shape: its corners in the clip's frame (0..1) at a source frame.
/// Between two keys with the same number of corners each corner moves in a straight line; otherwise the
/// earlier shape holds until the next key.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ShapeKey {
    pub frame: i64,
    pub corners: Outline,
}

/// The corners at source frame `f` from shape keys sorted by frame (`None` without keys).
pub fn shape_at(keys: &[ShapeKey], f: i64) -> Option<Vec<[f32; 2]>> {
    let after = keys.partition_point(|k| k.frame <= f);
    let (a, b) = match (after.checked_sub(1).map(|i| &keys[i]), keys.get(after)) {
        (None, b) => return b.map(|k| k.corners.points().to_vec()),
        (Some(a), None) => return Some(a.corners.points().to_vec()),
        (Some(a), Some(b)) => (a, b),
    };
    let (pa, pb) = (a.corners.points(), b.corners.points());
    if pa.len() != pb.len() {
        return Some(pa.to_vec());
    }
    let t = (f - a.frame) as f32 / (b.frame - a.frame) as f32;
    Some(
        pa.iter()
            .zip(pb)
            .map(|(x, y)| std::array::from_fn(|c| x[c] + (y[c] - x[c]) * t))
            .collect(),
    )
}

/// Shape mask in the clip's own frame (it follows the clip's transform). Values are percent of the clip
/// frame: centre and size of the shape, and the feather width as a share of the frame height.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Mask {
    pub shape: MaskShape,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub feather: f32,
    #[serde(default)]
    pub invert: bool,
}

/// What a mask does to what the masks before it leave.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum MaskOp {
    #[default]
    Add,
    Subtract,
    Intersect,
}

/// The masks of a clip that has several. One of them, the one being edited, is in `Clip::mask` with its keyframes in
/// `Clip::params`, so everything that works on a clip's mask works on that one.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub struct MaskStack {
    /// The edited mask's place in the order they are applied in.
    pub at: usize,
    /// What the edited mask does.
    pub op: MaskOp,
    pub others: Vec<OtherMask>,
}

/// A mask that is not being edited.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct OtherMask {
    pub mask: Mask,
    pub op: MaskOp,
    /// Keyframes and formulas, in the order of `Prop::MASK`.
    pub params: [crate::Param; 5],
    pub shape: Vec<crate::ShapeKey>,
}

impl MaskStack {
    /// Most masks one clip can have.
    pub const MAX: usize = 8;

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

pub(crate) fn mask_field(m: &mut Mask, prop: Prop) -> Option<&mut f32> {
    match prop {
        Prop::MaskX => Some(&mut m.x),
        Prop::MaskY => Some(&mut m.y),
        Prop::MaskWidth => Some(&mut m.width),
        Prop::MaskHeight => Some(&mut m.height),
        Prop::MaskFeather => Some(&mut m.feather),
        _ => None,
    }
}

impl Mask {
    /// A freeform mask's corners in its clip's frame (0..1); `None` for other shapes.
    pub fn corner_points(&self) -> Option<Vec<[f32; 2]>> {
        let MaskShape::Freeform(o) = self.shape else {
            return None;
        };
        let (l, t) = (
            (self.x - self.width / 2.0) / 100.0,
            (self.y - self.height / 2.0) / 100.0,
        );
        let (w, h) = (self.width / 100.0, self.height / 100.0);
        Some(o.points().iter().map(|p| [l + p[0] * w, t + p[1] * h]).collect())
    }

    /// This mask as a freeform with corners `pts` (clip frame, 0..1): centre and size become their bounding
    /// box; the curve setting is kept. `None` unless there are 3..=`Outline::MAX` finite points.
    pub fn with_corner_points(&self, pts: &[[f32; 2]]) -> Option<Self> {
        let fold = |f: fn(f32, f32) -> f32, init: f32, c: usize| pts.iter().map(|p| p[c]).fold(init, f);
        let (l, r) = (fold(f32::min, f32::MAX, 0), fold(f32::max, f32::MIN, 0));
        let (t, b) = (fold(f32::min, f32::MAX, 1), fold(f32::max, f32::MIN, 1));
        let (w, h) = ((r - l).max(0.005), (b - t).max(0.005));
        let rel: Vec<[f32; 2]> = pts.iter().map(|p| [(p[0] - l) / w, (p[1] - t) / h]).collect();
        let smooth = matches!(self.shape, MaskShape::Freeform(o) if o.smooth());
        let o = Outline::new(&rel)?.with_smooth(smooth);
        Some(Self {
            shape: MaskShape::Freeform(o),
            x: (l + w / 2.0) * 100.0,
            y: (t + h / 2.0) * 100.0,
            width: w * 100.0,
            height: h * 100.0,
            ..*self
        })
    }

    pub fn new(shape: MaskShape) -> Self {
        Self {
            shape,
            x: 50.0,
            y: 50.0,
            width: 60.0,
            height: 60.0,
            feather: 2.0,
            invert: false,
        }
    }

    /// Centre in 0..=100, size in 0..=200, feather in 0..=50.
    pub fn clamped(self) -> Self {
        let c = |v: f32, hi: f32| if v.is_finite() { v.clamp(0.0, hi) } else { 0.0 };
        Self {
            x: c(self.x, 100.0),
            y: c(self.y, 100.0),
            width: c(self.width, 200.0),
            height: c(self.height, 200.0),
            feather: c(self.feather, 50.0),
            ..self
        }
    }
}

fn one() -> f64 {
    1.0
}

fn is_one(v: &f64) -> bool {
    *v == 1.0
}

fn is_zero(v: &i64) -> bool {
    *v == 0
}

impl Clip {
    pub fn new(asset: AssetId, name: impl Into<String>, start: i64, duration: i64, source_len: Option<i64>) -> Self {
        Self {
            id: ClipId::new(),
            asset,
            name: name.into(),
            start,
            duration,
            source_in: 0,
            source_len,
            speed: 1.0,
            reversed: false,
            blend: false,
            flow: false,
            blend_mode: BlendMode::Normal,
            effects: Vec::new(),
            link: None,
            group: None,
            enabled: true,
            gain: 0.0,
            muted: false,
            fade_in: 0,
            fade_out: 0,
            fade_shape: FadeShape::default(),
            keep_pitch: false,
            params: ClipParams::default(),
            dissolve_in: 0,
            transition: Transition::CrossDissolve,
            text: String::new(),
            style: TextStyle::default(),
            lut: None,
            key: None,
            mask: None,
            masks: Default::default(),
            wheels: ColorWheels::default(),
            curves: Curves::default(),
            angle: None,
            layer: Default::default(),
            fill: None,
            settings: Default::default(),
            trackers: Vec::new(),
            puppet: None,
            sound: None,
            particles: Default::default(),
            pattern: Default::default(),
        }
    }
    /// Takes over how `from` looks and sounds: transform, colour, mask, blend mode, effects and volume with
    /// their keyframes, which keep their distance from the clip's first frame. Timing, speed, media and text stay.
    pub fn take_attributes(&mut self, from: &Clip) {
        let shift = self.source_in - from.source_in;
        let mut from = from.clone();
        from.map_keys(|f| f + shift);
        from.params.ramp = self.params.ramp.clone();
        self.params = from.params;
        self.masks = from.masks;
        self.blend_mode = from.blend_mode;
        self.effects = from.effects;
        self.lut = from.lut;
        self.key = from.key;
        self.mask = from.mask;
        self.wheels = from.wheels;
        self.curves = from.curves;
        self.pattern = from.pattern;
        self.particles = from.particles;
        self.gain = from.gain;
        (self.fade_in, self.fade_out, self.fade_shape) = (from.fade_in, from.fade_out, from.fade_shape);
    }
    /// Gain of the fades at sequence frame `frame` (its end counts as the end of the last frame).
    pub fn fade_at(&self, frame: i64) -> f64 {
        let side = |len: i64, from: i64| {
            if len > 0 {
                self.fade_shape.at(from as f64 / len as f64)
            } else {
                1.0
            }
        };
        side(self.fade_in, frame - self.start) * side(self.fade_out, self.end() - frame)
    }
    pub fn end(&self) -> i64 {
        self.start + self.duration
    }
    pub fn contains(&self, frame: i64) -> bool {
        self.start <= frame && frame < self.end()
    }
    /// Source frame shown at sequence frame `frame` (keyframes are stored in source frames).
    pub fn source_frame(&self, frame: i64) -> i64 {
        self.source_in + frame - self.start
    }
    /// Frame of the (retimed) media played at sequence frame `frame`: the source frame, mirrored when
    /// the clip is reversed.
    pub fn play_frame(&self, frame: i64) -> i64 {
        let f = self.source_frame(frame);
        match self.source_len {
            Some(len) if self.reversed => len - 1 - f,
            _ => f,
        }
    }

    /// Whether a speed ramp changes the media time inside the clip.
    pub fn ramped(&self) -> bool {
        !self.params.ramp.is_unramped()
    }

    /// Retimed source position at sequence frame `frame` with the speed ramp applied: the ramp
    /// multiplier is summed frame by frame from the clip head, so the clip keeps its length and a fast
    /// section reaches further into the media. Held at the last frame once the media runs out.
    pub fn ramp_pos(&self, frame: i64) -> f64 {
        let n = frame - self.start;
        let p = &self.params.ramp;
        let walked = if p.animated() {
            // shortcut: sums one value per frame (O(offset)); use closed forms per key segment if long
            // ramped clips get slow.
            (0..n)
                .map(|k| self.params.value(Prop::Ramp, self.source_in + k))
                .sum::<f64>()
                / 100.0
        } else {
            n as f64 * p.value / 100.0
        };
        let pos = self.source_in as f64 + walked;
        self.source_len.map_or(pos, |len| pos.min((len - 1) as f64))
    }

    /// Media time shown at sequence frame `frame`, in sequence frames (fractional when retimed or
    /// ramped), mirrored when the clip is reversed.
    pub fn media_frame(&self, frame: i64) -> f64 {
        if !self.ramped() {
            return self.play_frame(frame) as f64 * self.speed;
        }
        let pos = self.ramp_pos(frame);
        let pos = match self.source_len {
            Some(len) if self.reversed => (len - 1) as f64 - pos,
            _ => pos,
        };
        pos * self.speed
    }

    /// Moves every keyframe from frame `f` to `to(f)`, which must keep their order; of those that meet, one stays.
    fn map_keys(&mut self, to: impl Fn(i64) -> i64) {
        fn all<K>(keys: &mut Vec<K>, frame: impl Fn(&mut K) -> &mut i64, to: &impl Fn(i64) -> i64) {
            for k in keys.iter_mut() {
                let f = frame(k);
                *f = to(*f);
            }
            keys.dedup_by_key(|k| *frame(k));
        }
        for p in Prop::all() {
            all(&mut self.params.get_mut(p).keys, |k| &mut k.frame, &to);
        }
        all(&mut self.params.shape, |k| &mut k.frame, &to);
        all(&mut self.params.pin, |k| &mut k.frame, &to);
        if let Some(p) = &mut self.puppet {
            all(&mut p.poses, |k| &mut k.frame, &to);
        }
        for m in &mut self.masks.others {
            for p in &mut m.params {
                all(&mut p.keys, |k| &mut k.frame, &to);
            }
            all(&mut m.shape, |k| &mut k.frame, &to);
        }
        for p in self.effects.iter_mut().flat_map(|e| &mut e.params) {
            all(&mut p.value.keys, |k| &mut k.frame, &to);
        }
    }

    pub fn mask_count(&self) -> usize {
        self.mask.map_or(0, |_| 1 + self.masks.others.len())
    }

    /// The place of the edited mask among them.
    pub fn mask_index(&self) -> usize {
        self.masks.at.min(self.masks.others.len())
    }

    /// Makes mask `i` the edited one; how the clip looks stays the same.
    pub fn edit_mask(&mut self, i: usize) {
        let at = self.mask_index();
        let Some(mask) = self.mask.filter(|_| i != at && i < self.mask_count()) else {
            return;
        };
        let old = OtherMask {
            mask,
            op: self.masks.op,
            params: Prop::MASK.map(|p| self.params.get(p).clone()),
            shape: std::mem::take(&mut self.params.shape),
        };
        self.masks.others.insert(at, old);
        self.take_mask(i);
    }

    /// Moves others[i] into the place of the edited mask.
    fn take_mask(&mut self, i: usize) {
        let new = self.masks.others.remove(i);
        self.mask = Some(new.mask);
        self.masks.op = new.op;
        self.masks.at = i;
        for (p, v) in Prop::MASK.into_iter().zip(new.params) {
            *self.params.get_mut(p) = v;
        }
        self.params.shape = new.shape;
    }

    /// Adds a mask after the others and edits it. False when there is no room for one more.
    pub fn add_mask(&mut self, mask: Mask, op: MaskOp) -> bool {
        let n = self.mask_count();
        if n >= MaskStack::MAX {
            return false;
        }
        let none = crate::ClipParams::default();
        self.masks.others.push(OtherMask {
            mask: mask.clamped(),
            op,
            params: Prop::MASK.map(|p| none.get(p).clone()),
            shape: Vec::new(),
        });
        if n == 0 {
            self.masks.others.drain(..self.masks.others.len() - 1);
            self.take_mask(0);
        } else {
            self.edit_mask(n);
        }
        true
    }

    /// Takes the edited mask away; the one before it is edited next.
    pub fn remove_mask(&mut self) {
        if self.masks.others.is_empty() {
            self.mask = None;
            self.masks = MaskStack::default();
        } else {
            self.take_mask(self.mask_index().saturating_sub(1));
        }
    }

    /// The clip with mask `i` as the edited one.
    pub fn with_mask(&self, i: usize) -> std::borrow::Cow<'_, Clip> {
        if i == self.mask_index() || i >= self.mask_count() {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut c = self.clone();
        c.edit_mask(i);
        std::borrow::Cow::Owned(c)
    }

    /// Turns reverse playback on or off keeping the same stretch of media; keyframes stay where they
    /// are on the timeline. False for unbounded sources (stills, generators), which have no end.
    pub fn set_reversed(&mut self, on: bool) -> bool {
        let Some(len) = self.source_len else { return false };
        if self.reversed == on {
            return false;
        }
        let new_in = len - (self.source_in + self.duration);
        let shift = new_in - self.source_in;
        self.map_keys(|f| f + shift);
        // What was tracked is on the picture, which now runs the other way.
        for t in &mut self.trackers {
            t.start = len - 1 - t.span().1;
            t.samples.reverse();
        }
        self.source_in = new_in;
        self.reversed = on;
        true
    }

    /// Changes the speed keeping the same media: the source range, length and keyframes are rescaled
    /// (rounded to whole frames). The duration may change; the caller checks it still fits.
    pub fn set_speed(&mut self, speed: f64) {
        let r = self.speed / speed;
        let scale = |v: i64| (v as f64 * r).round() as i64;
        self.source_in = scale(self.source_in);
        self.duration = scale(self.duration).max(1);
        self.dissolve_in = scale(self.dissolve_in);
        self.source_len = self.source_len.map(|l| (l as f64 * r).floor() as i64);
        if let Some(l) = self.source_len {
            self.source_in = self.source_in.min(l - 1).max(0);
            self.duration = self.duration.min(l - self.source_in).max(1);
        }
        self.stretch_keys(r);
        self.speed = speed;
    }

    /// Moves keyframes and tracked places from source frame `f` to `f` × `r`.
    fn stretch_keys(&mut self, r: f64) {
        let scale = |v: i64| (v as f64 * r).round() as i64;
        self.map_keys(scale);
        for t in &mut self.trackers {
            let (a, b) = t.span();
            let first = scale(a);
            // shortcut: the nearest sample, so slowed clips move in steps; track again for in-between positions.
            let at = |f: i64| t.at(((f as f64 / r).round() as i64).clamp(a, b)).cloned();
            t.samples = (first..=scale(b)).filter_map(at).collect();
            t.start = first;
        }
    }

    /// Counts everything in frames of `to` instead of `from`, to the nearest one: the clip plays the same part of its
    /// media at the same time. Clips that touch still do.
    pub fn change_rate(&mut self, from: FrameRate, to: FrameRate) {
        let r = to.to_f64() / from.to_f64();
        let scale = |v: i64| (v as f64 * r).round() as i64;
        let end = scale(self.end());
        self.start = scale(self.start);
        self.duration = (end - self.start).max(1);
        self.source_in = scale(self.source_in);
        // A frame that begins before the media ends counts, so what fitted still does.
        self.source_len = self.source_len.map(|l| ((l as f64 * r - 1e-6).ceil() as i64).max(1));
        if let Some(l) = self.source_len {
            self.duration = self.duration.min(l);
            self.source_in = self.source_in.min(l - self.duration);
        }
        for v in [&mut self.fade_in, &mut self.fade_out, &mut self.dissolve_in] {
            *v = scale(*v);
        }
        if let Some(t) = &mut self.layer.time {
            t.step = scale(t.step as i64).clamp(1, 60) as u8;
        }
        self.stretch_keys(r);
    }

    /// Value of `prop` at sequence frame `frame`.
    pub fn param(&self, prop: Prop, frame: i64) -> f64 {
        let p = self.params.get(prop);
        match self.mask.and_then(|mut m| mask_field(&mut m, prop).map(|v| *v)) {
            Some(v) if !p.animated() => v as f64,
            _ => self.params.value(prop, self.source_frame(frame)),
        }
    }

    /// The shape mask as drawn at source frame `source_frame`, keyframed values applied.
    /// A freeform mask with shape keys takes its corners (and so its box) from them; its feather still
    /// follows the feather keys.
    pub fn mask_at(&self, source_frame: i64) -> Option<Mask> {
        let mut m = self.mask?;
        for prop in Prop::MASK {
            let p = self.params.get(prop);
            if let (true, Some(v)) = (p.animated(), mask_field(&mut m, prop)) {
                *v = self.params.value(prop, source_frame) as f32;
            }
        }
        if let (MaskShape::Freeform(_), Some(pts)) = (m.shape, shape_at(&self.params.shape, source_frame)) {
            m = m.with_corner_points(&pts).unwrap_or(m);
        }
        Some(m.clamped())
    }

    /// Runs `op` on a parameter. A mask parameter that is not keyframed keeps its value in `mask`, so it is
    /// copied into the parameter first and back afterwards.
    pub fn edit_param<R>(&mut self, prop: Prop, op: impl FnOnce(&mut crate::Param) -> R) -> R {
        let p = self.params.get_mut(prop);
        if let Some(v) = self
            .mask
            .as_mut()
            .and_then(|m| mask_field(m, prop))
            .filter(|_| !p.animated())
        {
            p.value = *v as f64;
        }
        let r = op(p);
        if let Some(m) = self.mask.as_mut() {
            if let Some(v) = mask_field(m, prop).filter(|_| !p.animated()) {
                *v = p.value as f32;
            }
            *m = m.clamped();
        }
        r
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: TrackId,
    pub name: String,
    pub kind: TrackKind,
    pub locked: bool,
    /// Video: hidden from output. Audio: unused (see `muted`).
    pub hidden: bool,
    pub muted: bool,
    pub solo: bool,
    /// Target for insert/overwrite edits from the project bin.
    pub targeted: bool,
    pub height: u32,
    /// Audio: track fader in dB (0 = unity).
    #[serde(default, skip_serializing_if = "is_zero_f")]
    pub volume: f64,
    /// Audio: balance, -1 (left) ..= 1 (right).
    #[serde(default, skip_serializing_if = "is_zero_f")]
    pub pan: f64,
    /// Audio: three-band EQ gains in dB (low shelf, mid peak, high shelf); all 0 = flat.
    #[serde(default, skip_serializing_if = "is_flat")]
    pub eq: [f64; 3],
    /// Audio: compressor after the EQ; ratio 1 with no makeup = off.
    #[serde(default, skip_serializing_if = "Compressor::is_off")]
    pub comp: Compressor,
    #[serde(default, skip_serializing_if = "TrackFx::is_off")]
    pub fx: TrackFx,
    /// Audio: the bus this track feeds (`None` = straight to the master).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bus: Option<TrackId>,
    /// Audio: a post-fader copy of the track sent to a bus, on top of its main output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send: Option<AuxSend>,
    /// Sorted by `start`, never overlapping.
    pub clips: Vec<Clip>,
}

/// How a fade gets from silence to the clip's own level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FadeShape {
    /// Even steps in amplitude.
    #[default]
    Linear,
    /// Even steps in power: quick away from silence.
    Power,
    /// Slow at both ends.
    Smooth,
}

impl FadeShape {
    pub const ALL: [Self; 3] = [Self::Linear, Self::Power, Self::Smooth];

    pub fn name(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::Power => "Equal power",
            Self::Smooth => "Smooth",
        }
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Gain at `t` of the way (0 to 1) out of silence.
    pub fn at(self, t: f64) -> f64 {
        use std::f64::consts::{FRAC_PI_2, PI};
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::Power => (t * FRAC_PI_2).sin(),
            Self::Smooth => (1.0 - (t * PI).cos()) / 2.0,
        }
    }
}

/// Track compressor settings (dB, ms).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Compressor {
    pub threshold_db: f64,
    pub ratio: f64,
    pub attack_ms: f64,
    pub release_ms: f64,
    pub makeup_db: f64,
}

impl Default for Compressor {
    fn default() -> Self {
        Self {
            threshold_db: -18.0,
            ratio: 1.0,
            attack_ms: 10.0,
            release_ms: 150.0,
            makeup_db: 0.0,
        }
    }
}

impl Compressor {
    pub fn is_off(&self) -> bool {
        self.ratio <= 1.0 && self.makeup_db == 0.0
    }

    /// Settings in range: threshold -60..0 dB, ratio 1..20, attack 0.1..200 ms, release 10..2000 ms,
    /// makeup 0..24 dB; anything not finite takes the default.
    pub fn clamped(self) -> Self {
        let d = Self::default();
        let f = |v: f64, lo: f64, hi: f64, def: f64| if v.is_finite() { v.clamp(lo, hi) } else { def };
        Self {
            threshold_db: f(self.threshold_db, -60.0, 0.0, d.threshold_db),
            ratio: f(self.ratio, 1.0, 20.0, d.ratio),
            attack_ms: f(self.attack_ms, 0.1, 200.0, d.attack_ms),
            release_ms: f(self.release_ms, 10.0, 2000.0, d.release_ms),
            makeup_db: f(self.makeup_db, 0.0, 24.0, d.makeup_db),
        }
    }
}

/// A track's filters and room; 0 turns each off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackFx {
    /// Hz; what is below, or above, is turned down.
    pub low_cut: f64,
    pub high_cut: f64,
    /// dB; the track is silent while it is quieter.
    pub gate_db: f64,
    /// dB; sharp "s" sounds above this level are turned down.
    pub deess_db: f64,
    pub echo_ms: f64,
    /// Percent.
    pub echo: f64,
    pub reverb: f64,
    /// dB by which steady noise in the recordings is turned down.
    pub denoise_db: f64,
}

impl TrackFx {
    /// In range; anything not finite is off.
    pub fn clamped(self) -> Self {
        let f = |v: f64, lo: f64, hi: f64| {
            if v.is_finite() && v != 0.0 {
                v.clamp(lo, hi)
            } else {
                0.0
            }
        };
        Self {
            low_cut: f(self.low_cut, 20.0, 2000.0),
            high_cut: f(self.high_cut, 500.0, 20_000.0),
            gate_db: f(self.gate_db, -90.0, 0.0),
            deess_db: f(self.deess_db, -60.0, 0.0),
            echo_ms: f(self.echo_ms, 1.0, 2000.0),
            echo: f(self.echo, 0.0, 100.0),
            reverb: f(self.reverb, 0.0, 100.0),
            denoise_db: f(self.denoise_db, 0.0, 40.0),
        }
    }

    pub fn is_off(&self) -> bool {
        *self == Self::default()
    }

    /// Whether it still sounds after the track's last clip.
    pub fn rings(&self) -> bool {
        self.echo > 0.0 && self.echo_ms > 0.0 || self.reverb > 0.0
    }
}

fn is_zero_f(v: &f64) -> bool {
    *v == 0.0
}

fn is_flat(v: &[f64; 3]) -> bool {
    v.iter().all(|g| *g == 0.0)
}

impl Track {
    pub fn new(kind: TrackKind, name: impl Into<String>) -> Self {
        Self {
            id: TrackId::new(),
            name: name.into(),
            kind,
            locked: false,
            hidden: false,
            muted: false,
            solo: false,
            targeted: false,
            height: 48,
            volume: 0.0,
            pan: 0.0,
            eq: [0.0; 3],
            comp: Compressor::default(),
            fx: TrackFx::default(),
            bus: None,
            send: None,
            clips: Vec::new(),
        }
    }

    /// Clips intersecting `[from, to)`, found by binary search (timeline virtualization).
    pub fn clips_in_range(&self, from: i64, to: i64) -> &[Clip] {
        // Clips are non-overlapping and sorted, so ends are sorted too.
        let lo = self.clips.partition_point(|c| c.end() <= from);
        let hi = self.clips.partition_point(|c| c.start < to);
        &self.clips[lo..hi.max(lo)]
    }

    pub fn clip_at(&self, frame: i64) -> Option<&Clip> {
        self.clips_in_range(frame, frame + 1).first()
    }

    pub fn end(&self) -> i64 {
        self.clips.last().map_or(0, Clip::end)
    }

    /// Transition window at the head of clip `i`, as `(first frame, length)`. Shortened to the clips
    /// themselves and, for a cross dissolve (which shows both clips at once), to the media they have
    /// beyond the cut (handles; wipes too); `None` when the previous clip is not directly adjacent.
    pub fn dissolve(&self, i: usize) -> Option<(i64, i64)> {
        let b = self.clips.get(i)?;
        let a = self.clips.get(i.checked_sub(1)?)?;
        if b.dissolve_in <= 0 || a.end() != b.start {
            return None;
        }
        let overlap = b.transition.dip_colour().is_none();
        let a_handle = match a.source_len {
            Some(l) if overlap => l - a.source_in - a.duration,
            _ => i64::MAX,
        };
        let b_handle = if overlap { b.source_in } else { i64::MAX };
        let before = (b.dissolve_in / 2).min(b_handle).min(a.duration);
        let after = (b.dissolve_in - b.dissolve_in / 2).min(a_handle).min(b.duration);
        let (before, after) = (before.max(0), after.max(0));
        (before + after > 0).then_some((b.start - before, before + after))
    }

    /// Transition covering `frame`: index of the incoming clip and progress 0..1 (frame centres).
    pub fn transition_at(&self, frame: i64) -> Option<(usize, f64)> {
        let i = self.clips.partition_point(|c| c.end() <= frame);
        [i, i + 1].into_iter().find_map(|b| {
            let (s, len) = self.dissolve(b)?;
            (s..s + len)
                .contains(&frame)
                .then(|| (b, ((frame - s) as f64 + 0.5) / len as f64))
        })
    }

    /// Clips visible at `frame` with their opacity factor: one clip, or the outgoing and incoming clips
    /// of a cross dissolve (incoming last, factor = progress) or wipe (both 1; `wipe_at` masks the
    /// incoming one). A dip shows the outgoing clip for its first
    /// half and the incoming clip for the second; `dip_at` gives the colour drawn over them.
    pub fn clips_at(&self, frame: i64) -> Vec<(&Clip, f64)> {
        if let Some((b, t)) = self.transition_at(frame) {
            return match self.clips[b].transition {
                Transition::CrossDissolve => vec![(&self.clips[b - 1], 1.0), (&self.clips[b], t)],
                k if k.wipe_shape().is_some() => vec![(&self.clips[b - 1], 1.0), (&self.clips[b], 1.0)],
                _ if frame < self.clips[b].start => vec![(&self.clips[b - 1], 1.0)],
                _ => vec![(&self.clips[b], 1.0)],
            };
        }
        self.clip_at(frame).map(|c| vec![(c, 1.0)]).unwrap_or_default()
    }

    /// Wipe at `frame`: the incoming clip, the edge direction and progress 0..1.
    pub fn wipe_at(&self, frame: i64) -> Option<(ClipId, WipeShape, f64)> {
        let (b, t) = self.transition_at(frame)?;
        let c = &self.clips[b];
        Some((c.id, c.transition.wipe_shape()?, t))
    }

    /// Dip colour over this track's clips at `frame` and its strength, rising to 1 at the cut.
    pub fn dip_at(&self, frame: i64) -> Option<([u8; 4], f64)> {
        let (b, _) = self.transition_at(frame)?;
        let colour = self.clips[b].transition.dip_colour()?;
        Some((
            colour,
            dip_strength(self.dissolve(b)?, self.clips[b].start, frame as f64 + 0.5),
        ))
    }
}

/// How far into a dip the time `pos` (in frames) is: 0 at the window's ends, 1 at the cut. Each side of
/// the cut ramps on its own, so a dip clamped by a short clip on one side stays centred on the cut.
pub fn dip_strength((start, len): (i64, i64), cut: i64, pos: f64) -> f64 {
    let f = pos;
    let k = if pos < cut as f64 {
        (f - start as f64) / (cut - start) as f64
    } else {
        ((start + len) as f64 - f) / (start + len - cut) as f64
    };
    k.clamp(0.0, 1.0)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub frame: i64,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sequence {
    pub id: SequenceId,
    pub name: String,
    pub rate: FrameRate,
    pub width: u32,
    pub height: u32,
    pub sample_rate: u32,
    /// Video and audio tracks. Video tracks are listed bottom (V1) to top; audio A1 downward.
    pub tracks: Vec<Track>,
    pub markers: Vec<Marker>,
    pub in_point: Option<i64>,
    pub out_point: Option<i64>,
    /// Peak limiter on the master output at `LIMITER_CEILING_DB` (otherwise the mix is hard-clipped at 0 dBFS).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub limiter: bool,
    /// Master fader in dB, before the limiter.
    #[serde(default, skip_serializing_if = "is_zero_f")]
    pub master: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub master_muted: bool,
    /// Audio submix buses, between the tracks routed to them and the master.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buses: Vec<Bus>,
    /// Set on compositions, whose tracks are layers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comp: Option<crate::Composition>,
    /// Node graph of a composition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph: Option<crate::NodeGraph>,
    /// Settings of its layers that clips showing it can change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub controls: Vec<crate::Control>,
}

/// Audio submix: the tracks routed to it are summed, then its compressor, fader and mute apply.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bus {
    /// Shares the track id space so meters can be keyed the same way.
    pub id: TrackId,
    pub name: String,
    /// Fader in dB (0 = unity).
    #[serde(default, skip_serializing_if = "is_zero_f")]
    pub volume: f64,
    #[serde(default)]
    pub muted: bool,
    #[serde(default, skip_serializing_if = "Compressor::is_off")]
    pub comp: Compressor,
}

/// A track's aux send: the post-fader, post-pan signal at `level` dB into `bus`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AuxSend {
    pub bus: TrackId,
    pub level: f64,
}

impl Sequence {
    pub fn new(name: impl Into<String>, rate: FrameRate, width: u32, height: u32) -> Self {
        let mut s = Self {
            id: SequenceId::new(),
            name: name.into(),
            rate,
            width,
            height,
            sample_rate: 48_000,
            tracks: Vec::new(),
            markers: Vec::new(),
            in_point: None,
            out_point: None,
            buses: Vec::new(),
            limiter: false,
            master: 0.0,
            master_muted: false,
            comp: None,
            graph: None,
            controls: Vec::new(),
        };
        for kind in [
            TrackKind::Video,
            TrackKind::Video,
            TrackKind::Video,
            TrackKind::Audio,
            TrackKind::Audio,
        ] {
            s.push_track(kind);
        }
        for kind in [TrackKind::Video, TrackKind::Audio] {
            if let Some(t) = s.tracks.iter_mut().find(|t| t.kind == kind) {
                t.targeted = true;
            }
        }
        s
    }

    pub fn push_track(&mut self, kind: TrackKind) -> TrackId {
        let n = self.tracks.iter().filter(|t| t.kind == kind).count() + 1;
        let prefix = if kind == TrackKind::Video { "V" } else { "A" };
        let t = Track::new(kind, format!("{prefix}{n}"));
        let id = t.id;
        self.tracks.push(t);
        id
    }

    /// End of the last clip, or a composition's own length.
    pub fn duration(&self) -> i64 {
        if let Some(c) = self.comp {
            return c.duration;
        }
        self.tracks.iter().map(Track::end).max().unwrap_or(0)
    }

    pub fn track_index(&self, id: TrackId) -> Option<usize> {
        self.tracks.iter().position(|t| t.id == id)
    }

    /// (track index, clip index)
    pub fn find_clip(&self, id: ClipId) -> Option<(usize, usize)> {
        self.tracks
            .iter()
            .enumerate()
            .find_map(|(ti, t)| t.clips.iter().position(|c| c.id == id).map(|ci| (ti, ci)))
    }

    /// Whether every clip on the track is another layer's matte.
    pub fn only_cuts(&self, t: &Track) -> bool {
        !t.clips.is_empty() && t.clips.iter().all(|c| self.is_matte(c.id))
    }

    pub fn clip(&self, id: ClipId) -> Option<&Clip> {
        self.find_clip(id).map(|(t, c)| &self.tracks[t].clips[c])
    }

    /// Ids of the clip and every clip linked to it.
    pub fn link_group(&self, id: ClipId) -> Vec<ClipId> {
        match self.clip(id).and_then(|c| c.link) {
            Some(link) => self
                .tracks
                .iter()
                .flat_map(|t| &t.clips)
                .filter(|c| c.link == Some(link))
                .map(|c| c.id)
                .collect(),
            None => vec![id],
        }
    }

    /// What selecting a clip selects: its linked partners, and its group with theirs.
    pub fn together(&self, id: ClipId) -> Vec<ClipId> {
        let group = self.clip(id).and_then(|c| c.group);
        let mut out = self.link_group(id);
        if group.is_some() {
            let members = self.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.group == group);
            out.extend(members.flat_map(|c| self.link_group(c.id)));
            out.sort_unstable();
            out.dedup();
        }
        out
    }

    /// Topmost visible, enabled video clip at `frame` (top track = last video track).
    pub fn top_video_clip_at(&self, frame: i64) -> Option<&Clip> {
        self.tracks
            .iter()
            .rev()
            .filter(|t| t.kind == TrackKind::Video && !t.hidden)
            .find_map(|t| t.clip_at(frame).filter(|c| c.enabled))
    }

    /// Checks structural invariants; used by tests and debug builds after every edit.
    /// Changes the frame rate; everything stays where it is in time, to the nearest frame.
    pub fn change_rate(&mut self, to: FrameRate) {
        let from = self.rate;
        let r = to.to_f64() / from.to_f64();
        let scale = |v: i64| (v as f64 * r).round() as i64;
        for t in &mut self.tracks {
            let mut free = 0;
            for c in &mut t.clips {
                c.change_rate(from, to);
                // Clips of less than a new frame still get one, which pushes those right behind them.
                c.start = c.start.max(free);
                free = c.end();
            }
        }
        for m in &mut self.markers {
            m.frame = scale(m.frame);
        }
        for p in [&mut self.in_point, &mut self.out_point].into_iter().flatten() {
            *p = scale(*p);
        }
        if let Some(c) = &mut self.comp {
            c.duration = scale(c.duration).max(1);
            c.hold = c.hold.map(scale);
        }
        self.rate = to;
    }

    pub fn validate(&self) -> Result<(), String> {
        for t in &self.tracks {
            for c in &t.clips {
                if c.duration < 1 || c.start < 0 || c.source_in < 0 {
                    return Err(format!("{}: invalid clip {:?}", t.name, c));
                }
                if c.source_len.is_some_and(|len| c.source_in + c.duration > len) {
                    return Err(format!("{}: clip exceeds source {:?}", t.name, c));
                }
            }
            for w in t.clips.windows(2) {
                if w[0].end() > w[1].start {
                    return Err(format!("{}: overlap {:?} / {:?}", t.name, w[0].id, w[1].id));
                }
            }
        }
        Ok(())
    }
}

/// A filter-plugin effect as applied to a clip. The plugin's filter template and parameters are copied
/// in, so the project renders the same without the plugin file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginEffect {
    /// The plugin's id (its manifest file name without extension).
    pub id: String,
    pub name: String,
    /// FFmpeg filter chain with `{param}` placeholders.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub filter: String,
    /// WGSL code of a shader effect, which has no filter chain.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub shader: String,
    pub params: Vec<PluginParam>,
    /// Kept with its settings, but not applied.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginParam {
    pub id: String,
    pub label: String,
    pub min: f64,
    pub max: f64,
    /// In the file its fields stand beside the others. Formulas are not used here.
    #[serde(flatten)]
    pub value: crate::anim::Param,
    /// Written as a whole number (for filter options that only take integers).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub integer: bool,
}

impl PluginParam {
    /// The value at source frame `f` within its limits, whole when it has to be.
    pub fn at(&self, f: i64) -> f64 {
        let v = self.value.at(f);
        let v = if self.min <= self.max {
            v.clamp(self.min, self.max)
        } else {
            v
        };
        if self.integer { v.round() } else { v }
    }
}

impl PluginEffect {
    /// Parameter names and values at source frame `f`, for a shader.
    pub fn values(&self, f: i64) -> Vec<(String, f32)> {
        self.params.iter().map(|p| (p.id.clone(), p.at(f) as f32)).collect()
    }

    /// The filter chain with every `{param}` replaced by its (clamped) value at source frame `f`.
    pub fn chain(&self, f: i64) -> String {
        self.params.iter().fold(self.filter.clone(), |s, p| {
            let v = (p.at(f) * 10_000.0).round() / 10_000.0;
            s.replace(&format!("{{{}}}", p.id), &format!("{v}"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_settings_take_keyframes_that_stay_with_the_clip() {
        // As projects without keyframes have it.
        let old = r#"{"id":"r","label":"R","min":0.0,"max":10.0,"value":4.0}"#;
        let mut p: PluginParam = serde_json::from_str(old).unwrap();
        assert_eq!(serde_json::to_string(&p).unwrap(), old);
        p.value.set_animated(10, true);
        p.value.set(20, 30.0);
        assert_eq!([0, 10, 12, 15, 99].map(|f| p.at(f)), [4.0, 4.0, 9.2, 10.0, 10.0]);
        assert_eq!(
            serde_json::from_str::<PluginParam>(&serde_json::to_string(&p).unwrap()).unwrap(),
            p
        );
        let mut c = Clip::new(AssetId::new(), "c", 0, 40, Some(100));
        c.effects.push(PluginEffect {
            off: false,
            id: "blur".into(),
            name: "Blur".into(),
            filter: "gblur={r}".into(),
            shader: String::new(),
            params: vec![p],
        });
        assert_eq!(
            (c.effects[0].chain(10), c.effects[0].chain(15)),
            ("gblur=4".into(), "gblur=10".into())
        );
        let mut later = Clip::new(AssetId::new(), "d", 0, 40, Some(100));
        later.source_in = 50;
        later.take_attributes(&c);
        assert_eq!(later.effects[0].params[0].value.keys[0].frame, 60);
        c.set_speed(2.0);
        assert_eq!(c.effects[0].params[0].value.keys[1].frame, 10);
    }

    #[test]
    fn freeform_masks_save_as_point_lists_and_reject_bad_ones() {
        let m = Mask::new(MaskShape::Freeform(
            Outline::new(&[[0.5, 0.0], [1.0, 1.0], [0.0, 1.0]]).unwrap(),
        ));
        let json = serde_json::to_string(&m).unwrap();
        assert!(
            json.contains(r#""shape":{"Freeform":[[0.5,0.0],[1.0,1.0],[0.0,1.0]]}"#),
            "{json}"
        );
        assert_eq!(serde_json::from_str::<Mask>(&json).unwrap(), m);
        let two = json.replace("[[0.5,0.0],", "[");
        assert!(serde_json::from_str::<Mask>(&two).is_err());
        assert!(Outline::new(&[[0.0, f32::NAN], [1.0, 0.0], [0.0, 1.0]]).is_none());
    }

    #[test]
    fn curved_outlines_pass_through_their_corners_and_save_their_flag() {
        let o = Outline::hexagon().with_smooth(true);
        let poly = o.polygon();
        assert_eq!(poly.len(), 6 * Outline::STEPS);
        for (i, c) in o.points().iter().enumerate() {
            assert_eq!(poly[i * Outline::STEPS], *c, "corner {i} is on the curve");
        }
        // Between corners the curve bulges outward of the straight edge (top edge y = 0 → above it).
        assert!(poly[Outline::STEPS / 2][1] < 0.0, "{:?}", poly[Outline::STEPS / 2]);
        let json = serde_json::to_string(&o).unwrap();
        assert!(json.contains(r#""smooth":true"#), "{json}");
        assert_eq!(serde_json::from_str::<Outline>(&json).unwrap(), o);
        assert_eq!(Outline::hexagon().polygon(), Outline::hexagon().points());
    }

    #[test]
    fn shape_keys_move_each_corner_and_set_the_box() {
        let tri = |dx: f32| Outline::new(&[[0.2 + dx, 0.2], [0.6 + dx, 0.2], [0.4 + dx, 0.6]]).unwrap();
        let keys = [
            ShapeKey {
                frame: 10,
                corners: tri(0.0),
            },
            ShapeKey {
                frame: 20,
                corners: tri(0.2),
            },
        ];
        assert_eq!(shape_at(&keys, 0).unwrap(), tri(0.0).points(), "before the first key");
        assert_eq!(shape_at(&keys, 99).unwrap(), tri(0.2).points(), "after the last");
        let mid = shape_at(&keys, 15).unwrap();
        assert!(
            (mid[0][0] - 0.3).abs() < 1e-6 && (mid[2][0] - 0.5).abs() < 1e-6,
            "{mid:?}"
        );
        assert!(shape_at(&[], 5).is_none());

        let mut c = Clip::new(AssetId::new(), "c", 0, 50, Some(50));
        c.mask = Some(Mask::new(MaskShape::Freeform(Outline::hexagon())));
        c.params.shape = keys.to_vec();
        let m = c.mask_at(15).unwrap();
        assert!(
            (m.x - 50.0).abs() < 1e-3 && (m.width - 40.0).abs() < 1e-3,
            "box from the corners: {m:?}"
        );
        let back = m.corner_points().unwrap();
        assert!(
            back.iter()
                .zip(&mid)
                .all(|(a, b)| (a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5)
        );
        // A different corner count holds the earlier shape.
        c.params.shape[1].corners = Outline::hexagon();
        assert_eq!(c.mask_at(15).unwrap().corner_points().unwrap().len(), 3);
    }

    #[test]
    fn pasted_attributes_keep_timing_and_move_keyframes_with_the_clip() {
        let mut from = Clip::new(AssetId::new(), "a", 0, 50, None);
        from.source_in = 10;
        from.blend_mode = BlendMode::Screen;
        from.params.opacity.keys = vec![crate::Key {
            frame: 15, // 5 frames into the clip
            value: 40.0,
            interp: crate::Interp::Linear,
        }];
        let mut to = Clip::new(AssetId::new(), "b", 200, 30, None);
        to.source_in = 100;
        to.speed = 2.0;
        to.params.ramp.value = 150.0;
        let (id, asset) = (to.id, to.asset);
        to.take_attributes(&from);
        assert_eq!(to.blend_mode, BlendMode::Screen);
        assert_eq!(to.params.opacity.keys[0].frame, 105, "still 5 frames into the clip");
        assert_eq!(
            (to.id, to.asset, to.start, to.duration, to.source_in),
            (id, asset, 200, 30, 100)
        );
        assert_eq!((to.speed, to.params.ramp.value), (2.0, 150.0), "speed stays");
    }
}
