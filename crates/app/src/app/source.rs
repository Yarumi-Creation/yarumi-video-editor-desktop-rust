//! The source monitor: an asset seen and heard on its own, with its own playhead, before any of it is put in a sequence.
//! Its In, Out and markers belong to the asset and are saved with the project.

use super::{App, lanes::Window, post};
use crate::preview::{Done, Preview};
use crate::transport::Transport;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use yarumi_core::{AssetId, Rational, format_timecode};
use yarumi_project::{AssetSource, Marks};
use yarumi_timeline::{Clip, PlaceMode, Sequence, TrackKind};
use yarumi_ui::{MainWindow, SourceUi};

/// Pixels the waveform is drawn in, stretched to the panel.
const WAVE: (usize, usize) = (900, 44);

pub struct State {
    pub asset: Option<AssetId>,
    /// The asset alone, as a sequence at the open sequence's rate.
    seq: Option<Sequence>,
    playhead: i64,
    transport: Transport,
    /// The audio engine plays this and not the program.
    clock: bool,
    preview: Preview,
    /// Transport and marking keys are for this monitor.
    pub focused: bool,
    /// A file being imported that is to be shown.
    pub show_next: Option<std::path::PathBuf>,
}

impl State {
    pub fn new() -> Self {
        Self {
            asset: None,
            seq: None,
            playhead: 0,
            transport: Transport::default(),
            clock: false,
            preview: Preview::spawn(|done| post(move |a| a.on_source_frame(done))),
            focused: false,
            show_next: None,
        }
    }

    pub fn clip_ids(&self) -> impl Iterator<Item = yarumi_core::ClipId> + '_ {
        self.seq
            .iter()
            .flat_map(|s| &s.tracks)
            .flat_map(|t| &t.clips)
            .map(|c| c.id)
    }
}

impl App {
    /// Shows an asset, at `frame` or where it was marked in.
    pub(super) fn open_source(&mut self, id: AssetId, frame: Option<i64>) {
        let Some(asset) = self.project.asset(id).cloned() else {
            return;
        };
        let (video, audio, len) = match self.asset_streams(&asset) {
            Ok(s) => s,
            Err(e) => return self.status(e, true),
        };
        let here = self.seq();
        let size = match &asset.source {
            AssetSource::Media { info, .. } => info.video.as_ref().map(|v| (v.width, v.height)),
            AssetSource::Sequence { id } => self.sequence_by_id(*id).map(|s| (s.width, s.height)),
            _ => None,
        };
        let (w, h) = size.unwrap_or((here.width, here.height));
        let mut seq = Sequence::new("Source", here.rate, w, h);
        let whole = len.unwrap_or_else(|| here.rate.seconds_to_frame(Rational::integer(5)));
        for (wanted, kind) in [(video, TrackKind::Video), (audio, TrackKind::Audio)] {
            if let (true, Some(t)) = (wanted, seq.tracks.iter_mut().find(|t| t.kind == kind)) {
                t.clips.push(Clip::new(id, asset.name.clone(), 0, whole, len));
            }
        }
        self.source_stop();
        self.source.asset = Some(id);
        self.source.seq = Some(seq);
        self.source.focused = true;
        let start = self.marked_range(id).map_or(0, |r| r.0);
        self.source.playhead = frame.unwrap_or(start).clamp(0, whole - 1);
        self.refresh();
    }

    fn close_source(&mut self) {
        self.source_stop();
        self.source.asset = None;
        self.source.seq = None;
        self.source.focused = false;
        self.refresh();
    }

    pub(super) fn focus_program(&mut self) {
        if self.source.focused {
            self.source.focused = false;
            if let Some(ui) = self.ui.upgrade() {
                ui.global::<SourceUi>().set_focused(false);
            }
        }
    }

    pub(super) fn source_stop(&mut self) {
        self.source.transport.stop();
        self.source_sync();
    }

    /// Sound follows the transport, at normal speed only, as in the program.
    fn source_sync(&mut self) {
        let want = self.source.transport.is_playing() && self.source.transport.speed() == 1;
        if want && !self.source.clock {
            if let (Some(sr), Some(seq)) = (self.audio.sample_rate(), &self.source.seq) {
                let plan = yarumi_audio::plan(&self.project, seq, sr);
                self.audio
                    .play(seq.rate.frame_to_sample(self.source.playhead, sr), plan);
                self.source.clock = true;
            }
        } else if !want && self.source.clock {
            self.audio.stop();
            self.source.clock = false;
        }
    }

    fn source_len(&self) -> i64 {
        self.source.seq.as_ref().map_or(0, Sequence::duration)
    }

    pub(super) fn source_transport(&mut self, action: &str) {
        let end = self.source_len() - 1;
        if end < 0 {
            return;
        }
        let at = self.source.playhead;
        match action {
            "toggle" if self.source.transport.is_playing() => self.source_stop(),
            "toggle" => {
                self.stop_program();
                if at >= end {
                    self.source.playhead = 0;
                }
                self.source.transport.start(self.source.playhead, 1);
                self.source_sync();
            }
            "stop" => self.source_stop(),
            "fwd-shuttle" | "back-shuttle" => {
                self.stop_program();
                let speed = self.source.transport.speed();
                self.source_stop();
                if speed != 0 {
                    self.source.transport.start(at, speed);
                }
                self.source
                    .transport
                    .shuttle(at, if action == "fwd-shuttle" { 1 } else { -1 });
                self.source_sync();
            }
            _ => {
                let stops = self.source_stops();
                let to = match action {
                    "start" => 0,
                    "end" => end,
                    "back" => at - 1,
                    "fwd" => at + 1,
                    "back5" => at - 5,
                    "fwd5" => at + 5,
                    "prev-edit" => stops.iter().copied().filter(|f| *f < at).max().unwrap_or(0),
                    "next-edit" => stops.iter().copied().filter(|f| *f > at).min().unwrap_or(end),
                    _ => return,
                };
                if matches!(action, "back" | "fwd") {
                    self.source_scrub(to);
                } else {
                    self.source_seek(to);
                }
            }
        }
        self.show_source_time();
    }

    fn source_seek(&mut self, to: i64) {
        self.source_stop();
        self.source.playhead = to.clamp(0, (self.source_len() - 1).max(0));
    }

    /// `source_seek`, heard.
    fn source_scrub(&mut self, to: i64) {
        let was = self.source.playhead;
        self.stop_program();
        self.source_seek(to);
        if let Some(seq) = self.source.seq.as_ref().filter(|_| self.source.playhead != was) {
            self.scrub_sound(seq, self.source.playhead);
        }
    }

    pub(super) fn source_tick(&mut self) {
        let Some(seq) = &self.source.seq else { return };
        if !self.source.transport.is_playing() {
            return;
        }
        let heard = match (self.source.clock, self.audio.position(), self.audio.sample_rate()) {
            (true, Some(pos), Some(sr)) => Rational::new(pos, sr as i64).ok().map(|t| seq.rate.seconds_to_frame(t)),
            _ => None,
        };
        let Some(frame) = heard.or_else(|| self.source.transport.frame(seq.rate)) else {
            return;
        };
        let last = seq.duration() - 1;
        if frame == self.source.playhead {
            return;
        }
        self.source.playhead = frame.clamp(0, last);
        if self.source.playhead != frame {
            self.source_stop();
        }
        self.show_source_time();
    }

    // ---------------------------------------------------------------- marks

    fn marks(&self) -> Marks {
        let id = self.source.asset;
        id.and_then(|id| self.project.marks.get(&id))
            .cloned()
            .unwrap_or_default()
    }

    /// The part of an asset between its In and Out, in frames of the open sequence; `None` when it has neither.
    pub(super) fn marked_range(&self, id: AssetId) -> Option<(i64, i64)> {
        let m = self.project.marks.get(&id)?;
        if m.start.is_none() && m.end.is_none() {
            return None;
        }
        let frame = |t: Rational| self.seq().rate.seconds_to_frame(t);
        Some((m.start.map_or(0, frame), m.end.map_or(i64::MAX, frame)))
    }

    fn source_stops(&self) -> Vec<i64> {
        let m = self.marks();
        let all = m.start.iter().chain(&m.end).chain(&m.markers);
        all.map(|t| self.seq().rate.seconds_to_frame(*t)).collect()
    }

    /// "in", "out", "clear" or "marker" at the source's playhead.
    pub(super) fn source_mark(&mut self, what: &str) {
        let Some(id) = self.source.asset else { return };
        let mut m = self.marks();
        let rate = self.seq().rate;
        let at = rate.frame_to_seconds(self.source.playhead);
        match what {
            "in" => {
                m.start = Some(at);
                m.end = m.end.filter(|e| *e > at);
            }
            "out" => {
                // The frame shown is the last one of the part.
                m.end = Some(rate.frame_to_seconds(self.source.playhead + 1));
                m.start = m.start.filter(|s| *s <= at);
            }
            "marker" => match m.markers.iter().position(|t| *t == at) {
                Some(i) => {
                    m.markers.remove(i);
                }
                None => m.markers.push(at),
            },
            _ => (m.start, m.end) = (None, None),
        }
        if m == Marks::default() {
            self.project.marks.remove(&id);
        } else {
            self.project.marks.insert(id, m);
        }
        self.assets_dirty = true;
        self.refresh();
    }

    pub(super) fn place_source(&mut self, mode: PlaceMode) {
        let row = self.project.assets.iter().position(|a| Some(a.id) == self.source.asset);
        if let Some(i) = row {
            self.place_asset(i, mode);
        }
    }

    /// Shows in the source monitor the very frame that the program shows at the playhead.
    pub(super) fn match_frame(&mut self) {
        let seq = self.seq();
        let at = self.playhead;
        let picked = self
            .selection
            .iter()
            .filter_map(|id| seq.clip(*id))
            .find(|c| c.contains(at));
        let Some(c) = picked.or_else(|| seq.top_video_clip_at(at)) else {
            return self.status("Match frame: there is no clip at the playhead", true);
        };
        let (id, frame) = (c.asset, c.media_frame(at).round() as i64);
        self.open_source(id, Some(frame));
    }

    // ---------------------------------------------------------------- showing it

    fn on_source_frame(&mut self, done: Done) {
        let Some(ui) = self.ui.upgrade() else { return };
        let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&done.rgba, done.width, done.height);
        ui.global::<SourceUi>().set_frame(slint::Image::from_rgba8(buf));
        if let Some(e) = done.errors.first() {
            self.status(format!("Source: {e}"), true);
        }
    }

    fn show_source_time(&mut self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let Some(seq) = &self.source.seq else { return };
        let g = ui.global::<SourceUi>();
        g.set_timecode(format_timecode(self.source.playhead, seq.rate).into());
        g.set_playing(self.source.transport.is_playing());
        g.set_position(self.source.playhead as f32 / seq.duration().max(1) as f32);
        let layers = self.layers_at(seq, self.source.playhead);
        // The panel is small: half the size of the program's picture is enough.
        let (w, h) = super::quality::size(seq, 2);
        self.source.preview.request(layers, w, h);
    }

    pub(super) fn refresh_source(&mut self, ui: &MainWindow) {
        let g = ui.global::<SourceUi>();
        let asset = self.source.asset.and_then(|id| self.project.asset(id)).cloned();
        let (Some(asset), Some(seq)) = (asset, self.source.seq.take()) else {
            if self.source.asset.take().is_some() {
                self.source_stop();
            }
            return g.set_open(false);
        };
        if seq.rate != self.seq().rate {
            // Another sequence is open now, which counts other frames.
            return self.open_source(asset.id, None);
        }
        let len = seq.duration().max(1);
        let has = |k| seq.tracks.iter().any(|t| t.kind == k && !t.clips.is_empty());
        let share = |t: Rational| seq.rate.seconds_to_frame(t) as f32 / len as f32;
        let m = self.marks();
        g.set_open(true);
        g.set_focused(self.source.focused);
        g.set_title(asset.name.as_str().into());
        g.set_aspect(seq.width as f32 / seq.height.max(1) as f32);
        g.set_duration(format_timecode(len, seq.rate).into());
        g.set_has_video(has(TrackKind::Video));
        g.set_has_audio(has(TrackKind::Audio));
        g.set_in_at(m.start.map_or(-1.0, share));
        g.set_out_at(m.end.map_or(-1.0, share));
        g.set_markers(ModelRc::new(VecModel::from(
            m.markers.iter().map(|t| share(*t)).collect::<Vec<_>>(),
        )));
        let track = seq
            .tracks
            .iter()
            .position(|t| t.kind == TrackKind::Audio && !t.clips.is_empty());
        let wave = track.filter(|_| !self.offline.contains(&asset.id)).and_then(|t| {
            let window = Window {
                from: 0.0,
                step: len as f64 / WAVE.0 as f64,
                w: WAVE.0,
                h: WAVE.1,
            };
            self.lanes.wave(&self.project, &seq, t, 0, window)
        });
        g.set_wave(wave.unwrap_or_default());
        self.source.seq = Some(seq);
        self.show_source_time();
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<RefCell<App>>) {
    let g = ui.global::<SourceUi>();
    let a = app.clone();
    ui.on_open_asset(move |i| {
        let mut a = a.borrow_mut();
        let id = usize::try_from(i)
            .ok()
            .and_then(|i| a.project.assets.get(i))
            .map(|a| a.id);
        if let Some(id) = id {
            a.open_source(id, None);
        }
    });
    let a = app.clone();
    g.on_transport(move |action| {
        let mut a = a.borrow_mut();
        a.source.focused = true;
        a.source_transport(&action);
    });
    let a = app.clone();
    g.on_scrub(move |share| {
        let mut a = a.borrow_mut();
        a.source.focused = true;
        let to = (share as f64 * a.source_len() as f64) as i64;
        a.source_scrub(to);
        a.show_source_time();
        if let Some(ui) = a.ui.upgrade() {
            ui.global::<SourceUi>().set_focused(true);
        }
    });
    let a = app.clone();
    g.on_mark(move |what| {
        let mut a = a.borrow_mut();
        a.source.focused = true;
        a.source_mark(&what);
    });
    let a = app.clone();
    g.on_place(move |insert| {
        a.borrow_mut().place_source(if insert {
            PlaceMode::Insert
        } else {
            PlaceMode::Overwrite
        });
    });
    let a = app.clone();
    g.on_close(move || a.borrow_mut().close_source());
}
