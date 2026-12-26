//! Draws a picture bent by puppet pins: a mesh over it whose corners were moved. This is the reference for
//! puppet.wgsl, which draws the same triangles.

use crate::Xform;
use yarumi_core::Rational;
use yarumi_media::VideoFrame;
use yarumi_timeline::Bend;

/// The mesh on the bent picture, which can be larger than the flat one so that nothing is cut off.
#[derive(Debug, Clone, PartialEq)]
pub struct Mesh {
    pub cells: (usize, usize),
    /// Where the corners are, 0..1 of the bent picture, row by row.
    pub at: Vec<[f32; 2]>,
    /// Size of the bent picture by that of the flat one.
    pub grown: f32,
}

/// Most a bent picture grows; what is bent further out is cut off.
const MAX_GROWN: f32 = 3.0;

impl Mesh {
    /// `fixed`: the picture has to keep its size.
    pub fn new(bend: &Bend, fixed: bool) -> Self {
        let mut at = bend.mesh();
        let far = at.iter().flatten().map(|v| (v - 0.5).abs() * 2.0).fold(1.0, f32::max);
        // In steps, so that the resolution does not change with every frame.
        let grown = if fixed { 1.0 } else { (far * 4.0).ceil() / 4.0 };
        let grown = grown.min(MAX_GROWN);
        for v in at.iter_mut().flatten() {
            *v = (*v - 0.5) / grown + 0.5;
        }
        Self {
            cells: bend.cells(),
            at,
            grown,
        }
    }

    /// Sizes in pixels of the flat and the bent picture, for a layer placed by `x` on a `w`×`h` canvas.
    pub fn sizes(&self, x: &Xform, w: u32, h: u32) -> [(u32, u32); 2] {
        // Like `decode_box`: at most four times the canvas.
        let flat = (x.scale / self.grown).clamp(1.0, 4.0 / self.grown);
        [flat, flat * self.grown].map(|s| ((w as f32 * s).round() as u32, (h as f32 * s).round() as u32))
    }

    /// Triangles as (place in the bent picture, place in the flat one), both 0..1.
    pub fn triangles(&self) -> impl Iterator<Item = [([f32; 2], [f32; 2]); 3]> + '_ {
        let (across, down) = self.cells;
        let cell = move |i: usize, j: usize| {
            let corner = move |n: usize| {
                let (i, j) = (i + (n & 1), j + (n >> 1));
                (
                    self.at[j * (across + 1) + i],
                    [i as f32 / across as f32, j as f32 / down as f32],
                )
            };
            [[0, 1, 2], [1, 3, 2]].map(|t| t.map(corner))
        };
        (0..down).flat_map(move |j| (0..across).flat_map(move |i| cell(i, j)))
    }
}

/// A pixel of `f` (straight alpha) between its neighbours, with the colour multiplied by alpha.
fn sample(f: &VideoFrame, u: f32, v: f32) -> [f32; 4] {
    let (x, y) = (u * f.width as f32 - 0.5, v * f.height as f32 - 0.5);
    let (x0, y0) = (x.floor(), y.floor());
    let mut out = [0.0; 4];
    for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        let share = (1.0 - (x - x0 - dx).abs()) * (1.0 - (y - y0 - dy).abs());
        let px = ((x0 + dx).max(0.0) as usize).min(f.width as usize - 1);
        let py = ((y0 + dy).max(0.0) as usize).min(f.height as usize - 1);
        let k = (py * f.width as usize + px) * 4;
        let a = f.rgba[k + 3] as f32 / 255.0;
        for (o, c) in out.iter_mut().zip([f.rgba[k], f.rgba[k + 1], f.rgba[k + 2], 255]) {
            *o += c as f32 / 255.0 * a * share;
        }
    }
    out
}

/// `f` bent by `mesh`, drawn on a transparent `w`×`h` picture.
pub(crate) fn draw(f: &VideoFrame, mesh: &Mesh, (w, h): (u32, u32)) -> VideoFrame {
    let mut px = vec![[0.0f32; 4]; w as usize * h as usize];
    for t in mesh.triangles() {
        let mut p = t.map(|(at, uv)| ([at[0] * w as f32, at[1] * h as f32], uv));
        let side =
            |a: [f32; 2], b: [f32; 2], c: [f32; 2]| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        // Bent over, its back is seen.
        if side(p[0].0, p[1].0, p[2].0) < 0.0 {
            p.swap(1, 2);
        }
        let [a, b, c] = p.map(|q| q.0);
        let whole = side(a, b, c);
        if whole <= 0.0 || !whole.is_finite() {
            continue;
        }
        let span = |n: usize, most: u32| {
            let v = [a[n], b[n], c[n]];
            let lo = v
                .iter()
                .copied()
                .fold(f32::MAX, f32::min)
                .floor()
                .clamp(0.0, most as f32);
            let hi = v
                .iter()
                .copied()
                .fold(f32::MIN, f32::max)
                .ceil()
                .clamp(0.0, most as f32);
            lo as u32..hi as u32
        };
        // A pixel on an edge belongs to the triangle below or to the right of it, as on the GPU.
        let first = |p: [f32; 2], q: [f32; 2]| q[1] < p[1] || (q[1] == p[1] && q[0] > p[0]);
        let edges = [(b, c), (c, a), (a, b)].map(|(p, q)| (p, q, first(p, q)));
        for y in span(1, h) {
            for x in span(0, w) {
                let at = [x as f32 + 0.5, y as f32 + 0.5];
                let part = edges.map(|(p, q, own)| (side(p, q, at), own));
                if part.iter().any(|(s, own)| *s < 0.0 || (*s == 0.0 && !own)) {
                    continue;
                }
                let part = part.map(|(s, _)| s / whole);
                let [u, v]: [f32; 2] =
                    std::array::from_fn(|n| p[0].1[n] * part[0] + p[1].1[n] * part[1] + p[2].1[n] * part[2]);
                let new = sample(f, u, v);
                let old = &mut px[y as usize * w as usize + x as usize];
                *old = std::array::from_fn(|n| new[n] + old[n] * (1.0 - new[3]));
            }
        }
    }
    let straight = |p: [f32; 4]| {
        let a = p[3].max(1e-6);
        [p[0] / a, p[1] / a, p[2] / a, p[3]].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
    };
    VideoFrame {
        width: w,
        height: h,
        rgba: px.into_iter().flat_map(straight).collect(),
        time: Rational::ZERO,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_moved_by_its_pins_is_the_same_picture_elsewhere() {
        let mut f = VideoFrame {
            width: 64,
            height: 32,
            rgba: vec![0; 64 * 32 * 4],
            time: Rational::ZERO,
        };
        for y in 10..20 {
            for x in 20..40 {
                let k = (y * 64 + x) * 4;
                f.rgba[k..k + 4].copy_from_slice(&[200, 100, 50, 255]);
            }
        }
        let bend = |dx: f32| Bend {
            pins: vec![([0.3, 0.3], [0.3 + dx, 0.3], None), ([0.6, 0.6], [0.6 + dx, 0.6], None)],
            aspect: 2.0,
            detail: 16,
        };
        let same = draw(&f, &Mesh::new(&bend(0.0), true), (64, 32));
        assert_eq!(same.rgba, f.rgba);
        // Eight pixels to the right, every pixel drawn once: no seams between the triangles.
        let moved = draw(&f, &Mesh::new(&bend(0.125), true), (64, 32));
        for y in 0..32 {
            for x in 8..64 {
                let (a, b) = ((y * 64 + x) * 4, (y * 64 + x - 8) * 4);
                let far = (0..4).any(|c| moved.rgba[a + c].abs_diff(f.rgba[b + c]) > 1);
                assert!(!far, "{x} {y}");
            }
        }
        // Bent out of the frame the picture grows, and the middle stays the middle.
        let m = Mesh::new(&bend(0.5), false);
        assert_eq!(m.grown, 2.0);
        assert_eq!(
            m.sizes(
                &Xform {
                    scale: 2.0,
                    ..Xform::IDENTITY
                },
                64,
                32
            ),
            [(64, 32), (128, 64)]
        );
        assert_eq!(
            m.sizes(
                &Xform {
                    scale: 8.0,
                    ..Xform::IDENTITY
                },
                64,
                32
            ),
            [(128, 64), (256, 128)]
        );
    }
}
