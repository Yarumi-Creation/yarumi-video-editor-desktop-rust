use crate::{MediaError, Result, ff, init};
use ffmpeg_next::ChannelLayout;
use ffmpeg_next::format::Sample;
use ffmpeg_next::format::sample::Type as SampleType;
use ffmpeg_next::media::Type;
use ffmpeg_next::software::resampling;
use ffmpeg_next::util::frame;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use yarumi_core::Rational;

/// Decodes audio to interleaved stereo f32 at a fixed output rate, addressed by output sample index.
pub struct AudioDecoder {
    path: PathBuf,
    input: ffmpeg_next::format::context::Input,
    stream: usize,
    decoder: ffmpeg_next::decoder::Audio,
    tb: (i64, i64),
    start_pts: i64,
    out_rate: u32,
    resampler: Option<resampling::Context>,
    /// Interleaved stereo samples starting at output frame `buf_start`.
    buf: VecDeque<f32>,
    buf_start: i64,
    eof: bool,
    /// First frame after the sound, once it was reached: beyond it nothing has to be looked for again.
    end: Option<i64>,
}

pub const CHANNELS: usize = 2;

impl AudioDecoder {
    pub fn open(path: &Path, out_rate: u32) -> Result<Self> {
        init();
        let input = ffmpeg_next::format::input(path).map_err(ff(path))?;
        let s = input
            .streams()
            .best(Type::Audio)
            .ok_or_else(|| MediaError::NoAudio(path.to_path_buf()))?;
        let stream = s.index();
        let tb = s.time_base();
        let start_pts = if s.start_time() == ffmpeg_next::ffi::AV_NOPTS_VALUE {
            0
        } else {
            s.start_time()
        };
        let ctx = ffmpeg_next::codec::context::Context::from_parameters(s.parameters()).map_err(ff(path))?;
        let decoder = ctx.decoder().audio().map_err(ff(path))?;
        Ok(Self {
            path: path.to_path_buf(),
            input,
            stream,
            decoder,
            tb: (tb.numerator() as i64, tb.denominator().max(1) as i64),
            start_pts,
            out_rate,
            resampler: None,
            buf: VecDeque::new(),
            buf_start: 0,
            eof: false,
            end: None,
        })
    }

    fn seek(&mut self, frame: i64) -> Result<()> {
        let us = frame * 1_000_000 / self.out_rate as i64;
        self.input.seek(us, ..us).map_err(ff(&self.path))?;
        self.decoder.flush();
        self.resampler = None;
        self.buf.clear();
        self.eof = false;
        // buf_start is re-established from the first decoded frame's timestamp.
        self.buf_start = i64::MIN;
        Ok(())
    }

    fn pts_to_out_frame(&self, pts: i64) -> i64 {
        (Rational::new((pts - self.start_pts) * self.tb.0 * self.out_rate as i64, self.tb.1).unwrap_or(Rational::ZERO))
            .round()
    }

    /// Decodes one more chunk into the buffer. Returns false at end of stream.
    fn fill(&mut self) -> Result<bool> {
        loop {
            let mut f = frame::Audio::empty();
            if self.decoder.receive_frame(&mut f).is_ok() {
                if self.buf_start == i64::MIN {
                    self.buf_start = self.pts_to_out_frame(f.timestamp().or(f.pts()).unwrap_or(self.start_pts));
                }
                self.push(&f)?;
                return Ok(true);
            }
            if self.eof {
                return Ok(false);
            }
            match self.input.packets().next() {
                Some((s, p)) if s.index() == self.stream => {
                    if let Err(e) = self.decoder.send_packet(&p) {
                        tracing::debug!("{}: skipping audio packet: {e}", self.path.display());
                    }
                }
                Some(_) => {}
                None => {
                    let _ = self.decoder.send_eof();
                    self.eof = true;
                }
            }
        }
    }

    fn push(&mut self, f: &frame::Audio) -> Result<()> {
        // Normalise to the default layout for the channel count: "unspecified" layouts (common in WAV)
        // otherwise fail swresample's input-changed check.
        let layout = ChannelLayout::default(f.channels() as i32);
        if self.resampler.is_none() {
            let r = resampling::Context::get(
                f.format(),
                layout,
                f.rate(),
                Sample::F32(SampleType::Packed),
                ChannelLayout::STEREO,
                self.out_rate,
            )
            .map_err(ff(&self.path))?;
            self.resampler = Some(r);
        }
        let mut out = frame::Audio::empty();
        let mut input = f.clone();
        input.set_channel_layout(layout);
        self.resampler
            .as_mut()
            .expect("created above")
            .run(&input, &mut out)
            .map_err(ff(&self.path))?;
        let n = out.samples() * CHANNELS;
        let bytes = &out.data(0)[..n * 4];
        self.buf.extend(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
        );
        Ok(())
    }

    /// Reads `frames` stereo frames starting at output frame `start` (silence past the end).
    pub fn read(&mut self, start: i64, frames: usize) -> Result<Vec<f32>> {
        if self.end.is_some_and(|end| start >= end) {
            return Ok(vec![0.0; frames * CHANNELS]);
        }
        let buffered_end = self.buf_start.saturating_add((self.buf.len() / CHANNELS) as i64);
        if self.buf_start == i64::MIN || start < self.buf_start || start > buffered_end + self.out_rate as i64 {
            self.seek(start.max(0))?;
        }
        let want_end = start + frames as i64;
        while self.buf_start == i64::MIN || self.buf_start + ((self.buf.len() / CHANNELS) as i64) < want_end {
            if !self.fill()? {
                self.end = Some(match self.buf_start {
                    i64::MIN => start,
                    first => first + (self.buf.len() / CHANNELS) as i64,
                });
                break;
            }
        }
        if self.buf_start == i64::MIN {
            return Ok(vec![0.0; frames * CHANNELS]);
        }
        // Drop everything before `start` (keeps memory bounded during playback).
        let drop = ((start - self.buf_start).max(0) as usize * CHANNELS).min(self.buf.len());
        self.buf.drain(..drop);
        self.buf_start += (drop / CHANNELS) as i64;
        let mut out = vec![0.0; frames * CHANNELS];
        let lead = ((self.buf_start - start).max(0) as usize * CHANNELS).min(out.len());
        for (o, s) in out[lead..].iter_mut().zip(self.buf.iter()) {
            *o = *s;
        }
        Ok(out)
    }
}
