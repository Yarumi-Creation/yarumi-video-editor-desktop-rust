//! Motion tracking in the VFX Studio: points and flat regions followed through a video layer's own pictures on a
//! worker thread, shown over the viewer, corrected by hand there, and used to move, pin, mask or steady layers.

use super::App;
use slint::{ComponentHandle, SharedString};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use yarumi_core::{ClipId, Rational, format_timecode};
use yarumi_media::VideoDecoder;
use yarumi_project::AssetSource;
use yarumi_timeline::{Clip, ClipParams, EditCommand, Follow, MotionTrack, Param, Prop, Sample, Steady, TrackKind};
use yarumi_track::{Frame, Model, Point, PointTracker, RegionTracker};
use yarumi_ui::{MainWindow, TrackBar, TrackUi};

use super::vfx::{layer_name, put};

/// Pictures are searched at most this large: enough for a tenth of a pixel in HD.
const MOST: (u32, u32) = (1920, 1080);
/// Grab radius of a point in the viewer, as a fraction of the frame height.
const GRAB: f32 = 0.03;

#[derive(Default)]
pub(super) struct State {
    /// Which of the layer's tracks is shown.
    picked: usize,
    /// Row in the list of layers a track can drive.
    target: usize,
    /// The track being changed by the running job or by dragging, not yet in the project.
    live: Option<MotionTrack>,
    job: Option<Job>,
    /// Point held by the mouse (`None` = the whole region) and where it was last.
    drag: Option<(Option<usize>, Point)>,
    /// Put the target on the point before it follows.
    centre: bool,
    /// Steadying: seconds to even out over (0 = stand still), turn and scale too, hide the borders.
    seconds: f64,
    move_only: bool,
    keep_borders: bool,
}

impl State {
    pub(super) fn new() -> Self {
        Self {
            seconds: 1.0,
            ..Self::default()
        }
    }
}

struct Job {
    cancel: Arc<AtomicBool>,
    /// The layer as it was when the job began.
    clip: Clip,
    at: usize,
    done: usize,
    total: usize,
}

/// One direction of a job: the frames to visit in order, as source frame and media time.
type Steps = Vec<(i64, Rational)>;

enum Tracker {
    Points(Vec<PointTracker>),
    Region(RegionTracker),
}

impl Tracker {
    fn new(track: &MotionTrack, frame: &Rc<Frame>, points: &[Point]) -> Result<Self, String> {
        let (w, h) = frame.size();
        let px: Vec<Point> = points.iter().map(|p| to_px(*p, w, h)).collect();
        if track.region {
            return RegionTracker::new(frame, &px, Model::Planar)
                .map(Tracker::Region)
                .ok_or("there is too little detail in the region to follow".into());
        }
        let size = |percent: f32| percent / 100.0 * h as f32;
        let one = |p: &Point| PointTracker::new(frame, *p, size(track.pattern), size(track.search));
        let all: Option<Vec<_>> = px.iter().map(one).collect();
        all.map(Tracker::Points)
            .ok_or("the picture is flat around a point; put it on a corner or a spot".into())
    }

    fn step(&mut self, frame: &Rc<Frame>) -> Option<Sample> {
        let (w, h) = frame.size();
        let (px, score) = match self {
            Tracker::Region(r) => r.step(frame)?,
            Tracker::Points(all) => {
                let found: Option<Vec<_>> = all.iter_mut().map(|t| t.step(frame)).collect();
                let found = found?;
                let least = found.iter().map(|f| f.score).fold(1.0, f32::min);
                (found.iter().map(|f| f.at).collect(), least)
            }
        };
        let points = px.iter().map(|p| [(p[0] + 0.5) / w as f32, (p[1] + 0.5) / h as f32]);
        Some(Sample {
            points: points.collect(),
            score,
        })
    }
}

fn to_px(p: Point, w: usize, h: usize) -> Point {
    [p[0] * w as f32 - 0.5, p[1] * h as f32 - 0.5]
}

/// Follows `track` from `points` at media time `from` through each of `runs`, telling `found` every new sample.
/// Gives the source frame where something was lost, if any was.
fn follow(
    path: &Path,
    track: &MotionTrack,
    (from, points): (Rational, &[Point]),
    runs: &[Steps],
    cancel: &AtomicBool,
    mut found: impl FnMut(i64, Sample),
) -> Result<Option<i64>, String> {
    let mut decoder = VideoDecoder::open(path).map_err(|e| e.to_string())?;
    let (w, h) = decoder.source_size();
    let mut picture = |t: Rational| {
        let f = decoder
            .frame_at(t, w.min(MOST.0), h.min(MOST.1))
            .map_err(|e| e.to_string())?;
        Frame::new(&f.rgba, f.width as usize, f.height as usize)
            .map(Rc::new)
            .ok_or("the picture is too small to track".to_string())
    };
    let first = picture(from)?;
    let mut lost = None;
    for steps in runs {
        let mut tracker = Tracker::new(track, &first, points)?;
        // Decoders only run forwards: going back, a few pictures at a time are read ahead and used in reverse.
        let back = steps.first().zip(steps.last()).is_some_and(|(a, b)| b.1 < a.1);
        'run: for some in steps.chunks(if back { 16 } else { 1 }) {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let read: Result<Vec<_>, _> = some.iter().rev().map(|(_, t)| picture(*t)).collect();
            for ((frame, _), p) in some.iter().zip(read?.iter().rev()) {
                match tracker.step(p) {
                    Some(s) => found(*frame, s),
                    None => {
                        lost = Some(*frame);
                        break 'run;
                    }
                }
            }
        }
    }
    Ok(lost)
}

/// Puts a sample at either end of the track, or in place of the one there.
fn put_sample(t: &mut MotionTrack, frame: i64, s: Sample) {
    let (first, last) = t.span();
    if frame == first - 1 {
        t.samples.insert(0, s);
        t.start = frame;
    } else if frame == last + 1 {
        t.samples.push(s);
    } else if let Some(old) = usize::try_from(frame - first).ok().and_then(|i| t.samples.get_mut(i)) {
        *old = s;
    }
}

/// A place in the middle of what is tracked.
fn middle(points: &[Point]) -> Point {
    let n = points.len().max(1) as f32;
    let sum = points.iter().fold([0.0; 2], |s, p| [s[0] + p[0], s[1] + p[1]]);
    sum.map(|v| v / n)
}

fn percent(v: f32) -> String {
    format!("{:.0} %", v * 100.0)
}

impl App {
    /// The selected layer and the track shown for it.
    fn shown_track(&self) -> Option<(&Clip, usize, &MotionTrack)> {
        let c = self.clip(self.plugin_target()?)?;
        let i = self.track.picked.min(c.trackers.len().checked_sub(1)?);
        Some((c, i, self.track.live.as_ref().unwrap_or(&c.trackers[i])))
    }

    /// The video file of a clip.
    fn trackable(&self, c: &Clip) -> Result<PathBuf, String> {
        match self.project.asset(c.asset).map(|a| &a.source) {
            Some(AssetSource::Media { path, info }) if info.video.as_ref().is_some_and(|v| !v.still) => {
                Ok(path.clone())
            }
            Some(AssetSource::Sequence { .. }) => Err("open the composition and track the video layer in it".into()),
            _ => Err("only video layers can be tracked".into()),
        }
    }

    fn base(&self, c: &Clip) -> (f64, f64) {
        let b = self.placed(c, self.playhead).base;
        (b.0 as f64, b.1 as f64)
    }

    /// Layers a track can drive: a new null first, then the picture layers, topmost first.
    fn track_targets(&self) -> Vec<Option<ClipId>> {
        let video = self.seq().tracks.iter().rev().filter(|t| t.kind == TrackKind::Video);
        let ids = video.flat_map(|t| t.clips.iter().map(|c| Some(c.id)));
        std::iter::once(None).chain(ids).collect()
    }

    pub(super) fn refresh_track(&self, ui: &MainWindow) {
        let g = ui.global::<TrackUi>();
        if !g.get_open() {
            return;
        }
        let seq = self.seq();
        let clip = self.plugin_target().and_then(|id| self.clip(id));
        g.set_why(match clip.map(|c| self.trackable(c)) {
            None => "Select one video layer to track something in it.".into(),
            Some(Err(e)) => format!("This layer cannot be tracked: {e}.").into(),
            Some(Ok(_)) => "".into(),
        });
        let names = clip
            .iter()
            .flat_map(|c| c.trackers.iter().map(|t| t.name.as_str().into()));
        put(g.get_tracks(), names.collect(), |m| g.set_tracks(m));
        let targets = self.track_targets().into_iter().map(|id| {
            let Some(id) = id else {
                return SharedString::from("New null layer");
            };
            let name = seq.find_clip(id).map_or("", |r| layer_name(seq, r));
            if clip.is_some_and(|c| c.id == id) {
                format!("{name} (this layer)").into()
            } else {
                name.into()
            }
        });
        put(g.get_targets(), targets.collect(), |m| g.set_targets(m));
        g.set_target(self.track.target as i32);
        g.set_centre(self.track.centre);
        g.set_seconds(format!("{}", self.track.seconds).into());
        g.set_move_only(self.track.move_only);
        g.set_keep_borders(self.track.keep_borders);
        g.set_running(
            self.track
                .job
                .as_ref()
                .map_or(String::new(), |j| format!("{} of {} frames", j.done, j.total))
                .into(),
        );

        let Some((c, i, t)) = self.shown_track() else {
            g.set_picked(-1);
            g.set_boxes("".into());
            g.set_trail("".into());
            put(g.get_point_x(), Vec::new(), |m| g.set_point_x(m));
            return;
        };
        g.set_picked(i as i32);
        g.set_region(t.region);
        g.set_pattern(format!("{}", t.pattern).into());
        g.set_search(format!("{}", t.search).into());
        let aspect = seq.width as f32 / seq.height.max(1) as f32;
        let place = self.placed(c, self.playhead);
        let on_screen = |p: Point| place.to_canvas((p[0], p[1]));
        let line = |pts: &mut dyn Iterator<Item = Point>| {
            let mut d = String::new();
            for p in pts {
                let (x, y) = on_screen(p);
                d += if d.is_empty() { "M" } else { "L" };
                d += &format!(" {:.1} {:.1} ", x * 1000.0 * aspect, y * 1000.0);
            }
            d
        };
        let here = t
            .at(c.source_frame(self.playhead))
            .filter(|_| c.contains(self.playhead));
        let points = here.map_or(&[][..], |s| &s.points);
        let mut boxes = String::new();
        if t.region && !points.is_empty() {
            boxes = line(&mut points.iter().copied()) + "Z";
        } else {
            let tall = place.base.1 / place.base.0.max(1.0);
            for (p, r) in points.iter().flat_map(|p| [(p, t.pattern), (p, t.pattern + t.search)]) {
                let (x, y) = (r / 100.0 * tall, r / 100.0);
                let corners = [[-x, -y], [x, -y], [x, y], [-x, y]].map(|d| [p[0] + d[0], p[1] + d[1]]);
                boxes += &(line(&mut corners.into_iter()) + "Z ");
            }
        }
        g.set_boxes(boxes.into());
        let every = (t.samples.len() / 300).max(1);
        let lines = if t.region { 1 } else { t.samples[0].points.len() };
        let trail = (0..lines).map(|k| {
            let at = |s: &Sample| if t.region { middle(&s.points) } else { s.points[k] };
            line(&mut t.samples.iter().step_by(every).map(at))
        });
        g.set_trail(trail.collect::<String>().into());
        let (xs, ys): (Vec<f32>, Vec<f32>) = points.iter().map(|p| on_screen(*p)).unzip();
        put(g.get_point_y(), ys, |m| g.set_point_y(m));
        put(g.get_point_x(), xs, |m| g.set_point_x(m));

        // How well it matched over the layer's length.
        let x = |f: i64| (f - c.source_in) as f32 / c.duration.max(1) as f32;
        let bars = t.samples.chunks(every).enumerate().map(|(k, some)| TrackBar {
            x: x(t.start + (k * every) as i64),
            w: some.len() as f32 / c.duration.max(1) as f32,
            score: some.iter().map(|s| s.score).fold(1.0, f32::min),
        });
        put(g.get_bars(), bars.collect(), |m| g.set_bars(m));
        g.set_head(x(c.source_frame(self.playhead)));
        let worst = t
            .samples
            .iter()
            .enumerate()
            .min_by(|a, b| a.1.score.total_cmp(&b.1.score));
        let (worst_at, worst) = worst.map_or((0, 0.0), |(k, s)| (k as i64, s.score));
        let time = |source: i64| format_timecode(source - c.source_in + c.start, seq.rate);
        let (a, b) = t.span();
        g.set_summary(
            match here {
                Some(s) => format!(
                    "Match here {}. {} frames from {} to {}; weakest {} at {}.",
                    percent(s.score),
                    t.samples.len(),
                    time(a),
                    time(b),
                    percent(worst),
                    time(a + worst_at),
                ),
                None => format!(
                    "No position at this frame; it is known from {} to {}.",
                    time(a),
                    time(b)
                ),
            }
            .into(),
        );
    }

    fn refresh_track_only(&self) {
        if let Some(ui) = self.ui.upgrade() {
            self.refresh_track(&ui);
        }
    }

    /// Changes the shown track in the project.
    fn edit_track(&mut self, change: impl FnOnce(&mut MotionTrack) -> Result<(), String>) {
        let Some((c, i, t)) = self.shown_track() else { return };
        let (clip, mut trackers, mut t) = (c.id, c.trackers.clone(), t.clone());
        if let Err(e) = change(&mut t) {
            return self.status(e, true);
        }
        trackers[i] = t;
        self.exec(EditCommand::SetTrackers { clip, trackers });
        self.refresh();
    }

    fn add_track(&mut self, region: bool, points: &[Point]) {
        let Some(c) = self.plugin_target().and_then(|id| self.clip(id)) else {
            return self.status("Select one video layer first", true);
        };
        if let Err(e) = self.trackable(c) {
            return self.status(format!("This layer cannot be tracked: {e}"), true);
        }
        if !c.contains(self.playhead) {
            return self.status("Put the playhead where the layer is shown", true);
        }
        let (clip, mut trackers) = (c.id, c.trackers.clone());
        let kind = if region { "Region" } else { "Points" };
        let free = (1..).map(|n| format!("{kind} {n}"));
        let name = free.into_iter().find(|n| !trackers.iter().any(|t| t.name == *n));
        trackers.push(MotionTrack {
            name: name.expect("unbounded"),
            region,
            pattern: 2.5,
            search: 6.0,
            start: c.source_frame(self.playhead),
            samples: vec![Sample {
                points: points.to_vec(),
                score: 1.0,
            }],
        });
        self.track.picked = trackers.len() - 1;
        if self.exec(EditCommand::SetTrackers { clip, trackers }) {
            self.status(
                "Drag it onto something with detail in the viewer, then press Track",
                false,
            );
        }
        self.refresh();
    }

    /// Follows the track from the playhead to the layer's end, its beginning, or both.
    fn start_track(&mut self, forward: bool, back: bool) {
        let Some((c, at, t)) = self.shown_track() else {
            return self.status("Add a point or a region first", true);
        };
        let path = match self.trackable(c) {
            Ok(p) => p,
            Err(e) => return self.status(format!("This layer cannot be tracked: {e}"), true),
        };
        let here = c.source_frame(self.playhead);
        let Some(sample) = t.at(here).filter(|_| c.contains(self.playhead)).cloned() else {
            return self.status(
                "The track has no position at this frame; go to one that has, or press Restart here",
                true,
            );
        };
        let seq = self.seq();
        let step = |f: i64| (c.source_frame(f), yarumi_compositor::media_time(seq, c, f));
        let mut runs: Vec<Steps> = Vec::new();
        if forward {
            runs.push((self.playhead + 1..c.end()).map(step).collect());
        }
        if back {
            runs.push((c.start..self.playhead).rev().map(step).collect());
        }
        let total = runs.iter().map(Vec::len).sum();
        if total == 0 {
            return self.status("There is nothing left to track in this direction", true);
        }
        // What was found before in this direction is found again.
        let mut live = t.clone();
        let k = (here - live.start) as usize;
        if forward {
            live.samples.truncate(k + 1);
        }
        if back {
            live.samples.drain(..k);
            live.start = here;
        }
        let from = step(self.playhead).1;
        let (track, clip) = (live.clone(), c.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        self.track.job = Some(Job {
            cancel: cancel.clone(),
            clip,
            at,
            done: 0,
            total,
        });
        self.track.live = Some(live);
        self.status("Tracking…", false);
        self.refresh_track_only();
        std::thread::spawn(move || {
            let mut batch = Vec::new();
            let mut sent = std::time::Instant::now();
            let result = follow(&path, &track, (from, &sample.points), &runs, &cancel, |f, s| {
                batch.push((f, s));
                if sent.elapsed().as_millis() > 100 {
                    let some = std::mem::take(&mut batch);
                    super::post(move |a| a.tracked(some));
                    sent = std::time::Instant::now();
                }
            });
            super::post(move |a| {
                a.tracked(batch);
                a.track_done(result);
            });
        });
    }

    fn tracked(&mut self, samples: Vec<(i64, Sample)>) {
        if let (Some(job), Some(t)) = (&mut self.track.job, &mut self.track.live) {
            job.done += samples.len();
            for (f, s) in samples {
                put_sample(t, f, s);
            }
        }
        self.refresh_track_only();
    }

    fn track_done(&mut self, result: Result<Option<i64>, String>) {
        let (Some(job), Some(live)) = (self.track.job.take(), self.track.live.take()) else {
            return;
        };
        let was = &job.clip;
        let same = |c: &&Clip| {
            (c.asset, c.speed, c.reversed) == (was.asset, was.speed, was.reversed)
                && c.params.ramp == was.params.ramp
                && c.trackers == was.trackers
        };
        let Some(mut trackers) = self.clip(was.id).filter(same).map(|c| c.trackers.clone()) else {
            self.status(
                "The layer changed while it was tracked, so the result was dropped",
                true,
            );
            return self.refresh();
        };
        trackers[job.at] = live;
        let clip = was.id;
        if job.done > 0 {
            self.exec(EditCommand::SetTrackers { clip, trackers });
        }
        let lost = |f: i64| f - was.source_in + was.start;
        match result {
            Err(e) => self.status(format!("Tracking stopped: {e}"), true),
            Ok(Some(f)) => {
                let at = format_timecode(lost(f), self.seq().rate);
                self.seek(lost(f));
                self.status(
                    format!("Lost at {at} after {} frames: it is hidden, left the picture or changed too much. Go back a frame, move it by hand and track on.", job.done),
                    true,
                );
            }
            Ok(None) => self.status(format!("Tracked {} of {} frames", job.done, job.total), false),
        }
        self.refresh();
    }

    fn track_press(&mut self, fx: f32, fy: f32) {
        if self.track.job.is_some() {
            return;
        }
        let Some((c, _, t)) = self.shown_track() else { return };
        let place = self.placed(c, self.playhead);
        let Some(at) = place.to_layer((fx, fy)) else { return };
        let Some(s) = t
            .at(c.source_frame(self.playhead))
            .filter(|_| c.contains(self.playhead))
        else {
            return self.status("The track has no position at this frame; press Restart here", true);
        };
        let aspect = place.w as f32 / place.h as f32;
        let away = |p: &Point| {
            let (x, y) = place.to_canvas((p[0], p[1]));
            ((x - fx) * aspect).hypot(y - fy)
        };
        let near = (0..s.points.len()).min_by(|a, b| away(&s.points[*a]).total_cmp(&away(&s.points[*b])));
        let near = near.filter(|i| away(&s.points[*i]) < GRAB / self.look.zoom);
        let at = [at.0, at.1];
        if near.is_some() || (t.region && yarumi_track::within(at, &s.points)) {
            let live = t.clone();
            self.track.drag = Some((near, at));
            self.track.live = Some(live);
        }
    }

    fn track_move(&mut self, fx: f32, fy: f32) {
        let Some((which, from)) = self.track.drag else { return };
        let Some((c, _, _)) = self.shown_track() else { return };
        let frame = c.source_frame(self.playhead);
        let Some(to) = self.placed(c, self.playhead).to_layer((fx, fy)) else {
            return;
        };
        let by = [to.0 - from[0], to.1 - from[1]];
        let sample = self.track.live.as_mut().and_then(|t| {
            let i = usize::try_from(frame - t.start).ok()?;
            t.samples.get_mut(i)
        });
        if let Some(s) = sample {
            for (i, p) in s.points.iter_mut().enumerate() {
                if which.is_none_or(|w| w == i) {
                    *p = [(p[0] + by[0]).clamp(0.0, 1.0), (p[1] + by[1]).clamp(0.0, 1.0)];
                }
            }
            s.score = 1.0;
        }
        self.track.drag = Some((which, [to.0, to.1]));
        self.refresh_track_only();
    }

    fn track_release(&mut self) {
        if self.track.drag.take().is_some()
            && let Some(live) = self.track.live.take()
        {
            self.edit_track(|t| {
                *t = live;
                Ok(())
            });
        }
    }

    /// Makes the chosen layer follow the track in the way `what` says.
    fn drive(&mut self, what: &str) -> Result<(), String> {
        let (c, _, t) = self.shown_track().ok_or("Add a point or a region first")?;
        let (c, t, base) = (c.clone(), t.clone(), self.base(c));
        let frame = self.playhead;
        let source = (&c, &t, base);
        let flat = "tracks work in the plane of the picture; switch the layer to 2D first";
        if c.layer.space && what != "unpin" {
            return Err(flat.into());
        }
        let targets = self.track_targets();
        let target = targets.get(self.track.target).copied().flatten();
        let moving = matches!(what, "follow" | "follow-all");
        let spot = self.seq().tracked(&c, &t, base, frame).map(|p| middle(&p));
        let id = match target {
            Some(id) => id,
            None if moving => {
                spot.ok_or("put the playhead where the track is")?;
                self.add_generated(AssetSource::Null {}, "Null", |_| {});
                let new = self.plugin_target().ok_or("the null layer could not be added")?;
                self.selection = std::iter::once(c.id).collect();
                new
            }
            None => return Err("choose the layer to change on the right".into()),
        };
        let mut on = self.clip(id).ok_or("the layer is gone")?.clone();
        if moving && id == c.id {
            return Err("a layer cannot follow itself; Hold steady moves it against its own movement".into());
        }
        if on.layer.space && !matches!(what, "pin" | "unpin") {
            return Err(flat.into());
        }
        let has_pin = !on.params.pin.is_empty();
        if moving && has_pin {
            return Err("the layer is pinned by its corners; unpin it first".into());
        }
        if moving && (self.track.centre || target.is_none()) {
            let p = spot.ok_or("put the playhead where the track is")?;
            on.params.pos_x = Param::constant(p[0] as f64);
            on.params.pos_y = Param::constant(p[1] as f64);
        }
        let params = match what {
            "follow" => self.seq().follow_track(source, &on, Follow::Position, frame)?,
            "follow-all" => self
                .seq()
                .follow_track(source, &on, Follow::PositionRotationScale, frame)?,
            "pin" if id == c.id => return Err("a layer cannot be pinned to itself".into()),
            "pin" => self.seq().pin_to(source, &on)?,
            "unpin" if has_pin => ClipParams {
                pin: Vec::new(),
                ..on.params.clone()
            },
            "unpin" => return Err("the layer is not pinned".into()),
            _ => {
                let target_base = self.base(&on);
                self.seq().mask_follows(source, &on, target_base, frame)?
            }
        };
        self.set_driven(id, params);
        Ok(())
    }

    fn set_driven(&mut self, clip: ClipId, params: ClipParams) {
        if self.exec(EditCommand::SetParams {
            clip,
            params: Box::new(params),
        }) {
            let name = self
                .seq()
                .find_clip(clip)
                .map(|r| layer_name(self.seq(), r).to_string());
            self.status(
                format!("{} now has keyframes from the track", name.unwrap_or_default()),
                false,
            );
        }
    }

    fn hold_steady(&mut self) -> Result<(), String> {
        let (c, _, t) = self.shown_track().ok_or("Add a point or a region first")?;
        if c.layer.space {
            return Err("tracks work in the plane of the picture; switch the layer to 2D first".into());
        }
        let seq = self.seq();
        let how = Steady {
            smooth: (self.track.seconds * seq.rate.to_f64()).round() as i64,
            rotation_and_scale: !self.track.move_only && t.samples[0].points.len() > 1,
            crop: !self.track.keep_borders,
        };
        let (params, zoom) = seq.steady((c, t, self.base(c)), how, self.playhead)?;
        self.set_driven(c.id, params);
        if zoom >= 2.0 {
            self.status("Steady, but the picture moves so much that borders still show at twice the size; even it out over a shorter time", true);
        } else if zoom > 1.0 {
            let more = (zoom - 1.0) * 100.0;
            self.status(format!("Steady; enlarged by {more:.1} % to hide the borders"), false);
        }
        Ok(())
    }

    fn unsteady(&mut self) -> Result<(), String> {
        let c = self
            .plugin_target()
            .and_then(|id| self.clip(id))
            .ok_or("Select one layer")?;
        let (id, mut params) = (c.id, c.params.clone());
        let neutral = ClipParams::default();
        for p in [Prop::PosX, Prop::PosY, Prop::Scale, Prop::Rotation] {
            *params.get_mut(p) = neutral.get(p).clone();
        }
        self.exec(EditCommand::SetParams {
            clip: id,
            params: Box::new(params),
        });
        Ok(())
    }

    /// The track as a table: time and, for each point, its position in pixels of the composition.
    fn track_table(&self) -> Option<String> {
        let (c, _, t) = self.shown_track()?;
        let (seq, base) = (self.seq(), self.base(c));
        let names = (1..=t.samples[0].points.len()).map(|n| format!(",x{n},y{n}"));
        let mut out = format!("frame,seconds,match{}\n", names.collect::<String>());
        for f in c.start..c.end() {
            let (Some(points), Some(s)) = (seq.tracked(c, t, base, f), t.at(c.source_frame(f))) else {
                continue;
            };
            let seconds = seq.rate.frame_to_seconds(f).to_f64();
            out += &format!("{f},{seconds:.4},{:.3}", s.score);
            for p in points {
                let (x, y) = (p[0] + seq.width as f32 / 2.0, p[1] + seq.height as f32 / 2.0);
                out += &format!(",{x:.2},{y:.2}");
            }
            out += "\n";
        }
        Some(out)
    }

    fn track_action(&mut self, what: &str) {
        if self.track.job.is_some() {
            if what == "stop" {
                self.track
                    .job
                    .iter()
                    .for_each(|j| j.cancel.store(true, Ordering::Relaxed));
            } else {
                self.status("Tracking is running; press Stop first", true);
            }
            return;
        }
        let result = match what {
            "point" => return self.add_track(false, &[[0.5, 0.5]]),
            "points" => return self.add_track(false, &[[0.35, 0.5], [0.65, 0.5]]),
            "four" => return self.add_track(false, &[[0.35, 0.35], [0.65, 0.35], [0.65, 0.65], [0.35, 0.65]]),
            "region" => return self.add_track(true, &[[0.35, 0.35], [0.65, 0.35], [0.65, 0.65], [0.35, 0.65]]),
            "back" | "forward" | "both" => return self.start_track(what != "back", what != "forward"),
            "delete" => {
                if let Some((c, i, _)) = self.shown_track() {
                    let (clip, mut trackers) = (c.id, c.trackers.clone());
                    trackers.remove(i);
                    self.exec(EditCommand::SetTrackers { clip, trackers });
                }
                Ok(())
            }
            "restart" => {
                let here = self
                    .shown_track()
                    .filter(|(c, ..)| c.contains(self.playhead))
                    .map(|(c, ..)| c.source_frame(self.playhead));
                return self.edit_track(|t| {
                    let here = here.ok_or("Put the playhead where the layer is shown")?;
                    let (a, b) = t.span();
                    t.samples = vec![Sample {
                        score: 1.0,
                        ..t.at(here.clamp(a, b)).cloned().ok_or("the track is empty")?
                    }];
                    t.start = here;
                    Ok(())
                });
            }
            "smooth" => {
                return self.edit_track(|t| {
                    t.smooth(3);
                    Ok(())
                });
            }
            "steady" => self.hold_steady(),
            "unsteady" => self.unsteady(),
            "centre" => {
                self.track.centre = !self.track.centre;
                Ok(())
            }
            "move-only" => {
                self.track.move_only = !self.track.move_only;
                Ok(())
            }
            "keep-borders" => {
                self.track.keep_borders = !self.track.keep_borders;
                Ok(())
            }
            "export" => match (self.track_table(), rfd::FileDialog::new()) {
                (None, _) => Err("Add a point or a region first".into()),
                (Some(text), dialog) => {
                    let file = dialog.set_title("Save the track as a table").set_file_name("track.csv");
                    match file.add_filter("Table", &["csv"]).save_file() {
                        Some(path) => std::fs::write(&path, text)
                            .map_err(|e| format!("could not save it: {e}"))
                            .map(|()| self.status(format!("Saved {}", path.display()), false)),
                        None => Ok(()),
                    }
                }
            },
            _ => self.drive(what),
        };
        if let Err(e) = result {
            self.status(e, true);
        }
        self.refresh();
    }

    fn track_number(&mut self, what: &str, text: &str) {
        let number = text
            .trim()
            .trim_end_matches('%')
            .trim()
            .replace(',', ".")
            .parse::<f32>();
        let Some(v) = number.ok().filter(|v| v.is_finite()) else {
            return self.status(format!("\"{text}\" is not a number"), true);
        };
        match what {
            "seconds" => self.track.seconds = v.clamp(0.0, 30.0) as f64,
            _ if self.track.job.is_some() => {}
            "pattern" => self.edit_track(|t| {
                t.pattern = v.clamp(0.5, 9.0);
                Ok(())
            }),
            _ => self.edit_track(|t| {
                t.search = v.clamp(0.5, 35.0);
                Ok(())
            }),
        }
        self.refresh_track_only();
    }

    fn track_scrub(&mut self, at: f32) {
        if let Some((c, ..)) = self.shown_track() {
            let f = c.start + (at.clamp(0.0, 1.0) * c.duration as f32) as i64;
            self.seek(f.min(c.end() - 1));
        }
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    let g = ui.global::<TrackUi>();
    let a = app.clone();
    g.on_opened(move || a.borrow_mut().refresh());
    let a = app.clone();
    g.on_action(move |what| a.borrow_mut().track_action(&what));
    let a = app.clone();
    g.on_number(move |what, text| a.borrow_mut().track_number(&what, &text));
    let a = app.clone();
    g.on_pick(move |i| {
        let mut a = a.borrow_mut();
        if a.track.job.is_none() {
            a.track.picked = i.max(0) as usize;
        }
        a.refresh_track_only();
    });
    let a = app.clone();
    g.on_choose_target(move |i| {
        let mut a = a.borrow_mut();
        a.track.target = i.max(0) as usize;
        a.refresh_track_only();
    });
    let a = app.clone();
    g.on_scrub(move |x| a.borrow_mut().track_scrub(x));
    let a = app.clone();
    g.on_pressed(move |x, y| a.borrow_mut().track_press(x, y));
    let a = app.clone();
    g.on_moved(move |x, y| a.borrow_mut().track_move(x, y));
    let a = app.clone();
    g.on_released(move || a.borrow_mut().track_release());
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_core::FrameRate;
    use yarumi_project::{Asset, Project};
    use yarumi_timeline::{Interp, Key, PatternKind};

    /// A video of noise that moves by (4, 2) pixels a frame, tracked from its middle both ways after coding.
    #[test]
    fn a_video_file_is_tracked_both_ways() {
        let mut p = Project::new("P");
        let asset = yarumi_core::AssetId::new();
        p.assets.push(Asset {
            id: asset,
            name: "Noise".into(),
            source: AssetSource::Pattern {},
        });
        let mut s = yarumi_timeline::Sequence::new("S", FrameRate::fps(30), 320, 180);
        let mut c = Clip::new(asset, "Noise", 0, 40, None);
        c.pattern.kind = PatternKind::Noise;
        c.params.scale = Param::constant(200.0);
        c.params.pattern_size = Param::constant(5.0);
        let key = |frame, value| Key {
            frame,
            value,
            interp: Interp::Linear,
        };
        c.params.pos_x.keys = vec![key(0, -60.0), key(40, 100.0)];
        c.params.pos_y.keys = vec![key(0, -40.0), key(40, 40.0)];
        s.tracks[0].clips.push(c);
        let path = std::env::temp_dir().join(format!("yarumi-track-{}.mp4", std::process::id()));
        let mut set = yarumi_export::Settings::for_sequence(&s, path.clone());
        (set.gpu, set.audio_encoder, set.video_bitrate) = (false, None, 4_000_000);
        if yarumi_export::export(&p, &s, &set, |_| true).is_err() {
            eprintln!("no H.264 encoder here; skipped");
            return;
        }
        let start = [0.5, 0.5];
        let quad = vec![[0.35, 0.3], [0.65, 0.3], [0.65, 0.7], [0.35, 0.7]];
        for (region, points) in [(false, vec![start]), (true, quad)] {
            let mut t = MotionTrack {
                name: "T".into(),
                region,
                pattern: 8.0,
                search: 8.0,
                start: 20,
                samples: vec![Sample {
                    points: points.clone(),
                    score: 1.0,
                }],
            };
            let time = |f: i64| (f, Rational::new(f, 30).unwrap());
            let runs = [(21..36).map(time).collect(), (5..20).rev().map(time).collect::<Steps>()];
            let go = AtomicBool::new(false);
            let seed = t.clone();
            let lost = follow(&path, &seed, (time(20).1, &points), &runs, &go, |f, s| {
                put_sample(&mut t, f, s)
            });
            assert_eq!(lost, Ok(None));
            assert_eq!(t.span(), (5, 35));
            for f in 5..36 {
                let by = [(f - 20) as f32 * 4.0, (f - 20) as f32 * 2.0];
                for (p, q) in points.iter().zip(&t.at(f).unwrap().points) {
                    let off = ((q[0] - p[0]) * 320.0 - by[0]).hypot((q[1] - p[1]) * 180.0 - by[1]);
                    assert!(off < 0.7, "region {region}, frame {f}: {off} pixels off");
                }
            }
            go.store(true, Ordering::Relaxed);
            let mut n = 0;
            assert_eq!(
                follow(&path, &seed, (time(20).1, &points), &runs, &go, |_, _| n += 1),
                Ok(None)
            );
            assert_eq!(n, 0, "cancelled before the first step");
        }
        std::fs::remove_file(&path).unwrap();
    }
}
