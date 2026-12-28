//! Several sequences per project: create, switch and rename. Each sequence keeps its own editor (and so
//! its own undo history) while another one is being edited.

use super::App;
use slint::ComponentHandle as _;
use yarumi_core::{AssetId, ClipId, FrameRate};
use yarumi_project::{Asset, AssetSource, Project};
use yarumi_timeline::{EditCommand, EditError, Editor, Sequence, TrackKind};
use yarumi_ui::{MainWindow, NewUi};

/// "<prefix> NN" with the lowest number not already used by `taken`.
fn next_name(prefix: &str, taken: &[String]) -> String {
    (1..)
        .map(|n| format!("{prefix} {n:02}"))
        .find(|name| !taken.contains(name))
        .expect("unbounded")
}

impl App {
    /// The project with every sequence as currently edited (the active one and the parked ones).
    pub(super) fn project_snapshot(&self) -> Project {
        let mut p = self.project.clone();
        p.sequences[p.active_sequence] = self.editor.sequence().clone();
        for s in &mut p.sequences {
            if let Some((e, _)) = self.parked.get(&s.id) {
                *s = e.sequence().clone();
            }
        }
        p
    }

    pub(super) fn free_name(&self, prefix: &str) -> String {
        let taken: Vec<String> = self.project_snapshot().sequences.into_iter().map(|s| s.name).collect();
        next_name(prefix, &taken)
    }

    /// A sequence as currently edited (the active one, a parked one or the project's copy).
    pub(super) fn sequence_by_id(&self, id: yarumi_core::SequenceId) -> Option<&Sequence> {
        if self.seq().id == id {
            return Some(self.seq());
        }
        match self.parked.get(&id) {
            Some((e, _)) => Some(e.sequence()),
            None => self.project.sequence(id),
        }
    }

    /// Adds the sequence being edited to the project bin, so it can be placed in other sequences.
    fn sequence_to_bin(&mut self) {
        let id = self.seq().id;
        let exists = self
            .project
            .assets
            .iter()
            .any(|a| matches!(a.source, AssetSource::Sequence { id: s } if s == id));
        if exists {
            return self.status("This sequence is already in the project bin", false);
        }
        let name = self.seq().name.clone();
        self.project.assets.push(Asset {
            id: AssetId::new(),
            name: name.clone(),
            source: AssetSource::Sequence { id },
        });
        self.assets_dirty = true;
        self.status(
            format!("Added {name} to the bin — switch to another sequence and insert it to nest it"),
            false,
        );
        self.refresh();
    }

    /// True when a parked sequence has changes since the last save.
    pub(super) fn parked_dirty(&self) -> bool {
        self.parked.values().any(|(e, saved)| e.revision() != *saved)
    }

    pub(super) fn refresh_sequences(&self, ui: &MainWindow) {
        let names: Vec<slint::SharedString> = self
            .project
            .sequences
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let name = if i == self.project.active_sequence {
                    self.seq().name.as_str()
                } else {
                    s.name.as_str()
                };
                name.into()
            })
            .collect();
        ui.set_sequence_names(slint::ModelRc::from(std::rc::Rc::new(slint::VecModel::from(names))));
        ui.set_active_sequence(self.project.active_sequence as i32);
    }

    pub(super) fn switch_sequence(&mut self, i: usize) {
        if i == self.project.active_sequence || i >= self.project.sequences.len() {
            return;
        }
        self.project = self.project_snapshot();
        let next_id = self.project.sequences[i].id;
        let (editor, saved) = self
            .parked
            .remove(&next_id)
            .unwrap_or_else(|| (Editor::new(self.project.sequences[i].clone()), 0));
        let old = std::mem::replace(&mut self.editor, editor);
        let v = &self.view;
        self.positions
            .insert(old.sequence().id, (self.playhead, v.ppf, v.scroll, v.scroll_y));
        self.parked.insert(old.sequence().id, (old, self.saved_rev));
        self.saved_rev = saved;
        self.project.active_sequence = i;
        self.assets_dirty = true; // the active sequence is saved with the project
        self.transport.stop();
        self.preview.invalidate();
        self.selection.clear();
        (self.node, self.viewed_node) = (None, None);
        // Back where this sequence was left; a sequence not shown yet starts at 0 with the current zoom.
        let (playhead, ppf, scroll, scroll_y) =
            self.positions
                .get(&next_id)
                .copied()
                .unwrap_or((0, self.view.ppf, 0.0, 0.0));
        (self.playhead, self.view.ppf, self.view.scroll, self.view.scroll_y) = (playhead, ppf, scroll, scroll_y);
        self.sequence_changed();
        self.refresh();
    }

    fn new_sequence(&mut self) {
        let cur = self.seq();
        let seq = Sequence::new(self.free_name("Sequence"), cur.rate, cur.width, cur.height);
        let name = seq.name.clone();
        self.project.sequences.push(seq);
        self.switch_sequence(self.project.sequences.len() - 1);
        self.status(format!("Created {name}"), false);
    }

    /// Reads an OpenTimelineIO (.otio) or CMX 3600 (.edl) file into a new sequence, adding the media it
    /// names to the bin. EDLs take the active sequence's rate and look for files next to the EDL.
    pub(super) fn import_timeline(&mut self, path: &std::path::Path) {
        let name = path
            .file_name()
            .map_or("timeline".into(), |n| n.to_string_lossy().into_owned());
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => return self.status(format!("Could not read {name}: {e}"), true),
        };
        let (path, rate) = (path.to_path_buf(), self.seq().rate);
        let (project, loaded) = (self.project.clone(), self.loaded);
        self.status(format!("Reading {name} and the files it uses…"), false);
        std::thread::spawn(move || {
            let probe = |p: &std::path::Path| yarumi_media::probe(p).ok();
            let edl = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("edl"));
            let read = if edl {
                let base = path.parent().unwrap_or(std::path::Path::new("."));
                yarumi_project::read_edl(&text, rate, base, &project, probe)
            } else {
                yarumi_project::read_otio(&text, &project, probe)
            };
            let read = read.map_err(|e| e.to_string());
            super::post(move |a| a.on_timeline(name, loaded, read));
        });
    }

    fn on_timeline(&mut self, name: String, loaded: u64, read: Result<yarumi_project::Imported, String>) {
        if loaded != self.loaded {
            return self.status(
                format!("{name} was not imported: another project was opened meanwhile"),
                true,
            );
        }
        let mut got = match read {
            Ok(g) => g,
            Err(e) => return self.status(format!("Could not import {name}: {e}"), true),
        };
        let taken: Vec<String> = self.project_snapshot().sequences.into_iter().map(|s| s.name).collect();
        let base_name = got.sequence.name.clone();
        got.sequence.name = (1..)
            .map(|n| {
                if n == 1 {
                    base_name.clone()
                } else {
                    format!("{base_name} {n}")
                }
            })
            .find(|n| !taken.contains(n))
            .expect("unbounded");
        let (clips, seq_name) = (
            got.sequence.tracks.iter().map(|t| t.clips.len()).sum::<usize>(),
            got.sequence.name.clone(),
        );
        self.project.assets.extend(got.assets);
        self.assets_dirty = true;
        self.project.sequences.push(got.sequence);
        self.switch_sequence(self.project.sequences.len() - 1);
        let msg = match got.warnings.as_slice() {
            [] => format!("Imported {seq_name}: {clips} clip(s)"),
            [w] => format!("Imported {seq_name}: {clips} clip(s). {w}"),
            [w, rest @ ..] => format!("Imported {seq_name}: {clips} clip(s). {w} (+{} more notes)", rest.len()),
        };
        self.status(msg, !got.warnings.is_empty());
    }

    /// Copies the active sequence as edited into a new one (new clip ids; links kept within the copy).
    pub(super) fn duplicate_sequence(&mut self) {
        let mut seq = copy_of(self.seq());
        let taken: Vec<String> = self.project_snapshot().sequences.into_iter().map(|s| s.name).collect();
        seq.name = (1..)
            .map(|n| {
                if n == 1 {
                    format!("{} copy", seq.name)
                } else {
                    format!("{} copy {n}", seq.name)
                }
            })
            .find(|n| !taken.contains(n))
            .expect("unbounded");
        let name = seq.name.clone();
        if seq.comp.is_some() {
            self.sequence_asset(&name, seq.id);
        }
        self.project.sequences.push(seq);
        self.switch_sequence(self.project.sequences.len() - 1);
        self.status(format!("Created {name}"), false);
    }

    /// Removes the active sequence (not undoable; the UI asks for a second click). Refused for the last
    /// sequence and for one placed in another sequence; its bin entry goes with it.
    fn delete_sequence(&mut self) {
        let snap = self.project_snapshot();
        let id = self.seq().id;
        if snap.sequences.len() < 2 {
            return self.status("A project needs at least one sequence", true);
        }
        let used = snap.sequences.iter().filter(|s| s.id != id).find(|s| {
            s.tracks
                .iter()
                .flat_map(|t| &t.clips)
                .any(|c| matches!(snap.asset(c.asset), Some(Asset { source: AssetSource::Sequence { id: n }, .. }) if *n == id))
        });
        if let Some(s) = used {
            return self.status(
                format!("{} is nested in {}; remove it there first", self.seq().name, s.name),
                true,
            );
        }
        let name = self.seq().name.clone();
        let i = self.project.active_sequence;
        self.project = snap;
        self.project.sequences.remove(i);
        self.project
            .assets
            .retain(|a| !matches!(a.source, AssetSource::Sequence { id: n } if n == id));
        let next = i.saturating_sub(1);
        let next_id = self.project.sequences[next].id;
        let (editor, saved) = self
            .parked
            .remove(&next_id)
            .unwrap_or_else(|| (Editor::new(self.project.sequences[next].clone()), 0));
        self.editor = editor;
        self.saved_rev = saved;
        self.project.active_sequence = next;
        self.assets_dirty = true;
        self.transport.stop();
        self.preview.invalidate();
        self.playhead = 0;
        self.selection.clear();
        self.view.scroll = 0.0;
        self.view.scroll_y = 0.0;
        self.sequence_changed();
        self.status(format!("Deleted {name}"), false);
        self.refresh();
    }

    /// Moves the selected clips (with their linked partners) into a new sequence and puts that sequence
    /// in their place as a nested clip. `comp` makes it a composition, with only the tracks that hold clips.
    pub(super) fn nest_selection(&mut self, comp: bool) {
        let seq = self.seq();
        let mut ids: Vec<ClipId> = self.selection.iter().flat_map(|id| seq.link_group(*id)).collect();
        ids.sort_unstable();
        ids.dedup();
        let name = self.free_name(if comp { "Comp" } else { "Sequence" });
        let Some(mut nest) = extract(seq, &ids, name) else {
            return self.status("Select the clips in the timeline first", true);
        };
        if comp {
            nest.seq.tracks.retain(|t| !t.clips.is_empty());
            nest.seq.comp = Some(yarumi_timeline::Composition {
                background: [0; 4],
                duration: nest.seq.duration(),
                hold: None,
                shutter: Default::default(),
            });
        }
        let track_of = |i: Option<usize>| i.map(|i| seq.tracks[i].id);
        let (video, audio) = (track_of(nest.video_track), track_of(nest.audio_track));
        let (name, id, start, len) = (nest.seq.name.clone(), nest.seq.id, nest.start, nest.seq.duration());
        let asset = AssetId::new();
        self.project.sequences.push(nest.seq);
        self.project.assets.push(Asset {
            id: asset,
            name: name.clone(),
            source: AssetSource::Sequence { id },
        });
        self.assets_dirty = true;
        let link = (video.is_some() && audio.is_some()).then(yarumi_timeline::LinkId::new);
        let items: Vec<_> = [video, audio]
            .into_iter()
            .flatten()
            .map(|t| {
                let mut c = yarumi_timeline::Clip::new(asset, name.clone(), start, len, Some(len));
                c.link = link;
                (t, c)
            })
            .collect();
        let new_ids = items.iter().map(|(_, c)| c.id).collect();
        // shortcut: two undo steps (remove, place); undoing them leaves the new sequence in the project.
        if self.exec(EditCommand::Delete {
            clips: ids,
            ripple: false,
        }) && self.exec(EditCommand::PlaceMany {
            items,
            mode: yarumi_timeline::PlaceMode::Overwrite,
        }) {
            self.selection = new_ids;
            self.status(format!("Nested the selection as {name}"), false);
        }
        self.refresh();
    }

    pub(super) fn set_sequence_size(&mut self, text: &str) {
        if let Err(e) = self.set_format(text, &rate_text(self.seq().rate)) {
            self.status(e, true);
        }
        self.refresh();
    }

    fn set_format(&mut self, size: &str, rate: &str) -> Result<(), String> {
        let ((width, height), mut new) = format(size, rate)?;
        let old = self.seq().rate;
        if rate_text(old) == rate_text(new) {
            // Shown the same, so it was not changed.
            new = old;
        }
        if new != old
            && let Some(name) = self.other_rate(new)
        {
            return Err(format!(
                "The frame rate stays: this sequence and {name} are nested, and both need the same one"
            ));
        }
        let cmd = EditCommand::SetFormat {
            rate: new,
            width,
            height,
        };
        match self.editor.preview(&cmd) {
            Ok(_) => self.exec(cmd),
            Err(EditError::NoOp) => return Ok(()),
            Err(e) => return Err(e.to_string()),
        };
        self.rate_changed(old);
        self.status(
            format!("The sequence is now {width}×{height}, {} fps", rate_text(new)),
            false,
        );
        Ok(())
    }

    /// A sequence that shows this one or is shown in it and does not have the frame rate `rate`.
    pub(super) fn other_rate(&self, rate: FrameRate) -> Option<String> {
        let all = self.project_snapshot();
        let shows = |outer: &Sequence, inner| {
            outer.tracks.iter().flat_map(|t| &t.clips).any(
                |c| matches!(all.asset(c.asset), Some(Asset { source: AssetSource::Sequence { id }, .. }) if *id == inner),
            )
        };
        let here = self.seq();
        let mut others = all.sequences.iter().filter(|s| s.id != here.id && s.rate != rate);
        others
            .find(|s| shows(s, here.id) || shows(here, s.id))
            .map(|s| s.name.clone())
    }

    /// After the sequence's rate was `old`: the playhead and the view stay where they are in time.
    pub(super) fn rate_changed(&mut self, old: FrameRate) {
        let r = self.seq().rate.to_f64() / old.to_f64();
        if r != 1.0 {
            self.stop_program();
            self.preview.invalidate();
            self.playhead = (self.playhead as f64 * r).round() as i64;
            self.view.ppf /= r;
        }
    }

    /// Makes a sequence with the frame size and rate of a bin item and puts it in, with all that are selected with it.
    fn sequence_from(&mut self, index: usize) {
        let Some(first) = self.project.assets.get(index).cloned() else {
            return;
        };
        let here = self.seq();
        let (mut size, mut rate) = ((here.width, here.height), here.rate);
        match &first.source {
            AssetSource::Media { info, .. } => {
                if let Some(v) = &info.video {
                    size = frame_size(v.width, v.height);
                    if let Some(r) = v.frame_rate.filter(|_| !v.still) {
                        rate = usual_rate(r.to_f64());
                    }
                }
            }
            AssetSource::Sequence { id } => {
                if let Some(s) = self.sequence_by_id(*id) {
                    (size, rate) = ((s.width, s.height), s.rate);
                }
            }
            _ => {}
        }
        let taken: Vec<String> = self.project_snapshot().sequences.into_iter().map(|s| s.name).collect();
        let base = std::path::Path::new(&first.name)
            .file_stem()
            .map(|s| s.to_string_lossy());
        let base = base.unwrap_or_default().into_owned();
        let name = if base.is_empty() || taken.contains(&base) {
            next_name(if base.is_empty() { "Sequence" } else { &base }, &taken)
        } else {
            base
        };
        let mut pieces = self.picked_with(first.id);
        // The one it was asked for goes first.
        pieces.sort_by_key(|a| a.id != first.id);
        self.project
            .sequences
            .push(Sequence::new(name.clone(), rate, size.0, size.1));
        self.switch_sequence(self.project.sequences.len() - 1);
        for asset in pieces {
            let range = self.marked_range(asset.id);
            let before = self.seq().duration();
            self.place_piece(
                &super::drag::Piece {
                    range,
                    ..super::drag::Piece::whole(asset)
                },
                yarumi_timeline::PlaceMode::Overwrite,
            );
            if self.seq().duration() == before {
                // It could not be placed; the reason is in the status line.
                return;
            }
        }
        self.playhead = 0;
        self.view.scroll = 0.0;
        self.status(
            format!("Created {name}: {}×{}, {} fps", size.0, size.1, rate_text(rate)),
            false,
        );
        self.refresh();
    }

    pub(super) fn rename_sequence(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return self.status("A sequence needs a name", true);
        }
        let (id, old) = (self.seq().id, self.seq().name.clone());
        if self.exec(EditCommand::RenameSequence { name: name.into() }) {
            // The bin entry follows, unless it was given a name of its own.
            let same = |a: &&mut Asset| a.source == (AssetSource::Sequence { id }) && a.name == old;
            for a in self.project.assets.iter_mut().filter(same) {
                a.name = name.into();
                self.assets_dirty = true;
            }
        }
        self.refresh();
    }
}

/// "1920x1080", "1920×1080" or "1920 1080".
fn parse_size(text: &str) -> Option<(u32, u32)> {
    let mut it = text
        .split(|c: char| c == 'x' || c == 'X' || c == '×' || c.is_whitespace())
        .filter(|s| !s.is_empty());
    let (w, h) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    it.next().is_none().then_some((w, h))
}

/// A frame rate as it is typed: "25" or "29.97".
pub(super) fn rate_text(rate: FrameRate) -> String {
    ((rate.to_f64() * 1000.0).round() / 1000.0).to_string()
}

/// The frame size for a picture of `w`×`h`: even, and no larger than a sequence can be.
fn frame_size(w: u32, h: u32) -> (u32, u32) {
    let k = (8192.0 / w.max(h).max(1) as f64).min(1.0);
    let side = |v: u32| (((v as f64 * k) as u32) & !1).max(16);
    (side(w), side(h))
}

/// The rate next to what was measured in a file: recordings are often a little off, such as 29.83.
fn usual_rate(fps: f64) -> FrameRate {
    let whole = (fps.round() as i64).clamp(1, 240);
    let ntsc = FrameRate::ntsc(whole);
    let film = whole % 24 == 0 || whole % 30 == 0;
    if film && (ntsc.to_f64() - fps).abs() < (whole as f64 - fps).abs() {
        ntsc
    } else {
        FrameRate::fps(whole)
    }
}

fn format(size: &str, rate: &str) -> Result<((u32, u32), FrameRate), String> {
    let size = parse_size(size).ok_or_else(|| format!("\"{}\" is not a size; type it as 1920x1080", size.trim()))?;
    let rate = parse_rate(rate).ok_or_else(|| format!("\"{rate}\" is not a frame rate"))?;
    Ok((size, rate))
}

/// "25" or "29.97"; a broken number means the NTSC rate next to it (30000/1001).
fn parse_rate(text: &str) -> Option<FrameRate> {
    let r: f64 = text.trim().parse().ok().filter(|r| (1.0..=240.0).contains(r))?;
    let whole = r.round();
    Some(if r == whole {
        FrameRate::fps(whole as i64)
    } else {
        FrameRate::ntsc(whole as i64)
    })
}

fn new_project(size: &str, rate: &str) -> Result<Project, String> {
    let ((width, height), rate) = format(size, rate)?;
    let mut project = Project::new("Untitled");
    let seq = &mut project.sequences[0];
    seq.rate = rate;
    let mut editor = Editor::new(seq.clone());
    match editor.execute(EditCommand::SetFormat { rate, width, height }) {
        Ok(()) | Err(EditError::NoOp) => *seq = editor.sequence().clone(),
        Err(e) => return Err(e.to_string()),
    }
    Ok(project)
}

pub(super) fn wire(ui: &MainWindow, app: &std::rc::Rc<std::cell::RefCell<App>>) {
    let (a, weak) = (app.clone(), ui.as_weak());
    ui.global::<NewUi>().on_create(move || {
        let Some(ui) = weak.upgrade() else { return };
        let g = ui.global::<NewUi>();
        if g.get_settings() {
            let mut a = a.borrow_mut();
            match a.set_format(&g.get_size(), &g.get_rate()) {
                Ok(()) => g.set_open(false),
                Err(e) => g.set_error(e.into()),
            }
            return a.refresh();
        }
        match new_project(&g.get_size(), &g.get_rate()) {
            Ok(project) => {
                if !super::confirm_discard(&a) {
                    return;
                }
                let seq = &project.sequences[0];
                let text = format!("New project: {}×{}, {} fps", seq.width, seq.height, g.get_rate());
                g.set_open(false);
                a.borrow_mut().load(project, None);
                a.borrow().status(text, false);
                ui.set_workspace(2);
            }
            Err(e) => g.set_error(e.into()),
        }
    });
    let a = app.clone();
    let weak = ui.as_weak();
    ui.on_sequence_settings(move || {
        let Some(ui) = weak.upgrade() else { return };
        let (a, g) = (a.borrow(), ui.global::<NewUi>());
        let seq = a.seq();
        g.set_size(format!("{}×{}", seq.width, seq.height).into());
        g.set_rate(rate_text(seq.rate).into());
        g.set_error("".into());
        g.set_settings(true);
        g.set_open(true);
    });
    let a = app.clone();
    ui.on_sequence_from(move |i| {
        if let Ok(i) = usize::try_from(i) {
            a.borrow_mut().sequence_from(i);
        }
    });
    let a = app.clone();
    ui.on_select_sequence(move |i| {
        if let Ok(i) = usize::try_from(i) {
            a.borrow_mut().switch_sequence(i);
        }
    });
    let a = app.clone();
    ui.on_new_sequence(move || a.borrow_mut().new_sequence());
    let a = app.clone();
    ui.on_rename_sequence(move |n| a.borrow_mut().rename_sequence(&n));
    let a = app.clone();
    ui.on_sequence_to_bin(move || a.borrow_mut().sequence_to_bin());
    let a = app.clone();
    ui.on_nest_selection(move || a.borrow_mut().nest_selection(false));
    let a = app.clone();
    ui.on_multicam_selection(move || a.borrow_mut().multicam_selection());
    let g = ui.global::<yarumi_ui::MulticamUi>();
    let a = app.clone();
    g.on_cut(move |n| {
        if let Ok(n) = u8::try_from(n) {
            a.borrow_mut().switch_angle(n);
        }
    });
    let a = app.clone();
    g.on_toggle(move || {
        let mut a = a.borrow_mut();
        a.angle_view = !a.angle_view;
        a.refresh();
    });
    let a = app.clone();
    ui.on_duplicate_sequence(move || a.borrow_mut().duplicate_sequence());
    let a = app.clone();
    ui.on_delete_sequence(move || a.borrow_mut().delete_sequence());
}

struct Nest {
    seq: Sequence,
    /// Sequence frame where the nested clips started.
    start: i64,
    /// Lowest source track (index) of each kind among the nested clips: where the nested clip goes.
    video_track: Option<usize>,
    audio_track: Option<usize>,
}

/// A new sequence holding copies of `ids` (new clip ids, links kept among them), shifted to start at 0
/// and on the same-numbered tracks of each kind.
fn extract(seq: &Sequence, ids: &[ClipId], name: String) -> Option<Nest> {
    let picked: Vec<(usize, &yarumi_timeline::Clip)> = ids
        .iter()
        .filter_map(|id| seq.find_clip(*id).map(|(t, c)| (t, &seq.tracks[t].clips[c])))
        .collect();
    let start = picked.iter().map(|(_, c)| c.start).min()?;
    let mut out = Sequence::new(name, seq.rate, seq.width, seq.height);
    out.sample_rate = seq.sample_rate;
    let rank = |t: usize| seq.tracks[..t].iter().filter(|o| o.kind == seq.tracks[t].kind).count();
    let lowest = |k: TrackKind| {
        picked
            .iter()
            .map(|(t, _)| *t)
            .filter(|t| seq.tracks[*t].kind == k)
            .min_by_key(|t| rank(*t))
    };
    let mut links = std::collections::HashMap::new();
    let new_ids: std::collections::HashMap<_, _> = picked.iter().map(|(_, c)| (c.id, ClipId::new())).collect();
    for (t, c) in &picked {
        let kind = seq.tracks[*t].kind;
        while out.tracks.iter().filter(|o| o.kind == kind).count() <= rank(*t) {
            out.push_track(kind);
        }
        let dest = out
            .tracks
            .iter()
            .filter(|o| o.kind == kind)
            .nth(rank(*t))
            .map(|o| o.id)?;
        let mut c = (*c).clone();
        c.id = new_ids[&c.id];
        c.layer = c.layer.remapped(&new_ids);
        c.particles = c.particles.remapped(&new_ids);
        c.puppet = c.puppet.map(|p| p.remapped(&new_ids));
        c.start -= start;
        c.link = c
            .link
            .map(|l| *links.entry(l).or_insert_with(yarumi_timeline::LinkId::new));
        let track = out.tracks.iter_mut().find(|o| o.id == dest)?;
        track.clips.push(c);
        track.clips.sort_by_key(|c| c.start);
    }
    Some(Nest {
        seq: out,
        start,
        video_track: lowest(TrackKind::Video),
        audio_track: lowest(TrackKind::Audio),
    })
}

/// `s` with a new sequence id and new clip ids; clips linked to each other stay linked to each other.
fn copy_of(s: &Sequence) -> Sequence {
    let mut s = s.clone();
    s.id = yarumi_core::SequenceId::new();
    let mut links = std::collections::HashMap::new();
    let clips = s.tracks.iter().flat_map(|t| &t.clips);
    let ids: std::collections::HashMap<_, _> = clips.map(|c| (c.id, ClipId::new())).collect();
    for c in s.tracks.iter_mut().flat_map(|t| &mut t.clips) {
        c.id = ids[&c.id];
        c.layer = c.layer.remapped(&ids);
        c.particles = c.particles.remapped(&ids);
        c.puppet = c.puppet.take().map(|p| p.remapped(&ids));
        c.link = c
            .link
            .map(|l| *links.entry(l).or_insert_with(yarumi_timeline::LinkId::new));
    }
    for c in &mut s.controls {
        c.layer = ids.get(&c.layer).copied().unwrap_or(c.layer);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_project_has_the_chosen_size_and_rate() {
        for (text, rate) in [
            ("23.976", FrameRate::ntsc(24)),
            ("25", FrameRate::fps(25)),
            ("29.97", FrameRate::ntsc(30)),
            ("59.94", FrameRate::ntsc(60)),
            ("60", FrameRate::fps(60)),
        ] {
            let s = &new_project("1080x1920", text).unwrap().sequences[0];
            assert_eq!((s.width, s.height, s.rate), (1080, 1920, rate));
        }
        assert_eq!(new_project("1920×1080", "30").unwrap().sequences[0].width, 1920);
        for (size, rate) in [
            ("1081x720", "30"),
            ("wide", "30"),
            ("1920x1080", "0"),
            ("1920x1080", "x"),
        ] {
            assert!(new_project(size, rate).is_err(), "{size} {rate}");
        }
    }

    #[test]
    fn sizes_parse_in_common_spellings() {
        assert_eq!(parse_size("1920x1080"), Some((1920, 1080)));
        assert_eq!(parse_size(" 1080 × 1920 "), Some((1080, 1920)));
        assert_eq!(parse_size("1280 720"), Some((1280, 720)));
        assert_eq!(parse_size("1280x"), None);
        assert_eq!(parse_size("1x2x3"), None);
        assert_eq!(parse_size("wide"), None);
    }

    #[test]
    fn sequences_take_after_a_file() {
        assert_eq!(frame_size(1921, 1081), (1920, 1080));
        assert_eq!(frame_size(16384, 8), (8192, 16));
        let rates = [29.83, 29.97, 30.0, 25.0, 24.9, 23.976, 24.0, 59.94, 119.88, 1000.0, 0.2];
        let shown = rates.map(|r| rate_text(usual_rate(r)));
        let want = [
            "29.97", "29.97", "30", "25", "25", "23.976", "24", "59.94", "119.88", "240", "1",
        ];
        assert_eq!(shown, want);
        for r in want {
            assert_eq!(rate_text(parse_rate(r).unwrap()), r, "typed as shown");
        }
    }

    #[test]
    fn new_sequences_get_the_first_free_number() {
        assert_eq!(next_name("Sequence", &["Sequence 01".into()]), "Sequence 02");
        assert_eq!(
            next_name("Sequence", &["Sequence 02".into(), "Other".into()]),
            "Sequence 01"
        );
    }

    #[test]
    fn copies_get_new_ids_and_keep_links_among_themselves() {
        let mut s = Sequence::new("A", yarumi_core::FrameRate::new(30, 1).unwrap(), 640, 360);
        let link = yarumi_timeline::LinkId::new();
        for t in &mut s.tracks {
            let mut c = yarumi_timeline::Clip::new(AssetId::new(), "c", 0, 10, None);
            c.link = Some(link);
            t.clips.push(c);
        }
        s.tracks[0].clips[0].layer.parent = Some(s.tracks[1].clips[0].id);
        let c = copy_of(&s);
        assert_eq!(c.tracks[0].clips[0].layer.parent, Some(c.tracks[1].clips[0].id));
        assert_ne!(c.id, s.id);
        let (old, new): (Vec<_>, Vec<_>) = (
            s.tracks.iter().flat_map(|t| &t.clips).collect(),
            c.tracks.iter().flat_map(|t| &t.clips).collect(),
        );
        assert_eq!(new.len(), 5);
        assert!(new.iter().zip(&old).all(|(n, o)| n.id != o.id && n.link != o.link));
        assert!(new.iter().all(|n| n.link == new[0].link));
    }

    #[test]
    fn extracted_clips_start_at_zero_on_matching_tracks() {
        let mut s = Sequence::new("A", yarumi_core::FrameRate::new(30, 1).unwrap(), 640, 360);
        let link = yarumi_timeline::LinkId::new();
        // V2 at 40..60, A1 at 40..60 (linked), V1 at 50..80; plus an unselected clip on V1.
        let mut add = |t: usize, start, len, link| {
            let mut c = yarumi_timeline::Clip::new(AssetId::new(), "c", start, len, None);
            c.link = link;
            let id = c.id;
            s.tracks[t].clips.push(c);
            id
        };
        let v2 = add(1, 40, 20, Some(link));
        let a1 = add(3, 40, 20, Some(link));
        let v1 = add(0, 50, 30, None);
        add(0, 0, 10, None);
        let n = extract(&s, &[v2, a1, v1], "N".into()).unwrap();
        assert_eq!((n.start, n.seq.duration()), (40, 40));
        assert_eq!((n.video_track, n.audio_track), (Some(0), Some(3)));
        let at = |t: usize| n.seq.tracks[t].clips.iter().map(|c| c.start).collect::<Vec<_>>();
        assert_eq!((at(0), at(1), at(3)), (vec![10], vec![0], vec![0]));
        assert_eq!(n.seq.tracks[1].clips[0].link, n.seq.tracks[3].clips[0].link);
        assert_ne!(n.seq.tracks[1].clips[0].link, Some(link));
        assert!(extract(&s, &[], "N".into()).is_none());
    }
}
