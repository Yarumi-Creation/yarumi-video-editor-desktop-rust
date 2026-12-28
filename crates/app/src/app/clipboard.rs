//! Timeline copy, cut and paste. The clipboard is the app's own (clips reference project assets, so they
//! only make sense inside a project); paste overwrites at the playhead on the tracks the clips came from.

use super::App;
use std::collections::HashMap;
use yarumi_core::ClipId;
use yarumi_timeline::{Clip, EditCommand, LinkId, PlaceMode};

/// Copies of `clips` (track index, clip) moved so the earliest starts at `at`, with new ids and new links
/// (clips linked to each other in the copy stay linked to each other only).
pub(super) fn pasted(clips: &[(usize, Clip)], at: i64) -> Vec<(usize, Clip)> {
    let first = clips.iter().map(|(_, c)| c.start).min().unwrap_or(at);
    let mut links: HashMap<LinkId, LinkId> = HashMap::new();
    clips
        .iter()
        .map(|(t, c)| {
            let mut c = c.clone();
            c.id = ClipId::new();
            c.start += at - first;
            c.link = c.link.map(|l| *links.entry(l).or_default());
            c.group = c.group.map(|g| *links.entry(g).or_default());
            (*t, c)
        })
        .collect()
}

impl App {
    /// Copies the selection (with linked partners); returns how many clips were copied.
    pub(super) fn copy_selection(&mut self) -> usize {
        let seq = self.seq();
        let ids: std::collections::HashSet<ClipId> = self.selection.iter().flat_map(|id| seq.link_group(*id)).collect();
        let clips: Vec<(usize, Clip)> = seq
            .tracks
            .iter()
            .enumerate()
            .flat_map(|(t, track)| {
                track
                    .clips
                    .iter()
                    .filter(|c| ids.contains(&c.id))
                    .map(move |c| (t, c.clone()))
            })
            .collect();
        let n = clips.len();
        if n == 0 {
            self.status("Select clips to copy", true);
        } else {
            self.clipboard_kinds = clips.iter().map(|(t, _)| (*t, seq.tracks[*t].kind)).collect();
            self.clipboard_rate = self.seq().rate;
            self.clipboard = clips;
            self.status(format!("Copied {n} clip(s)"), false);
        }
        n
    }

    pub(super) fn cut_selection(&mut self) {
        if self.copy_selection() > 0 {
            self.delete_selection(false);
        }
    }

    pub(super) fn paste(&mut self) {
        if self.clipboard.is_empty() {
            return self.status("Nothing to paste: copy clips first (Ctrl+C)", true);
        }
        let (seq, from) = (self.seq(), self.clipboard_rate);
        let mut clips = self.clipboard.clone();
        if seq.rate != from {
            let nested = |c: &Clip| {
                let a = self.project.asset(c.asset);
                a.is_some_and(|a| matches!(a.source, yarumi_project::AssetSource::Sequence { .. }))
            };
            if clips.iter().any(|(_, c)| nested(c)) {
                return self.status(
                    "Nested sequences can only be pasted where the frame rate is the same",
                    true,
                );
            }
            clips.iter_mut().for_each(|(_, c)| c.change_rate(from, seq.rate));
        }
        let copies = pasted(&clips, self.playhead);
        let mut items = Vec::new();
        for (t, c) in copies {
            match seq.tracks.get(t) {
                Some(track) if track.kind == self.clipboard_kind(t) => items.push((track.id, c)),
                _ => return self.status("The tracks the clips were copied from no longer exist", true),
            }
        }
        let ids: Vec<ClipId> = items.iter().map(|(_, c)| c.id).collect();
        let n = ids.len();
        if self.exec(EditCommand::PlaceMany {
            items,
            mode: PlaceMode::Overwrite,
        }) {
            self.selection = ids.into_iter().collect();
            self.status(format!("Pasted {n} clip(s) at the playhead"), false);
        }
        self.refresh();
    }

    /// Gives the selected clips the look and sound of the copied one: video clips take after the first copied
    /// video clip, audio clips after the first copied audio clip.
    pub(super) fn paste_attributes(&mut self) {
        let source = |kind| self.clipboard.iter().find(|(t, _)| self.clipboard_kind(*t) == kind);
        let (seq, adjustment) = (self.seq(), yarumi_project::AssetSource::Adjustment {});
        let mut items = Vec::new();
        for id in &self.selection {
            let Some((t, c)) = seq.find_clip(*id) else { continue };
            let Some((_, from)) = source(seq.tracks[t].kind) else {
                continue;
            };
            let mut from = Box::new(from.clone());
            if self.clipboard_rate != seq.rate {
                from.change_rate(self.clipboard_rate, seq.rate);
            }
            // Plugins work on a clip's own picture, which an adjustment layer does not have.
            let target = &seq.tracks[t].clips[c];
            if self.project.asset(target.asset).is_some_and(|a| a.source == adjustment) {
                from.effects.clear();
            }
            items.push((*id, from));
        }
        if items.is_empty() {
            return self.status(
                "Paste attributes: copy a clip (Ctrl+C), then select the clips that should look like it",
                true,
            );
        }
        let n = items.len();
        if self.exec(EditCommand::PasteAttributes { items }) {
            self.status(format!("Pasted attributes onto {n} clip(s)"), false);
        }
        self.refresh();
    }

    /// Kind of track clipboard entry `t` was copied from (its clip's track kind at copy time).
    fn clipboard_kind(&self, t: usize) -> yarumi_timeline::TrackKind {
        self.clipboard_kinds
            .get(&t)
            .copied()
            .unwrap_or(yarumi_timeline::TrackKind::Video)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_core::AssetId;

    #[test]
    fn pasted_copies_move_and_relink() {
        let link = LinkId::new();
        let mut v = Clip::new(AssetId::new(), "v", 100, 50, None);
        let mut a = Clip::new(v.asset, "a", 100, 50, None);
        (v.link, a.link) = (Some(link), Some(link));
        let t = Clip::new(AssetId::new(), "t", 120, 10, None);
        let src = vec![(0, v.clone()), (3, a.clone()), (1, t.clone())];
        let out = pasted(&src, 400);
        assert_eq!(
            out.iter().map(|(t, c)| (*t, c.start)).collect::<Vec<_>>(),
            [(0, 400), (3, 400), (1, 420)]
        );
        assert!(out.iter().all(|(_, c)| ![v.id, a.id, t.id].contains(&c.id)), "new ids");
        let (l0, l1) = (out[0].1.link.unwrap(), out[1].1.link.unwrap());
        assert_eq!(l0, l1, "the pair stays linked");
        assert_ne!(l0, link, "but not to the originals");
        assert_eq!(out[2].1.link, None);
        // Pasting twice gives a second, independent pair.
        assert_ne!(pasted(&src, 0)[0].1.link, Some(l0));
    }
}
