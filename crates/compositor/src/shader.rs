//! Custom shader effects: one WGSL function `effect(uv, colour)` with parameters declared in comments.
//!
//! The code may come from a project someone else made, so it is checked before a GPU sees it: it cannot declare
//! bindings or entry points, its variables are small, and its loops stop after a number of steps that depends on
//! how much work the code does, which keeps one frame from blocking the graphics driver.

use std::fmt::Write;
use wgpu::naga;
use yarumi_timeline::{PluginEffect, PluginParam};

/// Longest accepted code, in bytes.
pub const MAX_CODE: usize = 20_000;
pub const MAX_PARAMS: usize = 16;
/// Loop steps one pixel may take in total, for code that does little in each.
const MAX_STEPS: usize = 2_000;
/// Operations one pixel may take, about.
const MAX_WORK: usize = 2_000_000;
/// Bytes of variables a pixel may use.
const MAX_MEMORY: u32 = 16 * 1024;

/// Version of what Yarumi offers plugins (docs/PLUGIN_DEVELOPMENT.md). It goes up when plugins could need something
/// older versions do not have; what version 1 promises stays.
pub const PLUGIN_VERSION: u32 = 1;

/// Refuses a plugin written for a newer Yarumi.
pub fn check_version(version: u32) -> Result<(), String> {
    match version {
        1..=PLUGIN_VERSION => Ok(()),
        0 => Err("plugin versions start at 1".into()),
        v => Err(format!(
            "it is written for plugin version {v}; this Yarumi knows up to {PLUGIN_VERSION}"
        )),
    }
}

/// A shader effect of one layer at one moment.
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderPass {
    pub name: String,
    pub code: String,
    pub params: Vec<(String, f32)>,
    /// Seconds since the clip's first frame.
    pub time: f32,
}

impl ShaderPass {
    pub(crate) fn uniforms(&self, w: u32, h: u32) -> [f32; 24] {
        let mut u = [0.0; 24];
        u[..3].copy_from_slice(&[w as f32, h as f32, self.time]);
        for (slot, (_, v)) in u[4..].iter_mut().zip(&self.params).take(MAX_PARAMS) {
            *slot = *v;
        }
        u
    }
}

/// Reads and checks a shader effect: its name, description and parameters come from comments such as
/// `// @name Swirl`, `// @about What it does` and `// @param amount 0 10 3 Amount` (id, least, most, default,
/// label; `@whole` for whole numbers).
pub fn parse(id: &str, code: &str) -> Result<(PluginEffect, String), String> {
    let (mut name, mut about, mut params) = (String::new(), String::new(), Vec::<PluginParam>::new());
    for (i, line) in code.lines().enumerate() {
        let Some(note) = line.trim().strip_prefix("//").map(str::trim) else {
            continue;
        };
        let (tag, rest) = note.split_once(char::is_whitespace).unwrap_or((note, ""));
        let rest = rest.trim();
        match tag {
            "@name" => name = rest.into(),
            "@about" => about = rest.into(),
            "@version" => rest
                .parse()
                .map_err(|_| format!("\"{rest}\" is not a version"))
                .and_then(check_version)
                .map_err(|e| format!("line {}: {e}", i + 1))?,
            "@param" | "@whole" => {
                let p = param(rest, tag == "@whole").map_err(|e| format!("line {}: {e}", i + 1))?;
                if params.iter().any(|q| q.id == p.id) {
                    return Err(format!("line {}: there are two parameters named {}", i + 1, p.id));
                }
                params.push(p);
            }
            _ => {}
        }
    }
    if name.is_empty() {
        return Err("a line such as \"// @name My effect\" is missing".into());
    }
    if params.len() > MAX_PARAMS {
        return Err(format!("at most {MAX_PARAMS} parameters are possible"));
    }
    let ids: Vec<&str> = params.iter().map(|p| p.id.as_str()).collect();
    checked(code, &ids)?;
    let effect = PluginEffect {
        off: false,
        id: id.into(),
        name,
        filter: String::new(),
        shader: code.into(),
        params,
    };
    Ok((effect, about))
}

fn param(text: &str, integer: bool) -> Result<PluginParam, String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let [id, min, max, value, label @ ..] = words.as_slice() else {
        return Err("a parameter needs a name, the least, the most and the default value, then a label".into());
    };
    if !id.starts_with(|c: char| c.is_ascii_alphabetic()) || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(format!(
            "\"{id}\" cannot be a parameter's name; use letters, digits and _"
        ));
    }
    let number = |t: &str| {
        t.parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or(format!("\"{t}\" is not a number"))
    };
    let (min, max, value) = (number(min)?, number(max)?, number(value)?);
    if !(min..=max).contains(&value) {
        return Err(format!("{id} needs least ≤ default ≤ most"));
    }
    Ok(PluginParam {
        id: id.to_string(),
        label: if label.is_empty() {
            id.to_string()
        } else {
            label.join(" ")
        },
        min,
        max,
        value: yarumi_timeline::Param::constant(value),
        integer,
    })
}

/// The complete, checked shader for the user's `code`. The surroundings follow it, so line numbers match.
pub(crate) fn checked(code: &str, params: &[&str]) -> Result<String, String> {
    if code.len() > MAX_CODE {
        return Err(format!("the code is longer than {MAX_CODE} characters"));
    }
    if code.contains("yr_") {
        return Err("names with \"yr_\" belong to Yarumi".into());
    }
    if params.len() > MAX_PARAMS {
        return Err(format!("at most {MAX_PARAMS} parameters are possible"));
    }
    let guarded = guard_loops(code);
    let mut rest = String::from("\nstruct yr_Params {\n    yr_none: f32,\n");
    let mut load = String::new();
    for (i, id) in params.iter().enumerate() {
        let _ = writeln!(rest, "    {id}: f32,");
        let _ = writeln!(load, "    p.{id} = yr_u[{}][{}];", i / 4 + 1, i % 4);
    }
    rest += "}\n";
    rest += include_str!("shader.wgsl");
    rest = rest.replace("// yr_load", load.trim());
    let full = |steps: usize| format!("{guarded}{rest}const yr_steps: u32 = {steps}u;\n");

    let source = full(MAX_STEPS);
    let lines = code.lines().count().max(1) as u32;
    let at = |line: Option<u32>, what: String| match line {
        Some(n) if n <= lines => format!("line {n}: {what}"),
        // Only the call of `effect` below the code can be wrong there.
        _ => format!("{what}; the code needs fn effect(uv: vec2f, colour: vec4f) -> vec4f"),
    };
    let module = naga::front::wgsl::parse_str(&source)
        .map_err(|e| at(e.location(&source).map(|l| l.line_number), e.message().to_string()))?;
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .map_err(|e| {
            let mut what = e.as_inner().to_string();
            let mut cause = std::error::Error::source(e.as_inner());
            while let Some(c) = cause {
                let _ = write!(what, ": {c}");
                cause = c.source();
            }
            at(e.location(&source).map(|l| l.line_number), what)
        })?;

    use naga::AddressSpace::{Function, Handle, Private, Uniform};
    let own = module
        .global_variables
        .iter()
        .filter(|(_, g)| g.space != Private)
        .count();
    let plain = module
        .global_variables
        .iter()
        .all(|(_, g)| matches!(g.space, Private | Function | Handle | Uniform));
    if module.entry_points.len() != 1 || own != 3 || !plain || !module.overrides.is_empty() {
        return Err("the code cannot declare entry points, bindings, workgroup variables or overrides".into());
    }
    let size = |ty| module.types[ty].inner.size(module.to_ctx());
    let globals = module
        .global_variables
        .iter()
        .filter(|(_, g)| g.space == Private)
        .map(|(_, g)| size(g.ty));
    let locals = module
        .functions
        .iter()
        .flat_map(|(_, f)| f.local_variables.iter().map(|(_, v)| size(v.ty)));
    if globals.chain(locals).fold(0u32, u32::saturating_add) > MAX_MEMORY {
        return Err(format!("the variables take more than {} KB", MAX_MEMORY / 1024));
    }
    // Functions come after those they call.
    let mut work: Vec<usize> = Vec::new();
    for (_, f) in module.functions.iter() {
        let called = calls(&f.body, &work);
        work.push(called.saturating_add(f.expressions.len()));
    }
    let total = calls(&module.entry_points[0].function.body, &work);
    if total > MAX_WORK / 16 {
        return Err("the code does too much work for each pixel".into());
    }
    Ok(full((MAX_WORK / total.max(1)).min(MAX_STEPS)))
}

/// Statements in `block`, counting what the functions it calls do (`work`, by function number).
fn calls(block: &naga::Block, work: &[usize]) -> usize {
    use naga::Statement as S;
    block.iter().fold(0usize, |sum, s| {
        let inner = match s {
            S::Block(b) => calls(b, work),
            S::If { accept, reject, .. } => calls(accept, work).saturating_add(calls(reject, work)),
            S::Switch { cases, .. } => cases.iter().fold(0usize, |n, c| n.saturating_add(calls(&c.body, work))),
            S::Loop { body, continuing, .. } => calls(body, work).saturating_add(calls(continuing, work)),
            S::Call { function, .. } => work.get(function.index()).copied().unwrap_or(MAX_WORK),
            _ => 0,
        };
        sum.saturating_add(inner).saturating_add(1)
    })
}

/// `code` with a step count at the start of every loop's body, on the same line.
fn guard_loops(code: &str) -> String {
    const GUARD: &str = " yr_spent += 1u; if yr_spent > yr_steps { break; }";
    let b = code.as_bytes();
    let mut out = String::with_capacity(code.len() + 256);
    // Copied up to here; whether a loop keyword waits for its body's brace.
    let (mut done, mut waiting, mut i) = (0, false, 0);
    while i < b.len() {
        if b[i..].starts_with(b"//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if b[i..].starts_with(b"/*") {
            // Block comments nest in WGSL.
            let mut depth = 0;
            while i < b.len() {
                if b[i..].starts_with(b"/*") {
                    depth += 1;
                    i += 2;
                } else if b[i..].starts_with(b"*/") {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
        } else if b[i].is_ascii_alphabetic() || b[i] == b'_' || !b[i].is_ascii() {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || !b[i].is_ascii()) {
                i += 1;
            }
            waiting |= matches!(&b[start..i], b"for" | b"while" | b"loop");
        } else {
            i += 1;
            if waiting && b[i - 1] == b'{' {
                waiting = false;
                out += &code[done..i];
                out += GUARD;
                done = i;
            }
        }
    }
    out + &code[done..]
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: &str = "fn effect(uv: vec2f, colour: vec4f) -> vec4f { return colour * p.gain; }";

    #[test]
    fn reads_the_header_and_explains_mistakes_by_line() {
        let code =
            format!("// @name Gain\n// @version 1\n// @about Brighter\n// @param gain 0 4 1.5 How much\n{PLAIN}");
        let (e, about) = parse("gain", &code).unwrap();
        assert_eq!((e.name.as_str(), about.as_str()), ("Gain", "Brighter"));
        assert_eq!((e.params[0].label.as_str(), e.params[0].at(0)), ("How much", 1.5));
        for (code, why) in [
            (PLAIN.to_string(), "@name"),
            (
                format!("// @name x\n// @version 2\n{PLAIN}"),
                "line 2: it is written for",
            ),
            (format!("// @name x\n// @version 0\n{PLAIN}"), "start at 1"),
            (
                format!("// @name x\n// @param gain 0 1 2\n{PLAIN}"),
                "line 2: gain needs",
            ),
            (format!("// @name x\n{PLAIN}"), "line 2"),
            ("// @name x\nfn other() {}".into(), "the code needs fn effect"),
            (
                "// @name x\nfn effect(uv: vec2f, colour: vec4f) -> vec4f {\n return vec3f(1.0);\n}".into(),
                "line ",
            ),
        ] {
            let e = parse("x", &code).unwrap_err();
            assert!(e.contains(why), "{e} should mention {why}");
        }
    }

    #[test]
    fn the_guides_example_works() {
        let guide = include_str!("../../../docs/PLUGIN_DEVELOPMENT.md").replace("\r\n", "\n");
        let (_, code) = guide.split_once("```wgsl\n").unwrap();
        let (e, _) = parse("tint", code.split("```").next().unwrap()).unwrap();
        assert_eq!((e.name.as_str(), e.params.len()), ("Tint", 2));
    }

    #[test]
    fn refuses_what_could_harm() {
        let f = "fn effect(uv: vec2f, colour: vec4f) -> vec4f { return colour; }";
        for (extra, why) in [
            ("@group(0) @binding(7) var<uniform> other: vec4f;", "bindings"),
            ("var<workgroup> w: u32;", "workgroup"),
            ("@compute @workgroup_size(1) fn more() {}", "entry points"),
            ("var<private> big: array<f32, 100000>;", "KB"),
            ("fn a() { yr_spent = 0u; }", "yr_"),
        ] {
            let e = checked(&format!("{extra}\n{f}"), &[]).unwrap_err();
            assert!(e.contains(why), "{e} should mention {why}");
        }
        // Calls that double thirty times over.
        let mut chain = String::from("fn f0(x: f32) -> f32 { return x + 1.0; }\n");
        for i in 1..30 {
            let _ = writeln!(chain, "fn f{i}(x: f32) -> f32 {{ return f{0}(x) + f{0}(x); }}", i - 1);
        }
        chain += "fn effect(uv: vec2f, colour: vec4f) -> vec4f { return colour * f29(uv.x); }";
        assert!(checked(&chain, &[]).unwrap_err().contains("too much work"));
    }

    #[test]
    fn every_loop_is_counted_and_comments_are_left_alone() {
        let code = "// for { while {\n/* loop { /* for { */ { */ fn effect(uv: vec2f, colour: vec4f) -> vec4f {\n\
                    var c = colour; for (var i = 0; i < 4; i++) { while c.r < 0.5 { c.r += 0.1; } }\n\
                    var forty = 0; if forty == 0 { loop { c.g += 0.1; if c.g > 1.0 { break; } } } return c; }";
        let full = checked(code, &[]).unwrap();
        assert_eq!(full.matches("yr_spent += 1u").count(), 3);
        assert!(full.lines().next().unwrap().ends_with("while {"));
    }
}
