//! Templates: a composition lists settings of its layers (`Sequence::controls`) that each clip using it can set
//! for itself (`Clip::settings`), so one composition serves many titles.

use crate::anim::{Param, Prop};
use crate::model::{Clip, Sequence, TextAlign, TextStyle};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;
use yarumi_core::{AssetId, ClipId};

/// What a control changes on its layer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Field {
    Text,
    TextColour,
    Font,
    TextSize,
    /// 0 left, 1 centre, 2 right.
    Align,
    /// Whether the layer is used at all.
    Shown,
    /// Colour of a solid or shape.
    Fill,
    PatternFrom,
    PatternTo,
    /// The picture or video shown.
    Media,
    Param(Prop),
    /// A parameter of the layer's effect of this number.
    Effect(usize, String),
}

impl Field {
    pub fn name(&self) -> String {
        match self {
            Self::Text => "Text".into(),
            Self::TextColour => "Text colour".into(),
            Self::Font => "Font".into(),
            Self::TextSize => "Text size".into(),
            Self::Align => "Alignment".into(),
            Self::Shown => "Shown".into(),
            Self::Fill => "Colour".into(),
            Self::PatternFrom => "First colour".into(),
            Self::PatternTo => "Second colour".into(),
            Self::Media => "Picture".into(),
            Self::Param(p) => p.label().into(),
            Self::Effect(_, id) => id.clone(),
        }
    }
}

/// One setting of one layer, offered under a name of its own. Ignored while the layer does not exist.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Control {
    pub id: u32,
    pub name: String,
    pub layer: ClipId,
    pub field: Field,
}

/// The value a clip gives to a control.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Setting {
    Text(String),
    Colour([u8; 4]),
    Number(f64),
    On(bool),
    Asset(AssetId),
}

impl Control {
    pub const MAX: usize = 64;

    pub fn new(name: impl Into<String>, layer: ClipId, field: Field) -> Self {
        Self {
            // Random, so a clip's setting never lands on a control made after its own was removed.
            id: ClipId::new().0.as_u128() as u32,
            name: name.into(),
            layer,
            field,
        }
    }

    /// The layer's own value; a solid without a colour of its own has the one of its asset, so `None`.
    pub fn read(&self, c: &Clip) -> Option<Setting> {
        Some(match &self.field {
            Field::Text => Setting::Text(c.text.clone()),
            Field::TextColour => Setting::Colour(c.style.color),
            Field::Font => Setting::Text(c.style.font.clone()),
            Field::TextSize => Setting::Number(c.style.size),
            Field::Align => Setting::Number(match c.style.align {
                TextAlign::Left => 0.0,
                TextAlign::Center => 1.0,
                TextAlign::Right => 2.0,
            }),
            Field::Shown => Setting::On(c.enabled),
            Field::Fill => Setting::Colour(c.fill?),
            Field::PatternFrom => Setting::Colour(c.pattern.from),
            Field::PatternTo => Setting::Colour(c.pattern.to),
            Field::Media => Setting::Asset(c.asset),
            // Of several masks the first.
            Field::Param(p) if Prop::MASK.contains(p) => Setting::Number(c.with_mask(0).param(*p, c.start)),
            Field::Param(p) => Setting::Number(c.params.get(*p).at(c.source_in)),
            Field::Effect(i, id) => {
                let p = c.effects.get(*i)?.params.iter().find(|p| p.id == *id)?;
                Setting::Number(p.at(c.source_in))
            }
        })
    }

    /// Lowest and highest number it takes.
    pub fn range(&self, c: &Clip) -> (f64, f64) {
        match &self.field {
            Field::TextSize => TextStyle::SIZE_RANGE,
            Field::Align => (0.0, 2.0),
            Field::Param(p) => p.range(),
            Field::Effect(i, id) => {
                let p = c.effects.get(*i).and_then(|e| e.params.iter().find(|p| p.id == *id));
                p.map_or((0.0, 0.0), |p| (p.min, p.max))
            }
            _ => (f64::MIN, f64::MAX),
        }
    }

    /// Puts `value` on the layer; one of the wrong type changes nothing. A number replaces the parameter's
    /// keyframes and formula.
    fn write(&self, c: &mut Clip, value: &Setting) {
        let number = |c: &Clip, v: f64| {
            let (min, max) = self.range(c);
            if v.is_finite() && min <= max {
                v.clamp(min, max)
            } else {
                min
            }
        };
        match (&self.field, value) {
            (Field::Text, Setting::Text(t)) => c.text.clone_from(t),
            (Field::Font, Setting::Text(t)) => c.style.font.clone_from(t),
            (Field::TextColour, Setting::Colour(v)) => c.style.color = *v,
            (Field::Fill, Setting::Colour(v)) => c.fill = Some(*v),
            (Field::PatternFrom, Setting::Colour(v)) => c.pattern.from = *v,
            (Field::PatternTo, Setting::Colour(v)) => c.pattern.to = *v,
            (Field::Shown, Setting::On(v)) => c.enabled = *v,
            (Field::Media, Setting::Asset(v)) => c.asset = *v,
            (Field::TextSize, Setting::Number(v)) => c.style.size = number(c, *v),
            (Field::Align, Setting::Number(v)) => {
                c.style.align = match number(c, *v).round() as i64 {
                    0 => TextAlign::Left,
                    1 => TextAlign::Center,
                    _ => TextAlign::Right,
                }
            }
            (Field::Param(p), Setting::Number(v)) if Prop::MASK.contains(p) => {
                let (v, edited) = (number(c, *v), c.mask_index());
                c.edit_mask(0);
                c.edit_param(*p, |q| *q = Param::constant(v));
                c.edit_mask(edited);
            }
            (Field::Param(p), Setting::Number(v)) => *c.params.get_mut(*p) = Param::constant(number(c, *v)),
            (Field::Effect(i, id), Setting::Number(v)) => {
                let v = number(c, *v);
                if let Some(p) = c
                    .effects
                    .get_mut(*i)
                    .and_then(|e| e.params.iter_mut().find(|p| p.id == *id))
                {
                    p.value = Param::constant(v);
                }
            }
            _ => {}
        }
    }
}

impl Sequence {
    /// The sequence as a clip with these settings shows it.
    pub fn with_settings(&self, settings: &BTreeMap<u32, Setting>) -> Cow<'_, Sequence> {
        if settings.is_empty() || self.controls.is_empty() {
            return Cow::Borrowed(self);
        }
        let mut s = self.clone();
        for control in &self.controls {
            if let (Some(v), Some((t, c))) = (settings.get(&control.id), s.find_clip(control.layer)) {
                control.write(&mut s.tracks[t].clips[c], v);
            }
        }
        Cow::Owned(s)
    }

    /// What of this composition a clip shows at its frame `at`, when it uses `length` frames of it. With a hold
    /// frame, a longer clip waits there and a shorter one skips from there, so the end is always the clip's end.
    pub fn held_frame(&self, at: i64, length: i64) -> i64 {
        match self.comp {
            Some(c) => match c.hold {
                Some(h) if at >= h => (at + c.duration - length).max(h),
                _ => at,
            },
            None => at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{EditCommand, Editor};
    use crate::model::TrackKind;
    use yarumi_core::FrameRate;

    fn template() -> Sequence {
        let mut s = Sequence::composition("T", FrameRate::fps(30), 64, 36, 100);
        let t = s.push_track(TrackKind::Video);
        let t = s.track_index(t).unwrap();
        s.tracks[t].clips.push(Clip::new(AssetId::new(), "c", 0, 100, None));
        s
    }

    #[test]
    fn a_long_clip_waits_and_a_short_one_skips() {
        let mut s = template();
        assert_eq!(s.held_frame(70, 200), 70);
        s.comp.as_mut().unwrap().hold = Some(50);
        let at = |f, len| s.held_frame(f, len);
        assert_eq!(
            [at(0, 200), at(49, 200), at(100, 200), at(150, 200), at(199, 200)],
            [0, 49, 50, 50, 99]
        );
        assert_eq!([at(0, 60), at(49, 60), at(50, 60), at(59, 60)], [0, 49, 90, 99]);
        assert_eq!([at(50, 100), at(99, 100)], [50, 99]);
    }

    #[test]
    fn mask_settings_move_the_first_mask() {
        let mut s = template();
        let mask = |x| crate::Mask {
            x,
            ..crate::Mask::new(crate::MaskShape::Ellipse)
        };
        let c = &mut s.tracks[0].clips[0];
        c.add_mask(mask(10.0), crate::MaskOp::Add);
        c.add_mask(mask(20.0), crate::MaskOp::Add);
        let control = Control::new("X", c.id, Field::Param(Prop::MaskX));
        assert_eq!(control.read(c), Some(Setting::Number(10.0)));
        control.write(c, &Setting::Number(33.0));
        let c = c.clone();
        let x: Vec<f32> = s.masks_at(&c, c.start).iter().map(|(_, m)| m.x).collect();
        assert_eq!((x, c.mask_index()), (vec![33.0, 20.0], 1));
    }

    #[test]
    fn settings_change_only_their_clip_and_must_fit() {
        let mut ed = Editor::new(template());
        let layer = ed.sequence().tracks[0].clips[0].id;
        let fields = [
            Field::Text,
            Field::Param(Prop::Opacity),
            Field::Fill,
            Field::Effect(3, "x".into()),
        ];
        let controls: Vec<_> = fields.map(|f| Control::new(f.name(), layer, f)).to_vec();
        let mut twice = controls.clone();
        twice[1].id = twice[0].id;
        assert!(ed.execute(EditCommand::SetControls { controls: twice }).is_err());
        ed.execute(EditCommand::SetControls {
            controls: controls.clone(),
        })
        .unwrap();
        let s = ed.sequence();
        let settings = BTreeMap::from([
            (controls[0].id, Setting::Text("Hello".into())),
            (controls[1].id, Setting::Number(900.0)),
            // The wrong type, and an effect that is not there.
            (controls[2].id, Setting::On(true)),
            (controls[3].id, Setting::Number(1.0)),
        ]);
        let shown = s.with_settings(&settings);
        let c = &shown.tracks[0].clips[0];
        assert_eq!(
            (c.text.as_str(), c.params.opacity.value, c.fill),
            ("Hello", 100.0, None)
        );
        assert_eq!(s.tracks[0].clips[0].text, "");
        // They survive a file, whose object keys are strings.
        let mut c = c.clone();
        c.settings = settings;
        let json = serde_json::to_value(&c).unwrap();
        assert_eq!(serde_json::from_value::<Clip>(json).unwrap(), c);
    }
}
