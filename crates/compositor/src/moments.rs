//! Pictures of a layer at several moments put together: motion blur, echo, averaging, noise reduction and time
//! displacement. The CPU version of moments.wgsl, and the planning both use.

use crate::{BlendMode, FrameSource, Layer, Mesh, Source, Xform, render_over};
use yarumi_core::Rational;
use yarumi_media::VideoFrame;
use yarumi_timeline::{Clip, EchoLook, Sequence, TimeFx, TimeKind};

/// What each of the pictures adds to the result.
#[derive(Debug, Clone, PartialEq)]
pub enum Mixing {
    /// The same share of each.
    Even,
    /// Dark places of this picture show the first one, light ones the last.
    Guided(Box<Layer>),
    /// The same share, but where one is unlike the middle one that is taken instead. How unlike (0..1).
    Alike(f32),
}

/// Most pictures drawn for one layer at one frame.
const MOST: usize = 128;

/// The layer `at` gives for a frame, with the clip's motion blur and the time effect `fx`.
pub(crate) fn over_time(
    seq: &Sequence,
    c: &Clip,
    frame: i64,
    fx: Option<(TimeFx, Option<Layer>)>,
    at: &dyn Fn(i64) -> Option<Layer>,
) -> Option<Layer> {
    let (fx, guide) = fx.map_or((None, None), |(fx, guide)| (Some(fx.limited()), guide));
    let frames = fx.map_or(vec![frame], |fx| fx.moments(c, frame));
    let exposed = |f: i64| {
        if c.layer.motion_blur {
            blurred(seq, c, f, MOST / frames.len(), at)
        } else {
            at(f)
        }
    };
    let now = exposed(frame);
    let Some(fx) = fx else { return now };
    let shape = now.as_ref().map(|l| (l.blend, l.depth));
    let mut all: Vec<Option<Layer>> = Vec::with_capacity(frames.len());
    for (i, f) in frames.iter().enumerate() {
        all.push(match i.checked_sub(1) {
            Some(before) if frames[before] == *f => all[before].clone(),
            _ if *f == frame => now.clone(),
            _ => exposed(*f),
        });
    }
    let whole = |source: Source, all: &[Option<Layer>]| {
        let some = all.iter().flatten().next()?;
        let (blend, depth) = shape.unwrap_or((some.blend, some.depth));
        Some(Layer {
            source,
            blend,
            depth,
            ..Layer::matte([0; 4])
        })
    };
    if fx.kind == TimeKind::Echo {
        let count = all.len();
        let mut copies: Vec<Layer> = Vec::with_capacity(count);
        for (i, l) in all.iter().enumerate() {
            let Some(l) = l else { continue };
            let mut l = l.clone();
            l.xform.opacity *= (fx.amount as f32 / 100.0).powi((count - 1 - i) as i32);
            l.depth = None;
            l.blend = match fx.look {
                EchoLook::Add => BlendMode::Add,
                EchoLook::Screen => BlendMode::Screen,
                _ => BlendMode::Normal,
            };
            copies.push(l);
        }
        copies.retain(|l| l.xform.opacity > 0.001);
        if fx.look == EchoLook::InFront {
            copies.reverse();
        }
        let source = Source::Nested {
            layers: copies,
            width: seq.width,
            height: seq.height,
        };
        return whole(source, &all);
    }
    let mix = |how| Source::Moments {
        pictures: all.clone(),
        how,
    };
    let source = match (fx.kind, guide) {
        (TimeKind::Denoise, _) => mix(Mixing::Alike(fx.amount as f32 / 100.0)),
        (_, Some(guide)) => mix(Mixing::Guided(Box::new(guide))),
        _ => mix(Mixing::Even),
    };
    whole(source, &all)
}

/// The layer exposed over the shutter's time at `frame`.
// shortcut: between two frames everything is taken to move evenly, and particles stand still (they have streaks);
// planning at fractions of a frame would follow curves exactly.
fn blurred(seq: &Sequence, c: &Clip, frame: i64, most: usize, at: &dyn Fn(i64) -> Option<Layer>) -> Option<Layer> {
    let shutter = seq.shutter();
    let n = (shutter.samples as usize).min(most.max(2));
    let mut known: Vec<(i64, Option<Layer>)> = Vec::new();
    let last = c.end() - 1;
    let mut plan = |f: i64| {
        let f = f.clamp(c.start, last);
        if let Some((_, l)) = known.iter().find(|k| k.0 == f) {
            return l.clone();
        }
        known.push((f, at(f)));
        known.last().and_then(|k| k.1.clone())
    };
    let now = plan(frame);
    let pictures: Vec<Option<Layer>> = shutter
        .moments(n)
        .map(|t| {
            let whole = t.floor() as i64;
            let (a, b) = (plan(frame + whole), plan(frame + whole + 1));
            match (a, b) {
                (Some(a), Some(b)) if !seq.jumps_after(c, frame + whole) => {
                    Some(between(&a, &b, (t - t.floor()) as f32))
                }
                (a, _) => a,
            }
        })
        .collect();
    let first = pictures.iter().flatten().next()?;
    if pictures.iter().all(|p| p.as_ref() == Some(first)) {
        return now;
    }
    let (blend, depth) = now.map_or((first.blend, first.depth), |l| (l.blend, l.depth));
    Some(Layer {
        source: Source::Moments {
            pictures,
            how: Mixing::Even,
        },
        blend,
        depth,
        ..Layer::matte([0; 4])
    })
}

/// The layer a share `t` of the way from `a` to `b`. What cannot be in between is as in `a`.
fn between(a: &Layer, b: &Layer, t: f32) -> Layer {
    let mix = |x: f32, y: f32| x + (y - x) * t;
    let mut l = a.clone();
    let (x, y) = (&a.xform, &b.xform);
    // The shorter way round: layers that look at something may go from 180° to -180°.
    let turned = (y.rotation - x.rotation + 180.0).rem_euclid(360.0) - 180.0;
    l.xform = Xform {
        x: mix(x.x, y.x),
        y: mix(x.y, y.y),
        scale: mix(x.scale, y.scale),
        rotation: x.rotation + turned * t,
        opacity: mix(x.opacity, y.opacity),
    };
    l.blur = mix(a.blur, b.blur);
    if let (Some(p), Some(q)) = (a.pin, b.pin) {
        l.pin = Some(std::array::from_fn(|i| mix(p[i], q[i])));
    }
    let masks = |m: &mut yarumi_timeline::Mask, n: &yarumi_timeline::Mask| {
        for (v, w) in [
            (&mut m.x, n.x),
            (&mut m.y, n.y),
            (&mut m.width, n.width),
            (&mut m.height, n.height),
            (&mut m.feather, n.feather),
        ] {
            *v = mix(*v, w);
        }
    };
    if let (Some(m), Some(n)) = (&mut l.mask, &b.mask) {
        masks(m, n);
    }
    for (m, n) in l.more_masks.iter_mut().zip(&b.more_masks) {
        masks(&mut m.1, &n.1);
    }
    let list = |a: &[Layer], b: &[Layer]| a.iter().zip(b).map(|(a, b)| between(a, b, t)).collect::<Vec<_>>();
    match (&mut l.source, &b.source) {
        (Source::Nested { layers, .. }, Source::Nested { layers: to, .. }) if layers.len() == to.len() => {
            *layers = list(layers, to);
        }
        (Source::Matted { fill, matte, .. }, Source::Matted { fill: f, matte: m, .. }) => {
            **fill = between(fill, f, t);
            if let (Some(a), Some(b)) = (matte, m) {
                **a = between(a, b, t);
            }
        }
        (Source::Puppet { flat, mesh }, Source::Puppet { flat: f, mesh: m })
            if mesh.cells == m.cells && mesh.grown == m.grown =>
        {
            **flat = between(flat, f, t);
            let at = mesh.at.iter().zip(&m.at);
            *mesh = std::sync::Arc::new(Mesh {
                at: at.map(|(p, q)| [mix(p[0], q[0]), mix(p[1], q[1])]).collect(),
                ..(**mesh).clone()
            });
        }
        (Source::Pattern(p), Source::Pattern(q)) => {
            p.size = mix(p.size, q.size);
            p.angle = mix(p.angle, q.angle);
            p.shift = mix(p.shift, q.shift);
            p.soft = mix(p.soft, q.soft);
        }
        _ => {}
    }
    l
}

/// At most `most` of the pictures of every motion blur, spread evenly: for a preview that keeps up.
pub fn fewer_samples(layers: &mut [Layer], most: usize) {
    for l in layers {
        l.visit(&mut |l| {
            if let Source::Moments {
                pictures,
                how: Mixing::Even,
            } = &mut l.source
                && pictures.len() > most
            {
                let n = pictures.len();
                *pictures = (0..most)
                    .map(|i| pictures[(2 * i + 1) * n / (2 * most)].clone())
                    .collect();
            }
        });
    }
}

/// Uniforms of one pass of moments.wgsl: what to do, the share, which picture, and a number for that.
pub(crate) fn pass(how: &Mixing, i: usize, n: usize) -> [f32; 4] {
    let share = 1.0 / n as f32;
    match how {
        Mixing::Even => [0.0, share, 0.0, 0.0],
        Mixing::Guided(_) => [1.0, i as f32, (n - 1) as f32, 0.0],
        Mixing::Alike(s) => [2.0, share, (s * 0.25).max(1e-3), 0.0],
    }
}

/// The pictures of a `Source::Moments` put together, on a transparent `w`×`h` canvas.
pub(crate) fn draw(
    pictures: &[Option<Layer>],
    how: &Mixing,
    source: &mut dyn FrameSource,
    (w, h): (u32, u32),
) -> Result<VideoFrame, String> {
    let mut one = |l: &Layer| {
        let (rgba, errors) = render_over(std::slice::from_ref(l), source, w, h, [0; 4]);
        if !errors.is_empty() {
            return Err(errors.join("; "));
        }
        let px = rgba.as_chunks::<4>().0.iter().map(|p| {
            let a = p[3] as f32 / 255.0;
            [p[0], p[1], p[2], 255].map(|v| v as f32 / 255.0 * a)
        });
        Ok(px.collect::<Vec<[f32; 4]>>())
    };
    let n = pictures.len();
    let blank = || vec![[0.0f32; 4]; w as usize * h as usize];
    let second = match how {
        Mixing::Even => Vec::new(),
        Mixing::Guided(l) => one(l)?,
        Mixing::Alike(_) => pictures[n / 2].as_ref().map_or_else(|| Ok(blank()), &mut one)?,
    };
    let mut sum = blank();
    for (i, l) in pictures.iter().enumerate() {
        let u = pass(how, i, n);
        let px = match l {
            Some(l) => one(l)?,
            None if matches!(how, Mixing::Alike(_)) => blank(),
            None => continue,
        };
        for (k, s) in sum.iter_mut().enumerate() {
            let p = px[k];
            let add = match how {
                Mixing::Even => p.map(|v| v * u[1]),
                Mixing::Guided(_) => {
                    let g = second[k];
                    let light = 0.2126 * g[0] + 0.7152 * g[1] + 0.0722 * g[2];
                    let share = (1.0 - (light.clamp(0.0, 1.0) * u[2] - u[1]).abs()).max(0.0);
                    p.map(|v| v * share)
                }
                Mixing::Alike(_) => {
                    let (x, y) = ((k % w as usize) as i64, (k / w as usize) as i64);
                    let mut off = [0.0f32; 4];
                    for (dx, dy) in (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))) {
                        let (x, y) = ((x + dx).clamp(0, w as i64 - 1), (y + dy).clamp(0, h as i64 - 1));
                        let k = y as usize * w as usize + x as usize;
                        for (o, (a, b)) in off.iter_mut().zip(px[k].iter().zip(&second[k])) {
                            *o += (a - b) / 9.0;
                        }
                    }
                    let far = off.iter().map(|v| v * v).sum::<f32>();
                    let like = (-far / (u[2] * u[2])).exp();
                    let c = second[k];
                    std::array::from_fn(|j| (c[j] + (p[j] - c[j]) * like) * u[1])
                }
            };
            for (s, a) in s.iter_mut().zip(add) {
                *s += a;
            }
        }
    }
    let straight = |p: [f32; 4]| {
        let a = p[3].max(1e-6);
        [p[0] / a, p[1] / a, p[2] / a, p[3]].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
    };
    Ok(VideoFrame {
        width: w,
        height: h,
        rgba: sum.into_iter().flat_map(straight).collect(),
        time: Rational::ZERO,
    })
}
