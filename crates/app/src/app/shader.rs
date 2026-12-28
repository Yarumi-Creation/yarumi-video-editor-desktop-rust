//! The code editor for shader effects in the VFX Studio: a draft that is checked and shown in the viewer while
//! it is typed, and put on the layer with Apply.

use super::App;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::rc::Rc;
use yarumi_core::ClipId;
use yarumi_timeline::{EditCommand, PluginEffect};
use yarumi_ui::{CodeToken, MainWindow, ShaderUi};

const STARTER: &str = "\
// @name My shader
// @about Say here what it does
// @param strength 0 1 0.5 Strength

// uv runs from 0 to 1 across and down. colour is the picture there.
// pick(uv) reads the picture elsewhere, time is in seconds,
// size is the picture's size in pixels, p holds the parameters.
fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let wave = 0.5 + 0.5 * sin(uv.x * 12.0 + time * 3.0);
    return vec4f(colour.rgb * (1.0 - wave * p.strength), colour.a);
}
";

const KEYWORDS: &[&str] = &[
    "alias",
    "bool",
    "break",
    "case",
    "const",
    "continue",
    "continuing",
    "default",
    "else",
    "f32",
    "false",
    "fn",
    "for",
    "i32",
    "if",
    "let",
    "loop",
    "mat2x2f",
    "mat3x3f",
    "mat4x4f",
    "private",
    "return",
    "struct",
    "switch",
    "true",
    "u32",
    "var",
    "vec2f",
    "vec2i",
    "vec2u",
    "vec3f",
    "vec3i",
    "vec3u",
    "vec4f",
    "vec4i",
    "vec4u",
    "while",
];

/// The code being edited and the effect it belongs to.
#[derive(Default)]
pub(super) struct Draft {
    /// The effect the user picked on a clip; otherwise the clip's first shader is shown.
    picked: Option<(ClipId, usize)>,
    of: Option<(ClipId, usize)>,
    /// The effect's code when the draft was last equal to it.
    base: String,
    text: String,
    /// What is wrong with `text`.
    error: Option<String>,
}

impl Draft {
    fn set(&mut self, text: String) {
        self.error = yarumi_compositor::shader::parse("draft", &text).err();
        self.text = text;
    }
}

/// `new` with the values `old` has for parameters of the same name.
fn keep_values(mut new: PluginEffect, old: &PluginEffect) -> PluginEffect {
    new.off = old.off;
    for p in &mut new.params {
        if let Some(q) = old.params.iter().find(|q| q.id == p.id) {
            // Values outside the new limits are held to them when drawn.
            p.value = q.value.clone();
        }
    }
    new
}

/// A file name for an effect's name.
pub(super) fn slug(name: &str) -> String {
    let dashed: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let parts: Vec<&str> = dashed.split('-').filter(|p| !p.is_empty()).collect();
    parts.join("-").chars().take(60).collect()
}

impl App {
    fn shader_target(&self) -> Option<(ClipId, usize)> {
        let id = self.plugin_target()?;
        let effects = &self.clip(id)?.effects;
        let is_shader = |i: usize| effects.get(i).is_some_and(|e| !e.shader.is_empty());
        let picked = self.shader.picked.filter(|(c, i)| *c == id && is_shader(*i));
        picked.or_else(|| Some((id, (0..effects.len()).find(|i| is_shader(*i))?)))
    }

    pub(super) fn pick_shader(&mut self, i: usize) {
        self.shader.picked = self.plugin_target().map(|id| (id, i));
    }

    /// The draft as an effect with the layer's values.
    fn drafted(&self) -> Result<PluginEffect, String> {
        let (id, i) = self.shader.of.ok_or("no shader is open")?;
        let old = self
            .clip(id)
            .and_then(|c| c.effects.get(i))
            .ok_or("the effect is gone")?;
        let (new, _) = yarumi_compositor::shader::parse(&old.id, &self.shader.text)?;
        Ok(keep_values(new, old))
    }

    /// Shows the layer's shader, keeping what the user is typing unless the effect itself changed.
    pub(super) fn sync_shader(&mut self) {
        let of = self.shader_target();
        let applied = of.and_then(|(id, i)| Some(self.clip(id)?.effects.get(i)?.shader.clone()));
        let applied = applied.unwrap_or_default();
        if self.shader.of != of || self.shader.base != applied {
            self.shader.of = of;
            self.shader.base.clone_from(&applied);
            self.shader.set(applied);
        }
    }

    pub(super) fn refresh_shader(&self, ui: &MainWindow) {
        let g = ui.global::<ShaderUi>();
        g.set_index(self.shader.of.map_or(-1, |(_, i)| i as i32));
        if self.shader.of.is_none() {
            return;
        }
        let text = &self.shader.text;
        if g.get_code() != text.as_str() {
            g.set_code(text.as_str().into());
        }
        let tokens: Vec<CodeToken> = crate::manim::highlight_as(text, "//", KEYWORDS)
            .into_iter()
            .map(super::manim_studio::code_token)
            .collect();
        g.set_tokens(ModelRc::from(Rc::new(VecModel::from(tokens))));
        g.set_line_count(text.split('\n').count() as i32);
        let changed = *text != self.shader.base;
        g.set_changed(changed);
        g.set_failed(self.shader.error.is_some());
        g.set_message(match &self.shader.error {
            Some(e) => e.as_str().into(),
            None if changed => "Shown in the viewer; press Apply to keep it".into(),
            None => "Applied".into(),
        });
    }

    fn edit_shader(&mut self, text: &str) {
        self.shader.set(text.replace("\r\n", "\n"));
        if let (Ok(effect), Some((id, i))) = (self.drafted(), self.shader.of) {
            let mut seq = self.seq().clone();
            if let Some((t, c)) = seq.find_clip(id)
                && let Some(e) = seq.tracks[t].clips[c].effects.get_mut(i)
            {
                *e = effect;
                let layers = self.preview_layers(&seq);
                let (w, h) = self.preview_size(&seq);
                self.preview.request(layers, w, h);
            }
        }
        if let Some(ui) = self.ui.upgrade() {
            self.refresh_shader(&ui);
        }
    }

    fn shader_action(&mut self, what: &str) {
        match what {
            "new" => {
                let (effect, _) = yarumi_compositor::shader::parse("custom", STARTER).expect("the starter is valid");
                self.add_effect(effect);
            }
            "apply" => match (self.drafted(), self.shader.of) {
                (Ok(effect), Some((clip, i))) => {
                    let mut effects = self.clip(clip).map_or(Vec::new(), |c| c.effects.clone());
                    effects[i] = effect;
                    self.exec(EditCommand::SetEffects { clip, effects });
                }
                (Err(e), _) => self.status(e, true),
                _ => {}
            },
            "revert" => {
                self.shader.set(self.shader.base.clone());
                self.preview.invalidate();
            }
            "save" => match self.save_shader() {
                Ok(name) => self.status(format!("Saved the effect \"{name}\" in your plugins folder"), false),
                Err(e) => self.status(e, true),
            },
            _ => {}
        }
        self.refresh();
    }

    fn save_shader(&mut self) -> Result<String, String> {
        let effect = self.drafted()?;
        let file = slug(&effect.name);
        if file.is_empty() {
            return Err("the @name needs a letter or digit".into());
        }
        let dir = crate::plugins::folder().ok_or("No user config folder on this system")?;
        let path = dir.join(format!("{file}.wgsl"));
        // Saving again replaces the user's own file of that name, but not some other effect's.
        if let Ok(old) = std::fs::read_to_string(&path)
            && !yarumi_compositor::shader::parse(&file, &old).is_ok_and(|(e, _)| e.name == effect.name)
        {
            return Err(format!("{} already exists and holds something else", path.display()));
        }
        std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(&path, &self.shader.text))
            .map_err(|e| format!("Could not save {}: {e}", path.display()))?;
        self.plugins = crate::plugins::load();
        Ok(effect.name)
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<ShaderUi>();
    let a = app.clone();
    g.on_edited(move |t| a.borrow_mut().edit_shader(&t));
    let a = app.clone();
    g.on_action(move |what| a.borrow_mut().shader_action(&what));
    let a = app.clone();
    g.on_open(move |i| {
        let mut a = a.borrow_mut();
        a.pick_shader(i.max(0) as usize);
        a.refresh();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_starter_is_valid_and_edits_keep_the_values() {
        let (mut old, _) = yarumi_compositor::shader::parse("custom", STARTER).unwrap();
        old.params[0].value.value = 0.9;
        let code = STARTER.replace("strength 0 1 0.5", "strength 0 0.8 0.5");
        let (new, _) = yarumi_compositor::shader::parse("custom", &code).unwrap();
        assert_eq!(keep_values(new, &old).params[0].at(0), 0.8);
        assert_eq!(slug("Söft / glow 2!"), "söft-glow-2");
        assert_eq!(slug("../.."), "");
    }
}
