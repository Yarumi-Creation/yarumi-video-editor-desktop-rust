//! Manim (Community Edition) integration helpers: scene discovery, the render command and locating the
//! rendered file. Manim runs as an external Python process; nothing here imports Python.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The platform's usual name for the system Python.
pub fn system_python() -> &'static str {
    if cfg!(windows) { "python" } else { "python3" }
}

/// The interpreter of a virtual environment at `dir` (it may not exist yet).
pub fn env_python(dir: &Path) -> PathBuf {
    if cfg!(windows) {
        dir.join("Scripts").join("python.exe")
    } else {
        dir.join("bin").join("python")
    }
}

/// Interpreter used for Manim: `YARUMI_PYTHON` when set, else the one picked in Manim Studio, else the
/// environment Yarumi set up when it exists, else the system Python.
pub fn python(chosen: Option<&Path>, managed: Option<&Path>) -> String {
    std::env::var("YARUMI_PYTHON").unwrap_or_else(|_| {
        chosen
            .or(managed.filter(|p| p.exists()))
            .map_or_else(|| system_python().into(), |p| p.display().to_string())
    })
}

/// A command that does not flash a console window on Windows.
pub fn command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// Names of the classes in `src` that derive from a Manim scene class (`Scene`, `MovingCameraScene`, …).
pub fn scene_names(src: &str) -> Vec<String> {
    src.lines()
        .filter_map(|l| {
            let rest = l.strip_prefix("class ")?;
            let (name, rest) = rest.split_once('(')?;
            let bases = rest.split_once(')')?.0;
            let name = name.trim();
            let is_scene = bases
                .split(',')
                .any(|b| b.trim().rsplit('.').next().is_some_and(|b| b.ends_with("Scene")));
            (is_scene && !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_'))
                .then(|| name.to_string())
        })
        .collect()
}

/// What a highlighted run of script text is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TokenKind {
    Keyword,
    Str,
    Comment,
    Number,
    /// The name after `def` or `class`.
    Name,
}

/// A run to colour: zero-based line, character column and the text itself (never spans lines).
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub line: usize,
    pub col: usize,
    pub text: String,
    pub kind: TokenKind,
}

const KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del",
    "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal",
    "not", "or", "pass", "raise", "return", "self", "try", "while", "with", "yield",
];

/// Python tokens worth colouring.
pub fn highlight(src: &str) -> Vec<Token> {
    highlight_as(src, "#", KEYWORDS)
}

/// Tokens worth colouring in a language with these line comments and keywords; plain identifiers and
/// punctuation are left out.
// shortcut: no f-string interiors, string prefixes other than a lone letter, or line continuations;
// a full tokenizer is only worth it if users report miscoloured scripts.
pub fn highlight_as(src: &str, comment: &str, keywords: &[&str]) -> Vec<Token> {
    let mut out = Vec::new();
    // Delimiter of a triple-quoted string still open from an earlier line.
    let mut open: Option<&str> = None;
    for (line, text) in src.lines().enumerate() {
        let chars: Vec<char> = text.chars().collect();
        let run = |a: usize, b: usize| chars[a..b].iter().collect::<String>();
        let mut push = |col: usize, end: usize, kind| {
            if end > col {
                out.push(Token {
                    line,
                    col,
                    text: run(col, end),
                    kind,
                });
            }
        };
        let mut i = 0;
        let mut after_def = false;
        if let Some(q) = open {
            let end = find(&chars, 0, q);
            push(0, end.unwrap_or(chars.len()), TokenKind::Str);
            match end {
                Some(e) => {
                    open = None;
                    i = e;
                }
                None => continue,
            }
        }
        while i < chars.len() {
            let c = chars[i];
            if chars[i..].iter().take(comment.len()).copied().eq(comment.chars()) {
                push(i, chars.len(), TokenKind::Comment);
                break;
            }
            if c == '"' || c == '\'' {
                let triple = chars.get(i..i + 3).is_some_and(|t| t.iter().all(|&t| t == c));
                let q = match (c, triple) {
                    ('"', true) => "\"\"\"",
                    ('"', false) => "\"",
                    (_, true) => "\'\'\'",
                    _ => "\'",
                };
                match find(&chars, i + q.len(), q) {
                    Some(e) => {
                        push(i, e, TokenKind::Str);
                        i = e;
                    }
                    None => {
                        push(i, chars.len(), TokenKind::Str);
                        if triple {
                            open = Some(q);
                        }
                        break;
                    }
                }
                continue;
            }
            if c.is_ascii_digit() {
                let e = (i..chars.len())
                    .find(|&j| !(chars[j].is_ascii_alphanumeric() || chars[j] == '.' || chars[j] == '_'))
                    .unwrap_or(chars.len());
                push(i, e, TokenKind::Number);
                i = e;
                continue;
            }
            if c.is_alphabetic() || c == '_' {
                let e = (i..chars.len())
                    .find(|&j| !(chars[j].is_alphanumeric() || chars[j] == '_'))
                    .unwrap_or(chars.len());
                let word = run(i, e);
                // A one-letter prefix such as f"…" or r"…" belongs to the string that follows.
                if e - i == 1 && matches!(chars.get(e), Some('"' | '\'')) {
                    let q = chars[e];
                    let end = find(&chars, e + 1, &q.to_string()).unwrap_or(chars.len());
                    push(i, end, TokenKind::Str);
                    i = end;
                    continue;
                }
                if after_def {
                    push(i, e, TokenKind::Name);
                    after_def = false;
                } else if keywords.contains(&word.as_str()) {
                    after_def = matches!(word.as_str(), "def" | "class" | "fn" | "struct");
                    push(i, e, TokenKind::Keyword);
                }
                i = e;
                continue;
            }
            i += 1;
        }
    }
    out
}

/// Index just past the first unescaped `q` at or after `from`.
fn find(chars: &[char], from: usize, q: &str) -> Option<usize> {
    let q: Vec<char> = q.chars().collect();
    let mut j = from;
    while j + q.len() <= chars.len() {
        if chars[j] == '\\' {
            j += 2;
            continue;
        }
        if chars[j..j + q.len()] == q[..] {
            return Some(j + q.len());
        }
        j += 1;
    }
    None
}

/// What a setting of a scene holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParamKind {
    Text,
    Number,
    Switch,
    Color,
    /// Path of a file the script reads.
    File,
    /// Path of a file with the sequence's measured sound, written for each render.
    Sound,
}

/// A setting a scene offers: a line `NAME = <text, number or True/False>  # param: Label` at the left margin of its
/// script. `# param file: …` and `# param sound: …` say what the text is for.
#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub label: String,
    pub kind: ParamKind,
    pub value: String,
    /// Where the literal stands in the script.
    at: std::ops::Range<usize>,
}

/// The text of the quoted literal `src` starts with, and its length. Escapes other than those `quoted` writes are
/// refused.
fn unquoted(src: &str) -> Option<(String, usize)> {
    let mut chars = src.char_indices();
    let quote = chars.next().map(|(_, c)| c).filter(|c| matches!(c, '"' | '\''))?;
    let mut out = String::new();
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' => out.push(match chars.next()?.1 {
                'n' => '\n',
                c @ ('\\' | '"' | '\'') => c,
                _ => return None,
            }),
            c if c == quote => return Some((out, i + 1)),
            c => out.push(c),
        }
    }
    None
}

fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\\' | '"' | '\'' => out.extend(['\\', c]),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out + "\""
}

fn number(text: &str) -> Option<f64> {
    let plain = text
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'));
    text.parse().ok().filter(|v: &f64| plain && v.is_finite())
}

fn param(line: &str, start: usize) -> Option<Param> {
    let (name, rest) = line.split_once('=')?;
    let ident = name.trim_end();
    if ident.is_empty() || !ident.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let value = rest.trim_start();
    let from = line.len() - value.len();
    let (kind, text, len) = if let Some((text, len)) = unquoted(value) {
        let color =
            matches!(text.strip_prefix('#'), Some(h) if h.len() == 6 && h.chars().all(|c| c.is_ascii_hexdigit()));
        (if color { ParamKind::Color } else { ParamKind::Text }, text, len)
    } else {
        let word = value.split([' ', '\t', '#']).next()?;
        let kind = match word {
            "True" | "False" => ParamKind::Switch,
            _ => number(word).map(|_| ParamKind::Number)?,
        };
        (kind, word.to_string(), word.len())
    };
    let note = value[len..]
        .trim_start()
        .strip_prefix('#')?
        .trim_start()
        .strip_prefix("param")?;
    let (what, label) = note.split_once(':').unwrap_or((note, ident));
    let kind = match (what.trim(), kind) {
        ("", k) => k,
        ("file", ParamKind::Text) => ParamKind::File,
        ("sound", ParamKind::Text) => ParamKind::Sound,
        _ => return None,
    };
    Some(Param {
        label: label.trim().to_string(),
        kind,
        value: text,
        at: start + from..start + from + len,
    })
}

/// The settings a script offers, in its order.
pub fn params(src: &str) -> Vec<Param> {
    let mut start = 0;
    let mut out = Vec::new();
    for line in src.split_inclusive('\n') {
        out.extend(param(line.trim_end(), start));
        start += line.len();
    }
    out
}

/// `src` with the value of its setting `i` replaced; an error when the value does not fit the setting.
pub fn with_param(src: &str, i: usize, value: &str) -> Result<String, String> {
    let params = params(src);
    let p = params.get(i).ok_or("the script no longer has that setting")?;
    let literal = match p.kind {
        ParamKind::Text | ParamKind::File | ParamKind::Sound => quoted(value),
        ParamKind::Number => {
            let v = value.trim().replace(',', ".");
            number(&v).ok_or_else(|| format!("\"{value}\" is not a number"))?;
            // Python refuses numbers such as 007.
            let whole = v.trim_start_matches('+').parse::<i64>().map(|v| v.to_string());
            whole.unwrap_or(v)
        }
        ParamKind::Switch => if value == "True" { "True" } else { "False" }.to_string(),
        ParamKind::Color => {
            let hex = value.trim().trim_start_matches('#');
            if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(format!("\"{value}\" is not a color such as #8B5CF6"));
            }
            quoted(&format!("#{hex}"))
        }
    };
    Ok(format!("{}{literal}{}", &src[..p.at.start], &src[p.at.end..]))
}

/// The script without the values of its settings: what a person has to trust before it runs, since changing a setting
/// cannot add code.
pub fn code_only(src: &str) -> String {
    let mut out = String::new();
    let mut from = 0;
    for p in params(src) {
        out.push_str(&src[from..p.at.start]);
        from = p.at.end;
    }
    // Line endings do not matter to Python.
    (out + &src[from..]).replace("\r\n", "\n")
}

/// Output format of a render.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Quality {
    /// Manim's low-quality preset (854×480, 15 fps), fast for checking motion.
    Draft,
    /// The sequence's frame size and rate, ready to cut in.
    Sequence { width: u32, height: u32, fps: f64 },
}

/// `python -m manim render …` arguments writing `<out_name>.mp4` (`.mov` with an alpha channel) under `media_dir`.
pub fn render_args(
    script: &Path,
    scene: &str,
    quality: Quality,
    transparent: bool,
    media_dir: &Path,
    out_name: &str,
) -> Vec<String> {
    let mut args: Vec<String> = ["-m", "manim", "render", "--progress_bar", "display"]
        .into_iter()
        .map(String::from)
        .collect();
    match quality {
        Quality::Draft => args.push("-ql".into()),
        Quality::Sequence { width, height, fps } => args.extend([
            "-r".into(),
            format!("{width},{height}"),
            "--frame_rate".into(),
            format!("{fps}"),
        ]),
    }
    if transparent {
        args.extend(["-t", "--format", "mov"].map(String::from));
    }
    args.extend([
        "--media_dir".into(),
        media_dir.display().to_string(),
        "-o".into(),
        out_name.into(),
        script.display().to_string(),
        scene.into(),
    ]);
    args
}

/// The newest rendered video under `media_dir` whose name starts with `prefix` (Manim nests it by script and
/// resolution), skipping the partial-movie cache.
pub fn find_render(media_dir: &Path, prefix: &str) -> Option<PathBuf> {
    let mut found: Option<PathBuf> = None;
    let mut stack = vec![media_dir.join("videos")];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                if p.file_name().is_some_and(|n| n != "partial_movie_files") {
                    stack.push(p);
                }
            } else if p.extension().is_some_and(|x| x == "mp4" || x == "mov")
                && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(prefix))
                // Names end with the time they were made.
                && found.as_ref().is_none_or(|f| f.file_name() < p.file_name())
            {
                found = Some(p);
            }
        }
    }
    found
}

pub const DEFAULT_SCRIPT: &str = r#"from manim import *


class Intro(Scene):
    def construct(self):
        title = Text("Yarumi", color=PURPLE).scale(1.5)
        ring = Circle(radius=2.2, color=WHITE)
        self.play(Create(ring), Write(title))
        self.play(ring.animate.scale(0.6).set_color(PURPLE), run_time=1)
        self.wait(0.5)
"#;

/// Starter scenes (name, script). Each renders with Manim Community alone (no LaTeX needed).
pub const TEMPLATES: &[(&str, &str)] = &[
    ("Title card", include_str!("../../../assets/manim/title_card.py")),
    ("Lower third", include_str!("../../../assets/manim/lower_third.py")),
    (
        "Function graph",
        include_str!("../../../assets/manim/function_graph.py"),
    ),
    ("Counter", include_str!("../../../assets/manim/counter.py")),
    ("Bar chart", include_str!("../../../assets/manim/bar_chart.py")),
    ("Sound rings", include_str!("../../../assets/manim/sound_rings.py")),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_template_has_one_scene_and_no_latex() {
        for (name, src) in TEMPLATES {
            assert_eq!(scene_names(src).len(), 1, "{name}");
            assert!(
                !src.contains("MathTex") && !src.contains("Tex("),
                "{name} would need LaTeX"
            );
        }
    }

    #[test]
    fn picked_interpreter_beats_the_managed_one_which_needs_to_exist() {
        if std::env::var_os("YARUMI_PYTHON").is_some() {
            return eprintln!("SKIPPED: YARUMI_PYTHON overrides the choice");
        }
        let here = std::env::current_exe().unwrap();
        let missing = Path::new("no/such/python");
        assert_eq!(python(Some(missing), Some(&here)), missing.display().to_string());
        assert_eq!(python(None, Some(&here)), here.display().to_string());
        assert_eq!(python(None, Some(missing)), system_python());
    }

    #[test]
    fn highlights_python_tokens() {
        let src = "class Intro(Scene):  # main\n    x = f\"a{1}\" + 'b\\'c' + 2.5\n    s = \"\"\"one\ntwo\"\"\" if True else None";
        let tokens = highlight(src);
        let got: Vec<(usize, usize, &str, TokenKind)> = tokens
            .iter()
            .map(|t| (t.line, t.col, t.text.as_str(), t.kind))
            .collect();
        use TokenKind::*;
        assert_eq!(
            got,
            [
                (0, 0, "class", Keyword),
                (0, 6, "Intro", Name),
                (0, 21, "# main", Comment),
                (1, 8, "f\"a{1}\"", Str),
                (1, 18, "'b\\'c'", Str),
                (1, 27, "2.5", Number),
                (2, 8, "\"\"\"one", Str),
                (3, 0, "two\"\"\"", Str),
                (3, 7, "if", Keyword),
                (3, 10, "True", Keyword),
                (3, 15, "else", Keyword),
                (3, 20, "None", Keyword),
            ]
        );
        assert!(TEMPLATES.iter().all(|(_, t)| !highlight(t).is_empty()));
    }

    #[test]
    fn settings_are_read_and_written_as_literals_only() {
        let src = "A = \"it\\'s\"  # param: Name\r\nB=-2.5 # param\nC = True  # param: On\nD = '#8b5cf6'  # param: Tint\n\
                   E = \"\"  # param file: Data\nF = \"\"  # param sound\n";
        let got: Vec<_> = params(src).into_iter().map(|p| (p.label, p.kind, p.value)).collect();
        use ParamKind::*;
        let want = [
            ("Name", Text, "it's"),
            ("B", Number, "-2.5"),
            ("On", Switch, "True"),
            ("Tint", Color, "#8b5cf6"),
            ("Data", File, ""),
            ("F", Sound, ""),
        ];
        assert_eq!(got, want.map(|(l, k, v)| (l.to_string(), k, v.to_string())));
        // Code, joined strings, other escapes and indented lines are no settings.
        for no in [
            "A = f\"x\"  # param",
            "A = \"\"\"x\"\"\"  # param",
            "A = \"x\" + y  # param",
            "A = \"\\x41\"  # param",
            "A = inf  # param",
            "A = 1_0  # param",
            "    A = 1  # param",
            "A == 1  # param",
            "A = 1  # parameter: x",
            "A = 1",
        ] {
            assert_eq!(params(no), [], "{no}");
        }

        // Whatever is typed stays inside its literal, and the code around it stays the same.
        let nasty = "\"; import os #\\\n'";
        for i in [0, 4] {
            let new = with_param(src, i, nasty).unwrap();
            assert_eq!(params(&new)[i].value, nasty);
            assert_eq!(params(&new).len(), 6);
            assert_eq!(code_only(&new), code_only(src));
        }
        assert_eq!(params(&with_param(src, 1, " 007 ").unwrap())[1].value, "7");
        assert_eq!(params(&with_param(src, 1, "1,5").unwrap())[1].value, "1.5");
        for (i, bad) in [(1, "2; x"), (1, "nan"), (1, ""), (3, "red"), (3, "#12345\""), (9, "")] {
            assert!(with_param(src, i, bad).is_err(), "{i} {bad}");
        }
        assert_ne!(code_only(src), code_only(&src.replace("On", "Off")));
        for (name, src) in TEMPLATES {
            assert_eq!(params(src).is_empty(), *name == "Function graph", "{name}");
        }
    }

    #[test]
    fn finds_scene_classes_only() {
        let src = "from manim import *\nclass A(Scene):\n    pass\nclass B(m.MovingCameraScene, Mixin):\n  pass\nclass Helper(object):\n  pass\n    class Nested(Scene):\n";
        assert_eq!(scene_names(src), ["A", "B"]);
        assert_eq!(scene_names(DEFAULT_SCRIPT), ["Intro"]);
    }

    #[test]
    fn render_args_for_sequence_quality() {
        let a = render_args(
            Path::new("s.py"),
            "Intro",
            Quality::Sequence {
                width: 1920,
                height: 1080,
                fps: 29.97,
            },
            true,
            Path::new("m"),
            "Intro_1",
        );
        let a = a.join(" ");
        assert!(a.starts_with("-m manim render"));
        assert!(a.contains("-r 1920,1080 --frame_rate 29.97"));
        assert!(a.ends_with("-t --format mov --media_dir m -o Intro_1 s.py Intro"));
    }

    #[test]
    fn finds_render_outside_partial_cache() {
        let d = std::env::temp_dir().join(format!("yarumi-manim-{}", std::process::id()));
        let nested = d.join("videos/s/480p15");
        std::fs::create_dir_all(nested.join("partial_movie_files/Intro")).unwrap();
        std::fs::write(nested.join("partial_movie_files/Intro/Intro_1.mp4"), b"").unwrap();
        assert_eq!(find_render(&d, "Intro_1"), None);
        std::fs::write(nested.join("Intro_1.mp4"), b"").unwrap();
        assert_eq!(find_render(&d, "Intro_1"), Some(nested.join("Intro_1.mp4")));
        std::fs::write(nested.join("Intro_12.mov"), b"").unwrap();
        assert_eq!(
            find_render(&d, "Intro_"),
            Some(nested.join("Intro_12.mov")),
            "the newest"
        );
        assert_eq!(find_render(&d, "Other_"), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
