use crate::{MediaError, Result, ff, init};
use ffmpeg_next::format::Pixel;
use ffmpeg_next::media::Type;
use ffmpeg_next::software::scaling;
use ffmpeg_next::util::frame;
use std::path::{Path, PathBuf};
use yarumi_core::Rational;

/// Tightly packed 8-bit RGBA (straight alpha).
#[derive(Clone)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Presentation time of this frame in seconds from the start of the media.
    pub time: Rational,
}

impl std::fmt::Debug for VideoFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "VideoFrame({}x{} @ {:.3}s)",
            self.width,
            self.height,
            self.time.to_f64()
        )
    }
}

/// Format, size, size wanted and colours of what a scaler was made for.
type Conversion = (Pixel, u32, u32, u32, u32, crate::Yuv);

struct Decoded {
    pts: i64,
    frame: frame::Video,
}

pub struct VideoDecoder {
    path: PathBuf,
    input: ffmpeg_next::format::context::Input,
    stream: usize,
    decoder: ffmpeg_next::decoder::Video,
    /// Stream time base as (num, den).
    tb: (i64, i64),
    start_pts: i64,
    /// The frame shown before `cur`, kept so a request for it (frame blending reads pairs of frames)
    /// needs no seek.
    prev: Option<Decoded>,
    cur: Option<Decoded>,
    next: Option<Decoded>,
    eof_sent: bool,
    exhausted: bool,
    scaler: Option<(Conversion, scaling::Context)>,
    /// Hardware API and its surface format, when one was attached.
    hw: Option<(&'static str, ffmpeg_next::ffi::AVPixelFormat)>,
    /// The last frame returned came from hardware.
    hw_used: bool,
    /// Semi-planar to planar repacking of downloaded hardware frames.
    repack: Option<(Pixel, u32, u32, scaling::Context)>,
    /// Colours in the file are already multiplied by their alpha.
    premultiplied: bool,
    /// OpenEXR: the colours are amounts of light, multiplied by alpha.
    light: bool,
    /// A sequence of pictures.
    numbered: bool,
}

impl VideoDecoder {
    /// Opens `path`, decoding on the GPU when the platform and codec allow it (see `hardware`).
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with(path, true)
    }

    /// Opens `path` with software decoding only.
    pub fn open_software(path: &Path) -> Result<Self> {
        Self::open_with(path, false)
    }

    fn open_with(path: &Path, hardware: bool) -> Result<Self> {
        init();
        let input = crate::numbered::input(path)?;
        // Nothing in these formats says so; Manim's transparent renders are, and carry its name.
        let premultiplied = (input.metadata().get("comment")).is_some_and(|c| c.starts_with("Rendered with Manim"));
        let s = input
            .streams()
            .best(Type::Video)
            .ok_or_else(|| MediaError::NoVideo(path.to_path_buf()))?;
        let stream = s.index();
        let tb = s.time_base();
        let start_pts = if s.start_time() == ffmpeg_next::ffi::AV_NOPTS_VALUE {
            0
        } else {
            s.start_time()
        };
        let mut ctx = ffmpeg_next::codec::context::Context::from_parameters(s.parameters()).map_err(ff(path))?;
        let hw = if hardware { crate::hw::attach(&mut ctx) } else { None };
        // Software: let libav pick a thread count for frame threading. Hardware decodes on one thread.
        let mut threading = ffmpeg_next::codec::threading::Config::kind(ffmpeg_next::codec::threading::Type::Frame);
        threading.count = if hw.is_some() { 1 } else { 0 };
        ctx.set_threading(threading);
        let light = ctx.id() == ffmpeg_next::codec::Id::EXR;
        let decoder = ctx.decoder().video().map_err(ff(path))?;
        Ok(Self {
            path: path.to_path_buf(),
            input,
            stream,
            decoder,
            tb: (tb.numerator() as i64, tb.denominator().max(1) as i64),
            start_pts,
            prev: None,
            cur: None,
            next: None,
            eof_sent: false,
            exhausted: false,
            scaler: None,
            hw,
            hw_used: false,
            repack: None,
            premultiplied,
            light,
            numbered: !path.is_file() && crate::Numbered::parse(path).is_some(),
        })
    }

    /// The hardware decoding API that decoded the last returned frame, or `None` for software.
    pub fn hardware(&self) -> Option<&'static str> {
        self.hw.filter(|_| self.hw_used).map(|h| h.0)
    }

    pub fn source_size(&self) -> (u32, u32) {
        (self.decoder.width(), self.decoder.height())
    }

    fn seconds_to_pts(&self, t: Rational) -> i64 {
        // pts = t / tb + start
        (t * Rational::new(self.tb.1, self.tb.0.max(1)).unwrap_or(Rational::ONE)).floor() + self.start_pts
    }

    fn pts_to_seconds(&self, pts: i64) -> Rational {
        Rational::new((pts - self.start_pts) * self.tb.0, self.tb.1).unwrap_or(Rational::ZERO)
    }

    /// Goes to the last keyframe shown at or before the target and decodes its frame.
    fn seek(&mut self, target_pts: i64) -> Result<()> {
        let mut from = target_pts;
        let mut back = (self.tb.1 / self.tb.0.max(1) / 2).max(1);
        loop {
            self.jump(from)?;
            self.next = self.decode_one()?;
            // Files are searched by decoding time, which runs ahead of the time shown: just before a keyframe
            // that finds the keyframe after the target, so look further back.
            if from <= self.start_pts || self.next.as_ref().is_none_or(|n| n.pts <= target_pts) {
                return Ok(());
            }
            from = (target_pts - back).max(self.start_pts);
            back *= 2;
        }
    }

    fn jump(&mut self, target_pts: i64) -> Result<()> {
        let t = self.pts_to_seconds(target_pts);
        let us = (t * Rational::integer(1_000_000)).floor();
        self.input.seek(us, ..us).map_err(ff(&self.path))?;
        self.decoder.flush();
        self.prev = None;
        self.cur = None;
        self.next = None;
        self.eof_sent = false;
        self.exhausted = false;
        Ok(())
    }

    /// Decodes the next frame in presentation order, or `None` at end of stream.
    fn decode_one(&mut self) -> Result<Option<Decoded>> {
        loop {
            let mut f = frame::Video::empty();
            if self.decoder.receive_frame(&mut f).is_ok() {
                let pts = f.timestamp().or(f.pts()).unwrap_or(self.start_pts);
                return Ok(Some(Decoded { pts, frame: f }));
            }
            if self.exhausted {
                return Ok(None);
            }
            if self.eof_sent {
                self.exhausted = true;
                continue;
            }
            match self.input.packets().next() {
                Some((s, p)) if s.index() == self.stream => {
                    // Corrupt packets are skipped rather than aborting playback.
                    if let Err(e) = self.decoder.send_packet(&p) {
                        tracing::debug!("{}: skipping packet: {e}", self.path.display());
                    }
                }
                Some(_) => {}
                None => {
                    self.decoder.send_eof().map_err(ff(&self.path))?;
                    self.eof_sent = true;
                }
            }
        }
    }

    /// Frame displayed at `time` seconds, scaled to fit `max_w`×`max_h` with its aspect ratio preserved.
    pub fn frame_at(&mut self, time: Rational, max_w: u32, max_h: u32) -> Result<VideoFrame> {
        let target = self.seconds_to_pts(time.max(Rational::ZERO));
        // Numbered pictures count time in pictures and each stands alone, so going to one beats reading up to it.
        let reach = if self.numbered {
            3
        } else {
            2 * (self.tb.1 / self.tb.0.max(1))
        };
        let use_prev = matches!((&self.prev, &self.cur), (Some(p), Some(c)) if p.pts <= target && target < c.pts);
        let need_seek = !use_prev
            && match &self.cur {
                None => self.next.as_ref().is_none_or(|n| target < n.pts),
                Some(c) => target < c.pts || target > c.pts + reach,
            };
        if need_seek && !(self.cur.is_none() && self.next.is_none() && !self.eof_sent && target <= self.start_pts) {
            self.seek(target)?;
        }
        loop {
            if use_prev {
                break;
            }
            if self.next.is_none() {
                match self.decode_one()? {
                    Some(d) => self.next = Some(d),
                    None => break,
                }
            }
            match &self.next {
                Some(n) if n.pts <= target => self.prev = std::mem::replace(&mut self.cur, self.next.take()),
                _ => break,
            }
        }
        // Before the first frame (e.g. negative start offset), show the first frame.
        let pick = match (if use_prev { &self.prev } else { &self.cur }, &self.next) {
            (Some(c), _) => c,
            (None, Some(n)) => n,
            (None, None) => return Err(MediaError::NoFrame(self.path.clone())),
        };
        let on_gpu = self.hw.is_some_and(|(_, f)| pick.frame.format() == Pixel::from(f));
        // Hardware surfaces are copied to system memory before scaling.
        let sw = if on_gpu {
            let nv = crate::hw::download(&pick.frame).map_err(ff(&self.path))?;
            // Repack NV12/P010 to the planar layout software decoding gives, so the RGB conversion below
            // takes the same path and hardware and software frames match exactly.
            let planar = match nv.format() {
                Pixel::NV12 => Some(Pixel::YUV420P),
                Pixel::P010LE => Some(Pixel::YUV420P10LE),
                _ => None,
            };
            match planar {
                Some(pf) => {
                    let (w, h) = (nv.width(), nv.height());
                    if !matches!(&self.repack, Some((f, rw, rh, _)) if *f == nv.format() && *rw == w && *rh == h) {
                        let ctx = scaling::Context::get(nv.format(), w, h, pf, w, h, scaling::Flags::POINT)
                            .map_err(ff(&self.path))?;
                        self.repack = Some((nv.format(), w, h, ctx));
                    }
                    let mut out = frame::Video::empty();
                    self.repack
                        .as_mut()
                        .expect("set above")
                        .3
                        .run(&nv, &mut out)
                        .map_err(ff(&self.path))?;
                    Some(out)
                }
                None => Some(nv),
            }
        } else {
            None
        };
        self.hw_used = on_gpu;
        let src = sw.as_ref().unwrap_or(&pick.frame);
        let (pts, w, h, fmt) = (pick.pts, src.width(), src.height(), src.format());
        let scale = (max_w as f64 / w as f64).min(max_h as f64 / h as f64);
        let ow = ((w as f64 * scale).round() as u32).max(2);
        let oh = ((h as f64 * scale).round() as u32).max(2);
        let to = if self.light { Pixel::GBRAPF32LE } else { Pixel::RGBA };
        // Nothing to convert; for float pictures FFmpeg 8.0 would then copy only the left half.
        let as_is = fmt == to && (w, h) == (ow, oh);
        // From the decoded frame: the copy of a hardware frame does not carry it.
        let yuv = crate::Yuv::of(&pick.frame);
        let key = (fmt, w, h, ow, oh, yuv);
        if !as_is && self.scaler.as_ref().is_none_or(|(k, _)| *k != key) {
            let mut ctx =
                scaling::Context::get(fmt, w, h, to, ow, oh, scaling::Flags::BILINEAR).map_err(ff(&self.path))?;
            crate::set_yuv(&mut ctx, yuv);
            self.scaler = Some((key, ctx));
        }
        let mut scaled = frame::Video::empty();
        let out = if as_is {
            src
        } else {
            let scaler = &mut self.scaler.as_mut().expect("created above").1;
            scaler.run(src, &mut scaled).map_err(ff(&self.path))?;
            &scaled
        };
        let row = ow as usize * 4;
        let mut rgba = Vec::with_capacity(row * oh as usize);
        let screen = screen_values();
        for y in 0..oh as usize {
            let line = |plane: usize| &out.data(plane)[y * out.stride(plane)..][..row];
            if self.light {
                // shortcut: light brighter than white is cut off here; needs a pipeline of more than 8 bits.
                let [g, b, r, a] = [0, 1, 2, 3].map(|i| line(i).as_chunks::<4>().0);
                for x in 0..ow as usize {
                    let [r, g, b, a] = [r[x], g[x], b[x], a[x]].map(f32::from_le_bytes);
                    let through = if a > 0.0 { a } else { 1.0 };
                    // The cast turns what is no number, or below 0, into 0.
                    let at = |c: f32| (c / through * 16383.0 + 0.5) as usize;
                    rgba.extend([r, g, b].map(|c| screen[at(c).min(16383)]));
                    rgba.push((a * 255.0).round() as u8);
                }
            } else {
                rgba.extend_from_slice(line(0));
            }
        }
        if self.premultiplied {
            // After scaling, so that edges do not mix with the black of empty places.
            for px in rgba.as_chunks_mut::<4>().0 {
                let a = px[3] as u32;
                if a > 0 && a < 255 {
                    for c in &mut px[..3] {
                        *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                    }
                }
            }
        }
        Ok(VideoFrame {
            width: ow,
            height: oh,
            rgba,
            time: self.pts_to_seconds(pts),
        })
    }
}

/// Amounts of light from 0 to 1 as sRGB values. So many steps because sRGB is steepest near black.
fn screen_values() -> &'static [u8; 16384] {
    static TABLE: std::sync::OnceLock<Box<[u8; 16384]>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        Box::new(std::array::from_fn(|i| {
            let v = i as f32 / 16383.0;
            let v = if v <= 0.0031308 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            };
            (v * 255.0).round() as u8
        }))
    })
}
