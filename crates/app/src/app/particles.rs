//! Settings of particles clips in the Inspector that take no keyframes; the numbers are ordinary parameter rows.

use super::App;
use super::motion::{hex, parse_hex};
use super::vfx::{layer_name, put};
use slint::{ComponentHandle, SharedString};
use std::rc::Rc;
use yarumi_core::ClipId;
use yarumi_project::AssetSource;
use yarumi_timeline::{Colours, EditCommand, Emitter, Look, Particles, TrackKind};
use yarumi_ui::{MainWindow, ParamsUi};

impl App {
    pub(super) fn particles_clip(&self, id: ClipId) -> Option<Particles> {
        let c = self.clip(id)?;
        self.is_source(id, &AssetSource::Particles {}).then_some(c.particles)
    }

    fn selected_particles(&self) -> Option<(ClipId, Particles)> {
        let (id, _) = *self.param_rows().first()?;
        Some((id, self.particles_clip(id)?))
    }

    /// Layers with a picture that particles can come from or look like, topmost first.
    fn particle_layers(&self) -> Vec<(ClipId, String)> {
        let seq = self.seq();
        let video = seq.tracks.iter().enumerate().rev();
        let video = video.filter(|(_, t)| t.kind == TrackKind::Video);
        let clips = video.flat_map(|(t, track)| track.clips.iter().enumerate().map(move |(i, c)| ((t, i), c)));
        clips
            .filter(|(_, c)| self.has_picture(c.asset) && !self.is_source(c.id, &AssetSource::Particles {}))
            .map(|(at, c)| (c.id, layer_name(seq, at).to_string()))
            .collect()
    }

    pub(super) fn refresh_particles(&self, g: &ParamsUi) {
        let shown = self.selected_particles();
        g.set_has_particles(shown.is_some());
        let Some((id, p)) = shown else { return };
        let place = |i: Option<usize>| i.map_or(-1, |i| i as i32);
        g.set_particle_emitter(place(Emitter::ALL.iter().position(|e| *e == p.emitter)));
        g.set_particle_look(place(Look::ALL.iter().position(|l| *l == p.look)));
        g.set_particle_colour(place(Colours::ALL.iter().position(|c| *c == p.colours)));
        g.set_particle_start(hex(p.start).into());
        g.set_particle_end(hex(p.end).into());
        g.set_particle_burst(p.burst.to_string().into());
        g.set_particle_seed(p.seed.to_string().into());
        g.set_particle_add(p.add);
        g.set_particle_running(p.running);
        let layers = self.particle_layers();
        let name = |wanted: bool, id: Option<ClipId>| -> SharedString {
            let found = layers.iter().find(|(l, _)| Some(*l) == id);
            match wanted {
                true => found.map_or("Choose a layer…", |(_, n)| n).into(),
                false => "".into(),
            }
        };
        g.set_particle_from(name(p.emitter == Emitter::Layer, p.from));
        g.set_particle_sprite(name(p.look == Look::Layer, p.sprite));
        let names = layers.iter().map(|(_, n)| n.as_str().into());
        put(g.get_particle_layers(), names.collect(), |m| g.set_particle_layers(m));
        let flat = self.clip(id).is_some_and(|c| !c.layer.space);
        g.set_particle_note(
            match flat {
                true => "They fly in the plane of the picture. Switch the layer to 3D to let them fly in depth.",
                false => "They fly in depth and are seen through the camera. Lights do not reach them.",
            }
            .into(),
        );
    }

    fn set_particles(&mut self, what: &str, value: &str) {
        let Some((clip, mut p)) = self.selected_particles() else {
            return;
        };
        let text = value.trim();
        let i: usize = text.parse().unwrap_or(usize::MAX);
        let layers = self.particle_layers();
        let first = layers.first().map(|(id, _)| *id);
        let mut params = None;
        let mut wrong = "";
        match what {
            "preset" => {
                let Some((new, numbers)) = Particles::PRESETS.get(i).and_then(|n| Particles::preset(n)) else {
                    return;
                };
                p = Particles { seed: p.seed, ..new };
                params = Some(Box::new(numbers));
            }
            "emitter" => {
                p.emitter = Emitter::ALL.get(i).copied().unwrap_or(p.emitter);
                if p.emitter == Emitter::Layer {
                    p.from = p.from.or(first);
                }
            }
            "look" => {
                p.look = Look::ALL.get(i).copied().unwrap_or(p.look);
                if p.look == Look::Layer {
                    p.sprite = p.sprite.or(first);
                }
            }
            "colours" => p.colours = Colours::ALL.get(i).copied().unwrap_or(p.colours),
            "from" => p.from = layers.get(i).map(|(id, _)| *id),
            "sprite" => p.sprite = layers.get(i).map(|(id, _)| *id),
            "add" => p.add = !p.add,
            "running" => p.running = !p.running,
            "start" | "end" => match parse_hex(text) {
                Some(c) if what == "start" => p.start = c,
                Some(c) => p.end = c,
                None => wrong = "a colour as #RRGGBB or #RRGGBBAA",
            },
            "burst" => match text.parse() {
                Ok(n) if n <= Particles::MAX_BURST => p.burst = n,
                _ => wrong = "a whole number up to 10000",
            },
            _ => match text.parse() {
                Ok(n) => p.seed = n,
                Err(_) => wrong = "a whole number from 0 to 65535",
            },
        }
        if wrong.is_empty() {
            self.exec(EditCommand::SetParticles {
                clip,
                particles: p,
                params,
            });
        } else {
            self.status(format!("\"{text}\" is not {wrong}"), true);
        }
        self.refresh();
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<ParamsUi>();
    let list = |names: Vec<&str>| {
        let names: Vec<SharedString> = names.into_iter().map(Into::into).collect();
        slint::ModelRc::new(slint::VecModel::from(names))
    };
    g.set_particle_presets(list(Particles::PRESETS.to_vec()));
    g.set_particle_emitters(list(Emitter::ALL.map(Emitter::name).to_vec()));
    g.set_particle_looks(list(Look::ALL.map(Look::name).to_vec()));
    g.set_particle_colours(list(Colours::ALL.map(Colours::name).to_vec()));
    let a = app.clone();
    g.on_set_particles(move |what, value| a.borrow_mut().set_particles(&what, &value));
}
