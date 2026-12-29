//! Moves a file's streams into another container without decoding them: quick, and nothing is lost.

use crate::{ExportError, Output, Progress, ff, output_kind};
use ffmpeg_next::{Packet, Rational, codec, format, format::stream::Disposition, media};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct Copied {
    pub path: PathBuf,
    pub elapsed_s: f64,
    /// Kinds of streams copied, such as "video (h264)".
    pub streams: Vec<String>,
    /// What the new file does not have, in words.
    pub left_out: Vec<String>,
}

/// Copies picture and sound of `input` into `path`, and the subtitles its container can hold. An audio extension
/// takes the best sound track alone. `progress` counts milliseconds; returning `false` cancels. A partial file is
/// removed; one that was at `path` before is left alone unless copying has begun.
pub fn copy(input: &Path, path: &Path, mut progress: impl FnMut(Progress) -> bool) -> Result<Copied, ExportError> {
    yarumi_media::init();
    let t0 = Instant::now();
    if path.canonicalize().is_ok_and(|p| input.canonicalize().ok() == Some(p)) {
        return Err(ExportError::Copy("the new file would replace the source".into()));
    }
    let sound_only = match output_kind(path) {
        Output::Av => false,
        Output::Audio(_) => true,
        _ => {
            return Err(ExportError::Copy(
                "pictures cannot be copied out, only converted".into(),
            ));
        }
    };
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let mut ictx = format::input(input).map_err(ff("open the file"))?;
    let best = ictx.streams().best(media::Type::Audio).map(|s| s.index());

    let (mut take, mut streams, mut left_out) = (Vec::new(), Vec::new(), Vec::new());
    for s in ictx.streams() {
        let p = s.parameters();
        let cover = s.disposition().contains(Disposition::ATTACHED_PIC);
        let (kind, wanted) = match p.medium() {
            media::Type::Video if cover => ("cover picture", false),
            media::Type::Video => ("video", !sound_only),
            media::Type::Audio => ("audio", !sound_only || best == Some(s.index())),
            media::Type::Subtitle => ("subtitles", !sound_only),
            _ => ("other data", false),
        };
        let what = format!("{kind} ({})", p.id().name());
        if wanted && yarumi_media::holds(p.id(), &ext) {
            take.push(s.index());
            streams.push(what);
        } else if wanted && kind != "subtitles" {
            return Err(ExportError::Copy(format!(
                "a .{ext} file cannot hold {what}: choose another kind of file (.mkv holds nearly everything), or convert"
            )));
        } else {
            left_out.push(what);
        }
    }
    if !streams.iter().any(|s| !s.starts_with("subtitles")) {
        return Err(ExportError::Copy(
            "the file has no picture or sound that could be copied".into(),
        ));
    }

    let result = write(&mut ictx, path, &ext, &take, t0, &mut progress);
    if !matches!(result, Ok(()) | Err(ExportError::Ffmpeg("create output", _))) {
        let _ = std::fs::remove_file(path);
    }
    result.map(|()| Copied {
        path: path.into(),
        elapsed_s: t0.elapsed().as_secs_f64(),
        streams,
        left_out,
    })
}

struct Track {
    /// Index in the new file.
    new: usize,
    base: Rational,
    /// Length of a picture, and how far decoding runs ahead, in `base`.
    frame: i64,
    lead: i64,
    last: Option<i64>,
}

fn write(
    ictx: &mut format::context::Input,
    path: &Path,
    ext: &str,
    take: &[usize],
    t0: Instant,
    progress: &mut dyn FnMut(Progress) -> bool,
) -> Result<(), ExportError> {
    let mut octx = format::output(path).map_err(ff("create output"))?;
    // By index in the old file.
    let mut map: Vec<Option<Track>> = (0..ictx.nb_streams()).map(|_| None).collect();
    for (new, &old) in take.iter().enumerate() {
        let s = ictx.stream(old).expect("listed above");
        let mut to = octx
            .add_stream(codec::encoder::find(codec::Id::None))
            .map_err(ff("add stream"))?;
        let delay = yarumi_media::copy_stream(&s, &mut to, matches!(ext, "mp4" | "mov" | "m4v"));
        to.set_metadata(s.metadata().to_owned());
        let base = s.time_base();
        let frame = 1.0 / (f64::from(s.avg_frame_rate()) * f64::from(base));
        let frame = if frame.is_finite() { frame.round() as i64 } else { 0 };
        map[old] = Some(Track {
            new,
            base,
            frame,
            lead: frame * i64::from(delay),
            last: None,
        });
    }
    octx.set_metadata(ictx.metadata().to_owned());
    for c in ictx.chapters() {
        let title = c.metadata().get("title").unwrap_or_default().to_string();
        octx.add_chapter(c.id(), c.time_base(), c.start(), c.end(), title)
            .map_err(ff("add chapter"))?;
    }
    octx.write_header().map_err(ff("write header"))?;

    // Some files (.ts) start their clock anywhere; the new one starts at zero.
    let ms = |t: i64, base: Rational| (t as f64 * f64::from(base) * 1000.0) as i64;
    let first = take
        .iter()
        .filter_map(|&i| ictx.stream(i))
        .filter(|s| s.start_time() != i64::MIN)
        .map(|s| s.start_time() as f64 * f64::from(s.time_base()))
        .fold(f64::INFINITY, f64::min);
    let first = if first.is_finite() { first.max(0.0) } else { 0.0 };
    let total = (ictx.duration() / 1000).max(1);
    let mut packet = Packet::empty();
    loop {
        match packet.read(ictx) {
            Ok(()) => {}
            Err(ffmpeg_next::Error::Eof) => break,
            Err(ffmpeg_next::Error::InvalidData) => continue, // a damaged packet, as every player skips it
            Err(e) => return Err(ff("read the file")(e)),
        }
        let Some(track) = map.get_mut(packet.stream()).and_then(Option::as_mut) else {
            continue;
        };
        let (new, base) = (track.new, track.base);
        // Matroska leaves the decoding time of the first pictures out when there are B-frames.
        let guess = || {
            let at = packet.pts()?;
            Some(track.last.map_or(at - track.lead, |l| l + track.frame).min(at))
        };
        let dts = packet.dts().or_else(guess);
        track.last = dts.or(track.last);
        let shift = (first / f64::from(base)).round() as i64;
        packet.set_pts(packet.pts().map(|t| t - shift));
        packet.set_dts(dts.map(|t| t - shift));
        let done = ms(packet.dts().unwrap_or(0), base).clamp(0, total);
        packet.rescale_ts(base, octx.stream(new).expect("added above").time_base());
        packet.set_position(-1);
        packet.set_stream(new);
        packet.write_interleaved(&mut octx).map_err(ff("write packet"))?;
        let elapsed_s = t0.elapsed().as_secs_f64();
        if !progress(Progress { done, total, elapsed_s }) {
            return Err(ExportError::Cancelled);
        }
    }
    octx.write_trailer().map_err(ff("finish the file"))
}
