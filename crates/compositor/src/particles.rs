//! Particles. Where each one is follows from its birth and age by a formula, not from the frame before, so any frame can
//! be drawn alone and preview, scrubbing and export agree. The CPU path here is the reference for particles.wgsl.
//! This is motion made up to look right: particles do not feel each other, and smoke is no fluid simulation.

use crate::{FrameSource, Layer, pattern::hash, pattern::noise, space::Camera};
use std::sync::{Arc, Mutex};
use yarumi_core::Rational;
use yarumi_media::VideoFrame;
use yarumi_timeline::{Clip, Colours, Emitter, Look, Particles, Pose, Prop, Sequence, space::Vec3};

/// Most particles alive at once; beyond it the oldest are left out.
// shortcut: motion is computed on the CPU; a 1080p frame with this many takes about 12 ms in all (docs/BENCHMARKS.md).
// Move it to a compute shader when more are wanted.
pub const MAX_ALIVE: usize = 20_000;

/// One living particle: its birth, and how it moves.
#[derive(Debug, Clone, PartialEq)]
struct Born {
    id: u32,
    /// Seconds.
    age: f32,
    life: f32,
    /// The emitter at its birth.
    pose: Pose,
    /// Where in the emitter, unless it comes from a layer's picture.
    at: Vec3,
    /// Pixels per second.
    velocity: Vec3,
    pull: Vec3,
    drag: f64,
    turbulence: f64,
    size: f32,
    end_size: f32,
    /// Radians.
    angle: f32,
    streak: f32,
    fade_in: f32,
    fade_out: f32,
}

/// The particles of a clip at one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Swarm {
    born: Vec<Born>,
    settings: Particles,
    camera: Camera,
    /// The sequence's.
    size: (u32, u32),
    /// Seconds since the clip's start.
    now: f64,
    from: Option<Layer>,
    sprite: Option<Layer>,
}

/// A particle as it is drawn: its middle and half its width and height as vectors, in canvas pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Dot {
    pub at: [f32; 2],
    pub u: [f32; 2],
    pub v: [f32; 2],
    /// Straight, 0..1.
    pub colour: [f32; 4],
}

/// What a swarm needs to be drawn.
pub(crate) struct Picture {
    pub dots: Vec<Dot>,
    /// Premultiplied.
    pub sprite: Option<VideoFrame>,
    pub look: Look,
    pub add: bool,
}

/// A number from 0 up to 1 that belongs to particle `id`.
fn random(id: u32, what: i32, seed: u16) -> f64 {
    hash(id as i32, what, 0x5a17, seed as u32) as f64 / 4_294_967_296.0
}

/// How far it got from its birthplace after `t` seconds: a steady pull, and drag that grows with the speed.
fn flown(velocity: Vec3, pull: Vec3, drag: f64, t: f64) -> Vec3 {
    std::array::from_fn(|i| {
        let (v, a) = (velocity[i], pull[i]);
        if drag < 1e-3 {
            v * t + a * t * t / 2.0
        } else {
            let steady = a / drag;
            steady * t + (v - steady) * (1.0 - (-drag * t).exp()) / drag
        }
    })
}

/// A point in the emitter's own space.
fn birthplace(emitter: Emitter, id: u32, seed: u16, [w, h, d]: Vec3) -> Vec3 {
    let r = |k| random(id, k, seed) - 0.5;
    match emitter {
        Emitter::Point | Emitter::Layer => [0.0; 3],
        Emitter::Line => [r(0) * w, 0.0, 0.0],
        Emitter::Box => [r(0) * w, r(1) * h, r(2) * d],
        Emitter::Sphere => {
            let z = r(0) * 2.0;
            let (sin, cos) = (r(1) * std::f64::consts::TAU).sin_cos();
            let far = (r(2) + 0.5).cbrt() / 2.0;
            let flat = (1.0 - z * z).sqrt();
            [flat * cos * far * w, flat * sin * far * h, z * far * d]
        }
    }
}

/// A unit vector `spread` degrees wide around `direction` (clockwise from up); in the plane when `flat`.
fn heading(direction: f64, spread: f64, flat: bool, a: f64, b: f64) -> Vec3 {
    if flat {
        let (sin, cos) = (direction + (a - 0.5) * spread).to_radians().sin_cos();
        return [sin, -cos, 0.0];
    }
    let along = 1.0 - a * (1.0 - (spread / 2.0).to_radians().cos());
    let aside = (1.0 - along * along).max(0.0).sqrt();
    let (round_y, round_x) = (b * std::f64::consts::TAU).sin_cos();
    let (sin, cos) = direction.to_radians().sin_cos();
    let (x, y) = (aside * round_x, -along);
    [x * cos - y * sin, x * sin + y * cos, aside * round_y]
}

impl Swarm {
    /// The particles of `c` alive at `frame`; `from` and `sprite` are the layers its settings name.
    pub(crate) fn new(
        seq: &Sequence,
        c: &Clip,
        frame: i64,
        camera: Camera,
        from: Option<Layer>,
        sprite: Option<Layer>,
    ) -> Self {
        let settings = c.particles;
        let fps = seq.rate.to_f64();
        // Everything counts from source frame 0, so cutting or trimming the clip does not start it anew.
        let here = c.source_frame(frame);
        let now = here as f64 / fps;
        let at = |f: i64| c.start + f - c.source_in;
        let value = |p: Prop, f: i64| match c.params.get(p).expr {
            None => c.params.value(p, f),
            Some(_) => seq.param(c, p, at(f)),
        };
        let still = |p: Prop| c.params.get(p).is_still();
        let life = c.params.get(Prop::Life);
        let longest = match (&life.expr, life.animated()) {
            (Some(_), _) => Prop::Life.range().1,
            (None, true) => life.keys.iter().fold(0.05, |m: f64, k| m.max(k.value)),
            (None, false) => life.value,
        };
        let span = (longest * fps).ceil() as i64;
        let start = if settings.running { -span } else { 0 };
        let first = start.max(here - span);

        // How many were born before a frame.
        let per_frame = |f| value(Prop::Rate, f) / fps;
        let steady = still(Prop::Rate).then(|| per_frame(0));
        let mut count = match steady {
            Some(n) => (first - start) as f64 * n,
            None => (start..first).map(per_frame).sum(),
        };
        let mut births: Vec<(u32, f64)> = Vec::new();
        if start <= here && here - span <= 0 {
            // Counted down from the top, out of the way of the stream.
            births.extend((0..settings.burst.min(Particles::MAX_BURST)).map(|i| (u32::MAX - i, 0.0)));
        }
        for f in first..=here {
            let n = steady.unwrap_or_else(|| per_frame(f));
            let next = match steady {
                Some(n) => (f + 1 - start) as f64 * n,
                None => count + n,
            };
            let ids = count.ceil() as u64..next.ceil() as u64;
            births.extend(ids.map(|i| (i as u32, (f as f64 + (i as f64 - count) / n) / fps)));
            count = next;
            // Only the newest are kept; this bounds the list on the way.
            if births.len() > 4 * MAX_ALIVE {
                births.drain(..births.len() - 2 * MAX_ALIVE);
            }
        }
        births.retain(|(_, t)| *t <= now);

        // The emitter and the numbers at a birth's frame; usually the same for all.
        let fixed = Prop::PARTICLES.into_iter().all(|p| p == Prop::Rate || still(p));
        let read = |f: i64| Prop::PARTICLES.map(|p| value(p, f));
        let mut known: Option<(i64, _, Pose)> = None;
        let mut born = Vec::with_capacity(births.len());
        for (id, t) in births {
            let f = (t * fps + 1e-6).floor() as i64;
            let (numbers, pose) = match known {
                Some((g, n, pose)) if g == f => (n, pose),
                _ => {
                    let n = match known {
                        Some((_, n, _)) if fixed => n,
                        _ => read(f),
                    };
                    let pose = seq.pose(c, at(f));
                    known = Some((f, n, pose));
                    (n, pose)
                }
            };
            let p = |prop| {
                let i = Prop::PARTICLES.iter().position(|q| *q == prop);
                i.map_or(0.0, |i| numbers[i])
            };
            let r = |k| random(id, k, settings.seed);
            let vary = p(Prop::Vary) / 100.0;
            let less = |k| 1.0 - vary * r(k);
            let life = p(Prop::Life).min(longest) * less(3);
            let age = now - t;
            if age >= life {
                continue;
            }
            let flat = !c.layer.space;
            let depth = if flat { 0.0 } else { p(Prop::EmitDepth) };
            let area = [p(Prop::EmitWidth), p(Prop::EmitHeight), depth];
            let way = heading(p(Prop::Direction), p(Prop::Spread), flat, r(4), r(5));
            let speed = p(Prop::Speed) * less(6);
            let turn = |v: Vec3| {
                let (a, b) = (pose.apply(v), pose.at());
                std::array::from_fn(|i| a[i] - b[i])
            };
            let spin = p(Prop::Spin) * (1.0 - 2.0 * vary * r(8));
            let turned = if spin == 0.0 { 0.0 } else { 360.0 * vary * r(9) };
            born.push(Born {
                id,
                age: age as f32,
                life: life as f32,
                pose,
                at: birthplace(settings.emitter, id, settings.seed, area),
                velocity: turn(way.map(|v| v * speed)),
                pull: [p(Prop::Wind) * pose.scale(), p(Prop::Gravity) * pose.scale(), 0.0],
                drag: p(Prop::Drag),
                turbulence: p(Prop::Turbulence) * pose.scale(),
                size: (p(Prop::DotSize) * less(7) * pose.scale()) as f32,
                end_size: (p(Prop::EndSize) / 100.0) as f32,
                angle: (turned + spin * age).to_radians() as f32,
                streak: p(Prop::Streak) as f32,
                fade_in: (p(Prop::FadeIn) / 100.0) as f32,
                fade_out: (p(Prop::FadeOut) / 100.0) as f32,
            });
        }
        let extra = born.len().saturating_sub(MAX_ALIVE);
        born.drain(..extra);
        Self {
            born,
            settings,
            camera,
            size: (seq.width.max(1), seq.height.max(1)),
            now,
            from,
            sprite,
        }
    }

    /// Particles alive.
    pub fn count(&self) -> usize {
        self.born.len()
    }

    /// Everything in place for a canvas `w` × `h`.
    pub(crate) fn picture(&self, source: &mut dyn FrameSource, w: u32, h: u32) -> Result<Picture, String> {
        let s = &self.settings;
        let tall = |h: u32| {
            (
                (h as f32 * self.size.0 as f32 / self.size.1 as f32).ceil().max(1.0) as u32,
                h,
            )
        };
        let map = match &self.from {
            Some(l) if s.emitter == Emitter::Layer => Some(Area::of(&*cached(l, tall(180), source)?)),
            _ => None,
        };
        let sprite = match &self.sprite {
            Some(l) if s.look == Look::Layer => trimmed(&*cached(l, tall(540), source)?),
            _ => None,
        };
        let nothing = (s.emitter == Emitter::Layer && map.as_ref().is_none_or(|m| m.total <= 0.0))
            || (s.look == Look::Layer && sprite.is_none());
        let mut dots = match nothing {
            true => Vec::new(),
            false => self.dots(map.as_ref(), w, h),
        };
        let mut sprite = sprite.filter(|_| !dots.is_empty());
        if let Some(f) = &mut sprite {
            let wide = f.width as f32 / f.height.max(1) as f32;
            for d in &mut dots {
                d.u = d.u.map(|v| v * wide);
            }
            // Drawn much smaller than it is, it would shimmer.
            let largest = dots.iter().map(|d| length(d.v)).fold(0.0, f32::max) * 2.0;
            while f.height as f32 > largest * 2.0 && f.width > 3 && f.height > 3 {
                *f = halved(f);
            }
        }
        Ok(Picture {
            dots,
            sprite,
            look: s.look,
            add: s.add,
        })
    }

    fn dots(&self, map: Option<&Area>, w: u32, h: u32) -> Vec<Dot> {
        let s = &self.settings;
        let (sw, sh) = (self.size.0 as f64, self.size.1 as f64);
        let (w, h) = (w as f32, h as f32);
        let mut out: Vec<(f64, Dot)> = Vec::with_capacity(self.born.len());
        for b in &self.born {
            let mut tint = [1.0; 3];
            let mut at = b.at;
            if let Some(m) = map {
                let r = |k| random(b.id, k, s.seed);
                let (x, y, colour) = m.pick(r(0), r(1), r(2));
                // The picture stays where it is, however large the particles are made.
                let k = b.pose.scale().max(1e-9);
                at = [(x - 0.5) * sw / k, (y - 0.5) * sh / k, 0.0];
                tint = colour;
            }
            let start = b.pose.apply(at);
            // Air that moves by itself, felt as the way from the birth on.
            let air = |p: Vec3, t: f64| -> Vec3 {
                let wide = 0.25 * sh;
                let q = p.map(|v| (v / wide) as f32);
                std::array::from_fn(|i| {
                    let n = noise(
                        [q[0], q[1], q[2] + t as f32 * 0.35],
                        s.seed as u32 + 101 * (i as u32 + 1),
                    );
                    n as f64 * b.turbulence
                })
            };
            let place = |age: f64| -> Vec3 {
                let way = flown(b.velocity, b.pull, b.drag, age);
                let p: Vec3 = std::array::from_fn(|i| start[i] + way[i]);
                if b.turbulence <= 0.0 {
                    return p;
                }
                let birth = self.now - b.age as f64;
                let (there, here) = (air(start, birth), air(p, birth + age));
                // Flat layers stay in their plane.
                let deep = |i: usize| i < 2 || s.emitter == Emitter::Box || b.velocity[2] != 0.0;
                std::array::from_fn(|i| if deep(i) { p[i] + here[i] - there[i] } else { p[i] })
            };
            let age = b.age as f64;
            let pixel = |p: Vec3| {
                let (q, z) = self.camera.project(p)?;
                Some(([q[0] as f32 * w, q[1] as f32 * h], z))
            };
            let Some((head, z)) = pixel(place(age)) else { continue };
            let t = (b.age / b.life).clamp(0.0, 1.0);
            let size = b.size * (1.0 + (b.end_size - 1.0) * t);
            let half = size / 2.0 * self.camera.zoom(z) as f32 * h / sh as f32;
            // One that nearly touches the lens would cover everything.
            if !half.is_finite() || half <= 0.0 || half > 2.0 * h {
                continue;
            }
            let mut fade = 1.0f32;
            if b.fade_in > 0.0 {
                fade *= (t / b.fade_in).min(1.0);
            }
            if b.fade_out > 0.0 {
                fade *= ((1.0 - t) / b.fade_out).min(1.0);
            }
            let tail = match b.streak > 0.0 {
                true => pixel(place((age - b.streak as f64).max(0.0))).map(|p| p.0),
                false => None,
            };
            let way = tail.map_or([0.0; 2], |q| [(head[0] - q[0]) / 2.0, (head[1] - q[1]) / 2.0]);
            let long = length(way);
            // Smaller than a pixel it gets fainter instead.
            let thin = half.max(0.5);
            let (at, u, v) = if long > 0.25 {
                fade *= half / thin;
                let one = way.map(|v| v / long);
                let u = one.map(|v| v * (long + thin));
                let middle = [head[0] - way[0], head[1] - way[1]];
                (middle, u, [-one[1] * thin, one[0] * thin])
            } else {
                fade *= (half / thin).powi(2);
                let (sin, cos) = b.angle.sin_cos();
                (head, [cos * thin, sin * thin], [-sin * thin, cos * thin])
            };
            let reach = [u[0].abs() + v[0].abs() + 1.0, u[1].abs() + v[1].abs() + 1.0];
            let outside = at[0] + reach[0] < 0.0 || at[1] + reach[1] < 0.0;
            if outside || at[0] - reach[0] > w || at[1] - reach[1] > h || fade <= 0.0 {
                continue;
            }
            let mix = match s.colours {
                Colours::Random => random(b.id, 10, s.seed) as f32,
                Colours::Life | Colours::Layer => t,
            };
            let mut colour: [f32; 4] = std::array::from_fn(|i| {
                let (a, b) = (s.start[i] as f32, s.end[i] as f32);
                (a + (b - a) * mix) / 255.0
            });
            if s.colours == Colours::Layer {
                for (c, k) in colour.iter_mut().zip(tint) {
                    *c *= k;
                }
            }
            colour[3] *= fade;
            out.push((z, Dot { at, u, v, colour }));
        }
        if !s.add {
            // Far ones first; those at the same depth keep the order of their birth.
            out.sort_by(|a, b| b.0.total_cmp(&a.0));
        }
        out.into_iter().map(|(_, d)| d).collect()
    }
}

fn length([x, y]: [f32; 2]) -> f32 {
    x.hypot(y)
}

/// Where a layer has a picture.
struct Area {
    w: usize,
    h: usize,
    /// Coverage of all pixels up to and including each one.
    sums: Vec<f64>,
    total: f64,
    rgba: Vec<u8>,
}

impl Area {
    fn of(f: &VideoFrame) -> Self {
        let mut total = 0.0;
        let sums = f.rgba.as_chunks::<4>().0.iter().map(|p| {
            total += p[3] as f64;
            total
        });
        let sums = sums.collect();
        Self {
            w: f.width as usize,
            h: f.height as usize,
            sums,
            total,
            rgba: f.rgba.clone(),
        }
    }

    /// A place (0..1 each way) in the picture and its colour there.
    fn pick(&self, a: f64, b: f64, c: f64) -> (f64, f64, [f32; 3]) {
        let i = self
            .sums
            .partition_point(|s| *s <= a * self.total)
            .min(self.sums.len() - 1);
        let (x, y) = (i % self.w, i / self.w);
        let p = &self.rgba[i * 4..i * 4 + 3];
        let colour = std::array::from_fn(|k| p[k] as f32 / 255.0);
        ((x as f64 + b) / self.w as f64, (y as f64 + c) / self.h as f64, colour)
    }
}

/// `layer` on a transparent canvas. The last few are kept, as they stay the same from frame to frame.
fn cached(layer: &Layer, size: (u32, u32), source: &mut dyn FrameSource) -> Result<Arc<VideoFrame>, String> {
    static KEPT: Mutex<Vec<(Layer, Arc<VideoFrame>)>> = Mutex::new(Vec::new());
    let fits = |(l, f): &(Layer, Arc<VideoFrame>)| (f.width, f.height) == size && l == layer;
    let kept = || KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, f)) = kept().iter().find(|k| fits(k)) {
        return Ok(f.clone());
    }
    let (rgba, errors) = crate::render_over(std::slice::from_ref(layer), source, size.0, size.1, [0; 4]);
    let f = Arc::new(VideoFrame {
        width: size.0,
        height: size.1,
        rgba,
        time: Rational::ZERO,
    });
    if !layer.shaders.is_empty() || errors.is_empty() {
        let mut kept = kept();
        kept.truncate(7);
        kept.insert(0, (layer.clone(), f.clone()));
        return Ok(f);
    }
    Err(errors.join("; "))
}

/// The part of a picture that shows something, premultiplied.
fn trimmed(f: &VideoFrame) -> Option<VideoFrame> {
    let (w, h) = (f.width as usize, f.height as usize);
    let px = f.rgba.as_chunks::<4>().0;
    let shown = |x: usize, y: usize| px[y * w + x][3] > 0;
    let top = (0..h).find(|y| (0..w).any(|x| shown(x, *y)))?;
    let bottom = (0..h).rfind(|y| (0..w).any(|x| shown(x, *y)))?;
    let left = (0..w).find(|x| (top..=bottom).any(|y| shown(*x, y)))?;
    let right = (0..w).rfind(|x| (top..=bottom).any(|y| shown(*x, y)))?;
    let mut rgba = Vec::with_capacity((right - left + 1) * (bottom - top + 1) * 4);
    for y in top..=bottom {
        for p in &px[y * w + left..=y * w + right] {
            let one = |c: u8| ((c as u32 * p[3] as u32 + 127) / 255) as u8;
            rgba.extend([one(p[0]), one(p[1]), one(p[2]), p[3]]);
        }
    }
    Some(VideoFrame {
        width: (right - left + 1) as u32,
        height: (bottom - top + 1) as u32,
        rgba,
        time: Rational::ZERO,
    })
}

fn halved(f: &VideoFrame) -> VideoFrame {
    let (w, h) = (f.width / 2, f.height / 2);
    let at = |x: u32, y: u32, c: usize| f.rgba[((y * f.width + x) * 4) as usize + c] as u32;
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (x, y) = (x * 2, y * 2);
            rgba.extend((0..4).map(|c| {
                let sum = at(x, y, c) + at(x + 1, y, c) + at(x, y + 1, c) + at(x + 1, y + 1, c);
                ((sum + 2) / 4) as u8
            }));
        }
    }
    VideoFrame {
        width: w,
        height: h,
        rgba,
        time: Rational::ZERO,
    }
}

/// How much of a particle's colour shows at (x, y), -1..1 from its middle to its edges; `px` is half its smaller side
/// in pixels.
fn coverage(look: Look, x: f32, y: f32, px: f32) -> f32 {
    let r = x.hypot(y);
    match look {
        Look::Soft => (1.0 - r * r).max(0.0).powi(2),
        Look::Disc => ((1.0 - r) * px + 0.5).clamp(0.0, 1.0),
        Look::Square => {
            let side = |v: f32| ((1.0 - v.abs()) * px + 0.5).clamp(0.0, 1.0);
            side(x) * side(y)
        }
        Look::Ring => ((0.12 - (r - 0.88).abs()) * px + 0.5).clamp(0.0, 1.0),
        Look::Sparkle => ((1.0 - x.abs().sqrt() - y.abs().sqrt()) * 2.0).clamp(0.0, 1.0),
        Look::Layer => 1.0,
    }
}

/// Premultiplied colour of the sprite at (x, y), -1..1, between its pixels as a GPU reads it.
fn sprite_at(f: &VideoFrame, x: f32, y: f32) -> [f32; 4] {
    if x.abs() > 1.0 || y.abs() > 1.0 {
        return [0.0; 4];
    }
    let (w, h) = (f.width as i32, f.height as i32);
    let (x, y) = ((x + 1.0) / 2.0 * w as f32 - 0.5, (y + 1.0) / 2.0 * h as f32 - 0.5);
    let (x0, y0) = (x.floor(), y.floor());
    let (tx, ty) = (x - x0, y - y0);
    let at = |dx: i32, dy: i32, c: usize| {
        let (x, y) = ((x0 as i32 + dx).clamp(0, w - 1), (y0 as i32 + dy).clamp(0, h - 1));
        f.rgba[((y * w + x) * 4) as usize + c] as f32 / 255.0
    };
    std::array::from_fn(|c| {
        let row = |dy| at(0, dy, c) * (1.0 - tx) + at(1, dy, c) * tx;
        row(0) * (1.0 - ty) + row(1) * ty
    })
}

pub(crate) fn draw(p: &Picture, w: u32, h: u32) -> VideoFrame {
    let mut canvas = vec![[0.0f32; 4]; w as usize * h as usize];
    for d in &p.dots {
        let (lu, lv) = (length(d.u), length(d.v));
        let reach = |i: usize| d.u[i].abs() + d.v[i].abs() + 1.0;
        let range = |i: usize, size: u32| {
            let from = (d.at[i] - reach(i)).floor().max(0.0) as u32;
            from..((d.at[i] + reach(i)).ceil().max(0.0) as u32).min(size)
        };
        for row in range(1, h) {
            for col in range(0, w) {
                let q = [col as f32 + 0.5 - d.at[0], row as f32 + 0.5 - d.at[1]];
                let x = (q[0] * d.u[0] + q[1] * d.u[1]) / (lu * lu);
                let y = (q[0] * d.v[0] + q[1] * d.v[1]) / (lv * lv);
                let a = d.colour[3] * coverage(p.look, x, y, lu.min(lv));
                let [r, g, b, _] = d.colour;
                let c = match &p.sprite {
                    None => [r * a, g * a, b * a, a],
                    Some(f) => {
                        let s = sprite_at(f, x, y);
                        [s[0] * r * a, s[1] * g * a, s[2] * b * a, s[3] * a]
                    }
                };
                let under = &mut canvas[(row * w + col) as usize];
                let keep = 1.0 - c[3];
                for i in 0..3 {
                    under[i] = c[i] + under[i] * if p.add { 1.0 } else { keep };
                }
                under[3] = c[3] + under[3] * keep;
            }
        }
    }
    let rgba = canvas.iter().flat_map(|c| {
        let a = c[3].clamp(0.0, 1.0);
        let one = |v: f32| ((v / a.max(1e-6)).clamp(0.0, 1.0) * 255.0).round() as u8;
        [one(c[0]), one(c[1]), one(c[2]), (a * 255.0).round() as u8]
    });
    VideoFrame {
        width: w,
        height: h,
        rgba: rgba.collect(),
        time: Rational::ZERO,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_core::{AssetId, FrameRate};
    use yarumi_timeline::{Interp, Key};

    fn scene(change: impl FnOnce(&mut Clip)) -> (Sequence, Clip) {
        let seq = Sequence::new("s", FrameRate::new(30, 1).unwrap(), 640, 360);
        let mut c = Clip::new(AssetId::new(), "p", 0, 300, None);
        change(&mut c);
        (seq, c)
    }

    fn swarm(seq: &Sequence, c: &Clip, frame: i64) -> Swarm {
        let camera = Camera::new(Pose::HERE, 40.0, 1.0, (seq.width, seq.height));
        Swarm::new(seq, c, frame, camera, None, None)
    }

    fn set(c: &mut Clip, p: Prop, v: f64) {
        c.params.get_mut(p).value = v;
    }

    #[test]
    fn the_stream_is_steady_and_particles_live_their_time() {
        let (seq, mut c) = scene(|c| {
            for (p, v) in [(Prop::Rate, 60.0), (Prop::Life, 1.0), (Prop::Vary, 0.0)] {
                set(c, p, v);
            }
        });
        let n = |c: &Clip, f| swarm(&seq, c, f).count();
        assert_eq!((n(&c, 0), n(&c, 15), n(&c, 30), n(&c, 200)), (1, 31, 60, 60));
        c.particles.running = true;
        assert_eq!(n(&c, 0), 60);
        // A burst joins and ends with its lifetime.
        c.particles = Particles {
            burst: 500,
            ..c.particles
        };
        assert_eq!((n(&c, 10), n(&c, 40)), (560, 60));
        // Twice the rate over two seconds, by keyframes.
        c.particles = Particles::default();
        let key = |frame, value| Key {
            frame,
            value,
            interp: Interp::Hold,
        };
        c.params.get_mut(Prop::Rate).keys = vec![key(0, 0.0), key(30, 90.0)];
        assert_eq!((n(&c, 29), n(&c, 40), n(&c, 90)), (0, 31, 90));
        // There is a limit.
        c.params.get_mut(Prop::Rate).keys.clear();
        set(&mut c, Prop::Rate, 5000.0);
        set(&mut c, Prop::Life, 9.0);
        assert_eq!(n(&c, 290), MAX_ALIVE);
    }

    #[test]
    fn a_particle_keeps_its_way_whatever_frame_is_drawn() {
        let (seq, mut c) = scene(|c| {
            set(c, Prop::Turbulence, 80.0);
            set(c, Prop::Gravity, 300.0);
            set(c, Prop::Drag, 1.0);
            set(c, Prop::Rate, 40.0);
        });
        c.layer.space = true;
        let a = swarm(&seq, &c, 50).dots(None, 640, 360);
        assert!(a.len() > 20);
        assert_eq!(a, swarm(&seq, &c, 50).dots(None, 640, 360));
        // Cut in two, the second half goes on as if it had not been.
        let mut tail = c.clone();
        (tail.start, tail.source_in, tail.duration) = (40, 40, 260);
        assert_eq!(a, swarm(&seq, &tail, 50).dots(None, 640, 360));
        // Small steps in time are small steps on the canvas.
        let find = |f, id| swarm(&seq, &c, f).born.iter().find(|b| b.id == id).cloned();
        let (x, y) = (find(50, 40).unwrap(), find(51, 40).unwrap());
        assert_eq!((x.pose, x.at, x.velocity, x.life), (y.pose, y.at, y.velocity, y.life));
        assert!((y.age - x.age - 1.0 / 30.0).abs() < 1e-5);
        c.particles.seed = 2;
        assert_ne!(a, swarm(&seq, &c, 50).dots(None, 640, 360));
    }

    #[test]
    fn they_fly_the_way_they_are_sent_and_fall() {
        let (up, right) = (heading(0.0, 0.0, false, 0.3, 0.7), heading(90.0, 0.0, true, 0.3, 0.7));
        assert!((up[1] + 1.0).abs() < 1e-9 && (right[0] - 1.0).abs() < 1e-9);
        // Straight up against gravity it is back after 2 v / g; drag does not change where that begins.
        let there = flown([0.0, -100.0, 0.0], [0.0, 200.0, 0.0], 0.0, 1.0);
        assert!(there[1].abs() < 1e-9);
        let (a, b) = (
            flown([100.0; 3], [50.0; 3], 1.01e-3, 2.0),
            flown([100.0; 3], [50.0; 3], 0.0, 2.0),
        );
        assert!((a[0] - b[0]).abs() < 0.5, "{a:?} {b:?}");
        // One that moves with its emitter's place at birth: the old ones stay behind.
        let (seq, mut c) = scene(|c| {
            for (p, v) in [(Prop::Speed, 0.0), (Prop::Vary, 0.0), (Prop::Rate, 30.0)] {
                set(c, p, v);
            }
        });
        let key = |frame, value| Key {
            frame,
            value,
            interp: Interp::Linear,
        };
        c.params.pos_x.keys = vec![key(0, 0.0), key(100, 100.0)];
        let dots = swarm(&seq, &c, 40).dots(None, 640, 360);
        assert!((dots[1].at[0] - 321.0).abs() < 0.01 && (dots[39].at[0] - 359.0).abs() < 0.01);
    }

    #[test]
    fn a_picture_decides_where_and_in_which_colour() {
        let mut f = VideoFrame {
            width: 4,
            height: 2,
            rgba: vec![0; 32],
            time: Rational::ZERO,
        };
        f.rgba[(4 + 2) * 4..(4 + 3) * 4].copy_from_slice(&[255, 0, 51, 200]);
        let area = Area::of(&f);
        for i in 0..50 {
            let r = |k| random(i, k, 3);
            let (x, y, c) = area.pick(r(0), r(1), r(2));
            assert!((0.5..0.75).contains(&x) && (0.5..1.0).contains(&y));
            assert_eq!(c, [1.0, 0.0, 0.2]);
        }
        // They start on the picture, whatever the clip's scale.
        let (seq, mut c) = scene(|c| {
            for (p, v) in [(Prop::Speed, 0.0), (Prop::Scale, 300.0), (Prop::DotSize, 1.0)] {
                set(c, p, v);
            }
        });
        c.particles.emitter = Emitter::Layer;
        let dots = swarm(&seq, &c, 60).dots(Some(&area), 640, 360);
        let on = |d: &Dot| (320.0..=480.0).contains(&d.at[0]) && (180.0..=360.0).contains(&d.at[1]);
        assert!(dots.len() > 50 && dots.iter().all(on));
        let t = trimmed(&f).unwrap();
        assert_eq!((t.width, t.height, t.rgba), (1, 1, vec![200, 0, 40, 200]));
        assert!(trimmed(&VideoFrame { rgba: vec![0; 32], ..f }).is_none());
    }
}
