//! Advanced SubStation Alpha (.ass / .ssa) subtitles. Import reads the dialogue text and times and each
//! line's style (font, size, colour, bold, alignment; override tags are dropped); export writes one style
//! per distinct title look.

use crate::model::{TextAlign, TextStyle};
use crate::srt::Cue;

/// Parses the `[Events]` section: `Dialogue:` lines laid out by its `Format:` line.
pub fn parse_ass(text: &str) -> Result<Vec<Cue>, String> {
    Ok(parse_ass_styled(text)?.into_iter().map(|(c, _)| c).collect())
}

/// Like `parse_ass`, with each line's style when its `Style` names one in the styles section. The style's
/// size is in percent of the frame height at 100 % scale (`PlayResY` is the reference, 288 when absent).
pub fn parse_ass_styled(text: &str) -> Result<Vec<(Cue, Option<TextStyle>)>, String> {
    let text = text.trim_start_matches('\u{feff}');
    let mut section = String::new();
    let mut format: Option<Vec<String>> = None;
    let mut style_format: Option<Vec<String>> = None;
    let mut styles: Vec<(String, TextStyle)> = Vec::new();
    let mut play_res_y = 288.0;
    let mut cues = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        let line = line.trim();
        if line.starts_with('[') {
            section = line.to_ascii_lowercase();
            continue;
        }
        if section == "[script info]" {
            if let Some(v) = line.strip_prefix("PlayResY:") {
                play_res_y = v.trim().parse::<f64>().ok().filter(|v| *v > 0.0).unwrap_or(play_res_y);
            }
            continue;
        }
        if section == "[v4+ styles]" || section == "[v4 styles]" {
            if let Some(f) = line.strip_prefix("Format:") {
                style_format = Some(f.split(',').map(|s| s.trim().to_ascii_lowercase()).collect());
            } else if let (Some(body), Some(f)) = (line.strip_prefix("Style:"), &style_format)
                && let Some(s) = style(body, f, play_res_y, section == "[v4 styles]")
            {
                styles.push(s);
            }
            continue;
        }
        if section != "[events]" {
            continue;
        }
        if let Some(f) = line.strip_prefix("Format:") {
            format = Some(f.split(',').map(|s| s.trim().to_ascii_lowercase()).collect());
            continue;
        }
        let Some(body) = line.strip_prefix("Dialogue:") else {
            continue;
        };
        let f = format
            .as_ref()
            .ok_or(format!("line {n}: Dialogue before the [Events] Format line"))?;
        let col = |name: &str| f.iter().position(|c| c == name);
        let (Some(s), Some(e), Some(t)) = (col("start"), col("end"), col("text")) else {
            return Err(format!("line {n}: the Format line lacks Start, End or Text"));
        };
        // Text is the last column and may itself contain commas.
        let fields: Vec<&str> = body.splitn(f.len(), ',').collect();
        if fields.len() != f.len() || t != f.len() - 1 {
            return Err(format!("line {n}: expected {} fields", f.len()));
        }
        let (Some(start_ms), Some(end_ms)) = (time(fields[s]), time(fields[e])) else {
            return Err(format!("line {n}: bad time"));
        };
        if end_ms <= start_ms {
            continue; // zero-length events are common in karaoke files; nothing to show
        }
        let text = plain(fields[t]);
        if !text.trim().is_empty() {
            let named = col("style").map(|k| fields[k].trim().trim_start_matches('*'));
            let style = named.and_then(|name| styles.iter().find(|(s, _)| s.eq_ignore_ascii_case(name)));
            cues.push((
                Cue {
                    start_ms,
                    end_ms,
                    text: text.trim().to_string(),
                },
                style.map(|(_, s)| s.clone()),
            ));
        }
    }
    if format.is_none() {
        return Err("no [Events] section with a Format line".into());
    }
    cues.sort_by_key(|(c, _)| c.start_ms);
    Ok(cues)
}

/// One `Style:` line as (name, style). `legacy` is the SSA (v4) alignment numbering.
fn style(body: &str, f: &[String], play_res_y: f64, legacy: bool) -> Option<(String, TextStyle)> {
    let fields: Vec<&str> = body.splitn(f.len(), ',').map(str::trim).collect();
    let get = |name: &str| f.iter().position(|c| c == name).and_then(|i| fields.get(i).copied());
    let name = get("name")?.to_string();
    let mut s = TextStyle::default();
    if let Some(font) = get("fontname") {
        s.font = font.to_string();
    }
    if let Some(size) = get("fontsize").and_then(|v| v.parse::<f64>().ok()) {
        let (lo, hi) = TextStyle::SIZE_RANGE;
        s.size = (size / play_res_y * 100.0).clamp(lo, hi);
    }
    if let Some(c) = get("primarycolour").and_then(colour) {
        s.color = c;
    }
    if let Some(b) = get("bold") {
        s.bold = b != "0";
    }
    if let Some(a) = get("alignment").and_then(|v| v.parse::<u32>().ok()) {
        let column = if legacy {
            (a & 3).max(1) - 1
        } else {
            (a.clamp(1, 9) - 1) % 3
        };
        s.align = [TextAlign::Left, TextAlign::Center, TextAlign::Right][column as usize];
    }
    Some((name, s))
}

/// `&HAABBGGRR` (alpha 0 = opaque; `&H` optional, also decimal) as RGBA.
fn colour(v: &str) -> Option<[u8; 4]> {
    let v = v.trim().trim_end_matches('&');
    let n = match v.strip_prefix("&H").or_else(|| v.strip_prefix("&h")) {
        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
        None => v.parse::<i64>().ok()? as u32,
    };
    let [rr, gg, bb, aa] = n.to_le_bytes();
    Some([rr, gg, bb, 255 - aa])
}

/// `H:MM:SS.cc` (centiseconds; other fraction lengths are read as decimals).
fn time(s: &str) -> Option<i64> {
    let (hms, frac) = s.trim().split_once('.')?;
    let p: Vec<i64> = hms.split(':').map(|v| v.parse().ok()).collect::<Option<_>>()?;
    let [h, m, sec] = p[..] else { return None };
    let frac = &frac[..frac.len().min(3)];
    let ms = frac.parse::<i64>().ok()? * 10i64.pow(3 - frac.len() as u32);
    (h >= 0 && (0..60).contains(&m) && (0..60).contains(&sec)).then_some(((h * 60 + m) * 60 + sec) * 1000 + ms)
}

/// Dialogue text without `{…}` override blocks; `\N` / `\n` become line breaks, `\h` a space.
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for ch in s.chars() {
        match ch {
            '{' => depth += 1,
            '}' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out.replace("\\N", "\n").replace("\\n", "\n").replace("\\h", " ")
}

/// One subtitle with the look of the title clip it came from; `scale` is the clip's scale in percent.
#[derive(Debug, Clone, PartialEq)]
pub struct AssLine {
    pub cue: Cue,
    pub style: TextStyle,
    pub scale: f64,
}

/// ASS script for a `width`×`height` video. Lines sit at the bottom with their font, weight, size,
/// colour and alignment; the clips' positions are not carried over.
pub fn write_ass(lines: &[AssLine], width: u32, height: u32) -> String {
    let t = |ms: i64| {
        let cs = (ms + 5) / 10;
        format!(
            "{}:{:02}:{:02}.{:02}",
            cs / 360_000,
            cs / 6000 % 60,
            cs / 100 % 60,
            cs % 100
        )
    };
    let mut styles: Vec<String> = Vec::new();
    let mut events = String::new();
    for l in lines {
        let s = &l.style;
        let font = if s.font.is_empty() { "Arial" } else { s.font.as_str() };
        let size = (s.size / 100.0 * l.scale / 100.0 * height as f64).round().max(1.0);
        let [r, g, b, a] = s.color;
        let align = match s.align {
            TextAlign::Left => 1,
            TextAlign::Center => 2,
            TextAlign::Right => 3,
        };
        let def = format!(
            "{},{size},&H{:02X}{b:02X}{g:02X}{r:02X},&H000000FF,&H00000000,&H80000000,{},0,0,0,100,100,0,0,1,0,0,{align},20,20,{},1",
            font.replace(',', " "),
            255 - a,
            if s.bold { -1 } else { 0 },
            height / 20
        );
        let k = styles.iter().position(|d| *d == def).unwrap_or_else(|| {
            styles.push(def);
            styles.len() - 1
        });
        let text = l.cue.text.replace('{', "(").replace('}', ")").replace('\n', "\\N");
        events += &format!(
            "Dialogue: 0,{},{},Y{},,0,0,0,,{text}\n",
            t(l.cue.start_ms),
            t(l.cue.end_ms),
            k + 1
        );
    }
    let mut out = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {width}\nPlayResY: {height}\nScaledBorderAndShadow: yes\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
    );
    for (i, d) in styles.iter().enumerate() {
        out += &format!("Style: Y{},{d}\n", i + 1);
    }
    out += "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    out + &events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_dialogue_and_round_trips_written_files() {
        let src = "\u{feff}[Script Info]\nTitle: x\n\n[V4+ Styles]\nFormat: Name, Fontname\nStyle: Default,Arial\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nComment: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,ignored\nDialogue: 0,0:00:03.50,0:00:05.00,Default,,0,0,0,,Second\nDialogue: 0,0:00:01.00,0:00:02.25,Default,,0,0,0,,{\\b1}Hello,{\\i1} world\\Nnext\\hline\n";
        let cues = parse_ass(src).unwrap();
        assert_eq!(
            cues,
            [
                Cue {
                    start_ms: 1000,
                    end_ms: 2250,
                    text: "Hello, world\nnext line".into()
                },
                Cue {
                    start_ms: 3500,
                    end_ms: 5000,
                    text: "Second".into()
                },
            ]
        );
        assert!(parse_ass("[Script Info]\n").unwrap_err().contains("[Events]"));
        assert!(
            parse_ass("[Events]\nFormat: Start, End, Text\nDialogue: x,0:00:01.00,a\n")
                .unwrap_err()
                .contains("line 3")
        );

        let style = TextStyle {
            font: "Inter".into(),
            bold: true,
            size: 10.0,
            color: [0x8B, 0x5C, 0xF6, 255],
            align: TextAlign::Left,
        };
        let lines: Vec<AssLine> = cues
            .iter()
            .map(|c| AssLine {
                cue: c.clone(),
                style: style.clone(),
                scale: 50.0,
            })
            .collect();
        let out = write_ass(&lines, 1920, 1080);
        // One shared style: 10 % of 1080 at 50 % scale = 54 px, colour as &HAABBGGRR, bold, bottom left.
        assert!(out.contains("Style: Y1,Inter,54,&H00F65C8B,&H000000FF,&H00000000,&H80000000,-1,"));
        assert!(out.contains(",1,20,20,54,1\n"));
        assert!(!out.contains("Style: Y2"));
        assert!(out.contains("Dialogue: 0,0:00:01.00,0:00:02.25,Y1,,0,0,0,,Hello, world\\Nnext line\n"));
        assert_eq!(parse_ass(&out).unwrap(), cues);
        // Styles come back: size relative to PlayResY (54 px of 1080 = 5 %), colour, bold, alignment.
        let styled = parse_ass_styled(&out).unwrap();
        assert_eq!(
            styled[0].1,
            Some(TextStyle {
                size: 5.0,
                ..style.clone()
            })
        );
        let ssa = "[Script Info]\nPlayResY: 480\n[V4 Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, Bold, Alignment\nStyle: Big,Georgia,48,&H0000FF,-1,3\n[Events]\nFormat: Marked, Start, End, Style, Text\nDialogue: Marked=0,0:00:00.00,0:00:01.00,*Big,Hi\nDialogue: Marked=0,0:00:01.00,0:00:02.00,Missing,Plain\n";
        let styled = parse_ass_styled(ssa).unwrap();
        let s = styled[0].1.clone().unwrap();
        assert_eq!(
            (s.font.as_str(), s.size, s.color, s.bold, s.align),
            ("Georgia", 10.0, [255, 0, 0, 255], true, TextAlign::Right)
        );
        assert_eq!(styled[1].1, None);
    }
}
