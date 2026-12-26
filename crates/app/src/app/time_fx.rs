//! Motion blur and time effects of the selected layer, and the composition's shutter.

use super::App;
use super::vfx::layer_name;
use slint::{ComponentHandle, SharedString};
use std::rc::Rc;
use yarumi_core::ClipId;
use yarumi_timeline::{Clip, EchoLook, EditCommand, TimeFx, TimeKind, TrackKind};
use yarumi_ui::{MainWindow, ParamsUi, VfxUi};

/// Most samples of motion blur in a preview that is meant to be quick; export and a still at full quality take all.
const QUICK_SAMPLES: usize = 6;

fn number(text: &str) -> Option<i64> {
    let text = text.trim().trim_end_matches(['%', '°']).trim().replace(',', ".");
    let v = text.parse::<f64>().ok().filter(|v| v.is_finite())?;
    Some(v.round() as i64)
}

impl App {
    fn timed(&self) -> Option<&Clip> {
        let id = *self.selection.iter().next().filter(|_| self.selection.len() == 1)?;
        let (seq, c) = (self.seq(), self.clip(id)?);
        let video = seq
            .find_clip(id)
            .is_some_and(|(t, _)| seq.tracks[t].kind == TrackKind::Video);
        (seq.comp.is_some() && video && self.has_picture(c.asset)).then_some(c)
    }

    /// Layers whose light can displace the time of `me`.
    fn time_layers(&self, me: ClipId) -> Vec<(ClipId, SharedString)> {
        let seq = self.seq();
        let tracks = seq.tracks.iter().enumerate().rev();
        let tracks = tracks.filter(|(_, t)| t.kind == TrackKind::Video);
        let clips = tracks.flat_map(|(t, track)| track.clips.iter().enumerate().map(move |(i, c)| ((t, i), c)));
        clips
            .filter(|(_, c)| c.id != me && self.has_picture(c.asset))
            .map(|(at, c)| (c.id, layer_name(seq, at).into()))
            .collect()
    }

    pub(super) fn refresh_time_fx(&self, g: &ParamsUi) {
        let c = self.timed();
        g.set_has_time(c.is_some());
        let Some(c) = c else { return };
        g.set_motion_blur(c.layer.motion_blur);
        let Some(fx) = c.layer.time else {
            return g.set_time_kind(0);
        };
        let place = |i: Option<usize>| i.unwrap_or(0) as i32;
        g.set_time_kind(place(TimeKind::ALL.iter().position(|k| *k == fx.kind)) + 1);
        g.set_time_count(fx.count.to_string().into());
        g.set_time_step(fx.step.to_string().into());
        g.set_time_amount(fx.amount.to_string().into());
        g.set_time_look(place(EchoLook::ALL.iter().position(|l| *l == fx.look)));
        let layers = self.time_layers(c.id);
        let by = layers.iter().find(|(id, _)| Some(*id) == fx.by);
        g.set_time_by(by.map_or("choose…".into(), |(_, n)| n.clone()));
        let names: Vec<SharedString> = layers.into_iter().map(|(_, n)| n).collect();
        g.set_time_layers(slint::ModelRc::new(slint::VecModel::from(names)));
    }

    fn set_time(&mut self, what: &str, to: &str) {
        let Some(c) = self.timed() else { return };
        let (clip, layer) = (c.id, c.layer);
        let cmd = match (what, layer.time) {
            ("blur", _) => EditCommand::SetMotionBlur {
                clips: vec![clip],
                on: !layer.motion_blur,
            },
            ("kind", _) => {
                let kind = number(to).and_then(|i| TimeKind::ALL.get(usize::try_from(i - 1).ok()?));
                let time = kind.map(|k| TimeFx {
                    by: self.time_layers(clip).first().map(|(id, _)| *id),
                    ..TimeFx::new(*k)
                });
                if time.is_some_and(|t| t.kind == TimeKind::Displace && t.by.is_none()) {
                    return self.status(
                        "Add another layer first, such as a pattern: its light displaces the time",
                        true,
                    );
                }
                EditCommand::SetTimeFx { clip, time }
            }
            (_, Some(mut fx)) => {
                let Some(v) = number(to) else {
                    return self.status(format!("\"{to}\" is not a number"), true);
                };
                let small = v.clamp(0, 255) as u8;
                match what {
                    "count" => fx.count = small,
                    "step" => fx.step = small,
                    "amount" => fx.amount = small,
                    "look" => fx.look = EchoLook::ALL.get(small as usize).copied().unwrap_or_default(),
                    _ => fx.by = self.time_layers(clip).get(small as usize).map(|(id, _)| *id),
                }
                EditCommand::SetTimeFx { clip, time: Some(fx) }
            }
            _ => return,
        };
        self.exec(cmd);
        self.refresh();
    }

    pub(super) fn quicker(&self, layers: &mut [yarumi_compositor::Layer]) {
        use super::quality::Quality;
        let quick = match self.settings.preview_quality {
            Quality::Full => false,
            Quality::Auto => self.transport.is_playing(),
            Quality::Half | Quality::Quarter => true,
        };
        if quick {
            yarumi_compositor::fewer_samples(layers, QUICK_SAMPLES);
            // Following motion takes about a quarter of a second for every new pair of frames.
            for l in layers {
                l.visit(&mut |l| {
                    if let yarumi_compositor::Source::MediaBlend { flow, .. } = &mut l.source {
                        *flow = false;
                    }
                });
            }
        }
    }

    pub(super) fn refresh_shutter(&self, g: &VfxUi) {
        let s = self.seq().shutter();
        g.set_shutter(format!("{}°", s.angle).into());
        g.set_shutter_offset(format!("{}°", s.offset).into());
        g.set_samples(s.samples.to_string().into());
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let a = app.clone();
    ui.global::<ParamsUi>()
        .on_set_time(move |what, to| a.borrow_mut().set_time(&what, &to));
    let a = app.clone();
    ui.global::<VfxUi>().on_set_shutter(move |what, t| {
        let mut a = a.borrow_mut();
        let Some(v) = number(&t) else {
            return a.status(format!("\"{t}\" is not a number"), true);
        };
        a.set_composition(|c| match what.as_str() {
            "angle" => c.shutter.angle = v.clamp(0, 720) as u16,
            "offset" => c.shutter.offset = v.clamp(-720, 720) as i16,
            _ => c.shutter.samples = v.clamp(0, 255) as u8,
        });
    });
}
