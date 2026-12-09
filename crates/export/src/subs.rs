//! Soft subtitle tracks in exported files. Cues are written as packets directly (text subtitles need no
//! encoding beyond their container framing): mov_text in MP4/MOV, styled ASS in Matroska (each title's
//! font, weight, size, colour and alignment), WebVTT in WebM.

use ffmpeg_next::codec::Id;
use std::path::Path;

/// Subtitle codec for the container chosen by `path`'s extension, or why it cannot carry one.
pub fn codec_for(path: &Path) -> Result<Id, String> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mp4" | "m4v" | "mov" => Ok(Id::MOV_TEXT),
        "mkv" => Ok(Id::ASS),
        "webm" => Ok(Id::WEBVTT),
        other => Err(format!(
            "a .{other} file cannot carry a subtitle track; use .mp4, .mov, .mkv or .webm, or export an .srt / .vtt file"
        )),
    }
}

/// The 3GPP timed-text sample description FFmpeg's mov_text encoder writes for its default style:
/// centred at the bottom, white 18 px text, transparent background, one font ("Serif").
pub fn mov_text_extradata() -> Vec<u8> {
    let mut d = vec![0, 0, 0, 0]; // display flags
    d.extend([1, 0xff]); // horizontal centre, vertical bottom
    d.extend([0, 0, 0, 0]); // background RGBA
    d.extend([0; 8]); // default text box
    d.extend([0, 0, 0, 0, 0, 1, 0, 18, 0xff, 0xff, 0xff, 0xff]); // style: chars 0..0, font 1, plain, 18, white
    d.extend(18u32.to_be_bytes());
    d.extend(b"ftab");
    d.extend([0, 1, 0, 1, 5]);
    d.extend(b"Serif");
    d
}

/// Matroska ASS track: the script header (codec private data) and one packet payload per line, in
/// FFmpeg's `ReadOrder,Layer,Style,Name,MarginL,MarginR,MarginV,Effect,Text` form.
pub fn ass_track(lines: &[yarumi_timeline::AssLine], width: u32, height: u32) -> (String, Vec<String>) {
    let script = yarumi_timeline::write_ass(lines, width, height);
    let split = script.find("Dialogue: ").unwrap_or(script.len());
    let (header, events) = script.split_at(split);
    let packets = events
        .lines()
        .enumerate()
        .map(|(i, l)| {
            // "Dialogue: Layer,Start,End,Rest" → "ReadOrder,Layer,Rest"
            let f: Vec<&str> = l.trim_start_matches("Dialogue: ").splitn(4, ',').collect();
            format!("{i},{},{}", f[0], f[3])
        })
        .collect();
    (header.to_string(), packets)
}

/// Packet payload for one cue's text.
pub fn payload(codec: Id, text: &str) -> Vec<u8> {
    match codec {
        // 16-bit length, then UTF-8 text (no style boxes).
        Id::MOV_TEXT => {
            let t = &text.as_bytes()[..text.len().min(u16::MAX as usize)];
            let mut v = (t.len() as u16).to_be_bytes().to_vec();
            v.extend(t);
            v
        }
        _ => text.as_bytes().to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codecs_and_framing() {
        assert_eq!(codec_for(Path::new("a.MP4")), Ok(Id::MOV_TEXT));
        assert_eq!(codec_for(Path::new("a.mkv")), Ok(Id::ASS));
        assert_eq!(codec_for(Path::new("a.webm")), Ok(Id::WEBVTT));
        assert!(codec_for(Path::new("a.avi")).unwrap_err().contains(".avi"));
        assert_eq!(mov_text_extradata().len(), 48);
        assert_eq!(payload(Id::MOV_TEXT, "Hi"), [0, 2, b'H', b'i']);
        assert_eq!(payload(Id::SUBRIP, "Hi"), b"Hi");
        let line = |ms, text: &str| yarumi_timeline::AssLine {
            cue: yarumi_timeline::Cue {
                start_ms: ms,
                end_ms: ms + 500,
                text: text.into(),
            },
            style: Default::default(),
            scale: 100.0,
        };
        let (header, packets) = ass_track(&[line(0, "a, b"), line(900, "c")], 640, 360);
        assert!(header.starts_with("[Script Info]") && header.ends_with("Effect, Text\n"));
        assert!(header.contains("Style: Y1,Arial,36,"));
        assert_eq!(packets, ["0,0,Y1,,0,0,0,,a, b", "1,0,Y1,,0,0,0,,c"]);
    }
}
