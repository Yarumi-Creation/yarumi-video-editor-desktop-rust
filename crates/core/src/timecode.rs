use crate::FrameRate;

/// SMPTE timecode `HH:MM:SS:FF` (drop-frame `HH:MM:SS;FF` for 29.97/59.94).
pub fn format_timecode(frame: i64, rate: FrameRate) -> String {
    let neg = frame < 0;
    let mut f = frame.abs();
    let base = rate.timecode_base().max(1);
    let drop = rate.is_drop_frame_rate();
    if drop {
        // Standard drop-frame: skip `d` frame numbers each minute except every tenth minute.
        let d = base / 15; // 2 for 30, 4 for 60
        let per_10min = base * 600 - d * 9;
        let per_min = base * 60 - d;
        let tens = f / per_10min;
        let rem = f % per_10min;
        f += d * 9 * tens;
        if rem > d {
            f += d * ((rem - d) / per_min);
        }
    }
    let ff = f % base;
    let total_s = f / base;
    let sep = if drop { ';' } else { ':' };
    format!(
        "{}{:02}:{:02}:{:02}{}{:02}",
        if neg { "-" } else { "" },
        total_s / 3600,
        (total_s / 60) % 60,
        total_s % 60,
        sep,
        ff
    )
}

/// Parses `HH:MM:SS:FF` / `HH:MM:SS;FF`, or a bare frame count.
pub fn parse_timecode(s: &str, rate: FrameRate) -> Option<i64> {
    let s = s.trim();
    if let Ok(n) = s.parse::<i64>() {
        return Some(n);
    }
    let parts: Vec<i64> = s
        .split([':', ';', '.'])
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let [h, m, sec, ff] = parts[..] else {
        return None;
    };
    let base = rate.timecode_base();
    if m >= 60 || sec >= 60 || ff >= base || h < 0 || m < 0 || sec < 0 || ff < 0 {
        return None;
    }
    let mut frames = ((h * 60 + m) * 60 + sec) * base + ff;
    if rate.is_drop_frame_rate() {
        let d = base / 15;
        let total_min = h * 60 + m;
        frames -= d * (total_min - total_min / 10);
    }
    Some(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_drop() {
        let r = FrameRate::fps(25);
        assert_eq!(format_timecode(0, r), "00:00:00:00");
        assert_eq!(format_timecode(25 * 3661 + 3, r), "01:01:01:03");
        assert_eq!(format_timecode(-1, r), "-00:00:00:01");
        assert_eq!(parse_timecode("01:01:01:03", r), Some(25 * 3661 + 3));
        assert_eq!(parse_timecode("00:00:00:25", r), None);
    }

    #[test]
    fn drop_frame_2997() {
        let r = FrameRate::ntsc(30);
        assert_eq!(format_timecode(1799, r), "00:00:59;29");
        assert_eq!(format_timecode(1800, r), "00:01:00;02");
        assert_eq!(format_timecode(17982, r), "00:10:00;00");
        assert_eq!(format_timecode(107_892, r), "01:00:00;00");
        for f in [0, 1799, 1800, 17981, 17982, 107_892, 123_456] {
            assert_eq!(parse_timecode(&format_timecode(f, r), r), Some(f), "frame {f}");
        }
    }

    #[test]
    fn drop_frame_5994() {
        let r = FrameRate::ntsc(60);
        assert_eq!(format_timecode(3600, r), "00:01:00;04");
        assert_eq!(parse_timecode("00:01:00;04", r), Some(3600));
    }
}
