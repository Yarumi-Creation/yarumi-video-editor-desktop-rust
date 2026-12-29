//! Remappable single-key shortcuts of the editing workspace (tools, transport, marking, zoom). The user's
//! changes are saved in settings.json; Ctrl shortcuts, arrows, Home/End, Delete, Escape and Space stay fixed.

use super::App;
use slint::{ModelRc, VecModel};
use std::collections::BTreeMap;
use std::rc::Rc;
use yarumi_ui::{MainWindow, ShortcutRow};

/// (id, label, default key). Keys are one lowercase character, optionally prefixed with `shift+`.
pub(super) const ACTIONS: [(&str, &str, &str); 41] = [
    ("tool.select", "Selection tool", "v"),
    ("tool.track-forward", "Track select forward", "a"),
    ("tool.track-backward", "Track select backward", "shift+a"),
    ("tool.ripple", "Ripple edit", "b"),
    ("tool.rolling", "Rolling edit", "n"),
    ("tool.rate", "Rate stretch", "r"),
    ("tool.razor", "Razor", "c"),
    ("tool.slip", "Slip", "y"),
    ("tool.slide", "Slide", "u"),
    ("tool.pen", "Pen (keyframes)", "p"),
    ("tool.hand", "Hand", "h"),
    ("tool.zoom", "Zoom tool", "z"),
    ("tool.text", "Text", "t"),
    ("tool.range", "Range", "g"),
    ("tool.mask", "Mask (on the monitor)", "shift+m"),
    ("play.shuttle-back", "Shuttle backward", "j"),
    ("play.stop", "Stop", "k"),
    ("play.shuttle-forward", "Shuttle forward", "l"),
    ("mark.in", "Mark in", "i"),
    ("mark.out", "Mark out", "o"),
    ("mark.clear", "Clear in and out", "shift+x"),
    ("marker.add", "Add marker", "m"),
    ("snap.toggle", "Snapping on / off", "s"),
    ("clip.enable", "Enable / disable clip", "shift+e"),
    ("clip.duplicate", "Duplicate clips", "shift+d"),
    ("clip.link", "Link / unlink clips", "shift+l"),
    ("clip.group", "Group / ungroup clips", "shift+g"),
    ("clip.mute", "Mute / unmute clip", "shift+s"),
    ("clip.replace", "Replace with bin item", "shift+r"),
    ("play.loop", "Loop playback on / off", "shift+k"),
    ("play.scrub", "Sound while scrubbing on / off", "shift+j"),
    ("view.match-frame", "Match frame (show the source)", "f"),
    ("view.full", "Picture on the whole screen", "shift+f"),
    ("view.still", "Save the frame as a picture", "shift+p"),
    ("bin.insert", "Insert bin item", ","),
    ("bin.overwrite", "Overwrite with bin item", "."),
    ("edit.lift", "Lift In/Out range", ";"),
    ("edit.extract", "Extract In/Out range", "'"),
    ("view.zoom-in", "Zoom in", "="),
    ("view.zoom-out", "Zoom out", "-"),
    ("view.fit", "Zoom to fit", "\\"),
];

/// The key typed: `text` lowercased, with `shift+` for shifted letters (punctuation already differs).
pub(super) fn chord(text: &str, shift: bool) -> String {
    let lower = text.to_lowercase();
    if shift && lower.chars().all(char::is_alphabetic) {
        format!("shift+{lower}")
    } else {
        lower
    }
}

/// A user-typed key ("Shift+E", "e", ",") in the stored form, or why it cannot be used.
fn normalize(input: &str) -> Result<String, String> {
    let t = input.trim().to_lowercase();
    let (shift, key) = match t.strip_prefix("shift+") {
        Some(k) => (true, k.trim()),
        None => (false, t.as_str()),
    };
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if !c.is_whitespace() && !c.is_ascii_digit() => Ok(if shift && c.is_alphabetic() {
            format!("shift+{c}")
        } else {
            c.to_string()
        }),
        _ => Err(format!(
            "\"{}\" is not a single key; type a letter or symbol, optionally as Shift+letter",
            input.trim()
        )),
    }
}

fn key_of<'a>(map: &'a BTreeMap<String, String>, id: &str, default: &'a str) -> &'a str {
    map.get(id).map_or(default, String::as_str)
}

/// The key of action `id` as a menu shows it.
pub(super) fn shown(map: &BTreeMap<String, String>, id: &str) -> String {
    let default = ACTIONS.iter().find(|a| a.0 == id).map_or("", |a| a.2);
    match key_of(map, id, default).split_once("shift+") {
        Some((_, k)) => format!("Shift+{}", k.to_uppercase()),
        None => key_of(map, id, default).to_uppercase(),
    }
}

/// The action bound to `chord`.
pub(super) fn action_for(map: &BTreeMap<String, String>, chord: &str) -> Option<&'static str> {
    ACTIONS
        .iter()
        .find(|(id, _, d)| key_of(map, id, d) == chord)
        .map(|(id, ..)| *id)
}

/// Binds action `i` to `input`; refused when another action already uses that key.
pub(super) fn rebind(map: &mut BTreeMap<String, String>, i: usize, input: &str) -> Result<String, String> {
    let (id, label, default) = *ACTIONS.get(i).ok_or("no such shortcut")?;
    let key = normalize(input)?;
    if let Some((_, other, _)) = ACTIONS.iter().find(|(o, _, d)| *o != id && key_of(map, o, d) == key) {
        return Err(format!("{key} is already used by {other}; change that one first"));
    }
    if key == default {
        map.remove(id);
    } else {
        map.insert(id.into(), key.clone());
    }
    Ok(format!("{label}: {key}"))
}

impl App {
    pub(super) fn refresh_shortcuts(&self, ui: &MainWindow) {
        let rows: Vec<ShortcutRow> = ACTIONS
            .iter()
            .map(|(id, label, d)| ShortcutRow {
                label: (*label).into(),
                key: key_of(&self.settings.shortcuts, id, d).into(),
                changed: self.settings.shortcuts.contains_key(*id),
            })
            .collect();
        ui.set_shortcuts(ModelRc::from(Rc::new(VecModel::from(rows))));
    }

    fn set_shortcut(&mut self, i: usize, input: &str) {
        match rebind(&mut self.settings.shortcuts, i, input) {
            Ok(msg) => {
                self.save_settings();
                self.status(format!("Shortcut {msg}"), false);
            }
            Err(e) => self.status(e, true),
        }
        if let Some(ui) = self.ui.upgrade() {
            self.refresh_shortcuts(&ui);
        }
    }

    pub(super) fn save_settings(&mut self) {
        if let Err(e) = self.settings.save() {
            self.status(format!("Could not save settings: {e}"), true);
        }
    }

    /// Runs a remappable action; false when `id` is unknown.
    pub(super) fn run_action(&mut self, id: &str) -> bool {
        let tool = |n| Some(n);
        let t = match id {
            "tool.select" => tool(0),
            "tool.track-forward" => tool(1),
            "tool.track-backward" => tool(2),
            "tool.ripple" => tool(3),
            "tool.rolling" => tool(4),
            "tool.rate" => tool(5),
            "tool.razor" => tool(6),
            "tool.slip" => tool(7),
            "tool.slide" => tool(8),
            "tool.pen" => tool(9),
            "tool.hand" => tool(10),
            "tool.zoom" => tool(11),
            "tool.text" => tool(12),
            "tool.range" => tool(14),
            "tool.mask" => tool(super::mask_tool::MASK_TOOL),
            _ => None,
        };
        if let Some(t) = t {
            self.set_tool(t);
            return true;
        }
        match id {
            "play.shuttle-back" => self.transport("back-shuttle"),
            "play.stop" => self.transport("stop"),
            "play.shuttle-forward" => self.transport("fwd-shuttle"),
            "mark.in" | "mark.out" | "mark.clear" | "marker.add" if self.source.focused => {
                self.source_mark(match id {
                    "mark.in" => "in",
                    "mark.out" => "out",
                    "marker.add" => "marker",
                    _ => "clear",
                });
            }
            "view.match-frame" => self.match_frame(),
            "view.full" => self.toggle_full(),
            "view.still" => self.ask_still(),
            "mark.in" => self.set_in_out(Some(Some(self.playhead)), None),
            "mark.out" => self.set_in_out(None, Some(Some(self.playhead))),
            "mark.clear" => self.set_in_out(Some(None), Some(None)),
            "marker.add" => self.add_marker(self.playhead),
            "snap.toggle" => {
                self.snapping = !self.snapping;
                self.status(if self.snapping { "Snapping on" } else { "Snapping off" }, false);
                self.refresh();
            }
            "clip.enable" => self.toggle_enabled(),
            "clip.duplicate" => self.duplicate_selection(),
            "clip.link" => self.toggle_link(),
            "clip.group" => self.toggle_group(),
            "clip.mute" => self.toggle_clip_mute(),
            "clip.replace" => self.replace_selection(),
            "play.scrub" => {
                self.settings.silent_scrub ^= true;
                self.save_settings();
                let on = if self.settings.silent_scrub { "off" } else { "on" };
                self.status(format!("Sound while scrubbing {on}"), false);
            }
            "play.loop" => {
                self.looping = !self.looping;
                let on = "Loop on: playing repeats from In to Out, or the whole sequence";
                self.status(if self.looping { on } else { "Loop off" }, false);
            }
            "bin.insert" | "bin.overwrite" if self.source.focused => {
                self.place_source(if id == "bin.insert" {
                    yarumi_timeline::PlaceMode::Insert
                } else {
                    yarumi_timeline::PlaceMode::Overwrite
                });
            }
            "bin.insert" | "bin.overwrite" => {
                let i = self.ui.upgrade().map_or(-1, |ui| ui.get_selected_asset());
                if let Ok(i) = usize::try_from(i) {
                    let mode = if id == "bin.insert" {
                        yarumi_timeline::PlaceMode::Insert
                    } else {
                        yarumi_timeline::PlaceMode::Overwrite
                    };
                    self.place_asset(i, mode);
                }
            }
            "edit.lift" | "edit.extract" => {
                self.exec(yarumi_timeline::EditCommand::LiftRange {
                    ripple: id == "edit.extract",
                });
                self.refresh();
            }
            "view.zoom-in" => self.zoom_key(1.5),
            "view.zoom-out" => self.zoom_key(1.0 / 1.5),
            "view.fit" => {
                let d = self.seq().duration().max(self.seq().rate.timecode_base() * 10);
                self.view.fit(d);
                self.refresh();
            }
            _ => return false,
        }
        true
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let a = app.clone();
    ui.on_set_shortcut(move |i, k| {
        if let Ok(i) = usize::try_from(i) {
            a.borrow_mut().set_shortcut(i, &k);
        }
    });
    let a = app.clone();
    ui.on_reset_shortcuts(move || {
        let mut a = a.borrow_mut();
        a.settings.shortcuts.clear();
        a.save_settings();
        a.status("Shortcuts reset to the defaults", false);
        if let Some(ui) = a.ui.upgrade() {
            a.refresh_shortcuts(&ui);
        }
    });
    app.borrow().refresh_shortcuts(ui);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_unique_and_rebinding_refuses_clashes() {
        let empty = BTreeMap::new();
        for (id, _, d) in ACTIONS {
            assert_eq!(normalize(d).as_deref(), Ok(d), "{id}");
            assert_eq!(action_for(&empty, d), Some(id), "{d} is bound once");
        }
        assert_eq!(chord("E", true), "shift+e");
        assert_eq!(chord("<", true), "<");
        let mut map = BTreeMap::new();
        let razor = ACTIONS.iter().position(|a| a.0 == "tool.razor").unwrap();
        assert!(rebind(&mut map, razor, "v").unwrap_err().contains("Selection tool"));
        assert!(rebind(&mut map, razor, "ab").is_err());
        assert!(rebind(&mut map, razor, "5").is_err());
        assert_eq!(rebind(&mut map, razor, "Shift+Q").unwrap(), "Razor: shift+q");
        assert_eq!(action_for(&map, "shift+q"), Some("tool.razor"));
        assert_eq!(action_for(&map, "c"), None, "the old key is free");
        rebind(&mut map, razor, "c").unwrap();
        assert!(map.is_empty(), "back to the default is not stored");
    }
}
