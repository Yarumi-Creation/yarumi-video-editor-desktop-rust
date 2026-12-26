//! The camera and the lights of a sequence, and where they put its layers in space (`yarumi_timeline::space`).
//! A layer is a flat picture, so seen through the camera it is the picture bent to four corners, which `Layer::pin`
//! draws. Layers are drawn from far to near by their middles; they do not cut through each other.

use crate::{Layer, fit};
use yarumi_project::{AssetSource, Project};
use yarumi_timeline::{Clip, LightKind, Pose, Prop, Sequence, TrackKind, space::Vec3, space::dot};

/// Most lights that shine at once.
pub const MAX_LIGHTS: usize = 8;

/// The view angle whose camera shows depth 0 in its own size.
const PLAIN_ANGLE: f64 = 40.0;

/// How a sequence is seen: through its topmost camera, or straight on when it has none.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// From space to the camera's own: the viewer at 0, looking along z.
    view: Pose,
    /// The camera's pose: the viewer's place, unscaled.
    pub pose: Pose,
    /// Pixels on the canvas per unit of x / z, or per unit of x without perspective.
    focal: f64,
    perspective: bool,
    size: (f64, f64),
}

/// The inverse of a map between planes, scaled by some factor above zero so that its largest number is 1.
pub fn inverse_map(m: &[f64; 9]) -> Option<[f64; 9]> {
    let row = |i: usize| [m[i * 3], m[i * 3 + 1], m[i * 3 + 2]];
    let cross = |a: Vec3, b: Vec3| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    // It has the cross products of the rows as columns.
    let columns = [cross(row(1), row(2)), cross(row(2), row(0)), cross(row(0), row(1))];
    let det = dot(row(0), columns[0]);
    let largest = columns.iter().flatten().fold(0.0, |m: f64, v| m.max(v.abs()));
    let size = m.iter().fold(0.0, |m: f64, v| m.max(v.abs()));
    if !det.is_finite() || det.abs() <= 1e-9 * largest * size {
        return None;
    }
    let k = det.signum() / largest;
    Some(std::array::from_fn(|i| columns[i % 3][i / 3] * k))
}

/// One light, in sequence pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    pub kind: LightKind,
    pub at: [f32; 3],
    /// Unit vector the way it shines.
    pub to: [f32; 3],
    /// Red, green and blue at 0..1 times the intensity.
    pub colour: [f32; 3],
    /// Where it has faded out; 0 = never.
    pub reach: f32,
    /// Cosines from its axis where a spot starts to fade and where it ends.
    pub cone: (f32, f32),
}

/// What a layer needs to be lit: its place in space and the lights.
#[derive(Debug, Clone, PartialEq)]
pub struct Lit {
    /// The picture's top left corner, and the way along its top and its left edge.
    pub corner: [f32; 3],
    pub across: [f32; 3],
    pub down: [f32; 3],
    /// Unit vector out of the side that faces the viewer.
    pub normal: [f32; 3],
    pub lights: Vec<Light>,
}

impl Lit {
    /// What the picture's colour at (u, v) is multiplied by. The WGSL compositor uses the same maths.
    pub fn at(&self, u: f32, v: f32) -> [f32; 3] {
        let p: [f32; 3] = std::array::from_fn(|i| self.corner[i] + self.across[i] * u + self.down[i] * v);
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let mut sum = [0.0f32; 3];
        for l in &self.lights {
            let to_light: [f32; 3] = std::array::from_fn(|i| l.at[i] - p[i]);
            let far = dot(to_light, to_light).sqrt().max(1e-3);
            let ray = to_light.map(|v| v / far);
            let fade = if l.reach > 0.0 {
                (1.0 - far / l.reach).max(0.0).powi(2)
            } else {
                1.0
            };
            let k = match l.kind {
                LightKind::Ambient => 1.0,
                LightKind::Sun => (-dot(l.to, self.normal)).max(0.0),
                LightKind::Point => dot(ray, self.normal).max(0.0) * fade,
                LightKind::Spot => {
                    let (full, none) = l.cone;
                    let t = ((-dot(ray, l.to) - none) / (full - none).max(1e-4)).clamp(0.0, 1.0);
                    dot(ray, self.normal).max(0.0) * fade * t * t * (3.0 - 2.0 * t)
                }
            };
            for (s, c) in sum.iter_mut().zip(l.colour) {
                *s += c * k;
            }
        }
        sum
    }
}

/// The clips showing at `frame` whose asset passes `is`, topmost first.
fn showing<'a>(
    project: &'a Project,
    seq: &'a Sequence,
    frame: i64,
    is: impl Fn(&AssetSource) -> bool + 'a,
) -> impl Iterator<Item = &'a Clip> {
    // Solo picks among pictures; it leaves the camera and the lights alone.
    let tracks = seq.tracks.iter().rev();
    let tracks = tracks.filter(|t| t.kind == TrackKind::Video && !t.hidden);
    let clips = tracks.flat_map(|t| &t.clips);
    clips.filter(move |c| c.enabled && c.contains(frame) && project.asset(c.asset).is_some_and(|a| is(&a.source)))
}

/// Turned and moved like `pose`, at its own size.
fn unscaled(pose: &Pose) -> Pose {
    let s = pose.scale().max(1e-12);
    Pose(pose.0.map(|r| [r[0] / s, r[1] / s, r[2] / s, r[3]]))
}

impl Camera {
    /// How flat layers are seen.
    pub(crate) fn plain(seq: &Sequence) -> Self {
        Self::new(Pose::HERE, PLAIN_ANGLE, 1.0, (seq.width, seq.height))
    }

    pub fn of(project: &Project, seq: &Sequence, frame: i64) -> Self {
        let clip = showing(project, seq, frame, |s| *s == AssetSource::Camera {}).next();
        let value = |p: Prop, default| clip.map_or(default, |c| seq.param(c, p, frame));
        let pose = clip.map_or(Pose::HERE, |c| unscaled(&seq.pose(c, frame)));
        let angle = value(Prop::ViewAngle, PLAIN_ANGLE);
        Self::new(
            pose,
            angle,
            value(Prop::Distance, 100.0) / 100.0,
            (seq.width, seq.height),
        )
    }

    /// Looking at the middle of `pose` along its z axis; `distance` as a share of the plain one.
    pub fn new(pose: Pose, angle: f64, distance: f64, (w, h): (u32, u32)) -> Self {
        let (w, h) = (w.max(1) as f64, h.max(1) as f64);
        let focal = |deg: f64| h / 2.0 / (deg / 2.0).to_radians().tan();
        let away = focal(PLAIN_ANGLE) * distance;
        let pose = Pose::new([0.0, 0.0, -away], [0.0; 3], 1.0).within(&pose);
        let perspective = angle > 0.1;
        Self {
            view: pose.inverse().unwrap_or(Pose::HERE),
            pose,
            focal: if perspective { focal(angle) } else { 1.0 / distance },
            perspective,
            size: (w, h),
        }
    }

    /// Where a point in space is on the canvas (0..1 each way) and how far away; `None` behind the viewer.
    pub fn project(&self, p: Vec3) -> Option<([f64; 2], f64)> {
        let [x, y, z] = self.view.apply(p);
        let k = match self.perspective {
            true if z <= 1e-3 => return None,
            true => self.focal / z,
            false => self.focal,
        };
        Some(([x * k / self.size.0 + 0.5, y * k / self.size.1 + 0.5], z))
    }

    /// Pixels on a canvas of the sequence's size per unit across at distance `z`.
    pub(crate) fn zoom(&self, z: f64) -> f64 {
        if self.perspective { self.focal / z } else { self.focal }
    }

    /// The map from the canvas (0..1) to a picture of `base` pixels at `pose` (0..1), with that a point is in front of the
    /// viewer when the last row is above zero, and how far away its middle is. `None` when it is seen edge-on.
    pub fn pin(&self, pose: &Pose, base: (f32, f32)) -> Option<([f32; 9], f32)> {
        let seen = pose.within(&self.view);
        let (bw, bh) = (base.0 as f64, base.1 as f64);
        // Columns: picture x, picture y, picture origin (its top left corner).
        let across = seen.axis(0).map(|v| v * bw);
        let down = seen.axis(1).map(|v| v * bh);
        let corner = seen.apply([-bw / 2.0, -bh / 2.0, 0.0]);
        let row = |i: usize| [across[i], down[i], corner[i]];
        let depth = if self.perspective { row(2) } else { [0.0, 0.0, 1.0] };
        let on_canvas = |i: usize, size: f64| {
            let r = row(i);
            std::array::from_fn::<f64, 3, _>(|c| r[c] * self.focal / size + depth[c] / 2.0)
        };
        let m = [on_canvas(0, self.size.0), on_canvas(1, self.size.1), depth];
        let pin = inverse_map(&std::array::from_fn(|i| m[i / 3][i % 3]))?;
        Some((pin.map(|v| v as f32), seen.at()[2] as f32))
    }
}

/// The lights at `frame`; `None` when there are none, and pictures keep their own brightness.
pub fn lights(project: &Project, seq: &Sequence, frame: i64) -> Option<Vec<Light>> {
    let light = |c: &Clip| {
        let p = |prop| seq.param(c, prop, frame) as f32;
        let pose = unscaled(&seq.pose(c, frame));
        let k = p(Prop::Intensity) / 100.0 * p(Prop::Opacity) / 100.0;
        let [r, g, b, _] = c.fill.unwrap_or([255; 4]);
        let half = p(Prop::Cone).to_radians() / 2.0;
        Light {
            kind: c.layer.light,
            at: pose.at().map(|v| v as f32),
            to: pose.axis(2).map(|v| v as f32),
            colour: [r, g, b].map(|v| v as f32 / 255.0 * k),
            reach: p(Prop::Reach),
            cone: ((half * (1.0 - p(Prop::ConeSoft) / 100.0)).cos(), half.cos()),
        }
    };
    let all: Vec<_> = showing(project, seq, frame, |s| *s == AssetSource::Light {})
        .take(MAX_LIGHTS)
        .map(light)
        .collect();
    (!all.is_empty()).then_some(all)
}

/// The size `c`'s picture has on the canvas before its transform: media and nested sequences keep their shape, the
/// rest fills the frame.
pub fn base_size(project: &Project, seq: &Sequence, c: &Clip) -> (f32, f32) {
    let (w, h) = (seq.width.max(1), seq.height.max(1));
    let size = match project.asset(c.asset).map(|a| &a.source) {
        Some(AssetSource::Media { info, .. }) => info.video.as_ref().map(|v| (v.width, v.height)),
        Some(AssetSource::Sequence { id }) => project.sequence(*id).map(|s| (s.width, s.height)),
        _ => None,
    };
    size.map_or((w as f32, h as f32), |(a, b)| fit(a, b, w, h))
}

/// Where a clip in space is on the canvas.
pub struct Placed {
    pub pin: [f32; 9],
    pub depth: f32,
    pub lit: Option<Lit>,
}

/// Puts `c` in space; `None` when nothing of it can be seen.
pub fn place(project: &Project, seq: &Sequence, c: &Clip, frame: i64) -> Option<Placed> {
    let camera = Camera::of(project, seq, frame);
    let pose = seq.pose(c, frame);
    let base = base_size(project, seq, c);
    let (pin, depth) = camera.pin(&pose, base)?;
    let lit = lights(project, seq, frame).map(|lights| {
        let (bw, bh) = (base.0 as f64, base.1 as f64);
        let z = unscaled(&pose).axis(2);
        let to_viewer: Vec3 = if camera.perspective {
            std::array::from_fn(|i| camera.pose.at()[i] - pose.at()[i])
        } else {
            camera.pose.axis(2).map(|v| -v)
        };
        let side = if dot(z, to_viewer) < 0.0 { -1.0 } else { 1.0 };
        Lit {
            corner: pose.apply([-bw / 2.0, -bh / 2.0, 0.0]).map(|v| v as f32),
            across: pose.axis(0).map(|v| (v * bw) as f32),
            down: pose.axis(1).map(|v| (v * bh) as f32),
            normal: z.map(|v| (v * side) as f32),
            lights,
        }
    });
    Some(Placed { pin, depth, lit })
}

/// Draws layers in space that follow each other in the stack from far to near.
// shortcut: whole layers are ordered by their middles, so pictures that cut through each other are drawn one over the
// other, and a transition between two depths can change their order; test depth per pixel when that is needed.
pub(crate) fn sort_by_depth(layers: &mut [Layer]) {
    for run in layers.chunk_by_mut(|a, b| a.depth.is_some() && b.depth.is_some()) {
        run.sort_by(|a, b| b.depth.unwrap_or(0.0).total_cmp(&a.depth.unwrap_or(0.0)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(pin: &[f32; 9], x: f32, y: f32) -> (f32, f32, bool) {
        let r = |i: usize| pin[i] * x + pin[i + 1] * y + pin[i + 2];
        (r(0) / r(6), r(3) / r(6), r(6) > 0.0)
    }

    #[test]
    fn a_plain_camera_changes_nothing_at_depth_zero() {
        let camera = Camera::new(Pose::HERE, PLAIN_ANGLE, 1.0, (1920, 1080));
        let flat = Camera::new(Pose::HERE, 0.0, 1.0, (1920, 1080));
        for c in [camera, flat] {
            let (pin, _) = c.pin(&Pose::HERE, (1920.0, 1080.0)).unwrap();
            for (x, y) in [(0.0, 0.0), (0.3, 0.8), (1.0, 1.0)] {
                let (u, v, front) = at(&pin, x, y);
                assert!((u - x).abs() < 1e-5 && (v - y).abs() < 1e-5 && front, "{u} {v}");
            }
        }
        // Twice as far away is half as large, but not without perspective.
        let away = -camera.pose.at()[2];
        let far = Pose::new([0.0, 0.0, away], [0.0; 3], 1.0);
        assert!((at(&camera.pin(&far, (1920.0, 1080.0)).unwrap().0, 0.25, 0.5).0).abs() < 1e-5);
        assert!((at(&flat.pin(&far, (1920.0, 1080.0)).unwrap().0, 0.25, 0.5).0 - 0.25).abs() < 1e-5);
    }

    #[test]
    fn pins_agree_with_projected_points_and_nothing_shows_behind_the_viewer() {
        let camera = Camera::new(
            Pose::new([50.0, -30.0, 20.0], [10.0, 25.0, 5.0], 1.0),
            55.0,
            1.3,
            (1280, 720),
        );
        let pose = Pose::new([-100.0, 60.0, 200.0], [40.0, -30.0, 15.0], 0.8);
        let base = (640.0, 360.0);
        let (pin, depth) = camera.pin(&pose, base).unwrap();
        for (u, v) in [(0.0, 0.0), (1.0, 0.0), (0.5, 0.5), (0.2, 0.9)] {
            let p = pose.apply([(u - 0.5) * base.0 as f64, (v - 0.5) * base.1 as f64, 0.0]);
            let ([x, y], z) = camera.project(p).unwrap();
            let (a, b, front) = at(&pin, x as f32, y as f32);
            assert!(
                (a - u as f32).abs() < 1e-3 && (b - v as f32).abs() < 1e-3 && front,
                "{a} {b} for {u} {v}"
            );
            if (u, v) == (0.5, 0.5) {
                assert!((z as f32 - depth).abs() < 0.1);
            }
        }
        let behind = Pose::new([0.0, 0.0, -100_000.0], [0.0; 3], 1.0);
        let (pin, _) = Camera::new(Pose::HERE, 40.0, 1.0, (1280, 720))
            .pin(&behind, base)
            .unwrap();
        assert!(!at(&pin, 0.5, 0.5).2);
        let edge_on = Pose::new([0.0; 3], [0.0, 90.0, 0.0], 1.0);
        assert!(
            Camera::new(Pose::HERE, 40.0, 1.0, (1280, 720))
                .pin(&edge_on, base)
                .is_none()
        );
    }

    #[test]
    fn lights_shine_on_the_side_they_face() {
        let light = |kind| Light {
            kind,
            at: [0.0, 0.0, -100.0],
            to: [0.0, 0.0, 1.0],
            colour: [1.0, 0.5, 0.0],
            reach: 0.0,
            cone: (20f32.to_radians().cos(), 30f32.to_radians().cos()),
        };
        let lit = |l, normal| Lit {
            corner: [-100.0, -100.0, 0.0],
            across: [200.0, 0.0, 0.0],
            down: [0.0, 200.0, 0.0],
            normal,
            lights: vec![l],
        };
        let (front, back) = ([0.0, 0.0, -1.0], [0.0, 0.0, 1.0]);
        for kind in LightKind::ALL {
            assert_eq!(lit(light(kind), front).at(0.5, 0.5), [1.0, 0.5, 0.0], "{kind:?}");
            let dark = if kind == LightKind::Ambient { 1.0 } else { 0.0 };
            assert_eq!(lit(light(kind), back).at(0.5, 0.5)[0], dark, "{kind:?}");
        }
        // 45° away: less from a point, nothing outside the cone, the same from the sun.
        let side = |kind| lit(light(kind), front).at(1.0, 0.5)[0];
        assert!((side(LightKind::Point) - 0.5f32.sqrt()).abs() < 1e-3);
        assert_eq!((side(LightKind::Spot), side(LightKind::Sun)), (0.0, 1.0));
        let near = Light {
            reach: 200.0,
            ..light(LightKind::Point)
        };
        assert_eq!(lit(near, front).at(0.5, 0.5)[0], 0.25);
    }
}
