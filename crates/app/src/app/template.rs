//! Motion graphics templates: which settings of a composition's layers clips may change, those settings of the
//! selected clip, and the library of templates (a few built in, the user's own in the config folder).

use super::App;
use super::motion::{hex, parse_hex};
use super::vfx::{layer_name, put};
use slint::{ComponentHandle, SharedString};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use yarumi_core::{AssetId, ClipId, FrameRate, Rational, SequenceId};
use yarumi_project::{Asset, AssetSource, EXTENSION, Project};
use yarumi_timeline::{
    Clip, Control, EditCommand, Field, Interp, Mask, MaskShape, Param, Pattern, PatternKind, Preset, Prop, Sequence,
    Setting, TextAlign, TextStyle, TrackKind,
};
use yarumi_ui::{ControlRow, MainWindow, SettingRow, TemplateUi};

const BUILT_IN: [&str; 3] = ["Lower third", "Title card", "Captioned picture"];

/// The user's templates: a folder each, holding a project file and the media it needs.
fn folder() -> Option<PathBuf> {
    crate::plugins::folder().map(|d| d.with_file_name("templates"))
}

/// Names and project files of the user's templates.
pub(super) fn load() -> Vec<(String, PathBuf)> {
    let dirs = folder().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten();
    let mut out: Vec<_> = dirs
        .flatten()
        .filter_map(|d| {
            let file = std::fs::read_dir(d.path())
                .ok()?
                .flatten()
                .map(|f| f.path())
                .find(|f| f.extension().is_some_and(|e| e == EXTENSION))?;
            let p = Project::load(&file).ok()?;
            Some((p.sequences[p.active_sequence].name.clone(), file))
        })
        .collect();
    out.sort();
    out
}

/// `prop` going through `keys` (frame, value), easing in and out.
fn animate(c: &mut Clip, prop: Prop, keys: &[(i64, f64)]) {
    let p = c.params.get_mut(prop);
    *p = Param::constant(keys[0].1);
    p.set_animated(keys[0].0, true);
    for &(f, v) in keys {
        p.set(f, v);
        p.set_interp(f, Interp::Ease);
    }
}

/// A built-in template made for `like`'s size and frame rate. `asset` finds or adds a generated asset.
fn built_in(which: usize, like: &Sequence, asset: &mut dyn FnMut(AssetSource, &str) -> AssetId) -> Sequence {
    let (rate, w, h) = (like.rate, like.width, like.height);
    let len = rate.seconds_to_frame(Rational::integer(5)).max(8);
    let half = rate.seconds_to_frame(Rational::new(1, 2).expect("non-zero")).max(1);
    let end = len - 1;
    let mut s = Sequence::composition(BUILT_IN[which], rate, w, h, len);
    s.id = built_in_id(which, rate, w, h);
    if let Some(c) = &mut s.comp {
        c.hold = Some(len / 2);
    }
    let y = |share: f64| share * h as f64;
    let white = AssetSource::ColorMatte { rgba: [255; 4] };
    let null = Clip::new(asset(AssetSource::Null {}, "Null"), "Layout", 0, len, None);
    let layout = null.id;
    let mut add = |name: &str, mut c: Clip| {
        c.name = name.into();
        if c.id != layout {
            c.layer.parent = Some(layout);
        }
        let id = c.id;
        let t = s.push_track(TrackKind::Video);
        let t = s.track_index(t).expect("just added");
        s.tracks[t].name = name.into();
        s.tracks[t].clips.push(c);
        id
    };
    let mut text = |words: &str, size: f64, align: TextAlign, bold: bool, down: f64| {
        let mut c = Clip::new(asset(AssetSource::Title {}, "Title"), "", 0, len, None);
        c.text = words.into();
        c.style = TextStyle {
            size,
            align,
            bold,
            ..Default::default()
        };
        c.params.pos_y.value = y(down);
        c.params = yarumi_timeline::apply_preset(&c, Preset::FadeIn, half, (w, h));
        c.params = yarumi_timeline::apply_preset(&c, Preset::FadeOut, half, (w, h));
        c
    };
    // A rectangle `width` wide that opens from its left edge or its middle, in percent of the frame.
    let bar =
        |asset: AssetId, fill: [u8; 4], (left, width): (f64, f64), (middle, height): (f64, f64), centred: bool| {
            let mut c = Clip::new(asset, "", 0, len, None);
            c.fill = Some(fill);
            c.mask = Some(Mask {
                x: (left + width / 2.0) as f32,
                y: middle as f32,
                width: width as f32,
                height: height as f32,
                feather: 0.0,
                ..Mask::new(MaskShape::Rectangle)
            });
            let keys = |shut: f64, open: f64| [(0, shut), (half, open), (end - half, open), (end, shut)];
            animate(&mut c, Prop::MaskWidth, &keys(0.0, width));
            if !centred {
                animate(&mut c, Prop::MaskX, &keys(left, left + width / 2.0));
            }
            // A mask is never quite closed, so the last of it fades.
            let blink = (half / 5).max(1);
            c.params = yarumi_timeline::apply_preset(&c, Preset::FadeIn, blink, (w, h));
            c.params = yarumi_timeline::apply_preset(&c, Preset::FadeOut, blink, (w, h));
            c
        };
    let control = |name: &str, layer: ClipId, field: Field| Control::new(name, layer, field);
    let controls = match which {
        0 => {
            let name = text("Your name", 6.0, TextAlign::Left, true, 0.30);
            let role = text("What you do", 3.6, TextAlign::Left, false, 0.365);
            let white = asset(white, "White matte");
            let panel = add("Panel", bar(white, [12, 10, 18, 220], (3.0, 42.0), (83.0, 16.0), false));
            let line = add(
                "Accent",
                bar(white, [0x8b, 0x5c, 0xf6, 255], (3.0, 0.7), (83.0, 16.0), false),
            );
            let name = add("Name", name);
            let role = add("Role", role);
            add("Layout", null);
            vec![
                control("Name", name, Field::Text),
                control("Role", role, Field::Text),
                control("Accent", line, Field::Fill),
                control("Panel colour", panel, Field::Fill),
                control("Panel", panel, Field::Shown),
                control("Name font", name, Field::Font),
                control("Role font", role, Field::Font),
                control("Across", layout, Field::Param(Prop::PosX)),
                control("Down", layout, Field::Param(Prop::PosY)),
                control("Size", layout, Field::Param(Prop::Scale)),
            ]
        }
        1 => {
            let title = text("Your title", 12.0, TextAlign::Center, true, -0.05);
            let sub = text("A line below it", 4.5, TextAlign::Center, false, 0.10);
            let mut back = Clip::new(asset(AssetSource::Pattern {}, "Pattern"), "", 0, len, None);
            back.pattern = Pattern {
                kind: PatternKind::Radial,
                from: [0x3b, 0x1f, 0x7a, 255],
                to: [6, 4, 12, 255],
                ..Default::default()
            };
            back.params.pattern_size.value = 160.0;
            let white = asset(white, "White matte");
            let back = add("Background", back);
            let line = add(
                "Line",
                bar(white, [0x8b, 0x5c, 0xf6, 255], (40.0, 20.0), (54.5, 0.6), true),
            );
            let title = add("Title", title);
            let sub = add("Subtitle", sub);
            add("Layout", null);
            vec![
                control("Title", title, Field::Text),
                control("Subtitle", sub, Field::Text),
                control("Title font", title, Field::Font),
                control("Title size", title, Field::TextSize),
                control("Title colour", title, Field::TextColour),
                control("Subtitle colour", sub, Field::TextColour),
                control("Line", line, Field::Shown),
                control("Line colour", line, Field::Fill),
                control("Background", back, Field::Shown),
                control("Middle", back, Field::PatternFrom),
                control("Edge", back, Field::PatternTo),
            ]
        }
        _ => {
            let caption = text("Caption", 5.0, TextAlign::Center, false, 0.40);
            let mut picture = Clip::new(asset(AssetSource::Pattern {}, "Pattern"), "", 0, len, None);
            picture.params.scale.value = 70.0;
            picture.params.pos_y.value = y(-0.07);
            picture.params = yarumi_timeline::apply_preset(&picture, Preset::PopIn, half, (w, h));
            picture.params = yarumi_timeline::apply_preset(&picture, Preset::FadeOut, half, (w, h));
            let picture = add("Picture", picture);
            let caption = add("Caption", caption);
            add("Layout", null);
            vec![
                control("Picture", picture, Field::Media),
                control("Caption", caption, Field::Text),
                control("Caption font", caption, Field::Font),
                control("Caption size", caption, Field::TextSize),
                control("Caption side", caption, Field::Align),
                control("Caption colour", caption, Field::TextColour),
                control("Tilt", picture, Field::Param(Prop::Rotation)),
                control("Across", layout, Field::Param(Prop::PosX)),
                control("Down", layout, Field::Param(Prop::PosY)),
                control("Size", layout, Field::Param(Prop::Scale)),
            ]
        }
    };
    s.controls = controls;
    s
}

/// The same for the same template, size and rate, so a project gets each once. Change the first number together
/// with the templates.
fn built_in_id(which: usize, rate: FrameRate, w: u32, h: u32) -> SequenceId {
    let parts = [
        (0x7e41_0001, 32),
        (which as u128, 8),
        (w as u128, 20),
        (h as u128, 20),
        (rate.0.num() as u128, 28),
        (rate.0.den() as u128, 20),
    ];
    let id = parts
        .into_iter()
        .fold(0u128, |id, (v, bits)| id << bits | v & ((1 << bits) - 1));
    SequenceId(uuid::Uuid::from_u128(id))
}

/// `main` with every sequence and asset it needs, as a project of its own.
fn alone(p: &Project, main: SequenceId, name: &str) -> Option<Project> {
    let mut out = Project::new(name);
    out.sequences.clear();
    let mut todo = vec![main];
    while let Some(id) = todo.pop() {
        if out.sequence(id).is_some() {
            continue;
        }
        let s = p.sequence(id)?;
        for c in s.tracks.iter().flat_map(|t| &t.clips) {
            let chosen = c.settings.values().filter_map(|v| match v {
                Setting::Asset(a) => Some(*a),
                _ => None,
            });
            for a in std::iter::once(c.asset).chain(chosen) {
                let Some(a) = p.asset(a).filter(|a| out.asset(a.id).is_none()) else {
                    continue;
                };
                if let AssetSource::Sequence { id } = a.source {
                    todo.push(id);
                }
                out.assets.push(a.clone());
            }
        }
        out.sequences.push(s.clone());
    }
    Some(out)
}

/// Adds what `from` holds to `to`, except sequences it already has; an equal asset is used again.
fn merge(to: &mut Project, from: Project) {
    let mut ids = std::collections::HashMap::new();
    for a in from.assets {
        match to.assets.iter().find(|o| o.id == a.id || o.source == a.source) {
            Some(o) => drop(ids.insert(a.id, o.id)),
            None => to.assets.push(a),
        }
    }
    let new = |id: &mut AssetId| *id = ids.get(id).copied().unwrap_or(*id);
    for mut s in from.sequences {
        if to.sequence(s.id).is_some() {
            continue;
        }
        for c in s.tracks.iter_mut().flat_map(|t| &mut t.clips) {
            new(&mut c.asset);
            for v in c.settings.values_mut() {
                if let Setting::Asset(a) = v {
                    new(a);
                }
            }
        }
        to.sequences.push(s);
    }
}

/// What a layer can offer, given its asset.
fn fields(c: &Clip, source: &AssetSource) -> Vec<Field> {
    let mut out = match source {
        AssetSource::Title {} => vec![
            Field::Text,
            Field::TextColour,
            Field::Font,
            Field::TextSize,
            Field::Align,
        ],
        AssetSource::ColorMatte { .. } | AssetSource::Light {} => vec![Field::Fill],
        AssetSource::Pattern {} => vec![Field::PatternFrom, Field::PatternTo, Field::Media],
        AssetSource::Media { .. } => vec![Field::Media],
        _ => Vec::new(),
    };
    out.push(Field::Shown);
    let pattern = matches!(source, AssetSource::Pattern {});
    let props = pattern.then_some(Prop::PATTERN).into_iter().flatten();
    let particles = matches!(source, AssetSource::Particles {}).then_some(Prop::PARTICLES);
    let props = props.chain(particles.into_iter().flatten());
    let props = props.chain(Prop::VIDEO).chain(Prop::CROP);
    let props = props.chain(c.mask.is_some().then_some(Prop::MASK).into_iter().flatten());
    let props = props.chain(c.layer.space.then_some(Prop::SPACE).into_iter().flatten());
    let camera = matches!(source, AssetSource::Camera {}).then_some(Prop::CAMERA);
    let light = matches!(source, AssetSource::Light {}).then_some(Prop::LIGHT);
    let props = props
        .chain(camera.into_iter().flatten())
        .chain(light.into_iter().flatten());
    let placed_only = matches!(
        source,
        AssetSource::Null {} | AssetSource::Camera {} | AssetSource::Light {}
    );
    out.extend(
        props
            .filter(|p| {
                let look = Prop::VIDEO.contains(p) || Prop::CROP.contains(p);
                !placed_only || !look || Prop::TRANSFORM_3D.contains(p)
            })
            .map(Field::Param),
    );
    for (i, e) in c.effects.iter().enumerate() {
        out.extend(e.params.iter().map(|p| Field::Effect(i, p.id.clone())));
    }
    out
}

/// A field's name, with the effect it belongs to.
fn field_name(c: &Clip, f: &Field) -> String {
    if let Field::Effect(i, id) = f
        && let Some(e) = c.effects.get(*i)
        && let Some(p) = e.params.iter().find(|p| p.id == *id)
    {
        return format!("{}: {}", e.name, p.label);
    }
    f.name()
}

impl App {
    /// Pictures and videos of the bin, which a "Picture" setting can show.
    fn pictures(&self) -> Vec<&Asset> {
        let shows = |a: &&Asset| matches!(&a.source, AssetSource::Media { info, .. } if info.video.is_some());
        self.project.assets.iter().filter(shows).collect()
    }

    /// The selected clip and the template it shows.
    fn templated(&self) -> Option<(&Clip, &Sequence)> {
        let c = self.clip(self.param_rows().first()?.0)?;
        match self.project.asset(c.asset)?.source {
            AssetSource::Sequence { id } => Some((c, self.sequence_by_id(id)?)),
            _ => None,
        }
    }

    fn setting_rows(&self) -> Vec<SettingRow> {
        let Some((clip, comp)) = self.templated() else {
            return Vec::new();
        };
        let row = |control: &Control| {
            let layer = comp.clip(control.layer);
            let own = clip.settings.get(&control.id);
            let mut row = SettingRow {
                name: control.name.as_str().into(),
                changed: own.is_some(),
                ..Default::default()
            };
            let Some(layer) = layer else {
                row.kind = "gone".into();
                return row;
            };
            let value = own.cloned().or_else(|| control.read(layer));
            let value = value.or_else(|| match self.project.asset(layer.asset)?.source {
                AssetSource::ColorMatte { rgba } => Some(Setting::Colour(rgba)),
                _ => None,
            });
            let moving = |p: &Prop| layer.params.get(*p).animated() || layer.params.get(*p).expr.is_some();
            let (kind, text) = match (&control.field, value) {
                (Field::Param(p), _) if own.is_none() && moving(p) => ("number", "animated".into()),
                (Field::Align, Some(Setting::Number(v))) => ("align", format!("{v}")),
                (_, Some(Setting::Text(t))) => ("text", t.replace('\n', "\\n")),
                (_, Some(Setting::Number(v))) => ("number", format!("{}", (v * 1000.0).round() / 1000.0)),
                (_, Some(Setting::On(on))) => ("switch", on.to_string()),
                (_, Some(Setting::Colour(c))) => {
                    row.colour = slint::Color::from_argb_u8(c[3], c[0], c[1], c[2]);
                    ("colour", hex(c))
                }
                (_, Some(Setting::Asset(a))) => {
                    let name = self.project.asset(a).map(|a| a.name.clone());
                    ("picture", name.unwrap_or("missing".into()))
                }
                (_, None) => ("gone", String::new()),
            };
            row.kind = kind.into();
            row.text = text.into();
            row
        };
        comp.controls.iter().map(row).collect()
    }

    /// Sets control `i` of the selected clip from what was typed or chosen.
    fn set_setting(&mut self, i: usize, text: &str) {
        let Some((clip, control, kind)) = self.templated().and_then(|(c, s)| {
            let control = s.controls.get(i)?;
            Some((c.id, control.clone(), s.clip(control.layer)?.clone()))
        }) else {
            return;
        };
        let typed = text.trim();
        let value = match &control.field {
            Field::Text => Ok(Setting::Text(text.replace("\\n", "\n"))),
            Field::Font => Ok(Setting::Text(typed.into())),
            Field::TextColour | Field::Fill | Field::PatternFrom | Field::PatternTo => parse_hex(typed)
                .map(Setting::Colour)
                .ok_or("a colour as #RRGGBB or #RRGGBBAA".to_string()),
            Field::Shown => Ok(Setting::On(typed == "true")),
            Field::Media => match typed
                .parse::<usize>()
                .ok()
                .and_then(|n| Some(self.pictures().get(n)?.id))
            {
                Some(id) => Ok(Setting::Asset(id)),
                None => Err("a picture of the bin".into()),
            },
            Field::TextSize | Field::Align | Field::Param(_) | Field::Effect(..) => {
                let (min, max) = control.range(&kind);
                let number = typed.parse::<f64>().ok().filter(|v| (min..=max).contains(v));
                number
                    .map(Setting::Number)
                    .ok_or(format!("a number from {min} to {max}"))
            }
        };
        match value {
            Ok(v) => drop(self.exec(EditCommand::SetSetting {
                clip,
                control: control.id,
                value: Some(v),
            })),
            // An animated value that was only looked at stays as it is.
            Err(_) if typed == "animated" => {}
            Err(wanted) => self.status(format!("{}: \"{typed}\" is not {wanted}", control.name), true),
        }
        self.refresh();
    }

    fn reset_setting(&mut self, i: usize) {
        if let Some((clip, control)) = self.templated().and_then(|(c, s)| Some((c.id, s.controls.get(i)?.id))) {
            self.exec(EditCommand::SetSetting {
                clip,
                control,
                value: None,
            });
            self.refresh();
        }
    }

    /// The selected layer and what it can offer that is not offered yet.
    fn exposable(&self) -> Option<(&Clip, String, Vec<Field>)> {
        let at = self
            .selected_layer()
            .filter(|(t, _)| self.seq().tracks[*t].kind == TrackKind::Video)?;
        let c = &self.seq().tracks[at.0].clips[at.1];
        let mut list = fields(c, &self.project.asset(c.asset)?.source);
        let taken = |f: &Field| self.seq().controls.iter().any(|o| o.layer == c.id && o.field == *f);
        list.retain(|f| !taken(f));
        Some((c, layer_name(self.seq(), at).to_string(), list))
    }

    fn edit_controls(&mut self, change: impl FnOnce(&mut Vec<Control>)) {
        let mut controls = self.seq().controls.clone();
        change(&mut controls);
        self.exec(EditCommand::SetControls { controls });
        self.refresh();
    }

    pub(super) fn refresh_templates(&self, ui: &MainWindow) {
        let g = ui.global::<TemplateUi>();
        let names = BUILT_IN.iter().map(|n| SharedString::from(*n));
        let own = self.templates.iter().map(|(n, _)| SharedString::from(n.as_str()));
        put(g.get_templates(), names.chain(own).collect(), |m| g.set_templates(m));
        put(g.get_settings(), self.setting_rows(), |m| g.set_settings(m));
        let pictures = self.pictures().iter().map(|a| a.name.as_str().into()).collect();
        put(g.get_pictures(), pictures, |m| g.set_pictures(m));
        let seq = self.seq();
        let Some(comp) = seq.comp else { return };
        let rows = seq.controls.iter().map(|c| {
            let at = seq.find_clip(c.layer);
            ControlRow {
                name: c.name.as_str().into(),
                of: at
                    .map_or("the layer is gone".into(), |at| {
                        let clip = &seq.tracks[at.0].clips[at.1];
                        format!("{} · {}", layer_name(seq, at), field_name(clip, &c.field))
                    })
                    .into(),
            }
        });
        put(g.get_controls(), rows.collect(), |m| g.set_controls(m));
        let (layer, list) = self.exposable().map_or(Default::default(), |(c, name, list)| {
            let names = list.iter().map(|f| field_name(c, f).into()).collect();
            (name, names)
        });
        g.set_layer(layer.as_str().into());
        put(g.get_fields(), list, |m| g.set_fields(m));
        let hold = comp.hold.map_or("none".into(), |h| {
            format!("{}", (h as f64 / seq.rate.to_f64() * 100.0).round() / 100.0)
        });
        g.set_hold(hold.into());
    }

    fn set_hold(&mut self, text: &str) {
        let Some(mut comp) = self.seq().comp else { return };
        let text = text.trim();
        comp.hold = if matches!(text, "" | "none") {
            None
        } else {
            match text.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0) {
                Some(v) => Some((v * self.seq().rate.to_f64()).round() as i64),
                None => return self.status(format!("\"{text}\" is not a time in seconds, or none"), true),
            }
        };
        self.exec(EditCommand::SetComposition { comp });
        self.refresh();
    }

    fn save_template(&mut self, name: &str) {
        let name = name.trim();
        let file = super::shader::slug(name);
        if file.is_empty() {
            return self.status("Type a name for the template", true);
        }
        if self.seq().controls.is_empty() {
            return self.status("Offer at least one setting first, so the template can be changed", true);
        }
        let Some(dir) = folder().map(|d| d.join(&file)) else {
            return self.status("No user config folder on this system", true);
        };
        if dir.exists() {
            return self.status(format!("There is already a template in {}", dir.display()), true);
        }
        let Some(mut p) = alone(&self.project_snapshot(), self.seq().id, &file) else {
            return self.status("A sequence it uses no longer exists", true);
        };
        p.sequences[0].name = name.into();
        let name = name.to_string();
        self.status(format!("Saving the template {name}…"), false);
        std::thread::spawn(move || {
            let result = std::fs::create_dir_all(&dir).map_err(|e| e.to_string()).and_then(|()| {
                p.collect(&dir, super::media::collectable, |_, _| true)
                    .map_err(|e| e.to_string())
            });
            if result.is_err() {
                // Only goes when empty; `collect` removed what it had copied.
                let _ = std::fs::remove_dir(&dir);
            }
            super::post(move |a| {
                match result {
                    Ok(c) if c.missing.is_empty() && c.skipped.is_empty() => {
                        a.status(format!("Saved the template {name}; it is in Motion Graphics"), false);
                    }
                    Ok(c) => a.status(
                        format!(
                            "Saved the template {name}, but {} file(s) it uses were not copied into it",
                            c.missing.len() + c.skipped.len()
                        ),
                        true,
                    ),
                    Err(e) => a.status(format!("Could not save the template {name}: {e}"), true),
                }
                a.templates = load();
                a.refresh();
            });
        });
    }

    /// Places template `i` at the playhead, on a free video track.
    fn insert_template(&mut self, i: usize) {
        let got = if i < BUILT_IN.len() {
            let id = built_in_id(i, self.seq().rate, self.seq().width, self.seq().height);
            if self.project.sequence(id).is_none() {
                let like = self.seq().clone();
                let new = built_in(i, &like, &mut |source, name| self.generated_asset(source, name));
                self.project.sequences.push(new);
            }
            Ok(id)
        } else {
            let file = self.templates.get(i - BUILT_IN.len()).map(|(_, file)| file.clone());
            file.ok_or("the template is gone".to_string())
                .and_then(|file| self.adopt(&file))
        };
        let id = match got {
            Ok(id) => id,
            Err(e) => return self.status(format!("Could not use the template: {e}"), true),
        };
        let at = self.seq().id;
        if self.project_snapshot().nests(id, at) {
            return self.status("A template cannot be placed inside itself", true);
        }
        let Some((name, sound)) = self.sequence_by_id(id).map(|s| {
            let sound = |t: &yarumi_timeline::Track| t.kind == TrackKind::Audio && !t.clips.is_empty();
            (s.name.clone(), s.tracks.iter().any(sound))
        }) else {
            return;
        };
        if let Some(track) = self.place_generated(self.playhead, None, AssetSource::Sequence { id }, &name, |_| {}) {
            // shortcut: picture only; link an audio clip of the same sequence when templates with sound are wanted.
            let note = if sound { ". Its sound was not placed" } else { "" };
            self.status(
                format!("Added {name} on {track} — change its settings in the Inspector{note}"),
                false,
            );
        }
        self.assets_dirty = true;
        self.refresh();
    }

    /// Brings a template file into the project, unless its composition is already here.
    fn adopt(&mut self, file: &Path) -> Result<SequenceId, String> {
        let p = Project::load(file).map_err(|e| e.to_string())?;
        let main = &p.sequences[p.active_sequence];
        let id = main.id;
        if main.rate != self.seq().rate {
            return Err(format!(
                "it runs at {:.2} frames per second, this sequence at {:.2}",
                main.rate.to_f64(),
                self.seq().rate.to_f64()
            ));
        }
        merge(&mut self.project, p);
        Ok(id)
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<TemplateUi>();
    let at = |i: i32| usize::try_from(i).unwrap_or(usize::MAX);
    let a = app.clone();
    g.on_insert(move |i| a.borrow_mut().insert_template(at(i)));
    let a = app.clone();
    g.on_open_folder(move || {
        let mut a = a.borrow_mut();
        // The user may have added or removed some there.
        a.templates = load();
        a.refresh();
        let opened = folder()
            .ok_or("no user config folder on this system".to_string())
            .and_then(|d| {
                std::fs::create_dir_all(&d)
                    .and_then(|()| super::effects::open_external(d.as_os_str()))
                    .map_err(|e| e.to_string())
            });
        if let Err(e) = opened {
            a.status(format!("Could not open the template folder: {e}"), true);
        }
    });
    let a = app.clone();
    g.on_set(move |i, t| a.borrow_mut().set_setting(at(i), &t));
    let a = app.clone();
    g.on_reset(move |i| a.borrow_mut().reset_setting(at(i)));
    let a = app.clone();
    g.on_expose(move |i| {
        let mut a = a.borrow_mut();
        let new = a.exposable().and_then(|(c, layer, list)| {
            let f = list.get(at(i))?;
            Some(Control::new(
                format!("{layer} {}", f.name().to_lowercase()),
                c.id,
                f.clone(),
            ))
        });
        if let Some(new) = new {
            a.edit_controls(|c| c.push(new));
        }
    });
    let a = app.clone();
    g.on_rename(move |i, name| {
        if !name.trim().is_empty() {
            a.borrow_mut().edit_controls(|c| {
                if let Some(c) = c.get_mut(at(i)) {
                    c.name = name.trim().into();
                }
            });
        }
    });
    let a = app.clone();
    g.on_remove(move |i| {
        a.borrow_mut().edit_controls(|c| {
            if at(i) < c.len() {
                c.remove(at(i));
            }
        });
    });
    let a = app.clone();
    g.on_raise(move |i| {
        a.borrow_mut().edit_controls(|c| {
            if (1..c.len()).contains(&at(i)) {
                c.swap(at(i), at(i) - 1);
            }
        });
    });
    let a = app.clone();
    g.on_set_hold(move |t| a.borrow_mut().set_hold(&t));
    let a = app.clone();
    g.on_save(move |n| a.borrow_mut().save_template(&n));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_with(which: usize) -> (Project, SequenceId) {
        let mut p = Project::new("P");
        let like = p.sequences[0].clone();
        let assets = &mut p.assets;
        let s = built_in(which, &like, &mut |source, name| {
            if let Some(a) = assets.iter().find(|a| a.source == source) {
                return a.id;
            }
            assets.push(Asset {
                id: AssetId::new(),
                name: name.into(),
                source,
            });
            assets[assets.len() - 1].id
        });
        let id = s.id;
        p.sequences.push(s);
        (p, id)
    }

    /// Mean brightness of the template at a frame, drawn by the CPU.
    fn light(p: &Project, id: SequenceId, frame: i64) -> f64 {
        let layers = yarumi_compositor::plan(p, p.sequence(id).unwrap(), frame);
        let (px, _) = yarumi_compositor::render(&layers, &mut yarumi_compositor::DecoderPool::new(1), 192, 108);
        px.as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[..3].iter().map(|v| *v as f64).sum::<f64>())
            .sum::<f64>()
            / (px.len() / 4) as f64
    }

    #[test]
    fn built_in_templates_draw_and_every_control_works() {
        for which in 0..BUILT_IN.len() {
            let (p, id) = project_with(which);
            let s = p.sequence(id).unwrap();
            let (middle, last) = (s.duration() / 2, s.duration() - 1);
            assert!(
                light(&p, id, middle) > light(&p, id, last) + 1.0,
                "{} shows nothing",
                s.name
            );
            for c in &s.controls {
                let layer = s.clip(c.layer).expect("its layer exists");
                let source = &p.asset(layer.asset).unwrap().source;
                assert!(fields(layer, source).contains(&c.field), "{}: {}", s.name, c.name);
                assert!(c.read(layer).is_some(), "{}: {}", s.name, c.name);
            }
        }
        let ids: std::collections::HashSet<_> = (0..3)
            .flat_map(|w| [30, 25].map(|fps| built_in_id(w, FrameRate::fps(fps), 1920, 1080)))
            .collect();
        assert_eq!(ids.len(), 6);
    }

    #[test]
    fn a_template_moves_to_another_project_once() {
        let (mut p, id) = project_with(1);
        p.assets.push(Asset {
            id: AssetId::new(),
            name: "not used".into(),
            source: AssetSource::Adjustment {},
        });
        let t = alone(&p, id, "t").unwrap();
        assert_eq!((t.sequences.len(), t.assets.len()), (1, 4));
        let (mut other, _) = project_with(0);
        let (assets, sequences) = (other.assets.len(), other.sequences.len());
        merge(&mut other, t.clone());
        merge(&mut other, t);
        // Only the pattern is new there: titles, solids and nulls are shared.
        assert_eq!((other.assets.len(), other.sequences.len()), (assets + 1, sequences + 1));
        let s = other.sequence(id).unwrap();
        assert!(
            s.tracks
                .iter()
                .flat_map(|t| &t.clips)
                .all(|c| other.asset(c.asset).is_some())
        );
        assert!(light(&other, id, s.duration() / 2) > 1.0);
    }
}
