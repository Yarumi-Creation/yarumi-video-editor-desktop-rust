//! Multicam: the selected camera clips become one nested sequence with an angle per video track, lined
//! up by their audio; keys 1–9 then cut the multicam clip to that angle at the playhead.

use super::App;
use yarumi_core::{AssetId, ClipId};
use yarumi_project::{Asset, AssetSource};
use yarumi_timeline::{Clip, EditCommand, LinkId, PlaceMode, Sequence, TrackKind};

/// One camera: its media asset, name, length in sequence frames and whether it has sound.
#[derive(Debug, Clone)]
struct Angle {
    asset: AssetId,
    name: String,
    len: i64,
    audio: bool,
}

/// The multicam sequence: angle `i` on video track `i` starting at `starts[i]` (shifted so the earliest is
/// 0), and angle 1's sound, linked, on the first audio track.
fn build(base: &Sequence, name: String, angles: &[Angle], starts: &[i64]) -> Sequence {
    let mut seq = Sequence::new(name, base.rate, base.width, base.height);
    seq.sample_rate = base.sample_rate;
    let first = starts.iter().copied().min().unwrap_or(0);
    while seq.tracks.iter().filter(|t| t.kind == TrackKind::Video).count() < angles.len() {
        seq.push_track(TrackKind::Video);
    }
    let link = angles.first().is_some_and(|a| a.audio).then(LinkId::new);
    for (i, (a, s)) in angles.iter().zip(starts).enumerate() {
        let mut c = Clip::new(a.asset, a.name.clone(), s - first, a.len, Some(a.len));
        if i == 0 {
            c.link = link;
        }
        let t = seq
            .tracks
            .iter_mut()
            .filter(|t| t.kind == TrackKind::Video)
            .nth(i)
            .expect("pushed above");
        t.clips.push(c);
    }
    if let (Some(a), Some(link)) = (angles.first(), link) {
        let mut c = Clip::new(a.asset, a.name.clone(), starts[0] - first, a.len, Some(a.len));
        c.link = Some(link);
        let t = seq
            .tracks
            .iter_mut()
            .find(|t| t.kind == TrackKind::Audio)
            .expect("new sequences have audio tracks");
        t.clips.push(c);
    }
    seq
}

/// Where each camera starts, in frames after the first one: lined up by sound, or as placed on the timeline
/// when there is no sound to go by. Reads the files, so it runs on a worker thread.
fn line_up(
    angles: &[Angle],
    paths: &[std::path::PathBuf],
    placed: &[i64],
    rate: yarumi_core::FrameRate,
) -> (Vec<i64>, Vec<String>) {
    let mut starts = vec![0i64];
    let mut notes = Vec::new();
    for i in 1..angles.len() {
        let as_placed = placed[i] - placed[0];
        if !(angles[0].audio && angles[i].audio) {
            notes.push(format!("{}: no sound to sync by, kept as placed", angles[i].name));
            starts.push(as_placed);
            continue;
        }
        match yarumi_audio::sync_offset(&paths[0], &paths[i], 60.0) {
            Ok(s) if s.confidence >= 0.2 => starts.push((s.offset_s * rate.to_f64()).round() as i64),
            Ok(s) => {
                notes.push(format!(
                    "{}: sound match too weak ({:.2}), kept as placed",
                    angles[i].name, s.confidence
                ));
                starts.push(as_placed);
            }
            Err(e) => {
                notes.push(format!("{}: {e}; kept as placed", angles[i].name));
                starts.push(as_placed);
            }
        }
    }
    (starts, notes)
}

impl App {
    /// Builds a multicam clip from the selected video clips (2 to 9 cameras) and puts it in their place.
    pub(super) fn multicam_selection(&mut self) {
        let seq = self.seq();
        let rate = seq.rate;
        // Cameras in track order (V1 first), then by start.
        let mut picked: Vec<(usize, &Clip)> = self
            .selection
            .iter()
            .filter_map(|id| seq.find_clip(*id).map(|(t, i)| (t, &seq.tracks[t].clips[i])))
            .filter(|(t, _)| seq.tracks[*t].kind == TrackKind::Video)
            .collect();
        picked.sort_by_key(|(t, c)| (*t, c.start));
        picked.dedup_by_key(|(_, c)| c.asset);
        let mut angles = Vec::new();
        let mut paths = Vec::new();
        let mut placed = Vec::new(); // where each camera's frame 0 sits on the timeline
        for (_, c) in &picked {
            let Some(AssetSource::Media { path, info }) = self.project.asset(c.asset).map(|a| &a.source) else {
                continue;
            };
            let Some(len) = info
                .duration
                .map(|d| rate.seconds_to_frame(d))
                .filter(|_| info.video.is_some())
            else {
                continue;
            };
            angles.push(Angle {
                asset: c.asset,
                name: c.name.clone(),
                len,
                audio: info.audio.is_some(),
            });
            paths.push(path.clone());
            placed.push(c.start - c.source_in);
        }
        let picked: Vec<(usize, Clip)> = picked.into_iter().map(|(t, c)| (t, c.clone())).collect();
        if !(2..=9).contains(&angles.len()) {
            return self.status(
                "Select 2 to 9 video clips from different camera files to make a multicam clip",
                true,
            );
        }
        self.status(format!("Matching the sound of {} cameras…", angles.len()), false);
        let within = seq.id;
        std::thread::spawn(move || {
            let (starts, notes) = line_up(&angles, &paths, &placed, rate);
            super::post(move |a| a.finish_multicam(within, picked, angles, starts, notes));
        });
    }

    /// Puts the multicam clip in place of the cameras, unless they changed while their sound was matched.
    fn finish_multicam(
        &mut self,
        within: yarumi_core::SequenceId,
        picked: Vec<(usize, Clip)>,
        angles: Vec<Angle>,
        starts: Vec<i64>,
        notes: Vec<String>,
    ) {
        let seq = self.seq();
        let same = |(t, c): &(usize, Clip)| {
            seq.find_clip(c.id)
                .is_some_and(|(track, i)| track == *t && seq.tracks[track].clips[i] == *c)
        };
        if seq.id != within || !picked.iter().all(same) {
            return self.status(
                "No multicam clip was made: the clips changed while their sound was being matched. Select them and try again",
                true,
            );
        }
        let taken: Vec<String> = self.project_snapshot().sequences.into_iter().map(|s| s.name).collect();
        let name = (1..)
            .map(|n| format!("Multicam {n}"))
            .find(|n| !taken.contains(n))
            .expect("unbounded");
        let multicam = build(self.seq(), name.clone(), &angles, &starts);
        let (id, len, has_audio) = (multicam.id, multicam.duration(), angles[0].audio);
        let seq = self.seq();
        let start = picked.iter().map(|(_, c)| c.start).min().unwrap_or(0);
        let video = seq.tracks[picked[0].0].id;
        let audio = has_audio
            .then(|| {
                // The first camera's linked sound track, else the first audio track.
                let linked = seq.link_group(picked[0].1.id);
                seq.tracks
                    .iter()
                    .find(|t| t.kind == TrackKind::Audio && t.clips.iter().any(|c| linked.contains(&c.id)))
                    .or_else(|| seq.tracks.iter().find(|t| t.kind == TrackKind::Audio))
                    .map(|t| t.id)
            })
            .flatten();
        let mut remove: Vec<ClipId> = picked.iter().flat_map(|(_, c)| seq.link_group(c.id)).collect();
        remove.sort_unstable();
        remove.dedup();
        let asset = AssetId::new();
        self.project.sequences.push(multicam);
        self.project.assets.push(Asset {
            id: asset,
            name: name.clone(),
            source: AssetSource::Sequence { id },
        });
        self.assets_dirty = true;
        let link = audio.is_some().then(LinkId::new);
        let items: Vec<_> = [Some(video), audio]
            .into_iter()
            .flatten()
            .map(|t| {
                let mut c = Clip::new(asset, name.clone(), start, len, Some(len));
                c.link = link;
                if t == video {
                    c.angle = Some(0);
                }
                (t, c)
            })
            .collect();
        let new_ids = items.iter().map(|(_, c)| c.id).collect();
        // shortcut: two undo steps (remove, place), like Nest; undoing them leaves the sequence in the project.
        if self.exec(EditCommand::Delete {
            clips: remove,
            ripple: false,
        }) && self.exec(EditCommand::PlaceMany {
            items,
            mode: PlaceMode::Overwrite,
        }) {
            self.selection = new_ids;
            let mut msg = format!(
                "{name}: {} angles; press 1–{} to cut to an angle at the playhead",
                angles.len(),
                angles.len()
            );
            if !notes.is_empty() {
                msg += &format!(" ({})", notes.join("; "));
            }
            self.status(msg, !notes.is_empty());
        }
        self.refresh();
    }

    /// Cuts the multicam clip under the playhead to angle `n` (0-based) from the playhead on. The selected
    /// multicam clip is used first, then the topmost one under the playhead.
    /// The multicam clip under the playhead (a selected one first, else the topmost) and its multicam
    /// sequence.
    fn multicam_under(&self) -> Option<(&Clip, &Sequence)> {
        let seq = self.seq();
        let at = self.playhead;
        let under = |c: &&Clip| c.angle.is_some() && c.start <= at && at < c.end();
        let video = || seq.tracks.iter().rev().filter(|t| t.kind == TrackKind::Video);
        let c = video()
            .flat_map(|t| t.clips.iter().filter(under))
            .find(|c| self.selection.contains(&c.id))
            .or_else(|| video().flat_map(|t| t.clips.iter().filter(under)).next())?;
        match self.project.asset(c.asset).map(|a| &a.source) {
            Some(AssetSource::Sequence { id }) => Some((c, self.sequence_by_id(*id)?)),
            _ => None,
        }
    }

    /// Updates the angle viewer for the playhead and, while it is shown, renders the angle grid.
    pub(super) fn refresh_angles(&mut self, ui: &yarumi_ui::MainWindow) {
        use slint::ComponentHandle;
        let g = ui.global::<yarumi_ui::MulticamUi>();
        let found = self.multicam_under().map(|(c, inner)| {
            let (layers, cols) = yarumi_compositor::angle_grid(&self.project, inner, c.play_frame(self.playhead));
            (
                layers,
                cols,
                yarumi_compositor::angle_count(inner),
                c.angle.unwrap_or(0),
            )
        });
        g.set_available(found.is_some());
        let Some((layers, cols, count, active)) = found else {
            return;
        };
        g.set_count(count as i32);
        g.set_cols(cols as i32);
        g.set_active(i32::from(active));
        g.set_show(self.angle_view);
        if self.angle_view {
            let (w, h) = super::quality::size(self.seq(), self.seq().width.div_ceil(960).max(1));
            self.angles.request(layers, w, h);
        }
    }

    pub(super) fn on_angles(&mut self, done: crate::preview::Done) {
        if let Some(ui) = self.ui.upgrade() {
            use slint::ComponentHandle;
            let buf =
                slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&done.rgba, done.width, done.height);
            ui.global::<yarumi_ui::MulticamUi>()
                .set_grid(slint::Image::from_rgba8(buf));
        }
    }

    pub(super) fn switch_angle(&mut self, n: u8) -> bool {
        let at = self.playhead;
        let Some((c, inner)) = self.multicam_under() else {
            return false;
        };
        let angles = yarumi_compositor::angle_count(inner);
        if usize::from(n) >= angles {
            self.status(format!("This multicam clip has {angles} angles"), true);
            return true;
        }
        let clip = c.id;
        if self.exec(EditCommand::SetAngle {
            clip,
            at,
            angle: Some(n),
        }) {
            self.status(format!("Angle {} from here", n + 1), false);
        }
        self.refresh();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angles_stack_from_v1_and_shift_to_start_at_zero() {
        let base = Sequence::new("S", yarumi_core::FrameRate::fps(25), 1920, 1080);
        let cam = |name: &str, len, audio| Angle {
            asset: AssetId::new(),
            name: name.into(),
            len,
            audio,
        };
        let angles = [cam("A", 100, true), cam("B", 80, true), cam("C", 50, false)];
        // B started 10 frames before A; C 30 frames after.
        let seq = build(&base, "M".into(), &angles, &[0, -10, 30]);
        let video: Vec<(i64, i64)> = seq
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Video)
            .map(|t| (t.clips[0].start, t.clips[0].duration))
            .collect();
        assert_eq!(video, [(10, 100), (0, 80), (40, 50)]);
        let a1 = seq.tracks.iter().find(|t| t.kind == TrackKind::Audio).unwrap();
        assert_eq!((a1.clips[0].start, a1.clips[0].asset), (10, angles[0].asset));
        assert!(a1.clips[0].link.is_some() && a1.clips[0].link == seq.tracks[0].clips[0].link);
        assert_eq!(seq.duration(), 110);
    }
}
