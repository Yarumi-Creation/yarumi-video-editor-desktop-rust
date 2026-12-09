use crate::FrameSource;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use yarumi_core::Rational;
use yarumi_media::{VideoDecoder, VideoFrame};

/// Keeps up to `capacity` open video decoders, evicting the least recently used.
pub struct DecoderPool {
    capacity: usize,
    tick: u64,
    decoders: HashMap<PathBuf, (u64, VideoDecoder)>,
    /// Hardware API of a frame decoded since the last `take_hardware`.
    hardware: Option<&'static str>,
}

impl DecoderPool {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            tick: 0,
            decoders: HashMap::new(),
            hardware: None,
        }
    }

    /// The hardware decoding API that produced any frame since the last call, or `None` if all frames
    /// were decoded in software.
    pub fn take_hardware(&mut self) -> Option<&'static str> {
        self.hardware.take()
    }

    /// Closes the decoder of `path`, if open, so the file can be deleted (Windows refuses open files).
    pub fn close(&mut self, path: &Path) {
        self.decoders.remove(path);
    }
}

impl FrameSource for DecoderPool {
    fn frame(&mut self, path: &Path, time: Rational, w: u32, h: u32) -> Result<VideoFrame, String> {
        self.tick += 1;
        if !self.decoders.contains_key(path) {
            if self.decoders.len() >= self.capacity
                && let Some(oldest) = self
                    .decoders
                    .iter()
                    .min_by_key(|(_, (t, _))| *t)
                    .map(|(p, _)| p.clone())
            {
                self.decoders.remove(&oldest);
            }
            let dec = VideoDecoder::open(path).map_err(|e| e.to_string())?;
            self.decoders.insert(path.to_path_buf(), (self.tick, dec));
        }
        let entry = self.decoders.get_mut(path).expect("inserted above");
        entry.0 = self.tick;
        let frame = entry.1.frame_at(time, w, h).map_err(|e| e.to_string())?;
        self.hardware = self.hardware.or(entry.1.hardware());
        Ok(frame)
    }
}
