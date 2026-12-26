use crate::FrameSource;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use yarumi_core::Rational;
use yarumi_media::{VideoDecoder, VideoFrame};

/// Keeps up to `capacity` open video decoders, evicting the least recently used.
pub struct DecoderPool {
    capacity: usize,
    tick: u64,
    /// When each was last used, and the time asked for then.
    decoders: HashMap<PathBuf, (u64, Rational, VideoDecoder)>,
    /// Hardware API of a frame decoded since the last `take_hardware`.
    hardware: Option<&'static str>,
    /// Frames kept because time effects ask for the same few again and again, the oldest first.
    kept: VecDeque<(PathBuf, Rational, (u32, u32), VideoFrame)>,
    /// How many more frames to keep; set when a frame before the last one is asked for.
    keep: u32,
}

/// Most bytes of kept frames.
const KEEP: usize = 384 << 20;

impl DecoderPool {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            tick: 0,
            decoders: HashMap::new(),
            hardware: None,
            kept: VecDeque::new(),
            keep: 0,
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
        self.kept.retain(|k| k.0 != path);
    }
}

impl FrameSource for DecoderPool {
    fn frame(&mut self, path: &Path, time: Rational, w: u32, h: u32) -> Result<VideoFrame, String> {
        self.tick += 1;
        if let Some(k) = self.kept.iter().find(|k| k.0 == path && k.1 == time && k.2 == (w, h)) {
            self.keep = 100;
            return Ok(k.3.clone());
        }
        if !self.decoders.contains_key(path) {
            if self.decoders.len() >= self.capacity
                && let Some(oldest) = self
                    .decoders
                    .iter()
                    .min_by_key(|(_, (t, ..))| *t)
                    .map(|(p, _)| p.clone())
            {
                self.decoders.remove(&oldest);
            }
            let dec = VideoDecoder::open(path).map_err(|e| e.to_string())?;
            self.decoders.insert(path.to_path_buf(), (self.tick, time, dec));
        }
        let entry = self.decoders.get_mut(path).expect("inserted above");
        // Going back means decoding from a keyframe again. Once it happens it often happens at every frame.
        if time < entry.1 {
            self.keep = 100;
        }
        (entry.0, entry.1) = (self.tick, time);
        let frame = entry.2.frame_at(time, w, h).map_err(|e| e.to_string())?;
        self.hardware = self.hardware.or(entry.2.hardware());
        if self.keep > 0 {
            self.keep -= 1;
            self.kept.push_back((path.to_path_buf(), time, (w, h), frame.clone()));
            let mut bytes: usize = self.kept.iter().map(|k| k.3.rgba.len()).sum();
            while bytes > KEEP {
                bytes -= self.kept.pop_front().map_or(0, |k| k.3.rgba.len());
            }
        } else {
            self.kept.clear();
        }
        Ok(frame)
    }
}
