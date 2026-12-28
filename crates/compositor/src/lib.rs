//! Timeline evaluation and compositing. Preview and export both call [`render_frame`], so what you see
//! is what gets exported.
// shortcut: CPU compositor (8-bit sRGB, letterboxed layers, no blend modes); replace with the WGPU
// compositor in Phase 3 while keeping this as the reference/fallback path.

mod blend;
mod blur;
mod gpu;
mod key;
mod lut;
mod moments;
mod motion;
mod particles;
mod pattern;
mod pool;
mod puppet;
pub mod shader;
pub mod space;
mod text;

pub use gpu::GpuCompositor;
pub use lut::{Lut3d, parse_cube};
pub use moments::{Mixing, fewer_samples};
pub use motion::motion_table;
pub use particles::{MAX_ALIVE, Swarm};
pub use pattern::PatternLook;
pub use pool::DecoderPool;
pub use puppet::Mesh;
pub use text::font_families;

use std::path::PathBuf;
use yarumi_core::Rational;
use yarumi_media::VideoFrame;
use yarumi_project::{AssetSource, Project};
use yarumi_timeline::{BlendMode, MaskOp, MatteMode, NodeGraph, NodeKind, Prop, Sequence, TextStyle, Track, TrackKind};

/// Pixel content of one layer.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Matte([u8; 4]),
    Media {
        path: PathBuf,
        time: Rational,
    },
    /// Frame blending: the frames shown at `a` and `b`, mixed with weight `t` on `b`.
    MediaBlend {
        path: PathBuf,
        a: Rational,
        b: Rational,
        t: f32,
        /// Follow the motion from one to the other instead of fading.
        flow: bool,
    },
    /// Title text in its style (see `text::rasterize`).
    Text {
        text: String,
        style: TextStyle,
    },
    /// A gradient, geometric pattern or noise.
    Pattern(PatternLook),
    Particles(std::sync::Arc<Swarm>),
    /// A nested sequence: its own layers at the nested frame, drawn into a `width`×`height`-shaped image.
    Nested {
        layers: Vec<Layer>,
        width: u32,
        height: u32,
    },
    /// A layer cut out by a track matte, drawn on a transparent canvas. No `matte`: the matte layer shows
    /// nothing at this frame.
    Matted {
        fill: Box<Layer>,
        matte: Option<Box<Layer>>,
        mode: MatteMode,
    },
    /// A layer in its own frame, bent by puppet pins.
    Puppet {
        flat: Box<Layer>,
        mesh: std::sync::Arc<Mesh>,
    },
    /// A layer as it is at several moments, put together; `None` where it draws nothing.
    Moments {
        pictures: Vec<Option<Layer>>,
        how: Mixing,
    },
    /// An adjustment layer: the picture composited so far, with this layer's effects.
    Adjustment,
    /// Clip whose asset is missing from the project.
    Missing,
}

impl Source {
    /// Media, text and nested sequences are drawn from pixels (and take effects); mattes are solid.
    fn has_pixels(&self) -> bool {
        matches!(
            self,
            Source::Media { .. }
                | Source::MediaBlend { .. }
                | Source::Text { .. }
                | Source::Pattern(_)
                | Source::Particles(_)
                | Source::Nested { .. }
                | Source::Matted { .. }
                | Source::Puppet { .. }
                | Source::Moments { .. }
                | Source::Adjustment
        )
    }
}

/// Nesting deeper than this draws nothing (a guard; cycles are refused when clips are placed).
const MAX_NEST_DEPTH: u32 = 8;

/// Layer placement relative to the canvas, so the same plan renders at any preview or export size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Xform {
    /// Offset of the layer centre from the canvas centre, as a fraction of canvas width / height.
    pub x: f32,
    pub y: f32,
    /// 1.0 = fitted to the canvas.
    pub scale: f32,
    /// Degrees, clockwise.
    pub rotation: f32,
    /// 0..=1.
    pub opacity: f32,
}

impl Xform {
    pub const IDENTITY: Xform = Xform {
        x: 0.0,
        y: 0.0,
        scale: 1.0,
        rotation: 0.0,
        opacity: 1.0,
    };

    pub fn is_identity(&self) -> bool {
        *self == Self::IDENTITY
    }

    /// Geometry only (opacity ignored).
    fn is_placement_identity(&self) -> bool {
        Xform { opacity: 1.0, ..*self }.is_identity()
    }
}

/// Basic colour correction in 0..1 sRGB: contrast around mid-grey, then brightness, then saturation
/// around Rec.709 luma, clamped. The WGSL compositor uses the same maths.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grade {
    /// Added to every channel (-1..1).
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
}

impl Grade {
    pub const IDENTITY: Grade = Grade {
        brightness: 0.0,
        contrast: 1.0,
        saturation: 1.0,
    };

    pub fn is_identity(&self) -> bool {
        *self == Self::IDENTITY
    }

    pub fn apply(&self, c: [u8; 4]) -> [u8; 4] {
        let f = |v: u8| (v as f32 / 255.0 - 0.5) * self.contrast + 0.5 + self.brightness;
        let (r, g, b) = (f(c[0]), f(c[1]), f(c[2]));
        let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let out = |v: f32| ((l + (v - l) * self.saturation).clamp(0.0, 1.0) * 255.0).round() as u8;
        [out(r), out(g), out(b), c[3]]
    }
}

/// Canvas-space reveal mask of a wipe's incoming layer: the part of the canvas the edge has passed is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wipe {
    pub shape: yarumi_timeline::WipeShape,
    /// 0..1.
    pub progress: f32,
}

impl Wipe {
    /// Edge feather as a fraction of the travel.
    const SOFT: f32 = 0.04;
    /// `(mode, [a, b, c])` for the shape on a `w`×`h` canvas. Mode 0, edge: travel position 0..1 is
    /// `a·x + b·y + c`. Mode 1, iris: distance from (a, b) times c. Mode 2, clock: clockwise angle from
    /// 12 o'clock around (a, b), as a fraction of a turn. Mode 3, box: the larger of |x·a − 1| and
    /// |y·b − 1| (an axis with 0 left out).
    fn params(&self, w: u32, h: u32) -> (f32, [f32; 3]) {
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        match self.shape {
            yarumi_timeline::WipeShape::Edge([dx, dy]) => (
                0.0,
                [dx / w as f32, dy / h as f32, dx.min(0.0).abs() + dy.min(0.0).abs()],
            ),
            yarumi_timeline::WipeShape::Iris => (1.0, [cx, cy, 1.0 / cx.hypot(cy).max(1e-6)]),
            yarumi_timeline::WipeShape::Clock => (2.0, [cx, cy, 0.0]),
            yarumi_timeline::WipeShape::Box([ax, ay]) => (
                3.0,
                [if ax { 1.0 / cx } else { 0.0 }, if ay { 1.0 / cy } else { 0.0 }, 0.0],
            ),
        }
    }
    /// Coverage 0..1 at a canvas pixel centre. The WGSL compositor uses the same maths.
    fn coverage(&self, (mode, p): (f32, [f32; 3]), x: f32, y: f32) -> f32 {
        let s = if mode < 0.5 {
            p[0] * x + p[1] * y + p[2]
        } else if mode < 1.5 {
            (x - p[0]).hypot(y - p[1]) * p[2]
        } else if mode < 2.5 {
            ((x - p[0]).atan2(-(y - p[1])) / std::f32::consts::TAU + 1.0).fract()
        } else {
            let along = |v: f32, k: f32| if k > 0.0 { (v * k - 1.0).abs() } else { 0.0 };
            along(x, p[0]).max(along(y, p[1]))
        };
        ((self.progress * (1.0 + Self::SOFT) - s) / Self::SOFT).clamp(0.0, 1.0)
    }
}

/// What a crop leaves, as a mask whose edge is one pixel of the sequence soft.
fn crop_mask([left, top, right, bottom]: [f64; 4], scale: f32, height: u32) -> yarumi_timeline::Mask {
    // Where nothing is cut the mask ends well outside, so that the picture's own edge stays as it is.
    let out = |v: f64| if v <= 0.0 { -0.05 } else { v };
    let (left, top, right, bottom) = (out(left), out(top), 1.0 - out(right), 1.0 - out(bottom));
    let nothing = right <= left || bottom <= top;
    yarumi_timeline::Mask {
        x: if nothing {
            -1000.0
        } else {
            ((left + right) * 50.0) as f32
        },
        y: ((top + bottom) * 50.0) as f32,
        width: ((right - left).max(0.0) * 100.0) as f32,
        height: ((bottom - top).max(0.0) * 100.0) as f32,
        feather: 100.0 / height.max(1) as f32 / scale.max(0.01),
        ..yarumi_timeline::Mask::new(yarumi_timeline::MaskShape::Rectangle)
    }
}

/// Coverage 0..1 of all masks of `layer` at (u, v), see `mask_coverage`.
fn masks_coverage(layer: &Layer, u: f32, v: f32, size: (f32, f32)) -> f32 {
    let Some(first) = &layer.mask else { return 1.0 };
    let first = mask_coverage(first, u, v, size);
    layer.more_masks.iter().fold(first, |all, (op, m)| {
        let c = mask_coverage(m, u, v, size);
        match op {
            MaskOp::Add => all + c - all * c,
            MaskOp::Subtract => all * (1.0 - c),
            MaskOp::Intersect => all * c,
        }
    })
}

/// Coverage 0..1 of a shape mask at (u, v) in the layer's frame, `size` being its drawn size in canvas
/// pixels. The WGSL compositor uses the same maths.
fn mask_coverage(m: &yarumi_timeline::Mask, u: f32, v: f32, size: (f32, f32)) -> f32 {
    let (cx, cy, hw, hh) = (m.x / 100.0, m.y / 100.0, m.width / 200.0, m.height / 200.0);
    let (dx, dy) = ((u - cx).abs(), (v - cy).abs());
    let freeform = |o: &yarumi_timeline::Outline| {
        // Signed distance to the polygon in pixels (even-odd inside test).
        let pt = |p: [f32; 2]| {
            (
                ((cx - hw) + p[0] * 2.0 * hw) * size.0,
                ((cy - hh) + p[1] * 2.0 * hh) * size.1,
            )
        };
        let (qx, qy) = (u * size.0, v * size.1);
        let pts = o.polygon();
        let (mut d, mut inside) = (f32::MAX, false);
        for i in 0..pts.len() {
            let ((ax, ay), (bx, by)) = (pt(pts[i]), pt(pts[(i + 1) % pts.len()]));
            let (ex, ey) = (bx - ax, by - ay);
            let t = (((qx - ax) * ex + (qy - ay) * ey) / (ex * ex + ey * ey).max(1e-12)).clamp(0.0, 1.0);
            d = d.min((qx - ax - ex * t).hypot(qy - ay - ey * t));
            if (ay > qy) != (by > qy) && qx < ax + (qy - ay) / (by - ay) * ex {
                inside = !inside;
            }
        }
        if inside { d } else { -d }
    };
    // Distance to the edge in pixels, positive inside.
    // shortcut: the ellipse distance is radial, so the feather is uneven on very elongated ellipses.
    let d = match m.shape {
        yarumi_timeline::MaskShape::Rectangle => ((hw - dx) * size.0).min((hh - dy) * size.1),
        yarumi_timeline::MaskShape::Ellipse => {
            let r = ((dx / hw.max(1e-6)).powi(2) + (dy / hh.max(1e-6)).powi(2)).sqrt();
            (1.0 - r) * (hw * size.0).min(hh * size.1)
        }
        yarumi_timeline::MaskShape::Freeform(o) => freeform(&o),
    };
    let f = (m.feather / 100.0 * size.1).max(1e-3);
    let c = (d / f + 0.5).clamp(0.0, 1.0);
    if m.invert { 1.0 - c } else { c }
}

/// What one visible video layer needs to be drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub source: Source,
    pub xform: Xform,
    /// Applied to media frames; matte colours are graded when planned.
    pub grade: Grade,
    /// Gaussian blur radius as a fraction of the canvas height (media and text layers).
    pub blur: f32,
    /// Unsharp-mask amount (1.0 = 100 %) with a fixed radius of `SHARPEN_RADIUS` of the canvas height.
    pub sharpen: f32,
    /// 3D LUT applied to the pixels before the grade (media and text layers).
    pub lut: Option<PathBuf>,
    /// Chroma key, applied first (media layers).
    pub key: Option<yarumi_timeline::ChromaKey>,
    /// Lift / gamma / gain wheels, after the LUT (media and text layers).
    pub wheels: Option<yarumi_timeline::ColorWheels>,
    /// Tone curves, after the wheels (media and text layers).
    pub curves: Option<yarumi_timeline::Curves>,
    /// Wipe mask (the incoming clip of a wipe transition).
    pub wipe: Option<Wipe>,
    /// Corner pin: takes a place on the canvas (0..1 each way) to one in the picture, in place of `xform`'s
    /// position, scale and rotation (see `pinned`).
    pub pin: Option<[f32; 9]>,
    /// Layers in space: how far away the middle is, and the lights on it.
    pub depth: Option<f32>,
    pub lit: Option<space::Lit>,
    /// The clip's shape mask, in the layer's own frame.
    pub mask: Option<yarumi_timeline::Mask>,
    /// Further masks, applied to it in order.
    pub more_masks: Vec<(MaskOp, yarumi_timeline::Mask)>,
    /// Filter-plugin chains run on the pixels right after decoding (media, text and nested layers).
    pub filters: Vec<String>,
    /// Custom shader effects, run after the filters (GPU only).
    pub shaders: Vec<shader::ShaderPass>,
    /// How the layer combines with those below (adjustment layers always replace).
    pub blend: BlendMode,
}

impl Layer {
    /// Calls `f` with this layer and all those its picture is made of (not what particles take from others).
    pub fn visit(&mut self, f: &mut dyn FnMut(&mut Layer)) {
        f(self);
        match &mut self.source {
            Source::Nested { layers, .. } => layers.iter_mut().for_each(|l| l.visit(f)),
            Source::Matted { fill, matte, .. } => {
                fill.visit(f);
                matte.iter_mut().for_each(|l| l.visit(f));
            }
            Source::Puppet { flat, .. } => flat.visit(f),
            Source::Moments { pictures, how } => {
                pictures.iter_mut().flatten().for_each(|l| l.visit(f));
                if let Mixing::Guided(l) = how {
                    l.visit(f);
                }
            }
            _ => {}
        }
    }

    pub fn matte(rgba: [u8; 4]) -> Self {
        Self {
            source: Source::Matte(rgba),
            xform: Xform::IDENTITY,
            grade: Grade::IDENTITY,
            blur: 0.0,
            sharpen: 0.0,
            lut: None,
            key: None,
            wheels: None,
            curves: None,
            wipe: None,
            pin: None,
            depth: None,
            lit: None,
            mask: None,
            more_masks: Vec::new(),
            filters: Vec::new(),
            shaders: Vec::new(),
            blend: BlendMode::Normal,
        }
    }
    pub fn media(path: impl Into<PathBuf>, time: Rational) -> Self {
        Self {
            source: Source::Media {
                path: path.into(),
                time,
            },
            xform: Xform::IDENTITY,
            grade: Grade::IDENTITY,
            blur: 0.0,
            sharpen: 0.0,
            lut: None,
            key: None,
            wheels: None,
            curves: None,
            wipe: None,
            pin: None,
            depth: None,
            lit: None,
            mask: None,
            more_masks: Vec::new(),
            filters: Vec::new(),
            shaders: Vec::new(),
            blend: BlendMode::Normal,
        }
    }
    /// Covers the whole canvas with opaque pixels (so everything below can be skipped).
    fn is_opaque_full(&self) -> bool {
        matches!(self.source, Source::Matte(c) if c[3] == 255)
            && self.shaders.is_empty()
            && self.xform.is_identity()
            && self.wipe.is_none()
            && self.pin.is_none()
            && self.mask.is_none()
            && self.blend == BlendMode::Normal
    }
}

/// Visible layers at `frame`, bottom to top: video tracks V1 upward, hidden tracks, disabled clips and
/// fully transparent clips skipped.
pub fn plan(project: &Project, seq: &Sequence, frame: i64) -> Vec<Layer> {
    plan_at(project, seq, frame, 0, None)
}

/// Angles of a multicam sequence: its video tracks up to the last one that holds clips (empty tracks a new
/// sequence starts with are not cameras).
pub fn angle_count(multicam: &Sequence) -> usize {
    let video: Vec<_> = multicam.tracks.iter().filter(|t| t.kind == TrackKind::Video).collect();
    video.iter().rposition(|t| !t.clips.is_empty()).map_or(0, |i| i + 1)
}

/// Every angle of a multicam sequence at its `frame`, side by side: angle 1 top left, then row by row in a
/// grid of `cols` columns (returned with the layers), each cell the canvas scaled by 1 / `cols`.
pub fn angle_grid(project: &Project, multicam: &Sequence, frame: i64) -> (Vec<Layer>, usize) {
    let n = angle_count(multicam);
    let cols = (n as f64).sqrt().ceil().max(1.0) as usize;
    let rows = n.div_ceil(cols).max(1);
    let layers = (0..n)
        .map(|i| Layer {
            source: Source::Nested {
                layers: plan_at(project, multicam, frame, 1, Some(i as u8)),
                width: multicam.width,
                height: multicam.height,
            },
            xform: Xform {
                x: ((i % cols) as f32 + 0.5) / cols as f32 - 0.5,
                y: ((i / cols) as f32 + 0.5) / rows as f32 - 0.5,
                scale: 1.0 / cols as f32,
                ..Xform::IDENTITY
            },
            ..Layer::matte([0, 0, 0, 0])
        })
        .collect();
    (layers, cols)
}

/// `angle` keeps only that video track (V1 = 0), shown even if hidden: a multicam clip's chosen angle.
fn plan_at(project: &Project, seq: &Sequence, frame: i64, depth: u32, angle: Option<u8>) -> Vec<Layer> {
    if seq.comp.is_some_and(|c| frame >= c.duration) {
        return Vec::new();
    }
    let background = seq.comp.map(|c| Layer::matte(c.background)).filter(|_| angle.is_none());
    let background = background.filter(|l| !matches!(l.source, Source::Matte([.., 0])));
    let video = || seq.tracks.iter().filter(|t| t.kind == TrackKind::Video);
    let any_solo = video().any(|t| t.solo);
    let shown = |t: &Track| !t.hidden && (!any_solo || t.solo);
    if let Some(graph) = seq.graph.as_ref().filter(|g| g.on && angle.is_none()) {
        let at = At {
            project,
            seq,
            frame,
            depth,
        };
        return graph.output().map_or(Vec::new(), |out| {
            node_layers(&at, graph, out.id, background.as_ref(), &shown)
        });
    }
    let layers = video()
        .enumerate()
        .filter(|(i, t)| angle.map_or(shown(t), |a| *i == a as usize))
        .flat_map(|(_, t)| track_layers(project, seq, frame, t, depth, &|c| !seq.is_matte(c.id)));
    let mut layers: Vec<Layer> = background.into_iter().chain(layers).collect();
    space::sort_by_depth(&mut layers);
    layers
}

/// The clips of a track that `keep` lets through, at `frame`, with its transition.
fn track_layers(
    project: &Project,
    seq: &Sequence,
    frame: i64,
    t: &Track,
    depth: u32,
    keep: &dyn Fn(&yarumi_timeline::Clip) -> bool,
) -> Vec<Layer> {
    let clips = t.clips_at(frame).into_iter();
    let clips = clips.filter(|(c, _)| c.enabled && keep(c));
    let wipe = t.wipe_at(frame);
    // A dip draws its colour over the track's clip(s), so lower tracks are covered at the cut.
    let dip = t.dip_at(frame).map(|(colour, k)| {
        let mut l = Layer::matte(colour);
        l.xform.opacity = k as f32;
        l
    });
    clips
        .filter_map(|(c, fade)| {
            let mut l = timed_layer(project, seq, frame, c, fade, depth, true)?;
            l.wipe = wipe.filter(|(id, ..)| *id == c.id).map(|(_, shape, p)| Wipe {
                shape,
                progress: p as f32,
            });
            Some(l)
        })
        .chain(dip)
        .filter(|l| l.xform.opacity > 0.0)
        .collect()
}

/// Where a node graph is evaluated.
struct At<'a> {
    project: &'a Project,
    seq: &'a Sequence,
    frame: i64,
    depth: u32,
}

/// The picture of a node as layers over nothing. Only what the node uses is visited.
// shortcut: a node used twice is planned twice (`NodeGraph::check` limits how often), and drawn twice without a GPU;
// plan shared nodes once if such graphs get slow.
fn node_layers(
    at: &At,
    graph: &NodeGraph,
    id: u32,
    background: Option<&Layer>,
    shown: &dyn Fn(&Track) -> bool,
) -> Vec<Layer> {
    let Some(node) = graph.node(id) else { return Vec::new() };
    let input = |i: usize| node.inputs[i].map_or(Vec::new(), |n| node_layers(at, graph, n, background, shown));
    match node.kind {
        NodeKind::Output => input(0),
        NodeKind::Background => background.cloned().into_iter().collect(),
        NodeKind::Layer(track) => {
            let mut below = input(0);
            let Some(t) = at.seq.tracks.iter().find(|t| t.id == track && shown(t)) else {
                return below;
            };
            let null = t.clips.iter().find(|c| {
                let asset = at.project.asset(c.asset);
                c.enabled && c.contains(at.frame) && asset.is_some_and(|a| a.source == AssetSource::Null {})
            });
            if let Some(c) = null {
                // A null draws nothing itself: its transform and effects apply to what it is given.
                return if below.is_empty() {
                    below
                } else {
                    let source = nested(at.seq, below);
                    dressed(at.project, at.seq, at.frame, c, 1.0, source)
                        .into_iter()
                        .collect()
                };
            }
            let only_cuts = at.seq.only_cuts(t);
            let keep = |c: &yarumi_timeline::Clip| only_cuts || !at.seq.is_matte(c.id);
            below.extend(track_layers(at.project, at.seq, at.frame, t, at.depth, &keep));
            below
        }
        NodeKind::Merge(mode) => {
            let (mut below, above) = (input(0), input(1));
            let plain = |l: &Layer| l.blend == BlendMode::Normal && l.source != Source::Adjustment;
            if mode == BlendMode::Normal && above.iter().all(plain) {
                below.extend(above);
            } else if let Some(l) = one_layer(at.seq, above) {
                below.push(Layer { blend: mode, ..l });
            }
            below
        }
        NodeKind::Matte(mode) => {
            let Some(fill) = one_layer(at.seq, input(0)) else {
                return Vec::new();
            };
            let source = Source::Matted {
                fill: Box::new(fill),
                matte: one_layer(at.seq, input(1)).map(Box::new),
                mode,
            };
            vec![Layer {
                source,
                ..Layer::matte([0; 4])
            }]
        }
    }
}

/// Layers drawn into a picture of their own, the size of the sequence.
fn nested(seq: &Sequence, layers: Vec<Layer>) -> Source {
    Source::Nested {
        layers,
        width: seq.width,
        height: seq.height,
    }
}

/// `layers` as a single one, to be blended or cut out as a whole.
fn one_layer(seq: &Sequence, mut layers: Vec<Layer>) -> Option<Layer> {
    match layers.as_slice() {
        [] => None,
        [l] if l.source != Source::Adjustment => layers.pop().map(|l| Layer {
            blend: BlendMode::Normal,
            ..l
        }),
        _ => Some(Layer {
            source: nested(seq, layers),
            ..Layer::matte([0; 4])
        }),
    }
}

/// `clip_layer` with the clip's motion blur and time effect, cut out by its matte if `cut`.
fn timed_layer(
    project: &Project,
    seq: &Sequence,
    frame: i64,
    c: &yarumi_timeline::Clip,
    fade: f64,
    depth: u32,
    cut: bool,
) -> Option<Layer> {
    let at = |f: i64| {
        let l = clip_layer(project, seq, f, c, fade, depth)?;
        let cut = cut && l.source != Source::Adjustment;
        Some(if cut { matted(project, seq, f, c, l, depth) } else { l })
    };
    let fx = c.layer.time.and_then(|t| {
        if t.kind != yarumi_timeline::TimeKind::Displace {
            return Some((t, None));
        }
        let by = seq.clip(t.by?).filter(|m| m.contains(frame) && m.enabled)?;
        let guide = clip_layer(project, seq, frame, by, 1.0, depth).filter(|l| l.source != Source::Adjustment)?;
        Some((
            t,
            Some(Layer {
                blend: BlendMode::Normal,
                ..guide
            }),
        ))
    });
    let adjusts = project
        .asset(c.asset)
        .is_some_and(|a| a.source == AssetSource::Adjustment {});
    if adjusts || (fx.is_none() && !c.layer.motion_blur) {
        return at(frame);
    }
    moments::over_time(seq, c, frame, fx, &at)
}

/// `fill`, the layer of clip `c`, cut out by the clip's track matte if it has one.
fn matted(project: &Project, seq: &Sequence, frame: i64, c: &yarumi_timeline::Clip, fill: Layer, depth: u32) -> Layer {
    let Some((m, mode)) = c.layer.matte.and_then(|m| Some((seq.clip(m.layer)?, m.mode))) else {
        return fill;
    };
    let matte = (m.contains(frame) && m.enabled).then(|| timed_layer(project, seq, frame, m, 1.0, depth, false));
    let normal = |l| Layer {
        blend: BlendMode::Normal,
        ..l
    };
    Layer {
        blend: fill.blend,
        depth: fill.depth,
        source: Source::Matted {
            fill: Box::new(normal(fill)),
            matte: matte.flatten().map(|l| Box::new(normal(l))),
            mode,
        },
        ..Layer::matte([0; 4])
    }
}

/// Placement and opacity of a clip on the canvas, with its anchor point and parent layers applied.
pub fn clip_xform(seq: &Sequence, c: &yarumi_timeline::Clip, frame: i64) -> Xform {
    let p = seq.placement(c, frame);
    Xform {
        x: p.x as f32 / seq.width.max(1) as f32,
        y: p.y as f32 / seq.height.max(1) as f32,
        scale: p.scale as f32,
        rotation: p.rotation as f32,
        opacity: (seq.param(c, Prop::Opacity, frame) as f32 / 100.0).clamp(0.0, 1.0),
    }
}

/// Time in its media that `c` shows at `frame`.
pub fn media_time(seq: &Sequence, c: &yarumi_timeline::Clip, frame: i64) -> Rational {
    // Speed, reverse and ramp all land in the media frame; millisecond-of-a-frame precision.
    let mf = (c.media_frame(frame) * 1000.0).round() as i64;
    seq.rate.frame_to_seconds(1) * Rational::new(mf, 1000).unwrap_or(Rational::integer(0))
}

/// Layer for one visible clip, `fade` scaling its opacity (dissolves); `None` when it draws nothing.
fn clip_layer(
    project: &Project,
    seq: &Sequence,
    frame: i64,
    c: &yarumi_timeline::Clip,
    fade: f64,
    depth: u32,
) -> Option<Layer> {
    let source = match project.asset(c.asset).map(|a| &a.source) {
        Some(AssetSource::ColorMatte { rgba }) => {
            Source::Matte(clip_grade(seq, c, frame).apply(c.fill.unwrap_or(*rgba)))
        }
        Some(AssetSource::Media { path, info }) if info.video.is_some() => {
            let mf = c.media_frame(frame);
            let fps = info.video.as_ref().and_then(|v| v.frame_rate).map(|r| r.to_f64());
            match fps
                .filter(|_| c.blend)
                .and_then(|fps| blend_pair(mf / seq.rate.to_f64(), fps))
            {
                Some((a, b, t)) => Source::MediaBlend {
                    path: path.clone(),
                    a,
                    b,
                    t,
                    flow: c.flow,
                },
                None => Source::Media {
                    path: path.clone(),
                    time: media_time(seq, c, frame),
                },
            }
        }
        Some(AssetSource::Media { .. }) => Source::Missing, // audio-only asset on a video track
        Some(AssetSource::Title {}) => Source::Text {
            text: c.text.clone(),
            style: c.style.clone(),
        },
        Some(AssetSource::Pattern {}) => {
            let p = |prop| seq.param(c, prop, frame) as f32;
            Source::Pattern(PatternLook {
                pattern: c.pattern,
                size: p(Prop::PatternSize) / 100.0,
                angle: p(Prop::PatternAngle),
                shift: p(Prop::PatternShift),
                soft: p(Prop::PatternSoft) / 100.0,
                bands: seq.sound_at(frame).bands,
            })
        }
        Some(AssetSource::Particles {}) => {
            // Another layer's picture halfway through it, so it does not change under the particles.
            let of = |wanted: bool, id: Option<yarumi_core::ClipId>| {
                let l = seq.clip(id.filter(|_| wanted)?)?;
                let source = project.asset(l.asset).map(|a| &a.source);
                if matches!(
                    source,
                    Some(AssetSource::Particles {} | AssetSource::Adjustment {}) | None
                ) {
                    return None;
                }
                clip_layer(project, seq, l.start + l.duration / 2, l, 1.0, depth).map(|l| Layer {
                    blend: BlendMode::Normal,
                    ..l
                })
            };
            let p = &c.particles;
            let camera = match c.layer.space {
                true => space::Camera::of(project, seq, frame),
                false => space::Camera::plain(seq),
            };
            let from = of(p.emitter == yarumi_timeline::Emitter::Layer, p.from);
            let sprite = of(p.look == yarumi_timeline::Look::Layer, p.sprite);
            Source::Particles(Swarm::new(seq, c, frame, camera, from, sprite).into())
        }
        Some(AssetSource::Adjustment {}) => Source::Adjustment,
        Some(AssetSource::Null {} | AssetSource::Camera {} | AssetSource::Light {}) => return None,
        Some(AssetSource::Sequence { id }) => match project.sequence(*id) {
            Some(inner) if depth < MAX_NEST_DEPTH => Source::Nested {
                layers: plan_at(
                    project,
                    &inner.with_settings(&c.settings),
                    inner.held_frame(c.play_frame(frame), c.source_in + c.duration),
                    depth + 1,
                    c.angle,
                ),
                width: inner.width,
                height: inner.height,
            },
            _ => Source::Missing,
        },
        None => Source::Missing,
    };
    dressed(project, seq, frame, c, fade, source)
}

fn clip_grade(seq: &Sequence, c: &yarumi_timeline::Clip, frame: i64) -> Grade {
    let p = |prop| seq.param(c, prop, frame) as f32 / 100.0;
    Grade {
        brightness: p(Prop::Brightness),
        contrast: p(Prop::Contrast),
        saturation: p(Prop::Saturation),
    }
}

/// The map from the canvas to a picture whose corners are at `corners`; `None` when they lie on a line.
pub fn pinned(corners: [[f32; 2]; 4]) -> Option<[f32; 9]> {
    use yarumi_track::{Model, Motion};
    let picture = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let pairs: [_; 4] = std::array::from_fn(|i| (corners[i], picture[i]));
    let m = Motion::fit(&pairs, Model::Planar)?.0;
    // Above zero on the picture's side of the horizon.
    let depth: f64 = corners
        .iter()
        .map(|p| m[6] * p[0] as f64 + m[7] * p[1] as f64 + m[8])
        .sum();
    Some(m.map(|v| (v / depth * 4.0) as f32))
}

/// `source` with the transform and effects of clip `c`; `None` when that draws nothing.
fn dressed(
    project: &Project,
    seq: &Sequence,
    frame: i64,
    c: &yarumi_timeline::Clip,
    fade: f64,
    source: Source,
) -> Option<Layer> {
    let p = |prop| seq.param(c, prop, frame) as f32;
    let mut xform = clip_xform(seq, c, frame);
    xform.opacity *= fade as f32;
    let adjustment = source == Source::Adjustment;
    // Both cover the whole canvas: only its mask limits where an adjustment applies, and particles are placed one by one.
    let swarm = matches!(source, Source::Particles(_));
    let xform = if adjustment || swarm {
        Xform {
            opacity: xform.opacity,
            ..Xform::IDENTITY
        }
    } else {
        xform
    };
    let pin = match seq.pin_at(c, frame).filter(|_| !adjustment) {
        Some(corners) => Some(pinned(corners)?),
        None => None,
    };
    let in_space = c.layer.space && pin.is_none() && !adjustment && !swarm;
    let placed = match in_space {
        true => Some(space::place(project, seq, c, frame)?),
        false => None,
    };
    let (pin, depth, lit) = match placed {
        Some(p) => (Some(p.pin), Some(p.depth), p.lit),
        None if swarm && c.layer.space => {
            let middle = space::Camera::of(project, seq, frame).project(seq.pose(c, frame).at());
            (pin, middle.map(|m| m.1 as f32), None)
        }
        None => (pin, None, None),
    };
    // Pinned, the picture fills the frame before it is bent.
    let xform = if pin.is_some() {
        Xform {
            opacity: xform.opacity,
            ..Xform::IDENTITY
        }
    } else {
        xform
    };
    let grade = if source.has_pixels() {
        clip_grade(seq, c, frame)
    } else {
        Grade::IDENTITY
    };
    let blur = (p(Prop::Blur) / seq.height.max(1) as f32).max(0.0);
    let blur = if source.has_pixels() { blur } else { 0.0 };
    let sharpen = if source.has_pixels() {
        (p(Prop::Sharpen) / 100.0).max(0.0)
    } else {
        0.0
    };
    let key = c.key.filter(|_| {
        matches!(
            source,
            Source::Media { .. } | Source::MediaBlend { .. } | Source::Nested { .. }
        )
    });
    let curves = Some(c.curves.clone()).filter(|cv| !cv.is_identity() && source.has_pixels());
    let wheels = Some(c.wheels).filter(|w| !w.is_identity() && source.has_pixels());
    let lut = c.lut.clone().filter(|_| source.has_pixels());
    let filters = if source.has_pixels() && !adjustment {
        let chains = c.effects.iter().filter(|e| e.shader.is_empty() && !e.off);
        chains.map(|e| e.chain(c.source_frame(frame))).collect()
    } else {
        Vec::new()
    };
    let time = (frame - c.start) as f64 / seq.rate.to_f64();
    let shaders = c.effects.iter().filter(|e| !e.shader.is_empty() && !e.off);
    let shaders = shaders.map(|e| shader::ShaderPass {
        name: e.name.clone(),
        code: e.shader.clone(),
        params: e.values(c.source_frame(frame)),
        time: time as f32,
    });
    let shaders = shaders.collect();
    let crop = seq.crop_at(c, frame).map(|c| crop_mask(c, xform.scale, seq.height));
    let crop = crop.map(|m| (MaskOp::Intersect, m));
    let mut masks = seq.masks_at(c, frame).into_iter().chain(crop);
    // Nothing is before the first one, so taking its inside away is the same as turning it inside out.
    let mask = masks.next().map(|(op, m)| yarumi_timeline::Mask {
        invert: m.invert != (op == MaskOp::Subtract),
        ..m
    });
    let bend = seq.bend_at(c, frame).filter(|_| !adjustment && !swarm);
    let layer = (xform.opacity > 0.0 && xform.scale > 0.0).then_some(Layer {
        source,
        xform,
        grade,
        blur,
        sharpen,
        lut,
        key,
        wheels,
        curves,
        wipe: None,
        pin,
        depth,
        lit,
        mask,
        more_masks: masks.collect(),
        filters,
        shaders,
        blend: if adjustment { BlendMode::Normal } else { c.blend_mode },
    })?;
    Some(match bend {
        Some(b) => bent(layer, &b),
        None => layer,
    })
}

/// `layer` with its picture, effects and masks included, bent by puppet pins.
fn bent(layer: Layer, bend: &yarumi_timeline::Bend) -> Layer {
    // shortcut: a corner-pinned layer or one in space is cut off at its frame; grow its pin map to change that.
    let mesh = Mesh::new(bend, layer.pin.is_some());
    let mut xform = layer.xform;
    xform.scale *= mesh.grown;
    Layer {
        xform,
        wipe: layer.wipe,
        pin: layer.pin,
        depth: layer.depth,
        lit: layer.lit.clone(),
        blend: layer.blend,
        source: Source::Puppet {
            mesh: std::sync::Arc::new(mesh),
            flat: Box::new(Layer {
                // Its picture is scaled afterwards, but the blur is meant for the result.
                blur: layer.blur / layer.xform.scale,
                xform: Xform::IDENTITY,
                wipe: None,
                pin: None,
                depth: None,
                lit: None,
                blend: BlendMode::Normal,
                ..layer
            }),
        },
        ..Layer::matte([0; 4])
    }
}

/// Supplies decoded frames for media layers.
pub trait FrameSource {
    fn frame(&mut self, path: &std::path::Path, time: Rational, w: u32, h: u32) -> Result<VideoFrame, String>;
}

/// Unsharp-mask radius as a fraction of the canvas height (4.5 px, sigma 1.5, at 1080p).
const SHARPEN_RADIUS: f32 = 4.5 / 1080.0;

const OFFLINE: [u8; 4] = [90, 16, 28, 255];

/// The two media frames around `secs` (frame k shows from k/fps) and the weight of the later one, or
/// `None` when `secs` sits on a frame (within 1/256 of one), where blending would change nothing.
fn blend_pair(secs: f64, fps: f64) -> Option<(Rational, Rational, f32)> {
    let p = secs * fps;
    let k = p.floor();
    let t = (p - k) as f32;
    // Mid-frame times, so timestamp rounding cannot pick a neighbour.
    let at = |k: f64| Rational::new(((k + 0.5) / fps * 1e6).round() as i64, 1_000_000).ok();
    (fps > 0.0 && (1.0 / 256.0..=255.0 / 256.0).contains(&t)).then(|| Some((at(k)?, at(k + 1.0)?, t)))?
}

/// Decode size for a layer: the canvas box, enlarged when the layer is scaled up (capped at 4×).
pub fn decode_box(xform: &Xform, w: u32, h: u32) -> (u32, u32) {
    let s = xform.scale.clamp(1.0, 4.0);
    ((w as f32 * s).round() as u32, (h as f32 * s).round() as u32)
}

/// Fitted (letterboxed) size of a `fw`×`fh` image in a `w`×`h` canvas.
pub fn fit(fw: u32, fh: u32, w: u32, h: u32) -> (f32, f32) {
    let s = (w as f32 / fw.max(1) as f32).min(h as f32 / fh.max(1) as f32);
    (fw as f32 * s, fh as f32 * s)
}

/// Canvas pixel of point (u, v) (0..1) of a layer whose fitted size is `base`, placed by `x` on a `w`×`h`
/// canvas: the same placement `draw` inverts.
pub fn layer_to_canvas(x: &Xform, base: (f32, f32), w: u32, h: u32, (u, v): (f32, f32)) -> (f32, f32) {
    let (lx, ly) = ((u - 0.5) * base.0 * x.scale, (v - 0.5) * base.1 * x.scale);
    let (sin, cos) = x.rotation.to_radians().sin_cos();
    (
        w as f32 / 2.0 + x.x * w as f32 + lx * cos - ly * sin,
        h as f32 / 2.0 + x.y * h as f32 + lx * sin + ly * cos,
    )
}

/// Inverse of `layer_to_canvas`: the layer point (u, v) under canvas pixel (px, py); `None` when the layer
/// is scaled to nothing.
pub fn canvas_to_layer(x: &Xform, base: (f32, f32), w: u32, h: u32, (px, py): (f32, f32)) -> Option<(f32, f32)> {
    let (bw, bh) = (base.0 * x.scale, base.1 * x.scale);
    if bw.abs() < 1e-3 || bh.abs() < 1e-3 {
        return None;
    }
    let (dx, dy) = (
        px - w as f32 / 2.0 - x.x * w as f32,
        py - h as f32 / 2.0 - x.y * h as f32,
    );
    let (sin, cos) = x.rotation.to_radians().sin_cos();
    Some(((dx * cos + dy * sin) / bw + 0.5, (-dx * sin + dy * cos) / bh + 0.5))
}

/// Renders `layers` into a `w`×`h` RGBA canvas over black. Errors (offline media, decode failures) are
/// drawn as an offline colour and returned so the caller can report them.
pub fn render(layers: &[Layer], source: &mut dyn FrameSource, w: u32, h: u32) -> (Vec<u8>, Vec<String>) {
    render_over(layers, source, w, h, [0, 0, 0, 255])
}

/// `render` without the black behind everything: straight colour, with alpha where the layers leave gaps.
pub fn render_clear(layers: &[Layer], source: &mut dyn FrameSource, w: u32, h: u32) -> (Vec<u8>, Vec<String>) {
    render_over(layers, source, w, h, [0; 4])
}

/// `render` over a canvas filled with `background` (transparent for nested sequences).
fn render_over(
    layers: &[Layer],
    source: &mut dyn FrameSource,
    w: u32,
    h: u32,
    background: [u8; 4],
) -> (Vec<u8>, Vec<String>) {
    let mut canvas = background.repeat((w * h) as usize);
    let mut errors = Vec::new();
    // Everything below the topmost full-canvas opaque matte is invisible; skip decoding it.
    let first = layers.iter().rposition(Layer::is_opaque_full).unwrap_or(0);
    for layer in &layers[first..] {
        let x = &layer.xform;
        let solid = |c: [u8; 4]| [c[0], c[1], c[2], (c[3] as f32 * x.opacity).round() as u8];
        errors.extend(
            layer
                .shaders
                .iter()
                .map(|s| format!("{} is left out: shader effects need a GPU", s.name)),
        );
        let mode = layer.blend;
        let plain = layer.wipe.is_none() && layer.pin.is_none() && layer.mask.is_none() && mode == BlendMode::Normal;
        let full = (w as f32, h as f32);
        match &layer.source {
            Source::Matte(c) if plain && x.is_placement_identity() => fill(&mut canvas, solid(*c)),
            Source::Missing if plain && x.is_placement_identity() => fill(&mut canvas, solid(OFFLINE)),
            Source::Matte(c) => draw(&mut canvas, w, h, layer, full, &Img::Solid(*c)),
            Source::Missing => draw(&mut canvas, w, h, layer, full, &Img::Solid(OFFLINE)),
            Source::Adjustment => {
                let below = VideoFrame {
                    width: w,
                    height: h,
                    rgba: canvas.clone(),
                    time: Rational::ZERO,
                };
                match effects(below, layer, w, h) {
                    Ok(f) => adjust(&mut canvas, w, h, &graded(f, &layer.grade), layer),
                    // Without its LUT an adjustment has nothing to show, so the picture stays as it is.
                    Err(e) => errors.push(e),
                }
            }
            Source::Media { .. }
            | Source::MediaBlend { .. }
            | Source::Text { .. }
            | Source::Pattern(_)
            | Source::Particles(_)
            | Source::Nested { .. }
            | Source::Matted { .. }
            | Source::Puppet { .. }
            | Source::Moments { .. } => match pixels(layer, source, w, h).map(|f| graded(f, &layer.grade)) {
                Ok(f) if plain && x.is_identity() && matches!(layer.source, Source::Media { .. }) => {
                    blit_fit(&mut canvas, w, h, &f)
                }
                Ok(f) => draw(&mut canvas, w, h, layer, fit(f.width, f.height, w, h), &Img::Frame(&f)),
                Err(e) => {
                    draw(&mut canvas, w, h, layer, full, &Img::Solid(OFFLINE));
                    errors.push(e);
                }
            },
        }
    }
    (canvas, errors)
}

/// The motion between two frames of a file. In slow motion the same two are asked for again and again, so the last few
/// are kept.
fn motion(
    path: &std::path::Path,
    times: [Rational; 2],
    a: &VideoFrame,
    b: &VideoFrame,
) -> Option<std::rc::Rc<yarumi_track::Flow>> {
    type Known = (PathBuf, [Rational; 2], (u32, u32), std::rc::Rc<yarumi_track::Flow>);
    thread_local!(static KNOWN: std::cell::RefCell<Vec<Known>> = const { std::cell::RefCell::new(Vec::new()) });
    let size = (a.width, a.height);
    KNOWN.with_borrow_mut(|known| {
        if let Some(k) = known.iter().find(|k| k.0 == path && k.1 == times && k.2 == size) {
            return Some(k.3.clone());
        }
        let flow = yarumi_track::Flow::new(&a.rgba, &b.rgba, size.0 as usize, size.1 as usize)?;
        let flow = std::rc::Rc::new(flow);
        if known.len() >= 8 {
            known.remove(0);
        }
        known.push((path.to_path_buf(), times, size, flow.clone()));
        Some(flow)
    })
}

/// Ungraded pixels of a media or text layer, decoded / rasterized at the size `decode_box` asks for.
fn pixels(layer: &Layer, source: &mut dyn FrameSource, w: u32, h: u32) -> Result<VideoFrame, String> {
    let f = decoded(layer, source, w, h)?;
    effects(f, layer, w, h)
}

/// Blur and sharpen radii in pixels of a `fw`×`fh` frame (the frame may be letterboxed in its decode box).
fn radii(size: (u32, u32), layer: &Layer, w: u32, h: u32) -> (f32, f32) {
    let one = canvas_height(size, layer, w, h);
    (layer.blur * one, SHARPEN_RADIUS * one)
}

/// The canvas height in pixels of a `fw`×`fh` frame.
fn canvas_height((fw, fh): (u32, u32), layer: &Layer, w: u32, h: u32) -> f32 {
    let (bw, bh) = decode_box(&layer.xform, w, h);
    let (_, fitted_h) = fit(fw, fh, bw, bh);
    bh as f32 * fh as f32 / fitted_h.max(1.0)
}

/// The size a nested sequence of `width`×`height` is drawn at.
fn nested_size(layer: &Layer, width: u32, height: u32, w: u32, h: u32) -> (u32, u32) {
    let (bw, bh) = decode_box(&layer.xform, w, h);
    let (fw, fh) = fit(width, height, bw, bh);
    ((fw.round() as u32).max(1), (fh.round() as u32).max(1))
}

/// The layer's pixels after decoding and filter plugins, before key, LUT, colour, blur and sharpen
/// (which the GPU compositor runs in WGSL).
fn decoded(layer: &Layer, source: &mut dyn FrameSource, w: u32, h: u32) -> Result<VideoFrame, String> {
    let (bw, bh) = decode_box(&layer.xform, w, h);
    let f = match &layer.source {
        Source::Media { path, time } => source.frame(path, *time, bw, bh)?,
        Source::MediaBlend { path, a, b, t, flow } => {
            let mut fa = source.frame(path, *a, bw, bh)?;
            let fb = source.frame(path, *b, bw, bh)?;
            let same = (fa.width, fa.height) == (fb.width, fb.height);
            let motion = (*flow && same).then(|| motion(path, [*a, *b], &fa, &fb)).flatten();
            if let Some(m) = motion {
                let (w, h) = (fa.width as usize, fa.height as usize);
                fa.rgba = m.between(&fa.rgba, &fb.rgba, w, h, *t);
            } else if same {
                let wb = (t * 256.0).round() as u16;
                for (x, y) in fa.rgba.iter_mut().zip(&fb.rgba) {
                    *x = ((*x as u16 * (256 - wb) + *y as u16 * wb + 128) >> 8) as u8;
                }
            }
            fa
        }
        Source::Text { text, style } => text::rasterize(text, style, bw, bh)?,
        Source::Pattern(look) => pattern::draw(look, bw, bh),
        Source::Particles(swarm) => particles::draw(&swarm.picture(source, bw, bh)?, bw, bh),
        Source::Nested { layers, width, height } => {
            let (nw, nh) = nested_size(layer, *width, *height, w, h);
            let (rgba, errors) = render_over(layers, source, nw, nh, [0; 4]);
            if !errors.is_empty() {
                return Err(errors.join("; "));
            }
            VideoFrame {
                width: nw,
                height: nh,
                rgba,
                time: Rational::ZERO,
            }
        }
        Source::Matted { fill, matte, mode } => {
            let (mut rgba, mut errors) = render_over(std::slice::from_ref(&**fill), source, bw, bh, [0; 4]);
            let cover = matte.as_ref().map(|m| {
                let (px, e) = render_over(std::slice::from_ref(&**m), source, bw, bh, [0; 4]);
                errors.extend(e);
                px
            });
            if !errors.is_empty() {
                return Err(errors.join("; "));
            }
            let cover = cover.unwrap_or_else(|| vec![0; rgba.len()]);
            for (px, m) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(cover.as_chunks::<4>().0) {
                px[3] = (px[3] as f32 * matte_coverage(*m, *mode)).round() as u8;
            }
            VideoFrame {
                width: bw,
                height: bh,
                rgba,
                time: Rational::ZERO,
            }
        }
        Source::Puppet { flat, mesh } => {
            let [small, large] = mesh.sizes(&layer.xform, w, h);
            let (rgba, errors) = render_over(std::slice::from_ref(&**flat), source, small.0, small.1, [0; 4]);
            if !errors.is_empty() {
                return Err(errors.join("; "));
            }
            let flat = VideoFrame {
                width: small.0,
                height: small.1,
                rgba,
                time: Rational::ZERO,
            };
            puppet::draw(&flat, mesh, large)
        }
        Source::Moments { pictures, how } => moments::draw(pictures, how, source, (bw, bh))?,
        _ => return Err("layer has no pixels".into()),
    };
    let mut f = f;
    for chain in &layer.filters {
        f = yarumi_media::apply_chain(&f, chain)?;
    }
    Ok(f)
}

/// How much of a layer a matte pixel lets through, 0..1.
fn matte_coverage(m: [u8; 4], mode: MatteMode) -> f32 {
    let a = m[3] as f32 / 255.0;
    let luma = (0.2126 * m[0] as f32 + 0.7152 * m[1] as f32 + 0.0722 * m[2] as f32) / 255.0 * a;
    match mode {
        MatteMode::Alpha => a,
        MatteMode::AlphaInverted => 1.0 - a,
        MatteMode::Luma => luma,
        MatteMode::LumaInverted => 1.0 - luma,
    }
}

/// Combined lift/gamma/gain wheels then curves, as one 8-bit table per channel (`None` when neither is set).
fn colour_tables(layer: &Layer) -> Option<[[u8; 256]; 3]> {
    if layer.wheels.is_none() && layer.curves.is_none() {
        return None;
    }
    let table = |c: usize, f: &dyn Fn(usize, f32) -> f32| -> [u8; 256] {
        std::array::from_fn(|v| (f(c, v as f32 / 255.0) * 255.0).round() as u8)
    };
    let id: [[u8; 256]; 3] = std::array::from_fn(|_| std::array::from_fn(|v| v as u8));
    let w = layer
        .wheels
        .as_ref()
        .map_or(id, |w| std::array::from_fn(|c| table(c, &|c, v| w.map(c, v))));
    let cv = layer
        .curves
        .as_ref()
        .map_or(id, |cv| std::array::from_fn(|c| table(c, &|c, v| cv.map(c, v))));
    Some(std::array::from_fn(|c| {
        std::array::from_fn(|v| cv[c][w[c][v] as usize])
    }))
}

/// Key, LUT, wheels, curves, blur and sharpen on the CPU (the reference for the WGSL versions).
fn effects(mut f: VideoFrame, layer: &Layer, w: u32, h: u32) -> Result<VideoFrame, String> {
    if let Some(k) = &layer.key {
        key::apply(&mut f, k);
        let px = canvas_height((f.width, f.height), layer, w, h) / 1080.0;
        key::edges(&mut f, k, px);
        if k.show_matte {
            return Ok(f);
        }
    }
    if let Some(path) = &layer.lut {
        let lut = lut::load(path)?;
        for px in f.rgba.as_chunks_mut::<4>().0 {
            let [r, g, b] = lut.apply([px[0], px[1], px[2]]);
            px[..3].copy_from_slice(&[r, g, b]);
        }
    }
    if let Some(tables) = colour_tables(layer) {
        for px in f.rgba.as_chunks_mut::<4>().0 {
            for c in 0..3 {
                px[c] = tables[c][px[c] as usize];
            }
        }
    }
    // Radii are relative to the canvas; convert them to the frame's own pixels.
    let (blur_px, sharpen_px) = radii((f.width, f.height), layer, w, h);
    if layer.blur > 0.0 {
        f = blur::gaussian(f, blur_px);
    }
    if layer.sharpen > 0.0 {
        f = blur::unsharp(f, sharpen_px, layer.sharpen);
    }
    Ok(f)
}

fn graded(mut f: VideoFrame, g: &Grade) -> VideoFrame {
    if !g.is_identity() {
        for px in f.rgba.as_chunks_mut::<4>().0 {
            *px = g.apply(*px);
        }
    }
    f
}

enum Img<'a> {
    Solid([u8; 4]),
    Frame(&'a VideoFrame),
}

/// General transformed draw: inverse-maps each covered canvas pixel centre into the layer's fitted
/// rectangle (`base`, canvas pixels) and samples it bilinearly. The WGSL compositor uses the same maths.
fn draw(canvas: &mut [u8], w: u32, h: u32, layer: &Layer, base: (f32, f32), img: &Img) {
    let (x, pin, wipe, mode) = (&layer.xform, layer.pin.as_ref(), layer.wipe.as_ref(), layer.blend);
    let axis = wipe.map(|wp| wp.params(w, h));
    let (bw, bh) = (base.0 * x.scale, base.1 * x.scale);
    if bw < 1e-3 || bh < 1e-3 {
        return;
    }
    let (cx, cy) = (w as f32 / 2.0 + x.x * w as f32, h as f32 / 2.0 + x.y * h as f32);
    let (sin, cos) = x.rotation.to_radians().sin_cos();
    // Bounding box of the rotated rectangle.
    let ex = (bw / 2.0 * cos).abs() + (bh / 2.0 * sin).abs();
    let ey = (bw / 2.0 * sin).abs() + (bh / 2.0 * cos).abs();
    let x0 = ((cx - ex).floor().max(0.0)) as u32;
    let x1 = ((cx + ex).ceil().min(w as f32)) as u32;
    let y0 = ((cy - ey).floor().max(0.0)) as u32;
    let y1 = ((cy + ey).ceil().min(h as f32)) as u32;
    // shortcut: a pinned layer looks at every pixel of the canvas; bound it if CPU previews of pins are slow.
    let (x0, y0, x1, y1) = if pin.is_some() { (0, 0, w, h) } else { (x0, y0, x1, y1) };
    for py in y0..y1 {
        for px in x0..x1 {
            let (dx, dy) = (px as f32 + 0.5 - cx, py as f32 + 0.5 - cy);
            // Rotate back (clockwise rotation on screen with y pointing down).
            let lx = dx * cos + dy * sin;
            let ly = -dx * sin + dy * cos;
            let (u, v) = match pin {
                None => (lx / bw + 0.5, ly / bh + 0.5),
                Some(m) => {
                    let (x, y) = ((px as f32 + 0.5) / w as f32, (py as f32 + 0.5) / h as f32);
                    let row = |i: usize| m[i] * x + m[i + 1] * y + m[i + 2];
                    // Not above zero: behind the viewer.
                    let s = row(6);
                    if s <= 0.0 {
                        continue;
                    }
                    (row(0) / s, row(3) / s)
                }
            };
            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                continue;
            }
            let c = match img {
                Img::Solid(c) => *c,
                Img::Frame(f) => bilinear(f, u, v),
            };
            let cov = wipe
                .zip(axis)
                .map_or(1.0, |(wp, ax)| wp.coverage(ax, px as f32 + 0.5, py as f32 + 0.5));
            let cov = cov * masks_coverage(layer, u, v, (bw, bh));
            let light = layer.lit.as_ref().map_or([1.0; 3], |l| l.at(u, v));
            let rgb = |i: usize| (c[i] as f32 * light[i]).round().min(255.0) as u8;
            let a = (c[3] as f32 * x.opacity * cov).round() as u8;
            let d = ((py * w + px) * 4) as usize;
            blend_over(&mut canvas[d..d + 4], [rgb(0), rgb(1), rgb(2), a], mode);
        }
    }
}

/// Moves the canvas towards `fx`, the same picture with an adjustment layer's effects, by the layer's opacity,
/// wipe and mask. Mixes with alpha, so transparent parts of a nested sequence stay transparent.
fn adjust(canvas: &mut [u8], w: u32, h: u32, fx: &VideoFrame, layer: &Layer) {
    let wipe = layer.wipe.as_ref();
    let size = (w as f32, h as f32);
    let axis = wipe.map(|wp| wp.params(w, h));
    let px = canvas.as_chunks_mut::<4>().0.iter_mut().zip(fx.rgba.as_chunks::<4>().0);
    for (i, (d, s)) in px.enumerate() {
        let (x, y) = ((i as u32 % w) as f32 + 0.5, (i as u32 / w) as f32 + 0.5);
        let cov = wipe.zip(axis).map_or(1.0, |(wp, ax)| wp.coverage(ax, x, y));
        let t = layer.xform.opacity * cov * masks_coverage(layer, x / size.0, y / size.1, size);
        let (da, sa) = (d[3] as f32 * (1.0 - t), s[3] as f32 * t);
        let a = da + sa;
        if a > 0.0 {
            for c in 0..3 {
                d[c] = ((d[c] as f32 * da + s[c] as f32 * sa) / a).round() as u8;
            }
        }
        d[3] = a.round() as u8;
    }
}

/// Bilinear sample at normalized (u, v) with clamp-to-edge, texel centres at (i + 0.5) / size.
fn bilinear(f: &VideoFrame, u: f32, v: f32) -> [u8; 4] {
    let (fx, fy) = (u * f.width as f32 - 0.5, v * f.height as f32 - 0.5);
    let (x0, y0) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - x0, fy - y0);
    let at = |x: f32, y: f32| {
        let x = (x.max(0.0) as u32).min(f.width - 1);
        let y = (y.max(0.0) as u32).min(f.height - 1);
        let i = ((y * f.width + x) * 4) as usize;
        [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2], f.rgba[i + 3]]
    };
    let (a, b, c, d) = (at(x0, y0), at(x0 + 1.0, y0), at(x0, y0 + 1.0), at(x0 + 1.0, y0 + 1.0));
    let mut out = [0u8; 4];
    for i in 0..4 {
        let top = a[i] as f32 + (b[i] as f32 - a[i] as f32) * tx;
        let bot = c[i] as f32 + (d[i] as f32 - c[i] as f32) * tx;
        out[i] = (top + (bot - top) * ty).round() as u8;
    }
    out
}

/// GPU compositor when available, otherwise the CPU reference, with the reason kept for display.
pub enum Compositor {
    Gpu(Box<GpuCompositor>),
    Cpu { reason: String },
}

impl Compositor {
    pub fn new() -> Self {
        match GpuCompositor::new() {
            Ok(g) => Compositor::Gpu(Box::new(g)),
            Err(reason) => {
                tracing::warn!("GPU compositor unavailable, using CPU: {reason}");
                Compositor::Cpu { reason }
            }
        }
    }

    pub fn cpu(reason: impl Into<String>) -> Self {
        Compositor::Cpu { reason: reason.into() }
    }

    pub fn is_gpu(&self) -> bool {
        matches!(self, Compositor::Gpu(_))
    }

    /// e.g. "GPU (AMD Radeon RX 6650 XT (Vulkan))" or "CPU (no GPU adapter: …)".
    pub fn describe(&self) -> String {
        match self {
            Compositor::Gpu(g) => format!("GPU ({})", g.adapter),
            Compositor::Cpu { reason } => format!("CPU ({reason})"),
        }
    }

    /// Renders with the GPU; a GPU failure switches to the CPU for good and is logged.
    pub fn render(&mut self, layers: &[Layer], source: &mut dyn FrameSource, w: u32, h: u32) -> (Vec<u8>, Vec<String>) {
        self.render_on(layers, source, w, h, false)
    }

    /// Like [`Compositor::render`], keeping what is transparent (see [`render_clear`]).
    pub fn render_clear(
        &mut self,
        layers: &[Layer],
        source: &mut dyn FrameSource,
        w: u32,
        h: u32,
    ) -> (Vec<u8>, Vec<String>) {
        self.render_on(layers, source, w, h, true)
    }

    fn render_on(
        &mut self,
        layers: &[Layer],
        source: &mut dyn FrameSource,
        w: u32,
        h: u32,
        clear: bool,
    ) -> (Vec<u8>, Vec<String>) {
        if let Compositor::Gpu(g) = self {
            match g.render(layers, source, w, h, clear) {
                Ok(r) => return r,
                Err(e) => {
                    tracing::error!("GPU compositor failed, switching to CPU: {e}");
                    *self = Compositor::Cpu {
                        reason: format!("GPU failed: {e}"),
                    };
                }
            }
        }
        if clear {
            render_clear(layers, source, w, h)
        } else {
            render(layers, source, w, h)
        }
    }
}

impl Default for Compositor {
    fn default() -> Self {
        Self::new()
    }
}

/// Plans and renders one sequence frame.
pub fn render_frame(
    project: &Project,
    seq: &Sequence,
    frame: i64,
    source: &mut dyn FrameSource,
    w: u32,
    h: u32,
) -> (Vec<u8>, Vec<String>) {
    render(&plan(project, seq, frame), source, w, h)
}

/// Straight-alpha "over". An opaque destination (the main canvas) stays opaque.
fn over(dst: &mut [u8], src: [u8; 4]) {
    let a = src[3] as u32;
    if a == 255 {
        dst.copy_from_slice(&src);
    } else if a > 0 && dst[3] == 255 {
        for i in 0..3 {
            dst[i] = ((src[i] as u32 * a + dst[i] as u32 * (255 - a) + 127) / 255) as u8;
        }
    } else if a > 0 {
        // Transparent destination (inside a nested sequence).
        let da = dst[3] as u32 * (255 - a) / 255;
        let oa = a + da;
        for i in 0..3 {
            dst[i] = ((src[i] as u32 * a + dst[i] as u32 * da + oa / 2) / oa) as u8;
        }
        dst[3] = oa as u8;
    }
}

/// `over` with a blend mode, in 0..1 with straight alpha. Where the destination is transparent (inside a
/// nested sequence) there is nothing to blend with and the source shows as it is.
fn blend_over(dst: &mut [u8], src: [u8; 4], mode: BlendMode) {
    if mode == BlendMode::Normal {
        return over(dst, src);
    }
    let (a, da) = (src[3] as f32 / 255.0, dst[3] as f32 / 255.0);
    let oa = a + da * (1.0 - a);
    if a <= 0.0 {
        return;
    }
    let part = |c: &[u8]| [0, 1, 2].map(|i| c[i] as f32 / 255.0);
    let both = blend::mix(mode, part(&src), part(dst));
    for i in 0..3 {
        let (s, d) = (src[i] as f32 / 255.0, dst[i] as f32 / 255.0);
        let mixed = |b: f32| a * (1.0 - da) * s + (1.0 - a) * da * d + a * da * b;
        let o = match mode {
            BlendMode::Normal => mixed(s),
            BlendMode::Multiply => mixed(s * d),
            BlendMode::Screen => mixed(s + d - s * d),
            BlendMode::Add => (s * a + d * da).min(oa),
            _ => mixed(both[i]),
        };
        dst[i] = (o / oa * 255.0).round() as u8;
    }
    dst[3] = (oa * 255.0).round() as u8;
}

fn fill(canvas: &mut [u8], c: [u8; 4]) {
    for px in canvas.as_chunks_mut::<4>().0 {
        over(px, c);
    }
}

/// Draws `f` centred and scaled to fit (nearest neighbour when sizes differ).
fn blit_fit(canvas: &mut [u8], w: u32, h: u32, f: &VideoFrame) {
    let scale = (w as f64 / f.width as f64).min(h as f64 / f.height as f64);
    let (dw, dh) = (
        ((f.width as f64 * scale).round() as u32).min(w),
        ((f.height as f64 * scale).round() as u32).min(h),
    );
    let (ox, oy) = ((w - dw) / 2, (h - dh) / 2);
    for y in 0..dh {
        let sy = (y as u64 * f.height as u64 / dh.max(1) as u64) as u32;
        for x in 0..dw {
            let sx = (x as u64 * f.width as u64 / dw.max(1) as u64) as u32;
            let s = ((sy * f.width + sx) * 4) as usize;
            let d = (((oy + y) * w + ox + x) * 4) as usize;
            over(
                &mut canvas[d..d + 4],
                [f.rgba[s], f.rgba[s + 1], f.rgba[s + 2], f.rgba[s + 3]],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_core::AssetId;
    use yarumi_project::Asset;
    use yarumi_timeline::{Clip, EditCommand, Editor, PlaceMode};

    #[test]
    fn a_pinned_picture_reaches_its_corners() {
        // Four quarters: red, green, blue, white.
        struct Quarters;
        impl FrameSource for Quarters {
            fn frame(&mut self, _: &std::path::Path, time: Rational, w: u32, h: u32) -> Result<VideoFrame, String> {
                let c = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255; 4]];
                let at = |x, y| c[(y >= h / 2) as usize * 2 + (x >= w / 2) as usize];
                let rgba = (0..h).flat_map(|y| (0..w).flat_map(move |x| at(x, y))).collect();
                Ok(VideoFrame {
                    width: w,
                    height: h,
                    rgba,
                    time,
                })
            }
        }
        let corners = [[0.2, 0.1], [0.9, 0.3], [0.8, 0.9], [0.1, 0.7]];
        let layer = Layer {
            pin: pinned(corners),
            ..Layer::media("q", Rational::ZERO)
        };
        let (px, errors) = render(&[layer], &mut Quarters, 100, 100);
        assert!(errors.is_empty());
        let at = |x: f32, y: f32| px[((y * 100.0) as usize * 100 + (x * 100.0) as usize) * 4..][..3].to_vec();
        // A little inside each corner, seen from the middle.
        let near = |c: [f32; 2]| at(c[0] + (0.5 - c[0]) * 0.15, c[1] + (0.5 - c[1]) * 0.15);
        assert_eq!(near(corners[0]), [255, 0, 0]);
        assert_eq!(near(corners[1]), [0, 255, 0]);
        assert_eq!(near(corners[2]), [255, 255, 255]);
        assert_eq!(near(corners[3]), [0, 0, 255]);
        assert_eq!(at(0.05, 0.05), [0, 0, 0], "nothing outside");
        assert_eq!(pinned([[0.0, 0.0], [0.5, 0.5], [1.0, 1.0], [0.2, 0.2]]), None);
    }

    #[test]
    fn layer_canvas_mapping_round_trips_and_rotates_clockwise() {
        let x = Xform {
            x: 0.1,
            y: -0.05,
            scale: 0.5,
            rotation: 90.0,
            opacity: 1.0,
        };
        let base = fit(4, 3, 200, 100);
        for uv in [(0.0, 0.0), (0.3, 0.8), (1.0, 0.5)] {
            let p = layer_to_canvas(&x, base, 200, 100, uv);
            let back = canvas_to_layer(&x, base, 200, 100, p).unwrap();
            assert!(
                (back.0 - uv.0).abs() < 1e-4 && (back.1 - uv.1).abs() < 1e-4,
                "{uv:?} -> {back:?}"
            );
        }
        // The layer's right edge midpoint ends up straight below its centre after a clockwise quarter turn.
        let (cx, cy) = layer_to_canvas(&x, base, 200, 100, (0.5, 0.5));
        let (rx, ry) = layer_to_canvas(&x, base, 200, 100, (1.0, 0.5));
        assert!((cx - 120.0).abs() < 1e-3 && (cy - 45.0).abs() < 1e-3);
        assert!((rx - cx).abs() < 1e-3 && (ry - cy - base.0 * 0.25).abs() < 1e-3);
        assert!(canvas_to_layer(&Xform { scale: 0.0, ..x }, base, 200, 100, (0.0, 0.0)).is_none());
    }

    struct Solid(u8);
    impl FrameSource for Solid {
        fn frame(&mut self, _: &std::path::Path, time: Rational, _: u32, _: u32) -> Result<VideoFrame, String> {
            // 2x1 frame so letterboxing is visible on a 4x4 canvas.
            Ok(VideoFrame {
                width: 2,
                height: 1,
                rgba: vec![self.0, 0, 0, 255, self.0, 0, 0, 255],
                time,
            })
        }
    }
    /// A composition with these mattes as layers (bottom to top), as `(colour, scale %)`.
    fn comp(layers: &[([u8; 4], f64)]) -> (Project, Editor, Vec<yarumi_core::ClipId>) {
        let mut p = Project::new("t");
        let mut s = Sequence::composition("C", yarumi_core::FrameRate::fps(30), 4, 4, 10);
        let mut ids = Vec::new();
        for (rgba, scale) in layers {
            let id = AssetId::new();
            p.assets.push(Asset {
                id,
                name: "m".into(),
                source: AssetSource::ColorMatte { rgba: *rgba },
            });
            let mut c = Clip::new(id, "m", 0, 10, None);
            c.params.scale.value = *scale;
            ids.push(c.id);
            let t = s.push_track(TrackKind::Video);
            let t = s.track_index(t).unwrap();
            s.tracks[t].clips.push(c);
        }
        p.sequences = vec![s.clone()];
        (p, Editor::new(s), ids)
    }

    #[test]
    fn time_effects_put_moments_together() {
        use yarumi_timeline::{EchoLook, Interp, Key, Shutter, TimeFx, TimeKind};
        // A white square a quarter as wide as the 16×16 frame, moving one pixel per frame to the right.
        let (p, mut ed, ids) = comp(&[([255; 4], 25.0), ([128, 128, 128, 255], 100.0)]);
        let mut s = ed.sequence().clone();
        (s.width, s.height) = (16, 16);
        s.tracks[1].hidden = true;
        let key = |frame, value, interp| Key { frame, value, interp };
        s.tracks[0].clips[0].params.pos_x.keys = vec![key(0, -4.0, Interp::Linear), key(8, 4.0, Interp::Linear)];
        ed = Editor::new(s);
        let row = |ed: &Editor, frame| -> Vec<u8> {
            let (c, errors) = render(&plan(&p, ed.sequence(), frame), &mut Failing, 16, 16);
            assert!(errors.is_empty(), "{errors:?}");
            (0..16).map(|x| px(&c, 16, x, 8)[0]).collect()
        };
        let lit = |r: &[u8]| (0..16).filter(|x| r[*x] > 0).collect::<Vec<_>>();
        assert_eq!(lit(&row(&ed, 4)), [6, 7, 8, 9]);
        assert_eq!(plan(&p, ed.sequence(), 4).len(), 1);
        let comp = ed.sequence().comp.unwrap();
        let shutter = |ed: &mut Editor, angle, offset| {
            let shutter = Shutter {
                angle,
                offset,
                samples: 32,
            };
            let comp = yarumi_timeline::Composition { shutter, ..comp };
            ed.execute(EditCommand::SetComposition { comp }).unwrap();
        };
        // Open for two whole frames from now: the edges ramp over two pixels, and no light is lost.
        shutter(&mut ed, 720, 0);
        let clips = vec![ids[0]];
        ed.execute(EditCommand::SetMotionBlur { clips, on: true }).unwrap();
        let r = row(&ed, 4);
        assert_eq!(lit(&r), [6, 7, 8, 9, 10, 11]);
        assert_eq!((r[8], r[9]), (255, 255));
        assert!(r[6] < r[7] && r[7] < 255 && r[10] > r[11], "{r:?}");
        let sum: i32 = r.iter().map(|v| *v as i32).sum();
        assert!((sum - 4 * 255).abs() < 6, "{sum}");
        // Standing still, it is drawn once and exactly.
        shutter(&mut ed, 180, 0);
        assert_eq!(lit(&row(&ed, 9)), [10, 11, 12, 13]);
        assert!(!matches!(plan(&p, ed.sequence(), 9)[0].source, Source::Moments { .. }));
        // Before a held key it does not smear towards the next place.
        let mut s = ed.sequence().clone();
        s.tracks[0].clips[0].params.pos_x.keys[0].interp = Interp::Hold;
        assert_eq!(lit(&row(&Editor::new(s), 7)), [2, 3, 4, 5]);
        let clips = vec![ids[0]];
        ed.execute(EditCommand::SetMotionBlur { clips, on: false }).unwrap();

        let set = |ed: &mut Editor, fx| {
            ed.execute(EditCommand::SetTimeFx {
                clip: ids[0],
                time: Some(fx),
            })
            .unwrap();
        };
        // Two echoes, four frames apart, each half as strong; before the clip there is nothing.
        let echo = TimeFx {
            count: 2,
            step: 4,
            amount: 50,
            ..TimeFx::new(TimeKind::Echo)
        };
        set(&mut ed, echo);
        let r = row(&ed, 8);
        assert_eq!((r[2], r[6], r[10], r[1], r[14]), (64, 128, 255, 0, 0));
        let r = row(&ed, 0);
        assert_eq!((lit(&r), r[2]), (vec![2, 3, 4, 5], 255));
        set(
            &mut ed,
            TimeFx {
                look: EchoLook::Add,
                step: 1,
                ..echo
            },
        );
        let r = row(&ed, 4);
        // Where two overlap they cover five eighths, and light cannot be more than what is covered.
        assert_eq!((r[4], r[5], r[6]), (64, 160, 255));
        // The mean of three frames.
        set(
            &mut ed,
            TimeFx {
                count: 1,
                ..TimeFx::new(TimeKind::Average)
            },
        );
        let r = row(&ed, 4);
        assert_eq!((r[4], r[5], r[6], r[7], r[10], r[11]), (0, 85, 170, 255, 85, 0));
        // Unlike pictures are left out: the edges stay where they are.
        set(
            &mut ed,
            TimeFx {
                amount: 0,
                ..TimeFx::new(TimeKind::Denoise)
            },
        );
        let r = row(&ed, 4);
        assert_eq!((lit(&r), r[6], r[9]), (vec![6, 7, 8, 9], 255, 255));
        // Mid grey: halfway through four frames, between the second and the third.
        let by = Some(ids[1]);
        set(
            &mut ed,
            TimeFx {
                count: 5,
                step: 1,
                by,
                ..TimeFx::new(TimeKind::Displace)
            },
        );
        let r = row(&ed, 8);
        assert!(r[8] > 250 && r[7] < 5 + 128 && lit(&r)[0] >= 7, "{r:?}");
        let mut few = plan(&p, ed.sequence(), 8);
        crate::fewer_samples(&mut few, 2);
        assert_eq!(few, plan(&p, ed.sequence(), 8), "only blur gets coarser");
        // Without its layer it does nothing.
        set(&mut ed, TimeFx::new(TimeKind::Displace));
        assert_eq!(lit(&row(&ed, 4)), [6, 7, 8, 9]);
    }

    #[test]
    fn mattes_cut_layers_out_by_alpha_or_luma() {
        // A half-size grey matte (luma 100/255) over a full red layer on a 4×4 canvas: the middle 2×2 is covered.
        let (p, mut ed, ids) = comp(&[([200, 0, 0, 255], 100.0), ([100, 100, 100, 255], 50.0)]);
        for (mode, inside, outside) in [
            (MatteMode::Alpha, 200, 0),
            (MatteMode::AlphaInverted, 0, 200),
            (MatteMode::Luma, 78, 0),
            (MatteMode::LumaInverted, 122, 200),
        ] {
            let matte = Some(yarumi_timeline::Matte { layer: ids[1], mode });
            ed.execute(EditCommand::SetMatte { clip: ids[0], matte }).unwrap();
            let layers = plan(&p, ed.sequence(), 0);
            assert_eq!(layers.len(), 1, "the matte layer itself is not drawn");
            let (c, errors) = render(&layers, &mut Failing, 4, 4);
            assert!(errors.is_empty(), "{errors:?}");
            assert_eq!(px(&c, 4, 1, 1), [inside, 0, 0, 255], "{mode:?}");
            assert_eq!(px(&c, 4, 0, 0), [outside, 0, 0, 255], "{mode:?}");
        }
    }

    #[test]
    fn clips_of_one_template_differ_and_stretch_around_its_hold() {
        use yarumi_timeline::{Control, Field, Param, Setting};
        // A solid that is black at the start, red in the middle (frame 5 on) and black again at the last frame.
        let (mut p, mut ed, _) = comp(&[([200, 0, 0, 255], 100.0)]);
        let layer = ed.sequence().tracks[0].clips[0].id;
        let mut opacity = Param::constant(0.0);
        for (f, v) in [(0, 0.0), (5, 100.0), (8, 100.0), (9, 0.0)] {
            opacity.set_animated(f, true);
            opacity.set(f, v);
        }
        let mut params = ed.sequence().tracks[0].clips[0].params.clone();
        params.opacity = opacity;
        ed.execute(EditCommand::SetParams {
            clip: layer,
            params: Box::new(params),
        })
        .unwrap();
        let set = yarumi_timeline::Composition {
            background: [0, 0, 0, 255],
            duration: 10,
            hold: Some(6),
            shutter: Default::default(),
        };
        ed.execute(EditCommand::SetComposition { comp: set }).unwrap();
        let colour = Control::new("Colour", layer, Field::Fill);
        ed.execute(EditCommand::SetControls {
            controls: vec![colour.clone()],
        })
        .unwrap();
        let inner = ed.sequence().clone();
        let asset = yarumi_project::Asset {
            id: yarumi_core::AssetId::new(),
            name: "T".into(),
            source: AssetSource::Sequence { id: inner.id },
        };
        let mut outer = Sequence::new("O", inner.rate, inner.width, inner.height);
        let mut long = yarumi_timeline::Clip::new(asset.id, "a", 0, 40, None);
        long.settings.insert(colour.id, Setting::Colour([0, 200, 0, 255]));
        let short = yarumi_timeline::Clip::new(asset.id, "b", 40, 8, None);
        outer.tracks[0].clips = vec![long, short];
        p.assets.push(asset);
        p.sequences = vec![outer.clone(), inner];
        let at = |f| px(&render(&plan(&p, &outer, f), &mut Failing, 4, 4).0, 4, 1, 1);
        let black = [0, 0, 0, 255];
        assert_eq!(
            [at(0), at(6), at(30), at(38), at(39)],
            [black, [0, 200, 0, 255], [0, 200, 0, 255], [0, 200, 0, 255], black]
        );
        assert_eq!(
            [at(40), at(45), at(46), at(47)],
            [black, [200, 0, 0, 255], [200, 0, 0, 255], black]
        );
    }

    #[test]
    fn compositions_draw_background_solo_layers_and_end_on_time() {
        let (p, mut ed, _) = comp(&[([200, 0, 0, 255], 50.0), ([0, 200, 0, 255], 50.0)]);
        let set = yarumi_timeline::Composition {
            background: [0, 0, 90, 255],
            duration: 5,
            hold: None,
            shutter: Default::default(),
        };
        ed.execute(EditCommand::SetComposition { comp: set }).unwrap();
        let shot = |ed: &Editor, f| render(&plan(&p, ed.sequence(), f), &mut Failing, 4, 4).0;
        let c = shot(&ed, 0);
        assert_eq!((px(&c, 4, 0, 0), px(&c, 4, 1, 1)), ([0, 0, 90, 255], [0, 200, 0, 255]));
        let solo = EditCommand::SetTrackFlags {
            track: ed.sequence().tracks[0].id,
            locked: None,
            hidden: None,
            muted: None,
            solo: Some(true),
            targeted: None,
        };
        ed.execute(solo).unwrap();
        assert_eq!(px(&shot(&ed, 4), 4, 1, 1), [200, 0, 0, 255]);
        assert!(
            plan(&p, ed.sequence(), 5).is_empty(),
            "nothing after the composition's end"
        );
    }

    #[test]
    fn node_graphs_draw_through_the_layer_list() {
        let (red, green) = ([200, 0, 0, 255], [0, 200, 0, 255]);
        let (mut p, mut ed, _) = comp(&[(red, 100.0), (green, 50.0), ([0; 4], 50.0)]);
        // The third layer is a null at half size.
        p.assets[2].source = AssetSource::Null {};
        let last = ed.sequence().tracks[2].id;
        let mut g = NodeGraph::from_layers(ed.sequence(), |t| t.id == last);
        let shot = |ed: &mut Editor, g: &NodeGraph| {
            ed.execute(EditCommand::SetGraph { graph: Some(g.clone()) }).unwrap();
            let (c, errors) = render(&plan(&p, ed.sequence(), 0), &mut Failing, 4, 4);
            assert!(errors.is_empty(), "{errors:?}");
            (px(&c, 4, 0, 0), px(&c, 4, 1, 1))
        };
        let black = [0, 0, 0, 255];
        let (one, two, null, out) = (1, 2, 3, 4);
        // The null starts unconnected, so the graph draws the layer stack.
        let stack = shot(&mut ed, &g);
        assert_eq!(stack, (red, green));
        g.on = false;
        assert_eq!(shot(&mut ed, &g), stack);
        g.on = true;
        // The null scales everything given to it.
        g.link(Some(one), null, 0).unwrap();
        g.link(Some(null), out, 0).unwrap();
        assert_eq!(shot(&mut ed, &g), (black, red));
        // Added together, and one cut out by the other.
        g.link(None, two, 0).unwrap();
        let add = g.add(NodeKind::Merge(BlendMode::Add), [0.0; 2]);
        g.link(Some(one), add, 0).unwrap();
        g.link(Some(two), add, 1).unwrap();
        g.link(Some(add), out, 0).unwrap();
        assert_eq!(shot(&mut ed, &g), (red, [200, 200, 0, 255]));
        let cut = g.add(NodeKind::Matte(MatteMode::Alpha), [0.0; 2]);
        g.link(Some(one), cut, 0).unwrap();
        g.link(Some(two), cut, 1).unwrap();
        g.link(Some(cut), out, 0).unwrap();
        assert_eq!(shot(&mut ed, &g), (black, red));
        // Nothing connected, nothing drawn.
        g.link(None, out, 0).unwrap();
        assert_eq!(shot(&mut ed, &g), (black, black));
    }

    #[test]
    fn layers_follow_their_parent_on_the_canvas() {
        // The parent (scaled to a quarter, top) moves one canvas pixel right; its half-size child goes along.
        let (p, mut ed, ids) = comp(&[([200, 0, 0, 255], 50.0), ([0, 0, 0, 0], 25.0)]);
        let parent = EditCommand::SetParent {
            clip: ids[0],
            parent: Some(ids[1]),
            frame: 0,
        };
        ed.execute(parent).unwrap();
        let shot = |ed: &Editor| render(&plan(&p, ed.sequence(), 0), &mut Failing, 4, 4).0;
        let c = shot(&ed);
        assert_eq!((px(&c, 4, 1, 1), px(&c, 4, 3, 1)), ([200, 0, 0, 255], [0, 0, 0, 255]));
        let right = EditCommand::SetParam {
            clip: ids[1],
            prop: Prop::PosX,
            frame: 0,
            value: 1.0,
        };
        ed.execute(right).unwrap();
        let c = shot(&ed);
        assert_eq!((px(&c, 4, 1, 1), px(&c, 4, 3, 1)), ([0, 0, 0, 255], [200, 0, 0, 255]));
    }

    #[test]
    fn layers_in_space_are_seen_through_the_camera_and_lit() {
        let (mut p, mut ed, ids) = comp(&[
            ([200, 0, 0, 255], 100.0),
            ([0, 200, 0, 255], 100.0),
            ([0, 0, 0, 255], 100.0),
            ([255, 255, 255, 255], 100.0),
        ]);
        (p.assets[2].source, p.assets[3].source) = (AssetSource::Camera {}, AssetSource::Light {});
        let shot = |p: &Project, ed: &Editor| {
            let (c, errors) = render(&plan(p, ed.sequence(), 0), &mut Failing, 4, 4);
            assert!(errors.is_empty());
            [px(&c, 4, 1, 1), px(&c, 4, 0, 0)]
        };
        let (red, green, none) = ([200, 0, 0, 255], [0, 200, 0, 255], [0, 0, 0, 255]);
        let set = |ed: &mut Editor, i: usize, prop, value| {
            let clip = ids[i];
            ed.execute(EditCommand::SetParam {
                clip,
                prop,
                frame: 0,
                value,
            })
            .unwrap();
        };
        // The camera and the light do nothing to flat layers.
        assert_eq!(shot(&p, &ed), [green, green]);
        for clip in ids.clone() {
            ed.execute(EditCommand::SetSpace { clip, on: true }).unwrap();
        }
        let kind = yarumi_timeline::LightKind::Ambient;
        ed.execute(EditCommand::SetLight { clip: ids[3], kind }).unwrap();
        assert_eq!(shot(&p, &ed), [green, green]);
        // Twice as far away, green is half as large and behind red, though above it in the stack.
        let far = 2.0 / 20f64.to_radians().tan();
        set(&mut ed, 1, Prop::PosZ, far);
        assert_eq!(shot(&p, &ed), [red, red]);
        set(&mut ed, 0, Prop::Opacity, 0.0);
        assert_eq!(shot(&p, &ed), [green, none]);
        // From half as far, the camera sees it larger; from behind, it is mirrored but there.
        set(&mut ed, 2, Prop::PosZ, far);
        assert_eq!(shot(&p, &ed), [green, green]);
        set(&mut ed, 2, Prop::Turn, 180.0);
        assert_eq!(shot(&p, &ed), [green, green]);
        // Half the light, half as bright.
        set(&mut ed, 3, Prop::Intensity, 50.0);
        assert_eq!(shot(&p, &ed)[0], [0, 100, 0, 255]);
        // Following a layer in space keeps the place, and goes along afterwards.
        let c = |ed: &Editor, i: usize| ed.sequence().clip(ids[i]).unwrap().clone();
        set(&mut ed, 0, Prop::Turn, 40.0);
        set(&mut ed, 0, Prop::PosX, 7.0);
        let before = ed.sequence().pose(&c(&ed, 1), 0);
        let parent = Some(ids[0]);
        ed.execute(EditCommand::SetParent {
            clip: ids[1],
            parent,
            frame: 0,
        })
        .unwrap();
        let near = |a: yarumi_timeline::Pose, b: yarumi_timeline::Pose| {
            a.0.iter()
                .flatten()
                .zip(b.0.iter().flatten())
                .all(|(a, b)| (a - b).abs() < 1e-9)
        };
        assert!(near(before, ed.sequence().pose(&c(&ed, 1), 0)));
        set(&mut ed, 0, Prop::PosY, 3.0);
        assert!((ed.sequence().pose(&c(&ed, 1), 0).at()[1] - before.at()[1] - 3.0).abs() < 1e-9);
    }

    struct Failing;
    impl FrameSource for Failing {
        fn frame(&mut self, p: &std::path::Path, _: Rational, _: u32, _: u32) -> Result<VideoFrame, String> {
            Err(format!("{} offline", p.display()))
        }
    }

    fn px(c: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [c[i], c[i + 1], c[i + 2], c[i + 3]]
    }

    fn project() -> (Project, Editor, AssetId, AssetId) {
        let mut p = Project::new("t");
        let matte = Asset {
            id: AssetId::new(),
            name: "m".into(),
            source: AssetSource::ColorMatte { rgba: [0, 0, 255, 255] },
        };
        let info = yarumi_media::MediaInfo {
            container: "mov".into(),
            duration: None,
            bit_rate: 0,
            video: Some(yarumi_media::VideoInfo {
                codec: "h264".into(),
                width: 2,
                height: 1,
                frame_rate: Some(yarumi_core::FrameRate::fps(30)),
                pixel_format: "yuv420p".into(),
                still: false,
            }),
            audio: None,
        };
        let media = Asset {
            id: AssetId::new(),
            name: "v".into(),
            source: AssetSource::Media {
                path: "clip.mov".into(),
                info,
            },
        };
        let (m, v) = (matte.id, media.id);
        p.assets.extend([matte, media]);
        let ed = Editor::new(p.sequences[0].clone());
        (p, ed, m, v)
    }

    #[test]
    fn plan_orders_layers_and_maps_source_time() {
        let (p, mut ed, m, v) = project();
        let (v1, v2) = (ed.sequence().tracks[0].id, ed.sequence().tracks[1].id);
        ed.execute(EditCommand::Place {
            track: v1,
            clip: Clip::new(m, "m", 0, 100, None),
            mode: PlaceMode::Overwrite,
        })
        .unwrap();
        let mut c = Clip::new(v, "v", 10, 20, Some(200));
        c.source_in = 30;
        ed.execute(EditCommand::Place {
            track: v2,
            clip: c,
            mode: PlaceMode::Overwrite,
        })
        .unwrap();
        let seq = ed.sequence();
        assert_eq!(plan(&p, seq, 5), [Layer::matte([0, 0, 255, 255])]);
        // Sequence is 30 fps: frame 15 → source frame 35 → 35/30 s.
        assert_eq!(
            plan(&p, seq, 15),
            [
                Layer::matte([0, 0, 255, 255]),
                Layer::media("clip.mov", Rational::new(35, 30).unwrap())
            ]
        );
        let v2_hidden = EditCommand::SetTrackFlags {
            track: v2,
            locked: None,
            hidden: Some(true),
            muted: None,
            solo: None,
            targeted: None,
        };
        ed.execute(v2_hidden).unwrap();
        assert_eq!(plan(&p, ed.sequence(), 15).len(), 1);
    }

    #[test]
    fn plugin_filter_chains_run_on_the_pixels_and_failures_show_offline() {
        let layer = |filters: Vec<String>| Layer {
            filters,
            ..Layer::media("x.mov", Rational::ZERO)
        };
        // 2×1 red frame fills a 2×1 canvas; negate turns (200, 0, 0) into (55, 255, 255).
        let (c, errors) = render(&[layer(vec!["negate".into()])], &mut Solid(200), 2, 1);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(px(&c, 2, 0, 0), [55, 255, 255, 255]);
        // A chain a project file smuggled in is refused at render time too.
        let (c, errors) = render(&[layer(vec!["movie=secret.mp4".into()])], &mut Solid(200), 2, 1);
        assert_eq!(errors.len(), 1);
        assert_eq!(px(&c, 2, 0, 0), OFFLINE);
    }

    #[test]
    fn frame_blending_mixes_the_two_nearest_media_frames() {
        // Red channel = media frame index × 100 (30 fps media).
        struct ByTime;
        impl FrameSource for ByTime {
            fn frame(&mut self, _: &std::path::Path, time: Rational, _: u32, _: u32) -> Result<VideoFrame, String> {
                let k = (time * Rational::integer(30)).floor() as u8;
                Ok(VideoFrame {
                    width: 1,
                    height: 1,
                    rgba: vec![k * 100, 0, 0, 255],
                    time,
                })
            }
        }
        let (p, mut ed, _, v) = project();
        let v1 = ed.sequence().tracks[0].id;
        let c = Clip::new(v, "v", 0, 60, Some(200));
        let id = c.id;
        ed.execute(EditCommand::Place {
            track: v1,
            clip: c,
            mode: PlaceMode::Overwrite,
        })
        .unwrap();
        ed.execute(EditCommand::SetSpeed { clip: id, speed: 0.5 }).unwrap();
        // Frame sampling: frame 1 at 50 % shows media frame 0 again.
        assert!(matches!(plan(&p, ed.sequence(), 1)[0].source, Source::Media { .. }));
        ed.execute(EditCommand::SetFrameBlend {
            clips: vec![id],
            on: true,
            flow: false,
        })
        .unwrap();
        let layers = plan(&p, ed.sequence(), 1);
        let Source::MediaBlend { a, b, t, .. } = &layers[0].source else {
            panic!("expected a blend, got {:?}", layers[0].source)
        };
        let frame_of = |r: Rational| (r * Rational::integer(30)).floor();
        assert_eq!((frame_of(*a), frame_of(*b), *t), (0, 1, 0.5));
        let (c, errors) = render(&layers, &mut ByTime, 1, 1);
        assert!(errors.is_empty());
        assert_eq!(c[0], 50, "half of frame 0 (0) and frame 1 (100)");
        // Following the motion, a square that moves by 20 pixels a frame is halfway, not twice there and faint.
        struct Moving;
        impl FrameSource for Moving {
            fn frame(&mut self, _: &std::path::Path, time: Rational, w: u32, h: u32) -> Result<VideoFrame, String> {
                let left = 40 + 20 * (time * Rational::integer(30)).floor() as u32;
                let inside = |x: u32, y: u32| (left..left + 50).contains(&x) && (40..90).contains(&y);
                let px = |x, y| [if inside(x, y) { 220 } else { 30 }, 30, 30, 255];
                Ok(VideoFrame {
                    width: w,
                    height: h,
                    rgba: (0..h).flat_map(|y| (0..w).flat_map(move |x| px(x, y))).collect(),
                    time,
                })
            }
        }
        let flow = EditCommand::SetFrameBlend {
            clips: vec![id],
            on: true,
            flow: true,
        };
        ed.execute(flow).unwrap();
        let (c, errors) = render(&plan(&p, ed.sequence(), 1), &mut Moving, 240, 135);
        assert!(errors.is_empty());
        let row: Vec<u8> = [44, 56, 75, 94, 106].map(|x| px(&c, 240, x, 65)[0]).into();
        assert!(
            row[0] < 60 && row[1] > 190 && row[2] > 190 && row[3] > 190 && row[4] < 60,
            "{row:?}"
        );
        // On whole frames there is nothing to blend.
        assert!(matches!(plan(&p, ed.sequence(), 2)[0].source, Source::Media { .. }));
    }

    #[test]
    fn retimed_clips_show_media_at_their_speed() {
        let (p, mut ed, _, v) = project();
        let v1 = ed.sequence().tracks[0].id;
        let c = Clip::new(v, "v", 0, 60, Some(200));
        let id = c.id;
        ed.execute(EditCommand::Place {
            track: v1,
            clip: c,
            mode: PlaceMode::Overwrite,
        })
        .unwrap();
        ed.execute(EditCommand::SetSpeed { clip: id, speed: 2.0 }).unwrap();
        // Frame 10 at 200 % shows source frame 20 (30 fps).
        assert_eq!(
            plan(&p, ed.sequence(), 10)[0].source,
            Source::Media {
                path: "clip.mov".into(),
                time: Rational::new(20, 30).unwrap()
            }
        );
    }

    #[test]
    fn dissolve_overlaps_outgoing_and_incoming_clips() {
        let (p, mut ed, m, v) = project();
        let v1 = ed.sequence().tracks[0].id;
        ed.execute(EditCommand::Place {
            track: v1,
            clip: Clip::new(m, "m", 0, 30, None),
            mode: PlaceMode::Overwrite,
        })
        .unwrap();
        let mut c = Clip::new(v, "v", 30, 30, Some(200));
        c.source_in = 50;
        let b = c.id;
        ed.execute(EditCommand::Place {
            track: v1,
            clip: c,
            mode: PlaceMode::Overwrite,
        })
        .unwrap();
        ed.execute(EditCommand::SetDissolve {
            clips: vec![b],
            frames: 10,
        })
        .unwrap();
        // Window 25..35: at frame 27 the matte is full and the media (source frame 47) fades in at 2.5/10.
        let layers = plan(&p, ed.sequence(), 27);
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[0], Layer::matte([0, 0, 255, 255]));
        assert_eq!(
            layers[1].source,
            Source::Media {
                path: "clip.mov".into(),
                time: Rational::new(47, 30).unwrap()
            }
        );
        assert!((layers[1].xform.opacity - 0.25).abs() < 1e-6);
        assert_eq!(plan(&p, ed.sequence(), 24).len(), 1);
        assert_eq!(plan(&p, ed.sequence(), 35).len(), 1);
    }

    #[test]
    fn dip_draws_its_colour_over_one_clip_at_a_time() {
        let (p, mut ed, m, v) = project();
        let v1 = ed.sequence().tracks[0].id;
        ed.execute(EditCommand::Place {
            track: v1,
            clip: Clip::new(m, "m", 0, 30, None),
            mode: PlaceMode::Overwrite,
        })
        .unwrap();
        let mut c = Clip::new(v, "v", 30, 30, Some(200));
        c.source_in = 50;
        let b = c.id;
        ed.execute(EditCommand::Place {
            track: v1,
            clip: c,
            mode: PlaceMode::Overwrite,
        })
        .unwrap();
        ed.execute(EditCommand::SetTransition {
            clips: vec![b],
            kind: yarumi_timeline::Transition::DipToWhite,
            frames: 10,
        })
        .unwrap();
        // Window 25..35: frame 27 (progress 0.25) shows the matte under white at 50%.
        let layers = plan(&p, ed.sequence(), 27);
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[0], Layer::matte([0, 0, 255, 255]));
        assert_eq!(layers[1].source, Source::Matte([255, 255, 255, 255]));
        assert!((layers[1].xform.opacity - 0.5).abs() < 1e-6);
        // Frame 32 (progress 0.75): the media, white at 50% over it.
        let layers = plan(&p, ed.sequence(), 32);
        assert!(matches!(layers[0].source, Source::Media { .. }));
        assert!((layers[0].xform.opacity - 1.0).abs() < 1e-6);
        let (c, _) = render(&layers, &mut Solid(0), 4, 2); // 2:1 frame fills the 4x2 canvas
        assert!(
            px(&c, 4, 1, 1)[..3].iter().all(|v| v.abs_diff(128) <= 1),
            "{:?}",
            px(&c, 4, 1, 1)
        );
    }

    #[test]
    fn lut_file_maps_layer_pixels_and_reports_errors() {
        let dir = std::env::temp_dir().join(format!("yarumi-lut-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("invert.cube");
        let mut cube = "LUT_3D_SIZE 2
"
        .to_string();
        for i in 0..8 {
            let (r, g, b) = (i & 1, (i >> 1) & 1, (i >> 2) & 1);
            cube += &format!(
                "{} {} {}
",
                1 - r,
                1 - g,
                1 - b
            );
        }
        std::fs::write(&path, cube).unwrap();
        let mut layer = Layer::media("x", Rational::ZERO);
        layer.lut = Some(path.clone());
        // Solid(0) frames are opaque black (2x1, filling a 4x2 canvas): the LUT turns them white.
        let (c, errors) = render(std::slice::from_ref(&layer), &mut Solid(0), 4, 2);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(px(&c, 4, 1, 1), [255, 255, 255, 255]);
        layer.lut = Some(dir.join("missing.cube"));
        let (_, errors) = render(&[layer], &mut Solid(0), 4, 2);
        assert!(errors[0].contains("missing.cube"), "{errors:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn multicam_clips_draw_only_their_angle_even_when_that_track_is_hidden() {
        let (mut p, _, _, _) = project();
        let mut inner = Sequence::new("cams", p.sequences[0].rate, 1920, 1080);
        inner.push_track(TrackKind::Video);
        let colours = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]];
        for (i, rgba) in colours.into_iter().enumerate() {
            let a = Asset {
                id: AssetId::new(),
                name: format!("cam {i}"),
                source: AssetSource::ColorMatte { rgba },
            };
            let t = inner
                .tracks
                .iter_mut()
                .filter(|t| t.kind == TrackKind::Video)
                .nth(i)
                .unwrap();
            t.clips.push(Clip::new(a.id, "cam", 0, 10, None));
            t.hidden = i == 1;
            p.assets.push(a);
        }
        let nest = Asset {
            id: AssetId::new(),
            name: "cams".into(),
            source: AssetSource::Sequence { id: inner.id },
        };
        let mut outer = Sequence::new("o", inner.rate, 1920, 1080);
        let mut c = Clip::new(nest.id, "cams", 0, 10, Some(10));
        p.sequences.push(inner);
        p.assets.push(nest);
        for (angle, want) in [
            (Some(1), vec![[0, 255, 0, 255]]),
            (Some(2), vec![[0, 0, 255, 255]]),
            (None, vec![[255, 0, 0, 255], [0, 0, 255, 255]]),
        ] {
            c.angle = angle;
            outer.tracks[0].clips = vec![c.clone()];
            let layers = plan(&p, &outer, 3);
            let Source::Nested { layers, .. } = &layers[0].source else {
                panic!("nested")
            };
            let got: Vec<[u8; 4]> = layers
                .iter()
                .map(|l| match l.source {
                    Source::Matte(c) => c,
                    _ => [0; 4],
                })
                .collect();
            assert_eq!(got, want, "angle {angle:?}");
        }
    }

    #[test]
    fn angle_grid_draws_every_angle_in_its_own_cell() {
        let (mut p, _, _, _) = project();
        let mut cams = Sequence::new("cams", p.sequences[0].rate, 160, 90);
        cams.push_track(TrackKind::Video);
        let colours = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]];
        for (i, rgba) in colours.into_iter().enumerate() {
            let a = Asset {
                id: AssetId::new(),
                name: format!("cam {i}"),
                source: AssetSource::ColorMatte { rgba },
            };
            let t = cams
                .tracks
                .iter_mut()
                .filter(|t| t.kind == TrackKind::Video)
                .nth(i)
                .unwrap();
            t.clips.push(Clip::new(a.id, "cam", 0, 10, None));
            t.hidden = i == 1; // a hidden angle still shows in its cell
            p.assets.push(a);
        }
        let (layers, cols) = angle_grid(&p, &cams, 3);
        assert_eq!((layers.len(), cols), (3, 2));
        let (px, _) = render(&layers, &mut Failing, 160, 90);
        let at = |x: usize, y: usize| px[(y * 160 + x) * 4..][..3].to_vec();
        assert_eq!(at(40, 22), [255, 0, 0], "angle 1 top left");
        assert_eq!(at(120, 22), [0, 255, 0], "angle 2 top right");
        assert_eq!(at(40, 67), [0, 0, 255], "angle 3 bottom left");
        assert_eq!(at(120, 67), [0, 0, 0], "empty fourth cell");
    }

    #[test]
    fn nested_sequences_draw_their_layers_at_the_mapped_frame_over_a_transparent_background() {
        let (mut p, mut ed, matte, _) = project();
        // Inner sequence: the blue matte at half size, from frame 0 to 10.
        let mut inner = Sequence::new("inner", p.sequences[0].rate, 1920, 1080);
        let mut half = Clip::new(matte, "m", 0, 10, None);
        half.params.scale = yarumi_timeline::Param::constant(50.0);
        inner.tracks[0].clips.push(half);
        let nest = Asset {
            id: AssetId::new(),
            name: "inner".into(),
            source: AssetSource::Sequence { id: inner.id },
        };
        let nest_id = nest.id;
        p.sequences.push(inner);
        p.assets.push(nest);
        // Outer: red matte on V1, the nest on V2 from frame 5, starting 2 frames into the inner sequence.
        let red = Asset {
            id: AssetId::new(),
            name: "red".into(),
            source: AssetSource::ColorMatte { rgba: [255, 0, 0, 255] },
        };
        let red_id = red.id;
        p.assets.push(red);
        ed.execute(EditCommand::AddTrack { kind: TrackKind::Video }).unwrap();
        let (v1, v2) = (
            ed.sequence().tracks[0].id,
            ed.sequence()
                .tracks
                .iter()
                .filter(|t| t.kind == TrackKind::Video)
                .nth(1)
                .unwrap()
                .id,
        );
        let mut nc = Clip::new(nest_id, "inner", 5, 6, Some(10));
        nc.source_in = 2;
        for (track, clip) in [(v1, Clip::new(red_id, "red", 0, 20, None)), (v2, nc)] {
            ed.execute(EditCommand::Place {
                track,
                clip,
                mode: PlaceMode::Overwrite,
            })
            .unwrap();
        }
        let layers = plan(&p, ed.sequence(), 7);
        assert_eq!(layers.len(), 2);
        let Source::Nested {
            layers: inside,
            width,
            height,
        } = &layers[1].source
        else {
            panic!("expected a nested layer, got {:?}", layers[1].source);
        };
        assert_eq!((inside.len(), *width, *height), (1, 1920, 1080));
        assert!((inside[0].xform.scale - 0.5).abs() < 1e-6);
        // Rendered: blue in the middle, red (the track below) where the nest is empty.
        let (c, errors) = render(&layers, &mut Failing, 16, 9);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(px(&c, 16, 8, 4), [0, 0, 255, 255]);
        assert_eq!(px(&c, 16, 0, 0), [255, 0, 0, 255]);
        // Before the nest starts only the red matte is visible.
        assert_eq!(plan(&p, ed.sequence(), 4).len(), 1);
    }

    #[test]
    fn render_letterboxes_over_lower_layers() {
        let layers = [Layer::matte([0, 0, 255, 255]), Layer::media("x", Rational::ZERO)];
        let (c, errors) = render(&layers, &mut Solid(200), 4, 4);
        assert!(errors.is_empty());
        assert_eq!(
            px(&c, 4, 0, 0),
            [0, 0, 255, 255],
            "blue shows above the letterboxed frame"
        );
        assert_eq!(px(&c, 4, 0, 1), [200, 0, 0, 255]);
        assert_eq!(px(&c, 4, 3, 2), [200, 0, 0, 255]);
        assert_eq!(px(&c, 4, 0, 3), [0, 0, 255, 255]);
        let (c, _) = render(&[], &mut Solid(1), 2, 2);
        assert_eq!(px(&c, 2, 1, 1), [0, 0, 0, 255]);
    }

    #[test]
    fn opaque_matte_hides_lower_layers_and_errors_are_reported() {
        let layers = [Layer::media("below", Rational::ZERO), Layer::matte([9, 9, 9, 255])];
        let (c, errors) = render(&layers, &mut Failing, 2, 2);
        assert!(errors.is_empty(), "covered layer is not decoded");
        assert_eq!(px(&c, 2, 0, 0), [9, 9, 9, 255]);
        let (c, errors) = render(&[Layer::media("gone.mov", Rational::ZERO)], &mut Failing, 2, 2);
        assert_eq!(errors, ["gone.mov offline"]);
        assert_eq!(px(&c, 2, 0, 0), OFFLINE);
        assert_eq!(
            px(
                &render(&[Layer::matte([255, 255, 255, 128])], &mut Failing, 1, 1).0,
                1,
                0,
                0
            ),
            [128, 128, 128, 255]
        );
    }

    #[test]
    fn wipe_reveals_the_incoming_clip_behind_a_moving_edge() {
        let (p, mut ed, a, _) = project();
        let v1 = ed.sequence().tracks[0].id;
        let place = |ed: &mut Editor, start| {
            let mut c = Clip::new(a, "m", start, 10, Some(40));
            c.source_in = 10;
            let id = c.id;
            ed.execute(EditCommand::Place {
                track: v1,
                clip: c,
                mode: PlaceMode::Overwrite,
            })
            .unwrap();
            id
        };
        place(&mut ed, 0);
        let b = place(&mut ed, 10);
        ed.execute(EditCommand::SetTransition {
            clips: vec![b],
            kind: yarumi_timeline::Transition::WipeRight,
            frames: 4,
        })
        .unwrap();
        // Window 8..12; frame 10 is at progress 0.625 and shows both clips, the incoming one masked.
        let layers = plan(&p, ed.sequence(), 10);
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[0].wipe, None);
        let w = layers[1].wipe.expect("incoming clip is wiped");
        assert_eq!(w.shape, yarumi_timeline::WipeShape::Edge([1.0, 0.0]));
        assert!((w.progress - 0.625).abs() < 1e-6);
        assert!((layers[1].xform.opacity - 1.0).abs() < 1e-6, "wipes do not fade");
        assert!(plan(&p, ed.sequence(), 12).iter().all(|l| l.wipe.is_none()));

        // Left part covered, right part not; the edge is soft.
        let red = |progress| Layer {
            wipe: Some(Wipe {
                shape: yarumi_timeline::WipeShape::Edge([1.0, 0.0]),
                progress,
            }),
            ..Layer::matte([255, 0, 0, 255])
        };
        let (c, _) = render(&[red(0.5)], &mut Failing, 100, 2);
        assert_eq!(px(&c, 100, 10, 0), [255, 0, 0, 255]);
        assert_eq!(px(&c, 100, 90, 0), [0, 0, 0, 255]);
        let edge = px(&c, 100, 51, 0)[0];
        assert!(edge > 0 && edge < 255, "feathered edge {edge}");
        assert_eq!(
            px(&render(&[red(0.0)], &mut Failing, 100, 2).0, 100, 0, 0),
            [0, 0, 0, 255]
        );
        assert_eq!(
            px(&render(&[red(1.0)], &mut Failing, 100, 2).0, 100, 99, 0),
            [255, 0, 0, 255]
        );
        // Iris: the centre is revealed before the corners; clock: 3 o'clock before 9 o'clock.
        let shaped = |shape, progress| Layer {
            wipe: Some(Wipe { shape, progress }),
            ..Layer::matte([255, 0, 0, 255])
        };
        let (c, _) = render(&[shaped(yarumi_timeline::WipeShape::Iris, 0.5)], &mut Failing, 100, 100);
        assert_eq!((px(&c, 100, 50, 50)[0], px(&c, 100, 0, 0)[0]), (255, 0));
        let (c, _) = render(
            &[shaped(yarumi_timeline::WipeShape::Clock, 0.5)],
            &mut Failing,
            100,
            100,
        );
        assert_eq!(
            (px(&c, 100, 90, 50)[0], px(&c, 100, 10, 50)[0], px(&c, 100, 50, 10)[0]),
            (255, 0, 255)
        );
        // Box opens from the centre on both axes; a barn door only across.
        let (c, _) = render(
            &[shaped(yarumi_timeline::WipeShape::Box([true, true]), 0.5)],
            &mut Failing,
            100,
            100,
        );
        assert_eq!((px(&c, 100, 50, 30)[0], px(&c, 100, 50, 10)[0]), (255, 0));
        let (c, _) = render(
            &[shaped(yarumi_timeline::WipeShape::Box([true, false]), 0.5)],
            &mut Failing,
            100,
            100,
        );
        assert_eq!((px(&c, 100, 50, 2)[0], px(&c, 100, 10, 50)[0]), (255, 0));
        // Diagonal: the top-left corner first.
        let (c, _) = render(
            &[shaped(yarumi_timeline::WipeShape::Edge([0.5, 0.5]), 0.5)],
            &mut Failing,
            100,
            100,
        );
        assert_eq!((px(&c, 100, 20, 20)[0], px(&c, 100, 80, 80)[0]), (255, 0));
        // Upward wipe starts at the bottom.
        let up = Layer {
            wipe: Some(Wipe {
                shape: yarumi_timeline::WipeShape::Edge([0.0, -1.0]),
                progress: 0.3,
            }),
            ..Layer::matte([255, 0, 0, 255])
        };
        let (c, _) = render(&[up], &mut Failing, 2, 100);
        assert_eq!(px(&c, 2, 0, 95), [255, 0, 0, 255]);
        assert_eq!(px(&c, 2, 0, 5), [0, 0, 0, 255]);
    }

    #[test]
    fn masks_cut_shapes_out_of_the_layer_and_follow_its_transform() {
        use yarumi_timeline::{Mask, MaskShape};
        let masked = |mask: Mask, xform| Layer {
            mask: Some(mask),
            xform,
            ..Layer::matte([255, 0, 0, 255])
        };
        let rect = Mask {
            feather: 0.0,
            ..Mask::new(MaskShape::Rectangle)
        }; // 60 % box in the middle
        let (c, _) = render(&[masked(rect, Xform::IDENTITY)], &mut Failing, 100, 100);
        assert_eq!(px(&c, 100, 50, 50), [255, 0, 0, 255]);
        assert_eq!(px(&c, 100, 25, 50), [255, 0, 0, 255]);
        assert_eq!(px(&c, 100, 15, 50), [0, 0, 0, 255]);
        // The left half, plus the right quarter, minus the top half, within the middle row and below.
        let part = |x, y, width, height| Mask {
            x,
            y,
            width,
            height,
            ..rect
        };
        let several = Layer {
            more_masks: vec![
                (MaskOp::Add, part(87.5, 50.0, 25.0, 100.0)),
                (MaskOp::Subtract, part(50.0, 25.0, 100.0, 50.0)),
                (MaskOp::Intersect, part(50.0, 45.0, 100.0, 90.0)),
            ],
            ..masked(part(25.0, 50.0, 50.0, 100.0), Xform::IDENTITY)
        };
        let (c, _) = render(&[several], &mut Failing, 100, 100);
        let red = |x, y| px(&c, 100, x, y)[0] == 255;
        assert!(red(20, 70) && red(80, 70));
        assert!(!red(60, 70) && !red(20, 30) && !red(80, 30) && !red(20, 95));
        let inverted = Mask { invert: true, ..rect };
        let (c, _) = render(&[masked(inverted, Xform::IDENTITY)], &mut Failing, 100, 100);
        assert_eq!(px(&c, 100, 50, 50), [0, 0, 0, 255]);
        assert_eq!(px(&c, 100, 5, 5), [255, 0, 0, 255]);
        // Freeform: a triangle (apex at the top) in the same box keeps its inside, drops the top corners.
        let tri = Mask {
            feather: 0.0,
            ..Mask::new(MaskShape::Freeform(
                yarumi_timeline::Outline::new(&[[0.5, 0.0], [1.0, 1.0], [0.0, 1.0]]).unwrap(),
            ))
        };
        let (c, _) = render(&[masked(tri, Xform::IDENTITY)], &mut Failing, 100, 100);
        assert_eq!(px(&c, 100, 50, 60), [255, 0, 0, 255]);
        assert_eq!(px(&c, 100, 25, 75), [255, 0, 0, 255]);
        assert_eq!(px(&c, 100, 25, 30), [0, 0, 0, 255]);
        assert_eq!(px(&c, 100, 75, 30), [0, 0, 0, 255]);
        // The ellipse leaves the box corners out; a feather gives partial coverage at the edge.
        let ellipse = Mask {
            feather: 10.0,
            ..Mask::new(MaskShape::Ellipse)
        };
        let (c, _) = render(&[masked(ellipse, Xform::IDENTITY)], &mut Failing, 100, 100);
        assert_eq!(px(&c, 100, 50, 50), [255, 0, 0, 255]);
        assert_eq!(px(&c, 100, 24, 24), [0, 0, 0, 255]);
        let edge = px(&c, 100, 20, 50)[0];
        assert!(edge > 40 && edge < 215, "feathered edge {edge}");
        // Moving the layer moves its mask.
        let moved = Xform {
            x: 0.3,
            ..Xform::IDENTITY
        };
        let (c, _) = render(&[masked(rect, moved)], &mut Failing, 100, 100);
        assert_eq!(px(&c, 100, 25, 50), [0, 0, 0, 255]);
        assert_eq!(px(&c, 100, 85, 50), [255, 0, 0, 255]);
    }

    #[test]
    fn transforms_scale_offset_rotate_and_fade() {
        let half = Xform {
            scale: 0.5,
            ..Xform::IDENTITY
        };
        let red = Layer {
            source: Source::Matte([255, 0, 0, 255]),
            xform: half,
            grade: Grade::IDENTITY,
            blur: 0.0,
            sharpen: 0.0,
            lut: None,
            key: None,
            wheels: None,
            curves: None,
            wipe: None,
            pin: None,
            depth: None,
            lit: None,
            mask: None,
            more_masks: Vec::new(),
            filters: Vec::new(),
            shaders: Vec::new(),
            blend: BlendMode::Normal,
        };
        let (c, _) = render(std::slice::from_ref(&red), &mut Failing, 8, 8);
        assert_eq!(px(&c, 8, 4, 4), [255, 0, 0, 255], "centre covered");
        assert_eq!(px(&c, 8, 0, 0), [0, 0, 0, 255], "corner uncovered at 50%");
        assert_eq!(px(&c, 8, 2, 2), [255, 0, 0, 255]);
        assert_eq!(px(&c, 8, 1, 1), [0, 0, 0, 255]);

        let moved = Layer {
            xform: Xform { x: 0.25, ..half },
            ..red.clone()
        };
        let (c, _) = render(&[moved], &mut Failing, 8, 8);
        assert_eq!(px(&c, 8, 2, 4), [0, 0, 0, 255]);
        assert_eq!(px(&c, 8, 7, 4), [255, 0, 0, 255]);

        // 45° rotation of a full-size square leaves the corners uncovered.
        let rotated = Layer {
            xform: Xform {
                rotation: 45.0,
                ..Xform::IDENTITY
            },
            ..red.clone()
        };
        let (c, _) = render(&[rotated], &mut Failing, 8, 8);
        assert_eq!(px(&c, 8, 0, 0), [0, 0, 0, 255]);
        assert_eq!(px(&c, 8, 4, 4), [255, 0, 0, 255]);

        let faded = Layer {
            xform: Xform {
                opacity: 0.5,
                ..Xform::IDENTITY
            },
            ..red
        };
        let (c, _) = render(&[faded], &mut Failing, 2, 2);
        assert_eq!(px(&c, 2, 0, 0), [128, 0, 0, 255]);

        // Media drawn through the general path (non-identity) matches the fast path when only faded.
        let media = Layer {
            source: Source::Media {
                path: "x".into(),
                time: Rational::ZERO,
            },
            xform: half,
            grade: Grade::IDENTITY,
            blur: 0.0,
            sharpen: 0.0,
            lut: None,
            key: None,
            wheels: None,
            curves: None,
            wipe: None,
            pin: None,
            depth: None,
            lit: None,
            mask: None,
            more_masks: Vec::new(),
            filters: Vec::new(),
            shaders: Vec::new(),
            blend: BlendMode::Normal,
        };
        let (c, errors) = render(std::slice::from_ref(&media), &mut Solid(200), 8, 8);
        assert!(errors.is_empty());
        assert_eq!(px(&c, 8, 4, 4), [200, 0, 0, 255]);
        assert_eq!(px(&c, 8, 4, 2), [0, 0, 0, 255], "letterboxed 2:1 frame at half size");

        // Colour wheels reach the pixels: gain master -0.5 halves every channel.
        let halved = Layer {
            wheels: Some(yarumi_timeline::ColorWheels {
                gain: yarumi_timeline::Wheel {
                    master: -0.5,
                    ..Default::default()
                },
                ..Default::default()
            }),
            ..media.clone()
        };
        let (c, _) = render(std::slice::from_ref(&halved), &mut Solid(200), 8, 8);
        assert_eq!(px(&c, 8, 4, 4), [100, 0, 0, 255]);
        // Curves run after the wheels: an inverting master curve turns the halved 100 into 155.
        let inverted = Layer {
            curves: Some(yarumi_timeline::Curves {
                master: vec![[0.0, 1.0], [1.0, 0.0]],
                ..Default::default()
            }),
            ..halved
        };
        let (c, _) = render(&[inverted], &mut Solid(200), 8, 8);
        assert_eq!(px(&c, 8, 4, 4), [155, 255, 255, 255]);

        // Grading applies to media pixels (fast and general path alike).
        let grade = Grade {
            brightness: 0.1,
            contrast: 1.2,
            saturation: 0.0,
        };
        let g = grade.apply([200, 0, 0, 255]);
        assert!(g[0] == g[1] && g[1] == g[2], "saturation 0 is grey: {g:?}");
        for xform in [half, Xform::IDENTITY] {
            let (c, _) = render(
                &[Layer {
                    grade,
                    xform,
                    ..media.clone()
                }],
                &mut Solid(200),
                8,
                8,
            );
            assert_eq!(px(&c, 8, 4, 4), g);
        }
        assert_eq!(Grade::IDENTITY.apply([12, 34, 56, 78]), [12, 34, 56, 78]);
    }

    #[test]
    fn blend_modes_combine_with_the_picture_below() {
        let at = |mode, opacity: f32, below: [u8; 4]| {
            let mut top = Layer::matte([200, 100, 0, 255]);
            top.blend = mode;
            top.xform.opacity = opacity;
            let (c, _) = render_over(&[Layer::matte(below), top], &mut Failing, 4, 4, [0; 4]);
            px(&c, 4, 1, 1)
        };
        let base = [100, 200, 50, 255];
        assert_eq!(at(BlendMode::Normal, 1.0, base), [200, 100, 0, 255], "covers");
        assert_eq!(at(BlendMode::Multiply, 1.0, base), [78, 78, 0, 255]);
        assert_eq!(at(BlendMode::Screen, 1.0, base), [222, 222, 50, 255]);
        assert_eq!(at(BlendMode::Add, 1.0, base), [255, 255, 50, 255], "clips at white");
        assert_eq!(
            at(BlendMode::Multiply, 0.5, base),
            [89, 139, 25, 255],
            "halfway to the multiplied colour"
        );
        for (mode, want) in [
            (BlendMode::Darken, [100, 100, 0]),
            (BlendMode::Lighten, [200, 200, 50]),
            (BlendMode::Overlay, [157, 188, 0]),
            (BlendMode::HardLight, [188, 157, 0]),
            (BlendMode::Dodge, [255, 255, 50]),
            (BlendMode::Burn, [57, 115, 0]),
            (BlendMode::Difference, [100, 100, 50]),
            (BlendMode::Exclusion, [143, 143, 50]),
            (BlendMode::Subtract, [0, 100, 50]),
        ] {
            let c = at(mode, 1.0, base);
            assert!(
                c[..3].iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 1),
                "{mode:?}: {c:?}"
            );
        }
        // Grey has neither hue nor saturation to give; the brightness below stays.
        let light = |c: [u8; 4]| 0.3 * c[0] as f32 + 0.59 * c[1] as f32 + 0.11 * c[2] as f32;
        for mode in [BlendMode::Hue, BlendMode::Saturation, BlendMode::Color] {
            assert!((light(at(mode, 1.0, base)) - light(base)).abs() < 1.5, "{mode:?}");
        }
        assert!((light(at(BlendMode::Luminosity, 1.0, base)) - light([200, 100, 0, 255])).abs() < 1.5);
        // Over nothing (a transparent nest) every mode shows the layer itself.
        for mode in BlendMode::ALL {
            let mut top = Layer::matte([200, 100, 0, 255]);
            top.blend = mode;
            let (c, _) = render_over(&[top], &mut Failing, 4, 4, [0; 4]);
            assert_eq!(px(&c, 4, 1, 1), [200, 100, 0, 255], "{mode:?}");
        }
    }

    #[test]
    fn adjustment_layers_change_only_what_is_below_inside_their_mask() {
        let adj = Layer {
            source: Source::Adjustment,
            grade: Grade {
                saturation: 0.0,
                ..Grade::IDENTITY
            },
            ..Layer::matte([0; 4])
        };
        let red = Layer::matte([255, 0, 0, 255]);
        let run = |layers: &[Layer], bg| render_over(layers, &mut Failing, 8, 8, bg).0;
        let grey = px(&run(&[red.clone(), adj.clone()], [0, 0, 0, 255]), 8, 2, 2);
        assert_eq!((grey[0], grey[3]), (grey[1], 255), "desaturated");
        assert!((50..60).contains(&grey[0]), "{grey:?}");
        let mut half = adj.clone();
        half.xform.opacity = 0.5;
        let h = px(&run(&[red.clone(), half], [0, 0, 0, 255]), 8, 2, 2);
        assert!(h[0].abs_diff((255 + grey[0] as u16).div_ceil(2) as u8) <= 1, "{h:?}");
        // A layer above it is untouched.
        let top = Layer::matte([0, 255, 0, 255]);
        assert_eq!(
            px(&run(&[red.clone(), adj.clone(), top], [0, 0, 0, 255]), 8, 2, 2),
            [0, 255, 0, 255]
        );
        // Mask: only the left half changes. In a transparent nest nothing appears out of nowhere.
        let mut masked = adj.clone();
        masked.mask = Some(yarumi_timeline::Mask {
            shape: yarumi_timeline::MaskShape::Rectangle,
            x: 25.0,
            y: 50.0,
            width: 50.0,
            height: 100.0,
            feather: 0.0,
            invert: false,
        });
        let c = run(&[red, masked], [0, 0, 0, 255]);
        assert_eq!(px(&c, 8, 6, 4), [255, 0, 0, 255], "outside the mask");
        assert_eq!(px(&c, 8, 1, 4), grey, "inside");
        assert!(run(&[adj], [0; 4]).iter().all(|v| *v == 0), "stays transparent");
    }
}
