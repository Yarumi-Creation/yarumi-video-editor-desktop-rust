use crate::{MediaError, Result, ff, init, rational};
use ffmpeg_next::media::Type;
use serde::{Deserialize, Serialize};
use std::path::Path;
use yarumi_core::{FrameRate, Rational};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoInfo {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub frame_rate: Option<FrameRate>,
    pub pixel_format: String,
    /// Single-frame image (PNG, JPEG, ...): unbounded on the timeline.
    pub still: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioInfo {
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaInfo {
    pub container: String,
    /// Exact duration in seconds, when known.
    pub duration: Option<Rational>,
    pub bit_rate: u64,
    pub video: Option<VideoInfo>,
    pub audio: Option<AudioInfo>,
}

impl MediaInfo {
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(v) = &self.video {
            let fps = v
                .frame_rate
                .map(|r| format!(" {:.3} fps", r.to_f64()))
                .unwrap_or_default();
            parts.push(format!(
                "{} {}×{}{}",
                v.codec,
                v.width,
                v.height,
                if v.still { String::new() } else { fps }
            ));
        }
        if let Some(a) = &self.audio {
            parts.push(format!("{} {} Hz {}ch", a.codec, a.sample_rate, a.channels));
        }
        if let Some(d) = self.duration.filter(|_| !self.video.as_ref().is_some_and(|v| v.still)) {
            parts.push(format!("{:.2} s", d.to_f64()));
        }
        parts.join(" · ")
    }
}

const STILL_DEMUXERS: [&str; 3] = ["image2", "_pipe", "webp"];

pub fn probe(path: &Path) -> Result<MediaInfo> {
    init();
    let ictx = crate::numbered::input(path)?;
    let container = ictx.format().name().to_string();
    let dur = ictx.duration();
    let mut duration = (dur > 0)
        .then(|| Rational::new(dur, ffmpeg_next::ffi::AV_TIME_BASE as i64).ok())
        .flatten();

    let mut video = None;
    let mut audio = None;
    if let Some(s) = ictx.streams().best(Type::Video) {
        let ctx = ffmpeg_next::codec::context::Context::from_parameters(s.parameters()).map_err(ff(path))?;
        let codec = ctx.id().name().to_string();
        let dec = ctx.decoder().video().map_err(ff(path))?;
        let sequence = !path.is_file() && crate::Numbered::parse(path).is_some();
        let still = !sequence && STILL_DEMUXERS.iter().any(|d| container.contains(d)) && s.frames() <= 1;
        let frame_rate = rational(s.avg_frame_rate())
            .or_else(|| rational(s.rate()))
            .and_then(|r| FrameRate::new(r.num(), r.den()).ok());
        // Durations are cut to microseconds, in Matroska to milliseconds, which could cost the last frame.
        if let (Some(d), Some(r), false) = (duration, frame_rate, still) {
            let whole = r.frame_to_seconds((d * r.0).round());
            if (whole.to_f64() - d.to_f64()).abs() < 1.1e-3 {
                duration = Some(whole);
            }
        }
        video = Some(VideoInfo {
            codec,
            width: dec.width(),
            height: dec.height(),
            frame_rate: if still { None } else { frame_rate },
            pixel_format: format!("{:?}", dec.format()).to_lowercase(),
            still,
        });
    }
    if let Some(s) = ictx.streams().best(Type::Audio) {
        let ctx = ffmpeg_next::codec::context::Context::from_parameters(s.parameters()).map_err(ff(path))?;
        let codec = ctx.id().name().to_string();
        let dec = ctx.decoder().audio().map_err(ff(path))?;
        audio = Some(AudioInfo {
            codec,
            sample_rate: dec.rate(),
            channels: dec.channels(),
        });
    }
    if video.is_none() && audio.is_none() {
        return Err(MediaError::NoFrame(path.to_path_buf()));
    }
    Ok(MediaInfo {
        container,
        duration,
        bit_rate: ictx.bit_rate().max(0) as u64,
        video,
        audio,
    })
}
