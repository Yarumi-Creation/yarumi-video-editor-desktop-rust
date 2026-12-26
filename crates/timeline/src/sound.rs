//! What was measured in a clip's sound, for formulas and spectrum layers. It is kept in the project by time in the
//! media, so cuts, speed and reversing need no new measurement, and preview and export read the same numbers.

use crate::model::Sequence;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Frequency bands, from low to high.
pub const BANDS: usize = 16;
/// Numbers for one moment: loudness, beat, then the bands.
const WIDTH: usize = BANDS + 2;

/// Everything about one moment, each 0..1 of the loudest moment.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Levels {
    pub loudness: f32,
    /// 1 at a hit (a sudden rise), then fading.
    pub beat: f32,
    pub bands: [f32; BANDS],
}

impl Levels {
    pub fn bass(&self) -> f32 {
        self.top(0, 5)
    }

    pub fn mids(&self) -> f32 {
        self.top(5, 12)
    }

    pub fn treble(&self) -> f32 {
        self.top(12, BANDS)
    }

    fn top(&self, from: usize, to: usize) -> f32 {
        self.bands[from..to].iter().copied().fold(0.0, f32::max)
    }

    fn map2(self, o: Self, f: impl Fn(f32, f32) -> f32) -> Self {
        Self {
            loudness: f(self.loudness, o.loudness),
            beat: f(self.beat, o.beat),
            bands: std::array::from_fn(|i| f(self.bands[i], o.bands[i])),
        }
    }
}

/// Levels at `Sound::RATE` moments a second, from the start of the media. Saved as hexadecimal digits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Sound(Arc<[[u8; WIDTH]]>);

impl Sound {
    pub const RATE: u32 = 30;
    /// Longest stretch of media measured, in seconds; it bounds the size of the project file.
    pub const MAX_SECONDS: u32 = 30 * 60;
    const MAX_LEN: usize = (Self::RATE * Self::MAX_SECONDS) as usize + 1;

    pub fn new(levels: &[Levels]) -> Self {
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let row = |l: &Levels| {
            std::array::from_fn(|i| match i {
                0 => byte(l.loudness),
                1 => byte(l.beat),
                _ => byte(l.bands[i - 2]),
            })
        };
        Self(levels.iter().take(Self::MAX_LEN).map(row).collect())
    }

    pub fn seconds(&self) -> f64 {
        self.0.len() as f64 / Self::RATE as f64
    }

    /// Levels `t` seconds into the media, silent outside what was measured.
    pub fn at(&self, t: f64) -> Levels {
        let x = t * Self::RATE as f64;
        let i = x.floor();
        let row = |i: f64| {
            let row = (i >= 0.0).then(|| self.0.get(i as usize)).flatten();
            row.map_or_else(Levels::default, |r| Levels {
                loudness: r[0] as f32 / 255.0,
                beat: r[1] as f32 / 255.0,
                bands: std::array::from_fn(|b| r[b + 2] as f32 / 255.0),
            })
        };
        let f = (x - i) as f32;
        row(i).map2(row(i + 1.0), |a, b| a + (b - a) * f)
    }
}

impl From<Sound> for String {
    fn from(s: Sound) -> Self {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let bytes = s.0.as_flattened().iter();
        bytes
            .flat_map(|b| [b >> 4, b & 15])
            .map(|d| HEX[d as usize] as char)
            .collect()
    }
}

impl TryFrom<String> for Sound {
    type Error = String;

    fn try_from(s: String) -> Result<Self, String> {
        let wrong = || "a clip's measured sound is damaged".to_string();
        let digits: Option<Vec<u8>> = s.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect();
        let digits = digits.ok_or_else(wrong)?;
        let (rows, rest) = digits.as_chunks::<{ WIDTH * 2 }>();
        if !rest.is_empty() || rows.len() > Self::MAX_LEN {
            return Err(wrong());
        }
        let row = |r: &[u8; WIDTH * 2]| std::array::from_fn(|i| r[i * 2] << 4 | r[i * 2 + 1]);
        Ok(Self(rows.iter().map(row).collect()))
    }
}

impl Sequence {
    /// Levels of the measured audio clips at sequence frame `frame`; of several at once, the highest of each.
    /// Muted ones count, so a sound can move things without being heard.
    pub fn sound_at(&self, frame: i64) -> Levels {
        let clips = self.tracks.iter().flat_map(|t| &t.clips);
        clips
            .filter(|c| c.enabled && c.contains(frame))
            .filter_map(|c| Some(c.sound.as_ref()?.at(c.media_frame(frame) / self.rate.to_f64())))
            .fold(Levels::default(), |a, b| a.map2(b, f32::max))
    }

    /// Whether anything in it was measured.
    pub fn has_sound(&self) -> bool {
        self.tracks.iter().flat_map(|t| &t.clips).any(|c| c.sound.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Clip, Prop, TrackKind};
    use yarumi_core::{AssetId, FrameRate};

    #[test]
    fn levels_follow_the_media_and_reach_formulas() {
        // Loudness rises over one second; the lowest band is on in the second half.
        let level = |i: usize| {
            let mut l = Levels {
                loudness: i as f32 / 30.0,
                ..Default::default()
            };
            l.bands[0] = if i > 15 { 1.0 } else { 0.0 };
            l
        };
        let sound = Sound::new(&(0..=30).map(level).collect::<Vec<_>>());
        let text = serde_json::to_string(&sound).unwrap();
        assert_eq!(serde_json::from_str::<Sound>(&text).unwrap(), sound);
        for bad in ["\"0\"", "\"zz\"", "\"ab\""] {
            assert!(serde_json::from_str::<Sound>(bad).is_err());
        }
        assert_eq!(sound.at(-1.0), Levels::default());
        assert_eq!(sound.at(9.0), Levels::default());

        let mut s = Sequence::composition("C", FrameRate::fps(10), 640, 360, 100);
        let a = s.push_track(TrackKind::Audio);
        let t = s.track_index(a).unwrap();
        s.tracks[t].muted = true;
        let mut c = Clip::new(AssetId::new(), "Music", 20, 10, Some(10));
        c.sound = Some(sound);
        s.tracks[t].clips.push(c.clone());
        let near = |a: f64, b: f64| assert!((a - b).abs() < 0.01, "{a} {b}");
        near(s.sound_at(25).loudness as f64, 0.5);
        assert_eq!(s.sound_at(19), Levels::default());
        near(
            s.eval_expr(&c, Prop::PosX, "value + 100 * loudness", 25).unwrap() / 100.0,
            0.5,
        );
        near(
            s.eval_expr(&c, Prop::PosX, "bass + band(1) + band(2) + treble", 28)
                .unwrap(),
            2.0,
        );
        assert!(s.eval_expr(&c, Prop::PosX, "band(17)", 28).is_err());
        // Twice as fast, the same moment comes in half the time.
        s.tracks[t].clips[0].set_speed(2.0);
        let start = s.tracks[t].clips[0].start;
        near(s.sound_at(start + 2).loudness as f64, 0.4);
    }
}
