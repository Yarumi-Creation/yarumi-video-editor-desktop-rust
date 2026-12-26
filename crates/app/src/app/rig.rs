//! How the selected layer follows others beyond its position: ties, and what it takes from its parent.

use super::App;
use super::vfx::layer_name;
use slint::{ComponentHandle, SharedString};
use std::rc::Rc;
use yarumi_core::ClipId;
use yarumi_timeline::{Clip, EditCommand, Tie, TieKind, TrackKind};
use yarumi_ui::{MainWindow, ParamsUi};

impl App {
    /// The one selected layer, when it can be tied: a flat picture or null of a composition.
    fn rigged(&self) -> Option<&Clip> {
        let id = *self.selection.iter().next().filter(|_| self.selection.len() == 1)?;
        let (seq, c) = (self.seq(), self.clip(id)?);
        let video = seq
            .find_clip(id)
            .is_some_and(|(t, _)| seq.tracks[t].kind == TrackKind::Video);
        (seq.comp.is_some() && video && !c.layer.space && !self.is_fixed_kind(c)).then_some(c)
    }

    /// Layers `c` can be tied to: those that do not follow it already. For an outline, those with a mask.
    fn tie_targets(&self, c: &Clip, kind: TieKind) -> Vec<(ClipId, SharedString)> {
        let seq = self.seq();
        let tracks = seq.tracks.iter().enumerate().rev();
        let clips = tracks.flat_map(|(t, track)| track.clips.iter().enumerate().map(move |(i, o)| ((t, i), o)));
        clips
            .filter(|((t, _), o)| seq.tracks[*t].kind == TrackKind::Video && !o.layer.space)
            .filter(|(_, o)| kind != TieKind::Outline || o.mask.is_some())
            .filter(|(_, o)| !seq.follows(o.id, c.id))
            .map(|(at, o)| (o.id, layer_name(seq, at).into()))
            .collect()
    }

    pub(super) fn refresh_rig(&self, g: &ParamsUi) {
        let c = self.rigged();
        g.set_has_rig(c.is_some());
        let Some(c) = c else { return };
        g.set_rig_child(self.seq().parent_of(c).is_some());
        g.set_rig_own_turn(c.layer.own_turn);
        g.set_rig_own_size(c.layer.own_size);
        let tie = c.layer.tie;
        let kind = tie.and_then(|t| TieKind::ALL.iter().position(|k| *k == t.kind));
        g.set_rig_kind(kind.map_or(0, |i| i as i32 + 1));
        g.set_rig_on(tie.is_some_and(|t| t.on));
        let names: Vec<(ClipId, SharedString)> = tie.map(|t| self.tie_targets(c, t.kind)).unwrap_or_default();
        let chosen = tie.map(|t| {
            let found = names.iter().find(|(id, _)| *id == t.target);
            found.map_or("(gone)".into(), |(_, n)| n.clone())
        });
        g.set_rig_target(chosen.unwrap_or_default());
        let names: Vec<SharedString> = names.into_iter().map(|(_, n)| n).collect();
        g.set_rig_targets(slint::ModelRc::new(slint::VecModel::from(names)));
    }

    /// "kind" (0 for none), "target" (its place in the list), "on", "turn" or "size".
    fn set_rig(&mut self, what: &str, i: i32) {
        let Some(c) = self.rigged() else { return };
        let (clip, layer) = (c.id, c.layer);
        let i = i.max(0) as usize;
        let cmd = match (what, layer.tie) {
            ("kind", old) => {
                let kind = i.checked_sub(1).and_then(|i| TieKind::ALL.get(i).copied());
                let tie = kind.map(|kind| {
                    let all = self.tie_targets(c, kind);
                    let kept = old.map(|t| t.target).filter(|t| all.iter().any(|(id, _)| id == t));
                    kept.or(all.first().map(|(id, _)| *id)).map(|target| Tie {
                        kind,
                        target,
                        on: false,
                    })
                });
                match tie {
                    Some(None) => {
                        let need = if kind == Some(TieKind::Outline) {
                            "There is no other layer with a shape or mask to move along"
                        } else {
                            "There is no other layer to follow that does not follow this one"
                        };
                        return self.status(need, true);
                    }
                    tie => EditCommand::SetTie {
                        clip,
                        tie: tie.flatten(),
                    },
                }
            }
            ("target", Some(t)) => {
                let Some((target, _)) = self.tie_targets(c, t.kind).get(i).cloned() else {
                    return;
                };
                EditCommand::SetTie {
                    clip,
                    tie: Some(Tie { target, ..t }),
                }
            }
            ("on", Some(t)) => EditCommand::SetTie {
                clip,
                tie: Some(Tie { on: !t.on, ..t }),
            },
            ("turn" | "size", _) => EditCommand::SetInherit {
                clip,
                own_turn: layer.own_turn != (what == "turn"),
                own_size: layer.own_size != (what == "size"),
                frame: self.playhead,
            },
            _ => return,
        };
        self.exec(cmd);
        self.refresh();
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let a = app.clone();
    ui.global::<ParamsUi>()
        .on_set_rig(move |what, i| a.borrow_mut().set_rig(&what, i));
}
