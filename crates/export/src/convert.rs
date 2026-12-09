//! Single-file conversion: wraps a media file in a one-clip project at the file's own size and frame
//! rate, so conversion runs through the same tested render → encode → mux path as sequence export.
//! Audio-only files get an audio-only sequence (100 frames a second, for 10 ms precision) and still
//! images a one-frame sequence; `check` says which outputs suit which inputs.

use std::path::Path;
use yarumi_core::AssetId;
use yarumi_media::MediaInfo;
use yarumi_project::{Asset, AssetSource, Project};
use yarumi_timeline::{Clip, LinkId, Sequence, TrackKind};

/// Why `info`'s file cannot be written as `out`, if it cannot.
pub fn check(info: &MediaInfo, out: crate::Output) -> Result<(), String> {
    use crate::Output;
    let still = info.video.as_ref().is_some_and(|v| v.still);
    match out {
        Output::Audio(_) if info.audio.is_none() => Err("The file has no audio to convert".into()),
        Output::Av | Output::Image(_) | Output::Frames(_) if info.video.is_none() => {
            Err("An audio-only file converts to audio: choose .mp3, .m4a, .flac, .wav or .opus".into())
        }
        Output::Av | Output::Audio(_) if still => {
            Err("A still image converts to an image: choose .png, .jpg, .webp, .bmp or .tif".into())
        }
        _ => Ok(()),
    }
}

/// Project and sequence that play `path` once, start to end.
pub fn conversion_project(path: &Path, info: &MediaInfo) -> Result<(Project, Sequence), String> {
    let (rate, (w, h)) = match &info.video {
        Some(v) if v.still => (yarumi_core::FrameRate::fps(25), (v.width, v.height)),
        Some(v) => (
            v.frame_rate.ok_or("The file does not report a frame rate")?,
            (v.width, v.height),
        ),
        None if info.audio.is_some() => (yarumi_core::FrameRate::fps(100), (2, 2)),
        None => return Err("The file has neither video nor audio".into()),
    };
    let frames = if info.video.as_ref().is_some_and(|v| v.still) {
        1
    } else {
        info.duration
            .map(|d| rate.seconds_to_frame(d))
            .filter(|f| *f > 0)
            .ok_or("The file does not report a duration")?
    };
    let name = path
        .file_name()
        .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    let asset = Asset {
        id: AssetId::new(),
        name: name.clone(),
        source: AssetSource::Media {
            path: path.to_path_buf(),
            info: info.clone(),
        },
    };
    let mut seq = Sequence::new(&name, rate, w.max(2), h.max(2));
    let link = info.audio.is_some().then(LinkId::new);
    for kind in [TrackKind::Video, TrackKind::Audio] {
        if (kind == TrackKind::Audio && info.audio.is_none()) || (kind == TrackKind::Video && info.video.is_none()) {
            continue;
        }
        let track = seq.tracks.iter_mut().find(|t| t.kind == kind).expect("default tracks");
        let mut clip = Clip::new(asset.id, &name, 0, frames, Some(frames));
        clip.link = link;
        track.clips.push(clip);
    }
    let mut project = Project::new(&name);
    project.assets.push(asset);
    project.sequences[0] = seq.clone();
    Ok((project, seq))
}
