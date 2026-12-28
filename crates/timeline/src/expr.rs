//! Expressions: a small formula language that computes a parameter from time, keyframes and other layers.
//!
//! It has numbers, operators, the functions in [`FUNCTIONS`] and references to layer parameters, and nothing
//! else: no loops, no assignments and no way to reach files, programs or the network. The same project gives the
//! same values on every run, and the work per value is limited.

use crate::anim::Prop;
use crate::model::{Clip, Mask, Sequence, mask_field};
use yarumi_core::ClipId;

/// Longest accepted text.
const MAX_LEN: usize = 1000;
/// Deepest nesting of brackets, calls and signs.
const MAX_DEPTH: usize = 48;
/// Most steps for one value, all referenced expressions included.
const MAX_STEPS: u32 = 20_000;

/// Name, fewest and most arguments, and usage of every function.
pub const FUNCTIONS: [(&str, usize, usize, &str); 33] = [
    (
        "wiggle",
        2,
        3,
        "wiggle(times a second, amount, seed): the value, moved about at random",
    ),
    (
        "osc",
        2,
        2,
        "osc(times a second, amount): the value, swinging up and down",
    ),
    (
        "loop",
        1,
        1,
        "loop(seconds): repeats the keyframes from the first one on",
    ),
    (
        "pingpong",
        1,
        1,
        "pingpong(seconds): plays the keyframes forwards, then backwards, and so on",
    ),
    (
        "keys",
        1,
        1,
        "keys(seconds): this parameter's keyframes at another time of the layer",
    ),
    (
        "at",
        2,
        2,
        "at(time, formula): the formula at another time, as in at(time - 0.2, parent.rotation)",
    ),
    (
        "average",
        2,
        2,
        "average(seconds, formula): the mean over the time before now, which smooths and delays",
    ),
    (
        "spring",
        1,
        3,
        "spring(t, times a second, damping): 0 to 1, swinging past it and settling",
    ),
    (
        "bounce",
        1,
        1,
        "bounce(t): 0 to 1 while t goes from 0 to 1, bouncing at the end",
    ),
    (
        "band",
        1,
        1,
        "band(number): strength of one frequency band of the measured sound, 1 (lowest) to 16",
    ),
    ("noise", 1, 2, "noise(t, seed): smooth random values from -1 to 1"),
    ("random", 1, 1, "random(seed): a fixed random value from 0 to 1"),
    ("if", 3, 3, "if(condition, then, else)"),
    ("lerp", 3, 3, "lerp(a, b, t): from a to b while t goes from 0 to 1"),
    (
        "smooth",
        3,
        3,
        "smooth(from, to, x): 0 to 1, starting and ending gently",
    ),
    ("remap", 5, 5, "remap(x, from a, from b, to a, to b)"),
    ("clamp", 3, 3, "clamp(x, lowest, highest)"),
    ("min", 2, 2, "min(a, b)"),
    ("max", 2, 2, "max(a, b)"),
    ("abs", 1, 1, "abs(x)"),
    ("sign", 1, 1, "sign(x): -1, 0 or 1"),
    ("floor", 1, 1, "floor(x)"),
    ("ceil", 1, 1, "ceil(x)"),
    ("round", 1, 1, "round(x)"),
    ("fract", 1, 1, "fract(x): the part after the point"),
    ("sqrt", 1, 1, "sqrt(x)"),
    ("exp", 1, 1, "exp(x)"),
    ("ln", 1, 1, "ln(x)"),
    ("sin", 1, 1, "sin(x), x in radians"),
    ("cos", 1, 1, "cos(x), x in radians"),
    ("tan", 1, 1, "tan(x), x in radians"),
    ("atan2", 2, 2, "atan2(y, x), in radians"),
    ("degrees", 1, 1, "degrees(radians)"),
];

/// Name and meaning of every variable.
pub const VARIABLES: [(&str, &str); 14] = [
    ("value", "what the parameter would be without the formula"),
    ("time", "seconds from the start of the composition"),
    ("frame", "frames from the start of the composition"),
    ("local", "seconds into the layer's own content"),
    ("duration", "length of the layer in seconds"),
    ("fps", "frames a second"),
    ("width", "width of the composition"),
    ("height", "height of the composition"),
    ("pi", "3.14159…"),
    (
        "loudness",
        "how loud the measured sound is now, 0 to 1 (select an audio clip and press Measure sound)",
    ),
    ("bass", "strength of its low frequencies, 0 to 1"),
    ("mids", "strength of its middle frequencies, 0 to 1"),
    ("treble", "strength of its high frequencies, 0 to 1"),
    (
        "beat",
        "1 at a hit in the sound, then fading within a quarter of a second",
    ),
];

/// Names of the parameters after `this.`, `parent.` and `layer("name").`.
pub const PROPS: [(&str, Prop); 56] = [
    ("x", Prop::PosX),
    ("y", Prop::PosY),
    ("scale", Prop::Scale),
    ("rotation", Prop::Rotation),
    ("anchor_x", Prop::AnchorX),
    ("anchor_y", Prop::AnchorY),
    ("opacity", Prop::Opacity),
    ("volume", Prop::Volume),
    ("brightness", Prop::Brightness),
    ("contrast", Prop::Contrast),
    ("saturation", Prop::Saturation),
    ("blur", Prop::Blur),
    ("sharpen", Prop::Sharpen),
    ("crop_left", Prop::CropLeft),
    ("crop_top", Prop::CropTop),
    ("crop_right", Prop::CropRight),
    ("crop_bottom", Prop::CropBottom),
    ("mask_x", Prop::MaskX),
    ("mask_y", Prop::MaskY),
    ("mask_width", Prop::MaskWidth),
    ("mask_height", Prop::MaskHeight),
    ("mask_feather", Prop::MaskFeather),
    ("pattern_size", Prop::PatternSize),
    ("pattern_angle", Prop::PatternAngle),
    ("pattern_shift", Prop::PatternShift),
    ("pattern_soft", Prop::PatternSoft),
    ("z", Prop::PosZ),
    ("tilt", Prop::Tilt),
    ("turn", Prop::Turn),
    ("view_angle", Prop::ViewAngle),
    ("distance", Prop::Distance),
    ("intensity", Prop::Intensity),
    ("reach", Prop::Reach),
    ("cone", Prop::Cone),
    ("cone_soft", Prop::ConeSoft),
    ("tie", Prop::Tie),
    ("along", Prop::Along),
    ("rate", Prop::Rate),
    ("life", Prop::Life),
    ("speed", Prop::Speed),
    ("direction", Prop::Direction),
    ("spread", Prop::Spread),
    ("vary", Prop::Vary),
    ("emit_width", Prop::EmitWidth),
    ("emit_height", Prop::EmitHeight),
    ("emit_depth", Prop::EmitDepth),
    ("gravity", Prop::Gravity),
    ("wind", Prop::Wind),
    ("drag", Prop::Drag),
    ("turbulence", Prop::Turbulence),
    ("dot_size", Prop::DotSize),
    ("end_size", Prop::EndSize),
    ("spin", Prop::Spin),
    ("streak", Prop::Streak),
    ("fade_in", Prop::FadeIn),
    ("fade_out", Prop::FadeOut),
];

#[derive(Debug, Clone, PartialEq)]
enum Of {
    This,
    Parent,
    Layer(String),
}

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Num(f64),
    Var(&'static str),
    Prop(Of, Prop),
    Neg(Box<Node>),
    Not(Box<Node>),
    Bin(&'static str, Box<Node>, Box<Node>),
    Call(&'static str, Vec<Node>),
}

/// Operators from loosest to tightest; within a level they group to the left. Longer ones come first.
const LEVELS: [&[&str]; 5] = [
    &["||"],
    &["&&"],
    &["<=", ">=", "==", "!=", "<", ">"],
    &["+", "-"],
    &["*", "/", "%"],
];

struct Parser<'a> {
    text: &'a str,
    pos: usize,
    depth: usize,
}

impl Parser<'_> {
    fn error<T>(&self, what: impl std::fmt::Display) -> Result<T, String> {
        let n = self.text[..self.pos].chars().count() + 1;
        Err(format!("{what} (character {n})"))
    }

    fn rest(&mut self) -> &str {
        let left = &self.text[self.pos..];
        self.pos += left.len() - left.trim_start().len();
        &self.text[self.pos..]
    }

    fn take(&mut self, token: &str) -> bool {
        let found = self.rest().starts_with(token);
        if found {
            self.pos += token.len();
        }
        found
    }

    fn expect(&mut self, token: &str) -> Result<(), String> {
        if self.take(token) {
            Ok(())
        } else {
            self.error(format_args!("\"{token}\" expected"))
        }
    }

    fn word(&mut self) -> String {
        let rest = self.rest();
        let len = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
        let word = rest[..len.unwrap_or(rest.len())].to_string();
        self.pos += word.len();
        word
    }

    fn level(&mut self, level: usize) -> Result<Node, String> {
        let Some(ops) = LEVELS.get(level) else {
            return self.unary();
        };
        let mut left = self.level(level + 1)?;
        while let Some(op) = ops.iter().find(|op| self.take(op)) {
            // A long sum is a deep tree, which is walked recursively.
            self.depth += 1;
            if self.depth > MAX_DEPTH * 4 {
                return self.error("the formula is too long");
            }
            let right = self.level(level + 1)?;
            left = Node::Bin(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Node, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH * 4 {
            return self.error("the formula is nested too deeply");
        }
        let node = if self.take("-") {
            Node::Neg(Box::new(self.unary()?))
        } else if self.take("!") {
            Node::Not(Box::new(self.unary()?))
        } else {
            let base = self.primary()?;
            if self.take("^") {
                Node::Bin("^", Box::new(base), Box::new(self.unary()?))
            } else {
                base
            }
        };
        Ok(node)
    }

    fn primary(&mut self) -> Result<Node, String> {
        if self.take("(") {
            let n = self.level(0)?;
            self.expect(")")?;
            return Ok(n);
        }
        let rest = self.rest();
        if rest.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
            let len = rest
                .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                .unwrap_or(rest.len());
            let Ok(v) = rest[..len].parse() else {
                return self.error("not a number");
            };
            self.pos += len;
            return Ok(Node::Num(v));
        }
        let start = self.pos;
        let word = self.word();
        let of = match word.as_str() {
            "" if self.rest().is_empty() => return self.error("the formula ends too early"),
            "" => return self.error("a number, name or bracket expected"),
            "this" => Some(Of::This),
            "parent" => Some(Of::Parent),
            "layer" => {
                self.expect("(")?;
                self.expect("\"")?;
                let Some(len) = self.text[self.pos..].find('"') else {
                    return self.error("the layer's name needs a closing \"");
                };
                let name = self.text[self.pos..self.pos + len].to_string();
                self.pos += len + 1;
                self.expect(")")?;
                Some(Of::Layer(name))
            }
            _ => None,
        };
        if let Some(of) = of {
            self.expect(".")?;
            let name = self.word();
            return match PROPS.iter().find(|p| p.0 == name) {
                Some((_, prop)) => Ok(Node::Prop(of, *prop)),
                None => self.error(format_args!("layers have no \"{name}\"")),
            };
        }
        if self.take("(") {
            let Some((name, fewest, most, usage)) = FUNCTIONS.iter().find(|f| f.0 == word) else {
                self.pos = start;
                return self.error(format_args!("there is no function \"{word}\""));
            };
            let mut args = Vec::new();
            if !self.take(")") {
                loop {
                    args.push(self.level(0)?);
                    if !self.take(",") {
                        break;
                    }
                }
                self.expect(")")?;
            }
            if !(*fewest..=*most).contains(&args.len()) {
                return self.error(usage);
            }
            return Ok(Node::Call(name, args));
        }
        match VARIABLES.iter().find(|v| v.0 == word) {
            Some((name, _)) => Ok(Node::Var(name)),
            None => {
                self.pos = start;
                self.error(format_args!("\"{word}\" is unknown"))
            }
        }
    }
}

fn parse(text: &str) -> Result<Node, String> {
    if text.len() > MAX_LEN {
        return Err(format!("a formula can have at most {MAX_LEN} characters"));
    }
    let mut p = Parser { text, pos: 0, depth: 0 };
    let n = p.level(0)?;
    if p.rest().is_empty() {
        Ok(n)
    } else {
        p.error("the formula should end here")
    }
}

/// Checks the wording of a formula; what it refers to is looked up when it is used.
pub fn check(text: &str) -> Result<(), String> {
    parse(text).map(|_| ())
}

/// A fixed random value from 0 to 1 for `n`.
fn random(n: u64) -> f64 {
    // SplitMix64.
    let mut z = n.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}

/// Smooth random values from -1 to 1, a new one at every whole `t`.
fn noise(t: f64, seed: f64) -> f64 {
    let cell = t.floor();
    let at = |c: f64| random((c as i64 as u64) ^ random(seed.to_bits()).to_bits()) * 2.0 - 1.0;
    let (a, b, f) = (at(cell), at(cell + 1.0), t - cell);
    a + (b - a) * f * f * (3.0 - 2.0 * f)
}

fn bounce(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    let hop = |t: f64, lift: f64| 7.5625 * t * t + lift;
    match t * 2.75 {
        x if x < 1.0 => hop(t, 0.0),
        x if x < 2.0 => hop(t - 1.5 / 2.75, 0.75),
        x if x < 2.5 => hop(t - 2.25 / 2.75, 0.9375),
        _ => hop(t - 2.625 / 2.75, 0.984375),
    }
}

/// One evaluation: what is being computed (to notice circles) and the steps left.
struct Eval<'a> {
    seq: &'a Sequence,
    busy: Vec<(ClipId, Prop)>,
    steps: u32,
    depth: usize,
}

impl Eval<'_> {
    fn fps(&self) -> f64 {
        self.seq.rate.to_f64()
    }

    /// The frame at `time` seconds; far-off times stay small enough to calculate with.
    fn frame(&self, time: f64) -> i64 {
        (time * self.fps()).round().clamp(-1e12, 1e12) as i64
    }

    fn sound(&self, time: f64) -> crate::Levels {
        self.seq.sound_at(self.frame(time))
    }

    /// `prop` of `clip` at `time` seconds, its formula applied.
    fn param(&mut self, clip: &Clip, prop: Prop, time: f64) -> Result<f64, String> {
        let base = clip.param(prop, self.frame(time));
        let Some(text) = &clip.params.get(prop).expr else {
            return Ok(base);
        };
        self.formula(text, clip, prop, time)
    }

    fn formula(&mut self, text: &str, clip: &Clip, prop: Prop, time: f64) -> Result<f64, String> {
        if self.busy.contains(&(clip.id, prop)) {
            return Err(format!("{} of {} depends on itself", prop.label(), clip.name));
        }
        // shortcut: parsed for every value; keep the parsed form if many long formulas get slow.
        let node = parse(text)?;
        self.busy.push((clip.id, prop));
        let v = self.node(&node, clip, prop, time);
        self.busy.pop();
        let v = v?;
        if !v.is_finite() {
            return Err("the result is not a number (a division by zero?)".into());
        }
        let (lo, hi) = prop.range();
        Ok(v.clamp(lo, hi))
    }

    fn node(&mut self, n: &Node, clip: &Clip, prop: Prop, time: f64) -> Result<f64, String> {
        self.steps = self.steps.checked_sub(1).ok_or("the formula takes too many steps")?;
        // Formulas of layers that refer to each other add up.
        if self.depth >= MAX_DEPTH * 5 {
            return Err("the formulas are nested too deeply".into());
        }
        self.depth += 1;
        let v = self.compute(n, clip, prop, time);
        self.depth -= 1;
        v
    }

    fn compute(&mut self, n: &Node, clip: &Clip, prop: Prop, time: f64) -> Result<f64, String> {
        let truth = |b: bool| if b { 1.0 } else { 0.0 };
        Ok(match n {
            Node::Num(v) => *v,
            Node::Var(name) => match *name {
                "value" => clip.param(prop, self.frame(time)),
                "time" => time,
                "frame" => time * self.fps(),
                "local" => time + (clip.source_in - clip.start) as f64 / self.fps(),
                "duration" => clip.duration as f64 / self.fps(),
                "fps" => self.fps(),
                "width" => self.seq.width as f64,
                "height" => self.seq.height as f64,
                "loudness" => self.sound(time).loudness as f64,
                "bass" => self.sound(time).bass() as f64,
                "mids" => self.sound(time).mids() as f64,
                "treble" => self.sound(time).treble() as f64,
                "beat" => self.sound(time).beat as f64,
                _ => std::f64::consts::PI,
            },
            Node::Prop(of, p) => {
                let seq = self.seq;
                let other = match of {
                    Of::This => clip,
                    Of::Parent => seq.parent_of(clip).ok_or("this layer has no parent")?,
                    Of::Layer(name) => seq
                        .layer_named(name, self.frame(time))
                        .ok_or_else(|| format!("there is no layer \"{name}\""))?,
                };
                // Of several masks a formula reads the first, or the one it belongs to.
                let same = matches!(of, Of::This) && Prop::MASK.contains(&prop);
                if Prop::MASK.contains(p) && !same {
                    self.param(&other.with_mask(0), *p, time)?
                } else {
                    self.param(other, *p, time)?
                }
            }
            Node::Neg(a) => -self.node(a, clip, prop, time)?,
            Node::Not(a) => truth(self.node(a, clip, prop, time)? == 0.0),
            Node::Bin(op, a, b) => {
                let a = self.node(a, clip, prop, time)?;
                match *op {
                    "&&" if a == 0.0 => return Ok(0.0),
                    "||" if a != 0.0 => return Ok(1.0),
                    _ => {}
                }
                let b = self.node(b, clip, prop, time)?;
                match *op {
                    "+" => a + b,
                    "-" => a - b,
                    "*" => a * b,
                    "/" => a / b,
                    "%" => a.rem_euclid(b),
                    "^" => a.powf(b),
                    "<" => truth(a < b),
                    "<=" => truth(a <= b),
                    ">" => truth(a > b),
                    ">=" => truth(a >= b),
                    "==" => truth(a == b),
                    "!=" => truth(a != b),
                    _ => truth(b != 0.0),
                }
            }
            Node::Call(name, args) => self.call(name, args, clip, prop, time)?,
        })
    }

    fn call(&mut self, name: &str, args: &[Node], clip: &Clip, prop: Prop, time: f64) -> Result<f64, String> {
        // These decide themselves what is computed, and when.
        match name {
            "if" => {
                let yes = self.node(&args[0], clip, prop, time)? != 0.0;
                return self.node(&args[if yes { 1 } else { 2 }], clip, prop, time);
            }
            "at" => {
                let t = self.node(&args[0], clip, prop, time)?;
                return self.node(&args[1], clip, prop, t);
            }
            "average" => {
                const SAMPLES: u32 = 16;
                let span = self.node(&args[0], clip, prop, time)?;
                let mut sum = 0.0;
                for i in 0..SAMPLES {
                    let t = time - span * i as f64 / (SAMPLES - 1) as f64;
                    sum += self.node(&args[1], clip, prop, t)?;
                }
                return Ok(sum / SAMPLES as f64);
            }
            _ => {}
        }
        let mut v = [0.0; 5];
        for (v, a) in v.iter_mut().zip(args) {
            *v = self.node(a, clip, prop, time)?;
        }
        let [a, b, c, d, e] = v;
        let or = |i: usize, default: f64| if args.len() > i { v[i] } else { default };
        let fps = self.fps();
        // The parameter without its formula, at a time of the layer's content.
        let keyed = |local: f64| clip.param(prop, self.frame(local) - clip.source_in + clip.start);
        let local = time + (clip.source_in - clip.start) as f64 / fps;
        let first = clip.params.get(prop).keys.first().map_or(0.0, |k| k.frame as f64 / fps);
        let tau = std::f64::consts::TAU;
        Ok(match name {
            // X and Y with the same seed must not move along a line, so the parameter counts as well.
            "wiggle" => keyed(local) + b * noise(time * a, c + prop as usize as f64 * 101.0),
            "osc" => keyed(local) + b * (time * a * tau).sin(),
            "loop" if a > 0.0 => keyed(first + (local - first).rem_euclid(a)),
            "pingpong" if a > 0.0 => keyed(first + a - ((local - first).rem_euclid(2.0 * a) - a).abs()),
            "loop" | "pingpong" => return Err("a loop needs a length above 0 seconds".into()),
            "keys" => keyed(a),
            "spring" if a <= 0.0 => 0.0,
            "spring" => 1.0 - (-or(2, 4.0) * a).exp() * (a * or(1, 2.0) * tau).cos(),
            "bounce" => bounce(a),
            "band" => match self.sound(time).bands.get((a.round() - 1.0).max(-1.0) as usize) {
                Some(v) if a >= 0.5 => *v as f64,
                _ => return Err("the bands are 1 to 16".into()),
            },
            "noise" => noise(a, b),
            "random" => random(a.to_bits()),
            "lerp" => a + (b - a) * c,
            "smooth" => {
                let t = ((c - a) / (b - a)).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            }
            "remap" => d + (a - b) / (c - b) * (e - d),
            "clamp" => a.max(b).min(c),
            "min" => a.min(b),
            "max" => a.max(b),
            "abs" => a.abs(),
            "sign" if a == 0.0 => 0.0,
            "sign" => a.signum(),
            "floor" => a.floor(),
            "ceil" => a.ceil(),
            "round" => a.round(),
            "fract" => a - a.floor(),
            "sqrt" => a.sqrt(),
            "exp" => a.exp(),
            "ln" => a.ln(),
            "sin" => a.sin(),
            "cos" => a.cos(),
            "tan" => a.tan(),
            "atan2" => a.atan2(b),
            "degrees" => a.to_degrees(),
            _ => return Err(format!("there is no function \"{name}\"")),
        })
    }
}

impl Sequence {
    /// The layer called `name` (its track's name, or the clip's own): the clip at `frame`, else the first.
    pub fn layer_named(&self, name: &str, frame: i64) -> Option<&Clip> {
        let pick = |of: &dyn Fn(&crate::Track, &Clip) -> bool| {
            let all = || self.tracks.iter().flat_map(|t| t.clips.iter().map(move |c| (t, c)));
            let mut found = all().filter(|(t, c)| of(t, c)).map(|(_, c)| c);
            let first = found.next()?;
            Some(
                std::iter::once(first)
                    .chain(found)
                    .find(|c| c.contains(frame))
                    .unwrap_or(first),
            )
        };
        pick(&|t, _| t.name == name).or_else(|| pick(&|_, c| c.name == name))
    }

    /// What the formula `text` gives for `prop` of `clip` at sequence frame `frame`.
    pub fn eval_expr(&self, clip: &Clip, prop: Prop, text: &str, frame: i64) -> Result<f64, String> {
        let time = frame as f64 / self.rate.to_f64();
        let mut e = Eval {
            seq: self,
            busy: Vec::new(),
            steps: MAX_STEPS,
            depth: 0,
        };
        e.formula(text, clip, prop, time)
    }

    /// Value of `prop` at sequence frame `frame` as drawn and heard: keyframes, then the formula. A formula that
    /// fails (say, because its layer was deleted) leaves the keyframed value.
    pub fn param(&self, clip: &Clip, prop: Prop, frame: i64) -> f64 {
        match &clip.params.get(prop).expr {
            None => clip.param(prop, frame),
            Some(text) => self
                .eval_expr(clip, prop, text, frame)
                .unwrap_or_else(|_| clip.param(prop, frame)),
        }
    }

    /// What is cut off the picture at sequence frame `frame`, as shares of its size (0..1): left, top, right, bottom.
    /// `None` when the clip is not cropped at any time.
    pub fn crop_at(&self, clip: &Clip, frame: i64) -> Option<[f64; 4]> {
        let used = Prop::CROP.iter().any(|p| !clip.params.get(*p).is_zero());
        used.then(|| Prop::CROP.map(|p| self.param(clip, p, frame) / 100.0))
    }

    /// All masks of the clip as drawn at sequence frame `frame`, in order.
    pub fn masks_at(&self, clip: &Clip, frame: i64) -> Vec<(crate::MaskOp, Mask)> {
        let one = |i| {
            let c = clip.with_mask(i);
            Some((c.masks.op, self.mask_at(&c, frame)?))
        };
        (0..clip.mask_count()).filter_map(one).collect()
    }

    /// The clip's (edited) shape mask as drawn at sequence frame `frame`.
    pub fn mask_at(&self, clip: &Clip, frame: i64) -> Option<Mask> {
        let mut m = clip.mask_at(clip.source_frame(frame))?;
        for prop in Prop::MASK {
            if clip.params.get(prop).expr.is_some()
                && let Some(v) = mask_field(&mut m, prop)
            {
                *v = self.param(clip, prop, frame) as f32;
            }
        }
        Some(m.clamped())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EditCommand, EditError, Editor, TrackKind};
    use yarumi_core::{AssetId, FrameRate};

    /// Two layers of 100 frames at 10 fps, "A" and "B".
    fn comp() -> (Editor, Vec<ClipId>) {
        let mut s = Sequence::composition("C", FrameRate::fps(10), 640, 360, 100);
        let mut ids = Vec::new();
        for n in ["A", "B"] {
            let id = s.push_track(TrackKind::Video);
            let t = s.track_index(id).unwrap();
            s.tracks[t].name = n.into();
            let c = Clip::new(AssetId::new(), n, 0, 100, None);
            ids.push(c.id);
            s.tracks[t].clips.push(c);
        }
        (Editor::new(s), ids)
    }

    fn set(ed: &mut Editor, clip: ClipId, prop: Prop, text: &str) {
        let expr = Some(text.to_string());
        ed.execute(EditCommand::SetExpr { clip, prop, expr }).unwrap();
    }

    #[test]
    fn formulas_compute() {
        let (ed, ids) = comp();
        let s = ed.sequence();
        let c = s.clip(ids[0]).unwrap();
        for (text, want) in [
            ("1 + 2 * 3", 7.0),
            ("(1 + 2) * 3 - 4 / 2", 7.0),
            ("10 - 3 - 2", 5.0),
            ("-2 ^ 2", -4.0),
            ("2 ^ 3 ^ 2 / 2", 256.0),
            ("-7 % 5", 3.0),
            ("time * 10 + frame", 40.0),
            ("if(time >= 2 && !(fps == 25), width, height)", 640.0),
            ("clamp(300, 0, 200)", 200.0),
            ("remap(5, 0, 10, 100, 200)", 150.0),
            ("lerp(10, 20, smooth(0, 4, time))", 15.0),
            ("bounce(1) + spring(100)", 2.0),
            ("at(time - 1, frame)", 10.0),
            ("average(1, time)", 1.5),
            ("max(value, 3)", 3.0),
            ("at(10 ^ 300, value) + keys(-10 ^ 300)", 0.0),
        ] {
            let got = s.eval_expr(c, Prop::PosX, text, 20).unwrap();
            assert!((got - want).abs() < 1e-9, "{text}: {got}");
        }
        // Kept in the parameter's range.
        assert_eq!(s.eval_expr(c, Prop::Opacity, "1000", 0), Ok(100.0));
    }

    #[test]
    fn mistakes_are_explained_and_limited() {
        let (ed, ids) = comp();
        let s = ed.sequence();
        let c = s.clip(ids[0]).unwrap();
        for bad in [
            "",
            "1 +",
            "(1",
            "2 3",
            "foo",
            "foo(1)",
            "clamp(1)",
            "this.q",
            "layer(\"A).x",
            "1..2",
            "ü",
            "a = 1",
        ] {
            assert!(check(bad).is_err(), "{bad}");
        }
        assert_eq!(check("1 + foo"), Err("\"foo\" is unknown (character 5)".into()));
        for deep in [
            "(".repeat(900),
            "-".repeat(900),
            "1+".repeat(499) + "1",
            "abs(".repeat(240),
        ] {
            assert!(check(&deep).is_err());
        }
        for bad in ["1 / 0", "sqrt(-1)", "parent.x", "layer(\"nobody\").x", "loop(0)"] {
            assert!(
                check(bad).is_ok() && s.eval_expr(c, Prop::PosX, bad, 0).is_err(),
                "{bad}"
            );
        }
        // A long chain of layers ends in an error, not a crash.
        let mut ed = Editor::new(s.clone());
        for i in 0..400 {
            let mut c = Clip::new(AssetId::new(), format!("L{i}"), 0, 100, None);
            c.params.pos_x.expr = Some(format!("layer(\"L{}\").x + 1", i + 1));
            let items = vec![(TrackKind::Video, format!("L{i}"), c)];
            ed.execute(EditCommand::AddLayers { items, above: None }).unwrap();
        }
        let first = ed.sequence().layer_named("L0", 0).unwrap();
        assert!(ed.sequence().eval_expr(first, Prop::PosY, "this.x", 0).is_err());
        let slow = "average(1, ".repeat(5) + "time" + &")".repeat(5);
        assert!(s.eval_expr(c, Prop::PosX, &slow, 0).unwrap_err().contains("steps"));
    }

    #[test]
    fn layers_refer_to_each_other_but_not_in_circles() {
        let (mut ed, ids) = comp();
        set(&mut ed, ids[0], Prop::PosX, "layer(\"B\").x * 2");
        set(&mut ed, ids[1], Prop::PosX, "time * 100");
        let x = |ed: &Editor, i: usize, f| ed.sequence().param(ed.sequence().clip(ids[i]).unwrap(), Prop::PosX, f);
        assert_eq!((x(&ed, 0, 10), x(&ed, 1, 10)), (200.0, 100.0));
        // The drawn placement follows.
        let a = ed.sequence().clip(ids[0]).unwrap();
        assert_eq!(ed.sequence().placement(a, 5).x, 100.0);
        // A circle leaves both layers where they were.
        set(&mut ed, ids[1], Prop::PosX, "layer(\"A\").x");
        assert_eq!((x(&ed, 0, 10), x(&ed, 1, 10)), (0.0, 0.0));
        let b = ed.sequence().clip(ids[1]).unwrap();
        let e = ed.sequence().eval_expr(b, Prop::PosX, "layer(\"A\").x", 0).unwrap_err();
        assert!(e.contains("depends on itself"), "{e}");
        ed.undo();
        assert_eq!(x(&ed, 0, 10), 200.0);
        let refused = |prop, text: &str| EditCommand::SetExpr {
            clip: ids[0],
            prop,
            expr: Some(text.into()),
        };
        assert!(matches!(
            ed.execute(refused(Prop::PosX, "1 +")),
            Err(EditError::Invalid(_))
        ));
        assert!(matches!(
            ed.execute(refused(Prop::Ramp, "1")),
            Err(EditError::Invalid(_))
        ));
    }

    #[test]
    fn keyframes_loop_and_noise_repeats_exactly() {
        let (mut ed, ids) = comp();
        for (frame, value) in [(10, 0.0), (20, 100.0)] {
            let (clip, prop) = (ids[0], Prop::PosX);
            ed.execute(EditCommand::SetAnimated {
                clip,
                prop,
                frame,
                on: true,
            })
            .unwrap();
            ed.execute(EditCommand::SetParam {
                clip,
                prop,
                frame,
                value,
            })
            .unwrap();
        }
        let at = |ed: &Editor, prop, text: &str, f| {
            let s = ed.sequence();
            s.eval_expr(s.clip(ids[0]).unwrap(), prop, text, f).unwrap()
        };
        for (f, looped, back) in [(15, 50.0, 50.0), (32, 20.0, 80.0 - 60.0), (28, 80.0, 20.0)] {
            assert_eq!(at(&ed, Prop::PosX, "loop(1)", f), looped, "frame {f}");
            assert_eq!(at(&ed, Prop::PosX, "pingpong(1)", f), back, "frame {f}");
        }
        let shake = |prop, seed: u32| -> Vec<f64> {
            let text = format!("wiggle(3, 50, {seed}) - value");
            (0..60).map(|f| at(&ed, prop, &text, f)).collect()
        };
        let a = shake(Prop::PosY, 1);
        assert_eq!(a, shake(Prop::PosY, 1));
        assert!(a.iter().all(|v| v.abs() <= 50.0) && a.iter().any(|v| v.abs() > 10.0));
        assert!(a.windows(2).all(|w| (w[0] - w[1]).abs() < 50.0), "no jumps");
        assert_ne!(a, shake(Prop::PosY, 2));
        assert_ne!(a, shake(Prop::AnchorY, 1));
    }

    #[test]
    fn mask_formulas_reach_the_drawn_mask() {
        let (mut ed, ids) = comp();
        let mask = Some(Mask::new(crate::MaskShape::Rectangle));
        ed.execute(EditCommand::SetMask {
            clips: vec![ids[0]],
            mask,
        })
        .unwrap();
        set(&mut ed, ids[0], Prop::MaskX, "time * 10");
        let s = ed.sequence();
        assert_eq!(s.mask_at(s.clip(ids[0]).unwrap(), 30).unwrap().x, 30.0);
    }
}
