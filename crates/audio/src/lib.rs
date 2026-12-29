//! Audio: timeline mixing plan, mixer, and a CPAL output engine that is the master playback clock.

mod analyse;
mod denoise;
mod dynamics;
mod engine;
mod eq;
mod fx;
mod mixer;
mod peaks;
mod plan;
mod record;
mod stretch;
mod sync;

pub use analyse::analyse;
pub use dynamics::{CompSettings, Compressor, LIMITER_CEILING_DB, Limiter};
pub use engine::{AudioEngine, DeviceInfo, output_devices};
pub use eq::{HIGH_HZ, LOW_HZ, MID_HZ, TrackEq};
pub use mixer::Mixer;
pub use peaks::{PEAK_RATE, Peaks, draw_wave};
pub use plan::{BusMix, Envelope, Plan, Segment, Sound, clip_sound, plan};
pub use record::{Recorder, input_devices};
pub use sync::{Sync as AudioSync, offset as sync_offset};
