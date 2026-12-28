//! Dragging things onto the timeline: items of the bin, which show the clips they would become, and transitions and
//! plugins onto clips.

use super::{App, pointer::Outcome, scene};
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use yarumi_core::{ClipId, TrackId, format_timecode};
use yarumi_project::{Asset, AssetSource};
use yarumi_timeline::{Clip, EditCommand, LinkId, PlaceMode, TrackKind};
use yarumi_ui::MainWindow;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Streams {
    #[default]
    Both,
    Video,
    Audio,
}

/// Something to place: an asset, or a part of it.
#[derive(Clone)]
pub struct Piece {
    pub asset: Asset,
    pub streams: Streams,
    /// First and one past the last frame of it, at the open sequence's rate.
    pub range: Option<(i64, i64)>,
}

impl Piece {
    pub fn whole(asset: Asset) -> Self {
        Self {
            asset,
            streams: Streams::Both,
            range: None,
        }
    }
}

/// What a drag carries. It never leaves this process, so other applications cannot send one.
#[derive(Clone)]
enum Dragged {
    /// By id: rows can change while it is dragged. From the bin (with all selected there), or from the source monitor.
    Asset(yarumi_core::AssetId, Streams, bool),
    /// Row in the effects list: a transition, or the row that removes it.
    Transition(i32),
    Plugin(i32),
}

/// Things held over the lanes, so that they can scroll under a pointer that does not move.
pub struct Hover {
    pub pieces: Vec<Piece>,
    pub at: (f64, f64),
    pub insert: bool,
}

impl App {
    /// The clip under a point of the lanes, and its track index.
    pub(super) fn clip_at(&self, x: f64, y: f64) -> Option<(ClipId, usize)> {
        let (f, track) = (self.view.frame_at(x), self.row_at(y)?.track);
        let t = self.seq().tracks.get(track)?;
        t.clips.iter().find(|c| c.contains(f)).map(|c| (c.id, track))
    }

    /// The clips that `piece` becomes at `start`, picture and sound linked: each on track `on` when it is of its kind,
    /// or else on the targeted track.
    pub(super) fn clips_for(
        &self,
        piece: &Piece,
        start: i64,
        on: Option<usize>,
    ) -> Result<Vec<(TrackId, Clip)>, String> {
        let (seq, asset) = (self.seq(), &piece.asset);
        let (video, audio, length) = self.asset_streams(asset)?;
        let wanted = [
            (video && piece.streams != Streams::Audio, TrackKind::Video),
            (audio && piece.streams != Streams::Video, TrackKind::Audio),
        ];
        if wanted.iter().all(|w| !w.0) {
            let what = if piece.streams == Streams::Audio {
                "sound"
            } else {
                "picture"
            };
            return Err(format!("{} has no {what}", asset.name));
        }
        // Stills and mattes get a 5 second default; media is placed whole.
        let whole = length.unwrap_or_else(|| seq.rate.seconds_to_frame(yarumi_core::Rational::integer(5)));
        let (from, to) = match piece.range {
            Some((a, b)) => (a.clamp(0, whole - 1), b.min(whole).max(a + 1)),
            None => (0, whole),
        };
        let mut items = Vec::new();
        for (_, kind) in wanted.into_iter().filter(|w| w.0) {
            let onto = on.map(|t| &seq.tracks[t]).filter(|t| t.kind == kind);
            let targeted = || seq.tracks.iter().find(|t| t.kind == kind && t.targeted);
            let Some(track) = onto.or_else(targeted) else { continue };
            let mut clip = Clip::new(asset.id, asset.name.clone(), start, to - from, length);
            clip.source_in = if length.is_some() { from } else { 0 };
            if kind == TrackKind::Video && self.stretches(&asset.source) {
                clip.source_len = None;
            }
            scene::stand(&asset.source, &mut clip, (seq.width, seq.height));
            if matches!(asset.source, AssetSource::Title {}) {
                clip.text = "Your title".into();
            }
            items.push((track.id, clip));
        }
        if items.len() > 1 {
            let link = LinkId::new();
            items.iter_mut().for_each(|(_, c)| c.link = Some(link));
        }
        if items.is_empty() {
            return Err("No targeted track for this item — click a track's V/A label to target it".into());
        }
        Ok(items)
    }

    /// The pieces one after the other from the frame at (x, y).
    fn place_outcome(&self, h: &Hover) -> Result<Outcome, String> {
        let (x, y) = h.at;
        // Beside the tracks the nearest one is meant.
        let row = self
            .rows
            .iter()
            .min_by_key(|r| (y - y.clamp(r.y, r.y + r.h)).abs() as i64)
            .ok_or("The sequence has no tracks")?;
        let mut items: Vec<(TrackId, Clip)> = Vec::new();
        let mut problem = None;
        let mut at = 0;
        for p in &h.pieces {
            match self.clips_for(p, at, Some(row.track)) {
                Ok(clips) => {
                    at += clips[0].1.duration;
                    items.extend(clips);
                }
                Err(e) => problem = Some(e),
            }
        }
        if items.is_empty() {
            return Err(problem.unwrap_or_else(|| "Nothing to place".into()));
        }
        let from = self.view.frame_at(x);
        let (from, snapped) = self.snap_move(&[0, at], from, &HashSet::new());
        let from = from.max(0);
        items.iter_mut().for_each(|(_, c)| c.start += from);
        let rate = self.seq().rate;
        let what = if h.insert { "insert" } else { "overwrite" };
        Ok(Outcome {
            hint: format!(
                "{what} at {} · {}",
                format_timecode(from, rate),
                format_timecode(at, rate)
            ),
            cmd: EditCommand::PlaceMany {
                items,
                mode: if h.insert {
                    PlaceMode::Insert
                } else {
                    PlaceMode::Overwrite
                },
            },
            snapped,
        })
    }

    /// Shows the clips that `h` would become; whether it can be dropped there.
    pub(super) fn hover(&mut self, h: Hover) -> bool {
        self.hint_at = h.at;
        let ok = match self.place_outcome(&h) {
            Ok(o) => {
                self.show_outcome(Some(o));
                self.shown.is_some()
            }
            Err(e) => {
                self.show_outcome(None);
                self.show_hint(&e, true);
                false
            }
        };
        self.hovering = Some(h);
        ok
    }

    pub(super) fn hover_tick(&mut self) {
        if let Some(at) = self.hovering.as_ref().map(|h| h.at)
            && self.scroll_at_edge(at).is_some()
            && let Some(h) = self.hovering.take()
        {
            self.hover(h);
        }
    }

    pub(super) fn hover_end(&mut self) {
        if self.hovering.take().is_some() {
            self.end_shown();
        }
    }

    /// Places the pieces and selects them. Files that are not in the project yet are added to it by the caller.
    pub(super) fn drop_pieces(&mut self, h: Hover) {
        self.hovering = None;
        match self.place_outcome(&h) {
            Ok(o) => {
                let EditCommand::PlaceMany { items, .. } = &o.cmd else {
                    return;
                };
                let ids: HashSet<ClipId> = items.iter().map(|(_, c)| c.id).collect();
                if self.exec(o.cmd) {
                    self.selection = ids;
                }
            }
            Err(e) => self.status(e, true),
        }
        self.end_shown();
    }

    /// The item, with all that are selected with it when it comes from the bin.
    fn pieces(&self, id: yarumi_core::AssetId, streams: Streams, from_bin: bool) -> Vec<Piece> {
        let assets = if from_bin {
            self.picked_with(id)
        } else {
            self.project.asset(id).cloned().into_iter().collect()
        };
        let piece = |asset: Asset| Piece {
            streams,
            range: self.marked_range(asset.id),
            asset,
        };
        assets.into_iter().map(piece).collect()
    }

    fn can_drop(&mut self, d: Dragged, x: f64, y: f64, insert: bool) -> bool {
        match d {
            Dragged::Asset(id, streams, from_bin) => {
                let pieces = self.pieces(id, streams, from_bin);
                if pieces.is_empty() {
                    return false;
                }
                self.hover(Hover {
                    pieces,
                    at: (x, y),
                    insert,
                })
            }
            _ => {
                let open = |t: usize| self.seq().tracks.get(t).is_some_and(|t| !t.locked);
                self.clip_at(x, y).is_some_and(|(_, t)| open(t))
            }
        }
    }

    fn drop_at(&mut self, d: Dragged, x: f64, y: f64, insert: bool) {
        if let Dragged::Asset(id, streams, from_bin) = d {
            let pieces = self.pieces(id, streams, from_bin);
            return self.drop_pieces(Hover {
                pieces,
                at: (x, y),
                insert,
            });
        }
        if !self.can_drop(d.clone(), x, y, insert) {
            return;
        }
        let Some((clip, _)) = self.clip_at(x, y) else { return };
        // The effect goes on the clip it was dropped on (with its linked sound), which also becomes selected.
        self.selection = self.seq().link_group(clip).into_iter().collect();
        match d {
            Dragged::Transition(i) => self.apply_effect(i),
            Dragged::Plugin(i) => self.add_plugin(i),
            Dragged::Asset(..) => {}
        }
        self.refresh();
    }

    /// Insert or Overwrite of a piece at the playhead on the targeted tracks.
    pub(super) fn place_piece(&mut self, piece: &Piece, mode: PlaceMode) {
        let start = self.playhead;
        let items = match self.clips_for(piece, start, None) {
            Ok(i) => i,
            Err(e) => return self.status(e, true),
        };
        let ids = items.iter().map(|(_, c)| c.id).collect();
        let end = items[0].1.end();
        if self.exec(EditCommand::PlaceMany { items, mode }) {
            self.selection = ids;
            self.playhead = end;
            self.view.follow(end);
        }
        self.refresh();
    }
}

fn dragged(data: &slint::DataTransfer) -> Option<Dragged> {
    data.user_data()?.downcast_ref::<Dragged>().cloned()
}

/// The bin's item in what is dragged.
pub(super) fn bin_item(data: &slint::DataTransfer) -> Option<yarumi_core::AssetId> {
    match dragged(data)? {
        Dragged::Asset(id, _, true) => Some(id),
        _ => None,
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<RefCell<App>>) {
    let a = app.clone();
    ui.on_drag_data(move |kind, i| {
        let mut data = slint::DataTransfer::default();
        // Asked for while the bin is drawn too, when the app may be busy; asked again when a drag begins.
        let Ok(a) = a.try_borrow() else { return data };
        let of_row = || {
            usize::try_from(i)
                .ok()
                .and_then(|i| a.project.assets.get(i))
                .map(|a| a.id)
        };
        let what = match kind.as_str() {
            "transition" => Some(Dragged::Transition(i)),
            "plugin" => Some(Dragged::Plugin(i)),
            "source" => a.source.asset.map(|id| Dragged::Asset(id, Streams::Both, false)),
            "source-video" => a.source.asset.map(|id| Dragged::Asset(id, Streams::Video, false)),
            "source-audio" => a.source.asset.map(|id| Dragged::Asset(id, Streams::Audio, false)),
            _ => of_row().map(|id| Dragged::Asset(id, Streams::Both, true)),
        };
        if let Some(what) = what {
            data.set_user_data(Rc::new(what) as Rc<dyn Any>);
        }
        data
    });
    let a = app.clone();
    ui.on_can_drop(move |data, x, y, insert| {
        dragged(&data).is_some_and(|d| {
            a.try_borrow_mut()
                .is_ok_and(|mut a| a.can_drop(d, x as f64, y as f64, insert))
        })
    });
    let a = app.clone();
    ui.on_dropped(move |data, x, y, insert| {
        if let Some(d) = dragged(&data) {
            a.borrow_mut().drop_at(d, x as f64, y as f64, insert);
        }
    });
    let a = app.clone();
    ui.on_drag_left(move || {
        if let Ok(mut a) = a.try_borrow_mut() {
            a.hover_end();
        }
    });
}
