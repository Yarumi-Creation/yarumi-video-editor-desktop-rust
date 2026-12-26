//! 2D motion tracking by looking at pictures: points by matching the pattern around them, regions by following
//! many small features and fitting one motion to them. Positions are pixels of the pictures given; nothing is
//! reported without a score of how well it matched.

mod dense;

pub use dense::Flow;
use std::rc::Rc;

pub type Point = [f32; 2];

/// One brightness channel.
#[derive(Clone)]
struct Grey {
    w: usize,
    h: usize,
    px: Vec<f32>,
}

impl Grey {
    /// Between pixels; beyond the border its colour continues.
    fn at(&self, x: f32, y: f32) -> f32 {
        let x = x.clamp(0.0, (self.w - 1) as f32);
        let y = y.clamp(0.0, (self.h - 1) as f32);
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let row = |y: usize| self.px[y * self.w + x0] * (1.0 - fx) + self.px[y * self.w + x1] * fx;
        row(y0) * (1.0 - fy) + row(y1) * fy
    }

    fn inside(&self, p: Point) -> bool {
        p[0] >= 0.0 && p[1] >= 0.0 && p[0] <= (self.w - 1) as f32 && p[1] <= (self.h - 1) as f32
    }

    /// Half the size, each pixel the mean of four.
    fn half(&self) -> Grey {
        let (w, h) = ((self.w / 2).max(1), (self.h / 2).max(1));
        let get = |x: usize, y: usize| self.px[y.min(self.h - 1) * self.w + x.min(self.w - 1)];
        let mean = |x: usize, y: usize| {
            (get(x * 2, y * 2) + get(x * 2 + 1, y * 2) + get(x * 2, y * 2 + 1) + get(x * 2 + 1, y * 2 + 1)) / 4.0
        };
        let px = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .map(|(x, y)| mean(x, y))
            .collect();
        Grey { w, h, px }
    }
}

/// A picture ready to be tracked: its brightness at full, half, quarter… size.
pub struct Frame {
    levels: Vec<Grey>,
}

impl Frame {
    /// From RGBA pixels. `None` when the picture is too small or its data too short.
    pub fn new(rgba: &[u8], w: usize, h: usize) -> Option<Frame> {
        if w < 16 || h < 16 || rgba.len() < w * h * 4 {
            return None;
        }
        let luma = |p: &[u8; 4]| 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32;
        let px = rgba.as_chunks::<4>().0[..w * h].iter().map(luma).collect();
        let mut levels = vec![Grey { w, h, px }];
        while let Some(last) = levels.last().filter(|g| g.w.min(g.h) >= 48 && levels.len() < 5) {
            levels.push(last.half());
        }
        Some(Frame { levels })
    }

    pub fn size(&self) -> (usize, usize) {
        (self.levels[0].w, self.levels[0].h)
    }
}

/// Position on level `l` of a full-size position: pixel centres of a halved picture lie between those before.
fn down(p: Point, l: usize) -> Point {
    let s = (1 << l) as f32;
    p.map(|v| (v + 0.5) / s - 0.5)
}

fn up(p: Point, l: usize) -> Point {
    let s = (1 << l) as f32;
    p.map(|v| (v + 0.5) * s - 0.5)
}

/// The square of side 2r+1 around `p`, without its mean and with length 1; `None` where it is flat.
fn patch(g: &Grey, p: Point, r: i32) -> Option<Vec<f32>> {
    let around = move || (-r..=r).flat_map(move |y| (-r..=r).map(move |x| (x as f32, y as f32)));
    let mut v: Vec<f32> = around().map(|(x, y)| g.at(p[0] + x, p[1] + y)).collect();
    let mean = v.iter().sum::<f32>() / v.len() as f32;
    v.iter_mut().for_each(|x| *x -= mean);
    let len = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    // About half a brightness step per pixel: noise, not a pattern.
    if len < 0.5 * (2 * r + 1) as f32 {
        return None;
    }
    v.iter_mut().for_each(|x| *x /= len);
    Some(v)
}

/// How alike two patches are: 1 the same up to brightness and contrast, 0 unrelated.
fn alike(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// Lucas–Kanade: moves `q` in `b` until the window around it looks like the one around `p` in `a`, whatever
/// the difference in brightness. `None` when the window has no texture or `q` runs away.
fn refine(a: &Grey, p: Point, b: &Grey, mut q: Point, r: i32) -> Option<Point> {
    let n = ((2 * r + 1) * (2 * r + 1)) as f32;
    let around = move || (-r..=r).flat_map(move |y| (-r..=r).map(move |x| (x as f32, y as f32)));
    let mut window = Vec::with_capacity(n as usize);
    let (mut mg, mut mv) = ([0.0f32; 2], 0.0f32);
    for (x, y) in around() {
        let (x, y) = (p[0] + x, p[1] + y);
        let g = [
            (a.at(x + 1.0, y) - a.at(x - 1.0, y)) / 2.0,
            (a.at(x, y + 1.0) - a.at(x, y - 1.0)) / 2.0,
        ];
        let v = a.at(x, y);
        mg = [mg[0] + g[0] / n, mg[1] + g[1] / n];
        mv += v / n;
        window.push((g, v));
    }
    for (g, v) in &mut window {
        *g = [g[0] - mg[0], g[1] - mg[1]];
        *v -= mv;
    }
    let sum = |f: &dyn Fn(Point) -> f32| window.iter().map(|(g, _)| f(*g)).sum::<f32>();
    let (xx, xy, yy) = (sum(&|g| g[0] * g[0]), sum(&|g| g[0] * g[1]), sum(&|g| g[1] * g[1]));
    let det = xx * yy - xy * xy;
    if weakest(xx, xy, yy) < 0.5 * n / 10.0 {
        return None;
    }
    let start = q;
    for _ in 0..30 {
        let seen: Vec<f32> = around().map(|(x, y)| b.at(q[0] + x, q[1] + y)).collect();
        let mean = seen.iter().sum::<f32>() / n;
        let (mut ex, mut ey) = (0.0, 0.0);
        for ((g, v), s) in window.iter().zip(&seen) {
            let e = v - (s - mean);
            ex += e * g[0];
            ey += e * g[1];
        }
        let step = [(yy * ex - xy * ey) / det, (xx * ey - xy * ex) / det];
        q = [q[0] + step[0], q[1] + step[1]];
        let far = (q[0] - start[0]).hypot(q[1] - start[1]) > r as f32 * 1.5;
        if !q[0].is_finite() || !q[1].is_finite() || far {
            return None;
        }
        if step[0].hypot(step[1]) < 0.005 {
            break;
        }
    }
    Some(q)
}

/// The smaller eigenvalue of a window's gradient matrix: high at corners, low along edges and on flat areas.
fn weakest(xx: f32, xy: f32, yy: f32) -> f32 {
    (xx + yy) / 2.0 - (((xx - yy) / 2.0).powi(2) + xy * xy).sqrt()
}

/// Where something was found and how well it matched, 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Found {
    pub at: Point,
    pub score: f32,
}

/// Follows the pattern around one point from picture to picture.
pub struct PointTracker {
    /// Picture and place the pattern is taken from.
    reference: Rc<Frame>,
    origin: Point,
    at: Point,
    /// Movement in the last step, to look where the point should be next.
    speed: Point,
    /// Half the pattern's side, and how far from the expected place to look.
    pattern: i32,
    search: f32,
}

impl PointTracker {
    /// Below this score the point counts as lost.
    pub const LOST: f32 = 0.7;
    /// Below this the pattern has changed enough to take a fresh one.
    const STALE: f32 = 0.9;

    /// `None` when there is nothing to recognise around `at`.
    pub fn new(frame: &Rc<Frame>, at: Point, pattern: f32, search: f32) -> Option<Self> {
        let pattern = pattern.clamp(4.0, 100.0) as i32;
        let g = &frame.levels[0];
        patch(g, at, pattern).filter(|_| g.inside(at))?;
        Some(Self {
            reference: frame.clone(),
            origin: at,
            at,
            speed: [0.0; 2],
            pattern,
            search: search.clamp(2.0, 400.0),
        })
    }

    /// The point in the next picture, or `None` when it is lost; the tracker then stays where it was.
    pub fn step(&mut self, frame: &Rc<Frame>) -> Option<Found> {
        let guess = [self.at[0] + self.speed[0], self.at[1] + self.speed[1]];
        let guess = if frame.levels[0].inside(guess) { guess } else { self.at };
        let found = self.look(frame, guess)?;
        self.speed = [found.at[0] - self.at[0], found.at[1] - self.at[1]];
        self.at = found.at;
        if found.score < Self::STALE {
            self.reference = frame.clone();
            self.origin = found.at;
        }
        Some(found)
    }

    fn look(&self, frame: &Frame, guess: Point) -> Option<Found> {
        // The coarsest size where the pattern still has some pixels and the search is short.
        let levels = frame.levels.len().min(self.reference.levels.len());
        let top = (0..levels)
            .rev()
            .find(|l| self.pattern >> l >= 4)
            .unwrap_or(0)
            .min((self.search / 6.0).max(1.0).log2() as usize);
        let mut q = down(guess, top);
        for l in (0..=top).rev() {
            let (a, b) = (&self.reference.levels[l], &frame.levels[l]);
            let r = (self.pattern >> l).max(4);
            let wanted = patch(a, down(self.origin, l), r)?;
            let reach = if l == top {
                (self.search / (1 << l) as f32).ceil() as i32
            } else {
                2
            };
            let mut best = (f32::MIN, q);
            for y in -reach..=reach {
                for x in -reach..=reach {
                    let c = [q[0] + x as f32, q[1] + y as f32];
                    if let Some(p) = patch(b, c, r).filter(|_| b.inside(c)) {
                        let s = alike(&wanted, &p);
                        if s > best.0 {
                            best = (s, c);
                        }
                    }
                }
            }
            if best.0 == f32::MIN {
                return None;
            }
            q = if l > 0 { down(up(best.1, l), l - 1) } else { best.1 };
        }
        let (a, b) = (&self.reference.levels[0], &frame.levels[0]);
        let q = refine(a, self.origin, b, q, self.pattern).unwrap_or(q);
        let score = alike(&patch(a, self.origin, self.pattern)?, &patch(b, q, self.pattern)?);
        (score >= Self::LOST && b.inside(q)).then_some(Found { at: q, score })
    }
}

/// Which movements a region can make.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    /// Moving only.
    Shift,
    /// Moving, turning and growing.
    Similar,
    /// A flat surface seen in perspective.
    Planar,
}

/// A movement as a 3×3 matrix over (x, y, 1), last entry 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion(pub [f64; 9]);

impl Motion {
    pub const STILL: Motion = Motion([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);

    pub fn apply(&self, p: Point) -> Point {
        let (m, x, y) = (&self.0, p[0] as f64, p[1] as f64);
        let w = m[6] * x + m[7] * y + m[8];
        [
            ((m[0] * x + m[1] * y + m[2]) / w) as f32,
            ((m[3] * x + m[4] * y + m[5]) / w) as f32,
        ]
    }

    /// First `self`, then `next`.
    pub fn then(&self, next: &Motion) -> Motion {
        let mut m = [0.0; 9];
        for (i, v) in m.iter_mut().enumerate() {
            *v = (0..3).map(|k| next.0[i / 3 * 3 + k] * self.0[k * 3 + i % 3]).sum();
        }
        let w = m[8];
        Motion(m.map(|v| v / w))
    }

    /// The movement that takes each first point nearest to its second one; `None` when they do not settle it.
    pub fn fit(pairs: &[(Point, Point)], model: Model) -> Option<Motion> {
        if pairs.is_empty() {
            return None;
        }
        // Around their middle and near 1 in size, or the equations lose precision.
        let n = pairs.len() as f64;
        let mean = |f: &dyn Fn(&(Point, Point)) -> Point| {
            let s = pairs
                .iter()
                .map(f)
                .fold([0.0; 2], |s, p| [s[0] + p[0] as f64, s[1] + p[1] as f64]);
            s.map(|v| v / n)
        };
        let (ma, mb) = (mean(&|p| p.0), mean(&|p| p.1));
        if model == Model::Shift {
            return Some(Motion([
                1.0,
                0.0,
                mb[0] - ma[0],
                0.0,
                1.0,
                mb[1] - ma[1],
                0.0,
                0.0,
                1.0,
            ]));
        }
        let spread = |a: Point, m: [f64; 2]| (a[0] as f64 - m[0]).hypot(a[1] as f64 - m[1]);
        let scale = pairs.iter().map(|p| spread(p.0, ma)).sum::<f64>() / n;
        if scale < 1e-3 {
            return None;
        }
        let norm = |p: Point, m: [f64; 2]| [(p[0] as f64 - m[0]) / scale, (p[1] as f64 - m[1]) / scale];
        let pairs = pairs.iter().map(|(a, b)| (norm(*a, ma), norm(*b, mb)));
        let m = if model == Model::Similar {
            // x' = c x - s y + tx, y' = s x + c y + ty
            let x =
                least_squares::<4>(pairs.flat_map(|([x, y], [u, v])| [([x, -y, 1.0, 0.0], u), ([y, x, 0.0, 1.0], v)]))?;
            [x[0], -x[1], x[2], x[1], x[0], x[3], 0.0, 0.0, 1.0]
        } else {
            let x = least_squares::<8>(pairs.flat_map(|([x, y], [u, v])| {
                [
                    ([x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y], u),
                    ([0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y], v),
                ]
            }))?;
            [x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7], 1.0]
        };
        let into = Motion([
            1.0 / scale,
            0.0,
            -ma[0] / scale,
            0.0,
            1.0 / scale,
            -ma[1] / scale,
            0.0,
            0.0,
            1.0,
        ]);
        let back = Motion([scale, 0.0, mb[0], 0.0, scale, mb[1], 0.0, 0.0, 1.0]);
        let m = into.then(&Motion(m)).then(&back);
        m.0.iter().all(|v| v.is_finite()).then_some(m)
    }
}

/// Solves an overdetermined linear system through its normal equations.
fn least_squares<const N: usize>(rows: impl Iterator<Item = ([f64; N], f64)>) -> Option<[f64; N]> {
    let mut a = [[0.0; N]; N];
    let mut b = [0.0; N];
    for (r, y) in rows {
        for i in 0..N {
            for j in 0..N {
                a[i][j] += r[i] * r[j];
            }
            b[i] += r[i] * y;
        }
    }
    for i in 0..N {
        let p = (i..N).max_by(|x, y| a[*x][i].abs().total_cmp(&a[*y][i].abs()))?;
        if a[p][i].abs() < 1e-9 {
            return None;
        }
        a.swap(i, p);
        b.swap(i, p);
        for k in 0..N {
            if k != i {
                let f = a[k][i] / a[i][i];
                let pivot = a[i];
                a[k].iter_mut().zip(pivot).for_each(|(v, p)| *v -= f * p);
                b[k] -= f * b[i];
            }
        }
    }
    Some(std::array::from_fn(|i| b[i] / a[i][i]))
}

/// Whether `p` lies in the polygon.
pub fn within(p: Point, poly: &[Point]) -> bool {
    let mut inside = false;
    for (i, a) in poly.iter().enumerate() {
        let b = poly[(i + 1) % poly.len()];
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
    }
    inside
}

/// Half the side of the window around a feature.
const WINDOW: i32 = 7;

/// The best corners to follow inside `region`, spread over it: at most one per cell of a 12×12 grid.
fn features(g: &Grey, region: &[Point]) -> Vec<Point> {
    let lo = |c: usize| region.iter().map(|p| p[c]).fold(f32::MAX, f32::min).max(2.0);
    let hi = |c: usize, end: usize| {
        region
            .iter()
            .map(|p| p[c])
            .fold(f32::MIN, f32::max)
            .min(end as f32 - 3.0)
    };
    let (l, t, r, b) = (lo(0), lo(1), hi(0, g.w), hi(1, g.h));
    if r - l < 4.0 || b - t < 4.0 {
        return Vec::new();
    }
    let step = (((r - l) * (b - t)).sqrt() / 150.0).max(1.0);
    let mut best = vec![(0.0f32, [0.0f32; 2]); 144];
    let mut y = t;
    while y <= b {
        let mut x = l;
        while x <= r {
            if within([x, y], region) {
                let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
                for j in -2..=2 {
                    for i in -2..=2 {
                        let (px, py) = (x + i as f32, y + j as f32);
                        let dx = (g.at(px + 1.0, py) - g.at(px - 1.0, py)) / 2.0;
                        let dy = (g.at(px, py + 1.0) - g.at(px, py - 1.0)) / 2.0;
                        xx += dx * dx;
                        xy += dx * dy;
                        yy += dy * dy;
                    }
                }
                let cell = |v: f32, a: f32, b: f32| (((v - a) / (b - a) * 12.0) as usize).min(11);
                let c = &mut best[cell(y, t, b) * 12 + cell(x, l, r)];
                let s = weakest(xx, xy, yy);
                if s > c.0 {
                    *c = (s, [x, y]);
                }
            }
            x += step;
        }
        y += step;
    }
    let top = best.iter().map(|c| c.0).fold(0.0, f32::max);
    best.retain(|c| c.0 > (top * 0.01).max(25.0));
    best.into_iter().map(|c| c.1).collect()
}

/// A feature of `a` found in `b`, starting from the smallest size.
fn flow(a: &Frame, p: Point, b: &Frame, guess: Point) -> Option<Point> {
    let top = a.levels.len().min(b.levels.len()) - 1;
    let mut q = down(guess, top);
    for l in (0..=top).rev() {
        // A small size may lack texture; the next one tries again.
        match refine(&a.levels[l], down(p, l), &b.levels[l], q, WINDOW) {
            Some(r) => q = r,
            None if l == 0 => return None,
            None => {}
        }
        if l > 0 {
            q = down(up(q, l), l - 1);
        }
    }
    // It has to look like what it is said to be.
    let same = alike(&patch(&a.levels[0], p, WINDOW)?, &patch(&b.levels[0], q, WINDOW)?);
    (same > 0.8 && b.levels[0].inside(q)).then_some(q)
}

/// How a region moved between two pictures.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegionMotion {
    pub motion: Motion,
    /// Share of the followed features that agree with it.
    pub score: f32,
    /// How many agree.
    pub features: usize,
}

/// The movement of what is inside `region` from picture `a` to `b`. Features that move differently, such as
/// something passing in front, are left out as long as they are the minority. `guess` is about where to look.
/// `None` when too few agree.
pub fn region_motion(a: &Frame, b: &Frame, region: &[Point], model: Model, guess: &Motion) -> Option<RegionMotion> {
    // Pixels off the common movement that still count as agreeing.
    const NEAR: f32 = 1.5;
    let starts = features(&a.levels[0], region);
    let mut pairs = Vec::new();
    for p in &starts {
        // Followed back again it must arrive where it began.
        if let Some(q) = flow(a, *p, b, guess.apply(*p))
            && let Some(r) = flow(b, q, a, *p)
            && (r[0] - p[0]).hypot(r[1] - p[1]) < 0.7
        {
            pairs.push((*p, q));
        }
    }
    let need = match model {
        Model::Shift => 1,
        Model::Similar => 2,
        Model::Planar => 4,
    };
    if pairs.len() < need.max(3) * 2 {
        return None;
    }
    let fits = |m: &Motion, (p, q): &(Point, Point)| {
        let r = m.apply(*p);
        (r[0] - q[0]).hypot(r[1] - q[1]) < NEAR
    };
    let agreeing = |m: &Motion| pairs.iter().filter(|p| fits(m, p)).copied().collect::<Vec<_>>();
    // Movements through a few features at a time; a fixed sequence of numbers, so results repeat.
    let mut seed = 0x2545_f491u32;
    let mut best: Vec<(Point, Point)> = Vec::new();
    for _ in 0..200 {
        let few: Vec<_> = (0..need)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                pairs[seed as usize % pairs.len()]
            })
            .collect();
        if let Some(m) = Motion::fit(&few, model) {
            let set = agreeing(&m);
            if set.len() > best.len() {
                best = set;
            }
        }
    }
    for _ in 0..3 {
        best = agreeing(&Motion::fit(&best, model)?);
    }
    let motion = Motion::fit(&best, model)?;
    let score = best.len() as f32 / starts.len() as f32;
    (best.len() >= need.max(3) * 2 && score >= 0.3).then_some(RegionMotion {
        motion,
        score,
        features: best.len(),
    })
}

/// Follows a region from picture to picture.
pub struct RegionTracker {
    /// Picture the region is compared with, so small errors do not add up, and the region there.
    reference: Rc<Frame>,
    region: Vec<Point>,
    last: Rc<Frame>,
    /// Movement from `reference` to `last`.
    moved: Motion,
    model: Model,
}

impl RegionTracker {
    /// `None` when there is too little to recognise in the region.
    pub fn new(frame: &Rc<Frame>, region: &[Point], model: Model) -> Option<Self> {
        (features(&frame.levels[0], region).len() >= 8).then(|| Self {
            reference: frame.clone(),
            region: region.to_vec(),
            last: frame.clone(),
            moved: Motion::STILL,
            model,
        })
    }

    /// The region's corners in the next picture and the share of features that agree, or `None` when it is lost.
    pub fn step(&mut self, frame: &Rc<Frame>) -> Option<(Vec<Point>, f32)> {
        let now = self.corners();
        let step = region_motion(&self.last, frame, &now, self.model, &Motion::STILL)?;
        let about = self.moved.then(&step.motion);
        let whole = region_motion(&self.reference, frame, &self.region, self.model, &about);
        let score = match whole.filter(|m| m.score > 0.5) {
            Some(m) => {
                self.moved = m.motion;
                m.score
            }
            None => {
                // It looks too different from there by now: go on from here.
                self.moved = about;
                self.region = self.corners();
                self.reference = frame.clone();
                self.moved = Motion::STILL;
                step.score
            }
        };
        self.last = frame.clone();
        Some((self.corners(), score))
    }

    fn corners(&self) -> Vec<Point> {
        self.region.iter().map(|p| self.moved.apply(*p)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 320;
    const H: usize = 180;

    /// Smooth but irregular brightness everywhere on the plane.
    fn texture(x: f32, y: f32) -> f32 {
        let wave = |a: f32, b: f32, c: f32| (x * a + y * b + c).sin();
        let v = wave(0.31, 0.11, 0.0) + wave(-0.17, 0.29, 1.0) + wave(0.07, -0.23, 2.0) + wave(0.41, 0.37, 4.0);
        128.0 + v * 28.0
    }

    /// The texture moved by `m`, darker by `dim`, with noise and an unmoving square of another pattern.
    fn picture(m: &Motion, dim: f32, square: Option<[f32; 3]>) -> Rc<Frame> {
        // The inverse, found by fitting it to the corners.
        let corners = [[0.0, 0.0], [W as f32, 0.0], [W as f32, H as f32], [0.0, H as f32]];
        let back = Motion::fit(&corners.map(|c| (m.apply(c), c)), Model::Planar).unwrap();
        let mut noise = 12345u32;
        let mut out = Vec::new();
        for y in 0..H {
            for x in 0..W {
                let p = [x as f32, y as f32];
                let q = back.apply(p);
                let mut v = texture(q[0], q[1]) * dim;
                if let Some([sx, sy, s]) = square
                    && (p[0] - sx).abs() < s
                    && (p[1] - sy).abs() < s
                {
                    v = texture(p[1] * 1.3 + 900.0, p[0] * 1.7);
                }
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                v += (noise >> 24) as f32 / 64.0 - 2.0;
                let v = v.clamp(0.0, 255.0) as u8;
                out.extend([v, v, v, 255]);
            }
        }
        Rc::new(Frame::new(&out, W, H).unwrap())
    }

    fn similar(angle: f32, scale: f32, dx: f32, dy: f32) -> Motion {
        let (s, c) = angle.to_radians().sin_cos();
        let about = |x: f32, y: f32| {
            let (x, y) = (x - 160.0, y - 90.0);
            [
                160.0 + dx + scale * (x * c - y * s),
                90.0 + dy + scale * (x * s + y * c),
            ]
        };
        let ps = [[0.0, 0.0], [300.0, 10.0], [20.0, 170.0]];
        Motion::fit(&ps.map(|p| (p, about(p[0], p[1]))), Model::Similar).unwrap()
    }

    fn off(a: Point, b: Point) -> f32 {
        (a[0] - b[0]).hypot(a[1] - b[1])
    }

    #[test]
    fn a_point_is_followed_to_a_tenth_of_a_pixel() {
        let start = [120.0, 80.0];
        let first = picture(&Motion::STILL, 1.0, None);
        let mut t = PointTracker::new(&first, start, 12.0, 30.0).unwrap();
        // Speeding up to 6 pixels a frame while turning, growing and getting darker.
        let mut dx = 0.0;
        for i in 1..=20 {
            let k = i as f32;
            dx += (k * 0.6).min(6.0);
            let m = similar(k * 0.4, 1.0 + k * 0.004, dx, k * 0.7);
            let got = t.step(&picture(&m, 1.0 - k * 0.015, None)).expect("still visible");
            assert!(
                off(got.at, m.apply(start)) < 0.35,
                "frame {i}: {:?} not {:?}",
                got.at,
                m.apply(start)
            );
            assert!(got.score > 0.85);
        }
        let shift = Motion([1.0, 0.0, 3.4, 0.0, 1.0, -2.3, 0.0, 0.0, 1.0]);
        let mut t = PointTracker::new(&first, start, 12.0, 30.0).unwrap();
        let got = t.step(&picture(&shift, 1.0, None)).unwrap();
        assert!(off(got.at, shift.apply(start)) < 0.1, "{:?}", got.at);
    }

    #[test]
    fn a_hidden_point_is_lost_and_a_flat_one_refused() {
        let first = picture(&Motion::STILL, 1.0, None);
        let mut t = PointTracker::new(&first, [120.0, 80.0], 12.0, 10.0).unwrap();
        assert_eq!(t.step(&picture(&Motion::STILL, 1.0, Some([120.0, 80.0, 40.0]))), None);
        // It waits there and goes on when it is seen again.
        let back = t.step(&first).unwrap();
        assert!(off(back.at, [120.0, 80.0]) < 0.05 && back.score > 0.99);
        let flat = Rc::new(Frame::new(&vec![90; W * H * 4], W, H).unwrap());
        assert!(PointTracker::new(&flat, [120.0, 80.0], 12.0, 10.0).is_none());
        assert!(PointTracker::new(&first, [-5.0, 80.0], 12.0, 10.0).is_none());
        assert_eq!(
            region_motion(
                &flat,
                &flat,
                &[[0.0, 0.0], [300.0, 0.0], [300.0, 170.0]],
                Model::Planar,
                &Motion::STILL
            ),
            None
        );
    }

    #[test]
    fn a_region_moves_as_a_plane_and_ignores_what_passes_in_front() {
        let quad = [[60.0, 40.0], [260.0, 40.0], [260.0, 140.0], [60.0, 140.0]];
        let first = picture(&Motion::STILL, 1.0, None);
        let to = [[66.0, 43.0], [262.0, 36.0], [257.0, 146.0], [58.0, 138.0]];
        let truth = Motion::fit(&std::array::from_fn::<_, 4, _>(|i| (quad[i], to[i])), Model::Planar).unwrap();
        for square in [None, Some([120.0, 90.0, 28.0])] {
            let got = region_motion(
                &first,
                &picture(&truth, 0.9, square),
                &quad,
                Model::Planar,
                &Motion::STILL,
            )
            .unwrap();
            for (c, t) in quad.iter().zip(to) {
                assert!(
                    off(got.motion.apply(*c), t) < 0.6,
                    "{square:?}: {:?} not {t:?}",
                    got.motion.apply(*c)
                );
            }
        }
        let m = similar(2.0, 1.03, 5.0, -3.0);
        let got = region_motion(&first, &picture(&m, 1.0, None), &quad, Model::Similar, &Motion::STILL).unwrap();
        assert!(got.score > 0.8 && got.features > 50, "{got:?}");
        for c in quad {
            assert!(off(got.motion.apply(c), m.apply(c)) < 0.15);
        }
        // Nothing in common.
        let other = picture(&Motion::STILL, 1.0, Some([160.0, 90.0, 400.0]));
        assert_eq!(
            region_motion(&first, &other, &quad, Model::Planar, &Motion::STILL),
            None
        );
    }

    #[test]
    fn a_region_does_not_drift() {
        let quad = [[90.0, 50.0], [230.0, 50.0], [230.0, 130.0], [90.0, 130.0]];
        let mut t = RegionTracker::new(&picture(&Motion::STILL, 1.0, None), &quad, Model::Planar).unwrap();
        for i in 1..=40 {
            let k = i as f32 / 40.0 * std::f32::consts::TAU;
            let m = similar(k.sin() * 12.0, 1.0 + 0.15 * (1.0 - k.cos()), k.sin() * 25.0, 0.0);
            let (got, score) = t.step(&picture(&m, 1.0, None)).expect("visible");
            for (g, c) in got.iter().zip(quad) {
                assert!(
                    off(*g, m.apply(c)) < 0.8,
                    "frame {i}: {g:?} not {:?}, score {score}",
                    m.apply(c)
                );
            }
        }
    }

    #[test]
    fn motions_chain_and_need_enough_points() {
        let (a, b) = (similar(10.0, 1.2, 4.0, 5.0), similar(-3.0, 0.9, -7.0, 2.0));
        let p = [31.0, 77.0];
        assert!(off(a.then(&b).apply(p), b.apply(a.apply(p))) < 1e-3);
        assert_eq!(Motion::fit(&[(p, p), (p, p), (p, p), (p, p)], Model::Planar), None);
        assert_eq!(Motion::fit(&[], Model::Shift), None);
    }
}
