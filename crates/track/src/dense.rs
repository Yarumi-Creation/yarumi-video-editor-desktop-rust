//! Optical flow: how every place of one picture moves to the next, and pictures in between made from it. The flow is
//! TV-L1 (Zach, Pock, Bischof 2007): it follows brightness, keeps edges of motion and stands noise.

use crate::Grey;

/// Pictures are compared at most this wide: motion is smoother than what moves.
const WIDTH: usize = 384;
/// Below this no smaller size is made.
const LEAST: usize = 20;
const WARPS: usize = 4;
const STEPS: usize = 18;
/// Trust in brightness against smoothness, and the two step sizes of the method.
const LAMBDA: f32 = 0.15;
const THETA: f32 = 0.3;
const TAU: f32 = 0.25;
/// Blocks looked for at half that size, and how far each way.
const BLOCK: i64 = 8;
const REACH: i64 = 20;
/// Mean difference in brightness (0..255) after following the motion, above which two pictures do not belong together.
const CUT: f32 = 24.0;

/// Motion in pixels of a `w`×`h` picture, x and y after each other per place.
struct Field {
    w: usize,
    h: usize,
    px: Vec<[f32; 2]>,
}

impl Field {
    /// Between places, in 0..1 of the picture each way; the motion as such a fraction too.
    fn at(&self, u: f32, v: f32) -> [f32; 2] {
        let x = (u * self.w as f32 - 0.5).clamp(0.0, (self.w - 1) as f32);
        let y = (v * self.h as f32 - 0.5).clamp(0.0, (self.h - 1) as f32);
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let [a, b, c, d] = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| self.px[y * self.w + x]);
        let mix = |i: usize| (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy;
        [mix(0) / self.w as f32, mix(1) / self.h as f32]
    }

    /// The same motion at another size.
    fn sized(&self, w: usize, h: usize) -> Field {
        let place = |i: usize| ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
        let px = (0..w * h).map(|i| {
            let (x, y) = place(i);
            let [u, v] = self.at(x / w as f32, y / h as f32);
            [u * w as f32, v * h as f32]
        });
        Field { w, h, px: px.collect() }
    }

    /// Each place the middle value of its nine neighbours: single wrong ones disappear.
    fn median(&mut self) {
        let old = std::mem::take(&mut self.px);
        let near = |x: usize, y: usize, c: usize| {
            let mut v = [0.0f32; 9];
            for (k, v) in v.iter_mut().enumerate() {
                let x = (x + k % 3).saturating_sub(1).min(self.w - 1);
                let y = (y + k / 3).saturating_sub(1).min(self.h - 1);
                *v = old[y * self.w + x][c];
            }
            v.sort_by(f32::total_cmp);
            v[4]
        };
        self.px = (0..self.w * self.h)
            .map(|i| [near(i % self.w, i / self.w, 0), near(i % self.w, i / self.w, 1)])
            .collect();
    }
}

/// The brightness of RGBA pixels at a size for comparing.
fn small(rgba: &[u8], w: usize, h: usize) -> Grey {
    let sw = w.min(WIDTH);
    let sh = (h * sw).div_ceil(w).clamp(1, h);
    let mut px = Vec::with_capacity(sw * sh);
    for y in 0..sh {
        let rows = y * h / sh..((y + 1) * h / sh).max(y * h / sh + 1);
        for x in 0..sw {
            let columns = x * w / sw..((x + 1) * w / sw).max(x * w / sw + 1);
            let (mut sum, mut n) = (0.0, 0.0);
            for y in rows.clone() {
                for p in rgba[(y * w + columns.start) * 4..(y * w + columns.end) * 4]
                    .as_chunks::<4>()
                    .0
                {
                    sum += 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32;
                    n += 1.0;
                }
            }
            px.push(sum / n);
        }
    }
    Grey { w: sw, h: sh, px }
}

fn flow(a: &[Grey], b: &[Grey]) -> Field {
    let top = &a[a.len() - 1];
    let mut f = Field {
        w: top.w,
        h: top.h,
        px: vec![[0.0; 2]; top.w * top.h],
    };
    for (level, (a, b)) in a.iter().zip(b).enumerate().rev() {
        if (f.w, f.h) != (a.w, a.h) {
            f = f.sized(a.w, a.h);
        }
        if level == 1 {
            search(a, b, &mut f);
        }
        let mut p = vec![[0.0f32; 4]; a.w * a.h];
        for _ in 0..WARPS {
            refine(a, b, &mut f, &mut p);
            f.median();
        }
    }
    f
}

/// Small things with fine detail are gone in the smallest sizes, so their motion is looked for block by block, and
/// taken where it explains the picture far better than what is known.
fn search(a: &Grey, b: &Grey, f: &mut Field) {
    let (w, h) = (a.w as i64, a.h as i64);
    let known = f.px.clone();
    for (y, x) in (0..=h - BLOCK)
        .step_by(BLOCK as usize / 2)
        .flat_map(|y| (0..=w - BLOCK).step_by(BLOCK as usize / 2).map(move |x| (y, x)))
    {
        let inside = |dx: i64, dy: i64| x + dx >= 0 && y + dy >= 0 && x + dx + BLOCK <= w && y + dy + BLOCK <= h;
        let off = |dx: i64, dy: i64, most: f32| {
            let mut sum = 0.0;
            for j in 0..BLOCK {
                let p = &a.px[((y + j) * w + x) as usize..][..BLOCK as usize];
                let q = &b.px[((y + dy + j) * w + x + dx) as usize..][..BLOCK as usize];
                sum += p.iter().zip(q).map(|(p, q)| (p - q).abs()).sum::<f32>();
                if sum > most {
                    break;
                }
            }
            sum
        };
        let [u, v] = known[((y + BLOCK / 2) * w + x + BLOCK / 2) as usize];
        let (u, v) = (u.round() as i64, v.round() as i64);
        let now = if inside(u, v) { off(u, v, f32::MAX) } else { f32::MAX };
        // Already explained, or nothing to see here.
        if now < (BLOCK * BLOCK) as f32 * 3.0 {
            continue;
        }
        let mut best = (now * 0.5, None);
        for (dx, dy) in (-REACH..=REACH).flat_map(|dy| (-REACH..=REACH).map(move |dx| (dx, dy))) {
            if inside(dx, dy) {
                let o = off(dx, dy, best.0);
                if o < best.0 {
                    best = (o, Some([dx as f32, dy as f32]));
                }
            }
        }
        if let Some(d) = best.1 {
            for j in 0..BLOCK {
                f.px[((y + j) * w + x) as usize..][..BLOCK as usize].fill(d);
            }
        }
    }
}

/// One round of TV-L1 around the motion known so far; `p` is the method's own field, kept from round to round.
fn refine(a: &Grey, b: &Grey, f: &mut Field, p: &mut [[f32; 4]]) {
    let (w, h) = (a.w, a.h);
    // Brightness left to explain when nothing more moves, and how it changes with x and y.
    let known: Vec<[f32; 4]> = (0..w * h)
        .map(|i| {
            let [u, v] = f.px[i];
            let (x, y) = ((i % w) as f32 + u, (i / w) as f32 + v);
            let gx = (b.at(x + 1.0, y) - b.at(x - 1.0, y)) / 2.0;
            let gy = (b.at(x, y + 1.0) - b.at(x, y - 1.0)) / 2.0;
            [b.at(x, y) - gx * u - gy * v - a.px[i], gx, gy, gx * gx + gy * gy]
        })
        .collect();
    let reach = LAMBDA * THETA;
    for _ in 0..STEPS {
        for i in 0..w * h {
            let [rest, gx, gy, g] = known[i];
            let [u, v] = f.px[i];
            let off = rest + gx * u + gy * v;
            let k = if off < -reach * g {
                reach
            } else if off > reach * g {
                -reach
            } else if g > 1e-6 {
                -off / g
            } else {
                0.0
            };
            let left = if i % w > 0 { p[i - 1] } else { [0.0; 4] };
            let above = if i >= w { p[i - w] } else { [0.0; 4] };
            let here = p[i];
            f.px[i] = [
                u + k * gx + THETA * (here[0] - left[0] + here[1] - above[1]),
                v + k * gy + THETA * (here[2] - left[2] + here[3] - above[3]),
            ];
        }
        for (i, p) in p.iter_mut().enumerate() {
            let here = f.px[i];
            let right = if i % w + 1 < w { f.px[i + 1] } else { here };
            let below = if i + w < w * h { f.px[i + w] } else { here };
            for c in 0..2 {
                let (dx, dy) = (right[c] - here[c], below[c] - here[c]);
                let k = 1.0 + TAU / THETA * dx.hypot(dy);
                p[c * 2] = (p[c * 2] + TAU / THETA * dx) / k;
                p[c * 2 + 1] = (p[c * 2 + 1] + TAU / THETA * dy) / k;
            }
        }
    }
}

/// The motion between two pictures, both ways.
pub struct Flow {
    there: Field,
    back: Field,
    /// They do not show the same: a cut.
    pub cut: bool,
}

impl Flow {
    /// Between two RGBA pictures of the same size.
    pub fn new(a: &[u8], b: &[u8], w: usize, h: usize) -> Option<Flow> {
        if w < LEAST || h < LEAST || a.len() < w * h * 4 || b.len() < w * h * 4 {
            return None;
        }
        let sizes = |rgba: &[u8]| {
            let mut all = vec![small(rgba, w, h)];
            while all.last().is_some_and(|g| g.w.min(g.h) >= LEAST * 2) {
                all.push(all[all.len() - 1].half());
            }
            all
        };
        let (a, b) = (sizes(a), sizes(b));
        let (there, back) = std::thread::scope(|s| {
            let back = s.spawn(|| flow(&b, &a));
            (flow(&a, &b), back.join())
        });
        let back = back.ok()?;
        let off = |i: usize| {
            let ([u, v], w) = (there.px[i], there.w);
            (b[0].at((i % w) as f32 + u, (i / w) as f32 + v) - a[0].px[i]).abs()
        };
        let n = there.px.len();
        let cut = (0..n).map(off).sum::<f32>() / n as f32 > CUT;
        Some(Flow { there, back, cut })
    }

    /// The picture a share `t` of the way from `a` to `b`, which the flow was made from.
    pub fn between(&self, a: &[u8], b: &[u8], w: usize, h: usize, t: f32) -> Vec<u8> {
        if self.cut {
            return if t < 0.5 { a } else { b }.to_vec();
        }
        let mut out = vec![0u8; w * h * 4];
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(h);
        let rows = h.div_ceil(threads);
        std::thread::scope(|s| {
            for (k, part) in out.chunks_mut(rows * w * 4).enumerate() {
                s.spawn(move || {
                    for (i, px) in part.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                        let x = ((i % w) as f32 + 0.5) / w as f32;
                        let y = ((k * rows + i / w) as f32 + 0.5) / h as f32;
                        *px = self.pixel(a, b, (w, h), t, x, y);
                    }
                });
            }
        });
        out
    }

    fn pixel(&self, a: &[u8], b: &[u8], size: (usize, usize), t: f32, x: f32, y: f32) -> [u8; 4] {
        // What is at (x, y) at `t` came from a place in `a`; found by going back along the motion, twice.
        let from = |f: &Field, t: f32| {
            let [u, v] = f.at(x, y);
            let [u, v] = f.at(x - t * u, y - t * v);
            ([x - t * u, y - t * v], [x + (1.0 - t) * u, y + (1.0 - t) * v])
        };
        let (a1, b1) = from(&self.there, t);
        let (b2, a2) = from(&self.back, 1.0 - t);
        // Three answers: either motion, or none. The one whose two ends look alike counts most, so the edge of what
        // moves does not drag what is behind it along.
        let (mut sum, mut all) = ([0.0f32; 4], 0.0);
        for (at, bt) in [(a1, b1), (a2, b2), ([x, y], [x, y])] {
            let (p, q) = (sample(a, size, at), sample(b, size, bt));
            let off = (0..4).map(|i| (p[i] - q[i]).abs()).sum::<f32>();
            let share = 1.0 / (off + 4.0).powi(3);
            for i in 0..4 {
                sum[i] += (p[i] + (q[i] - p[i]) * t) * share;
            }
            all += share;
        }
        sum.map(|v| (v / all).round() as u8)
    }
}

fn sample(rgba: &[u8], (w, h): (usize, usize), [u, v]: [f32; 2]) -> [f32; 4] {
    let x = (u * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
    let y = (v * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let at = |x: usize, y: usize| &rgba[(y * w + x) * 4..][..4];
    let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
    std::array::from_fn(|i| {
        let top = a[i] as f32 * (1.0 - fx) + b[i] as f32 * fx;
        let low = c[i] as f32 * (1.0 - fx) + d[i] as f32 * fx;
        top * (1.0 - fy) + low * fy
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 320;
    const H: usize = 180;

    /// A textured wall with a textured square in front, moved by these.
    fn picture(wall: f32, square: (f32, f32)) -> Vec<u8> {
        // Noise that never repeats: with a regular pattern, motion by one repeat could not be told from none.
        let grain = |x: i64, y: i64| {
            let n = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)).wrapping_mul(1_274_126_177);
            ((n >> 13) & 255) as f32 / 255.0
        };
        let texture = |x: f32, y: f32| {
            let (x, y) = (x / 7.0, y / 7.0);
            let (x0, y0) = (x.floor(), y.floor());
            let (fx, fy) = (x - x0, y - y0);
            let at = |i: i64, j: i64| grain(x0 as i64 + i, y0 as i64 + j);
            (at(0, 0) * (1.0 - fx) + at(1, 0) * fx) * (1.0 - fy) + (at(0, 1) * (1.0 - fx) + at(1, 1) * fx) * fy
        };
        let mut out = Vec::new();
        for y in 0..H {
            for x in 0..W {
                let (sx, sy) = (x as f32 - 100.0 - square.0, y as f32 - 60.0 - square.1);
                let inside = (0.0..60.0).contains(&sx) && (0.0..60.0).contains(&sy);
                let px = if inside {
                    let v = texture(sx * 1.7 + 400.0, sy * 1.7);
                    [255.0, 120.0 * v, 40.0]
                } else {
                    let v = texture(x as f32 - wall, y as f32);
                    [60.0 * v, 200.0 * v, 220.0 * v]
                };
                out.extend(px.map(|v| v as u8));
                out.push(255);
            }
        }
        out
    }

    fn off(a: &[u8], b: &[u8]) -> f64 {
        a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / a.len() as f64
    }

    #[test]
    fn a_picture_in_between_is_where_things_would_be() {
        let (a, b) = (picture(0.0, (0.0, 0.0)), picture(6.0, (-14.0, 8.0)));
        let flow = Flow::new(&a, &b, W, H).unwrap();
        assert!(!flow.cut);
        for t in [0.25, 0.5, 0.75] {
            let real = picture(6.0 * t, (-14.0 * t, 8.0 * t));
            let made = flow.between(&a, &b, W, H, t);
            let faded: Vec<u8> = a
                .iter()
                .zip(&b)
                .map(|(a, b)| (*a as f32 + (*b as f32 - *a as f32) * t) as u8)
                .collect();
            let (made, faded) = (off(&made, &real), off(&faded, &real));
            eprintln!("at {t}: {made:.2} off, by fading {faded:.2}");
            assert!(made * 4.0 < faded, "{made} against {faded}");
        }
        // At the ends it is the picture itself.
        assert!(off(&flow.between(&a, &b, W, H, 0.0), &a) < 1.5);
    }

    #[test]
    fn a_cut_is_not_bent_into_the_next_shot() {
        let a = picture(0.0, (0.0, 0.0));
        let b: Vec<u8> = (0..W * H)
            .flat_map(|i| if i / W > 90 { [250; 4] } else { [10, 10, 10, 255] })
            .collect();
        let flow = Flow::new(&a, &b, W, H).unwrap();
        assert!(flow.cut);
        assert_eq!(flow.between(&a, &b, W, H, 0.4), a);
        assert!(Flow::new(&a, &b, 8, 8).is_none());
    }
}
