use std::f64::consts::FRAC_PI_2;
use std::path::PathBuf;
use yarumi_project::{AssetSource, Project};
use yarumi_timeline::{Prop, Sequence, TrackKind, dip_strength};

/// One audible clip, in output samples.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub path: PathBuf,
    /// Timeline sample range `[start, end)`.
    pub start: i64,
    pub end: i64,
    /// Source sample that plays at `start`.
    pub source_offset: i64,
    /// Source samples per timeline sample (clip speed; 1 = normal; negative = reversed, reading down from
    /// `source_offset`). Retimed audio is resampled, so its pitch changes with the speed.
    pub speed: f64,
    /// Linear gain when the clip volume is constant.
    pub gain: f32,
    /// Keyframed volume: linear gain at the start of each clip frame, interpolated per sample.
    pub envelope: Option<Envelope>,
    /// Left / right channel factors from the track pan (balance: centre is 1.0 / 1.0).
    pub balance: [f32; 2],
    /// Track the clip is on, for per-track metering.
    pub track: yarumi_core::TrackId,
    /// The track's EQ gains in dB (low, mid, high).
    pub eq: [f32; 3],
    /// The track's compressor.
    pub comp: crate::CompSettings,
    /// The bus the track feeds, or `None` for the master.
    pub bus: Option<BusMix>,
    /// The track's aux send: a bus and the linear gain of the post-fader copy sent to it.
    pub send: Option<(BusMix, f32)>,
}

/// A bus as the mixer needs it: id (for its buffer and meter), fader gain and compressor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BusMix {
    pub id: yarumi_core::TrackId,
    pub gain: f32,
    pub comp: crate::CompSettings,
}

fn comp_settings(c: &yarumi_timeline::Compressor) -> crate::CompSettings {
    crate::CompSettings {
        threshold_db: c.threshold_db as f32,
        ratio: c.ratio as f32,
        attack_ms: c.attack_ms as f32,
        release_ms: c.release_ms as f32,
        makeup_db: c.makeup_db as f32,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Envelope {
    pub gains: std::sync::Arc<[f32]>,
    /// Output samples per sequence frame.
    pub samples_per_frame: f64,
}

impl Segment {
    /// Gain for timeline sample `t`.
    pub fn gain_at(&self, t: i64) -> f32 {
        let Some(e) = &self.envelope else { return self.gain };
        let pos = (t - self.start) as f64 / e.samples_per_frame;
        let i = (pos.max(0.0) as usize).min(e.gains.len() - 1);
        let next = e.gains[(i + 1).min(e.gains.len() - 1)];
        e.gains[i] + (next - e.gains[i]) * (pos - i as f64).clamp(0.0, 1.0) as f32
    }
}

fn db_to_gain(db: f64) -> f32 {
    if db <= -96.0 { 0.0 } else { 10f64.powf(db / 20.0) as f32 }
}

/// Audible segments at `rate` Hz: audio tracks only, honouring mute, solo and disabled clips. Clips in a
/// cross dissolve are extended over its window and crossfaded with constant power; clips in a dip fade
/// linearly to silence at the cut (envelope values sit on frame boundaries).
pub fn plan(project: &Project, seq: &Sequence, rate: u32) -> Vec<Segment> {
    plan_at(project, seq, rate, 0)
}

/// Nesting deeper than this plays nothing (a guard; cycles are refused when clips are placed).
const MAX_NEST_DEPTH: u32 = 8;

fn plan_at(project: &Project, seq: &Sequence, rate: u32, depth: u32) -> Vec<Segment> {
    let audio = || seq.tracks.iter().filter(|t| t.kind == TrackKind::Audio);
    let any_solo = audio().any(|t| t.solo);
    let s = |f| seq.rate.frame_to_sample(f, rate);
    let mut out = Vec::new();
    for t in audio().filter(|t| !t.muted && (!any_solo || t.solo)) {
        // A track on a muted bus is silent; a route to a bus that no longer exists goes to the master.
        let bus = t.bus.and_then(|id| seq.buses.iter().find(|b| b.id == id));
        if bus.is_some_and(|b| b.muted) {
            continue;
        }
        let mix = |b: &yarumi_timeline::Bus| BusMix {
            id: b.id,
            gain: db_to_gain(b.volume),
            comp: comp_settings(&b.comp),
        };
        let bus = bus.map(mix);
        let send = t.send.and_then(|s| {
            let b = seq.buses.iter().find(|b| b.id == s.bus && !b.muted)?;
            Some((mix(b), db_to_gain(s.level)))
        });
        for (i, c) in t.clips.iter().enumerate() {
            if !c.enabled {
                continue;
            }
            if let Some(AssetSource::Sequence { id }) = project.asset(c.asset).map(|a| &a.source) {
                if let Some(inner) = project.sequence(*id).filter(|_| depth < MAX_NEST_DEPTH) {
                    let window = (s(c.start), s(c.end()));
                    let volume = seq.param(c, Prop::Volume, c.start);
                    let segs = nested(
                        project,
                        inner,
                        rate,
                        depth,
                        t,
                        volume,
                        s(c.start) - s(c.source_in),
                        window,
                    );
                    out.extend(segs.into_iter().map(|seg| Segment { bus, send, ..seg }));
                }
                continue;
            }
            let Some(AssetSource::Media { path, info }) = project.asset(c.asset).map(|a| &a.source) else {
                continue;
            };
            if info.audio.is_none() {
                continue;
            }
            // Cross dissolves overlap the clips and crossfade with constant power; dips keep each clip on
            // its own side of the cut and fade it linearly to silence at the cut.
            let dip = |i: usize| t.clips.get(i).is_some_and(|b| b.transition.dip_colour().is_some());
            let (dip_in, dip_out) = (dip(i), dip(i + 1));
            let fade_in = t.dissolve(i);
            let fade_out = t.dissolve(i + 1);
            let first = fade_in.filter(|_| !dip_in).map_or(c.start, |(s, _)| s);
            let last = fade_out.filter(|_| !dip_out).map_or(c.end(), |(s, len)| s + len);
            let progress = |f: i64, (s, len): (i64, i64)| ((f - s) as f64 / len as f64).clamp(0.0, 1.0);
            let fader = db_to_gain(t.volume);
            let gain = |f: i64| {
                let mut g = db_to_gain(seq.param(c, Prop::Volume, f)) * fader;
                if let Some(w) = fade_in {
                    g *= if dip_in {
                        1.0 - dip_strength(w, c.start, f as f64)
                    } else {
                        (progress(f, w) * FRAC_PI_2).sin()
                    } as f32;
                }
                if let Some(w) = fade_out {
                    g *= if dip_out {
                        1.0 - dip_strength(w, c.end(), f as f64)
                    } else {
                        (progress(f, w) * FRAC_PI_2).cos()
                    } as f32;
                }
                g
            };
            let shaped = !c.params.volume.is_still() || fade_in.is_some() || fade_out.is_some();
            let seg = Segment {
                path: path.clone(),
                start: s(first),
                end: s(last),
                // Reversed: start from the end of the first frame shown and read backwards.
                source_offset: if c.reversed {
                    (s(c.play_frame(first) + 1) as f64 * c.speed).round() as i64
                } else {
                    (s(c.source_frame(first)) as f64 * c.speed).round() as i64
                },
                speed: if c.reversed { -c.speed } else { c.speed },
                gain: db_to_gain(seq.param(c, Prop::Volume, c.start)) * fader,
                balance: [(1.0 - t.pan).min(1.0) as f32, (1.0 + t.pan).min(1.0) as f32],
                track: t.id,
                eq: t.eq.map(|g| g as f32),
                comp: comp_settings(&t.comp),
                bus,
                send,
                envelope: shaped.then(|| Envelope {
                    gains: (first..=last).map(gain).collect(),
                    samples_per_frame: rate as f64 / seq.rate.to_f64(),
                }),
            };
            if c.ramped() {
                out.extend(ramp_segments(
                    c,
                    seg,
                    (first, last),
                    &s,
                    rate as f64 / seq.rate.to_f64(),
                ));
            } else {
                out.push(seg);
            }
        }
    }
    out
}

/// A speed-ramped clip as one segment per run of frames with the same ramp value, each reading the media
/// at the ramped position and speed. Silent once the ramp runs past the end of the media (the picture
/// holds its last frame there).
fn ramp_segments(
    c: &yarumi_timeline::Clip,
    whole: Segment,
    (first, last): (i64, i64),
    s: &dyn Fn(i64) -> i64,
    samples_per_frame: f64,
) -> Vec<Segment> {
    let m = |f: i64| c.params.value(yarumi_timeline::Prop::Ramp, c.source_frame(f)) / 100.0;
    let len = c.source_len.map_or(f64::INFINITY, |l| l as f64);
    let mut out: Vec<Segment> = Vec::new();
    let mut pos = c.ramp_pos(first.max(c.start)) - (c.start - first).max(0) as f64 * m(c.start);
    let mut run = first;
    while run < last {
        let rate = m(run);
        let mut end = run + 1;
        while end < last && m(end) == rate {
            end += 1;
        }
        if pos < len - 1.0 {
            let speed = c.speed * rate;
            let offset = if c.reversed { len - pos } else { pos };
            let envelope = whole.envelope.as_ref().map(|e| {
                let from = (run - first) as usize;
                let to = ((end - first) as usize).min(e.gains.len() - 1);
                Envelope {
                    gains: e.gains[from..=to].into(),
                    samples_per_frame,
                }
            });
            out.push(Segment {
                start: s(run),
                end: s(end),
                source_offset: (offset * samples_per_frame * c.speed).round() as i64,
                speed: if c.reversed { -speed } else { speed },
                envelope,
                ..whole.clone()
            });
        }
        pos += (end - run) as f64 * rate;
        run = end;
    }
    out
}

/// The nested sequence's segments moved into the clip's place and cut to it: they play through the
/// outer track (its fader, pan, EQ, compressor and bus) with the clip's volume at its start.
// shortcut: inside a nest, the inner tracks' EQ, compressors and buses are replaced by the outer track's,
// and the outer clip's keyframed volume and transitions are not applied; carry both when nests need them.
#[allow(clippy::too_many_arguments)]
fn nested(
    project: &Project,
    inner: &Sequence,
    rate: u32,
    depth: u32,
    t: &yarumi_timeline::Track,
    volume: f64,
    shift: i64,
    (lo, hi): (i64, i64),
) -> Vec<Segment> {
    let g = db_to_gain(volume) * db_to_gain(t.volume);
    let bal = [(1.0 - t.pan).min(1.0) as f32, (1.0 + t.pan).min(1.0) as f32];
    plan_at(project, inner, rate, depth + 1)
        .into_iter()
        .filter_map(|mut seg| {
            seg.start += shift;
            seg.end = (seg.end + shift).min(hi);
            let cut = (lo - seg.start).max(0);
            seg.start += cut;
            seg.source_offset += (cut as f64 * seg.speed).round() as i64;
            if seg.start >= seg.end {
                return None;
            }
            seg.gain *= g;
            if let Some(e) = &mut seg.envelope {
                let skip = (cut as f64 / e.samples_per_frame).round() as usize;
                let gains: Vec<f32> = e.gains.iter().skip(skip).map(|v| v * g).collect();
                e.gains = if gains.is_empty() {
                    vec![0.0].into()
                } else {
                    gains.into()
                };
            }
            seg.balance = [seg.balance[0] * bal[0], seg.balance[1] * bal[1]];
            seg.track = t.id;
            seg.eq = t.eq.map(|v| v as f32);
            seg.comp = comp_settings(&t.comp);
            Some(seg)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use yarumi_core::AssetId;
    use yarumi_media::{AudioInfo, MediaInfo};
    use yarumi_project::Asset;
    use yarumi_timeline::{Clip, EditCommand, Editor, PlaceMode};

    #[test]
    fn plan_respects_mute_solo_and_sample_positions() {
        let mut p = Project::new("t");
        let info = MediaInfo {
            container: "wav".into(),
            duration: None,
            bit_rate: 0,
            video: None,
            audio: Some(AudioInfo {
                codec: "pcm".into(),
                sample_rate: 48000,
                channels: 2,
            }),
        };
        let a = Asset {
            id: AssetId::new(),
            name: "a".into(),
            source: AssetSource::Media {
                path: "a.wav".into(),
                info,
            },
        };
        let id = a.id;
        p.assets.push(a);
        let mut ed = Editor::new(p.sequences[0].clone()); // 30 fps
        let (a1, a2) = (ed.sequence().tracks[3].id, ed.sequence().tracks[4].id);
        let mut c = Clip::new(id, "a", 30, 60, Some(300));
        c.source_in = 15;
        ed.execute(EditCommand::Place {
            track: a1,
            clip: c,
            mode: PlaceMode::Overwrite,
        })
        .unwrap();
        ed.execute(EditCommand::Place {
            track: a2,
            clip: Clip::new(id, "b", 0, 10, Some(300)),
            mode: PlaceMode::Overwrite,
        })
        .unwrap();
        let segs = plan(&p, ed.sequence(), 48_000);
        assert_eq!(segs.len(), 2);
        assert_eq!(
            (segs[0].start, segs[0].end, segs[0].source_offset),
            (48_000, 144_000, 24_000)
        );
        let flags = |track, muted, solo| EditCommand::SetTrackFlags {
            track,
            locked: None,
            hidden: None,
            muted,
            solo,
            targeted: None,
        };

        // Nesting: the sequence so far, placed 2 s into a new sequence starting 1 s into the nest
        // (frame 30) and cut after 1.5 s, plays the A1 clip moved and trimmed, through the outer track.
        let mut inner_p = p.clone();
        inner_p.sequences[0] = ed.sequence().clone();
        let nest = Asset {
            id: AssetId::new(),
            name: "nest".into(),
            source: AssetSource::Sequence {
                id: inner_p.sequences[0].id,
            },
        };
        let nest_id = nest.id;
        inner_p.assets.push(nest);
        let mut outer = Editor::new(Sequence::new("outer", ed.sequence().rate, 1920, 1080));
        let oa1 = outer.sequence().tracks[3].id;
        let mut nc = Clip::new(nest_id, "nest", 60, 45, Some(90));
        nc.source_in = 30;
        outer
            .execute(EditCommand::Place {
                track: oa1,
                clip: nc,
                mode: PlaceMode::Overwrite,
            })
            .unwrap();
        outer
            .execute(EditCommand::SetTrackMix {
                track: oa1,
                volume: Some(-6.0),
                pan: None,
            })
            .unwrap();
        let segs = plan(&inner_p, outer.sequence(), 48_000);
        // A2's clip (frames 0..10) is before the nest's in point; A1's clip (30..90) starts right at it.
        assert_eq!(segs.len(), 1, "{segs:?}");
        assert_eq!(
            (segs[0].start, segs[0].end, segs[0].source_offset),
            (96_000, 168_000, 24_000)
        );
        assert_eq!((segs[0].track, segs[0].gain), (oa1, db_to_gain(-6.0)));

        ed.execute(flags(a2, None, Some(true))).unwrap();
        assert_eq!(plan(&p, ed.sequence(), 48_000).len(), 1, "solo A2 silences A1");
        ed.execute(flags(a2, Some(true), None)).unwrap();
        assert!(
            plan(&p, ed.sequence(), 48_000).is_empty(),
            "muted solo track is silent too"
        );
    }
}

#[cfg(test)]
mod envelope_tests {
    use super::*;

    #[test]
    fn envelope_interpolates_between_frames() {
        let seg = Segment {
            path: "x".into(),
            start: 1000,
            end: 1300,
            source_offset: 0,
            speed: 1.0,
            gain: 1.0,
            envelope: Some(Envelope {
                gains: vec![0.0, 1.0, 1.0].into(),
                samples_per_frame: 100.0,
            }),
            balance: [1.0, 1.0],
            track: yarumi_core::TrackId::new(),
            eq: [0.0; 3],
            comp: crate::CompSettings {
                threshold_db: 0.0,
                ratio: 1.0,
                attack_ms: 10.0,
                release_ms: 100.0,
                makeup_db: 0.0,
            },
            bus: None,
            send: None,
        };
        assert_eq!(seg.gain_at(1000), 0.0);
        assert_eq!(seg.gain_at(1050), 0.5);
        assert_eq!(seg.gain_at(1250), 1.0);
        assert_eq!(db_to_gain(-6.0), 10f32.powf(-0.3));
        assert_eq!(db_to_gain(-96.0), 0.0);
    }
}

#[cfg(test)]
mod dissolve_tests {
    use super::*;
    use yarumi_core::AssetId;
    use yarumi_media::{AudioInfo, MediaInfo};
    use yarumi_project::Asset;
    use yarumi_timeline::{Clip, EditCommand, Editor, PlaceMode};

    #[test]
    fn dissolve_extends_and_crossfades_segments() {
        let mut p = Project::new("t");
        let a = Asset {
            id: AssetId::new(),
            name: "a".into(),
            source: AssetSource::Media {
                path: "a.wav".into(),
                info: MediaInfo {
                    container: "wav".into(),
                    duration: None,
                    bit_rate: 0,
                    video: None,
                    audio: Some(AudioInfo {
                        codec: "pcm".into(),
                        sample_rate: 48000,
                        channels: 2,
                    }),
                },
            },
        };
        let id = a.id;
        p.assets.push(a);
        let mut ed = Editor::new(p.sequences[0].clone()); // 30 fps
        let a1 = ed.sequence().tracks[3].id;
        let place = |ed: &mut Editor, c: Clip| {
            ed.execute(EditCommand::Place {
                track: a1,
                clip: c,
                mode: PlaceMode::Overwrite,
            })
            .unwrap()
        };
        place(&mut ed, Clip::new(id, "a", 0, 30, Some(300)));
        let mut b = Clip::new(id, "b", 30, 30, Some(300));
        b.source_in = 60;
        let bid = b.id;
        place(&mut ed, b);
        ed.execute(EditCommand::SetDissolve {
            clips: vec![bid],
            frames: 10,
        })
        .unwrap();
        let segs = plan(&p, ed.sequence(), 48_000);
        let spf = 1600; // samples per frame at 30 fps
        assert_eq!((segs[0].start, segs[0].end), (0, 35 * spf));
        assert_eq!(
            (segs[1].start, segs[1].end, segs[1].source_offset),
            (25 * spf, 60 * spf, 55 * spf)
        );
        // Constant power: at the cut both are at -3 dB, and the squares sum to 1 across the window.
        let cut = 30 * spf;
        assert!((segs[0].gain_at(cut) - 0.5f32.sqrt()).abs() < 1e-3);
        for t in [25 * spf, 28 * spf + 77, cut, 34 * spf] {
            let (g0, g1) = (segs[0].gain_at(t), segs[1].gain_at(t));
            assert!(
                (g0 * g0 + g1 * g1 - 1.0).abs() < 0.02,
                "power {} at {t}",
                g0 * g0 + g1 * g1
            );
        }
        assert_eq!(segs[1].gain_at(40 * spf), 1.0);

        // Dip: silence at the cut, the outgoing clip only in the first half.
        ed.execute(EditCommand::SetTransition {
            clips: vec![bid],
            kind: yarumi_timeline::Transition::DipToBlack,
            frames: 10,
        })
        .unwrap();
        let segs = plan(&p, ed.sequence(), 48_000);
        assert_eq!(
            (segs[0].end, segs[1].start, segs[1].source_offset),
            (cut, cut, 60 * spf)
        );
        assert_eq!(segs[1].gain_at(cut), 0.0);
        assert!(
            (segs[0].gain_at(27 * spf) - 0.6).abs() < 1e-3,
            "{}",
            segs[0].gain_at(27 * spf)
        );
        assert!(
            (segs[1].gain_at(33 * spf) - 0.6).abs() < 1e-3,
            "{}",
            segs[1].gain_at(33 * spf)
        );
    }
}

#[cfg(test)]
mod mix_tests {
    use super::*;
    use yarumi_core::AssetId;
    use yarumi_media::{AudioInfo, MediaInfo};
    use yarumi_project::Asset;
    use yarumi_timeline::{Clip, EditCommand, Editor};

    #[test]
    fn track_fader_and_pan_reach_segments() {
        let mut p = Project::new("t");
        let a = Asset {
            id: AssetId::new(),
            name: "a".into(),
            source: AssetSource::Media {
                path: "a.wav".into(),
                info: MediaInfo {
                    container: "wav".into(),
                    duration: None,
                    bit_rate: 0,
                    video: None,
                    audio: Some(AudioInfo {
                        codec: "pcm".into(),
                        sample_rate: 48000,
                        channels: 2,
                    }),
                },
            },
        };
        let id = a.id;
        p.assets.push(a);
        let mut ed = Editor::new(p.sequences[0].clone());
        let a1 = ed.sequence().tracks[3].id;
        ed.execute(EditCommand::Place {
            track: a1,
            clip: Clip::new(id, "a", 0, 30, Some(300)),
            mode: yarumi_timeline::PlaceMode::Overwrite,
        })
        .unwrap();
        ed.execute(EditCommand::SetTrackMix {
            track: a1,
            volume: Some(-6.0),
            pan: Some(-0.5),
        })
        .unwrap();
        let seg = &plan(&p, ed.sequence(), 48_000)[0];
        assert_eq!(seg.gain, db_to_gain(-6.0));
        assert_eq!(seg.balance, [1.0, 0.5]);
        assert_eq!(seg.bus, None);

        // Routed to a bus: the segment carries the bus fader; a muted bus silences the track.
        ed.execute(EditCommand::AddBus).unwrap();
        let mut bus = ed.sequence().buses[0].clone();
        ed.execute(EditCommand::SetTrackBus {
            track: a1,
            bus: Some(bus.id),
        })
        .unwrap();
        bus.volume = -12.0;
        ed.execute(EditCommand::SetBus { bus: bus.clone() }).unwrap();
        let routed = plan(&p, ed.sequence(), 48_000)[0].bus.expect("routed");
        assert_eq!((routed.id, routed.gain), (bus.id, db_to_gain(-12.0)));
        bus.muted = true;
        ed.execute(EditCommand::SetBus { bus }).unwrap();
        assert!(plan(&p, ed.sequence(), 48_000).is_empty());
        ed.undo();
        ed.undo();
        ed.undo();
        let pan_only = EditCommand::SetTrackMix {
            track: a1,
            volume: None,
            pan: Some(9.0),
        };
        ed.execute(pan_only).unwrap();
        assert_eq!(ed.sequence().tracks[3].pan, 1.0, "clamped");
        assert_eq!(plan(&p, ed.sequence(), 48_000)[0].balance, [0.0, 1.0]);
    }
}
