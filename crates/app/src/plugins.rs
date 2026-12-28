//! Filter plugins: JSON manifests that wrap an FFmpeg filter chain as a clip effect with numeric
//! parameters, and shader effects: WGSL files checked by `yarumi_compositor::shader`. A few of each ship built
//! in; more are read from the `plugins` folder in the user config folder.
//! Manifests are data only: the chain is checked against the filter allowlist in `yarumi_media`.

use serde::Deserialize;
use std::path::PathBuf;
use yarumi_timeline::{PluginEffect, PluginParam};

#[derive(Debug, Clone, Deserialize)]
struct Manifest {
    #[serde(default = "first")]
    version: u32,
    name: String,
    #[serde(default)]
    description: String,
    filter: String,
    #[serde(default)]
    params: Vec<ParamSpec>,
}

fn first() -> u32 {
    1
}

#[derive(Debug, Clone, Deserialize)]
struct ParamSpec {
    id: String,
    label: String,
    min: f64,
    max: f64,
    default: f64,
    #[serde(default)]
    integer: bool,
}

#[derive(Debug, Clone)]
pub struct Plugin {
    pub id: String,
    pub name: String,
    pub description: String,
    pub builtin: bool,
    effect: PluginEffect,
}

impl Plugin {
    /// The effect with default values, as it goes onto a clip.
    pub fn effect(&self) -> PluginEffect {
        self.effect.clone()
    }
}

const BUILT_IN: [(&str, &str); 4] = [
    ("film-grain", include_str!("../../../assets/plugins/film-grain.json")),
    ("vignette", include_str!("../../../assets/plugins/vignette.json")),
    ("pixelate", include_str!("../../../assets/plugins/pixelate.json")),
    (
        "chromatic-shift",
        include_str!("../../../assets/plugins/chromatic-shift.json"),
    ),
];

const SHADERS: [(&str, &str); 21] = [
    ("glow", include_str!("../../../assets/shaders/glow.wgsl")),
    ("light-rays", include_str!("../../../assets/shaders/light-rays.wgsl")),
    (
        "turbulent-displace",
        include_str!("../../../assets/shaders/turbulent-displace.wgsl"),
    ),
    ("ripple", include_str!("../../../assets/shaders/ripple.wgsl")),
    ("swirl", include_str!("../../../assets/shaders/swirl.wgsl")),
    ("lens", include_str!("../../../assets/shaders/lens.wgsl")),
    (
        "kaleidoscope",
        include_str!("../../../assets/shaders/kaleidoscope.wgsl"),
    ),
    ("halftone", include_str!("../../../assets/shaders/halftone.wgsl")),
    ("posterize", include_str!("../../../assets/shaders/posterize.wgsl")),
    ("crt", include_str!("../../../assets/shaders/crt.wgsl")),
    ("glitch", include_str!("../../../assets/shaders/glitch.wgsl")),
    ("plasma", include_str!("../../../assets/shaders/plasma.wgsl")),
    (
        "directional-blur",
        include_str!("../../../assets/shaders/directional-blur.wgsl"),
    ),
    ("zoom-blur", include_str!("../../../assets/shaders/zoom-blur.wgsl")),
    ("lens-blur", include_str!("../../../assets/shaders/lens-blur.wgsl")),
    ("wave", include_str!("../../../assets/shaders/wave.wgsl")),
    ("vhs", include_str!("../../../assets/shaders/vhs.wgsl")),
    ("old-film", include_str!("../../../assets/shaders/old-film.wgsl")),
    ("lens-flare", include_str!("../../../assets/shaders/lens-flare.wgsl")),
    ("heat", include_str!("../../../assets/shaders/heat.wgsl")),
    ("pixel-sort", include_str!("../../../assets/shaders/pixel-sort.wgsl")),
];

/// The user's plugin folder (may not exist yet).
pub fn folder() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "Yarumi", "Yarumi").map(|d| d.config_dir().join("plugins"))
}

/// Parses and checks one manifest.
fn parse(id: &str, text: &str, builtin: bool) -> Result<Plugin, String> {
    let m: Manifest = serde_json::from_str(text).map_err(|e| format!("not a plugin manifest: {e}"))?;
    yarumi_compositor::shader::check_version(m.version)?;
    if m.name.trim().is_empty() {
        return Err("the name is empty".into());
    }
    let mut chain = m.filter.clone();
    for p in &m.params {
        if p.id.is_empty() || !p.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("parameter id '{}' must be letters, digits or _", p.id));
        }
        if !(p.min.is_finite() && p.max.is_finite() && p.min <= p.max && (p.min..=p.max).contains(&p.default)) {
            return Err(format!("parameter '{}': needs min ≤ default ≤ max", p.id));
        }
        let key = format!("{{{}}}", p.id);
        if !m.filter.contains(&key) {
            return Err(format!("parameter '{}' is not used in the filter", p.id));
        }
        chain = chain.replace(&key, "1");
    }
    if chain.contains(['{', '}']) {
        return Err("the filter has a {placeholder} without a parameter".into());
    }
    yarumi_media::validate_chain(&chain)?;
    Ok(Plugin {
        id: id.into(),
        name: m.name.clone(),
        description: m.description,
        builtin,
        effect: PluginEffect {
            off: false,
            id: id.into(),
            name: m.name,
            filter: m.filter,
            shader: String::new(),
            params: m
                .params
                .into_iter()
                .map(|p| PluginParam {
                    id: p.id,
                    label: p.label,
                    min: p.min,
                    max: p.max,
                    value: yarumi_timeline::Param::constant(p.default),
                    integer: p.integer,
                })
                .collect(),
        },
    })
}

fn parse_shader(id: &str, code: &str, builtin: bool) -> Result<Plugin, String> {
    let (effect, description) = yarumi_compositor::shader::parse(id, code)?;
    Ok(Plugin {
        id: id.into(),
        name: effect.name.clone(),
        description,
        builtin,
        effect,
    })
}

/// Built-in plugins, then the user folder's `*.json` and `*.wgsl` (a user plugin replaces a built-in of the same
/// id). Returns the plugins and one message per manifest that was refused.
pub fn load() -> (Vec<Plugin>, Vec<String>) {
    let mut plugins: Vec<Plugin> = BUILT_IN
        .iter()
        .map(|(id, text)| parse(id, text, true))
        .chain(SHADERS.iter().map(|(id, code)| parse_shader(id, code, true)))
        .map(|p| p.expect("built-in plugins are valid"))
        .collect();
    let is = |p: &std::path::Path, kind| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(kind));
    let mut errors = Vec::new();
    let mut files: Vec<PathBuf> = folder()
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| is(p, "json") || is(p, "wgsl"))
        .collect();
    files.sort();
    for path in files {
        let id = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| {
            if is(&path, "wgsl") {
                parse_shader(&id, &t, false)
            } else {
                parse(&id, &t, false)
            }
        }) {
            Ok(p) => {
                plugins.retain(|q| q.id != p.id);
                plugins.push(p);
            }
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }
    (plugins, errors)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_ins_are_valid_and_bad_manifests_are_refused() {
        for (id, text) in BUILT_IN {
            let p = parse(id, text, true).unwrap();
            yarumi_media::validate_chain(&p.effect().chain(0)).unwrap();
        }
        let ok =
            r#"{"name":"Mono","filter":"hue=s={sat}","params":[{"id":"sat","label":"S","min":0,"max":2,"default":0}]}"#;
        assert_eq!(parse("mono", ok, false).unwrap().effect().chain(0), "hue=s=0");
        for (bad, why) in [
            (r#"{"version":2,"name":"x","filter":"hue"}"#, "plugin version 2"),
            (r#"{"name":"x","filter":"movie=a.mp4"}"#, "not allowed"),
            (r#"{"name":"x","filter":"hue=s={sat}"}"#, "placeholder"),
            (
                r#"{"name":"x","filter":"hue","params":[{"id":"s","label":"S","min":0,"max":1,"default":0.5}]}"#,
                "not used",
            ),
            (
                r#"{"name":"x","filter":"hue=s={s}","params":[{"id":"s","label":"S","min":0,"max":1,"default":3}]}"#,
                "min ≤ default",
            ),
            (r#"{"name":"","filter":"hue"}"#, "name"),
            ("not json", "manifest"),
        ] {
            let e = parse("x", bad, false).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
    }
}
