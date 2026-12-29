//! Audio workspace: track faders, pan, mute/solo, EQ, compressors, buses and routing (undoable edits),
//! with track, bus and master peak meters.

use super::App;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::rc::Rc;
use yarumi_core::TrackId;
use yarumi_timeline::{AuxSend, Bus, Compressor, EditCommand, TrackFx, TrackKind};
use yarumi_ui::{MainWindow, MixRow, MixerUi};

/// Workspace index of Audio in `WORKSPACES`.
const AUDIO_WORKSPACE: i32 = 5;
/// Meter fall rate per UI tick, in dB.
const DECAY_DB: f32 = 1.5;

impl App {
    fn audio_tracks(&self) -> Vec<TrackId> {
        self.seq()
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
            .map(|t| t.id)
            .collect()
    }

    fn bus_at(&self, i: i32) -> Option<Bus> {
        usize::try_from(i).ok().and_then(|i| self.seq().buses.get(i).cloned())
    }

    fn set_bus(&mut self, i: i32, done: bool, f: impl FnOnce(&mut Bus)) {
        let Some(mut bus) = self.bus_at(i) else { return };
        f(&mut bus);
        self.live_or_exec(EditCommand::SetBus { bus }, done);
    }

    fn live_or_exec(&mut self, cmd: EditCommand, done: bool) {
        if done {
            self.exec(cmd);
            self.refresh();
        } else {
            self.live(cmd);
        }
    }

    fn set_master(&mut self, volume: Option<f64>, muted: Option<bool>, done: bool) {
        let seq = self.seq();
        let cmd = EditCommand::SetMaster {
            volume: volume.unwrap_or(seq.master),
            muted: muted.unwrap_or(seq.master_muted),
        };
        self.live_or_exec(cmd, done);
    }

    /// Sends track row `i` to the next destination: master, then each bus in order, then master again.
    fn cycle_route(&mut self, i: i32) {
        let Some(track) = usize::try_from(i)
            .ok()
            .and_then(|i| self.audio_tracks().get(i).copied())
        else {
            return;
        };
        let buses: Vec<_> = self.seq().buses.iter().map(|b| b.id).collect();
        if buses.is_empty() {
            return self.status("Add a bus first (Audio workspace, Add bus)", true);
        }
        let current = self.seq().tracks.iter().find(|t| t.id == track).and_then(|t| t.bus);
        let next = match current.and_then(|b| buses.iter().position(|x| *x == b)) {
            None => Some(buses[0]),
            Some(k) => buses.get(k + 1).copied(),
        };
        self.exec(EditCommand::SetTrackBus { track, bus: next });
        self.refresh();
    }

    /// Moves track row `i`'s aux send to the next bus: none, then each bus in order, then none again.
    fn cycle_send(&mut self, i: i32) {
        let Some(track) = self.track_at(i) else { return };
        let buses: Vec<_> = self.seq().buses.iter().map(|b| b.id).collect();
        if buses.is_empty() {
            return self.status("Add a bus first (Audio workspace, Add bus)", true);
        }
        let current = self.seq().tracks.iter().find(|t| t.id == track).and_then(|t| t.send);
        let next = match current.and_then(|s| buses.iter().position(|x| *x == s.bus)) {
            None => Some(buses[0]),
            Some(k) => buses.get(k + 1).copied(),
        };
        let level = current.map_or(0.0, |s| s.level);
        self.exec(EditCommand::SetTrackSend {
            track,
            send: next.map(|bus| AuxSend { bus, level }),
        });
        self.refresh();
    }

    fn set_send_level(&mut self, i: i32, v: f32) {
        if !v.is_finite() {
            return self.status("Type a number", true);
        }
        let Some(track) = self.track_at(i) else { return };
        let Some(send) = self.seq().tracks.iter().find(|t| t.id == track).and_then(|t| t.send) else {
            return;
        };
        let level = (v as f64 * 10.0).round() / 10.0;
        self.exec(EditCommand::SetTrackSend {
            track,
            send: Some(AuxSend {
                level: if level <= -60.0 { -96.0 } else { level },
                ..send
            }),
        });
        self.refresh();
    }

    fn track_at(&self, i: i32) -> Option<TrackId> {
        usize::try_from(i)
            .ok()
            .and_then(|i| self.audio_tracks().get(i).copied())
    }

    pub(super) fn refresh_mixer(&self, ui: &MainWindow) {
        let g = ui.global::<MixerUi>();
        let comp = |c: &Compressor| {
            ModelRc::from(Rc::new(VecModel::from(
                [c.threshold_db, c.ratio, c.attack_ms, c.release_ms, c.makeup_db]
                    .map(|v| v as f32)
                    .to_vec(),
            )))
        };
        let bus_name = |id| {
            self.seq()
                .buses
                .iter()
                .find(|b| Some(b.id) == id)
                .map_or("Master".into(), |b| b.name.as_str().into())
        };
        let buses: Vec<MixRow> = self
            .seq()
            .buses
            .iter()
            .map(|b| MixRow {
                name: b.name.as_str().into(),
                volume: b.volume.max(-60.0) as f32,
                muted: b.muted,
                peak: self.track_meter.get(&b.id).copied().unwrap_or(-60.0),
                comp: comp(&b.comp),
                ..Default::default()
            })
            .collect();
        let rows: Vec<MixRow> = self
            .seq()
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
            .map(|t| MixRow {
                name: t.name.as_str().into(),
                volume: t.volume.max(-60.0) as f32,
                pan: t.pan as f32,
                muted: t.muted,
                solo: t.solo,
                peak: self.track_meter.get(&t.id).copied().unwrap_or(-60.0),
                eq_low: t.eq[0] as f32,
                eq_mid: t.eq[1] as f32,
                eq_high: t.eq[2] as f32,
                comp: comp(&t.comp),
                fx: ModelRc::from(Rc::new(VecModel::from(
                    fx_fields(&mut { t.fx }).map(|v| *v as f32).to_vec(),
                ))),
                route: bus_name(t.bus),
                send: t.send.map_or("".into(), |s| bus_name(Some(s.bus))),
                send_level: t.send.map_or(0.0, |s| s.level.max(-60.0) as f32),
            })
            .collect();
        if let Some(rows) = sync_rows(&g.get_rows(), rows) {
            g.set_rows(ModelRc::from(Rc::new(VecModel::from(rows))));
        }
        if let Some(buses) = sync_rows(&g.get_buses(), buses) {
            g.set_buses(ModelRc::from(Rc::new(VecModel::from(buses))));
        }
        self.refresh_record(&g);
        g.set_limiter(self.seq().limiter);
        g.set_master(self.seq().master.max(-60.0) as f32);
        g.set_master_muted(self.seq().master_muted);
        g.set_device(match self.audio.device() {
            Ok(d) if self.settings.audio_device.is_none() => format!("{} (system default)", d.name).into(),
            Ok(d) => d.name.as_str().into(),
            Err(e) => format!("no output device: {e}").into(),
        });
    }

    fn set_fx(&mut self, i: i32, field: i32, v: f32) {
        if !v.is_finite() {
            return self.status("Type a number; 0 is off", true);
        }
        let Some(track) = self.track_at(i) else { return };
        let Some(mut fx) = self.seq().tracks.iter().find(|t| t.id == track).map(|t| t.fx) else {
            return;
        };
        if let Some(f) = usize::try_from(field)
            .ok()
            .and_then(|n| fx_fields(&mut fx).into_iter().nth(n))
        {
            *f = (v as f64 * 10.0).round() / 10.0;
        }
        // One of the two alone would not be heard.
        if field == 5 && fx.echo > 0.0 && fx.echo_ms == 0.0 {
            fx.echo_ms = 300.0;
        } else if field == 4 && fx.echo_ms > 0.0 && fx.echo == 0.0 {
            fx.echo = 30.0;
        }
        self.exec(EditCommand::SetTrackFx { track, fx });
        self.refresh();
    }

    /// Plays on the next output device: the system's default, then each by name.
    fn next_device(&mut self) {
        let names = yarumi_audio::output_devices();
        let next = match &self.settings.audio_device {
            None => names.first(),
            Some(now) => names.iter().position(|n| n == now).and_then(|i| names.get(i + 1)),
        }
        .cloned();
        self.transport.stop();
        self.sync_audio();
        self.audio = yarumi_audio::AudioEngine::start(next.clone());
        self.settings.audio_device = next;
        self.save_settings();
        match self.audio.device().map(|d| d.name.clone()) {
            Ok(name) => self.status(format!("Playing on {name}"), false),
            Err(e) => self.status(format!("No sound: {e}"), true),
        }
        self.refresh();
    }

    /// Called every UI tick: reads device peaks and lets the meter fall smoothly.
    pub(super) fn tick_meter(&mut self) {
        let peaks = self.audio.take_peaks();
        let track_peaks = self.audio.take_track_peaks();
        let Some(ui) = self.ui.upgrade() else { return };
        if ui.get_workspace() != AUDIO_WORKSPACE {
            return;
        }
        let db = |p: f32| if p > 0.0 { (20.0 * p.log10()).max(-60.0) } else { -60.0 };
        for (shown, p) in self.meter.iter_mut().zip(peaks) {
            *shown = db(p).max(*shown - DECAY_DB);
        }
        let g = ui.global::<MixerUi>();
        g.set_peak_l(self.meter[0]);
        g.set_peak_r(self.meter[1]);
        let tracks = self.audio_tracks();
        let buses: Vec<TrackId> = self.seq().buses.iter().map(|b| b.id).collect();
        self.track_meter.retain(|t, _| tracks.contains(t) || buses.contains(t));
        for (ids, rows) in [(tracks, g.get_rows()), (buses, g.get_buses())] {
            for (i, t) in ids.iter().enumerate() {
                let shown = self.track_meter.entry(*t).or_insert(-60.0);
                *shown = db(track_peaks.get(t).copied().unwrap_or(0.0)).max(*shown - DECAY_DB);
                if let Some(mut r) = rows.row_data(i)
                    && r.peak != *shown
                {
                    r.peak = *shown;
                    rows.set_row_data(i, r);
                }
            }
        }
    }

    /// `done`: the control was let go; before that the change is only heard.
    fn mix(&mut self, i: i32, volume: Option<f64>, pan: Option<f64>, done: bool) {
        let Some(track) = usize::try_from(i)
            .ok()
            .and_then(|i| self.audio_tracks().get(i).copied())
        else {
            return;
        };
        self.live_or_exec(EditCommand::SetTrackMix { track, volume, pan }, done);
    }

    fn mix_toggle(&mut self, i: i32, what: &str) {
        let Some(track) = usize::try_from(i)
            .ok()
            .and_then(|i| self.audio_tracks().get(i).copied())
        else {
            return;
        };
        let Some(t) = self.seq().tracks.iter().find(|t| t.id == track) else {
            return;
        };
        let (muted, solo) = match what {
            "mute" => (Some(!t.muted), None),
            _ => (None, Some(!t.solo)),
        };
        self.exec(EditCommand::SetTrackFlags {
            track,
            locked: None,
            hidden: None,
            muted,
            solo,
            targeted: None,
        });
        self.refresh();
    }
}

/// Updates `current` in place when it has the same number of rows (so a drag in progress is not reset);
/// otherwise returns `rows` for the caller to install.
fn sync_rows(current: &ModelRc<MixRow>, rows: Vec<MixRow>) -> Option<Vec<MixRow>> {
    let Some(m) = current
        .as_any()
        .downcast_ref::<VecModel<MixRow>>()
        .filter(|m| m.row_count() == rows.len())
    else {
        return Some(rows);
    };
    for (i, r) in rows.into_iter().enumerate() {
        // Model handles never compare equal, so compare the compressor values themselves.
        let same = m.row_data(i).is_some_and(|o| {
            MixRow {
                comp: r.comp.clone(),
                fx: r.fx.clone(),
                ..o.clone()
            } == r
                && o.comp.iter().eq(r.comp.iter())
                && o.fx.iter().eq(r.fx.iter())
        });
        if !same {
            m.set_row_data(i, r);
        }
    }
    None
}

/// Decibels of a fader's position; its bottom is silence.
fn fader(v: f32) -> f64 {
    let v = (v as f64 * 10.0).round() / 10.0;
    if v <= -60.0 { -96.0 } else { v }
}

/// In the order of `MixRow.fx`.
fn fx_fields(fx: &mut TrackFx) -> [&mut f64; 8] {
    [
        &mut fx.low_cut,
        &mut fx.high_cut,
        &mut fx.gate_db,
        &mut fx.deess_db,
        &mut fx.echo_ms,
        &mut fx.echo,
        &mut fx.reverb,
        &mut fx.denoise_db,
    ]
}

/// Applies compressor field `field` (index into `MixRow.comp`) to `c`, rounded to 0.1.
fn set_comp_field(c: &mut Compressor, field: i32, v: f32) {
    let v = (v as f64 * 10.0).round() / 10.0;
    match field {
        0 => c.threshold_db = v,
        1 => c.ratio = v,
        2 => c.attack_ms = v,
        3 => c.release_ms = v,
        _ => c.makeup_db = v,
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<MixerUi>();
    let a = app.clone();
    g.on_set_volume(move |i, v, done| a.borrow_mut().mix(i, Some(fader(v)), None, done));
    let a = app.clone();
    g.on_set_pan(move |i, v, done| {
        a.borrow_mut()
            .mix(i, None, Some((v as f64 * 100.0).round() / 100.0), done)
    });
    let a = app.clone();
    ui.on_track_volume(move |row, v, done| {
        let mut a = a.borrow_mut();
        let Some(track) = a.rows.get(row as usize).map(|r| a.seq().tracks[r.track].id) else {
            return;
        };
        let cmd = EditCommand::SetTrackMix {
            track,
            volume: Some(fader(v)),
            pan: None,
        };
        a.live_or_exec(cmd, done);
    });
    let a = app.clone();
    g.on_set_master(move |v, done| a.borrow_mut().set_master(Some(fader(v)), None, done));
    let a = app.clone();
    g.on_mute_master(move || {
        let mut a = a.borrow_mut();
        let muted = !a.seq().master_muted;
        a.set_master(None, Some(muted), true);
    });
    let a = app.clone();
    g.on_set_eq(move |i, band, db| {
        let mut a = a.borrow_mut();
        let Some(track) = usize::try_from(i).ok().and_then(|i| a.audio_tracks().get(i).copied()) else {
            return;
        };
        let Some(mut eq) = a.seq().tracks.iter().find(|t| t.id == track).map(|t| t.eq) else {
            return;
        };
        if !db.is_finite() {
            return;
        }
        eq[band.clamp(0, 2) as usize] = (db as f64 * 10.0).round() / 10.0;
        a.exec(EditCommand::SetTrackEq { track, eq });
        a.refresh();
    });
    let a = app.clone();
    g.on_set_comp(move |i, field, v| {
        let mut a = a.borrow_mut();
        let Some(track) = usize::try_from(i).ok().and_then(|i| a.audio_tracks().get(i).copied()) else {
            return;
        };
        let Some(mut c) = a.seq().tracks.iter().find(|t| t.id == track).map(|t| t.comp) else {
            return;
        };
        if !v.is_finite() {
            a.status("Type a number", true);
            return;
        }
        set_comp_field(&mut c, field, v);
        a.exec(EditCommand::SetTrackComp { track, comp: c });
        a.refresh();
    });
    let a = app.clone();
    g.on_set_fx(move |i, field, v| a.borrow_mut().set_fx(i, field, v));
    let a = app.clone();
    g.on_next_device(move || a.borrow_mut().next_device());
    let a = app.clone();
    g.on_set_limiter(move |on| {
        let mut a = a.borrow_mut();
        a.exec(EditCommand::SetLimiter { on });
        a.refresh();
    });
    let a = app.clone();
    g.on_toggle(move |i, what| a.borrow_mut().mix_toggle(i, &what));
    let a = app.clone();
    g.on_add_bus(move || {
        let mut a = a.borrow_mut();
        a.exec(EditCommand::AddBus);
        a.refresh();
    });
    let a = app.clone();
    g.on_remove_bus(move |i| {
        let mut a = a.borrow_mut();
        if let Some(b) = a.bus_at(i) {
            a.exec(EditCommand::RemoveBus { bus: b.id });
            a.refresh();
        }
    });
    let a = app.clone();
    g.on_set_bus_volume(move |i, v, done| a.borrow_mut().set_bus(i, done, |b| b.volume = fader(v)));
    let a = app.clone();
    g.on_toggle_bus_mute(move |i| a.borrow_mut().set_bus(i, true, |b| b.muted = !b.muted));
    let a = app.clone();
    g.on_set_bus_comp(move |i, field, v| {
        let mut a = a.borrow_mut();
        if !v.is_finite() {
            return a.status("Type a number", true);
        }
        a.set_bus(i, true, |b| set_comp_field(&mut b.comp, field, v));
    });
    let a = app.clone();
    g.on_cycle_route(move |i| a.borrow_mut().cycle_route(i));
    let a = app.clone();
    g.on_cycle_send(move |i| a.borrow_mut().cycle_send(i));
    let a = app.clone();
    g.on_set_send_level(move |i, v| a.borrow_mut().set_send_level(i, v));
}
