//! Measuring the sound of the selected audio clip, for formulas and spectrum layers.

use super::App;
use slint::ComponentHandle;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use yarumi_core::ClipId;
use yarumi_project::AssetSource;
use yarumi_timeline::{EditCommand, Pattern, PatternKind, Sound, TrackKind};
use yarumi_ui::{MainWindow, ParamsUi};

/// The running measurement.
pub(super) struct Hearing {
    cancel: Arc<AtomicBool>,
    percent: i32,
}

impl App {
    /// The audio clip of what is selected, when it plays a media file.
    fn heard_clip(&self) -> Option<ClipId> {
        let first = *self.selection.iter().next()?;
        let group = self.seq().link_group(first);
        if self.selection.len() != group.len() || !group.iter().all(|id| self.selection.contains(id)) {
            return None;
        }
        group.into_iter().find(|id| {
            let audio = |t: usize| self.seq().tracks[t].kind == TrackKind::Audio;
            let media = |a| {
                matches!(
                    self.project.asset(a).map(|a| &a.source),
                    Some(AssetSource::Media { .. })
                )
            };
            self.seq().find_clip(*id).is_some_and(|(t, _)| audio(t)) && self.clip(*id).is_some_and(|c| media(c.asset))
        })
    }

    pub(super) fn refresh_hearing(&self, g: &ParamsUi) {
        let clip = self.heard_clip().and_then(|id| self.clip(id));
        g.set_can_measure(clip.is_some());
        g.set_measuring(self.hearing.as_ref().map_or(-1, |h| h.percent));
        g.set_measured(clip.is_some_and(|c| c.sound.is_some()));
    }

    fn measure_sound(&mut self) {
        if let Some(h) = &self.hearing {
            h.cancel.store(true, Ordering::Relaxed);
            return;
        }
        let Some(c) = self.heard_clip().and_then(|id| self.clip(id)) else {
            return;
        };
        let Some(AssetSource::Media { path, info }) = self.project.asset(c.asset).map(|a| &a.source) else {
            return;
        };
        let (id, asset, path) = (c.id, c.asset, path.clone());
        let length = info.duration.map_or(Sound::MAX_SECONDS as f64, |d| d.to_f64());
        let cancel = Arc::new(AtomicBool::new(false));
        self.hearing = Some(Hearing {
            cancel: cancel.clone(),
            percent: 0,
        });
        self.status("Measuring the sound…", false);
        self.refresh();
        std::thread::spawn(move || {
            let mut last = 0;
            let result = yarumi_audio::analyse(&path, length, &mut |done| {
                let percent = (done * 100.0) as i32;
                if percent > last {
                    last = percent;
                    super::post(move |a| {
                        if let Some(h) = &mut a.hearing {
                            h.percent = percent;
                        }
                        a.refresh();
                    });
                }
                !cancel.load(Ordering::Relaxed)
            });
            super::post(move |a| {
                a.hearing = None;
                let there = a.clip(id).is_some_and(|c| c.asset == asset);
                match result {
                    Ok(None) => a.status("Measuring was cancelled", false),
                    Err(e) => a.status(format!("The sound could not be measured: {e}"), true),
                    Ok(Some(_)) if !there => {
                        a.status(
                            "The clip is not in the open sequence any more, so nothing was kept",
                            true,
                        );
                    }
                    Ok(sound) => {
                        a.exec(EditCommand::SetSound { clip: id, sound });
                        let note = if length > Sound::MAX_SECONDS as f64 {
                            " — of the first 30 minutes"
                        } else {
                            ""
                        };
                        a.status(
                            format!("Measured: formulas can now use loudness, bass, mids, treble and beat{note}"),
                            false,
                        );
                    }
                }
                a.refresh();
            });
        });
    }

    fn forget_sound(&mut self) {
        if let Some(clip) = self.heard_clip() {
            self.exec(EditCommand::SetSound { clip, sound: None });
            self.refresh();
        }
    }

    fn add_spectrum(&mut self) {
        let setup = |c: &mut yarumi_timeline::Clip| {
            c.pattern = Pattern {
                kind: PatternKind::Spectrum,
                to: [0; 4],
                ..Default::default()
            };
            c.params.pattern_size.value = 8.0;
            c.params.pattern_soft.value = 0.0;
        };
        if self.seq().comp.is_some() {
            self.add_generated(AssetSource::Pattern {}, "Spectrum", setup);
        } else {
            let start = self
                .heard_clip()
                .and_then(|id| self.clip(id))
                .map(|c| (c.start, c.duration));
            let (start, length) = start.unwrap_or((self.playhead, 0));
            self.place_generated(start, None, AssetSource::Pattern {}, "Spectrum", |c| {
                setup(c);
                c.duration = length.max(1);
            });
        }
        self.refresh();
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<ParamsUi>();
    let a = app.clone();
    g.on_measure_sound(move || a.borrow_mut().measure_sound());
    let a = app.clone();
    g.on_forget_sound(move || a.borrow_mut().forget_sound());
    let a = app.clone();
    g.on_add_spectrum(move || a.borrow_mut().add_spectrum());
}
