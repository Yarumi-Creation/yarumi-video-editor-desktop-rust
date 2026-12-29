//! The timeline's right-click menu: what it offers for a clip or for empty space, and running the choice.

use super::{App, keymap};
use slint::{ModelRc, VecModel};
use std::{cell::RefCell, rc::Rc};
use yarumi_core::ClipId;
use yarumi_timeline::{Clip, EditCommand, TrackKind};
use yarumi_ui::{MainWindow, MenuRow};

/// Where the menu was opened. Kept, since the view can move on while the menu is open.
pub struct At {
    clip: Option<ClipId>,
    track: Option<usize>,
    frame: i64,
    /// What each row does.
    ids: Vec<&'static str>,
}

/// (id, text, key; the id of a remappable shortcut starts with "@"). An empty id starts a new group.
type Entry = (&'static str, &'static str, &'static str);

fn clip_entries(video: bool, c: &Clip) -> Vec<Entry> {
    let (enabled, keyed) = (c.enabled, c.key.is_some());
    let mut v = vec![
        ("cut", "Cut", "Ctrl+X"),
        ("copy", "Copy", "Ctrl+C"),
        ("attributes", "Paste attributes", "Ctrl+Alt+V"),
        ("@clip.duplicate", "Duplicate", "@clip.duplicate"),
        ("@clip.replace", "Replace with the bin item", "@clip.replace"),
        ("@view.match-frame", "Match frame", "@view.match-frame"),
        ("", "", ""),
        ("split", "Split here", ""),
        ("delete", "Delete", "Del"),
        ("ripple", "Delete and close the gap", "Shift+Del"),
        ("", "", ""),
        (
            "@clip.link",
            if c.link.is_some() { "Unlink" } else { "Link" },
            "@clip.link",
        ),
        (
            "@clip.group",
            if c.group.is_some() { "Ungroup" } else { "Group" },
            "@clip.group",
        ),
        ("label", "Next label colour", ""),
        ("enable", if enabled { "Disable" } else { "Enable" }, "@clip.enable"),
        ("reverse", "Reverse", ""),
        ("dissolve", "Cross dissolve on / off", "Ctrl+D"),
    ];
    if video {
        let text = if keyed {
            "Green screen off"
        } else {
            "Green screen: make green see-through"
        };
        v.push(("key", text, ""));
    } else {
        v.push(("@clip.mute", if c.muted { "Unmute" } else { "Mute" }, "@clip.mute"));
        v.push(("peak", "Normalise peak", ""));
        v.push(("loudness", "Normalise loudness", ""));
    }
    v.push(("nest", "Nest", ""));
    v
}

const EMPTY: [Entry; 12] = [
    ("paste", "Paste at the playhead", "Ctrl+V"),
    ("all", "Select all", "Ctrl+A"),
    ("", "", ""),
    ("title", "Add title here", ""),
    ("marker", "Add marker here", ""),
    ("video", "Add video track", ""),
    ("audio", "Add audio track", ""),
    ("", "", ""),
    ("snapping", "Snapping on / off", "@snap.toggle"),
    ("@play.scrub", "Sound while scrubbing on / off", "@play.scrub"),
    ("fit", "Zoom to fit", "@view.fit"),
    ("@view.still", "Save the frame as a picture", "@view.still"),
];

const RECORD: Entry = ("record", "Record here from the playhead", "");

const TRACK: [Entry; 8] = [
    ("rename", "Rename", ""),
    ("duplicate", "Duplicate track", ""),
    ("up", "Move up", ""),
    ("down", "Move down", ""),
    ("video", "Add video track", ""),
    ("audio", "Add audio track", ""),
    ("", "", ""),
    ("remove", "Delete track and its clips", ""),
];

impl App {
    fn open_track_menu(&mut self, row: usize) {
        let Some(track) = self.rows.get(row).map(|r| r.track) else {
            return;
        };
        let mut entries = TRACK.to_vec();
        if self.seq().tracks[track].kind == TrackKind::Audio {
            entries.insert(0, RECORD);
        }
        self.show_menu(&entries);
        self.menu = Some(At {
            clip: None,
            track: Some(track),
            frame: 0,
            ids: entries.iter().map(|e| e.0).collect(),
        });
    }

    fn show_menu(&self, entries: &[Entry]) {
        let Some(ui) = self.ui.upgrade() else { return };
        let rows: Vec<MenuRow> = entries
            .iter()
            .map(|(id, text, key)| MenuRow {
                text: (*text).into(),
                key: match key.strip_prefix('@') {
                    Some(action) => keymap::shown(&self.settings.shortcuts, action).into(),
                    None => (*key).into(),
                },
                line: id.is_empty(),
            })
            .collect();
        ui.set_menu_rows(ModelRc::from(Rc::new(VecModel::from(rows))));
    }

    /// Runs a choice of the track menu; `false` when it is not one.
    fn track_picked(&mut self, id: &str, track: usize) -> bool {
        let Some(t) = self.seq().tracks.get(track) else {
            return false;
        };
        // The first sound track is drawn at the top, the first picture track at the bottom.
        let up = (id == "up") == (t.kind == TrackKind::Video);
        let track = t.id;
        self.exec(match id {
            "duplicate" => EditCommand::DuplicateTrack { track },
            "up" | "down" => EditCommand::MoveTrack { track, up },
            "remove" => EditCommand::RemoveTrack { track },
            _ => return false,
        });
        true
    }

    /// Selects the clip at (x, y) in the lanes, unless it is already, and fills the menu for it.
    fn open_menu(&mut self, x: f64, y: f64) {
        let frame = self.view.frame_at(x).max(0);
        let track = self.row_at(y).map(|r| r.track);
        let seq = self.seq();
        let clip = track.and_then(|t| seq.tracks[t].clips.iter().find(|c| c.contains(frame)));
        let entries = match (clip, track) {
            (Some(c), Some(t)) => clip_entries(seq.tracks[t].kind == TrackKind::Video, c),
            _ => EMPTY.to_vec(),
        };
        let clip = clip.map(|c| c.id);
        if let Some(id) = clip.filter(|id| !self.selection.contains(id)) {
            self.selection = self.seq().together(id).into_iter().collect();
            self.refresh();
        }
        self.show_menu(&entries);
        self.menu = Some(At {
            clip,
            track,
            frame,
            ids: entries.iter().map(|e| e.0).collect(),
        });
    }

    fn menu_picked(&mut self, i: usize) {
        let Some(at) = self.menu.take() else { return };
        let Some(id) = at.ids.get(i) else { return };
        if let Some(action) = id.strip_prefix('@') {
            self.run_action(action);
            return;
        }
        if let (Some(t), None) = (at.track, at.clip)
            && self.track_picked(id, t)
        {
            return self.refresh();
        }
        match *id {
            "cut" => self.cut_selection(),
            "copy" => {
                self.copy_selection();
            }
            "attributes" => self.paste_attributes(),
            "split" => {
                if let Some(clip) = at.clip {
                    self.exec(EditCommand::Razor { clip, at: at.frame });
                }
            }
            "delete" => self.delete_selection(false),
            "ripple" => self.delete_selection(true),
            "enable" => self.toggle_enabled(),
            "reverse" => self.toggle_reversed(),
            "dissolve" => self.toggle_dissolve(),
            "key" => {
                let on = at.clip.and_then(|id| self.clip(id)).is_some_and(|c| c.key.is_some());
                self.set_key(if on { "" } else { "#00B140" });
            }
            "nest" => self.nest_selection(false),
            "label" => self.next_label(),
            "peak" | "loudness" => self.normalise(*id == "peak"),
            "rename" => {
                let row = self.rows.iter().position(|r| Some(r.track) == at.track);
                if let (Some(ui), Some(row)) = (self.ui.upgrade(), row) {
                    ui.set_renaming(row as i32);
                }
            }
            "paste" => self.paste(),
            "all" => self.select_all(),
            "title" => self.add_title(at.frame, at.track),
            "marker" => self.add_marker(at.frame),
            "video" | "audio" => {
                let kind = if *id == "video" {
                    TrackKind::Video
                } else {
                    TrackKind::Audio
                };
                self.exec(EditCommand::AddTrack { kind });
            }
            "record" => {
                let track = at.track.and_then(|t| self.seq().tracks.get(t)).map(|t| t.id);
                return self.toggle_record(track);
            }
            "snapping" => {
                self.run_action("snap.toggle");
            }
            "fit" => {
                self.run_action("view.fit");
            }
            _ => {}
        }
        self.refresh();
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<RefCell<App>>) {
    let a = app.clone();
    ui.on_open_menu(move |x, y| a.borrow_mut().open_menu(x as f64, y as f64));
    let a = app.clone();
    ui.on_open_track_menu(move |row| a.borrow_mut().open_track_menu(row as usize));
    let a = app.clone();
    ui.on_rename_track(move |row, name| {
        let mut a = a.borrow_mut();
        let Some(t) = a.rows.get(row as usize).map(|r| a.seq().tracks[r.track].id) else {
            return;
        };
        a.exec(EditCommand::RenameTrack {
            track: t,
            name: name.trim().into(),
        });
        a.refresh();
    });
    let a = app.clone();
    ui.on_menu_picked(move |i| {
        if let Ok(i) = usize::try_from(i) {
            a.borrow_mut().menu_picked(i);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_shown_in_the_menu_exist() {
        let none = Default::default();
        let clip = Clip::new(yarumi_core::AssetId::new(), "c", 0, 10, None);
        for (.., key) in clip_entries(true, &clip).into_iter().chain(EMPTY) {
            if let Some(action) = key.strip_prefix('@') {
                assert_ne!(keymap::shown(&none, action), "", "{action}");
            }
        }
        let has_key = |video| clip_entries(video, &clip).iter().any(|e| e.0 == "key");
        assert!(has_key(true) && !has_key(false), "sound has no green screen");
    }
}
