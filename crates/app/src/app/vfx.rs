//! VFX Studio workspace: compositions (sequences whose tracks are layers) and their layer list. Layers are
//! ordinary clips, so preview, export, undo and saving work as in the rest of the app.

use super::App;
use super::motion::{hex, parse_hex};
use slint::{Color, ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::rc::Rc;
use yarumi_core::{AssetId, ClipId, Rational, SequenceId};
use yarumi_project::{Asset, AssetSource};
use yarumi_timeline::{
    Clip, Composition, Edge, EditCommand, LayerProps, LinkId, MaskShape, Matte, MatteMode, Sequence, TrackKind,
};
use yarumi_ui::{LayerKey, LayerRow, MainWindow, SequenceRow, TimeTick, VfxUi};

/// Layer label colours, by `LayerProps::label`.
pub(super) const LABELS: [(u8, u8, u8); LayerProps::LABELS as usize] = [
    (0x8B, 0x5C, 0xF6),
    (0x3B, 0x82, 0xF6),
    (0x14, 0xB8, 0xA6),
    (0x84, 0xCC, 0x16),
    (0xEA, 0xB3, 0x08),
    (0xF9, 0x73, 0x16),
    (0xEF, 0x44, 0x44),
    (0xEC, 0x48, 0x99),
];

/// Length of a new composition in seconds.
const NEW_SECONDS: i64 = 10;

/// Replaces a list shown by the UI only when it changed, so open fields and drags survive refreshes.
pub(super) fn put<T: Clone + PartialEq + 'static>(cur: ModelRc<T>, new: Vec<T>, set: impl FnOnce(ModelRc<T>)) {
    if cur.row_count() != new.len() {
        set(ModelRc::from(Rc::new(VecModel::from(new))));
    } else {
        for (i, v) in new.into_iter().enumerate() {
            if cur.row_data(i).as_ref() != Some(&v) {
                cur.set_row_data(i, v);
            }
        }
    }
}

/// The clips of a composition as rows, top layer first, then sound: (track, clip) indices.
fn rows(seq: &Sequence) -> Vec<(usize, usize)> {
    let of = |kind| {
        let tracks = seq.tracks.iter().enumerate().filter(move |(_, t)| t.kind == kind);
        tracks.flat_map(|(t, track)| (0..track.clips.len()).map(move |c| (t, c)))
    };
    let mut out: Vec<_> = of(TrackKind::Video).collect();
    out.reverse();
    out.extend(of(TrackKind::Audio));
    out
}

/// A layer goes by its track's name; clips sharing a track by their own.
pub(super) fn layer_name(seq: &Sequence, (t, c): (usize, usize)) -> &str {
    let track = &seq.tracks[t];
    if track.clips.len() == 1 {
        &track.name
    } else {
        &track.clips[c].name
    }
}

/// Layers that row `row` may take as parent or matte; a matte needs a picture.
fn candidates(
    seq: &Sequence,
    row: (usize, usize),
    matte: bool,
    picture: impl Fn(AssetId) -> bool,
) -> Vec<(usize, usize)> {
    let me = seq.tracks[row.0].clips[row.1].id;
    rows(seq)
        .into_iter()
        .filter(|&(t, c)| {
            let o = &seq.tracks[t].clips[c];
            let fits = if matte {
                o.layer.matte.is_none() && picture(o.asset)
            } else {
                !seq.follows(o.id, me)
            };
            seq.tracks[t].kind == TrackKind::Video && o.id != me && fits
        })
        .collect()
}

/// Ruler marks: at most about ten, on whole seconds.
fn ticks(seconds: f64) -> Vec<TimeTick> {
    let step = [1, 2, 5, 10, 30, 60, 120, 300, 600, 1800, 3600]
        .into_iter()
        .find(|s| seconds / *s as f64 <= 10.0)
        .unwrap_or(7200);
    (0..)
        .map(|i| i * step)
        .take_while(|s| (*s as f64) < seconds)
        .map(|s| TimeTick {
            x: (s as f64 / seconds) as f32,
            label: if s < 60 {
                format!("{s}s").into()
            } else {
                format!("{}:{:02}", s / 60, s % 60).into()
            },
        })
        .collect()
}

impl App {
    fn kind_name(&self, asset: AssetId, mask: bool) -> &'static str {
        match self.project.asset(asset).map(|a| &a.source) {
            Some(AssetSource::ColorMatte { .. }) if mask => "Shape",
            Some(AssetSource::ColorMatte { .. }) => "Solid",
            Some(AssetSource::Media { info, .. }) if info.video.as_ref().is_some_and(|v| v.still) => "Image",
            Some(AssetSource::Media { info, .. }) if info.video.is_some() => "Video",
            Some(AssetSource::Media { .. }) => "Sound",
            Some(AssetSource::Title {}) => "Text",
            Some(AssetSource::Adjustment {}) => "Adjustment",
            Some(AssetSource::Null {}) => "Null",
            Some(AssetSource::Pattern {}) => "Pattern",
            Some(AssetSource::Particles {}) => "Particles",
            Some(AssetSource::Camera {}) => "Camera",
            Some(AssetSource::Light {}) => "Light",
            Some(AssetSource::Sequence { .. }) => "Comp",
            None => "Missing",
        }
    }

    /// Null and adjustment layers, cameras and lights have none.
    pub(super) fn has_picture(&self, asset: AssetId) -> bool {
        let a = self.project.asset(asset);
        a.is_some_and(|a| {
            use AssetSource::{Adjustment, Camera, Light, Null};
            !matches!(a.source, Adjustment {} | Null {} | Camera {} | Light {})
        })
    }

    pub(super) fn refresh_vfx(&self, ui: &MainWindow) {
        let (g, seq) = (ui.global::<VfxUi>(), self.seq());
        let sequences = self.project.sequences.iter().enumerate().map(|(i, s)| {
            let s = if i == self.project.active_sequence { seq } else { s };
            SequenceRow {
                name: s.name.as_str().into(),
                comp: s.comp.is_some(),
                active: s.id == seq.id,
            }
        });
        put(g.get_sequences(), sequences.collect(), |m| g.set_sequences(m));
        g.set_is_comp(seq.comp.is_some());
        let Some(comp) = seq.comp else { return };
        let fps = seq.rate.to_f64();
        g.set_name(seq.name.as_str().into());
        g.set_size(format!("{}×{}", seq.width, seq.height).into());
        g.set_rate(format!("{} fps", super::sequences::rate_text(seq.rate)).into());
        g.set_seconds(format!("{:.2}", comp.duration as f64 / fps).into());
        self.refresh_shutter(&g);
        g.set_background(if comp.background[3] == 0 {
            "none".into()
        } else {
            hex(comp.background).into()
        });
        let assets = self.project.assets.iter().map(|a| SharedString::from(a.name.as_str()));
        put(g.get_assets(), assets.collect(), |m| g.set_assets(m));
        put(g.get_ticks(), ticks(comp.duration as f64 / fps), |m| g.set_ticks(m));

        let rows = rows(seq);
        let at = |f: i64| f as f32 / comp.duration as f32;
        let name_of = |id: Option<ClipId>| -> SharedString {
            id.and_then(|id| seq.find_clip(id))
                .map_or("".into(), |r| layer_name(seq, r).into())
        };
        let mut keys = Vec::new();
        let layers = rows.iter().enumerate().map(|(i, &(t, c))| {
            let (track, clip) = (&seq.tracks[t], &seq.tracks[t].clips[c]);
            let audio = track.kind == TrackKind::Audio;
            let frames = clip.params.all().flat_map(|p| p.keys.iter());
            let mut frames: Vec<i64> = frames.map(|k| clip.start + k.frame - clip.source_in).collect();
            frames.sort_unstable();
            frames.dedup();
            keys.extend(frames.into_iter().filter(|f| clip.contains(*f)).map(|f| LayerKey {
                row: i as i32,
                x: at(f),
            }));
            let matte = clip.layer.matte.filter(|m| seq.clip(m.layer).is_some());
            let (r, g, b) = LABELS[clip.layer.label as usize % LABELS.len()];
            LayerRow {
                name: layer_name(seq, (t, c)).into(),
                kind: self.kind_name(clip.asset, clip.mask.is_some()).into(),
                label: Color::from_rgb_u8(r, g, b),
                audio,
                picture: !audio && self.has_picture(clip.asset),
                space: clip.layer.space,
                flat: audio || self.is_fixed_kind(clip),
                hidden: if audio { track.muted } else { track.hidden },
                solo: track.solo,
                locked: track.locked,
                selected: self.selection.contains(&clip.id),
                parent: name_of(clip.layer.parent),
                matte: name_of(matte.map(|m| m.layer)),
                matte_mode: matte.map_or("", |m| m.mode.name()).into(),
                x: at(clip.start),
                w: at(clip.duration),
            }
        });
        put(g.get_layers(), layers.collect(), |m| g.set_layers(m));
        put(g.get_keys(), keys, |m| g.set_keys(m));
        self.refresh_vfx_playhead(ui);
    }

    pub(super) fn refresh_vfx_playhead(&self, ui: &MainWindow) {
        if let Some(c) = self.seq().comp {
            ui.global::<VfxUi>()
                .set_playhead(self.playhead as f32 / c.duration as f32);
        }
    }

    fn layer_row(&self, i: i32) -> Option<(usize, usize)> {
        rows(self.seq()).get(usize::try_from(i).ok()?).copied()
    }

    /// The selected layer's (track, clip) indices, when exactly one is selected.
    pub(super) fn selected_layer(&self) -> Option<(usize, usize)> {
        let mut ids = self.selection.iter();
        match (ids.next(), ids.next()) {
            (Some(id), None) => self.seq().find_clip(*id),
            _ => None,
        }
    }

    /// Puts a composition in the project bin, so it can be placed in other sequences.
    pub(super) fn sequence_asset(&mut self, name: &str, id: SequenceId) {
        self.project.assets.push(Asset {
            id: AssetId::new(),
            name: name.into(),
            source: AssetSource::Sequence { id },
        });
        self.assets_dirty = true;
    }

    fn new_composition(&mut self) {
        let cur = self.seq();
        let name = self.free_name("Comp");
        let len = cur.rate.seconds_to_frame(Rational::integer(NEW_SECONDS));
        let mut comp = Sequence::composition(&name, cur.rate, cur.width, cur.height, len);
        comp.sample_rate = cur.sample_rate;
        self.sequence_asset(&name, comp.id);
        self.project.sequences.push(comp);
        self.switch_sequence(self.project.sequences.len() - 1);
        self.status(format!("Created {name}; it is also in the bin"), false);
    }

    pub(super) fn set_composition(&mut self, change: impl FnOnce(&mut Composition)) {
        if let Some(mut comp) = self.seq().comp {
            change(&mut comp);
            self.exec(EditCommand::SetComposition { comp });
        }
        self.refresh();
    }

    /// Adds layers above the selected one, or on top, and selects them.
    fn add_layers(&mut self, items: Vec<(TrackKind, String, Clip)>) {
        if self.seq().comp.is_none() {
            return self.status("Open or create a composition first", true);
        }
        let above = self
            .selected_layer()
            .map(|(t, _)| &self.seq().tracks[t])
            .filter(|t| t.kind == TrackKind::Video)
            .map(|t| t.id);
        let ids = items.iter().map(|(_, _, c)| c.id).collect();
        if self.exec(EditCommand::AddLayers { items, above }) {
            self.selection = ids;
            if self.seq().graph.as_ref().is_some_and(|g| g.on) {
                self.status(
                    "Added. Connect its node to see it: this composition is drawn by its node graph",
                    false,
                );
            }
        }
        self.refresh();
    }

    /// Adds a generated layer over the whole length of the composition.
    pub(super) fn add_generated(&mut self, source: AssetSource, name: &str, setup: impl FnOnce(&mut Clip)) {
        let Some(comp) = self.seq().comp else {
            return self.status("Open or create a composition first", true);
        };
        let taken = |n: &str| self.seq().tracks.iter().any(|t| t.name == n);
        let label = (1..).map(|n| format!("{name} {n}")).find(|n| !taken(n));
        let asset = self.generated_asset(source.clone(), name);
        let mut clip = Clip::new(asset, name, 0, comp.duration, None);
        super::scene::stand(&source, &mut clip, (self.seq().width, self.seq().height));
        // The next label colour, so layers are easy to tell apart.
        clip.layer.label = (self.seq().tracks.len() % LABELS.len()) as u8;
        setup(&mut clip);
        self.add_layers(vec![(TrackKind::Video, label.expect("unbounded"), clip)]);
    }

    /// Adds a bin item at the playhead: its picture and its sound, linked, as a layer each.
    pub(super) fn add_asset_layer(&mut self, index: usize) {
        let Some(asset) = self.project.assets.get(index).cloned() else {
            return;
        };
        let (video, audio, length) = match self.asset_streams(&asset) {
            Ok(s) => s,
            Err(e) => return self.status(e, true),
        };
        let Some(comp) = self.seq().comp else { return };
        let duration = length.unwrap_or(comp.duration);
        let link = (video && audio).then(LinkId::new);
        // At the very end nothing would be seen.
        let start = if self.playhead < comp.duration {
            self.playhead
        } else {
            0
        };
        let kinds = [(video, TrackKind::Video), (audio, TrackKind::Audio)];
        let items = kinds.into_iter().filter(|(on, _)| *on).map(|(_, kind)| {
            let mut c = Clip::new(asset.id, asset.name.clone(), start, duration, length);
            c.link = link;
            if kind == TrackKind::Video && self.stretches(&asset.source) {
                c.source_len = None;
            }
            c.layer.label = (self.seq().tracks.len() % LABELS.len()) as u8;
            super::scene::stand(&asset.source, &mut c, (self.seq().width, self.seq().height));
            if matches!(asset.source, AssetSource::Title {}) {
                c.text = "Your title".into();
            }
            (kind, asset.name.clone(), c)
        });
        self.add_layers(items.collect());
    }

    fn duplicate_layer(&mut self) {
        let Some(r) = self.selected_layer() else {
            return self.status("Select one layer to duplicate", true);
        };
        let track = &self.seq().tracks[r.0];
        let name = format!("{} copy", layer_name(self.seq(), r));
        let mut clip = track.clips[r.1].clone();
        clip.id = ClipId::new();
        clip.link = None;
        self.add_layers(vec![(track.kind, name, clip)]);
    }

    fn delete_layer(&mut self) {
        let Some((t, c)) = self.selected_layer() else {
            return self.status("Select one layer to delete", true);
        };
        let track = &self.seq().tracks[t];
        let cmd = if track.clips.len() == 1 {
            EditCommand::RemoveTrack { track: track.id }
        } else {
            EditCommand::Delete {
                clips: vec![track.clips[c].id],
                ripple: false,
            }
        };
        if self.exec(cmd) {
            self.status("Deleted the layer", false);
        }
        self.refresh();
    }

    fn vfx_action(&mut self, what: &str) {
        let solid = AssetSource::ColorMatte {
            rgba: [0x8b, 0x5c, 0xf6, 255],
        };
        match what {
            "new" => self.new_composition(),
            "compose" => self.nest_selection(true),
            "copy" => self.duplicate_sequence(),
            "solid" => self.add_generated(solid, "Solid", |_| {}),
            "text" => self.add_generated(AssetSource::Title {}, "Text", |c| c.text = "Your title".into()),
            "rectangle" | "ellipse" => {
                let (shape, name) = if what == "ellipse" {
                    (MaskShape::Ellipse, "Ellipse")
                } else {
                    (MaskShape::Rectangle, "Rectangle")
                };
                let mask = self.centred_mask(shape);
                self.add_generated(solid, name, |c| c.mask = Some(mask));
            }
            "adjustment" => self.add_generated(AssetSource::Adjustment {}, "Adjustment", |_| {}),
            "null" => self.add_generated(AssetSource::Null {}, "Null", |_| {}),
            "pattern" => self.add_generated(AssetSource::Pattern {}, "Pattern", |_| {}),
            "particles" => {
                // The presets are made for 1080 lines.
                let scale = (self.seq().height as f64 / 10.8).round();
                self.add_generated(AssetSource::Particles {}, "Particles", |c| {
                    let (p, params) = yarumi_timeline::Particles::preset("Fountain").unwrap_or_default();
                    c.particles = p;
                    *c.params.particles = params;
                    c.params.scale.value = scale;
                });
            }
            "duplicate" => self.duplicate_layer(),
            "delete" => self.delete_layer(),
            "up" | "down" => {
                let Some((t, _)) = self.selected_layer() else {
                    return self.status("Select one layer to move", true);
                };
                // Picture layers are listed top first, sound layers in track order.
                let track = &self.seq().tracks[t];
                let up = (what == "up") == (track.kind == TrackKind::Video);
                let track = track.id;
                self.exec(EditCommand::MoveTrack { track, up });
                self.refresh();
            }
            _ => {}
        }
    }

    fn toggle_layer(&mut self, i: i32, what: &str) {
        let Some((t, c)) = self.layer_row(i) else { return };
        let track = &self.seq().tracks[t];
        let clip = &track.clips[c];
        let audio = track.kind == TrackKind::Audio;
        if what == "space" {
            let id = clip.id;
            return self.toggle_space(id);
        }
        let cmd = match what {
            "label" => EditCommand::SetLabel {
                clips: vec![clip.id],
                label: clip.layer.label + 1,
            },
            "matte-mode" => {
                let Some(m) = clip.layer.matte else { return };
                let at = MatteMode::ALL.iter().position(|x| *x == m.mode).unwrap_or(0);
                let mode = MatteMode::ALL[(at + 1) % MatteMode::ALL.len()];
                EditCommand::SetMatte {
                    clip: clip.id,
                    matte: Some(Matte { mode, ..m }),
                }
            }
            _ => EditCommand::SetTrackFlags {
                track: track.id,
                locked: (what == "locked").then_some(!track.locked),
                hidden: (what == "hidden" && !audio).then_some(!track.hidden),
                muted: (what == "hidden" && audio).then_some(!track.muted),
                solo: (what == "solo").then_some(!track.solo),
                targeted: None,
            },
        };
        self.exec(cmd);
        self.refresh();
    }

    fn rename_layer(&mut self, i: i32, name: &str) {
        let Some((t, _)) = self.layer_row(i) else { return };
        let (track, name) = (&self.seq().tracks[t], name.trim());
        if name.is_empty() || track.name == name {
            return;
        }
        if track.clips.len() > 1 {
            return self.status(
                "This layer shares its track with others, so it goes by its clip's name",
                true,
            );
        }
        let (track, name) = (track.id, name.to_string());
        self.exec(EditCommand::RenameTrack { track, name });
        self.refresh();
    }

    fn list_choices(&self, i: i32, matte: bool) {
        let (Some(ui), Some(r)) = (self.ui.upgrade(), self.layer_row(i)) else {
            return;
        };
        let seq = self.seq();
        let names = candidates(seq, r, matte, |a| self.has_picture(a))
            .into_iter()
            .map(|c| SharedString::from(layer_name(seq, c)));
        let list: Vec<_> = std::iter::once("None".into()).chain(names).collect();
        ui.global::<VfxUi>()
            .set_choices(ModelRc::from(Rc::new(VecModel::from(list))));
    }

    fn choose_layer(&mut self, i: i32, matte: bool, k: usize) {
        let Some(r) = self.layer_row(i) else { return };
        let seq = self.seq();
        let clip = &seq.tracks[r.0].clips[r.1];
        let other = k
            .checked_sub(1)
            .and_then(|k| candidates(seq, r, matte, |a| self.has_picture(a)).get(k).copied())
            .map(|(t, c)| seq.tracks[t].clips[c].id);
        let moves = clip.moves();
        let cmd = if matte {
            let mode = clip.layer.matte.map_or(MatteMode::Alpha, |m| m.mode);
            EditCommand::SetMatte {
                clip: clip.id,
                matte: other.map(|layer| Matte { layer, mode }),
            }
        } else {
            EditCommand::SetParent {
                clip: clip.id,
                parent: other,
                frame: self.playhead,
            }
        };
        if self.exec(cmd) && !matte && moves {
            self.status(
                "Parent changed. This layer's keyframes are now relative to it, so it may have moved",
                false,
            );
        }
        self.refresh();
    }

    fn drag_layer(&mut self, i: i32, what: i32, by: f32) {
        let (Some((t, c)), Some(comp)) = (self.layer_row(i), self.seq().comp) else {
            return;
        };
        let track = &self.seq().tracks[t];
        let clip = &track.clips[c];
        let delta = (by as f64 * comp.duration as f64).round() as i64;
        let id = clip.id;
        let cmd = match what {
            0 => EditCommand::Move {
                clip: id,
                track: track.id,
                start: (clip.start + delta).max(0),
            },
            _ => EditCommand::Trim {
                clip: id,
                edge: if what == 1 { Edge::Head } else { Edge::Tail },
                delta,
                ripple: false,
            },
        };
        self.exec(cmd);
        self.selection = std::iter::once(id).collect();
        self.refresh();
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<VfxUi>();
    let a = app.clone();
    g.on_open_sequence(move |i| a.borrow_mut().switch_sequence(i.max(0) as usize));
    let a = app.clone();
    g.on_rename(move |n| a.borrow_mut().rename_sequence(&n));
    let a = app.clone();
    g.on_set_size(move |t| a.borrow_mut().set_sequence_size(&t));
    let a = app.clone();
    g.on_set_seconds(move |t| {
        let mut a = a.borrow_mut();
        let seconds = t.trim().replace(',', ".").parse::<f64>().ok();
        match seconds.filter(|s| (0.01..=36_000.0).contains(s)) {
            Some(s) => {
                let frames = (s * a.seq().rate.to_f64()).round() as i64;
                a.set_composition(|c| c.duration = frames);
            }
            None => a.status(format!("\"{t}\" is not a length in seconds (up to 36000)"), true),
        }
    });
    let a = app.clone();
    g.on_set_background(move |t| {
        let mut a = a.borrow_mut();
        let colour = if t.trim().eq_ignore_ascii_case("none") {
            Some([0; 4])
        } else {
            parse_hex(&t)
        };
        match colour {
            Some(b) => a.set_composition(|c| c.background = b),
            None => a.status(format!("\"{t}\" is not a colour; use #RRGGBB or none"), true),
        }
    });
    let a = app.clone();
    g.on_action(move |w| a.borrow_mut().vfx_action(&w));
    let a = app.clone();
    g.on_add_asset(move |i| a.borrow_mut().add_asset_layer(i.max(0) as usize));
    let a = app.clone();
    g.on_select(move |i| {
        let mut a = a.borrow_mut();
        let id = a.layer_row(i).map(|(t, c)| a.seq().tracks[t].clips[c].id);
        a.selection = id.into_iter().collect();
        a.refresh();
    });
    let a = app.clone();
    g.on_toggle(move |i, w| a.borrow_mut().toggle_layer(i, &w));
    let a = app.clone();
    g.on_rename_layer(move |i, n| a.borrow_mut().rename_layer(i, &n));
    let a = app.clone();
    g.on_list_choices(move |i, m| a.borrow().list_choices(i, m));
    let a = app.clone();
    g.on_choose(move |i, m, k| a.borrow_mut().choose_layer(i, m, k.max(0) as usize));
    let a = app.clone();
    g.on_drag(move |i, w, by| a.borrow_mut().drag_layer(i, w, by));
    let a = app.clone();
    g.on_scrub(move |x| {
        let mut a = a.borrow_mut();
        if let Some(c) = a.seq().comp {
            a.scrub_to((x.clamp(0.0, 1.0) as f64 * c.duration as f64) as i64);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_are_listed_top_first_and_offer_only_legal_parents() {
        let mut s = Sequence::composition("C", yarumi_core::FrameRate::fps(30), 64, 36, 30);
        let mut ids = Vec::new();
        for kind in [TrackKind::Video, TrackKind::Video, TrackKind::Audio, TrackKind::Video] {
            let t = s.push_track(kind);
            let t = s.track_index(t).unwrap();
            let c = Clip::new(AssetId::new(), "c", 0, 30, None);
            ids.push(c.id);
            s.tracks[t].clips.push(c);
        }
        assert_eq!(rows(&s), [(3, 0), (1, 0), (0, 0), (2, 0)]);
        // Layer 1 follows layer 0, so 0 may only follow the top layer; its matte may be layer 1.
        s.tracks[1].clips[0].layer.parent = Some(ids[0]);
        let of = |row, matte| candidates(&s, row, matte, |a| a != s.tracks[3].clips[0].asset);
        assert_eq!(of((0, 0), false), [(3, 0)]);
        // The top layer is said to have no picture.
        assert_eq!(of((0, 0), true), [(1, 0)]);
        assert_eq!(of((1, 0), false), [(3, 0), (0, 0)]);
    }

    #[test]
    fn ruler_marks_stay_few_and_inside() {
        for seconds in [0.5, 3.0, 10.0, 47.0, 600.0, 36_000.0] {
            let t = ticks(seconds);
            assert!((1..=10).contains(&t.len()), "{seconds} s: {}", t.len());
            assert!(t.iter().all(|t| (0.0..1.0).contains(&t.x)));
        }
    }
}
