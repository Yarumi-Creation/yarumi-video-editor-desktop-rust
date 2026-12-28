//! Recording a voice over the sequence while it plays.

use super::{App, media_asset};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use yarumi_audio::Recorder;
use yarumi_core::{SequenceId, TrackId};
use yarumi_timeline::{Clip, EditCommand, PlaceMode, Sequence, TrackKind};
use yarumi_ui::{MainWindow, MixerUi};

/// A recording that is running.
pub struct Take {
    recorder: Recorder,
    /// Where it belongs; when that is gone, it only goes into the bin.
    loaded: u64,
    sequence: SequenceId,
    track: Option<TrackId>,
    start: i64,
    /// Seconds that were recorded before the sequence was heard to play.
    lead: Option<f64>,
    shown: u64,
}

/// `Music/Yarumi/Recording <n>.wav` with the first free number.
fn new_file() -> Option<PathBuf> {
    let dirs = directories::UserDirs::new()?;
    let dir = dirs.audio_dir().unwrap_or(dirs.home_dir()).join("Yarumi");
    (1..)
        .map(|n| dir.join(format!("Recording {n}.wav")))
        .find(|p| !p.exists())
}

/// The track asked for when it is empty from `start` to `end`, else the first sound track that is.
fn free_track(seq: &Sequence, wanted: Option<TrackId>, start: i64, end: i64) -> Option<TrackId> {
    let mut free: Vec<_> = seq
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio && !t.locked && t.clips_in_range(start, end).is_empty())
        .collect();
    free.sort_by_key(|t| Some(t.id) != wanted);
    free.first().map(|t| t.id)
}

impl App {
    pub(super) fn recording(&self) -> bool {
        self.take.is_some()
    }

    /// Records from the playhead on, or ends the recording.
    pub(super) fn toggle_record(&mut self, track: Option<TrackId>) {
        if self.recording() {
            return self.end_recording();
        }
        let Some(path) = new_file() else {
            return self.status("There is no folder for recordings on this system", true);
        };
        self.source_stop();
        self.transport.stop();
        self.sync_audio();
        let recorder = match Recorder::start(path, self.settings.audio_input.clone()) {
            Ok(r) => r,
            Err(e) => return self.status(format!("Could not record: {e}"), true),
        };
        self.take = Some(Take {
            recorder,
            loaded: self.loaded,
            sequence: self.seq().id,
            track,
            start: self.playhead,
            lead: None,
            shown: u64::MAX,
        });
        if self.playhead < self.seq().duration() {
            self.transport.start(self.playhead, 1);
            self.sync_audio();
        }
        self.refresh();
    }

    /// Called every UI tick.
    pub(super) fn record_tick(&mut self) {
        let position = self.audio.position().zip(self.audio.sample_rate());
        let from = self.seq().rate;
        let Some(t) = &mut self.take else { return };
        if t.lead.is_none()
            && let Some((pos, rate)) = position
        {
            let start = from.frame_to_sample(t.start, rate);
            if pos > start {
                let heard = (pos - start) as f64 / rate as f64;
                t.lead = Some((t.recorder.seconds() - heard).max(0.0));
            }
        }
        let peak = t.recorder.take_peak();
        let tenth = (t.recorder.seconds() * 10.0) as u64;
        if tenth == t.shown {
            return;
        }
        t.shown = tenth;
        let level = if peak >= 1.0 {
            "too loud, it is cut off".into()
        } else if peak > 0.0 {
            format!("{:.0} dB", 20.0 * peak.log10())
        } else {
            "silent".into()
        };
        let text = format!(
            "● Recording {:.1} s from {} · {level} · Space ends it",
            tenth as f64 / 10.0,
            t.recorder.device
        );
        self.status(text, peak >= 1.0);
    }

    pub(super) fn end_recording(&mut self) {
        let Some(t) = self.take.take() else { return };
        self.transport.stop();
        self.sync_audio();
        let path = t.recorder.path.clone();
        let whole = t.recorder.finish();
        if t.loaded != self.loaded {
            return self.status(
                format!("Another project was opened; the recording is in {}", path.display()),
                true,
            );
        }
        let asset = match yarumi_media::probe(&path) {
            Ok(info) => media_asset(path.clone(), info),
            Err(e) => return self.status(format!("Nothing usable was recorded: {e}"), true),
        };
        let (id, name) = (asset.id, asset.name.clone());
        let length = self.asset_streams(&asset).ok().and_then(|s| s.2);
        self.project.assets.push(asset);
        self.assets_dirty = true;
        let lead = (t.lead.unwrap_or(0.0) * self.seq().rate.to_f64()).round() as i64;
        let frames = length.unwrap_or(0) - lead;
        let mut placed = false;
        if self.seq().id == t.sequence && frames > 0 {
            let end = t.start + frames;
            if free_track(self.seq(), t.track, t.start, end).is_none() {
                self.exec(EditCommand::AddTrack { kind: TrackKind::Audio });
            }
            if let Some(track) = free_track(self.seq(), t.track, t.start, end) {
                let mut clip = Clip::new(id, name.clone(), t.start, frames, length);
                clip.source_in = lead;
                self.selection = [clip.id].into();
                placed = self.exec(EditCommand::PlaceMany {
                    items: vec![(track, clip)],
                    mode: PlaceMode::Overwrite,
                });
            }
        }
        self.refresh();
        match whole {
            Err(e) => self.status(format!("{name}: {e}"), true),
            Ok(_) if placed => self.status(format!("Recorded {}", path.display()), false),
            Ok(_) => self.status(format!("{name} is in the bin; it was not put on the timeline"), true),
        }
    }

    /// Records from the next input: the system's default, then each by name.
    fn next_input(&mut self) {
        let names = yarumi_audio::input_devices();
        self.settings.audio_input = match &self.settings.audio_input {
            None => names.first(),
            Some(now) => names.iter().position(|n| n == now).and_then(|i| names.get(i + 1)),
        }
        .cloned();
        self.save_settings();
        self.refresh();
    }

    pub(super) fn refresh_record(&self, g: &MixerUi) {
        g.set_recording(self.recording());
        let input = self.settings.audio_input.as_deref().unwrap_or("system default");
        g.set_input(input.into());
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<RefCell<App>>) {
    let g = ui.global::<MixerUi>();
    let a = app.clone();
    g.on_record(move || a.borrow_mut().toggle_record(None));
    let a = app.clone();
    g.on_next_input(move || a.borrow_mut().next_input());
}

#[cfg(test)]
#[test]
fn a_recording_goes_where_there_is_room() {
    let mut seq = Sequence::new("s", yarumi_core::FrameRate::fps(25), 320, 240);
    let sound: Vec<usize> = (0..seq.tracks.len())
        .filter(|t| seq.tracks[*t].kind == TrackKind::Audio)
        .collect();
    let ids: Vec<TrackId> = sound.iter().map(|t| seq.tracks[*t].id).collect();
    assert_eq!(free_track(&seq, None, 0, 50), Some(ids[0]));
    assert_eq!(free_track(&seq, Some(ids[1]), 0, 50), Some(ids[1]));
    let clip = |at| Clip::new(yarumi_core::AssetId::new(), "c", at, 10, None);
    seq.tracks[sound[1]].clips.push(clip(40));
    assert_eq!(
        free_track(&seq, Some(ids[1]), 0, 50),
        Some(ids[0]),
        "nothing is recorded over"
    );
    assert_eq!(free_track(&seq, Some(ids[1]), 0, 40), Some(ids[1]));
    seq.tracks[sound[0]].clips.push(clip(0));
    assert_eq!(free_track(&seq, None, 0, 50), None);
}
