//! Subtitles workspace: the title clips of the sequence as a cue list (jump, edit text) with SRT
//! import / export.

use super::App;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::rc::Rc;
use yarumi_core::{ClipId, format_timecode};
use yarumi_project::AssetSource;
use yarumi_timeline::{EditCommand, TrackKind};
use yarumi_ui::{CueRow, MainWindow, SubtitlesUi};

/// Workspace index of Subtitles in `WORKSPACES`.
pub(super) const SUBTITLES_WORKSPACE: i32 = 8;

impl App {
    /// Title clips on video tracks, in time order (the same clips SRT export writes, plus disabled ones).
    fn cue_clips(&self) -> Vec<(ClipId, i64, i64, String, bool)> {
        let mut v: Vec<_> = self
            .seq()
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Video)
            .flat_map(|t| &t.clips)
            .filter(|c| {
                self.project
                    .asset(c.asset)
                    .is_some_and(|a| matches!(a.source, AssetSource::Title {}))
            })
            .map(|c| (c.id, c.start, c.end(), c.text.clone(), c.enabled))
            .collect();
        v.sort_by_key(|c| (c.1, c.2));
        v
    }

    pub(super) fn refresh_subtitles(&self, ui: &MainWindow) {
        let rate = self.seq().rate;
        let rows: Vec<CueRow> = self
            .cue_clips()
            .into_iter()
            .map(|(id, start, end, text, enabled)| CueRow {
                start: format_timecode(start, rate).into(),
                end: format_timecode(end, rate).into(),
                text: super::params::text_to_field(&text).into(),
                enabled,
                current: (start..end).contains(&self.playhead),
                selected: self.selection.contains(&id),
            })
            .collect();
        // Updated in place so a cue being edited keeps focus while the playhead moves.
        let g = ui.global::<SubtitlesUi>();
        let current = g.get_rows();
        match current.as_any().downcast_ref::<VecModel<CueRow>>() {
            Some(m) if m.row_count() == rows.len() => {
                for (i, r) in rows.into_iter().enumerate() {
                    if m.row_data(i).as_ref() != Some(&r) {
                        m.set_row_data(i, r);
                    }
                }
            }
            _ => g.set_rows(ModelRc::from(Rc::new(VecModel::from(rows)))),
        }
    }

    pub(super) fn refresh_transcribe(&self, ui: &MainWindow) {
        let g = ui.global::<SubtitlesUi>();
        if let Err(why) = yarumi_transcribe::available() {
            g.set_transcribe_ok(false);
            g.set_transcribe_note(format!("Transcription is unavailable: {why}.").into());
            return;
        }
        g.set_transcribe_label(match &self.transcribing {
            Some((_, pct)) => format!("Cancel transcription ({pct} %)").into(),
            None => "Transcribe selected clip…".into(),
        });
        let model = self
            .settings
            .whisper_model
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy());
        g.set_transcribe_note(
            match model {
                Some(m) => format!("Speech to text with whisper.cpp model {m}, on the CPU; nothing leaves this computer."),
                None => "Speech to text needs a whisper.cpp model file (ggml-*.bin, e.g. ggml-base.en.bin from the whisper.cpp project); pick one with Model….".into(),
            }
            .into(),
        );
    }

    /// Picks the whisper model file; true when one is set.
    fn choose_model(&mut self) -> bool {
        let Some(path) = rfd::FileDialog::new()
            .set_title("whisper.cpp model")
            .add_filter("whisper.cpp model (ggml)", &["bin"])
            .pick_file()
        else {
            return false;
        };
        self.settings.whisper_model = Some(path);
        self.save_settings();
        true
    }

    /// Starts transcribing the selected clip's sound (or cancels the running transcription). The cues land
    /// at the clip's place in the sequence.
    fn transcribe(&mut self) {
        use std::sync::atomic::{AtomicBool, Ordering};
        if let Some((cancel, _)) = &self.transcribing {
            cancel.store(true, Ordering::Relaxed);
            return self.status("Cancelling transcription…", false);
        }
        if self.settings.whisper_model.is_none() && !self.choose_model() {
            return;
        }
        let Some(model) = self.settings.whisper_model.clone() else {
            return;
        };
        let seq = self.seq();
        let rate = seq.rate;
        let clip = self.selection.iter().filter_map(|id| seq.clip(*id)).find(|c| {
            matches!(self.project.asset(c.asset).map(|a| &a.source), Some(AssetSource::Media { info, .. }) if info.audio.is_some())
        });
        let Some(c) = clip.cloned() else {
            return self.status("Select a clip with sound to transcribe", true);
        };
        if c.reversed || c.ramped() {
            return self.status("Transcribe works on forward clips without a speed ramp", true);
        }
        let Some(AssetSource::Media { path, .. }) = self.project.asset(c.asset).map(|a| a.source.clone()) else {
            return;
        };
        let secs = |f: i64| rate.frame_to_seconds(f).to_f64();
        let (from, len) = (secs(c.source_in) * c.speed, secs(c.duration) * c.speed);
        let (start_ms, speed) = ((secs(c.start) * 1000.0).round() as i64, c.speed);
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        self.transcribing = Some((cancel.clone(), 0));
        self.status(format!("Transcribing {}…", c.name), false);
        let name = format!("Transcript of {}", c.name);
        std::thread::Builder::new()
            .name("transcribe".into())
            .spawn(move || {
                let result = yarumi_transcribe::transcribe(
                    &model,
                    &path,
                    (from, len),
                    None,
                    |pct| {
                        super::post(move |a| {
                            if let Some((_, p)) = &mut a.transcribing {
                                *p = pct;
                            }
                            a.refresh_transcribe_only();
                        })
                    },
                    cancel,
                );
                super::post(move |a| a.transcribed(name, start_ms, speed, result));
            })
            .expect("spawn transcription thread");
        self.refresh_transcribe_only();
    }

    fn transcribed(
        &mut self,
        name: String,
        start_ms: i64,
        speed: f64,
        result: Result<Vec<yarumi_timeline::Cue>, String>,
    ) {
        self.transcribing = None;
        match result {
            Ok(cues) if cues.is_empty() => self.status("No speech was recognised in the clip", true),
            Ok(cues) => {
                // Media time → sequence time: the clip starts at `start_ms` and plays at `speed`.
                let at = |ms: i64| start_ms + (ms as f64 / speed).round() as i64;
                let cues: Vec<_> = cues
                    .into_iter()
                    .map(|c| {
                        (
                            yarumi_timeline::Cue {
                                start_ms: at(c.start_ms),
                                end_ms: at(c.end_ms),
                                text: c.text,
                            },
                            None,
                        )
                    })
                    .collect();
                self.place_subtitles(name, &cues);
            }
            Err(e) => self.status(format!("Transcription stopped: {e}"), true),
        }
        self.refresh_transcribe_only();
    }

    fn refresh_transcribe_only(&self) {
        if let Some(ui) = self.ui.upgrade() {
            self.refresh_transcribe(&ui);
        }
    }

    fn cue(&self, i: i32) -> Option<(ClipId, i64)> {
        let c = self.cue_clips().into_iter().nth(usize::try_from(i).ok()?)?;
        Some((c.0, c.1))
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<SubtitlesUi>();
    let a = app.clone();
    g.on_transcribe(move || a.borrow_mut().transcribe());
    let a = app.clone();
    g.on_choose_model(move || {
        let mut a = a.borrow_mut();
        a.choose_model();
        a.refresh_transcribe_only();
    });
    app.borrow().refresh_transcribe(ui);
    let a = app.clone();
    g.on_select(move |i| {
        let mut a = a.borrow_mut();
        let Some((id, start)) = a.cue(i) else { return };
        a.selection = std::iter::once(id).collect();
        a.seek(start);
        a.refresh();
    });
    let a = app.clone();
    g.on_set_text(move |i, text| {
        let mut a = a.borrow_mut();
        let Some((clip, _)) = a.cue(i) else { return };
        a.exec(EditCommand::SetText {
            clip,
            text: super::params::field_to_text(&text),
        });
        a.refresh();
    });
}
