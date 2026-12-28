//! Animatable clip parameters. Keyframes are stored in *source* frames (sequence-rate frames from the
//! start of the media), so they stay attached to the content when a clip is trimmed, slipped or split.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub enum Interp {
    #[default]
    Linear,
    /// Holds the value until the next keyframe.
    Hold,
    /// Smoothstep ease in and out.
    Ease,
    /// A cubic Bézier from (0, 0) to (1, 1) with these two handles `[x1, y1, x2, y2]`: x is the share of the time
    /// to the next key (0..1), y the share of the change in value (outside 0..1 it overshoots).
    Bezier([f64; 4]),
}

impl Interp {
    /// The named curves offered for a segment.
    pub const PRESETS: [(&str, Interp); 7] = [
        ("Linear", Interp::Linear),
        ("Ease", Interp::Ease),
        ("Ease in", Interp::Bezier([0.55, 0.0, 1.0, 0.45])),
        ("Ease out", Interp::Bezier([0.0, 0.55, 0.45, 1.0])),
        ("Curve", Interp::Bezier([0.4, 0.0, 0.2, 1.0])),
        ("Overshoot", Interp::Bezier([0.3, 1.6, 0.6, 1.0])),
        ("Hold", Interp::Hold),
    ];

    /// Share of the change in value reached after the share `t` (0..1) of the time.
    pub fn ease(self, t: f64) -> f64 {
        match self {
            Interp::Linear => t,
            Interp::Hold => 0.0,
            Interp::Ease => t * t * (3.0 - 2.0 * t),
            Interp::Bezier([x1, y1, x2, y2]) => {
                let at = |a: f64, b: f64, s: f64| {
                    let r = 1.0 - s;
                    3.0 * r * r * s * a + 3.0 * r * s * s * b + s * s * s
                };
                // x grows with s while the handles stay within 0..1, so halving always finds the time.
                let (x1, x2) = (x1.clamp(0.0, 1.0), x2.clamp(0.0, 1.0));
                let (mut lo, mut hi) = (0.0, 1.0);
                for _ in 0..40 {
                    let mid = (lo + hi) / 2.0;
                    if at(x1, x2, mid) < t {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                at(y1, y2, (lo + hi) / 2.0)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub frame: i64,
    pub value: f64,
    /// Interpolation from this key to the next.
    pub interp: Interp,
}

/// A value that is either constant or keyframed (when `keys` is non-empty, `value` is unused).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Param {
    pub value: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<Key>,
    /// Formula applied to that value (see `crate::expr`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expr: Option<String>,
}

impl Param {
    pub const fn constant(value: f64) -> Self {
        Self {
            value,
            keys: Vec::new(),
            expr: None,
        }
    }

    /// Neither keyframed nor computed (the constant itself is kept elsewhere, as for mask parameters).
    pub fn is_still(&self) -> bool {
        self.keys.is_empty() && self.expr.is_none()
    }

    pub(crate) fn is_zero(&self) -> bool {
        self.is_still() && self.value == 0.0
    }

    /// The speed ramp at its default: no keys and 100 %.
    pub fn is_unramped(&self) -> bool {
        self.is_still() && self.value == 100.0
    }

    fn is_quarter(&self) -> bool {
        self.is_still() && self.value == 25.0
    }

    fn is_forty(&self) -> bool {
        self.is_still() && self.value == 40.0
    }

    fn is_sixty(&self) -> bool {
        self.is_still() && self.value == 60.0
    }

    fn is_thirty(&self) -> bool {
        self.is_still() && self.value == 30.0
    }

    pub fn animated(&self) -> bool {
        !self.keys.is_empty()
    }

    /// Value at source frame `f`, without the formula.
    pub fn at(&self, f: i64) -> f64 {
        let k = &self.keys;
        let Some(first) = k.first() else { return self.value };
        if f <= first.frame {
            return first.value;
        }
        let i = k.partition_point(|key| key.frame <= f);
        let Some(next) = k.get(i) else { return k[i - 1].value };
        let prev = k[i - 1];
        let t = (f - prev.frame) as f64 / (next.frame - prev.frame) as f64;
        prev.value + (next.value - prev.value) * prev.interp.ease(t)
    }

    /// Sets the value at `f`: a keyframe when animated, otherwise the constant.
    pub fn set(&mut self, f: i64, value: f64) {
        if !self.animated() {
            self.value = value;
            return;
        }
        match self.keys.binary_search_by_key(&f, |k| k.frame) {
            Ok(i) => self.keys[i].value = value,
            Err(i) => self.keys.insert(
                i,
                Key {
                    frame: f,
                    value,
                    interp: Interp::Linear,
                },
            ),
        }
    }

    /// Turns animation on (first keyframe at `f` holding the current value) or off (constant = value at `f`).
    pub fn set_animated(&mut self, f: i64, on: bool) {
        let v = self.at(f);
        if on && !self.animated() {
            self.keys.push(Key {
                frame: f,
                value: v,
                interp: Interp::Linear,
            });
        } else if !on {
            self.keys.clear();
            self.value = v;
        }
    }

    /// Moves the key at `from` to `to`, keeping its value and interpolation; false when there is no key
    /// at `from` or another key already sits at `to`.
    pub fn move_key(&mut self, from: i64, to: i64) -> bool {
        if from == to || self.keys.iter().any(|k| k.frame == to) {
            return false;
        }
        let Ok(i) = self.keys.binary_search_by_key(&from, |k| k.frame) else {
            return false;
        };
        let k = self.keys.remove(i);
        let j = self.keys.partition_point(|k| k.frame < to);
        self.keys.insert(j, Key { frame: to, ..k });
        true
    }

    /// Removes the keyframe at `f`; removing the last one makes the parameter constant at that value.
    pub fn remove_key(&mut self, f: i64) -> bool {
        let Ok(i) = self.keys.binary_search_by_key(&f, |k| k.frame) else {
            return false;
        };
        let k = self.keys.remove(i);
        if self.keys.is_empty() {
            self.value = k.value;
        }
        true
    }

    pub fn set_interp(&mut self, f: i64, interp: Interp) -> bool {
        match self.keys.binary_search_by_key(&f, |k| k.frame) {
            Ok(i) => {
                self.keys[i].interp = interp;
                true
            }
            Err(_) => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Prop {
    /// Horizontal offset from the frame centre, in sequence pixels.
    PosX,
    PosY,
    /// Percent of the fitted size.
    Scale,
    /// Degrees, clockwise.
    Rotation,
    /// The point the clip turns and scales around, in sequence pixels from its centre (before scaling);
    /// it is drawn at the clip's position.
    AnchorX,
    AnchorY,
    /// Percent.
    Opacity,
    /// Audio gain in dB.
    Volume,
    /// Percent added to every channel (-100..100).
    Brightness,
    /// Percent; 100 = unchanged.
    Contrast,
    /// Percent; 0 = greyscale, 100 = unchanged.
    Saturation,
    /// Gaussian blur radius in sequence pixels (≈ 3 sigma); 0 = sharp.
    Blur,
    /// Unsharp-mask amount in percent (0 = off, 100 = edges overshoot by their full contrast).
    Sharpen,
    /// Cut off each side, in percent of the picture's width or height.
    CropLeft,
    CropTop,
    CropRight,
    CropBottom,
    /// Shape mask centre, size and feather, in percent of the clip frame (see `Mask`).
    MaskX,
    MaskY,
    MaskWidth,
    MaskHeight,
    MaskFeather,
    /// Pattern clips: size of one repeat in percent of the frame height, turn in degrees, movement in repeats
    /// (for noise, change over time), and how gradual the change between the colours is in percent.
    PatternSize,
    PatternAngle,
    PatternShift,
    PatternSoft,
    /// Layers in space (see `crate::space`): sequence pixels away from the viewer, and degrees around the horizontal and
    /// the vertical axis.
    PosZ,
    Tilt,
    Turn,
    /// Cameras: degrees from the top to the bottom edge of the picture (0 = no perspective), and percent of the distance
    /// at which a layer at depth 0 is shown in its own size by a camera of 40°.
    ViewAngle,
    Distance,
    /// Lights: percent; pixels where the light has faded out (0 = never); degrees across a spot's cone and percent of it
    /// that fades towards its edge.
    Intensity,
    Reach,
    Cone,
    ConeSoft,
    /// Tied layers: percent of the tie that counts, and percent of the way round the outline.
    Tie,
    Along,
    /// Speed ramp multiplier in percent of the clip speed (100 = unchanged). Keyframed, it speeds up or
    /// slows down the media inside the clip without changing the clip's length.
    Ramp,
    /// Particles clips: see `crate::ParticleParams`.
    Rate,
    Life,
    Speed,
    Direction,
    Spread,
    Vary,
    EmitWidth,
    EmitHeight,
    EmitDepth,
    Gravity,
    Wind,
    Drag,
    Turbulence,
    DotSize,
    EndSize,
    Spin,
    Streak,
    FadeIn,
    FadeOut,
}

impl Prop {
    pub const VIDEO: [Prop; 12] = [
        Prop::PosX,
        Prop::PosY,
        Prop::Scale,
        Prop::Rotation,
        Prop::AnchorX,
        Prop::AnchorY,
        Prop::Opacity,
        Prop::Brightness,
        Prop::Contrast,
        Prop::Saturation,
        Prop::Blur,
        Prop::Sharpen,
    ];

    pub const CROP: [Prop; 4] = [Prop::CropLeft, Prop::CropTop, Prop::CropRight, Prop::CropBottom];

    /// Shape mask parameters; shown and used only while the clip has a mask.
    pub const MASK: [Prop; 5] = [
        Prop::MaskX,
        Prop::MaskY,
        Prop::MaskWidth,
        Prop::MaskHeight,
        Prop::MaskFeather,
    ];

    /// Shown only for pattern clips.
    pub const PATTERN: [Prop; 4] = [
        Prop::PatternSize,
        Prop::PatternAngle,
        Prop::PatternShift,
        Prop::PatternSoft,
    ];

    /// What places a layer in space, in the order `Pose` takes it apart.
    pub const TRANSFORM_3D: [Prop; 7] = [
        Prop::PosX,
        Prop::PosY,
        Prop::PosZ,
        Prop::Tilt,
        Prop::Turn,
        Prop::Rotation,
        Prop::Scale,
    ];

    /// Shown only for layers in space.
    pub const SPACE: [Prop; 3] = [Prop::PosZ, Prop::Tilt, Prop::Turn];

    /// Shown only for cameras.
    pub const CAMERA: [Prop; 2] = [Prop::ViewAngle, Prop::Distance];

    /// Shown only for lights.
    pub const LIGHT: [Prop; 4] = [Prop::Intensity, Prop::Reach, Prop::Cone, Prop::ConeSoft];

    /// Shown only for layers tied to another one.
    pub const TIED: [Prop; 2] = [Prop::Tie, Prop::Along];

    /// Every parameter there is.
    pub fn all() -> impl Iterator<Item = Prop> {
        let video = Self::VIDEO.into_iter().chain([Prop::Volume, Prop::Ramp]);
        let made = Self::CROP.into_iter().chain(Self::MASK).chain(Self::PATTERN);
        let space = Self::SPACE.into_iter().chain(Self::CAMERA).chain(Self::LIGHT);
        let space = space.chain(Self::PARTICLES).chain(Self::TIED);
        video.chain(made).chain(space)
    }

    pub fn label(self) -> &'static str {
        match self {
            Prop::PosX => "Position X",
            Prop::PosY => "Position Y",
            Prop::Scale => "Scale",
            Prop::Rotation => "Rotation",
            Prop::AnchorX => "Anchor X",
            Prop::AnchorY => "Anchor Y",
            Prop::Opacity => "Opacity",
            Prop::Volume => "Volume",
            Prop::Brightness => "Brightness",
            Prop::Contrast => "Contrast",
            Prop::Saturation => "Saturation",
            Prop::Blur => "Blur",
            Prop::Sharpen => "Sharpen",
            Prop::CropLeft => "Crop left",
            Prop::CropTop => "Crop top",
            Prop::CropRight => "Crop right",
            Prop::CropBottom => "Crop bottom",
            Prop::MaskX => "Mask X",
            Prop::MaskY => "Mask Y",
            Prop::MaskWidth => "Mask width",
            Prop::MaskHeight => "Mask height",
            Prop::MaskFeather => "Mask feather",
            Prop::PatternSize => "Size",
            Prop::PatternAngle => "Angle",
            Prop::PatternShift => "Shift",
            Prop::PatternSoft => "Softness",
            Prop::PosZ => "Position Z",
            Prop::Tilt => "Tilt",
            Prop::Turn => "Turn",
            Prop::ViewAngle => "View angle",
            Prop::Distance => "Distance",
            Prop::Intensity => "Intensity",
            Prop::Reach => "Reach",
            Prop::Cone => "Cone",
            Prop::ConeSoft => "Cone softness",
            Prop::Tie => "Tie strength",
            Prop::Along => "Along outline",
            Prop::Ramp => "Speed ramp",
            _ => self.particle_info().map_or("", |i| i.2),
        }
    }

    fn particle_info(self) -> Option<&'static (Prop, &'static str, &'static str, (f64, f64))> {
        crate::particles::ParticleParams::INFO.iter().find(|i| i.0 == self)
    }

    /// Allowed range, used to clamp edits.
    pub fn range(self) -> (f64, f64) {
        match self {
            Prop::PosX | Prop::PosY | Prop::AnchorX | Prop::AnchorY => (-100_000.0, 100_000.0),
            Prop::Scale => (0.0, 10_000.0),
            Prop::Rotation => (-36_000.0, 36_000.0),
            Prop::Opacity => (0.0, 100.0),
            Prop::Volume => (-96.0, 24.0),
            Prop::Brightness => (-100.0, 100.0),
            Prop::Contrast | Prop::Saturation => (0.0, 400.0),
            Prop::Blur => (0.0, 500.0),
            Prop::Sharpen => (0.0, 500.0),
            Prop::CropLeft | Prop::CropTop | Prop::CropRight | Prop::CropBottom => (0.0, 100.0),
            Prop::MaskX | Prop::MaskY => (0.0, 100.0),
            Prop::MaskWidth | Prop::MaskHeight => (0.0, 200.0),
            Prop::MaskFeather => (0.0, 50.0),
            Prop::PatternSize => (0.5, 1000.0),
            Prop::PatternAngle => (-36_000.0, 36_000.0),
            Prop::PatternShift => (-10_000.0, 10_000.0),
            Prop::PatternSoft => (0.0, 100.0),
            Prop::PosZ => (-1_000_000.0, 1_000_000.0),
            Prop::Tilt => (-36_000.0, 36_000.0),
            Prop::Turn => (-36_000.0, 36_000.0),
            Prop::ViewAngle => (0.0, 150.0),
            Prop::Distance => (1.0, 10_000.0),
            Prop::Intensity => (0.0, 1000.0),
            Prop::Reach => (0.0, 1_000_000.0),
            Prop::Cone => (1.0, 175.0),
            Prop::ConeSoft => (0.0, 100.0),
            Prop::Tie => (0.0, 100.0),
            Prop::Along => (-100_000.0, 100_000.0),
            Prop::Ramp => (10.0, 1000.0),
            _ => self.particle_info().map_or((0.0, 0.0), |i| i.3),
        }
    }
}

/// Per-clip parameters. Defaults are the identity transform at full opacity and 0 dB.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipParams {
    pub pos_x: Param,
    pub pos_y: Param,
    pub scale: Param,
    pub rotation: Param,
    #[serde(skip_serializing_if = "Param::is_zero")]
    pub anchor_x: Param,
    #[serde(skip_serializing_if = "Param::is_zero")]
    pub anchor_y: Param,
    pub opacity: Param,
    pub volume: Param,
    pub brightness: Param,
    pub contrast: Param,
    pub saturation: Param,
    pub blur: Param,
    pub sharpen: Param,
    #[serde(skip_serializing_if = "Param::is_zero")]
    pub crop_left: Param,
    #[serde(skip_serializing_if = "Param::is_zero")]
    pub crop_top: Param,
    #[serde(skip_serializing_if = "Param::is_zero")]
    pub crop_right: Param,
    #[serde(skip_serializing_if = "Param::is_zero")]
    pub crop_bottom: Param,
    // Keyframes of the shape mask; while one is not keyframed its value lives in `Clip::mask`.
    #[serde(skip_serializing_if = "Param::is_still")]
    pub mask_x: Param,
    #[serde(skip_serializing_if = "Param::is_still")]
    pub mask_y: Param,
    #[serde(skip_serializing_if = "Param::is_still")]
    pub mask_width: Param,
    #[serde(skip_serializing_if = "Param::is_still")]
    pub mask_height: Param,
    #[serde(skip_serializing_if = "Param::is_still")]
    pub mask_feather: Param,
    #[serde(skip_serializing_if = "Param::is_quarter")]
    pub pattern_size: Param,
    #[serde(skip_serializing_if = "Param::is_zero")]
    pub pattern_angle: Param,
    #[serde(skip_serializing_if = "Param::is_zero")]
    pub pattern_shift: Param,
    #[serde(skip_serializing_if = "Param::is_unramped")]
    pub pattern_soft: Param,
    #[serde(skip_serializing_if = "Param::is_zero")]
    pub pos_z: Param,
    #[serde(skip_serializing_if = "Param::is_zero")]
    pub tilt: Param,
    #[serde(skip_serializing_if = "Param::is_zero")]
    pub turn: Param,
    #[serde(skip_serializing_if = "Param::is_forty")]
    pub view_angle: Param,
    #[serde(skip_serializing_if = "Param::is_unramped")]
    pub distance: Param,
    #[serde(skip_serializing_if = "Param::is_unramped")]
    pub intensity: Param,
    #[serde(skip_serializing_if = "Param::is_zero")]
    pub reach: Param,
    #[serde(skip_serializing_if = "Param::is_sixty")]
    pub cone: Param,
    #[serde(skip_serializing_if = "Param::is_thirty")]
    pub cone_soft: Param,
    #[serde(skip_serializing_if = "Param::is_unramped")]
    pub tie: Param,
    #[serde(skip_serializing_if = "Param::is_zero")]
    pub along: Param,
    #[serde(skip_serializing_if = "Param::is_unramped")]
    pub ramp: Param,
    #[serde(skip_serializing_if = "crate::ParticleParams::is_default")]
    pub particles: Box<crate::ParticleParams>,
    /// Keyframes of a freeform mask's shape, sorted by frame (see `crate::shape_at`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shape: Vec<crate::ShapeKey>,
    /// Corner pin: where the picture's corners (top-left, top-right, bottom-right, bottom-left) are on the
    /// canvas (0..1 each way), sorted by frame. Takes the place of position, scale and rotation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pin: Vec<crate::ShapeKey>,
}

impl Default for ClipParams {
    fn default() -> Self {
        Self {
            pos_x: Param::constant(0.0),
            pos_y: Param::constant(0.0),
            scale: Param::constant(100.0),
            rotation: Param::constant(0.0),
            anchor_x: Param::constant(0.0),
            anchor_y: Param::constant(0.0),
            opacity: Param::constant(100.0),
            volume: Param::constant(0.0),
            brightness: Param::constant(0.0),
            contrast: Param::constant(100.0),
            saturation: Param::constant(100.0),
            blur: Param::constant(0.0),
            sharpen: Param::constant(0.0),
            crop_left: Param::constant(0.0),
            crop_top: Param::constant(0.0),
            crop_right: Param::constant(0.0),
            crop_bottom: Param::constant(0.0),
            mask_x: Param::constant(50.0),
            mask_y: Param::constant(50.0),
            mask_width: Param::constant(60.0),
            mask_height: Param::constant(60.0),
            mask_feather: Param::constant(2.0),
            pattern_size: Param::constant(25.0),
            pattern_angle: Param::constant(0.0),
            pattern_shift: Param::constant(0.0),
            pattern_soft: Param::constant(100.0),
            pos_z: Param::constant(0.0),
            tilt: Param::constant(0.0),
            turn: Param::constant(0.0),
            view_angle: Param::constant(40.0),
            distance: Param::constant(100.0),
            intensity: Param::constant(100.0),
            reach: Param::constant(0.0),
            cone: Param::constant(60.0),
            cone_soft: Param::constant(30.0),
            tie: Param::constant(100.0),
            along: Param::constant(0.0),
            ramp: Param::constant(100.0),
            particles: Default::default(),
            shape: Vec::new(),
            pin: Vec::new(),
        }
    }
}

impl ClipParams {
    pub fn get(&self, p: Prop) -> &Param {
        match p {
            Prop::PosX => &self.pos_x,
            Prop::PosY => &self.pos_y,
            Prop::Scale => &self.scale,
            Prop::Rotation => &self.rotation,
            Prop::AnchorX => &self.anchor_x,
            Prop::AnchorY => &self.anchor_y,
            Prop::Opacity => &self.opacity,
            Prop::Volume => &self.volume,
            Prop::Brightness => &self.brightness,
            Prop::Contrast => &self.contrast,
            Prop::Saturation => &self.saturation,
            Prop::Blur => &self.blur,
            Prop::Sharpen => &self.sharpen,
            Prop::CropLeft => &self.crop_left,
            Prop::CropTop => &self.crop_top,
            Prop::CropRight => &self.crop_right,
            Prop::CropBottom => &self.crop_bottom,
            Prop::MaskX => &self.mask_x,
            Prop::MaskY => &self.mask_y,
            Prop::MaskWidth => &self.mask_width,
            Prop::MaskHeight => &self.mask_height,
            Prop::MaskFeather => &self.mask_feather,
            Prop::PatternSize => &self.pattern_size,
            Prop::PatternAngle => &self.pattern_angle,
            Prop::PatternShift => &self.pattern_shift,
            Prop::PatternSoft => &self.pattern_soft,
            Prop::PosZ => &self.pos_z,
            Prop::Tilt => &self.tilt,
            Prop::Turn => &self.turn,
            Prop::ViewAngle => &self.view_angle,
            Prop::Distance => &self.distance,
            Prop::Intensity => &self.intensity,
            Prop::Reach => &self.reach,
            Prop::Cone => &self.cone,
            Prop::ConeSoft => &self.cone_soft,
            Prop::Tie => &self.tie,
            Prop::Along => &self.along,
            Prop::Ramp => &self.ramp,
            _ => self.particles.get(p).unwrap_or(&self.ramp),
        }
    }

    /// Value at source frame `f`, kept in the parameter's range (an overshooting curve can leave it).
    pub fn value(&self, p: Prop, f: i64) -> f64 {
        let (lo, hi) = p.range();
        self.get(p).at(f).clamp(lo, hi)
    }

    pub fn get_mut(&mut self, p: Prop) -> &mut Param {
        match p {
            Prop::PosX => &mut self.pos_x,
            Prop::PosY => &mut self.pos_y,
            Prop::Scale => &mut self.scale,
            Prop::Rotation => &mut self.rotation,
            Prop::AnchorX => &mut self.anchor_x,
            Prop::AnchorY => &mut self.anchor_y,
            Prop::Opacity => &mut self.opacity,
            Prop::Volume => &mut self.volume,
            Prop::Brightness => &mut self.brightness,
            Prop::Contrast => &mut self.contrast,
            Prop::Saturation => &mut self.saturation,
            Prop::Blur => &mut self.blur,
            Prop::Sharpen => &mut self.sharpen,
            Prop::CropLeft => &mut self.crop_left,
            Prop::CropTop => &mut self.crop_top,
            Prop::CropRight => &mut self.crop_right,
            Prop::CropBottom => &mut self.crop_bottom,
            Prop::MaskX => &mut self.mask_x,
            Prop::MaskY => &mut self.mask_y,
            Prop::MaskWidth => &mut self.mask_width,
            Prop::MaskHeight => &mut self.mask_height,
            Prop::MaskFeather => &mut self.mask_feather,
            Prop::PatternSize => &mut self.pattern_size,
            Prop::PatternAngle => &mut self.pattern_angle,
            Prop::PatternShift => &mut self.pattern_shift,
            Prop::PatternSoft => &mut self.pattern_soft,
            Prop::PosZ => &mut self.pos_z,
            Prop::Tilt => &mut self.tilt,
            Prop::Turn => &mut self.turn,
            Prop::ViewAngle => &mut self.view_angle,
            Prop::Distance => &mut self.distance,
            Prop::Intensity => &mut self.intensity,
            Prop::Reach => &mut self.reach,
            Prop::Cone => &mut self.cone,
            Prop::ConeSoft => &mut self.cone_soft,
            Prop::Tie => &mut self.tie,
            Prop::Along => &mut self.along,
            Prop::Ramp => &mut self.ramp,
            _ => self.particles.get_mut(p).unwrap_or(&mut self.ramp),
        }
    }

    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    /// Every parameter, video and audio.
    pub fn all(&self) -> impl Iterator<Item = &Param> {
        Prop::all().map(|p| self.get(p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolates_and_holds() {
        let mut p = Param::constant(5.0);
        assert_eq!(p.at(100), 5.0);
        p.set_animated(0, true);
        p.set(10, 15.0);
        assert_eq!(p.at(-5), 5.0);
        assert_eq!(p.at(5), 10.0);
        assert_eq!(p.at(50), 15.0);
        p.set_interp(0, Interp::Hold);
        assert_eq!(p.at(9), 5.0);
        p.set_interp(0, Interp::Ease);
        assert!((p.at(2) - 5.0 - 10.0 * 0.104).abs() < 1e-9);
        assert_eq!(p.at(5), 10.0);
    }

    #[test]
    fn bezier_curves_start_and_end_on_the_keys_and_stay_in_range() {
        for (name, i) in Interp::PRESETS {
            assert!(i.ease(0.0).abs() < 1e-9, "{name}");
            assert!(i == Interp::Hold || (i.ease(1.0) - 1.0).abs() < 1e-6, "{name}");
        }
        // Handles on the diagonal are a straight line; "ease in" starts slowly, "ease out" ends slowly.
        let third = 1.0 / 3.0;
        let line = Interp::Bezier([third, third, 2.0 * third, 2.0 * third]);
        assert!((line.ease(0.3) - 0.3).abs() < 1e-6);
        assert!(Interp::PRESETS[2].1.ease(0.3) < 0.2 && Interp::PRESETS[3].1.ease(0.3) > 0.4);
        // Overshoot passes the target, but opacity never leaves 0..100 %.
        let mut p = ClipParams::default();
        p.opacity.set_animated(0, true);
        p.opacity.set(0, 0.0);
        p.opacity.set(10, 100.0);
        p.opacity.set_interp(0, Interp::PRESETS[5].1);
        assert!((0..10).any(|f| p.opacity.at(f) > 105.0));
        assert!((0..10).all(|f| p.value(Prop::Opacity, f) <= 100.0));
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<ClipParams>(&json).unwrap(), p);
    }

    #[test]
    fn toggling_animation_keeps_the_current_value() {
        let mut p = Param::constant(1.0);
        p.set_animated(0, true);
        p.set(20, 3.0);
        p.set_animated(10, false);
        assert_eq!(p, Param::constant(2.0));
        p.set_animated(0, true);
        assert!(p.remove_key(0));
        assert_eq!(p, Param::constant(2.0));
    }

    #[test]
    fn old_projects_without_params_load_with_defaults() {
        let p: ClipParams = serde_json::from_str("{}").unwrap();
        assert!(p.is_default());
        let json = serde_json::to_string(&ClipParams::default()).unwrap();
        assert!(!json.contains("keys"), "constant params stay compact: {json}");
    }
}
