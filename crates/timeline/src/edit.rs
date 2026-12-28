//! Frame-accurate edit operations. Every operation either fully succeeds or returns an error;
//! the `Editor` additionally applies them to a working copy so a failed edit never leaves partial state.
//! Drag-style operations (trim/roll/slip/slide/move) clamp to the legal range and return the applied delta.

use crate::model::{Clip, LinkId, Sequence, Track};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use yarumi_core::{ClipId, TrackId};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum EditError {
    #[error("clip not found")]
    ClipNotFound,
    #[error("track not found")]
    TrackNotFound,
    #[error("track {0} is locked")]
    TrackLocked(String),
    #[error("clip type does not match the track type")]
    KindMismatch,
    #[error("invalid clip: {0}")]
    InvalidClip(String),
    #[error("{0}")]
    Invalid(String),
    #[error("edit has no effect")]
    NoOp,
    #[error("set the In and Out points first")]
    NoRange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Edge {
    Head,
    Tail,
}

/// Inclusive range of legal deltas.
#[derive(Clone, Copy)]
struct Range(i64, i64);
impl Range {
    const ANY: Range = Range(i64::MIN / 4, i64::MAX / 4);
    fn at_least(self, lo: i64) -> Self {
        Range(self.0.max(lo), self.1)
    }
    fn at_most(self, hi: i64) -> Self {
        Range(self.0, self.1.min(hi))
    }
    fn clamp(self, d: i64) -> Result<i64, EditError> {
        if self.0 > self.1 {
            return Err(EditError::NoOp);
        }
        let d = d.clamp(self.0, self.1);
        if d == 0 { Err(EditError::NoOp) } else { Ok(d) }
    }
}

fn unlocked(seq: &Sequence, ti: usize) -> Result<(), EditError> {
    let t = &seq.tracks[ti];
    if t.locked {
        Err(EditError::TrackLocked(t.name.clone()))
    } else {
        Ok(())
    }
}

fn locate(seq: &Sequence, id: ClipId) -> Result<(usize, usize), EditError> {
    seq.find_clip(id).ok_or(EditError::ClipNotFound)
}

fn validate_clip(c: &Clip) -> Result<(), EditError> {
    if c.duration < 1 || c.start < 0 || c.source_in < 0 {
        return Err(EditError::InvalidClip(
            "start, duration and source in must be positive".into(),
        ));
    }
    if c.source_len.is_some_and(|l| c.source_in + c.duration > l) {
        return Err(EditError::InvalidClip("clip is longer than its source".into()));
    }
    Ok(())
}

fn insert_sorted(track: &mut Track, clip: Clip) {
    let pos = track.clips.partition_point(|c| c.start < clip.start);
    track.clips.insert(pos, clip);
}

/// Shifts clips starting at or after `from` by `by` frames.
fn shift_from(track: &mut Track, from: i64, by: i64) {
    for c in track.clips.iter_mut().filter(|c| c.start >= from) {
        c.start += by;
    }
}

/// Removes material in `[s, e)`, trimming or splitting clips that straddle the range.
pub(crate) fn clear_range(track: &mut Track, s: i64, e: i64) {
    if e <= s {
        return;
    }
    let mut out = Vec::with_capacity(track.clips.len() + 1);
    for c in std::mem::take(&mut track.clips) {
        if c.end() <= s || c.start >= e {
            out.push(c);
            continue;
        }
        let keeps_left = c.start < s;
        if keeps_left {
            let mut left = c.clone();
            left.duration = s - c.start;
            left.fade_out = 0;
            out.push(left);
        }
        if c.end() > e {
            let mut right = c.clone();
            if keeps_left {
                right.id = ClipId::new();
                right.link = None;
            }
            let cut = e - c.start;
            right.dissolve_in = 0; // its head now meets a different clip
            right.fade_in = 0;
            right.start = e;
            right.source_in += cut;
            right.duration -= cut;
            out.push(right);
        }
    }
    track.clips = out;
}

/// Splits the clip at index `ci` at `at`; returns the right half's id.
fn split(track: &mut Track, ci: usize, at: i64, link: Option<LinkId>) -> Option<ClipId> {
    let c = &mut track.clips[ci];
    if !(c.start < at && at < c.end()) {
        return None;
    }
    let mut right = c.clone();
    right.id = ClipId::new();
    right.link = link;
    right.dissolve_in = 0;
    right.fade_in = 0;
    right.start = at;
    right.source_in += at - c.start;
    right.duration = c.end() - at;
    c.duration = at - c.start;
    c.fade_out = 0;
    let id = right.id;
    track.clips.insert(ci + 1, right);
    Some(id)
}

/// Places clips, which must not overlap each other. An insert opens one gap on every track that takes a clip, as long
/// as all of them together, so they stay in step.
pub(crate) fn place(seq: &mut Sequence, items: Vec<(TrackId, Clip)>, insert: bool) -> Result<(), EditError> {
    let (Some(at), Some(end)) = (
        items.iter().map(|(_, c)| c.start).min(),
        items.iter().map(|(_, c)| c.end()).max(),
    ) else {
        return Err(EditError::NoOp);
    };
    let mut onto = Vec::with_capacity(items.len());
    for (track, clip) in items {
        let ti = seq.track_index(track).ok_or(EditError::TrackNotFound)?;
        unlocked(seq, ti)?;
        validate_clip(&clip)?;
        onto.push((ti, clip));
    }
    if insert {
        let tracks: HashSet<usize> = onto.iter().map(|(ti, _)| *ti).collect();
        let mut links: HashMap<LinkId, LinkId> = HashMap::new();
        for ti in tracks {
            let t = &mut seq.tracks[ti];
            if let Some(ci) = t.clips.iter().position(|c| c.contains(at)) {
                let link = t.clips[ci].link.map(|l| *links.entry(l).or_default());
                split(t, ci, at, link);
            }
            shift_from(t, at, end - at);
        }
    }
    for (ti, clip) in onto {
        let t = &mut seq.tracks[ti];
        clear_range(t, clip.start, clip.end());
        insert_sorted(t, clip);
    }
    Ok(())
}

/// Moves clips, each to its own track and frame, leaving gaps where they were. All of them or none.
pub(crate) fn move_many(seq: &mut Sequence, to: &[(ClipId, TrackId, i64)], insert: bool) -> Result<(), EditError> {
    let mut changed = false;
    for (id, track, start) in to {
        let (ti, ci) = locate(seq, *id)?;
        let dest = seq.track_index(*track).ok_or(EditError::TrackNotFound)?;
        if seq.tracks[ti].kind != seq.tracks[dest].kind {
            return Err(EditError::KindMismatch);
        }
        unlocked(seq, ti)?;
        changed |= dest != ti || seq.tracks[ti].clips[ci].start != *start;
    }
    if !changed {
        return Err(EditError::NoOp);
    }
    let mut items = Vec::with_capacity(to.len());
    for (id, track, start) in to {
        let (ti, ci) = locate(seq, *id)?;
        let clip = seq.tracks[ti].clips.remove(ci);
        items.push((*track, Clip { start: *start, ..clip }));
    }
    place(seq, items, insert)
}

/// Splits the clip (and its linked partners) at `at`. Right halves stay linked to each other.
pub(crate) fn razor(seq: &mut Sequence, id: ClipId, at: i64) -> Result<(), EditError> {
    let group = seq.link_group(id);
    let new_link = seq.clip(id).ok_or(EditError::ClipNotFound)?.link.map(|_| LinkId::new());
    let mut any = false;
    for cid in group {
        let (ti, ci) = locate(seq, cid)?;
        unlocked(seq, ti)?;
        any |= split(&mut seq.tracks[ti], ci, at, new_link).is_some();
    }
    if any { Ok(()) } else { Err(EditError::NoOp) }
}

/// Splits every clip under `at` on the given tracks (all tracks when `None`), skipping locked ones.
pub(crate) fn razor_tracks(seq: &mut Sequence, at: i64, only: Option<&[TrackId]>) -> Result<(), EditError> {
    let mut links: HashMap<LinkId, LinkId> = HashMap::new();
    let mut any = false;
    for t in seq
        .tracks
        .iter_mut()
        .filter(|t| !t.locked && only.is_none_or(|ids| ids.contains(&t.id)))
    {
        if let Some(ci) = t.clips.iter().position(|c| c.start < at && at < c.end()) {
            let link = t.clips[ci].link.map(|l| *links.entry(l).or_default());
            any |= split(t, ci, at, link).is_some();
        }
    }
    if any { Ok(()) } else { Err(EditError::NoOp) }
}

pub(crate) fn delete(seq: &mut Sequence, ids: &[ClipId], ripple: bool) -> Result<(), EditError> {
    let mut all: HashSet<ClipId> = HashSet::new();
    for &id in ids {
        locate(seq, id)?;
        all.extend(seq.link_group(id));
    }
    for (ti, t) in seq.tracks.iter().enumerate() {
        if t.clips.iter().any(|c| all.contains(&c.id)) {
            unlocked(seq, ti)?;
        }
    }
    for t in &mut seq.tracks {
        let mut removed: Vec<Clip> = Vec::new();
        t.clips.retain(|c| {
            let del = all.contains(&c.id);
            if del {
                removed.push(c.clone());
            }
            !del
        });
        if ripple {
            for r in removed.iter().rev() {
                shift_from(t, r.end(), -r.duration);
            }
        }
    }
    Ok(())
}

/// Moves a clip (with linked partners following in time) to `start` on `track`, overwriting what is there.
pub(crate) fn move_clip(seq: &mut Sequence, id: ClipId, track: TrackId, start: i64) -> Result<i64, EditError> {
    let (src_ti, _) = locate(seq, id)?;
    let dst_ti = seq.track_index(track).ok_or(EditError::TrackNotFound)?;
    if seq.tracks[src_ti].kind != seq.tracks[dst_ti].kind {
        return Err(EditError::KindMismatch);
    }
    let group = seq.link_group(id);
    let mut moving = Vec::new();
    let mut min_start = i64::MAX;
    for cid in &group {
        let (ti, ci) = locate(seq, *cid)?;
        unlocked(seq, ti)?;
        let dest = if *cid == id { dst_ti } else { ti };
        unlocked(seq, dest)?;
        min_start = min_start.min(seq.tracks[ti].clips[ci].start);
        moving.push((ti, dest, *cid));
    }
    let primary = seq.clip(id).ok_or(EditError::ClipNotFound)?;
    let delta = start - primary.start;
    // Never move anything before frame 0.
    let delta = delta.max(-min_start);
    if delta == 0 && src_ti == dst_ti {
        return Err(EditError::NoOp);
    }
    let mut taken = Vec::new();
    for (ti, dest, cid) in moving {
        let ci = seq.tracks[ti]
            .clips
            .iter()
            .position(|c| c.id == cid)
            .ok_or(EditError::ClipNotFound)?;
        let mut c = seq.tracks[ti].clips.remove(ci);
        c.start += delta;
        taken.push((dest, c));
    }
    for (dest, c) in taken {
        let t = &mut seq.tracks[dest];
        clear_range(t, c.start, c.end());
        insert_sorted(t, c);
    }
    Ok(delta)
}

fn neighbours(t: &Track, ci: usize) -> (Option<&Clip>, Option<&Clip>) {
    (ci.checked_sub(1).map(|i| &t.clips[i]), t.clips.get(ci + 1))
}

/// Trims a clip edge (and its linked partners). With `ripple`, later clips on the affected tracks follow.
pub(crate) fn trim(seq: &mut Sequence, id: ClipId, edge: Edge, delta: i64, ripple: bool) -> Result<i64, EditError> {
    let group = seq.link_group(id);
    let mut range = Range::ANY;
    let mut locs = Vec::new();
    for cid in group {
        let (ti, ci) = locate(seq, cid)?;
        unlocked(seq, ti)?;
        let t = &seq.tracks[ti];
        let c = &t.clips[ci];
        let (prev, next) = neighbours(t, ci);
        range = match edge {
            Edge::Head => {
                let r = range.at_least(-c.source_in).at_most(c.duration - 1);
                if ripple {
                    r
                } else {
                    r.at_least(prev.map_or(0, Clip::end) - c.start)
                }
            }
            Edge::Tail => {
                let mut r = range.at_least(1 - c.duration);
                if let Some(len) = c.source_len {
                    r = r.at_most(len - c.source_in - c.duration);
                }
                match next {
                    Some(n) if !ripple => r.at_most(n.start - c.end()),
                    _ => r,
                }
            }
        };
        locs.push((ti, ci));
    }
    let d = range.clamp(delta)?;
    for (ti, ci) in locs {
        let t = &mut seq.tracks[ti];
        let old_end = t.clips[ci].end();
        let c = &mut t.clips[ci];
        match edge {
            Edge::Head => {
                c.source_in += d;
                c.duration -= d;
                if ripple {
                    shift_from(t, old_end, -d);
                } else {
                    c.start += d;
                }
            }
            Edge::Tail => {
                c.duration += d;
                if ripple {
                    shift_from(t, old_end, d);
                }
            }
        }
    }
    Ok(d)
}

/// Rolling edit: moves the cut between a clip and the clip directly after it (on every linked track).
pub(crate) fn roll(seq: &mut Sequence, id: ClipId, delta: i64) -> Result<i64, EditError> {
    let mut r = Range::ANY;
    let mut locs = Vec::new();
    for cid in seq.link_group(id) {
        let (ti, ci) = locate(seq, cid)?;
        unlocked(seq, ti)?;
        let t = &seq.tracks[ti];
        let c = &t.clips[ci];
        r = r.at_least(1 - c.duration);
        if let Some(len) = c.source_len {
            r = r.at_most(len - c.source_in - c.duration);
        }
        let adjacent = match t.clips.get(ci + 1) {
            Some(n) if n.start == c.end() => {
                r = r.at_most(n.duration - 1).at_least(-n.source_in);
                true
            }
            Some(n) => {
                r = r.at_most(n.start - c.end());
                false
            }
            None => false,
        };
        locs.push((ti, ci, adjacent));
    }
    let d = r.clamp(delta)?;
    for (ti, ci, adjacent) in locs {
        let t = &mut seq.tracks[ti];
        t.clips[ci].duration += d;
        if adjacent {
            let n = &mut t.clips[ci + 1];
            n.start += d;
            n.source_in += d;
            n.duration -= d;
        }
    }
    Ok(d)
}

/// Slip: changes which part of the source is shown without moving the clip.
pub(crate) fn slip(seq: &mut Sequence, id: ClipId, delta: i64) -> Result<i64, EditError> {
    let group = seq.link_group(id);
    let mut r = Range::ANY;
    let mut locs = Vec::new();
    for cid in group {
        let (ti, ci) = locate(seq, cid)?;
        unlocked(seq, ti)?;
        let c = &seq.tracks[ti].clips[ci];
        r = r.at_least(-c.source_in);
        if let Some(len) = c.source_len {
            r = r.at_most(len - c.source_in - c.duration);
        }
        locs.push((ti, ci));
    }
    let d = r.clamp(delta)?;
    for (ti, ci) in locs {
        seq.tracks[ti].clips[ci].source_in += d;
    }
    Ok(d)
}

/// Slide: moves a clip (and its linked partners) between neighbours, trimming the adjacent clips to compensate.
pub(crate) fn slide(seq: &mut Sequence, id: ClipId, delta: i64) -> Result<i64, EditError> {
    let mut r = Range::ANY;
    let mut locs = Vec::new();
    for cid in seq.link_group(id) {
        let (ti, ci) = locate(seq, cid)?;
        unlocked(seq, ti)?;
        let t = &seq.tracks[ti];
        let c = &t.clips[ci];
        let (prev, next) = neighbours(t, ci);
        r = r.at_least(-c.start);
        let prev_adj = prev.is_some_and(|p| p.end() == c.start);
        let next_adj = next.is_some_and(|n| n.start == c.end());
        if let Some(p) = prev {
            if prev_adj {
                r = r.at_least(1 - p.duration);
                if let Some(len) = p.source_len {
                    r = r.at_most(len - p.source_in - p.duration);
                }
            } else {
                r = r.at_least(p.end() - c.start);
            }
        }
        if let Some(n) = next {
            if next_adj {
                r = r.at_most(n.duration - 1).at_least(-n.source_in);
            } else {
                r = r.at_most(n.start - c.end());
            }
        }
        locs.push((ti, ci, prev_adj, next_adj));
    }
    let d = r.clamp(delta)?;
    for (ti, ci, prev_adj, next_adj) in locs {
        let t = &mut seq.tracks[ti];
        t.clips[ci].start += d;
        if prev_adj {
            t.clips[ci - 1].duration += d;
        }
        if next_adj {
            let n = &mut t.clips[ci + 1];
            n.start += d;
            n.source_in += d;
            n.duration -= d;
        }
    }
    Ok(d)
}
