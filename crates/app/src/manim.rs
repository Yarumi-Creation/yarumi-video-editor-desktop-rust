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

/// Output format of a render.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Quality {
    /// Manim's low-quality preset (854×480, 15 fps), fast for checking motion.
    Draft,
    /// The sequence's frame size and rate, ready to cut in.
    Sequence { width: u32, height: u32, fps: f64 },
}

/// `python -m manim render …` arguments writing `<out_name>.mp4` under `media_dir`.
pub fn render_args(script: &Path, scene: &str, quality: Quality, media_dir: &Path, out_name: &str) -> Vec<String> {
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

/// The rendered `<out_name>.mp4` under `media_dir` (Manim nests it by script and resolution), skipping
/// the partial-movie cache.
pub fn find_render(media_dir: &Path, out_name: &str) -> Option<PathBuf> {
    let want = format!("{out_name}.mp4");
    let mut stack = vec![media_dir.join("videos")];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).ok()?.flatten() {
            let p = e.path();
            if p.is_dir() {
                if p.file_name().is_some_and(|n| n != "partial_movie_files") {
                    stack.push(p);
                }
            } else if p.file_name().is_some_and(|n| n.to_string_lossy() == want) {
                return Some(p);
            }
        }
    }
    None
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
            Path::new("m"),
            "Intro_1",
        );
        let a = a.join(" ");
        assert!(a.starts_with("-m manim render"));
        assert!(a.contains("-r 1920,1080 --frame_rate 29.97"));
        assert!(a.ends_with("--media_dir m -o Intro_1 s.py Intro"));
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
        let _ = std::fs::remove_dir_all(&d);
    }
}
