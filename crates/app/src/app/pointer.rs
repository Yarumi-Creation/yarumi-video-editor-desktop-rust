//! The pointer on the timeline's lanes: what is under it, and drags. While something is dragged, `App::shown` holds the
//! sequence as the release would leave it, and the timeline draws that; so what is seen is what is done.

use super::{App, SNAP_PX, Tool, clipboard::pasted};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use yarumi_core::{ClipId, format_timecode};
use yarumi_project::AssetSource;
use yarumi_timeline::{Clip, Edge, EditCommand, PlaceMode, Prop, SoundChange, TrackKind, snap};
use yarumi_ui::MainWindow;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

/// Which part of a clip the pointer holds.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Body,
    Head,
    Tail,
    /// The handles of the sound's fades.
    FadeIn,
    FadeOut,
    /// The end of the transition at the clip's head.
    Transition,
    /// The volume or opacity line.
    Line(Prop),
    /// A key on it, by its place in the parameter's list.
    Key(Prop, usize),
}

struct Held {
    clip: ClipId,
    part: Part,
    /// Exact frame and height (scrolling included) where it was pressed.
    frame: f64,
    y: f64,
    /// Same ids for as long as the drag lasts, for Alt.
    copies: Vec<(usize, Clip)>,
    /// A click without a drag: selects only this, or takes it out of the selection.
    click: Click,
}

#[derive(Clone, Copy, PartialEq)]
enum Click {
    Nothing,
    Only,
    Remove,
    RemoveKey(Prop, usize),
}

enum Kind {
    Clip(Held),
    /// Selection or range rectangle, from here.
    Box,
    Pan,
    /// Height of the track in row `.0`, which began at `.1`.
    Track(yarumi_core::TrackId, u32),
}

/// A drag in progress. Its clips are held by id: rows and the visible clips change under it.
pub struct Drag {
    kind: Kind,
    /// Where it was pressed, and where it is, in lane coordinates.
    from: (f64, f64),
    now: (f64, f64),
    mods: Mods,
    moved: bool,
}

/// What a drag would do if released now.
pub(super) struct Outcome {
    pub cmd: EditCommand,
    /// Frame something snapped to.
    pub snapped: Option<i64>,
    pub hint: String,
}

/// Height of the volume and opacity lines in a clip, 0 at the bottom to 1. Decibels get more room near 0 than far down.
pub(super) fn line_height(prop: Prop, v: f64) -> f64 {
    match prop {
        Prop::Volume => ((v + 60.0) / 72.0).clamp(0.0, 1.0).powi(2),
        _ => (v / 100.0).clamp(0.0, 1.0),
    }
}

/// The value at a height, rounded as it is shown; the bottom of a volume line is silence.
fn line_value(prop: Prop, h: f64) -> f64 {
    let h = h.clamp(0.0, 1.0);
    match prop {
        Prop::Volume => {
            let db = (h.sqrt() * 72.0 - 60.0) * 10.0;
            let db = db.round() / 10.0;
            match db {
                d if d <= -60.0 => -96.0,
                // Full level is easy to hit.
                d if d.abs() <= 0.4 => 0.0,
                d => d,
            }
        }
        _ => (h * 100.0).round(),
    }
}

fn value_text(prop: Prop, v: f64) -> String {
    match prop {
        Prop::Volume if v <= -96.0 => "silent".into(),
        Prop::Volume => format!("{v:+.1} dB"),
        _ => format!("{v:.0} %"),
    }
}

/// The part of a clip's box its line is drawn in, below the name.
pub(super) fn line_band(h: f64) -> (f64, f64) {
    let top = if h >= 40.0 { 16.0 } else { 3.0 };
    (top, (h - 4.0).max(top + 1.0))
}

pub(super) fn line_prop(kind: TrackKind) -> Prop {
    if kind == TrackKind::Video {
        Prop::Opacity
    } else {
        Prop::Volume
    }
}

/// Pixels around a handle that still hold it.
const NEAR: f64 = 5.0;
/// Lanes narrower than this from an edge scroll while something is dragged there.
const EDGE: f64 = 28.0;

impl App {
    /// The clip whose box holds the point, and the part of it that the tool can take there.
    fn part_at(&self, x: f64, y: f64) -> Option<(ClipId, Part)> {
        let tool = self.tool();
        let row = self.row_at(y)?;
        let seq = self.seq();
        let t = &seq.tracks[row.track];
        let ci = t.clips.iter().position(|c| {
            let (x0, x1) = (self.view.x_of(c.start), self.view.x_of(c.end()));
            x >= x0 && x < x1.max(x0 + 3.0)
        })?;
        let c = &t.clips[ci];
        let (x0, x1) = (self.view.x_of(c.start), self.view.x_of(c.end()));
        let (w, dy) = (x1 - x0, y - row.y);
        let free = !t.locked;
        let prop = line_prop(t.kind);
        if (tool == Tool::Pen || tool == Tool::Select) && free {
            let (top, bottom) = line_band(row.h);
            let keys = &c.params.get(prop).keys;
            let key = keys.iter().position(|k| {
                let at = c.start + k.frame - c.source_in;
                let ky = bottom - line_height(prop, k.value) * (bottom - top);
                c.contains(at) && (self.view.x_of(at) - x).abs() <= NEAR + 1.0 && (ky - dy).abs() <= NEAR + 2.0
            });
            if let Some(k) = key {
                return Some((c.id, Part::Key(prop, k)));
            }
        }
        if tool == Tool::Select && free {
            if t.kind == TrackKind::Audio && w > 40.0 && dy <= 12.0 {
                let near = |f: i64| (self.view.x_of(f) - x).abs() <= NEAR + 1.0;
                // At the corner the fade is taken, below it the edge.
                if near(c.start + c.fade_in) || c.fade_in == 0 && x - x0 <= 9.0 {
                    return Some((c.id, Part::FadeIn));
                }
                if near(c.end() - c.fade_out) || c.fade_out == 0 && x1 - x <= 9.0 {
                    return Some((c.id, Part::FadeOut));
                }
            }
            if let Some((s, len)) = t.dissolve(ci)
                && (self.view.x_of(s + len) - x).abs() <= NEAR
            {
                return Some((c.id, Part::Transition));
            }
        }
        let edge = 6f64.min(w / 3.0);
        let edges = matches!(tool, Tool::Select | Tool::Ripple | Tool::Rolling | Tool::Rate) && free;
        if edges && x - x0 < edge && tool != Tool::Rate {
            return Some((c.id, Part::Head));
        }
        if edges && x1 - x <= edge {
            return Some((c.id, Part::Tail));
        }
        let sounds = t.kind == TrackKind::Audio || self.selection.contains(&c.id);
        if tool == Tool::Select && free && sounds && row.h >= 32.0 {
            let (top, bottom) = line_band(row.h);
            let v = c.param(prop, self.view.frame_at(x).clamp(c.start, c.end() - 1));
            if (bottom - line_height(prop, v) * (bottom - top) - dy).abs() <= 3.0 {
                return Some((c.id, Part::Line(prop)));
            }
        }
        Some((c.id, Part::Body))
    }

    /// A press, move or release on the lanes. The result says which mouse cursor to show (`Cursor` in timeline.slint).
    fn pointer(&mut self, what: i32, x: f64, y: f64, mods: Mods) -> i32 {
        match what {
            0 => self.press(x, y, mods),
            1 if self.drag.is_some() => {
                if let Some(d) = &mut self.drag {
                    d.now = (x, y);
                    d.mods = mods;
                    d.moved |= (x - d.from.0).abs() > 3.0 || (y - d.from.1).abs() > 3.0;
                }
                self.drag_to();
            }
            2 => self.release(),
            3 => {
                self.cancel_drag();
            }
            _ => {}
        }
        self.cursor(x, y)
    }

    fn cursor(&self, x: f64, y: f64) -> i32 {
        let held = match &self.drag {
            Some(Drag {
                kind: Kind::Clip(h), ..
            }) => Some(h.part),
            Some(_) => return 0,
            None => self.part_at(x, y).map(|(_, p)| p),
        };
        match (self.tool(), held) {
            (Tool::Razor, Some(_)) | (Tool::Zoom, _) => 1,
            (_, Some(Part::Head | Part::Tail | Part::FadeIn | Part::FadeOut | Part::Transition)) => 2,
            (_, Some(Part::Line(_))) => 3,
            (_, Some(Part::Key(..))) => 4,
            (Tool::Pen, Some(_)) => 1,
            (_, Some(Part::Body)) if self.drag.as_ref().is_some_and(|d| d.moved) => 4,
            _ => 0,
        }
    }

    fn press(&mut self, x: f64, y: f64, mods: Mods) {
        let tool = self.tool();
        let hit = self.part_at(x, y).filter(|_| tool != Tool::Hand && tool != Tool::Zoom);
        self.focus_program();
        let mut kind = Kind::Box;
        if let Some((id, part)) = hit {
            let frame = self.view.frame_at(x);
            let mut part = part;
            let mut click = Click::Nothing;
            match tool {
                Tool::Razor => {
                    let at = self.snap(frame, &HashSet::new());
                    self.exec(if mods.shift {
                        EditCommand::RazorAll { at }
                    } else {
                        EditCommand::Razor { clip: id, at }
                    });
                    return self.refresh();
                }
                Tool::TrackFwd | Tool::TrackBack => {
                    let track = self.seq().find_clip(id).map(|(t, _)| t);
                    self.select_from(track, frame, tool == Tool::TrackFwd, mods.shift);
                    part = Part::Body;
                }
                Tool::Pen => {
                    self.selection = self.seq().link_group(id).into_iter().collect();
                    match part {
                        Part::Key(p, k) => click = Click::RemoveKey(p, k),
                        _ => match self.pen_key(id, frame) {
                            Some(p) => part = p,
                            None => return self.refresh(),
                        },
                    }
                }
                _ => {
                    let group = self.seq().together(id);
                    let had = self.selection.contains(&id);
                    if mods.ctrl || mods.shift {
                        self.selection.extend(group);
                        if had && mods.ctrl {
                            click = Click::Remove;
                        }
                    } else if !had {
                        self.selection = group.into_iter().collect();
                    } else {
                        click = Click::Only;
                    }
                    // Ctrl on a line puts a key there.
                    if let (Part::Line(_), true) = (part, mods.ctrl)
                        && let Some(p) = self.pen_key(id, frame)
                    {
                        (part, click) = (p, Click::Nothing);
                    }
                }
            }
            let seq = self.seq();
            let mine: Vec<(usize, Clip)> = seq
                .tracks
                .iter()
                .enumerate()
                .flat_map(|(t, tr)| tr.clips.iter().map(move |c| (t, c)))
                .filter(|(_, c)| self.selection.contains(&c.id))
                .map(|(t, c)| (t, c.clone()))
                .collect();
            let first = mine.iter().map(|(_, c)| c.start).min().unwrap_or(0);
            kind = Kind::Clip(Held {
                clip: id,
                part,
                frame: self.view.scroll + x / self.view.ppf,
                y: y + self.view.scroll_y,
                copies: pasted(&mine, first),
                click,
            });
        } else {
            let frame = self.view.frame_at(x);
            let track = self.row_at(y).map(|r| r.track);
            match tool {
                Tool::Zoom => {
                    self.view.zoom_at(if mods.shift || mods.alt { 0.5 } else { 2.0 }, x);
                    return self.refresh();
                }
                Tool::Hand => kind = Kind::Pan,
                Tool::TrackFwd | Tool::TrackBack => {
                    self.select_from(track, frame, tool == Tool::TrackFwd, mods.shift);
                    return self.refresh();
                }
                Tool::Text => return self.add_title(frame.max(0), track),
                // Shift keeps the selection so a box drag can add to it.
                _ if mods.shift => {}
                _ => self.selection.clear(),
            }
        }
        self.drag = Some(Drag {
            kind,
            from: (x, y),
            now: (x, y),
            mods,
            moved: false,
        });
        self.refresh();
    }

    /// Adds a key to the clip's volume or opacity at `frame`, holding the value it has there.
    fn pen_key(&mut self, id: ClipId, frame: i64) -> Option<Part> {
        let (ti, ci) = self.seq().find_clip(id)?;
        let prop = line_prop(self.seq().tracks[ti].kind);
        let c = &self.seq().tracks[ti].clips[ci];
        let frame = frame.clamp(c.start, c.end() - 1);
        let (at, value) = (c.source_frame(frame), c.param(prop, frame));
        let cmd = if c.params.get(prop).animated() {
            EditCommand::SetParam {
                clip: id,
                prop,
                frame,
                value,
            }
        } else {
            EditCommand::SetAnimated {
                clip: id,
                prop,
                frame,
                on: true,
            }
        };
        if !self.exec(cmd) {
            return None;
        }
        self.status(
            format!("{} key added: drag it to where it should be", prop.label()),
            false,
        );
        let keys = &self.clip(id)?.params.get(prop).keys;
        keys.iter().position(|k| k.frame == at).map(|k| Part::Key(prop, k))
    }

    /// Shows what a release would do now.
    fn drag_to(&mut self) {
        let Some(d) = &self.drag else { return };
        let (from, now) = (d.from, d.now);
        match &d.kind {
            Kind::Pan => {
                self.view.scroll_by_px(from.0 - now.0);
                self.view.scroll_y -= now.1 - from.1;
                if let Some(d) = &mut self.drag {
                    d.from = now;
                }
                return self.refresh();
            }
            Kind::Box | Kind::Clip(_) if !d.moved => return,
            _ => {}
        }
        self.hint_at = now;
        let out = self.outcome();
        self.show_outcome(out);
    }

    /// Lets the change of a control that is being moved be seen and heard.
    pub(super) fn live(&mut self, cmd: EditCommand) {
        self.show_outcome(Some(Outcome {
            cmd,
            snapped: None,
            hint: String::new(),
        }));
        self.show_hint("", false);
    }

    /// Text beside a drag; red when it says why something cannot be done.
    pub(super) fn show_hint(&self, text: &str, refused: bool) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_drag_hint(text.into());
            ui.set_drag_refused(refused);
            ui.set_hint_x(self.hint_at.0 as f32);
            ui.set_hint_y(self.hint_at.1 as f32);
        }
    }

    /// Draws the timeline as `out` would leave it, with where it snapped and what it does beside the pointer, and lets
    /// it be heard and seen.
    pub(super) fn show_outcome(&mut self, out: Option<Outcome>) {
        let Some(ui) = self.ui.upgrade() else { return };
        self.snapped = out.as_ref().and_then(|o| o.snapped);
        let mut hint = out.as_ref().map_or(String::new(), |o| o.hint.clone());
        let had = self.shown.is_some();
        self.shown = None;
        self.ghosts.clear();
        if let Some(o) = &out {
            match &o.cmd {
                EditCommand::PlaceMany { items, .. } => self.ghosts.extend(items.iter().map(|(_, c)| c.id)),
                EditCommand::MoveMany { to, .. } => self.ghosts.extend(to.iter().map(|(id, ..)| *id)),
                _ => {}
            }
            match self.editor.preview(&o.cmd) {
                Ok(seq) => self.shown = Some(seq),
                Err(yarumi_timeline::EditError::NoOp) => {}
                Err(e) => hint = e.to_string(),
            }
        }
        let refused = !hint.is_empty() && self.shown.is_none();
        self.show_hint(&hint, refused);
        if had || self.shown.is_some() {
            let seq = self.shown.as_ref().unwrap_or(self.editor.sequence());
            if let (true, Some(sr)) = (self.audio_clock, self.audio.sample_rate()) {
                self.audio.set_live_plan(yarumi_audio::plan(&self.project, seq, sr));
            }
            let layers = self.preview_layers(seq);
            let (w, h) = self.preview_size(seq);
            self.preview.request(layers, w, h);
        }
        self.refresh_timeline(&ui);
    }

    /// Ends a drag without doing anything. Whether there was one.
    pub(super) fn cancel_drag(&mut self) -> bool {
        let was = self.drag.take().is_some() | self.transforming.take().is_some();
        if was {
            self.end_shown();
        }
        was
    }

    /// The timeline shows the real sequence again.
    pub(super) fn end_shown(&mut self) {
        let had = self.shown.take().is_some();
        self.snapped = None;
        self.ghosts.clear();
        self.show_hint("", false);
        if had {
            self.update_audio_plan();
        }
        self.refresh();
    }

    fn release(&mut self) {
        let out = self.outcome();
        let Some(d) = self.drag.take() else { return };
        match d.kind {
            Kind::Box if d.moved => self.box_select(d.from.0, d.from.1, d.now.0, d.now.1, d.mods.shift),
            Kind::Clip(h) if !d.moved => match h.click {
                Click::Only if self.selection.len() > 1 => {
                    self.selection = self.seq().together(h.clip).into_iter().collect();
                }
                Click::Remove => {
                    for id in self.seq().together(h.clip) {
                        self.selection.remove(&id);
                    }
                }
                Click::RemoveKey(prop, k) => {
                    let key = self.clip(h.clip).and_then(|c| {
                        let k = c.params.get(prop).keys.get(k)?;
                        Some(c.start + k.frame - c.source_in)
                    });
                    if let Some(frame) = key {
                        self.exec(EditCommand::RemoveKey {
                            clip: h.clip,
                            prop,
                            frame,
                        });
                    }
                }
                _ => {}
            },
            Kind::Clip(_) | Kind::Track(..) if d.moved => {
                if let Some(o) = out {
                    let placed: Option<HashSet<ClipId>> = match &o.cmd {
                        EditCommand::PlaceMany { items, .. } => Some(items.iter().map(|(_, c)| c.id).collect()),
                        _ => None,
                    };
                    if self.exec(o.cmd) {
                        let done = self.editor.undo_label().unwrap_or("");
                        let hint = if o.hint.is_empty() { "" } else { " · " };
                        self.status(format!("{done}{hint}{}", o.hint), false);
                        if let Some(ids) = placed {
                            self.selection = ids;
                        }
                    }
                }
            }
            _ => {}
        }
        self.end_shown();
    }

    /// Scrolls while a drag is held near an edge of the lanes, faster the nearer it is.
    pub(super) fn drag_tick(&mut self) {
        let Some(d) = &self.drag else { return };
        if !d.moved || matches!(d.kind, Kind::Pan | Kind::Track(..)) {
            return;
        }
        let now = d.now;
        if let Some((dx, dy)) = self.scroll_at_edge(now) {
            // The rectangle's corner stays on the frame it was put.
            if let Some(d) = self.drag.as_mut().filter(|d| matches!(d.kind, Kind::Box)) {
                d.from.0 -= dx;
                d.from.1 -= dy;
            }
            self.drag_to();
        }
    }

    /// Scrolls the lanes when the point is near their edge; by how many pixels.
    pub(super) fn scroll_at_edge(&mut self, (x, y): (f64, f64)) -> Option<(f64, f64)> {
        if self.scrolled.elapsed().as_millis() < 16 {
            return None;
        }
        self.scrolled = std::time::Instant::now();
        let pull = |v: f64, size: f64| {
            if v < EDGE {
                (v - EDGE).max(-60.0) / 3.0
            } else if v > size - EDGE {
                (v - size + EDGE).min(60.0) / 3.0
            } else {
                0.0
            }
        };
        let (dx, dy) = (pull(x, self.view.lane_w), pull(y, self.view.lane_h));
        let before = (self.view.scroll, self.view.scroll_y);
        self.view.scroll_by_px(dx);
        // Tracks only scroll as far as there are some.
        let rows = self.rows.iter().map(|r| r.h).sum::<f64>() + 32.0;
        let max = (rows - self.view.lane_h).max(0.0);
        self.view.scroll_y = (self.view.scroll_y + dy / 2.0).clamp(0.0, max);
        let went = (
            (self.view.scroll - before.0) * self.view.ppf,
            self.view.scroll_y - before.1,
        );
        (went != (0.0, 0.0)).then_some(went)
    }

    /// The nearest of `points` to snap a move by `delta` with, and what it snaps to.
    pub(super) fn snap_move(&self, points: &[i64], delta: i64, exclude: &HashSet<ClipId>) -> (i64, Option<i64>) {
        if !self.snapping {
            return (delta, None);
        }
        let to = self.snap_candidates(exclude);
        let within = (SNAP_PX / self.view.ppf).ceil() as i64;
        points
            .iter()
            .filter_map(|p| {
                let s = snap(p + delta, to.iter().copied(), within);
                to.contains(&s).then_some((s - p, s))
            })
            .min_by_key(|(d, _)| (d - delta).abs())
            .map_or((delta, None), |(d, s)| (d, Some(s)))
    }

    fn outcome(&self) -> Option<Outcome> {
        let d = self.drag.as_ref().filter(|d| d.moved)?;
        let h = match &d.kind {
            Kind::Clip(h) => h,
            Kind::Track(track, height) => {
                let height = (*height as f64 + d.now.1 - d.from.1).round().clamp(24.0, 240.0) as u32;
                return Some(Outcome {
                    cmd: EditCommand::SetTrackHeight { track: *track, height },
                    snapped: None,
                    hint: String::new(),
                });
            }
            _ => return None,
        };
        let seq = self.seq();
        let (ti, ci) = seq.find_clip(h.clip)?;
        let c = &seq.tracks[ti].clips[ci];
        let delta = (self.view.scroll + d.now.0 / self.view.ppf - h.frame).round() as i64;
        let me: HashSet<ClipId> = seq.link_group(h.clip).into_iter().collect();
        let tool = self.tool();
        let by = |n: i64| {
            let sign = if n < 0 { "−" } else { "+" };
            format!("{sign}{}", format_timecode(n.abs(), seq.rate))
        };
        let out = |cmd, snapped, hint| Some(Outcome { cmd, snapped, hint });
        let edge = |point: i64| {
            let (n, s) = self.snap_move(&[point], delta, &me);
            (n, s)
        };
        match h.part {
            Part::Body => match tool {
                Tool::Slip => out(
                    EditCommand::Slip {
                        clip: h.clip,
                        delta: -delta,
                    },
                    None,
                    format!("slip {}", by(-delta)),
                ),
                Tool::Slide => {
                    let (n, s) = edge(c.start);
                    out(
                        EditCommand::Slide { clip: h.clip, delta: n },
                        s,
                        format!("slide {}", by(n)),
                    )
                }
                Tool::Select | Tool::TrackFwd | Tool::TrackBack => self.move_outcome(d, h, delta),
                _ => None,
            },
            Part::Head => {
                let (n, s) = edge(c.start);
                let prev = ci
                    .checked_sub(1)
                    .map(|p| &seq.tracks[ti].clips[p])
                    .filter(|p| p.end() == c.start && tool == Tool::Rolling);
                let cmd = match prev {
                    // The cut at this clip's head is the tail of the clip before it.
                    Some(p) => EditCommand::Roll { clip: p.id, delta: n },
                    None => EditCommand::Trim {
                        clip: h.clip,
                        edge: Edge::Head,
                        delta: n,
                        ripple: tool == Tool::Ripple,
                    },
                };
                out(cmd, s, by(n))
            }
            Part::Tail => {
                let (n, s) = edge(c.end());
                match tool {
                    Tool::Rate => {
                        let media = matches!(
                            self.project.asset(c.asset).map(|a| &a.source),
                            Some(AssetSource::Media { .. })
                        );
                        let len = c.duration + n;
                        if !media || c.source_len.is_none() || len < 1 || n == 0 {
                            return None;
                        }
                        let speed = c.speed * c.duration as f64 / len as f64;
                        out(
                            EditCommand::SetSpeed { clip: h.clip, speed },
                            s,
                            format!("{:.0} %", speed * 100.0),
                        )
                    }
                    Tool::Rolling => out(EditCommand::Roll { clip: h.clip, delta: n }, s, by(n)),
                    _ => out(
                        EditCommand::Trim {
                            clip: h.clip,
                            edge: Edge::Tail,
                            delta: n,
                            ripple: tool == Tool::Ripple,
                        },
                        s,
                        by(n),
                    ),
                }
            }
            Part::FadeIn | Part::FadeOut => {
                let start = h.part == Part::FadeIn;
                let frames = if start { c.fade_in + delta } else { c.fade_out - delta }.max(0);
                let change = SoundChange {
                    fade_in: start.then_some(frames),
                    fade_out: (!start).then_some(frames),
                    ..Default::default()
                };
                let cmd = EditCommand::SetClipSound {
                    clips: vec![h.clip],
                    change,
                };
                let name = if start { "fade in" } else { "fade out" };
                out(cmd, None, format!("{name} {}", format_timecode(frames, seq.rate)))
            }
            Part::Transition => {
                let (s, len) = seq.tracks[ti].dissolve(ci)?;
                // It is centred on the cut, so it grows at both ends.
                let frames = (len + 2 * delta).max(1);
                debug_assert!(s <= c.start);
                let cmd = EditCommand::SetDissolve {
                    clips: me
                        .iter()
                        .copied()
                        .filter(|id| self.dissolvable([*id]).len() == 1)
                        .collect(),
                    frames,
                };
                out(
                    cmd,
                    None,
                    format!("{} {}", c.transition.name(), format_timecode(frames, seq.rate)),
                )
            }
            Part::Line(prop) | Part::Key(prop, _) => {
                let (top, bottom) = line_band(seq.tracks[ti].height as f64);
                let up = (h.y - (d.now.1 + self.view.scroll_y)) / (bottom - top);
                let to = |v: f64| line_value(prop, line_height(prop, v) + up);
                let mut params = c.params.clone();
                let p = params.get_mut(prop);
                let value = if let Part::Key(_, k) = h.part {
                    let own = *p.keys.get(k)?;
                    // Between its neighbours, inside the clip.
                    let lo = k.checked_sub(1).map_or(c.source_in, |i| p.keys[i].frame + 1);
                    let hi = p.keys.get(k + 1).map_or(c.source_in + c.duration, |n| n.frame) - 1;
                    let key = &mut p.keys[k];
                    if lo <= hi {
                        key.frame = (own.frame + delta).clamp(lo, hi);
                    }
                    key.value = to(own.value);
                    key.value
                } else if p.animated() {
                    // The stretch of line between two keys takes both along.
                    let at = c.source_frame(h.frame as i64);
                    let next = p.keys.partition_point(|k| k.frame <= at);
                    let near = [next.checked_sub(1), Some(next)];
                    for k in near.into_iter().flatten() {
                        if let Some(k) = p.keys.get_mut(k) {
                            k.value = to(k.value);
                        }
                    }
                    let shown = near.into_iter().flatten().find_map(|k| p.keys.get(k));
                    shown.map_or(0.0, |k| k.value)
                } else {
                    p.value = to(p.value);
                    p.value
                };
                let cmd = EditCommand::SetParams {
                    clip: h.clip,
                    params: Box::new(params),
                };
                out(cmd, None, format!("{} {}", prop.label(), value_text(prop, value)))
            }
        }
    }

    /// The selection moved together by `delta` and by as many tracks as the held clip. Alt copies, Ctrl inserts, Shift
    /// keeps the time.
    fn move_outcome(&self, d: &Drag, h: &Held, delta: i64) -> Option<Outcome> {
        let seq = self.seq();
        let held = seq.find_clip(h.clip)?.0;
        let kind = seq.tracks[held].kind;
        let clips: Vec<(usize, &Clip)> = seq
            .tracks
            .iter()
            .enumerate()
            .flat_map(|(t, tr)| tr.clips.iter().map(move |c| (t, c)))
            .filter(|(_, c)| self.selection.contains(&c.id))
            .collect();
        // Rows of that kind from top to bottom, and the one nearest to the pointer.
        let rows: Vec<&super::RowGeom> = self.rows.iter().filter(|r| seq.tracks[r.track].kind == kind).collect();
        let place = |t: usize| rows.iter().position(|r| r.track == t);
        let aim = (0..rows.len()).min_by_key(|i| {
            let r = rows[*i];
            (d.now.1 - d.now.1.clamp(r.y, r.y + r.h)).abs() as i64
        })?;
        let ups = clips
            .iter()
            .filter(|(t, _)| seq.tracks[*t].kind == kind)
            .filter_map(|(t, _)| place(*t));
        let (lo, hi) = (ups.clone().min()?, ups.max()?);
        let rows_by = (aim as i64 - place(held)? as i64).clamp(-(lo as i64), (rows.len() - 1 - hi) as i64);
        let onto = |t: usize| {
            let t = match place(t) {
                Some(p) => rows[(p as i64 + rows_by) as usize].track,
                None => t,
            };
            seq.tracks[t].id
        };
        let first = clips.iter().map(|(_, c)| c.start).min()?;
        let last = clips.iter().map(|(_, c)| c.end()).max()?;
        let c = seq.clip(h.clip)?;
        let copy = d.mods.alt;
        let skip = if copy { HashSet::new() } else { self.selection.clone() };
        let (delta, snapped) = if d.mods.shift {
            (0, None)
        } else {
            self.snap_move(&[c.start, c.end(), first, last], delta, &skip)
        };
        let delta = delta.max(-first);
        let mode = if d.mods.ctrl {
            PlaceMode::Insert
        } else {
            PlaceMode::Overwrite
        };
        let cmd = if copy {
            EditCommand::PlaceMany {
                items: h
                    .copies
                    .iter()
                    .map(|(t, c)| {
                        let start = c.start + delta;
                        (onto(*t), Clip { start, ..c.clone() })
                    })
                    .collect(),
                mode,
            }
        } else {
            EditCommand::MoveMany {
                to: clips.iter().map(|(t, c)| (c.id, onto(*t), c.start + delta)).collect(),
                mode,
            }
        };
        let what = match (copy, d.mods.ctrl) {
            (true, true) => "copy, insert ",
            (true, false) => "copy ",
            (false, true) => "insert ",
            _ => "",
        };
        let hint = format!("{what}at {}", format_timecode(c.start + delta, seq.rate));
        Some(Outcome { cmd, snapped, hint })
    }

    /// The selection or range rectangle being drawn.
    pub(super) fn drag_box(&self) -> Option<(f64, f64, f64, f64)> {
        let d = self.drag.as_ref().filter(|d| d.moved && matches!(d.kind, Kind::Box))?;
        let ((a, b), (c, e)) = (d.from, d.now);
        Some((a.min(c), b.min(e), (a - c).abs(), (b - e).abs()))
    }

    fn resize_track(&mut self, row: usize, what: i32, y: f64) {
        let Some(t) = self.rows.get(row).map(|r| &self.seq().tracks[r.track]) else {
            return;
        };
        if what == 0 {
            self.drag = Some(Drag {
                kind: Kind::Track(t.id, t.height),
                from: (0.0, y),
                now: (0.0, y),
                mods: Mods::default(),
                moved: true,
            });
        } else {
            self.pointer(what, 0.0, y, Mods::default());
        }
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<RefCell<App>>) {
    let a = app.clone();
    ui.on_pointer(move |what, x, y, mods| {
        let mods = Mods {
            shift: mods & 1 != 0,
            ctrl: mods & 2 != 0,
            alt: mods & 4 != 0,
        };
        a.borrow_mut().pointer(what, x as f64, y as f64, mods)
    });
    let a = app.clone();
    ui.on_resize_track(move |row, what, y| a.borrow_mut().resize_track(row as usize, what, y as f64));
    let a = app.clone();
    ui.on_select_clip(move |i| {
        let mut a = a.borrow_mut();
        if let Some(id) = a.visible.get(i as usize).copied() {
            a.selection = a.seq().together(id).into_iter().collect();
            a.refresh();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_heights_and_values_match() {
        for db in [-59.0, -24.0, -6.0, -0.5, 0.0, 3.0, 12.0] {
            assert_eq!(line_value(Prop::Volume, line_height(Prop::Volume, db)), db);
        }
        assert_eq!(line_value(Prop::Volume, 0.0), -96.0, "the bottom is silence");
        assert_eq!(
            line_value(Prop::Volume, line_height(Prop::Volume, 0.3)),
            0.0,
            "0 dB holds"
        );
        assert_eq!(line_value(Prop::Opacity, 0.4), 40.0);
        assert_eq!(
            (line_value(Prop::Opacity, 7.0), line_value(Prop::Opacity, -1.0)),
            (100.0, 0.0)
        );
    }
}
