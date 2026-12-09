//! Keyframe graph in the Inspector: the curve of one animated parameter over its clip, with its keys.
//! Dragging a key moves it in time and value; clicking one cycles its easing to the next key (linear,
//! ease, hold). Every change is one undo step.

use super::App;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::rc::Rc;
use yarumi_core::ClipId;
use yarumi_timeline::{EditCommand, Interp, Key, Param, Prop};
use yarumi_ui::{GraphKey, MainWindow, ParamsUi};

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
        let (mut lo, mut hi) = vals.fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
        let pad = ((hi - lo) * 0.1).max(hi.abs().max(1.0) * 0.05);
        (lo, hi) = (lo - pad, hi + pad);
        Self { head, tail, lo, hi }
    }
    fn x(&self, f: i64) -> f32 {
        ((f - self.head) as f64 / (self.tail - self.head) as f64) as f32
    }
    /// 0 at the top.
    fn y(&self, v: f64) -> f32 {
        ((self.hi - v) / (self.hi - self.lo)) as f32
    }
    fn frame(&self, x: f32) -> i64 {
        self.head + ((x.clamp(0.0, 1.0) as f64) * (self.tail - self.head) as f64).round() as i64
    }
    fn value(&self, y: f32) -> f64 {
        self.hi - y as f64 * (self.hi - self.lo)
    }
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

fn next_interp(i: Interp) -> Interp {
    match i {
        Interp::Linear => Interp::Ease,
        Interp::Ease => Interp::Hold,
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
                x: fr.x(k.frame),
                y: fr.y(k.value),
                interp: match k.interp {
                    Interp::Linear => "linear",
                    Interp::Ease => "ease",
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
        let sf = c.source_frame(self.playhead);
        g.set_graph_playhead(if c.contains(self.playhead) { fr.x(sf) } else { -1.0 });
        let (_, _, decimals) = super::params::unit(prop);
        let label = |v: f64| format!("{v:.*}", decimals.max(0) as usize);
        g.set_graph_top(label(fr.hi).into());
        g.set_graph_bottom(label(fr.lo).into());
        g.set_graph_title(format!("{} — drag keys, click one to change its easing", prop.label()).into());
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
        assert_eq!(next_interp(next_interp(next_interp(Interp::Linear))), Interp::Linear);
        // The frame maps back and forth, with headroom above and below the curve.
        let fr = Frame::of(&p, 0, 40);
        assert_eq!(fr.frame(fr.x(20)), 20);
        assert!(fr.y(100.0) > 0.0 && fr.y(0.0) < 1.0);
        assert!((fr.value(fr.y(50.0)) - 50.0).abs() < 1e-9);
    }
}
