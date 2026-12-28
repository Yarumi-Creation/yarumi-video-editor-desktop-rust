use crate::anim::{Interp, Prop};
use crate::edit::{self, Edge, EditError};
use crate::model::{Clip, LinkId, Marker, Sequence, TextStyle, TrackKind, Transition};
use serde::{Deserialize, Serialize};
use yarumi_core::{ClipId, TrackId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaceMode {
    /// Pushes later material to the right.
    Insert,
    /// Replaces material under the new clip.
    Overwrite,
}

/// Largest boost or cut of a track EQ band, in dB.
pub const EQ_RANGE_DB: f64 = 18.0;

/// See `EditCommand::SetClipSound`. Fades are in frames.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SoundChange {
    pub gain: Option<f64>,
    pub muted: Option<bool>,
    pub fade_in: Option<i64>,
    pub fade_out: Option<i64>,
    pub shape: Option<crate::FadeShape>,
    pub keep_pitch: Option<bool>,
}

/// Lowest and highest clip gain, in dB.
pub const GAIN_RANGE_DB: (f64, f64) = (-60.0, 36.0);

/// Typed, serializable edit command. Every change to a sequence goes through one of these.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)] // one command per user action; boxing the clip would only add noise
pub enum EditCommand {
    /// The pins that bend a clip's picture, all at once.
    SetPuppet {
        clip: ClipId,
        puppet: Option<crate::Puppet>,
    },
    /// What was measured in a clip's sound; `None` forgets it.
    SetSound {
        clip: ClipId,
        sound: Option<crate::Sound>,
    },
    /// A clip's motion tracks.
    SetTrackers {
        clip: ClipId,
        trackers: Vec<crate::MotionTrack>,
    },
    /// The composition's controls, in the order they are shown.
    SetControls {
        controls: Vec<crate::Control>,
    },
    /// A clip's value for a control of its composition; `None` goes back to the composition's own.
    SetSetting {
        clip: ClipId,
        control: u32,
        value: Option<crate::Setting>,
    },
    AddTrack {
        kind: TrackKind,
    },
    RemoveTrack {
        track: TrackId,
    },
    RenameTrack {
        track: TrackId,
        name: String,
    },
    /// Swaps a track with the next one of its kind (`up`: drawn over it).
    MoveTrack {
        track: TrackId,
        up: bool,
    },
    /// Adds each clip on a new track with that name: picture layers right above `above` (or on top), sound
    /// layers at the end.
    AddLayers {
        items: Vec<(TrackKind, String, Clip)>,
        above: Option<TrackId>,
    },
    /// Background and length (at least one frame) of a composition.
    SetComposition {
        comp: crate::Composition,
    },
    /// Replaces a composition's node graph.
    SetGraph {
        graph: Option<crate::NodeGraph>,
    },
    /// Makes a layer follow another one, or none (see `LayerProps::parent`).
    SetParent {
        clip: ClipId,
        parent: Option<ClipId>,
        frame: i64,
    },
    /// Makes a layer point at, reach for or move along another one, or stops doing so.
    SetTie {
        clip: ClipId,
        tie: Option<crate::Tie>,
    },
    /// Whether a layer keeps its own rotation and size when its parent turns and grows.
    SetInherit {
        clip: ClipId,
        own_turn: bool,
        own_size: bool,
        frame: i64,
    },
    /// Blurs what moves in clips, or stops doing so.
    SetMotionBlur {
        clips: Vec<ClipId>,
        on: bool,
    },
    /// Shows a clip from its pictures at several moments, or stops doing so.
    SetTimeFx {
        clip: ClipId,
        time: Option<crate::TimeFx>,
    },
    /// Cuts a layer out by another layer's picture, or stops doing so.
    SetMatte {
        clip: ClipId,
        matte: Option<crate::Matte>,
    },
    /// Puts a layer into space or back into the plane of the picture.
    SetSpace {
        clip: ClipId,
        on: bool,
    },
    /// Colour of a solid or a light, in place of its asset's.
    SetFill {
        clip: ClipId,
        fill: [u8; 4],
    },
    SetLight {
        clip: ClipId,
        kind: crate::LightKind,
    },
    SetLabel {
        clips: Vec<ClipId>,
        label: u8,
    },
    /// Changes the frame size (even, 16–8192 per side) and rate. Clips keep their pixel offsets and are refitted, and
    /// stay where they are in time. The caller checks that nested sequences have the same rate.
    SetFormat {
        rate: yarumi_core::FrameRate,
        width: u32,
        height: u32,
    },
    RenameSequence {
        name: String,
    },
    SetTrackFlags {
        track: TrackId,
        locked: Option<bool>,
        hidden: Option<bool>,
        muted: Option<bool>,
        solo: Option<bool>,
        targeted: Option<bool>,
    },
    /// Audio track fader (dB) and pan; `None` leaves a value unchanged.
    SetTrackMix {
        track: TrackId,
        volume: Option<f64>,
        pan: Option<f64>,
    },
    /// Audio track EQ gains in dB (low, mid, high), each clamped to ±`EQ_RANGE_DB`.
    SetTrackEq {
        track: TrackId,
        eq: [f64; 3],
    },
    /// Audio track compressor, clamped to its ranges.
    SetTrackComp {
        track: TrackId,
        comp: crate::Compressor,
    },
    /// Audio track filters and room, clamped to their ranges.
    SetTrackFx {
        track: TrackId,
        fx: crate::TrackFx,
    },
    /// Master peak limiter on or off.
    SetLimiter {
        on: bool,
    },
    /// Adds a bus named "Bus N".
    AddBus,
    /// Removes a bus; tracks routed to it go back to the master.
    RemoveBus {
        bus: TrackId,
    },
    /// Replaces a bus's name, fader, mute and compressor (clamped).
    SetBus {
        bus: crate::Bus,
    },
    /// Routes an audio track to a bus, or to the master with `None`.
    SetTrackBus {
        track: TrackId,
        bus: Option<TrackId>,
    },
    /// Sets or removes an audio track's aux send (level clamped to −96..12 dB).
    SetTrackSend {
        track: TrackId,
        send: Option<crate::AuxSend>,
    },
    Place {
        track: TrackId,
        clip: Clip,
        mode: PlaceMode,
    },
    /// Several clips in one undo step (e.g. linked video + audio from one file).
    PlaceMany {
        items: Vec<(TrackId, Clip)>,
        mode: PlaceMode,
    },
    Razor {
        clip: ClipId,
        at: i64,
    },
    RazorAll {
        at: i64,
    },
    RazorTracks {
        tracks: Vec<TrackId>,
        at: i64,
    },
    Delete {
        clips: Vec<ClipId>,
        ripple: bool,
    },
    Move {
        clip: ClipId,
        track: TrackId,
        start: i64,
    },
    /// Several clips at once, each to a track of its kind and a frame.
    MoveMany {
        to: Vec<(ClipId, TrackId, i64)>,
        mode: PlaceMode,
    },
    /// Links clips, so that they are edited together, or with `None` takes them and their partners apart.
    SetLink {
        clips: Vec<ClipId>,
        link: Option<LinkId>,
    },
    /// Makes clips one group (see `Clip::group`), or with `None` dissolves the groups they are in.
    SetGroup {
        clips: Vec<ClipId>,
        group: Option<LinkId>,
    },
    /// Sound of clips; `None` leaves a value as it is.
    SetClipSound {
        clips: Vec<ClipId>,
        change: SoundChange,
    },
    /// Master fader (dB) and mute.
    SetMaster {
        volume: f64,
        muted: bool,
    },
    /// A copy of a track with its clips, over a picture track or below a sound track.
    DuplicateTrack {
        track: TrackId,
    },
    /// Height of a track on the timeline, in pixels.
    SetTrackHeight {
        track: TrackId,
        height: u32,
    },
    Trim {
        clip: ClipId,
        edge: Edge,
        delta: i64,
        ripple: bool,
    },
    Roll {
        clip: ClipId,
        delta: i64,
    },
    Slip {
        clip: ClipId,
        delta: i64,
    },
    Slide {
        clip: ClipId,
        delta: i64,
    },
    SetClipEnabled {
        clip: ClipId,
        enabled: bool,
    },
    /// Sets a parameter at sequence frame `frame`: a keyframe if animated, else the constant value.
    SetParam {
        clip: ClipId,
        prop: Prop,
        frame: i64,
        value: f64,
    },
    /// Turns keyframing on (keyframe at `frame`) or off (constant = value at `frame`).
    SetAnimated {
        clip: ClipId,
        prop: Prop,
        frame: i64,
        on: bool,
    },
    RemoveKey {
        clip: ClipId,
        prop: Prop,
        frame: i64,
    },
    SetInterp {
        clip: ClipId,
        prop: Prop,
        frame: i64,
        interp: Interp,
    },
    /// Gives a parameter a formula, or removes it (see `crate::expr`).
    SetExpr {
        clip: ClipId,
        prop: Prop,
        expr: Option<String>,
    },
    /// Moves a keyframe from sequence frame `from` to `to` (clamped to the clip).
    MoveKey {
        clip: ClipId,
        prop: Prop,
        from: i64,
        to: i64,
    },
    /// Retimes a clip and its linked partners (speed 0.1–10). Slowing down lengthens the clips, which
    /// must not run into the next clip on their track.
    SetSpeed {
        clip: ClipId,
        speed: f64,
    },
    /// Reverse playback on or off for a clip and its linked partners (media clips only).
    SetReversed {
        clip: ClipId,
        on: bool,
    },
    /// Frame blending on or off for each clip; with `flow` it follows the motion.
    SetFrameBlend {
        clips: Vec<ClipId>,
        on: bool,
        #[serde(default)]
        flow: bool,
    },
    /// How each clip combines with the picture below it.
    SetBlendMode {
        clips: Vec<ClipId>,
        mode: crate::BlendMode,
    },
    /// Gives each clip the look and sound of another one (see `Clip::take_attributes`).
    PasteAttributes {
        items: Vec<(ClipId, Box<Clip>)>,
    },
    /// Filter-plugin effects of a clip (the whole list, in order).
    SetEffects {
        clip: ClipId,
        effects: Vec<crate::PluginEffect>,
    },
    /// Replaces every parameter in one undo step (animation presets, keyframe graph edits).
    SetParams {
        clip: ClipId,
        params: Box<crate::ClipParams>,
    },
    /// Restores every parameter to its default.
    ResetParams {
        clip: ClipId,
    },
    /// Text of a title clip.
    SetText {
        clip: ClipId,
        text: String,
    },
    /// Text look of a title clip (size clamped to `TextStyle::SIZE_RANGE`).
    SetTextStyle {
        clip: ClipId,
        style: TextStyle,
    },
    /// Settings of a particles clip; with `params` also its numbers (a preset).
    SetParticles {
        clip: ClipId,
        particles: crate::Particles,
        params: Option<Box<crate::ParticleParams>>,
    },
    /// Look of a pattern clip.
    SetPattern {
        clip: ClipId,
        pattern: crate::Pattern,
    },
    /// Input LUT of each clip; `None` removes it.
    SetLut {
        clips: Vec<ClipId>,
        lut: Option<std::path::PathBuf>,
    },
    /// Tone curves of each clip.
    SetCurves {
        clips: Vec<ClipId>,
        curves: crate::Curves,
    },
    /// Lift / gamma / gain wheels of each clip.
    SetWheels {
        clips: Vec<ClipId>,
        wheels: crate::ColorWheels,
    },
    /// Chroma key of each clip; `None` removes it.
    SetKey {
        clips: Vec<ClipId>,
        key: Option<crate::ChromaKey>,
    },
    /// Shape mask of each clip; `None` removes it.
    SetMask {
        clips: Vec<ClipId>,
        mask: Option<crate::Mask>,
    },
    /// One more mask on the clip, which is then the edited one.
    AddMask {
        clip: ClipId,
        mask: crate::Mask,
        op: crate::MaskOp,
    },
    /// Chooses which of the clip's masks is edited and what that one does to those before it.
    EditMask {
        clip: ClipId,
        index: usize,
        op: crate::MaskOp,
    },
    /// Multicam cut: from frame `at` on, the clip (split there, with its linked partners, unless `at` is
    /// its start) shows `angle` of its nested sequence (`None` draws every track).
    SetAngle {
        clip: ClipId,
        at: i64,
        angle: Option<u8>,
    },
    /// Cross dissolve into each clip from the clip before it, in frames; 0 removes it.
    SetDissolve {
        clips: Vec<ClipId>,
        frames: i64,
    },
    /// Sets the head transition's kind and length together (one undo step).
    SetTransition {
        clips: Vec<ClipId>,
        kind: Transition,
        frames: i64,
    },
    AddMarker {
        frame: i64,
        name: String,
    },
    SetInOut {
        in_point: Option<i64>,
        out_point: Option<i64>,
    },
    /// Removes everything between the In and Out points on unlocked tracks. Extract (`ripple`) also closes
    /// the gap and clears the points; lift leaves the gap.
    LiftRange {
        ripple: bool,
    },
}

impl EditCommand {
    pub fn label(&self) -> &'static str {
        use EditCommand::*;
        match self {
            AddTrack { .. } => "Add Track",
            RemoveTrack { .. } => "Delete Track",
            RenameTrack { .. } => "Rename Track",
            MoveTrack { .. } => "Reorder Layers",
            AddLayers { .. } => "Add Layer",
            SetComposition { .. } => "Composition Settings",
            SetGraph { .. } => "Node Graph",
            SetParticles { .. } => "Particles",
            SetPattern { .. } => "Pattern",
            SetPuppet { .. } => "Puppet Pins",
            SetSound { .. } => "Sound Measurement",
            SetTrackers { .. } => "Motion Track",
            SetControls { .. } => "Template Controls",
            SetSetting { .. } => "Template Setting",
            SetExpr { expr: None, .. } => "Remove Formula",
            SetExpr { .. } => "Formula",
            SetParent { .. } => "Parent Layer",
            SetTie { .. } => "Tie Layer",
            SetInherit { .. } => "Follow Parent",
            SetMotionBlur { .. } => "Motion Blur",
            SetTimeFx { .. } => "Time Effect",
            SetMatte { matte: None, .. } => "Remove Matte",
            SetMatte { .. } => "Track Matte",
            SetSpace { .. } => "3D Layer",
            SetFill { .. } => "Colour",
            SetLight { .. } => "Light",
            SetLabel { .. } => "Layer Label",
            RenameSequence { .. } => "Rename Sequence",
            SetFormat { .. } => "Sequence Settings",
            SetTrackFlags { .. } => "Track Settings",
            SetTrackMix { .. } => "Track Mix",
            SetTrackEq { .. } => "Track EQ",
            SetTrackComp { .. } => "Track compressor",
            SetTrackFx { .. } => "Track effects",
            SetLimiter { .. } => "Master limiter",
            AddBus => "Add Bus",
            RemoveBus { .. } => "Delete Bus",
            SetBus { .. } => "Bus Mix",
            SetTrackBus { .. } => "Track Routing",
            SetTrackSend { .. } => "Aux Send",
            Place {
                mode: PlaceMode::Insert,
                ..
            }
            | PlaceMany {
                mode: PlaceMode::Insert,
                ..
            } => "Insert",
            Place {
                mode: PlaceMode::Overwrite,
                ..
            }
            | PlaceMany {
                mode: PlaceMode::Overwrite,
                ..
            } => "Overwrite",
            Razor { .. } | RazorAll { .. } | RazorTracks { .. } => "Razor",
            Delete { ripple: true, .. } => "Ripple Delete",
            Delete { .. } => "Delete",
            Move { .. } | MoveMany { .. } => "Move",
            SetLink { link: None, .. } => "Unlink",
            SetLink { .. } => "Link",
            SetGroup { group: None, .. } => "Ungroup",
            SetGroup { .. } => "Group",
            SetClipSound { change, .. } => match change {
                SoundChange { gain: Some(_), .. } => "Clip Gain",
                SoundChange { muted: Some(true), .. } => "Mute Clip",
                SoundChange { muted: Some(false), .. } => "Unmute Clip",
                SoundChange {
                    keep_pitch: Some(_), ..
                } => "Keep Pitch",
                _ => "Fade",
            },
            SetMaster { .. } => "Master Volume",
            DuplicateTrack { .. } => "Duplicate Track",
            SetTrackHeight { .. } => "Track Height",
            Trim { ripple: true, .. } => "Ripple Trim",
            Trim { .. } => "Trim",
            Roll { .. } => "Rolling Edit",
            Slip { .. } => "Slip",
            Slide { .. } => "Slide",
            SetClipEnabled { .. } => "Enable Clip",
            SetParam { prop, .. } => prop.label(),
            SetAnimated { on: true, .. } => "Enable Keyframes",
            SetAnimated { on: false, .. } => "Disable Keyframes",
            RemoveKey { .. } => "Remove Keyframe",
            MoveKey { .. } => "Move Keyframe",
            SetInterp { .. } => "Keyframe Interpolation",
            ResetParams { .. } => "Reset Parameters",
            SetSpeed { .. } => "Speed",
            SetReversed { on: true, .. } => "Reverse",
            SetReversed { on: false, .. } => "Play Forward",
            SetFrameBlend {
                on: true, flow: true, ..
            } => "Optical Flow",
            SetFrameBlend { on: true, .. } => "Frame Blending",
            SetFrameBlend { on: false, .. } => "Frame Sampling",
            SetBlendMode { .. } => "Blend Mode",
            PasteAttributes { .. } => "Paste Attributes",
            SetEffects { .. } => "Plugin Effects",
            SetParams { .. } => "Animation",
            SetText { .. } => "Edit Title",
            SetTextStyle { .. } => "Title Style",
            SetLut { lut: None, .. } => "Remove LUT",
            SetLut { .. } => "Apply LUT",
            SetWheels { .. } => "Colour Wheels",
            SetCurves { .. } => "Curves",
            SetKey { key: None, .. } => "Remove Chroma Key",
            SetKey { .. } => "Chroma Key",
            SetMask { mask: None, .. } => "Remove Mask",
            SetMask { .. } => "Mask",
            AddMask { .. } => "Add Mask",
            EditMask { .. } => "Mask",
            SetAngle { .. } => "Switch Angle",
            SetDissolve { frames: 0, .. } => "Remove Transition",
            SetDissolve { .. } => "Transition Length",
            SetTransition { kind, .. } => kind.name(),
            AddMarker { .. } => "Add Marker",
            SetInOut { .. } => "Set In/Out",
            LiftRange { ripple: true } => "Extract",
            LiftRange { ripple: false } => "Lift",
        }
    }

    fn apply(&self, seq: &mut Sequence) -> Result<(), EditError> {
        use EditCommand::*;
        match self {
            AddTrack { kind } => {
                seq.push_track(*kind);
            }
            RemoveTrack { track } => {
                let ti = seq.track_index(*track).ok_or(EditError::TrackNotFound)?;
                if seq.tracks[ti].locked {
                    return Err(EditError::TrackLocked(seq.tracks[ti].name.clone()));
                }
                let gone = seq.tracks.remove(ti);
                if gone.targeted
                    && let Some(t) = seq.tracks.iter_mut().find(|t| t.kind == gone.kind)
                {
                    t.targeted = true;
                }
            }
            SetFormat { rate, width, height } => {
                let ok = |v: u32| (16..=8192).contains(&v) && v.is_multiple_of(2);
                if !ok(*width) || !ok(*height) {
                    return Err(EditError::Invalid(format!(
                        "{width}×{height}: each side must be even and between 16 and 8192"
                    )));
                }
                if (seq.rate, seq.width, seq.height) == (*rate, *width, *height) {
                    return Err(EditError::NoOp);
                }
                (seq.width, seq.height) = (*width, *height);
                if seq.rate != *rate {
                    seq.change_rate(*rate);
                }
            }
            RenameSequence { name } => {
                if seq.name == *name {
                    return Err(EditError::NoOp);
                }
                seq.name = name.clone();
            }
            RenameTrack { track, name } => {
                let ti = seq.track_index(*track).ok_or(EditError::TrackNotFound)?;
                seq.tracks[ti].name = name.clone();
            }
            MoveTrack { track, up } => {
                let i = seq.track_index(*track).ok_or(EditError::TrackNotFound)?;
                let kind = seq.tracks[i].kind;
                let same = |t: &crate::Track| t.kind == kind;
                let other = if *up {
                    seq.tracks[i + 1..].iter().position(same).map(|n| i + 1 + n)
                } else {
                    seq.tracks[..i].iter().rposition(same)
                };
                seq.tracks.swap(i, other.ok_or(EditError::NoOp)?);
            }
            AddLayers { items, above } => {
                let mut at = match above {
                    Some(t) => seq.track_index(*t).ok_or(EditError::TrackNotFound)? + 1,
                    None => {
                        let top = seq.tracks.iter().rposition(|t| t.kind == TrackKind::Video);
                        top.map_or(0, |i| i + 1)
                    }
                };
                if items.is_empty() {
                    return Err(EditError::NoOp);
                }
                for (kind, name, clip) in items {
                    let mut t = crate::Track::new(*kind, name.clone());
                    t.targeted = !seq.tracks.iter().any(|o| o.kind == *kind && o.targeted);
                    let id = t.id;
                    if *kind == TrackKind::Video {
                        seq.tracks.insert(at, t);
                        at += 1;
                    } else {
                        seq.tracks.push(t);
                    }
                    edit::place(seq, vec![(id, clip.clone())], false)?;
                }
            }
            SetComposition { comp } => {
                let comp = crate::Composition {
                    duration: comp.duration.max(1),
                    hold: comp.hold.map(|h| h.clamp(0, comp.duration.max(1) - 1)),
                    shutter: comp.shutter.limited(),
                    ..*comp
                };
                match &mut seq.comp {
                    Some(c) if *c != comp => *c = comp,
                    Some(_) => return Err(EditError::NoOp),
                    None => return Err(EditError::Invalid("this sequence is not a composition".into())),
                }
            }
            SetExpr { clip, prop, expr } => {
                if let Some(text) = expr {
                    crate::expr::check(text).map_err(EditError::Invalid)?;
                    if *prop == Prop::Ramp {
                        return Err(EditError::Invalid("a speed ramp cannot have a formula".into()));
                    }
                }
                let p = clip_mut(seq, *clip)?.params.get_mut(*prop);
                if p.expr == *expr {
                    return Err(EditError::NoOp);
                }
                p.expr = expr.clone();
            }
            SetParticles {
                clip,
                particles,
                params,
            } => {
                let c = clip_mut(seq, *clip)?;
                let params = params.as_ref().unwrap_or(&c.params.particles);
                if c.particles == *particles && c.params.particles == *params {
                    return Err(EditError::NoOp);
                }
                c.params.particles = params.clone();
                c.particles = *particles;
                c.particles.burst = particles.burst.min(crate::Particles::MAX_BURST);
            }
            SetPattern { clip, pattern } => {
                let c = clip_mut(seq, *clip)?;
                if c.pattern == *pattern {
                    return Err(EditError::NoOp);
                }
                c.pattern = *pattern;
            }
            SetPuppet { clip, puppet } => {
                puppet.iter().try_for_each(|p| p.check()).map_err(EditError::Invalid)?;
                let c = clip_mut(seq, *clip)?;
                if c.puppet == *puppet {
                    return Err(EditError::NoOp);
                }
                c.puppet = puppet.clone();
            }
            SetSound { clip, sound } => {
                let c = clip_mut(seq, *clip)?;
                if c.sound == *sound {
                    return Err(EditError::NoOp);
                }
                c.sound = sound.clone();
            }
            SetTrackers { clip, trackers } => {
                trackers
                    .iter()
                    .try_for_each(|t| t.check())
                    .map_err(EditError::Invalid)?;
                let c = clip_mut(seq, *clip)?;
                if c.trackers == *trackers {
                    return Err(EditError::NoOp);
                }
                c.trackers = trackers.clone();
            }
            SetControls { controls } => {
                if seq.comp.is_none() {
                    return Err(EditError::Invalid("this sequence is not a composition".into()));
                }
                let mut ids: Vec<u32> = controls.iter().map(|c| c.id).collect();
                ids.sort_unstable();
                ids.dedup();
                if ids.len() < controls.len() {
                    return Err(EditError::Invalid("two controls have the same id".into()));
                }
                if controls.len() > crate::Control::MAX {
                    return Err(EditError::Invalid(format!(
                        "a template has at most {} controls",
                        crate::Control::MAX
                    )));
                }
                if seq.controls == *controls {
                    return Err(EditError::NoOp);
                }
                seq.controls = controls.clone();
            }
            SetSetting { clip, control, value } => {
                let s = &mut clip_mut(seq, *clip)?.settings;
                if s.get(control) == value.as_ref() {
                    return Err(EditError::NoOp);
                }
                match value {
                    Some(v) => s.insert(*control, v.clone()),
                    None => s.remove(control),
                };
            }
            SetGraph { graph } => {
                if seq.comp.is_none() {
                    return Err(EditError::Invalid("this sequence is not a composition".into()));
                }
                if seq.graph == *graph {
                    return Err(EditError::NoOp);
                }
                graph
                    .as_ref()
                    .map_or(Ok(()), |g| g.check())
                    .map_err(EditError::Invalid)?;
                seq.graph = graph.clone();
            }
            SetParent { clip, parent, frame } => seq.set_parent(*clip, *parent, *frame)?,
            SetTie { clip, tie } => seq.set_tie(*clip, *tie)?,
            SetInherit {
                clip,
                own_turn,
                own_size,
                frame,
            } => seq.set_inherit(*clip, *own_turn, *own_size, *frame)?,
            SetMotionBlur { clips, on } => {
                let mut changed = false;
                for id in clips {
                    let c = clip_mut(seq, *id)?;
                    changed |= c.layer.motion_blur != *on;
                    c.layer.motion_blur = *on;
                }
                if !changed {
                    return Err(EditError::NoOp);
                }
            }
            SetTimeFx { clip, time } => {
                let c = clip_mut(seq, *clip)?;
                let time = time.map(crate::TimeFx::limited);
                if c.layer.time == time {
                    return Err(EditError::NoOp);
                }
                c.layer.time = time;
            }
            SetMatte { clip, matte } => seq.set_matte(*clip, *matte)?,
            SetSpace { clip, on } => {
                let c = clip_mut(seq, *clip)?;
                if c.layer.space == *on {
                    return Err(EditError::NoOp);
                }
                c.layer.space = *on;
            }
            SetFill { clip, fill } => {
                let c = clip_mut(seq, *clip)?;
                if c.fill == Some(*fill) {
                    return Err(EditError::NoOp);
                }
                c.fill = Some(*fill);
            }
            SetLight { clip, kind } => {
                let c = clip_mut(seq, *clip)?;
                if c.layer.light == *kind {
                    return Err(EditError::NoOp);
                }
                c.layer.light = *kind;
            }
            SetLabel { clips, label } => {
                for id in clips {
                    clip_mut(seq, *id)?.layer.label = label % crate::LayerProps::LABELS;
                }
            }
            SetTrackFlags {
                track,
                locked,
                hidden,
                muted,
                solo,
                targeted,
            } => {
                let ti = seq.track_index(*track).ok_or(EditError::TrackNotFound)?;
                let kind = seq.tracks[ti].kind;
                if targeted == &Some(true) {
                    // One target per track kind, like source patching in a classic NLE.
                    for t in seq.tracks.iter_mut().filter(|t| t.kind == kind) {
                        t.targeted = false;
                    }
                }
                let t = &mut seq.tracks[ti];
                let set = |dst: &mut bool, v: &Option<bool>| {
                    if let Some(v) = v {
                        *dst = *v;
                    }
                };
                set(&mut t.locked, locked);
                set(&mut t.hidden, hidden);
                set(&mut t.muted, muted);
                set(&mut t.solo, solo);
                set(&mut t.targeted, targeted);
            }
            SetTrackMix { track, volume, pan } => {
                let ti = seq.track_index(*track).ok_or(EditError::TrackNotFound)?;
                let t = &mut seq.tracks[ti];
                let before = (t.volume, t.pan);
                if let Some(v) = volume {
                    t.volume = v.clamp(-96.0, 12.0);
                }
                if let Some(p) = pan {
                    t.pan = p.clamp(-1.0, 1.0);
                }
                if (t.volume, t.pan) == before {
                    return Err(EditError::NoOp);
                }
            }
            SetTrackEq { track, eq } => {
                let ti = seq.track_index(*track).ok_or(EditError::TrackNotFound)?;
                let eq = eq.map(|g| {
                    if g.is_finite() {
                        g.clamp(-EQ_RANGE_DB, EQ_RANGE_DB)
                    } else {
                        0.0
                    }
                });
                if seq.tracks[ti].eq == eq {
                    return Err(EditError::NoOp);
                }
                seq.tracks[ti].eq = eq;
            }
            SetTrackComp { track, comp } => {
                let ti = seq.track_index(*track).ok_or(EditError::TrackNotFound)?;
                let comp = comp.clamped();
                if seq.tracks[ti].comp == comp {
                    return Err(EditError::NoOp);
                }
                seq.tracks[ti].comp = comp;
            }
            SetTrackFx { track, fx } => {
                let ti = seq.track_index(*track).ok_or(EditError::TrackNotFound)?;
                let fx = fx.clamped();
                if seq.tracks[ti].fx == fx {
                    return Err(EditError::NoOp);
                }
                seq.tracks[ti].fx = fx;
            }
            SetLimiter { on } => {
                if seq.limiter == *on {
                    return Err(EditError::NoOp);
                }
                seq.limiter = *on;
            }
            AddBus => {
                let n = (1..)
                    .find(|n| !seq.buses.iter().any(|b| b.name == format!("Bus {n}")))
                    .expect("unbounded");
                seq.buses.push(crate::Bus {
                    id: TrackId::new(),
                    name: format!("Bus {n}"),
                    volume: 0.0,
                    muted: false,
                    comp: crate::Compressor::default(),
                });
            }
            RemoveBus { bus } => {
                let i = seq
                    .buses
                    .iter()
                    .position(|b| b.id == *bus)
                    .ok_or(EditError::TrackNotFound)?;
                seq.buses.remove(i);
                for t in &mut seq.tracks {
                    if t.bus == Some(*bus) {
                        t.bus = None;
                    }
                    if t.send.is_some_and(|s| s.bus == *bus) {
                        t.send = None;
                    }
                }
            }
            SetBus { bus } => {
                let b = seq
                    .buses
                    .iter_mut()
                    .find(|b| b.id == bus.id)
                    .ok_or(EditError::TrackNotFound)?;
                let new = crate::Bus {
                    volume: bus.volume.clamp(-96.0, 12.0),
                    comp: bus.comp.clamped(),
                    ..bus.clone()
                };
                if *b == new {
                    return Err(EditError::NoOp);
                }
                *b = new;
            }
            SetTrackBus { track, bus } => {
                if bus.is_some_and(|b| !seq.buses.iter().any(|x| x.id == b)) {
                    return Err(EditError::TrackNotFound);
                }
                let ti = seq.track_index(*track).ok_or(EditError::TrackNotFound)?;
                let t = &mut seq.tracks[ti];
                if t.kind != TrackKind::Audio || t.bus == *bus {
                    return Err(EditError::NoOp);
                }
                t.bus = *bus;
            }
            SetTrackSend { track, send } => {
                if send.is_some_and(|s| !seq.buses.iter().any(|x| x.id == s.bus)) {
                    return Err(EditError::TrackNotFound);
                }
                let send = send.map(|s| crate::AuxSend {
                    level: s.level.clamp(-96.0, 12.0),
                    ..s
                });
                let ti = seq.track_index(*track).ok_or(EditError::TrackNotFound)?;
                let t = &mut seq.tracks[ti];
                if t.kind != TrackKind::Audio || t.send == send {
                    return Err(EditError::NoOp);
                }
                t.send = send;
            }
            Place { track, clip, mode } => edit::place(seq, vec![(*track, clip.clone())], *mode == PlaceMode::Insert)?,
            PlaceMany { items, mode } => edit::place(seq, items.clone(), *mode == PlaceMode::Insert)?,
            MoveMany { to, mode } => edit::move_many(seq, to, *mode == PlaceMode::Insert)?,
            SetLink { clips, link } => {
                let all: Vec<ClipId> = match link {
                    Some(_) => clips.clone(),
                    None => clips.iter().flat_map(|id| seq.link_group(*id)).collect(),
                };
                set_all(seq, &all, |c| &mut c.link, *link)?;
            }
            SetGroup { clips, group } => {
                let all: Vec<ClipId> = match group {
                    Some(_) => clips.clone(),
                    None => clips.iter().flat_map(|id| seq.together(*id)).collect(),
                };
                set_all(seq, &all, |c| &mut c.group, *group)?;
            }
            SetClipSound { clips, change } => {
                let mut changed = false;
                for id in clips {
                    let c = unlocked_clip(seq, *id)?;
                    let of = |c: &Clip| (c.gain, c.muted, c.keep_pitch, c.fade_in, c.fade_out, c.fade_shape);
                    let before = of(c);
                    if let Some(g) = change.gain.filter(|g| g.is_finite()) {
                        c.gain = g.clamp(GAIN_RANGE_DB.0, GAIN_RANGE_DB.1);
                    }
                    c.muted = change.muted.unwrap_or(c.muted);
                    c.keep_pitch = change.keep_pitch.unwrap_or(c.keep_pitch);
                    c.fade_shape = change.shape.unwrap_or(c.fade_shape);
                    // The fade being changed stops where the other one begins.
                    if let Some(f) = change.fade_in {
                        c.fade_in = f.clamp(0, (c.duration - c.fade_out).max(0));
                    }
                    if let Some(f) = change.fade_out {
                        c.fade_out = f.clamp(0, (c.duration - c.fade_in).max(0));
                    }
                    changed |= before != of(c);
                }
                if !changed {
                    return Err(EditError::NoOp);
                }
            }
            SetMaster { volume, muted } => {
                let volume = volume.clamp(-96.0, 12.0);
                if (seq.master, seq.master_muted) == (volume, *muted) {
                    return Err(EditError::NoOp);
                }
                (seq.master, seq.master_muted) = (volume, *muted);
            }
            DuplicateTrack { track } => {
                let ti = seq.track_index(*track).ok_or(EditError::TrackNotFound)?;
                let mut t = seq.tracks[ti].clone();
                t.id = TrackId::new();
                t.name = format!("{} copy", t.name);
                t.targeted = false;
                for c in &mut t.clips {
                    c.id = ClipId::new();
                    (c.link, c.group) = (None, None);
                }
                seq.tracks.insert(ti + 1, t);
            }
            SetTrackHeight { track, height } => {
                let ti = seq.track_index(*track).ok_or(EditError::TrackNotFound)?;
                let height = (*height).clamp(24, 240);
                if seq.tracks[ti].height == height {
                    return Err(EditError::NoOp);
                }
                seq.tracks[ti].height = height;
            }
            Razor { clip, at } => edit::razor(seq, *clip, *at)?,
            RazorAll { at } => edit::razor_tracks(seq, *at, None)?,
            RazorTracks { tracks, at } => edit::razor_tracks(seq, *at, Some(tracks))?,
            Delete { clips, ripple } => edit::delete(seq, clips, *ripple)?,
            Move { clip, track, start } => {
                edit::move_clip(seq, *clip, *track, *start)?;
            }
            Trim {
                clip,
                edge,
                delta,
                ripple,
            } => {
                edit::trim(seq, *clip, *edge, *delta, *ripple)?;
            }
            Roll { clip, delta } => {
                edit::roll(seq, *clip, *delta)?;
            }
            Slip { clip, delta } => {
                edit::slip(seq, *clip, *delta)?;
            }
            Slide { clip, delta } => {
                edit::slide(seq, *clip, *delta)?;
            }
            SetClipEnabled { clip, enabled } => {
                for id in seq.link_group(*clip) {
                    let (ti, ci) = seq.find_clip(id).ok_or(EditError::ClipNotFound)?;
                    seq.tracks[ti].clips[ci].enabled = *enabled;
                }
            }
            SetParam {
                clip,
                prop,
                frame,
                value,
            } => {
                let c = clip_mut(seq, *clip)?;
                let (lo, hi) = prop.range();
                let f = c.source_frame(*frame);
                c.edit_param(*prop, |p| p.set(f, value.clamp(lo, hi)));
            }
            SetAnimated { clip, prop, frame, on } => {
                let c = clip_mut(seq, *clip)?;
                let f = c.source_frame(*frame);
                c.edit_param(*prop, |p| p.set_animated(f, *on));
            }
            RemoveKey { clip, prop, frame } => {
                let c = clip_mut(seq, *clip)?;
                let f = c.source_frame(*frame);
                if !c.edit_param(*prop, |p| p.remove_key(f)) {
                    return Err(EditError::NoOp);
                }
            }
            MoveKey { clip, prop, from, to } => {
                let c = clip_mut(seq, *clip)?;
                let (f, t) = (c.source_frame(*from), c.source_frame((*to).clamp(c.start, c.end() - 1)));
                if !c.edit_param(*prop, |p| p.move_key(f, t)) {
                    return Err(EditError::NoOp);
                }
            }
            SetInterp {
                clip,
                prop,
                frame,
                interp,
            } => {
                let c = clip_mut(seq, *clip)?;
                let f = c.source_frame(*frame);
                if !c.params.get_mut(*prop).set_interp(f, *interp) {
                    return Err(EditError::NoOp);
                }
            }
            SetSpeed { clip, speed } => {
                if !speed.is_finite() || !(0.1..=10.0).contains(speed) {
                    return Err(EditError::InvalidClip("speed must be between 10 % and 1000 %".into()));
                }
                let speed = (speed * 1000.0).round() / 1000.0;
                let mut changed = false;
                for id in seq.link_group(*clip) {
                    let (ti, ci) = seq.find_clip(id).ok_or(EditError::ClipNotFound)?;
                    if seq.tracks[ti].locked {
                        return Err(EditError::TrackLocked(seq.tracks[ti].name.clone()));
                    }
                    let t = &mut seq.tracks[ti];
                    changed |= t.clips[ci].speed != speed;
                    t.clips[ci].set_speed(speed);
                    let end = t.clips[ci].end();
                    if t.clips.get(ci + 1).is_some_and(|n| n.start < end) {
                        return Err(EditError::InvalidClip(format!(
                            "no room on {} for the slower clip; make space after it first",
                            t.name
                        )));
                    }
                }
                if !changed {
                    return Err(EditError::NoOp);
                }
            }
            SetReversed { clip, on } => {
                let mut changed = false;
                for id in seq.link_group(*clip) {
                    let (ti, ci) = seq.find_clip(id).ok_or(EditError::ClipNotFound)?;
                    if seq.tracks[ti].locked {
                        return Err(EditError::TrackLocked(seq.tracks[ti].name.clone()));
                    }
                    let c = &mut seq.tracks[ti].clips[ci];
                    if c.source_len.is_none() {
                        return Err(EditError::InvalidClip(format!(
                            "{} has no end to play back from (stills and generated clips cannot be reversed)",
                            c.name
                        )));
                    }
                    changed |= c.set_reversed(*on);
                }
                if !changed {
                    return Err(EditError::NoOp);
                }
            }
            SetFrameBlend { clips, on, flow } => {
                let mut changed = false;
                for id in clips {
                    let (ti, ci) = seq.find_clip(*id).ok_or(EditError::ClipNotFound)?;
                    if seq.tracks[ti].locked {
                        return Err(EditError::TrackLocked(seq.tracks[ti].name.clone()));
                    }
                    let c = &mut seq.tracks[ti].clips[ci];
                    changed |= (c.blend, c.flow) != (*on, *flow);
                    (c.blend, c.flow) = (*on, *flow);
                }
                if !changed {
                    return Err(EditError::NoOp);
                }
            }
            SetBlendMode { clips, mode } => {
                let mut changed = false;
                for id in clips {
                    let c = clip_mut(seq, *id)?;
                    changed |= c.blend_mode != *mode;
                    c.blend_mode = *mode;
                }
                if !changed {
                    return Err(EditError::NoOp);
                }
            }
            PasteAttributes { items } => {
                let mut changed = false;
                for (id, from) in items {
                    let c = clip_mut(seq, *id)?;
                    let before = c.clone();
                    c.take_attributes(from);
                    changed |= *c != before;
                }
                if !changed {
                    return Err(EditError::NoOp);
                }
            }
            SetEffects { clip, effects } => {
                let (ti, _) = seq.find_clip(*clip).ok_or(EditError::ClipNotFound)?;
                if seq.tracks[ti].locked {
                    return Err(EditError::TrackLocked(seq.tracks[ti].name.clone()));
                }
                let c = clip_mut(seq, *clip)?;
                if c.effects == *effects {
                    return Err(EditError::NoOp);
                }
                c.effects = effects.clone();
            }
            SetParams { clip, params } => {
                let c = clip_mut(seq, *clip)?;
                if c.params == **params {
                    return Err(EditError::NoOp);
                }
                c.params = (**params).clone();
            }
            ResetParams { clip } => {
                clip_mut(seq, *clip)?.params = Default::default();
            }
            SetText { clip, text } => {
                let c = clip_mut(seq, *clip)?;
                if c.text == *text {
                    return Err(EditError::NoOp);
                }
                c.text = text.clone();
            }
            SetLut { clips, lut } => {
                let mut changed = false;
                for id in clips {
                    let c = clip_mut(seq, *id)?;
                    changed |= c.lut != *lut;
                    c.lut = lut.clone();
                }
                if !changed {
                    return Err(EditError::NoOp);
                }
            }
            SetCurves { clips, curves } => {
                let curves = curves.clamped();
                let mut changed = false;
                for id in clips {
                    let c = clip_mut(seq, *id)?;
                    changed |= c.curves != curves;
                    c.curves = curves.clone();
                }
                if !changed {
                    return Err(EditError::NoOp);
                }
            }
            SetWheels { clips, wheels } => {
                let wheels = wheels.clamped();
                let mut changed = false;
                for id in clips {
                    let c = clip_mut(seq, *id)?;
                    changed |= c.wheels != wheels;
                    c.wheels = wheels;
                }
                if !changed {
                    return Err(EditError::NoOp);
                }
            }
            SetKey { clips, key } => {
                let key = key.map(crate::ChromaKey::clamped);
                let mut changed = false;
                for id in clips {
                    let c = clip_mut(seq, *id)?;
                    changed |= c.key != key;
                    c.key = key;
                }
                if !changed {
                    return Err(EditError::NoOp);
                }
            }
            SetMask { clips, mask } => {
                let mask = mask.map(crate::Mask::clamped);
                let mut changed = false;
                for id in clips {
                    let c = clip_mut(seq, *id)?;
                    changed |= c.mask != mask;
                    match mask {
                        None => c.remove_mask(),
                        some => c.mask = some,
                    }
                }
                if !changed {
                    return Err(EditError::NoOp);
                }
            }
            AddMask { clip, mask, op } => {
                if !clip_mut(seq, *clip)?.add_mask(*mask, *op) {
                    return Err(EditError::Invalid(format!(
                        "a clip can have at most {} masks",
                        crate::MaskStack::MAX
                    )));
                }
            }
            EditMask { clip, index, op } => {
                let c = clip_mut(seq, *clip)?;
                if *index >= c.mask_count() || (*index == c.mask_index() && *op == c.masks.op) {
                    return Err(EditError::NoOp);
                }
                c.edit_mask(*index);
                c.masks.op = *op;
            }
            SetAngle { clip, at, angle } => {
                let (ti, ci) = seq.find_clip(*clip).ok_or(EditError::ClipNotFound)?;
                let c = &seq.tracks[ti].clips[ci];
                if c.angle == *angle || !(c.start..c.end()).contains(at) {
                    return Err(EditError::NoOp);
                }
                if *at > c.start {
                    edit::razor(seq, *clip, *at)?;
                }
                let track = &mut seq.tracks[ti];
                let c = track
                    .clips
                    .iter_mut()
                    .find(|c| c.start == *at)
                    .ok_or(EditError::ClipNotFound)?;
                c.angle = *angle;
            }
            SetTextStyle { clip, style } => {
                let (lo, hi) = TextStyle::SIZE_RANGE;
                let style = TextStyle {
                    size: style.size.clamp(lo, hi),
                    ..style.clone()
                };
                let c = clip_mut(seq, *clip)?;
                if c.style == style {
                    return Err(EditError::NoOp);
                }
                c.style = style;
            }
            SetDissolve { clips, frames } => {
                let mut changed = false;
                for id in clips {
                    let c = clip_mut(seq, *id)?;
                    changed |= c.dissolve_in != (*frames).max(0);
                    c.dissolve_in = (*frames).max(0);
                }
                if !changed {
                    return Err(EditError::NoOp);
                }
            }
            SetTransition { clips, kind, frames } => {
                let mut changed = false;
                for id in clips {
                    let c = clip_mut(seq, *id)?;
                    changed |= c.dissolve_in != (*frames).max(0) || c.transition != *kind;
                    c.dissolve_in = (*frames).max(0);
                    c.transition = *kind;
                }
                if !changed {
                    return Err(EditError::NoOp);
                }
            }
            AddMarker { frame, name } => {
                let pos = seq.markers.partition_point(|m| m.frame < *frame);
                seq.markers.insert(
                    pos,
                    Marker {
                        frame: *frame,
                        name: name.clone(),
                    },
                );
            }
            SetInOut { in_point, out_point } => {
                seq.in_point = *in_point;
                seq.out_point = *out_point;
            }
            LiftRange { ripple } => {
                let (Some(s), Some(e)) = (seq.in_point, seq.out_point) else {
                    return Err(EditError::NoRange);
                };
                if e <= s {
                    return Err(EditError::NoRange);
                }
                let mut changed = false;
                for t in seq.tracks.iter_mut().filter(|t| !t.locked) {
                    let before = t.clips.len();
                    let touched = t.clips.iter().any(|c| c.start < e && c.end() > s);
                    edit::clear_range(t, s, e);
                    if *ripple {
                        for c in t.clips.iter_mut().filter(|c| c.start >= e) {
                            c.start -= e - s;
                            changed = true;
                        }
                    }
                    changed |= touched || t.clips.len() != before;
                }
                if *ripple {
                    seq.in_point = None;
                    seq.out_point = None;
                }
                if !changed {
                    return Err(EditError::NoOp);
                }
            }
        }
        // A speed ramp moves the media under the clip, so linked partners take the same ramp to stay in sync.
        if let SetParam {
            clip, prop: Prop::Ramp, ..
        }
        | SetAnimated {
            clip, prop: Prop::Ramp, ..
        }
        | RemoveKey {
            clip, prop: Prop::Ramp, ..
        }
        | MoveKey {
            clip, prop: Prop::Ramp, ..
        }
        | SetInterp {
            clip, prop: Prop::Ramp, ..
        } = self
        {
            let ramp = clip_mut(seq, *clip)?.params.ramp.clone();
            for id in seq.link_group(*clip) {
                clip_mut(seq, id)?.params.ramp = ramp.clone();
            }
        }
        Ok(())
    }
}

struct Entry {
    label: &'static str,
    state: Sequence,
}

/// Applies commands atomically and keeps undo/redo history.
// shortcut: history stores whole-sequence snapshots; switch to per-track deltas if projects with very large clip counts make undo memory a problem.
pub struct Editor {
    sequence: Sequence,
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    limit: usize,
    revision: u64,
}

impl Editor {
    pub fn new(sequence: Sequence) -> Self {
        Self {
            sequence,
            undo: Vec::new(),
            redo: Vec::new(),
            limit: 500,
            revision: 0,
        }
    }

    pub fn sequence(&self) -> &Sequence {
        &self.sequence
    }

    /// Increments on every change (including undo/redo); used for dirty tracking.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn execute(&mut self, cmd: EditCommand) -> Result<(), EditError> {
        let mut work = self.sequence.clone();
        cmd.apply(&mut work)?;
        if let Some(g) = &mut work.graph {
            g.follow(&work.tracks);
        }
        debug_assert_eq!(work.validate(), Ok(()), "{cmd:?}");
        let before = std::mem::replace(&mut self.sequence, work);
        self.undo.push(Entry {
            label: cmd.label(),
            state: before,
        });
        if self.undo.len() > self.limit {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.revision += 1;
        Ok(())
    }

    /// Whether a clip uses the asset, now or after undoing or redoing.
    pub fn uses(&self, asset: yarumi_core::AssetId) -> bool {
        let states = self.undo.iter().chain(&self.redo).map(|e| &e.state);
        let mut clips = states
            .chain([&self.sequence])
            .flat_map(|s| &s.tracks)
            .flat_map(|t| &t.clips);
        clips.any(|c| c.asset == asset)
    }

    /// What the sequence would be after `cmd`, which is not carried out.
    pub fn preview(&self, cmd: &EditCommand) -> Result<Sequence, EditError> {
        let mut work = self.sequence.clone();
        cmd.apply(&mut work)?;
        Ok(work)
    }

    pub fn undo_label(&self) -> Option<&'static str> {
        self.undo.last().map(|e| e.label)
    }
    pub fn redo_label(&self) -> Option<&'static str> {
        self.redo.last().map(|e| e.label)
    }

    pub fn undo(&mut self) -> Option<&'static str> {
        let e = self.undo.pop()?;
        let cur = std::mem::replace(&mut self.sequence, e.state);
        self.redo.push(Entry {
            label: e.label,
            state: cur,
        });
        self.revision += 1;
        Some(e.label)
    }

    pub fn redo(&mut self) -> Option<&'static str> {
        let e = self.redo.pop()?;
        let cur = std::mem::replace(&mut self.sequence, e.state);
        self.undo.push(Entry {
            label: e.label,
            state: cur,
        });
        self.revision += 1;
        Some(e.label)
    }
}

fn unlocked_clip(seq: &mut Sequence, id: ClipId) -> Result<&mut Clip, EditError> {
    let (t, c) = seq.find_clip(id).ok_or(EditError::ClipNotFound)?;
    let t = &mut seq.tracks[t];
    if t.locked {
        return Err(EditError::TrackLocked(t.name.clone()));
    }
    Ok(&mut t.clips[c])
}

fn set_all(
    seq: &mut Sequence,
    clips: &[ClipId],
    field: impl Fn(&mut Clip) -> &mut Option<LinkId>,
    to: Option<LinkId>,
) -> Result<(), EditError> {
    let mut changed = false;
    for id in clips {
        let f = field(unlocked_clip(seq, *id)?);
        changed |= *f != to;
        *f = to;
    }
    if changed { Ok(()) } else { Err(EditError::NoOp) }
}

fn clip_mut(seq: &mut Sequence, id: ClipId) -> Result<&mut crate::Clip, EditError> {
    let (t, c) = seq.find_clip(id).ok_or(EditError::ClipNotFound)?;
    Ok(&mut seq.tracks[t].clips[c])
}
