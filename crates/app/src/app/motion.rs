//! Motion Graphics workspace: title styling (font, weight, size, colour, alignment) for the selected
//! title clip, with the clip's keyframable transform alongside, and adding titles at the playhead.

use super::App;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::rc::Rc;
use yarumi_core::AssetId;
use yarumi_project::{Asset, AssetSource};
use yarumi_timeline::{Clip, EditCommand, Mask, MaskShape, PlaceMode, Preset, TextAlign, TextStyle, TrackKind};
use yarumi_ui::{MainWindow, MotionUi};

/// `#RRGGBB` or `#RRGGBBAA` (the `#` optional) as RGBA.
pub(super) fn parse_hex(s: &str) -> Option<[u8; 4]> {
    let h = s.trim().trim_start_matches('#');
    if !matches!(h.len(), 6 | 8) || !h.is_ascii() {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?, if h.len() == 8 { byte(6)? } else { 255 }])
}

pub(super) fn hex(c: [u8; 4]) -> String {
    if c[3] == 255 {
        format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
    } else {
        format!("#{:02X}{:02X}{:02X}{:02X}", c[0], c[1], c[2], c[3])
    }
}

impl App {
    fn title_style(&self) -> Option<(yarumi_core::ClipId, TextStyle)> {
        let id = self.title_clip()?;
        Some((id, self.clip(id)?.style.clone()))
    }

    /// Saves the selected title's look under `name` (replacing one of that name).
    fn save_look(&mut self, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return self.status("Type a name for the look", true);
        }
        let Some((_, style)) = self.title_style() else { return };
        self.settings.title_looks.insert(name.into(), style);
        self.save_settings();
        self.status(format!("Saved the look \"{name}\""), false);
        self.refresh();
    }

    fn apply_look(&mut self, name: &str) {
        let Some(style) = self.settings.title_looks.get(name).cloned() else {
            return;
        };
        self.restyle(|s| *s = style);
    }

    fn delete_look(&mut self, name: &str) {
        if self.settings.title_looks.remove(name).is_some() {
            self.save_settings();
            self.status(format!("Deleted the look \"{name}\""), false);
            self.refresh();
        }
    }

    pub(super) fn refresh_motion(&self, ui: &MainWindow) {
        let g = ui.global::<MotionUi>();
        let looks: Vec<SharedString> = self.settings.title_looks.keys().map(|k| k.as_str().into()).collect();
        if g.get_looks().iter().ne(looks.iter().cloned()) {
            g.set_looks(ModelRc::from(Rc::new(VecModel::from(looks))));
        }
        g.set_can_animate(self.plugin_target().is_some());
        if g.get_presets().row_count() == 0 {
            let names: Vec<SharedString> = Preset::ALL.iter().map(|p| p.name().into()).collect();
            g.set_presets(ModelRc::from(Rc::new(VecModel::from(names))));
        }
        let Some((_, s)) = self.title_style() else {
            g.set_has_title(false);
            return;
        };
        g.set_has_title(true);
        g.set_font_installed(s.font.is_empty() || self.motion_fonts.as_ref().is_none_or(|f| f.contains(&s.font)));
        g.set_font(s.font.as_str().into());
        g.set_bold(s.bold);
        g.set_size(s.size as f32);
        g.set_color(slint::Color::from_argb_u8(
            s.color[3], s.color[0], s.color[1], s.color[2],
        ));
        g.set_hex(hex(s.color).into());
        g.set_align(match s.align {
            TextAlign::Left => 0,
            TextAlign::Center => 1,
            TextAlign::Right => 2,
        });
    }

    fn animate(&mut self, i: usize) {
        let (Some(id), Some(&preset)) = (self.plugin_target(), Preset::ALL.get(i)) else {
            return self.status("Animation presets: select one video clip", true);
        };
        let seq = self.seq();
        let half = seq
            .rate
            .seconds_to_frame(yarumi_core::Rational::new(1, 2).expect("non-zero"));
        let size = (seq.width, seq.height);
        let Some(c) = self.clip(id) else { return };
        let params = Box::new(yarumi_timeline::apply_preset(c, preset, half.max(1), size));
        if self.exec(EditCommand::SetParams { clip: id, params }) {
            self.status(format!("{} applied", preset.name()), false);
        }
        self.refresh();
    }

    fn show_fonts(&self, filter: &str) {
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<MotionUi>();
        let Some(all) = &self.motion_fonts else {
            g.set_fonts_note("Reading installed fonts…".into());
            return;
        };
        let f = filter.trim().to_lowercase();
        let list: Vec<SharedString> = all
            .iter()
            .filter(|n| f.is_empty() || n.to_lowercase().contains(&f))
            .map(|n| n.as_str().into())
            .collect();
        g.set_fonts_note(if list.is_empty() {
            "No installed font matches".into()
        } else {
            "".into()
        });
        g.set_fonts(ModelRc::from(Rc::new(VecModel::from(list))));
    }

    fn restyle(&mut self, f: impl FnOnce(&mut TextStyle)) {
        let Some((clip, mut style)) = self.title_style() else {
            return;
        };
        f(&mut style);
        self.exec(EditCommand::SetTextStyle { clip, style });
        self.refresh();
    }

    fn add_title_at_playhead(&mut self) {
        self.add_title(self.playhead, None);
    }

    /// Places a five-second title at `start` on video track `on` (a track index) when it is free there,
    /// else on the top video track, adding a track when that one is locked or already has a clip there.
    pub(super) fn add_title(&mut self, start: i64, on: Option<usize>) {
        if let Some(track) = self.place_generated(start, on, AssetSource::Title {}, "Title", |c| {
            c.text = "Your title".into();
        }) {
            self.status(
                format!("Added a title on {track} — edit its text in the Inspector, its look in Motion Graphics"),
                false,
            );
        }
        self.refresh();
    }

    /// A mask of 30 % of the frame's height, as wide in pixels, so it starts as a circle or square.
    pub(super) fn centred_mask(&self, shape: MaskShape) -> Mask {
        let (w, h) = (self.seq().width as f32, self.seq().height as f32);
        Mask {
            width: 30.0 * h / w,
            height: 30.0,
            ..Mask::new(shape)
        }
    }

    /// A shape layer: a violet matte with a centred rectangle or ellipse mask, at the playhead. Its size,
    /// position and feather are the mask's (Color workspace / Inspector), its colour the matte's.
    fn add_shape(&mut self, shape: MaskShape) {
        let source = AssetSource::ColorMatte {
            rgba: [0x8b, 0x5c, 0xf6, 255],
        };
        let mask = self.centred_mask(shape);
        let name = if shape == MaskShape::Ellipse {
            "Ellipse"
        } else {
            "Rectangle"
        };
        if let Some(track) = self.place_generated(self.playhead, None, source, name, |c| c.mask = Some(mask)) {
            self.status(
                format!(
                    "Added a {} on {track} — shape it in the Color workspace mask fields",
                    name.to_lowercase()
                ),
                false,
            );
        }
        self.refresh();
    }

    fn add_pattern(&mut self) {
        if let Some(track) = self.place_generated(self.playhead, None, AssetSource::Pattern {}, "Pattern", |_| {}) {
            self.status(
                format!("Added a pattern on {track} — choose its kind and colours in the Inspector"),
                false,
            );
        }
        self.refresh();
    }

    /// The bin's asset with this source, added under `name` when there is none.
    pub(super) fn generated_asset(&mut self, source: AssetSource, name: &str) -> AssetId {
        if let Some(a) = self.project.assets.iter().find(|a| a.source == source) {
            return a.id;
        }
        let id = AssetId::new();
        self.project.assets.push(Asset {
            id,
            name: name.into(),
            source,
        });
        self.assets_dirty = true;
        id
    }

    /// Whether clips of it can be any length: a composition with a hold time.
    pub(super) fn stretches(&self, source: &AssetSource) -> bool {
        let AssetSource::Sequence { id } = source else {
            return false;
        };
        let comp = self.sequence_by_id(*id).and_then(|s| s.comp);
        comp.is_some_and(|c| c.hold.is_some())
    }

    /// Places a clip of a generated asset (reusing an identical one in the bin), five seconds or a sequence's
    /// length long and set up by `setup`, and selects it; returns the track's name.
    pub(super) fn place_generated(
        &mut self,
        start: i64,
        on: Option<usize>,
        source: AssetSource,
        name: &str,
        setup: impl FnOnce(&mut Clip),
    ) -> Option<String> {
        let rate = self.seq().rate;
        let own = match source {
            AssetSource::Sequence { id } => self.sequence_by_id(id).map(|s| s.duration()),
            _ => None,
        };
        let len = own.unwrap_or_else(|| rate.seconds_to_frame(yarumi_core::Rational::integer(5)));
        // Not a template that waits: it has no end.
        let source_len = own.filter(|_| !self.stretches(&source));
        let free = |t: &yarumi_timeline::Track| {
            t.kind == TrackKind::Video && !t.locked && !t.clips.iter().any(|c| c.start < start + len && c.end() > start)
        };
        let chosen = on.and_then(|i| self.seq().tracks.get(i)).filter(|t| free(t)).cloned();
        let top = |s: &yarumi_timeline::Sequence| s.tracks.iter().rev().find(|t| t.kind == TrackKind::Video).cloned();
        if chosen.is_none() && top(self.seq()).is_none_or(|t| !free(&t)) {
            self.exec(EditCommand::AddTrack { kind: TrackKind::Video });
        }
        let track = chosen.or_else(|| top(self.seq()))?;
        let asset = self.generated_asset(source, name);
        let mut clip = Clip::new(asset, name, start, len, source_len);
        setup(&mut clip);
        let id = clip.id;
        self.exec(EditCommand::Place {
            track: track.id,
            clip,
            mode: PlaceMode::Overwrite,
        })
        .then(|| {
            self.selection = std::iter::once(id).collect();
            track.name
        })
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<MotionUi>();
    let a = app.clone();
    g.on_search_fonts(move |f| a.borrow().show_fonts(&f));
    let a = app.clone();
    g.on_set_font(move |f| a.borrow_mut().restyle(|s| s.font = f.to_string()));
    let a = app.clone();
    g.on_set_bold(move |b| a.borrow_mut().restyle(|s| s.bold = b));
    let a = app.clone();
    g.on_set_size(move |v| {
        if v.is_finite() {
            a.borrow_mut().restyle(|s| s.size = (v as f64 * 10.0).round() / 10.0);
        }
    });
    let a = app.clone();
    g.on_set_color(move |h| {
        let mut a = a.borrow_mut();
        match parse_hex(&h) {
            Some(c) => a.restyle(|s| s.color = c),
            None => a.status(format!("\"{h}\" is not a colour; use #RRGGBB or #RRGGBBAA"), true),
        }
    });
    let a = app.clone();
    g.on_save_look(move |n| a.borrow_mut().save_look(&n));
    let a = app.clone();
    g.on_apply_look(move |n| a.borrow_mut().apply_look(&n));
    let a = app.clone();
    g.on_delete_look(move |n| a.borrow_mut().delete_look(&n));
    let a = app.clone();
    g.on_set_align(move |i| {
        let align = [TextAlign::Left, TextAlign::Center, TextAlign::Right][i.clamp(0, 2) as usize];
        a.borrow_mut().restyle(|s| s.align = align);
    });
    let a = app.clone();
    g.on_apply_preset(move |i| a.borrow_mut().animate(i.max(0) as usize));
    let a = app.clone();
    g.on_add_title(move || a.borrow_mut().add_title_at_playhead());
    let a = app.clone();
    g.on_add_shape(move |ellipse| {
        a.borrow_mut().add_shape(if ellipse {
            MaskShape::Ellipse
        } else {
            MaskShape::Rectangle
        })
    });

    let a = app.clone();
    g.on_add_pattern(move || a.borrow_mut().add_pattern());

    // Reading every installed font's metadata takes a moment; do it off the UI thread.
    std::thread::spawn(|| {
        let fonts = yarumi_compositor::font_families();
        super::post(move |a| {
            a.motion_fonts = Some(fonts);
            a.show_fonts("");
            a.refresh();
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_colours_round_trip() {
        assert_eq!(parse_hex("#8B5CF6"), Some([0x8B, 0x5C, 0xF6, 255]));
        assert_eq!(parse_hex("ff000080"), Some([255, 0, 0, 0x80]));
        assert_eq!(parse_hex("#12345"), None);
        assert_eq!(parse_hex("#GG0000"), None);
        assert_eq!(hex([0x8B, 0x5C, 0xF6, 255]), "#8B5CF6");
        assert_eq!(hex([255, 0, 0, 0x80]), "#FF000080");
    }
}
