//! SubRip (.srt) and WebVTT (.vtt) subtitles: parsing and writing cues with millisecond times.

/// One subtitle: `[start_ms, end_ms)` and its text (lines joined with `\n`).
#[derive(Debug, Clone, PartialEq)]
pub struct Cue {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

fn parse_time(s: &str) -> Option<i64> {
    // HH:MM:SS,mmm, or MM:SS.mmm as WebVTT allows (either separator is accepted).
    let (hms, ms) = s.trim().split_once([',', '.'])?;
    let parts: Vec<i64> = hms
        .split(':')
        .map(|p| p.trim().parse::<i64>().ok())
        .collect::<Option<_>>()?;
    let (h, m, sec) = match parts[..] {
        [h, m, s] => (h, m, s),
        [m, s] => (0, m, s),
        _ => return None,
    };
    if h < 0 || !(0..60).contains(&m) || !(0..60).contains(&sec) {
        return None;
    }
    let ms: i64 = ms.trim().get(..3.min(ms.trim().len()))?.parse().ok()?;
    Some(((h * 60 + m) * 60 + sec) * 1000 + ms)
}

/// Parses SRT text. Blocks with a bad time line are reported with their line number.
pub fn parse_srt(text: &str) -> Result<Vec<Cue>, String> {
    parse(text, false)
}

/// Parses WebVTT text: the `WEBVTT` header is required; NOTE, STYLE and REGION blocks, cue identifiers
/// and cue settings are skipped. Inline tags are kept as text.
pub fn parse_vtt(text: &str) -> Result<Vec<Cue>, String> {
    let body = text.trim_start_matches('\u{feff}');
    if !body.starts_with("WEBVTT") {
        return Err("line 1: a WebVTT file starts with \"WEBVTT\"".into());
    }
    parse(body, true)
}

fn parse(text: &str, vtt: bool) -> Result<Vec<Cue>, String> {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut cues = Vec::new();
    let mut line_no = 1;
    for block in text.split("\n\n") {
        let lines: Vec<&str> = block.lines().collect();
        let first = line_no;
        line_no += lines.len() + 1;
        if vtt
            && lines
                .first()
                .is_some_and(|l| l.starts_with("NOTE") || l.starts_with("STYLE") || l.starts_with("REGION"))
        {
            continue;
        }
        let Some(t) = lines.iter().position(|l| l.contains("-->")) else {
            if vtt {
                continue; // header, NOTE, STYLE, REGION
            }
            if lines
                .iter()
                .any(|l| !l.trim().is_empty() && l.trim().parse::<u64>().is_err())
            {
                return Err(format!(
                    "line {first}: expected a time line (00:00:01,000 --> 00:00:02,000)"
                ));
            }
            continue;
        };
        let (a, b) = lines[t].split_once("-->").expect("checked above");
        let b = b.split_whitespace().next().unwrap_or(""); // drop position hints after the end time
        let (Some(start_ms), Some(end_ms)) = (parse_time(a), parse_time(b)) else {
            return Err(format!("line {}: bad time line \"{}\"", first + t, lines[t]));
        };
        if end_ms <= start_ms {
            return Err(format!("line {}: cue ends before it starts", first + t));
        }
        let text = lines[t + 1..].join("\n").trim().to_string();
        if !text.is_empty() {
            cues.push(Cue { start_ms, end_ms, text });
        }
    }
    cues.sort_by_key(|c| c.start_ms);
    Ok(cues)
}

/// WebVTT text for `cues`.
pub fn write_vtt(cues: &[Cue]) -> String {
    let t = |ms: i64| {
        format!(
            "{:02}:{:02}:{:02}.{:03}",
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1000 % 60,
            ms % 1000
        )
    };
    let mut out = String::from("WEBVTT\n");
    for c in cues {
        // A blank line would end the cue early; "-->" inside text would start a new one.
        let text = c
            .text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n")
            .replace("-->", "->");
        out += &format!("\n{} --> {}\n{}\n", t(c.start_ms), t(c.end_ms), text);
    }
    out
}

pub fn write_srt(cues: &[Cue]) -> String {
    let t = |ms: i64| {
        format!(
            "{:02}:{:02}:{:02},{:03}",
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1000 % 60,
            ms % 1000
        )
    };
    cues.iter()
        .enumerate()
        .map(|(i, c)| format!("{}\n{} --> {}\n{}\n", i + 1, t(c.start_ms), t(c.end_ms), c.text))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_round_trips() {
        let src = "\u{feff}1\r\n00:00:01,000 --> 00:00:02,500\r\nHello\r\nworld\r\n\r\n2\r\n01:02:03.004 --> 01:02:04,000 X1:10\r\nBye\r\n";
        let cues = parse_srt(src).unwrap();
        assert_eq!(
            cues,
            [
                Cue {
                    start_ms: 1000,
                    end_ms: 2500,
                    text: "Hello\nworld".into()
                },
                Cue {
                    start_ms: 3_723_004,
                    end_ms: 3_724_000,
                    text: "Bye".into()
                },
            ]
        );
        assert_eq!(parse_srt(&write_srt(&cues)).unwrap(), cues);
        assert!(write_srt(&cues).starts_with("1\n00:00:01,000 --> 00:00:02,500\nHello\nworld\n"));
    }

    #[test]
    fn reports_bad_input() {
        assert!(parse_srt("1\n00:00:01 --> 00:00:02\nx").unwrap_err().contains("line 2"));
        assert!(
            parse_srt("1\n00:00:03,000 --> 00:00:02,000\nx")
                .unwrap_err()
                .contains("ends before")
        );
        assert!(parse_srt("just some prose").is_err());
        assert_eq!(parse_srt("").unwrap(), []);
    }

    #[test]
    fn webvtt_reads_and_writes() {
        let src = "WEBVTT - demo\n\nNOTE a comment\n\nSTYLE\n::cue { color: red }\n\nintro\n00:01.500 --> 00:02.000 align:start\nHi <b>there</b>\n\n01:00:00.000 --> 01:00:01.250\nLast\n";
        let cues = parse_vtt(src).unwrap();
        assert_eq!(
            cues,
            [
                Cue {
                    start_ms: 1500,
                    end_ms: 2000,
                    text: "Hi <b>there</b>".into()
                },
                Cue {
                    start_ms: 3_600_000,
                    end_ms: 3_601_250,
                    text: "Last".into()
                },
            ]
        );
        let out = write_vtt(&cues);
        assert!(out.starts_with("WEBVTT\n\n00:00:01.500 --> 00:00:02.000\nHi"));
        assert_eq!(parse_vtt(&out).unwrap(), cues);
        assert!(
            parse_vtt("1\n00:00:01,000 --> 00:00:02,000\nx")
                .unwrap_err()
                .contains("WEBVTT")
        );
        // Text that would break the format is made safe.
        let odd = [Cue {
            start_ms: 0,
            end_ms: 1000,
            text: "a\n\nb --> c".into(),
        }];
        assert_eq!(parse_vtt(&write_vtt(&odd)).unwrap()[0].text, "a\nb -> c");
    }
}
