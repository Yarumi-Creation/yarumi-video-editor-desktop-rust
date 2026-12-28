//! Pictures and sound waves on the timeline's clips. Both come from the files themselves, read in the background, and
//! are kept: peaks on disk, frames in memory. A clip shows nothing until its own are there.

use super::{App, Thumb, post};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use yarumi_audio::{PEAK_RATE, Peaks, Segment, Sound, draw_wave};
use yarumi_core::{ClipId, Rational};
use yarumi_project::{AssetSource, Project};
use yarumi_timeline::{Clip, Sequence, TrackKind};

/// Frames kept in memory; past this, those not on screen are let go.
const KEEP: usize = 2000;
/// Height frames are read at, twice a default track for sharp displays.
const THUMB_H: u32 = 96;
/// Moments are counted in 1/64 s, so a frame asked for at one zoom is found again at another.
const TICKS: f64 = 64.0;

type Moment = (PathBuf, i64);
/// Frames to read, with the file each is read from (its proxy, if there is one).
type Wanted = Arc<(Mutex<Vec<(Moment, PathBuf)>>, Condvar)>;

#[derive(PartialEq)]
struct WaveKey {
    segments: Vec<Segment>,
    from: f64,
    step: f64,
    size: (usize, usize),
}

#[derive(PartialEq)]
struct StripKey {
    tiles: Vec<(i64, Moment, bool)>,
    size: (usize, usize),
}

/// What is visible of a clip, in pixels of the display.
#[derive(Clone, Copy)]
pub struct Window {
    /// Sequence frame at its left edge, and frames per pixel.
    pub from: f64,
    pub step: f64,
    pub w: usize,
    pub h: usize,
}

pub struct Lanes {
    /// `None` while they are made, and when they could not be.
    peaks: HashMap<PathBuf, Option<Arc<Peaks>>>,
    listen: Sender<(PathBuf, f64)>,
    thumbs: HashMap<Moment, Option<Thumb>>,
    asked: HashSet<Moment>,
    wanted: Wanted,
    /// Drawn pictures of the clips on screen.
    waves: HashMap<ClipId, (WaveKey, slint::Image)>,
    strips: HashMap<ClipId, (StripKey, slint::Image)>,
    /// Moments drawn since the last `begin`.
    now: HashSet<Moment>,
    missing: Vec<(Moment, PathBuf)>,
}

impl Lanes {
    pub fn start() -> Self {
        let (listen, files) = channel();
        std::thread::Builder::new()
            .name("waveforms".into())
            .spawn(move || listen_to(files))
            .expect("spawn waveform thread");
        let wanted: Wanted = Default::default();
        let w = wanted.clone();
        std::thread::Builder::new()
            .name("thumbnails".into())
            .spawn(move || look_at(&w))
            .expect("spawn thumbnail thread");
        Self {
            peaks: HashMap::new(),
            listen,
            thumbs: HashMap::new(),
            asked: HashSet::new(),
            wanted,
            waves: HashMap::new(),
            strips: HashMap::new(),
            now: HashSet::new(),
            missing: Vec::new(),
        }
    }

    pub fn begin(&mut self) {
        self.now.clear();
        self.missing.clear();
    }

    /// Ends drawing the clips in `shown`: lets the others go, and asks for the frames that were missing.
    pub fn end(&mut self, shown: &[ClipId]) {
        self.waves.retain(|id, _| shown.contains(id));
        self.strips.retain(|id, _| shown.contains(id));
        if self.thumbs.len() > KEEP {
            let now = &self.now;
            self.thumbs.retain(|m, _| now.contains(m));
            self.asked.retain(|m| now.contains(m));
        }
        // What scrolled away before it was read is not worth reading any more.
        let (list, ready) = &*self.wanted;
        if let Ok(mut list) = list.lock() {
            for (m, _) in list.drain(..) {
                self.asked.remove(&m);
            }
            for (m, file) in self.missing.drain(..) {
                if self.asked.insert(m.clone()) {
                    list.push((m, file));
                }
            }
            ready.notify_one();
        }
    }

    /// The wave of clip `ci` of track `ti`, or `None` while there is none.
    pub fn wave(
        &mut self,
        project: &Project,
        seq: &Sequence,
        ti: usize,
        ci: usize,
        at: Window,
    ) -> Option<slint::Image> {
        let c = &seq.tracks[ti].clips[ci];
        let Some(AssetSource::Media { path, info }) = project.asset(c.asset).map(|a| &a.source) else {
            return None; // shortcut: nested sequences have no wave; mix one in the background if it is missed
        };
        let peaks = match self.peaks.get(path) {
            Some(p) => p.clone()?,
            None => {
                info.audio.as_ref()?;
                self.peaks.insert(path.clone(), None);
                let _ = self
                    .listen
                    .send((path.clone(), info.duration.map_or(0.0, Rational::to_f64)));
                return None;
            }
        };
        let per_frame = PEAK_RATE as f64 / seq.rate.to_f64();
        let key = WaveKey {
            segments: yarumi_audio::clip_sound(project, seq, ti, ci, PEAK_RATE),
            from: at.from * per_frame,
            step: at.step * per_frame,
            size: (at.w, at.h),
        };
        debug_assert!(key.segments.iter().all(|s| matches!(s.sound, Sound::File(_))));
        if let Some((k, image)) = self.waves.get(&c.id)
            && *k == key
        {
            return Some(image.clone());
        }
        let rgba = draw_wave(&key.segments, &peaks, key.from, key.step, at.w, at.h, [150, 226, 214]);
        let image = picture(&rgba, at.w, at.h);
        self.waves.insert(c.id, (key, image.clone()));
        Some(image)
    }

    /// Frames of a video clip side by side, each showing the moment where it stands.
    pub fn strip(
        &mut self,
        project: &Project,
        seq: &Sequence,
        c: &Clip,
        at: Window,
        read: &Path,
    ) -> Option<slint::Image> {
        let Some(AssetSource::Media { path, info }) = project.asset(c.asset).map(|a| &a.source) else {
            return None;
        };
        let v = info.video.as_ref()?;
        let tile = (at.h as f64 * v.width as f64 / v.height.max(1) as f64).clamp(8.0, 4096.0);
        // Seconds of media that a tile spans, down to a power of two.
        let spans = (tile * at.step / seq.rate.to_f64() * c.speed).max(1.0 / TICKS);
        let grid = (spans.log2().floor().exp2() * TICKS).max(1.0) as i64;
        let first = ((at.from - c.start as f64) / at.step / tile).floor().max(0.0) as i64;
        let mut tiles = Vec::new();
        for k in first.. {
            let x = (c.start as f64 - at.from) / at.step + k as f64 * tile;
            if x >= at.w as f64 {
                break;
            }
            let frame = ((at.from + x * at.step).round() as i64).clamp(c.start, c.end() - 1);
            let tick = if v.still {
                0
            } else {
                ((c.media_frame(frame) / seq.rate.to_f64() * TICKS) as i64).max(0) / grid * grid
            };
            let m = (path.clone(), tick);
            let there = self.thumbs.contains_key(&m);
            if !there {
                self.missing.push((m.clone(), read.to_path_buf()));
            }
            self.now.insert(m.clone());
            tiles.push((x.round() as i64, m, there));
        }
        let key = StripKey {
            tiles,
            size: (at.w, at.h),
        };
        if let Some((k, image)) = self.strips.get(&c.id)
            && *k == key
        {
            return Some(image.clone());
        }
        let mut rgba = vec![0; at.w * at.h * 4];
        for (x, m, _) in &key.tiles {
            if let Some(Some(t)) = self.thumbs.get(m) {
                put(&mut rgba, (at.w, at.h), t, *x, tile.round() as usize);
            }
        }
        let image = picture(&rgba, at.w, at.h);
        self.strips.insert(c.id, (key, image.clone()));
        Some(image)
    }
}

fn picture(rgba: &[u8], w: usize, h: usize) -> slint::Image {
    slint::Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(rgba, w as u32, h as u32))
}

/// Draws `t` into `out` at `x`, `tw` wide and as high as `out`, by nearest pixels.
fn put(out: &mut [u8], (w, h): (usize, usize), t: &Thumb, x: i64, tw: usize) {
    for ox in 0..tw {
        let at = x + ox as i64;
        // A dark line between frames.
        if at < 0 || at >= w as i64 || ox + 1 == tw {
            continue;
        }
        let sx = ox * t.w as usize / tw;
        for y in 0..h {
            let sy = y * t.h as usize / h;
            let s = (sy * t.w as usize + sx) * 4;
            out[(y * w + at as usize) * 4..][..4].copy_from_slice(&t.rgba[s..s + 4]);
        }
    }
}

fn listen_to(files: Receiver<(PathBuf, f64)>) {
    while let Ok((path, seconds)) = files.recv() {
        let made = peaks_of(&path, seconds);
        if let Err(e) = &made {
            tracing::warn!("no waveform of {}: {e}", path.display());
        }
        post(move |a| {
            // A file relinked meanwhile is asked for again under its new path.
            a.lanes.peaks.insert(path, made.ok().map(Arc::new));
            a.redraw_lanes();
        });
    }
}

/// The peaks of a file, from an earlier run when it has not changed since.
// shortcut: they are never deleted (about 5 MB for an hour of sound); clear the folder by age if it grows too large.
fn peaks_of(path: &Path, seconds: f64) -> Result<Peaks, String> {
    let kept = crate::proxy::dir()
        .and_then(|d| crate::proxy::path_in(&d.with_file_name("peaks"), path))
        .map(|p| p.with_extension("peaks"));
    if let Some(p) = kept.as_ref().and_then(|k| Peaks::from_bytes(&std::fs::read(k).ok()?)) {
        return Ok(p);
    }
    let peaks = Peaks::make(path, seconds, &mut || true)?.ok_or("cancelled")?;
    if let Some(k) = kept {
        let written =
            std::fs::create_dir_all(k.parent().unwrap_or(&k)).and_then(|()| std::fs::write(&k, peaks.to_bytes()));
        if let Err(e) = written {
            tracing::warn!("could not keep the waveform of {}: {e}", path.display());
        }
    }
    Ok(peaks)
}

fn look_at(wanted: &(Mutex<Vec<(Moment, PathBuf)>>, Condvar)) {
    let (list, ready) = wanted;
    let mut open: Vec<(PathBuf, yarumi_media::VideoDecoder)> = Vec::new();
    let mut done = Vec::new();
    let mut sent = std::time::Instant::now();
    loop {
        let next = {
            let Ok(mut l) = list.lock() else { return };
            while l.is_empty() && done.is_empty() {
                l = match ready.wait(l) {
                    Ok(l) => l,
                    Err(_) => return,
                };
            }
            (!l.is_empty()).then(|| l.remove(0))
        };
        // Shown in batches, so the timeline is not drawn again for every frame.
        if next.is_none() || sent.elapsed().as_millis() > 120 {
            let batch = std::mem::take(&mut done);
            if !batch.is_empty() {
                post(move |a| {
                    a.lanes.thumbs.extend(batch);
                    a.redraw_lanes();
                });
            }
            sent = std::time::Instant::now();
        }
        let Some((m, file)) = next else { continue };
        let i = match open.iter().position(|(p, _)| *p == file) {
            Some(i) => Some(i),
            None => yarumi_media::VideoDecoder::open(&file).ok().map(|d| {
                if open.len() >= 4 {
                    open.remove(0);
                }
                open.push((file, d));
                open.len() - 1
            }),
        };
        let frame = i.and_then(|i| {
            let t = Rational::new(m.1, TICKS as i64).ok()?;
            open[i].1.frame_at(t, 4096, THUMB_H).ok()
        });
        done.push((
            m,
            frame.map(|f| Thumb {
                w: f.width,
                h: f.height,
                rgba: f.rgba,
            }),
        ));
    }
}

impl App {
    pub(super) fn redraw_lanes(&mut self) {
        if let Some(ui) = self.ui.upgrade() {
            self.refresh_timeline(&ui);
            self.refresh_source(&ui);
        }
    }
}

/// The volume or opacity of the visible part of a clip as an SVG path, in pixels of its box (`h` high).
pub(super) fn line_path(
    seq: &Sequence,
    c: &Clip,
    kind: TrackKind,
    x0: f64,
    x1: f64,
    view: &crate::view::View,
    h: f64,
) -> String {
    use std::fmt::Write;
    let prop = super::pointer::line_prop(kind);
    let (top, bottom) = super::pointer::line_band(h);
    let y = |f: i64| bottom - super::pointer::line_height(prop, seq.param(c, prop, f)) * (bottom - top);
    let mut out = String::new();
    if !c.params.get(prop).animated() && c.params.get(prop).is_still() {
        let y = y(c.start);
        let _ = write!(out, "M 0 {y:.1} L {:.1} {y:.1}", x1 - x0);
        return out;
    }
    let (first, last) = (view.frame_at(x0).max(c.start), view.frame_at(x1).min(c.end() - 1));
    let step = ((3.0 / view.ppf) as i64).max(1);
    let mut f = first;
    while f <= last {
        let x = (view.x_of(f) - x0).max(0.0);
        let _ = write!(out, "{} {x:.1} {:.1} ", if out.is_empty() { "M" } else { "L" }, y(f));
        if f == last {
            break;
        }
        f = (f + step).min(last);
    }
    let _ = write!(out, "L {:.1} {:.1}", x1 - x0, y(last));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_put_side_by_side_and_cut_at_the_edges() {
        let red = Thumb {
            w: 1,
            h: 1,
            rgba: vec![255, 0, 0, 255],
        };
        let mut out = vec![0; 10 * 2 * 4];
        put(&mut out, (10, 2), &red, -2, 5);
        put(&mut out, (10, 2), &red, 7, 5);
        let row: Vec<bool> = (0..10).map(|x| out[x * 4 + 3] > 0).collect();
        // 5 wide with the last column as the gap, first two outside.
        assert_eq!(row, [true, true, false, false, false, false, false, true, true, true]);
        assert_eq!(out[..40], out[40..], "both rows");
    }
}
