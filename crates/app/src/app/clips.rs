//! What is done to the selected clips as a whole: linking, grouping, copies, replacing, labels, and their own sound.

use super::{App, clipboard::pasted, drag, post};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use yarumi_core::ClipId;
use yarumi_timeline::{Clip, EditCommand, FadeShape, LinkId, PlaceMode, SoundChange, TrackKind};
use yarumi_ui::{ClipSoundUi, MainWindow};

/// Loudness that "Normalise loudness" brings a clip to, and the highest true peak either way of normalising leaves.
const LOUDNESS: f64 = -14.0;
const PEAK: f64 = -1.0;

/// The clip gain that brings sound measured at gain 0 to the target.
fn normal_gain(m: yarumi_media::Loudness, by_peak: bool) -> f64 {
    let room = PEAK - m.peak_db;
    let gain = if by_peak { room } else { (LOUDNESS - m.lufs).min(room) };
    // Down, so that rounding does not pass the peak.
    (gain * 10.0).floor() / 10.0
}

impl App {
    /// The selected clips with their track indices, in order of track and time.
    fn selected(&self) -> Vec<(usize, Clip)> {
        let tracks = self.seq().tracks.iter().enumerate();
        tracks
            .flat_map(|(t, tr)| tr.clips.iter().map(move |c| (t, c)))
            .filter(|(_, c)| self.selection.contains(&c.id))
            .map(|(t, c)| (t, c.clone()))
            .collect()
    }

    fn selected_sounds(&self) -> Vec<(usize, Clip)> {
        let mut v = self.selected();
        v.retain(|(t, _)| self.seq().tracks[*t].kind == TrackKind::Audio);
        v
    }

    pub(super) fn toggle_link(&mut self) {
        let clips: Vec<ClipId> = self.selected().iter().map(|(_, c)| c.id).collect();
        let linked = clips.iter().any(|id| self.clip(*id).is_some_and(|c| c.link.is_some()));
        if !linked && clips.len() < 2 {
            return self.status("Select two or more clips to link", true);
        }
        let link = (!linked).then(LinkId::new);
        self.exec(EditCommand::SetLink { clips, link });
        self.refresh();
    }

    pub(super) fn toggle_group(&mut self) {
        let clips: Vec<ClipId> = self.selected().iter().map(|(_, c)| c.id).collect();
        let grouped = clips.iter().any(|id| self.clip(*id).is_some_and(|c| c.group.is_some()));
        if !grouped && clips.len() < 2 {
            return self.status("Select two or more clips to group", true);
        }
        let group = (!grouped).then(LinkId::new);
        self.exec(EditCommand::SetGroup { clips, group });
        self.refresh();
    }

    /// Copies of the selection right after it; what follows on those tracks makes room.
    pub(super) fn duplicate_selection(&mut self) {
        let clips = self.selected();
        let Some(end) = clips.iter().map(|(_, c)| c.end()).max() else {
            return self.status("Select clips to duplicate", true);
        };
        let items: Vec<_> = pasted(&clips, end)
            .into_iter()
            .map(|(t, c)| (self.seq().tracks[t].id, c))
            .collect();
        let ids: HashSet<ClipId> = items.iter().map(|(_, c)| c.id).collect();
        if self.exec(EditCommand::PlaceMany {
            items,
            mode: PlaceMode::Insert,
        }) {
            self.selection = ids;
        }
        self.refresh();
    }

    /// Puts the item selected in the bin in the place of the selected clips, which keep their settings and place.
    pub(super) fn replace_selection(&mut self) {
        let row = self.ui.upgrade().map_or(-1, |ui| ui.get_selected_asset());
        let asset = usize::try_from(row)
            .ok()
            .and_then(|i| self.project.assets.get(i))
            .cloned();
        let Some(asset) = asset else {
            return self.status("Replace: first select the new item in the project bin", true);
        };
        let whole = drag::Piece {
            range: self.marked_range(asset.id),
            ..drag::Piece::whole(asset)
        };
        let new = match self.clips_for(&whole, 0, None) {
            Ok(n) => n,
            Err(e) => return self.status(e, true),
        };
        let seq = self.seq();
        let kind = |t| seq.track_index(t).map(|i| seq.tracks[i].kind);
        let items: Vec<_> = self
            .selected()
            .into_iter()
            .filter_map(|(t, old)| {
                let track = &seq.tracks[t];
                let from = new.iter().find(|(n, _)| kind(*n) == Some(track.kind)).map(|(_, c)| c)?;
                let duration = from
                    .source_len
                    .map_or(old.duration, |l| old.duration.min(l - from.source_in));
                let clip = Clip {
                    id: ClipId::new(),
                    asset: from.asset,
                    name: from.name.clone(),
                    source_in: from.source_in,
                    source_len: from.source_len,
                    duration,
                    speed: 1.0,
                    reversed: false,
                    ..old
                };
                Some((track.id, clip))
            })
            .collect();
        if items.is_empty() {
            return self.status("Replace: select clips that the item has a picture or sound for", true);
        }
        let ids = items.iter().map(|(_, c)| c.id).collect();
        if self.exec(EditCommand::PlaceMany {
            items,
            mode: PlaceMode::Overwrite,
        }) {
            self.selection = ids;
        }
        self.refresh();
    }

    pub(super) fn next_label(&mut self) {
        let clips = self.selected();
        let Some(label) = clips.first().map(|(_, c)| c.layer.label + 1) else {
            return;
        };
        let clips = clips.iter().map(|(_, c)| c.id).collect();
        self.exec(EditCommand::SetLabel { clips, label });
        self.refresh();
    }

    // ---------------------------------------------------------------- sound

    fn clip_sound(&mut self, change: SoundChange, done: bool) {
        let clips: Vec<ClipId> = self.selected_sounds().iter().map(|(_, c)| c.id).collect();
        if clips.is_empty() {
            return self.status("Select clips with sound", true);
        }
        let cmd = EditCommand::SetClipSound { clips, change };
        if done {
            self.exec(cmd);
            self.refresh();
        } else {
            self.live(cmd);
        }
    }

    pub(super) fn toggle_clip_mute(&mut self) {
        let muted = !self.selected_sounds().iter().all(|(_, c)| c.muted);
        self.clip_sound(
            SoundChange {
                muted: Some(muted),
                ..Default::default()
            },
            true,
        );
    }

    fn reset_sound(&mut self) {
        self.clip_sound(
            SoundChange {
                gain: Some(0.0),
                muted: Some(false),
                fade_in: Some(0),
                fade_out: Some(0),
                shape: None,
                keep_pitch: None,
            },
            true,
        );
    }

    /// Measures each selected clip in the background, then sets its gain; one undo step for each.
    pub(super) fn normalise(&mut self, by_peak: bool) {
        let clips = self.selected_sounds();
        if clips.is_empty() {
            return self.status("Select clips with sound to normalise", true);
        }
        self.status(format!("Listening to {} clip(s)…", clips.len()), false);
        let (project, seq) = (self.project.clone(), self.seq().clone());
        std::thread::spawn(move || {
            let found: Vec<(ClipId, Result<f64, String>)> = clips
                .iter()
                .map(|(t, c)| (c.id, measure(&project, &seq, *t, c.id).map(|m| normal_gain(m, by_peak))))
                .collect();
            post(move |a| {
                let mut said = Vec::new();
                for (id, gain) in found {
                    // The clip can be gone by now.
                    let Some(name) = a.clip(id).map(|c| c.name.clone()) else {
                        continue;
                    };
                    match gain {
                        Ok(gain) => {
                            let change = SoundChange {
                                gain: Some(gain),
                                ..Default::default()
                            };
                            a.exec(EditCommand::SetClipSound {
                                clips: vec![id],
                                change,
                            });
                            said.push(format!("{name} {gain:+.1} dB"));
                        }
                        Err(e) => said.push(format!("{name}: {e}")),
                    }
                }
                a.status(format!("Normalised: {}", said.join(", ")), false);
                a.refresh();
            });
        });
    }

    pub(super) fn refresh_clip_sound(&self, ui: &MainWindow) {
        let g = ui.global::<ClipSoundUi>();
        let clips = self.selected_sounds();
        g.set_clips(clips.len() as i32);
        let Some((_, c)) = clips.first() else { return };
        let seconds = |f: i64| slint::format!("{:.2} s", f as f64 / self.seq().rate.to_f64());
        g.set_gain(c.gain as f32);
        g.set_retimed(clips.iter().any(|(_, c)| c.speed != 1.0 && !c.ramped()));
        g.set_keep_pitch(clips.iter().all(|(_, c)| c.keep_pitch));
        g.set_muted(clips.iter().all(|(_, c)| c.muted));
        g.set_fade_in(seconds(c.fade_in));
        g.set_fade_out(seconds(c.fade_out));
        g.set_shape(c.fade_shape.name().into());
    }
}

/// Loudness and true peak of a clip with its fades and volume line, before its gain and its track.
fn measure(
    project: &yarumi_project::Project,
    seq: &yarumi_timeline::Sequence,
    track: usize,
    id: ClipId,
) -> Result<yarumi_media::Loudness, String> {
    let mut seq = seq.clone();
    let i = seq.tracks[track]
        .clips
        .iter()
        .position(|c| c.id == id)
        .ok_or("it is gone")?;
    seq.tracks[track].clips[i].gain = 0.0;
    let c = &seq.tracks[track].clips[i];
    let rate = seq.sample_rate;
    let (from, to) = (
        seq.rate.frame_to_sample(c.start, rate),
        seq.rate.frame_to_sample(c.end(), rate),
    );
    let mut mixer = yarumi_audio::Mixer::new(rate);
    mixer.set_plan(yarumi_audio::clip_sound(project, &seq, track, i, rate));
    let mut meter = yarumi_media::LoudnessMeter::new(rate)?;
    let mut buf = vec![0f32; rate as usize * 2];
    let mut at = from;
    while at < to {
        let n = (to - at).min(rate as i64) as usize;
        if let Some(e) = mixer.render(at, n, &mut buf[..n * 2]).into_iter().next() {
            return Err(e);
        }
        meter.push(&buf[..n * 2])?;
        at += n as i64;
    }
    meter.finish()?.ok_or_else(|| "silent, or too short to measure".into())
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<RefCell<App>>) {
    let g = ui.global::<ClipSoundUi>();
    let names: Vec<slint::SharedString> = FadeShape::ALL.iter().map(|s| s.name().into()).collect();
    g.set_shapes(slint::ModelRc::new(slint::VecModel::from(names)));
    let a = app.clone();
    g.on_set_gain(move |v, done| {
        let change = SoundChange {
            gain: Some((v as f64 * 10.0).round() / 10.0),
            ..Default::default()
        };
        a.borrow_mut().clip_sound(change, done);
    });
    let a = app.clone();
    g.on_toggle_pitch(move || {
        let mut a = a.borrow_mut();
        let on = a.selected_sounds().iter().all(|(_, c)| c.keep_pitch);
        let change = SoundChange {
            keep_pitch: Some(!on),
            ..Default::default()
        };
        a.clip_sound(change, true);
    });
    let a = app.clone();
    g.on_set_fade(move |start, seconds| {
        let mut a = a.borrow_mut();
        let typed = seconds
            .trim()
            .trim_end_matches('s')
            .trim()
            .replace(',', ".")
            .parse::<f64>();
        let Some(s) = typed.ok().filter(|s| (0.0..=3600.0).contains(s)) else {
            return a.status("Fade: type its length in seconds, such as 0.5", true);
        };
        let frames = Some((s * a.seq().rate.to_f64()).round() as i64);
        let change = SoundChange {
            fade_in: frames.filter(|_| start),
            fade_out: frames.filter(|_| !start),
            ..Default::default()
        };
        a.clip_sound(change, true);
    });
    let a = app.clone();
    g.on_set_shape(move |i| {
        let change = SoundChange {
            shape: FadeShape::ALL.get(i as usize).copied(),
            ..Default::default()
        };
        a.borrow_mut().clip_sound(change, true);
    });
    let a = app.clone();
    g.on_mute(move || a.borrow_mut().toggle_clip_mute());
    let a = app.clone();
    g.on_normalise(move |by_peak| a.borrow_mut().normalise(by_peak));
    let a = app.clone();
    g.on_reset(move || a.borrow_mut().reset_sound());
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_media::Loudness;

    #[test]
    fn normalising_never_passes_the_peak() {
        let quiet = Loudness {
            lufs: -30.0,
            peak_db: -20.0,
        };
        assert_eq!(normal_gain(quiet, false), 16.0);
        assert_eq!(normal_gain(quiet, true), 19.0);
        let spiky = Loudness {
            lufs: -30.0,
            peak_db: -3.05,
        };
        assert_eq!(normal_gain(spiky, false), 2.0, "held back by the peak");
        assert_eq!(
            normal_gain(
                Loudness {
                    lufs: -8.0,
                    peak_db: 0.0
                },
                false
            ),
            -6.0
        );
    }
}
