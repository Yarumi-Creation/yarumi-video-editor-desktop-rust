//! Puppet pins in the VFX Studio: put on a layer's picture and dragged in the viewer, keyframed, turned, and hung on
//! other layers.

use super::App;
use super::vfx::{layer_name, put};
use slint::{ComponentHandle, SharedString};
use std::rc::Rc;
use yarumi_core::ClipId;
use yarumi_project::AssetSource;
use yarumi_timeline::{Clip, EditCommand, Puppet, TrackKind};
use yarumi_ui::{MainWindow, PuppetUi};

/// Grab radius of a pin in the viewer, as a fraction of the frame height.
const GRAB: f32 = 0.03;

#[derive(Default)]
pub(super) struct State {
    picked: usize,
    /// While a pin is dragged: the pins as they will be.
    live: Option<Puppet>,
    mesh: bool,
}

impl App {
    /// The layer whose pins are shown, or why it cannot have any.
    fn puppet_clip(&self) -> Result<&Clip, &'static str> {
        let c = self.plugin_target().and_then(|id| self.clip(id));
        let c = c.ok_or("Select one picture layer to bend it.")?;
        let swarm = self.is_source(c.id, &AssetSource::Particles {});
        if swarm || !self.has_picture(c.asset) {
            return Err("This layer has no picture of its own to bend.");
        }
        Ok(c)
    }

    /// `c` with the pins that are being dragged.
    fn with_live(&self, c: &Clip) -> Clip {
        let mut c = c.clone();
        if let Some(p) = &self.puppet.live {
            c.puppet = Some(p.clone());
        }
        c
    }

    /// Places of the clip's whole frame (0..1) on the canvas (0..1).
    fn puppet_place(&self, c: &Clip) -> super::mask_tool::Placement {
        let mut place = self.placed(c, self.playhead);
        place.base = (place.w as f32, place.h as f32);
        place
    }

    /// Layers a pin can hang on: all flat ones but its own.
    fn pin_layers(&self, me: ClipId) -> Vec<(ClipId, SharedString)> {
        let seq = self.seq();
        let tracks = seq.tracks.iter().enumerate().rev();
        let tracks = tracks.filter(|(_, t)| t.kind == TrackKind::Video);
        let clips = tracks.flat_map(|(t, track)| track.clips.iter().enumerate().map(move |(i, c)| ((t, i), c)));
        clips
            .filter(|(_, c)| c.id != me && !c.layer.space)
            .map(|(at, c)| (c.id, layer_name(seq, at).into()))
            .collect()
    }

    pub(super) fn refresh_puppet(&self, ui: &MainWindow) {
        let g = ui.global::<PuppetUi>();
        if !g.get_open() {
            return;
        }
        let c = match self.puppet_clip() {
            Ok(c) => {
                g.set_why("".into());
                Some(self.with_live(c))
            }
            Err(e) => {
                g.set_why(e.into());
                None
            }
        };
        let seq = self.seq();
        let bend = c.as_ref().and_then(|c| seq.bend_at(c, self.playhead));
        let (Some(c), Some(bend)) = (c, bend) else {
            g.set_picked(-1);
            g.set_mesh("".into());
            put(g.get_pins(), Vec::new(), |m| g.set_pins(m));
            put(g.get_pin_x(), Vec::new(), |m| g.set_pin_x(m));
            return;
        };
        let Some(puppet) = &c.puppet else { return };
        let layers = self.pin_layers(c.id);
        let name_of = |id: ClipId| {
            let found = layers.iter().find(|(l, _)| *l == id);
            found.map_or("(gone)".into(), |(_, n)| n.clone())
        };
        let names = puppet.pins.iter().enumerate().map(|(i, p)| match p.on {
            Some(h) => format!("Pin {} on {}", i + 1, name_of(h.layer)).into(),
            None => format!("Pin {}", i + 1).into(),
        });
        put(g.get_pins(), names.collect(), |m| g.set_pins(m));
        let picked = self.puppet.picked.min(puppet.pins.len() - 1);
        let pin = puppet.pins[picked];
        g.set_picked(picked as i32);
        g.set_turns(pin.turns);
        let turn = bend.pins[picked].2.unwrap_or_default();
        g.set_turn(format!("{}", (turn * 10.0).round() / 10.0).into());
        g.set_on_layer(pin.on.map_or("nothing".into(), |h| name_of(h.layer)));
        let choices = std::iter::once("nothing".into()).chain(layers.iter().map(|(_, n)| n.clone()));
        put(g.get_layers(), choices.collect(), |m| g.set_layers(m));
        g.set_animated(puppet.animated);
        let here = c.source_frame(self.playhead);
        g.set_on_key(puppet.animated && puppet.poses.iter().any(|p| p.frame == here));
        g.set_keys(if puppet.animated { puppet.poses.len() as i32 } else { 0 });
        g.set_detail(puppet.detail.to_string().into());
        g.set_show_mesh(self.puppet.mesh);

        let place = self.puppet_place(&c);
        let (xs, ys): (Vec<f32>, Vec<f32>) = bend.pins.iter().map(|p| place.to_canvas((p.1[0], p.1[1]))).unzip();
        put(g.get_pin_y(), ys, |m| g.set_pin_y(m));
        put(g.get_pin_x(), xs, |m| g.set_pin_x(m));
        let mut mesh = String::new();
        if self.puppet.mesh {
            let ((across, down), at) = (bend.cells(), bend.mesh());
            let aspect = seq.width as f32 / seq.height.max(1) as f32;
            let mut line = |points: &mut dyn Iterator<Item = usize>| {
                for (n, k) in points.enumerate() {
                    let (x, y) = place.to_canvas((at[k][0], at[k][1]));
                    let how = if n == 0 { "M" } else { "L" };
                    mesh += &format!("{how} {:.0} {:.0} ", x * 1000.0 * aspect, y * 1000.0);
                }
            };
            for j in 0..=down {
                line(&mut (0..=across).map(|i| j * (across + 1) + i));
            }
            for i in 0..=across {
                line(&mut (0..=down).map(|j| j * (across + 1) + i));
            }
        }
        g.set_mesh(mesh.into());
    }

    /// Changes the shown layer's pins; `change` gets them with the source frame at the playhead.
    fn edit_puppet(&mut self, change: impl FnOnce(&mut Puppet, i64) -> Result<(), String>) {
        let c = match self.puppet_clip() {
            Ok(c) => c,
            Err(e) => return self.status(e, true),
        };
        let frame = c.source_frame(self.playhead.clamp(c.start, c.end() - 1));
        let (clip, mut p) = (c.id, c.puppet.clone().unwrap_or_default());
        match change(&mut p, frame) {
            Ok(()) => {
                let puppet = Some(p).filter(|p| !p.pins.is_empty());
                self.exec(EditCommand::SetPuppet { clip, puppet });
            }
            Err(e) => self.status(e, true),
        }
        self.refresh();
    }

    fn puppet_press(&mut self, fx: f32, fy: f32) {
        let c = match self.puppet_clip() {
            Ok(c) => c,
            Err(e) => return self.status(e, true),
        };
        if !c.contains(self.playhead) {
            return self.status("Put the playhead where the layer is shown", true);
        }
        let place = self.puppet_place(c);
        let bend = self.seq().bend_at(c, self.playhead);
        let aspect = place.w as f32 / place.h as f32;
        let away = |p: [f32; 2]| {
            let (x, y) = place.to_canvas((p[0], p[1]));
            ((x - fx) * aspect).hypot(y - fy)
        };
        let pins = bend.as_ref().map_or(&[][..], |b| &b.pins);
        let near = (0..pins.len()).min_by(|a, b| away(pins[*a].1).total_cmp(&away(pins[*b].1)));
        if let Some(i) = near.filter(|i| away(pins[*i].1) < GRAB / self.look.zoom) {
            let hung = c.puppet.as_ref().is_some_and(|p| p.pins[i].on.is_some());
            self.puppet.live = c.puppet.clone().filter(|_| !hung);
            self.puppet.picked = i;
            if hung {
                self.status("This pin is moved by its layer; move that, or let the pin go", false);
            }
            return self.refresh();
        }
        // Somewhere else: a new pin, where the picture shows that place.
        let Some((x, y)) = place.to_layer((fx, fy)) else { return };
        let rest = match &bend {
            Some(b) => b.back([x, y]),
            None => Some([x, y]).filter(|p| p.iter().all(|v| (0.0..=1.0).contains(v))),
        };
        let Some(rest) = rest else {
            return self.status("Click on the layer's picture to put a pin there", true);
        };
        self.puppet.picked = pins.len();
        self.edit_puppet(|p, _| p.add(rest, aspect as f64));
    }

    fn puppet_move(&mut self, fx: f32, fy: f32) {
        let Ok(c) = self.puppet_clip() else { return };
        let (Some((x, y)), frame) = (self.puppet_place(c).to_layer((fx, fy)), c.source_frame(self.playhead)) else {
            return;
        };
        let (id, picked) = (c.id, self.puppet.picked);
        let Some(live) = &mut self.puppet.live else { return };
        live.edit(frame, |k| {
            if let Some(at) = k.at.get_mut(picked) {
                *at = [x.clamp(-1.0, 2.0), y.clamp(-1.0, 2.0)];
            }
        });
        let mut seq = self.seq().clone();
        if let Some((t, i)) = seq.find_clip(id) {
            seq.tracks[t].clips[i].puppet = self.puppet.live.clone();
        }
        let layers = self.preview_layers(&seq);
        let (w, h) = self.preview_size(&seq);
        self.preview.request(layers, w, h);
        if let Some(ui) = self.ui.upgrade() {
            self.refresh_puppet(&ui);
        }
    }

    fn puppet_release(&mut self) {
        let Some(live) = self.puppet.live.take() else { return };
        let Ok(c) = self.puppet_clip() else { return };
        if c.puppet.as_ref() != Some(&live) {
            let clip = c.id;
            self.exec(EditCommand::SetPuppet {
                clip,
                puppet: Some(live),
            });
        }
        self.refresh();
    }

    fn puppet_action(&mut self, what: &str) {
        let i = self.puppet.picked;
        match what {
            "mesh" => {
                self.puppet.mesh = !self.puppet.mesh;
                self.refresh();
            }
            "delete" => {
                self.edit_puppet(|p, _| {
                    p.remove(i.min(p.pins.len().saturating_sub(1)));
                    Ok(())
                });
                self.puppet.picked = i.saturating_sub(1);
                self.refresh();
            }
            "turns" => self.edit_puppet(|p, _| {
                let pin = p.pins.get_mut(i).ok_or("Add a pin first")?;
                pin.turns = !pin.turns;
                Ok(())
            }),
            "animate" => self.edit_puppet(|p, frame| {
                // Off keeps how it is now; on starts with that.
                p.poses = vec![p.pose(frame)];
                p.animated = !p.animated;
                Ok(())
            }),
            "key" => self.edit_puppet(|p, frame| {
                let at = p.poses.iter().position(|k| k.frame == frame);
                match at {
                    _ if !p.animated => return Err("Turn on Animate first".into()),
                    Some(_) if p.poses.len() == 1 => return Err("The last key stays; turn off Animate instead".into()),
                    Some(k) => drop(p.poses.remove(k)),
                    None => p.edit(frame, |_| {}),
                }
                Ok(())
            }),
            "reset" => self.edit_puppet(|p, frame| {
                let rest = p.pins.iter().map(|p| p.rest).collect();
                p.edit(frame, |k| {
                    k.at = rest;
                    k.turn.fill(0.0);
                });
                Ok(())
            }),
            "back" | "next" => {
                let Ok(c) = self.puppet_clip() else { return };
                let here = c.source_frame(self.playhead);
                let mut keys = c.puppet.iter().flat_map(|p| &p.poses).map(|k| k.frame);
                let to = match what {
                    "back" => keys.rfind(|k| *k < here),
                    _ => keys.find(|k| *k > here),
                };
                if let Some(to) = to {
                    self.seek((to - c.source_in + c.start).clamp(c.start, c.end() - 1));
                }
            }
            "null" => {
                let Ok(c) = self.puppet_clip() else { return };
                let at = self
                    .seq()
                    .bend_at(c, self.playhead)
                    .and_then(|b| b.pins.get(i).copied());
                let Some((_, at, _)) = at else { return };
                let (id, values) = (c.id, self.seq().place_on(c, at, self.playhead));
                self.add_generated(AssetSource::Null {}, "Bone", |c| {
                    for (prop, v) in values {
                        c.params.get_mut(prop).value = v;
                    }
                });
                let null = self.selection.iter().next().copied();
                self.selection = [id].into();
                if let Some(null) = null.filter(|n| *n != id) {
                    self.hang_pin(Some(null));
                }
                self.refresh();
            }
            _ => {}
        }
    }

    /// Hangs the picked pin on a layer, or lets it go where it is.
    fn hang_pin(&mut self, layer: Option<ClipId>) {
        let (i, frame) = (self.puppet.picked, self.playhead);
        let Ok(c) = self.puppet_clip() else { return };
        if c.layer.space {
            return self.status("Pins of a 3D layer cannot hang on other layers", true);
        }
        let seq = self.seq();
        let on = layer.and_then(|l| seq.hang(c, i, seq.clip(l)?, frame));
        let now = seq.bend_at(c, frame).and_then(|b| b.pins.get(i).copied());
        self.edit_puppet(|p, f| {
            let pin = p.pins.get_mut(i).ok_or("Add a pin first")?;
            pin.on = on;
            if let (None, Some((_, at, turn))) = (on, now) {
                p.edit(f, |k| {
                    k.at[i] = at;
                    k.turn[i] = turn.unwrap_or(k.turn[i]);
                });
            }
            Ok(())
        });
    }

    fn puppet_number(&mut self, what: &str, text: &str) {
        let number = text.trim().trim_end_matches('°').replace(',', ".").parse::<f32>();
        let Some(v) = number.ok().filter(|v| v.is_finite()) else {
            return self.status(format!("\"{text}\" is not a number"), true);
        };
        let i = self.puppet.picked;
        self.edit_puppet(|p, frame| {
            if what == "detail" {
                p.detail = (v as u32).clamp(*Puppet::DETAIL.start(), *Puppet::DETAIL.end());
                return Ok(());
            }
            let pin = p.pins.get_mut(i).ok_or("Add a pin first")?;
            if pin.on.is_some() {
                return Err("This pin is turned by its layer".into());
            }
            pin.turns = true;
            p.edit(frame, |k| k.turn[i] = v.clamp(-3600.0, 3600.0));
            Ok(())
        });
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<PuppetUi>();
    let a = app.clone();
    g.on_action(move |what| a.borrow_mut().puppet_action(&what));
    let a = app.clone();
    g.on_number(move |what, text| a.borrow_mut().puppet_number(&what, &text));
    let a = app.clone();
    g.on_pick(move |i| {
        let mut a = a.borrow_mut();
        a.puppet.picked = i.max(0) as usize;
        a.refresh();
    });
    let a = app.clone();
    g.on_hang(move |i| {
        let mut a = a.borrow_mut();
        let id = a.puppet_clip().map(|c| c.id);
        let Ok(id) = id else { return };
        let layer = usize::try_from(i - 1)
            .ok()
            .and_then(|i| a.pin_layers(id).get(i).map(|l| l.0));
        a.hang_pin(layer);
    });
    let a = app.clone();
    g.on_pressed(move |x, y| a.borrow_mut().puppet_press(x, y));
    let a = app.clone();
    g.on_moved(move |x, y| a.borrow_mut().puppet_move(x, y));
    let a = app.clone();
    g.on_released(move || a.borrow_mut().puppet_release());
}
