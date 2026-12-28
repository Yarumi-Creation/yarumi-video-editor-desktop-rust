//! Sequence data model, frame-accurate edit operations, snapping and undo/redo.
//!
//! Positions are integer frames in the sequence frame rate. `Clip::source_in` is also expressed in
//! sequence frames; conversion to source-media timestamps happens at decode time via exact rationals.

mod anim;
mod ass;
mod command;
mod control;
mod edit;
pub mod expr;
mod layer;
mod model;
mod nodes;
mod particles;
mod pattern;
mod preset;
mod puppet;
mod rig;
mod snap;
mod sound;
pub mod space;
mod srt;
mod time_fx;
mod tracker;

pub use anim::{ClipParams, Interp, Key, Param, Prop};
pub use ass::{AssLine, parse_ass, parse_ass_styled, write_ass};
pub use command::{EQ_RANGE_DB, EditCommand, Editor, GAIN_RANGE_DB, PlaceMode, SoundChange};
pub use control::{Control, Field, Setting};
pub use edit::{Edge, EditError};
pub use layer::{Composition, LayerProps, Matte, MatteMode, Placement};
pub use model::eval as eval_curve;
pub use model::{
    AuxSend, BlendMode, Bus, ChromaKey, Clip, ColorWheels, Compressor, Curves, FadeShape, KeyBy, LinkId, Marker, Mask,
    MaskOp, MaskShape, MaskStack, OtherMask, Outline, PluginEffect, PluginParam, Sequence, ShapeKey, TextAlign,
    TextStyle, Track, TrackFx, TrackKind, Transition, Wheel, WipeShape, dip_strength, shape_at,
};
pub use nodes::{Node, NodeGraph, NodeKind};
pub use particles::{Colours, Emitter, Look, ParticleParams, Particles};
pub use pattern::{Pattern, PatternKind};
pub use preset::{Preset, apply as apply_preset};
pub use puppet::{Bend, Hang, Pin, Puppet, PuppetPose};
pub use rig::{Tie, TieKind};
pub use snap::snap;
pub use sound::{BANDS, Levels, Sound};
pub use space::{LightKind, Pose};
pub use srt::{Cue, parse_srt, parse_vtt, write_srt, write_vtt};
pub use time_fx::{EchoLook, Shutter, TimeFx, TimeKind};
pub use tracker::{Follow, MotionTrack, Sample, Steady};
