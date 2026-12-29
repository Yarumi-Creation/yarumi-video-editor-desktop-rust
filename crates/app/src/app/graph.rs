//! Keyframe graph in the Inspector: the curve of one animated parameter over its clip, with its keys.
//! Dragging a key moves it in time and value; clicking one cycles its easing to the next key. Bézier
//! segments have two handles to drag. Every change is one undo step.

use super::App;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::rc::Rc;
use yarumi_core::ClipId;
use yarumi_timeline::{EditCommand, Interp, Key, Param, Prop};
use yarumi_ui::{GraphKey, GraphLever, MainWindow, ParamsUi};

/// Curve samples drawn across the graph.
const SAMPLES: usize = 240;

/// The span a graph shows: source frames `head..=tail` and values `lo..=hi` (bottom to top).
struct Frame {
    head: i64,
    tail: i64,
    lo: f64,
    hi: f64,
}

impl Frame {
    fn of(p: &Param, head: i64, tail: i64) -> Self {
        let tail = tail.max(head + 1);
        let vals = (0..=SAMPLES).map(|i| p.at(head + (tail - head) * i as i64 / SAMPLES as i64));
        // Handles above or below the curve stay in view.
        let levers = segments(p, head, tail).flat_map(|(a, b)| levers(a, b)).map(|(_, v)| v);
        let (mut lo, mut hi) = vals
            .chain(levers)
            .fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
        let pad = ((hi - lo) * 0.1).max(hi.abs().max(1.0) * 0.05);
        (lo, hi) = (lo - pad, hi + pad);
        Self { head, tail, lo, hi }
    }
    fn x(&self, f: f64) -> f32 {
        ((f - self.head as f64) / (self.tail - self.head) as f64) as f32
    }
    /// 0 at the top.
    fn y(&self, v: f64) -> f32 {
        ((self.hi - v) / (self.hi - self.lo)) as f32
    }
    /// Source frame, with its fraction.
    fn time(&self, x: f32) -> f64 {
        self.head as f64 + x.clamp(0.0, 1.0) as f64 * (self.tail - self.head) as f64
    }
    fn frame(&self, x: f32) -> i64 {
        self.time(x).round() as i64
    }
    fn value(&self, y: f32) -> f64 {
        self.hi - y as f64 * (self.hi - self.lo)
    }
}

/// Neighbouring keys whose segment shows between `head` and `tail`.
fn segments(p: &Param, head: i64, tail: i64) -> impl Iterator<Item = (Key, Key)> {
    let pairs = p.keys.windows(2).map(|w| (w[0], w[1]));
    pairs.filter(move |(a, b)| a.frame <= tail && b.frame >= head)
}

/// Time and value of the two Bézier handles between two keys; none for other curves.
fn levers(a: Key, b: Key) -> Vec<(f64, f64)> {
    let Interp::Bezier([x1, y1, x2, y2]) = a.interp else {
        return Vec::new();
    };
    let (span, change) = ((b.frame - a.frame) as f64, b.value - a.value);
    let at = |x: f64, y: f64| (a.frame as f64 + x * span, a.value + y * change);
    vec![at(x1, y1), at(x2, y2)]
}

/// The curve from `a` to `b` with one handle moved to `time` and `value`. Between equal values there is no
/// change to shape, so the handle only moves in time.
fn drag_lever(a: Key, b: Key, second: bool, time: f64, value: f64) -> Interp {
    let Interp::Bezier(mut h) = a.interp else {
        return a.interp;
    };
    let round = |v: f64| (v * 1000.0).round() / 1000.0;
    let i = if second { 2 } else { 0 };
    h[i] = round(((time - a.frame as f64) / (b.frame - a.frame) as f64).clamp(0.0, 1.0));
    let change = b.value - a.value;
    if change != 0.0 {
        h[i + 1] = round(((value - a.value) / change).clamp(-4.0, 5.0));
    }
    Interp::Bezier(h)
}

/// `p` with its key at `from` moved to `to` (kept between its neighbours and inside `head..=tail`) and
/// set to `value`; `None` when there is no key at `from`.
fn drag_key(p: &Param, from: i64, to: i64, value: f64, (head, tail): (i64, i64)) -> Option<Param> {
    let i = p.keys.iter().position(|k| k.frame == from)?;
    let lo = if i > 0 { p.keys[i - 1].frame + 1 } else { head };
    let hi = p.keys.get(i + 1).map_or(tail, |k| k.frame - 1);
    let mut out = p.clone();
    out.keys[i] = Key {
        frame: to.clamp(lo, hi.max(lo)),
        value,
        ..p.keys[i]
    };
    Some(out)
}

/// The key whose curve is in effect at source frame `f`: the last one at or before it that has a next key.
fn segment_at(p: &Param, f: i64) -> Option<Key> {
    let i = p.keys.partition_point(|k| k.frame <= f).checked_sub(1)?;
    p.keys.get(i + 1).map(|_| p.keys[i])
}

fn next_interp(i: Interp) -> Interp {
    match i {
        Interp::Linear => Interp::Ease,
        Interp::Ease => Interp::PRESETS[4].1,
        Interp::Bezier(_) => Interp::Hold,
        Interp::Hold => Interp::Linear,
    }
}

impl App {
    /// The clip and parameter the graph shows, while it is still an Inspector row and animated.
    fn graph_target(&self) -> Option<(ClipId, Prop, usize)> {
        let prop = self.graph?;
        let rows = self.param_rows();
        let i = rows.iter().position(|(_, p)| *p == prop)?;
        let id = rows[i].0;
        self.clip(id)?.params.get(prop).animated().then_some((id, prop, i))
    }

    pub(super) fn refresh_graph(&self, ui: &MainWindow) {
        let g = ui.global::<ParamsUi>();
        let Some((id, prop, row)) = self.graph_target() else {
            g.set_graph_row(-1);
            return;
        };
        let Some(c) = self.clip(id) else { return };
        let p = c.params.get(prop);
        let fr = Frame::of(p, c.source_in, c.source_in + c.duration - 1);
        let ys: Vec<f32> = (0..=SAMPLES)
            .map(|i| fr.y(p.at(fr.head + (fr.tail - fr.head) * i as i64 / SAMPLES as i64)))
            .collect();
        let (lo, hi): (Vec<f32>, Vec<f32>) = ys.windows(2).map(|w| (w[0].min(w[1]), w[0].max(w[1]))).unzip();
        let keys: Vec<GraphKey> = p
            .keys
            .iter()
            .filter(|k| (fr.head..=fr.tail).contains(&k.frame))
            .map(|k| GraphKey {
                x: fr.x(k.frame as f64),
                y: fr.y(k.value),
                interp: match k.interp {
                    Interp::Linear => "linear",
                    Interp::Ease => "ease",
                    Interp::Bezier(_) => "curve",
                    Interp::Hold => "hold",
                }
                .into(),
            })
            .collect();
        let set = |cur: ModelRc<f32>, v: Vec<f32>, put: &dyn Fn(ModelRc<f32>)| {
            if cur.iter().ne(v.iter().copied()) {
                put(ModelRc::from(Rc::new(VecModel::from(v))));
            }
        };
        set(g.get_graph_lo(), lo, &|m| g.set_graph_lo(m));
        set(g.get_graph_hi(), hi, &|m| g.set_graph_hi(m));
        g.set_graph_keys(ModelRc::from(Rc::new(VecModel::from(keys))));
        let shown: Vec<GraphLever> = segments(p, fr.head, fr.tail)
            .flat_map(|(a, b)| {
                let ends = levers(a, b).into_iter().zip([(a, false), (b, true)]);
                ends.map(move |((t, v), (key, second))| (t, v, key, second, a.frame))
            })
            .map(|(t, v, key, second, from)| GraphLever {
                x: fr.x(t),
                y: fr.y(v),
                key_x: fr.x(key.frame as f64),
                key_y: fr.y(key.value),
                second,
                frame: from as i32,
            })
            .collect();
        g.set_graph_levers(ModelRc::from(Rc::new(VecModel::from(shown))));
        let here = segment_at(p, c.source_frame(self.playhead)).map(|k| k.interp);
        g.set_graph_preset(here.map_or(-1, |i| {
            let same = Interp::PRESETS.iter().position(|(_, p)| *p == i);
            same.map_or(-2, |n| n as i32)
        }));
        let sf = c.source_frame(self.playhead);
        g.set_graph_playhead(if c.contains(self.playhead) {
            fr.x(sf as f64)
        } else {
            -1.0
        });
        let (_, _, decimals) = super::params::unit(prop);
        let label = |v: f64| format!("{v:.*}", decimals.max(0) as usize);
        g.set_graph_top(label(fr.hi).into());
        g.set_graph_bottom(label(fr.lo).into());
        g.set_graph_title(
            format!(
                "{} — drag keys and handles, click a key to change its curve",
                prop.label()
            )
            .into(),
        );
        g.set_graph_row(row as i32);
    }

    /// Edits the graphed parameter of its clip as one undo step.
    fn graph_edit(&mut self, f: impl FnOnce(&Param, &Frame, Prop) -> Option<Param>, what: &str) {
        let Some((id, prop, _)) = self.graph_target() else {
            return;
        };
        let Some(c) = self.clip(id) else { return };
        let p = c.params.get(prop);
        let fr = Frame::of(p, c.source_in, c.source_in + c.duration - 1);
        let Some(new) = f(p, &fr, prop) else { return };
        let mut params = c.params.clone();
        *params.get_mut(prop) = new;
        if self.exec(EditCommand::SetParams {
            clip: id,
            params: Box::new(params),
        }) {
            self.status(format!("{} keyframe {what}", prop.label()), false);
        }
        self.refresh();
    }

    fn graph_key(&self, i: usize) -> Option<Key> {
        let (id, prop, _) = self.graph_target()?;
        let c = self.clip(id)?;
        let (head, tail) = (c.source_in, c.source_in + c.duration - 1);
        c.params
            .get(prop)
            .keys
            .iter()
            .filter(|k| (head..=tail).contains(&k.frame))
            .nth(i)
            .copied()
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<ParamsUi>();
    let a = app.clone();
    g.on_show_graph(move |row| {
        let mut a = a.borrow_mut();
        let prop = a.param_rows().get(row.max(0) as usize).map(|(_, p)| *p);
        a.graph = if a.graph == prop { None } else { prop };
        a.refresh();
    });
    let a = app.clone();
    g.on_graph_drag(move |i, x, y| {
        let mut a = a.borrow_mut();
        let Some(key) = a.graph_key(i.max(0) as usize) else {
            return;
        };
        a.graph_edit(
            |p, fr, prop| {
                let (lo, hi) = prop.range();
                // Rounded to 1/1000 so typed and dragged values read the same.
                let v = ((fr.value(y) * 1000.0).round() / 1000.0).clamp(lo, hi);
                drag_key(p, key.frame, fr.frame(x), v, (fr.head, fr.tail))
            },
            "moved",
        );
    });
    let a = app.clone();
    g.on_graph_scrub(move |x| {
        let mut a = a.borrow_mut();
        let Some((id, _, _)) = a.graph_target() else { return };
        if let Some(c) = a.clip(id) {
            // The graph spans the clip.
            let frame = c.start + (x.clamp(0.0, 1.0) as f64 * (c.duration - 1) as f64).round() as i64;
            a.scrub_to(frame);
        }
    });
    let names = Interp::PRESETS.map(|(n, _)| slint::SharedString::from(n));
    g.set_graph_presets(ModelRc::from(Rc::new(VecModel::from(names.to_vec()))));
    let a = app.clone();
    g.on_graph_lever(move |frame, second, x, y| {
        a.borrow_mut().graph_edit(
            |p, fr, _| {
                let i = p.keys.iter().position(|k| k.frame == frame as i64)?;
                let mut out = p.clone();
                out.keys[i].interp = drag_lever(p.keys[i], *p.keys.get(i + 1)?, second, fr.time(x), fr.value(y));
                Some(out)
            },
            "curve changed",
        );
    });
    let a = app.clone();
    g.on_graph_ease(move |i| {
        let mut a = a.borrow_mut();
        let Some(&(_, interp)) = Interp::PRESETS.get(i.max(0) as usize) else {
            return;
        };
        let Some((id, prop, _)) = a.graph_target() else { return };
        let key = a
            .clip(id)
            .and_then(|c| segment_at(c.params.get(prop), c.source_frame(a.playhead)));
        let Some(key) = key else {
            return a.status("Put the playhead between two keyframes to choose the curve there", true);
        };
        a.graph_edit(
            |p, _, _| {
                let mut out = p.clone();
                out.set_interp(key.frame, interp).then_some(out)
            },
            "curve changed",
        );
    });
    let a = app.clone();
    g.on_graph_interp(move |i| {
        let mut a = a.borrow_mut();
        let Some(key) = a.graph_key(i.max(0) as usize) else {
            return;
        };
        a.graph_edit(
            |p, _, _| {
                let mut out = p.clone();
                let k = out.keys.iter_mut().find(|k| k.frame == key.frame)?;
                k.interp = next_interp(k.interp);
                Some(out)
            },
            "easing changed",
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_drag_between_their_neighbours_and_easing_cycles() {
        let mut p = Param {
            value: 0.0,
            keys: Vec::new(),
            expr: None,
        };
        for (f, v) in [(10, 0.0), (20, 50.0), (30, 100.0)] {
            p.keys.push(Key {
                frame: f,
                value: v,
                interp: Interp::Linear,
            });
        }
        let moved = drag_key(&p, 20, 25, 70.0, (0, 40)).unwrap();
        assert_eq!((moved.keys[1].frame, moved.keys[1].value), (25, 70.0));
        // Past a neighbour it stops one frame short; the clip bounds hold too.
        assert_eq!(drag_key(&p, 20, 35, 0.0, (0, 40)).unwrap().keys[1].frame, 29);
        assert_eq!(drag_key(&p, 10, -5, 0.0, (0, 40)).unwrap().keys[0].frame, 0);
        assert!(drag_key(&p, 15, 16, 0.0, (0, 40)).is_none());
        let four = (0..4).fold(Interp::Linear, |i, _| next_interp(i));
        assert_eq!(four, Interp::Linear);
        // Handles: dragged in time and value, kept between the keys in time.
        let (mut a, b) = (p.keys[0], p.keys[1]);
        a.interp = Interp::Bezier([0.2, 0.0, 0.8, 1.0]);
        assert_eq!(levers(a, b), [(12.0, 0.0), (18.0, 50.0)]);
        assert_eq!(
            drag_lever(a, b, false, 15.0, 75.0),
            Interp::Bezier([0.5, 1.5, 0.8, 1.0])
        );
        assert_eq!(drag_lever(a, b, true, 99.0, 25.0), Interp::Bezier([0.2, 0.0, 1.0, 0.5]));
        let flat = Key { value: 0.0, ..b };
        assert_eq!(
            drag_lever(a, flat, false, 15.0, 9.0),
            Interp::Bezier([0.5, 0.0, 0.8, 1.0])
        );
        assert_eq!(segment_at(&p, 25).map(|k| k.frame), Some(20));
        assert!(segment_at(&p, 5).is_none() && segment_at(&p, 30).is_none());
        // The frame maps back and forth, with headroom above and below the curve.
        let fr = Frame::of(&p, 0, 40);
        assert_eq!(fr.frame(fr.x(20.0)), 20);
        assert!(fr.y(100.0) > 0.0 && fr.y(0.0) < 1.0);
        assert!((fr.value(fr.y(50.0)) - 50.0).abs() < 1e-9);
    }
}
