//! CPAL output. The realtime callback only pops from a lock-free ring buffer and bumps atomics: no
//! allocation, locking or I/O. A feeder thread renders the mix ahead of the device.

use crate::{Mixer, Plan};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use yarumi_core::TrackId;

#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub name: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub format: String,
}

enum Cmd {
    Play {
        start: i64,
        plan: Plan,
    },
    /// `live`: more changes follow, so little is mixed ahead until the next plan that is not.
    Plan {
        plan: Plan,
        live: bool,
    },
    /// A short piece from there, once the one before it has been heard.
    Scrub {
        start: i64,
        plan: Plan,
    },
    Stop,
}

/// Chunk start sample and the per-track peaks in that chunk.
type PeakQueue = VecDeque<(i64, Vec<(TrackId, f32)>)>;

struct Shared {
    /// Frames handed to the device since the current play started.
    played: AtomicU64,
    /// Timeline sample at which the current play started.
    start: AtomicI64,
    playing: AtomicBool,
    /// Only short pieces are played, with nothing after them.
    scrubbing: AtomicBool,
    /// Set by the feeder to ask the callback to discard buffered audio; cleared by the callback.
    flush: AtomicBool,
    underruns: AtomicU64,
    /// Highest |sample| sent to the device per channel since the last `take_peaks`, as f32 bits
    /// (non-negative floats order like their bit patterns, so `fetch_max` works).
    peaks: [AtomicU32; 2],
    /// Per-track peaks of each rendered chunk, keyed by the chunk's first timeline sample. The feeder
    /// renders ahead of the device, so readers only take chunks the device has reached.
    track_peaks: Mutex<PeakQueue>,
}

pub struct AudioEngine {
    tx: Sender<Cmd>,
    shared: Arc<Shared>,
    device: Result<DeviceInfo, String>,
    errors: Receiver<String>,
}

const CHUNK: usize = 512;
/// How far the mix runs ahead of the device: far enough to open the next file without a gap, and, while a control is
/// dragged, near enough to hear it at once.
const AHEAD: Duration = Duration::from_millis(250);
const LIVE_AHEAD: Duration = Duration::from_millis(60);
/// Chunks of a piece heard while scrubbing (about 60 ms), and the samples over which it fades in and out.
const PIECE: usize = 6;
const PIECE_FADE: usize = 384;

impl AudioEngine {
    /// Opens the output device called `wanted`, or the default one, on a dedicated thread (CPAL streams are not `Send`
    /// everywhere).
    pub fn start(wanted: Option<String>) -> Self {
        let shared = Arc::new(Shared {
            played: AtomicU64::new(0),
            start: AtomicI64::new(0),
            playing: AtomicBool::new(false),
            scrubbing: AtomicBool::new(false),
            flush: AtomicBool::new(false),
            underruns: AtomicU64::new(0),
            peaks: [AtomicU32::new(0), AtomicU32::new(0)],
            track_peaks: Mutex::new(VecDeque::new()),
        });
        let (tx, rx) = channel();
        let (ready_tx, ready_rx) = sync_channel(1);
        let (err_tx, errors) = channel();
        let sh = shared.clone();
        let spawned =
            std::thread::Builder::new()
                .name("audio".into())
                .spawn(move || match open(sh.clone(), wanted.as_deref()) {
                    Ok((stream, producer, info)) => {
                        let _ = ready_tx.send(Ok(info.clone()));
                        feeder(rx, producer, sh, info.sample_rate, err_tx);
                        drop(stream);
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                    }
                });
        let device = match spawned {
            Ok(_) => ready_rx
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|_| Err("audio device timed out".into())),
            Err(e) => Err(e.to_string()),
        };
        match &device {
            Ok(d) => tracing::info!(
                "audio output: {} {} Hz {}ch {}",
                d.name,
                d.sample_rate,
                d.channels,
                d.format
            ),
            Err(e) => tracing::warn!("no audio output: {e}"),
        }
        Self {
            tx,
            shared,
            device,
            errors,
        }
    }

    pub fn device(&self) -> Result<&DeviceInfo, &str> {
        self.device.as_ref().map_err(String::as_str)
    }

    pub fn sample_rate(&self) -> Option<u32> {
        self.device.as_ref().ok().map(|d| d.sample_rate)
    }

    pub fn play(&self, start_sample: i64, plan: impl Into<Plan>) {
        let plan = plan.into();
        if self.device.is_ok() {
            self.shared.start.store(start_sample, Ordering::SeqCst);
            self.shared.played.store(0, Ordering::SeqCst);
            self.shared.scrubbing.store(false, Ordering::SeqCst);
            self.shared.playing.store(true, Ordering::SeqCst);
            let _ = self.tx.send(Cmd::Play {
                start: start_sample,
                plan,
            });
        }
    }

    /// Lets a short piece from `start_sample` be heard. Of several asked for while one is heard, only the last follows.
    /// Not for use while playing; there is no clock.
    pub fn scrub(&self, start_sample: i64, plan: Plan) {
        if self.device.is_ok() {
            self.shared.scrubbing.store(true, Ordering::SeqCst);
            self.shared.playing.store(true, Ordering::SeqCst);
            let _ = self.tx.send(Cmd::Scrub {
                start: start_sample,
                plan,
            });
        }
    }

    pub fn set_plan(&self, plan: Plan) {
        let _ = self.tx.send(Cmd::Plan { plan, live: false });
    }

    /// Changes the mix while a control is being dragged: heard within about `LIVE_AHEAD`, once what was already mixed
    /// has played. `set_plan` ends it.
    pub fn set_live_plan(&self, plan: Plan) {
        let _ = self.tx.send(Cmd::Plan { plan, live: true });
    }

    pub fn stop(&self) {
        self.shared.playing.store(false, Ordering::SeqCst);
        let _ = self.tx.send(Cmd::Stop);
    }

    /// Master clock: timeline sample currently being handed to the device, while playing.
    pub fn position(&self) -> Option<i64> {
        let on = |flag: &AtomicBool| flag.load(Ordering::SeqCst);
        (on(&self.shared.playing) && !on(&self.shared.scrubbing))
            .then(|| self.shared.start.load(Ordering::SeqCst) + self.shared.played.load(Ordering::SeqCst) as i64)
    }

    /// Peak level (0..=1) per output channel since the previous call.
    pub fn take_peaks(&self) -> [f32; 2] {
        self.shared
            .peaks
            .each_ref()
            .map(|a| f32::from_bits(a.swap(0, Ordering::Relaxed)))
    }

    /// Peak level (0..=1) per track over the audio played since the previous call.
    pub fn take_track_peaks(&self) -> HashMap<TrackId, f32> {
        let Ok(mut q) = self.shared.track_peaks.lock() else {
            return HashMap::new();
        };
        match self.position() {
            Some(pos) => drain_played(&mut q, pos),
            None => {
                q.clear();
                HashMap::new()
            }
        }
    }

    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }

    /// Decode errors reported by the feeder since the last call.
    pub fn take_errors(&self) -> Vec<String> {
        self.errors.try_iter().collect()
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.shared.playing.store(false, Ordering::SeqCst);
    }
}

pub(crate) fn name(device: &cpal::Device) -> String {
    device
        .description()
        .map_or_else(|_| "Unnamed device".into(), |d| d.name().to_string())
}

/// Names of the devices sound can be played on.
pub fn output_devices() -> Vec<String> {
    let found = cpal::default_host().output_devices().ok();
    found.into_iter().flatten().map(|d| name(&d)).collect()
}

/// A wanted device that is not there now, such as unplugged headphones, is replaced by the default one.
fn open(shared: Arc<Shared>, wanted: Option<&str>) -> Result<(cpal::Stream, rtrb::Producer<f32>, DeviceInfo), String> {
    let host = cpal::default_host();
    let device = wanted
        .and_then(|w| host.output_devices().ok()?.find(|d| name(d) == w))
        .or_else(|| host.default_output_device())
        .ok_or("no default output device")?;
    let name = name(&device);
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let config = supported.config();
    let rate = config.sample_rate;
    let channels = config.channels;
    let (producer, consumer) = rtrb::RingBuffer::<f32>::new(samples(AHEAD, rate));
    let format = supported.sample_format();
    let err = |e: cpal::Error| tracing::error!("audio stream error: {e}");
    let stream = match format {
        SampleFormat::F32 => {
            device.build_output_stream::<f32, _, _>(config, callback(consumer, shared, channels), err, None)
        }
        SampleFormat::I16 => {
            device.build_output_stream::<i16, _, _>(config, callback(consumer, shared, channels), err, None)
        }
        SampleFormat::I32 => {
            device.build_output_stream::<i32, _, _>(config, callback(consumer, shared, channels), err, None)
        }
        SampleFormat::U16 => {
            device.build_output_stream::<u16, _, _>(config, callback(consumer, shared, channels), err, None)
        }
        other => return Err(format!("unsupported device sample format {other:?}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((
        stream,
        producer,
        DeviceInfo {
            name,
            sample_rate: rate,
            channels,
            format: format!("{format:?}"),
        },
    ))
}

/// Interleaved stereo samples in `d`.
fn samples(d: Duration, rate: u32) -> usize {
    (d.as_secs_f64() * rate as f64) as usize * 2
}

fn callback<T>(
    mut consumer: rtrb::Consumer<f32>,
    shared: Arc<Shared>,
    channels: u16,
) -> impl FnMut(&mut [T], &cpal::OutputCallbackInfo) + Send + 'static
where
    T: SizedSample + FromSample<f32>,
{
    let ch = channels.max(1) as usize;
    move |data: &mut [T], _| {
        if shared.flush.load(Ordering::Acquire) {
            let n = consumer.slots();
            if let Ok(chunk) = consumer.read_chunk(n) {
                chunk.commit_all();
            }
            shared.flush.store(false, Ordering::Release);
        }
        let playing = shared.playing.load(Ordering::Relaxed);
        let mut played = 0u64;
        let mut starved = false;
        let mut peak = [0.0f32; 2];
        for frame in data.chunks_mut(ch) {
            let (l, r) = if playing && consumer.slots() >= 2 {
                played += 1;
                (consumer.pop().unwrap_or(0.0), consumer.pop().unwrap_or(0.0))
            } else {
                starved |= playing;
                (0.0, 0.0)
            };
            peak = [peak[0].max(l.abs()), peak[1].max(r.abs())];
            if ch == 1 {
                frame[0] = T::from_sample((l + r) * 0.5);
            } else {
                frame[0] = T::from_sample(l);
                frame[1] = T::from_sample(r);
                for s in &mut frame[2..] {
                    *s = T::from_sample(0.0);
                }
            }
        }
        shared.played.fetch_add(played, Ordering::Release);
        for (a, p) in shared.peaks.iter().zip(peak) {
            a.fetch_max(p.to_bits(), Ordering::Relaxed);
        }
        if starved && !shared.scrubbing.load(Ordering::Relaxed) {
            shared.underruns.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn feeder(
    rx: Receiver<Cmd>,
    mut producer: rtrb::Producer<f32>,
    shared: Arc<Shared>,
    rate: u32,
    errors: Sender<String>,
) {
    let mut mixer = Mixer::new(rate);
    let mut cursor: Option<i64> = None;
    let mut piece: Option<(i64, Plan)> = None;
    let mut buf = vec![0.0f32; CHUNK * 2];
    // Samples kept free in the ring.
    let mut spare = 0;
    loop {
        let cmd = if cursor.is_some() {
            match rx.try_recv() {
                Ok(c) => Some(c),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
            }
        } else {
            let wait = if piece.is_some() { 2 } else { 100 };
            match rx.recv_timeout(Duration::from_millis(wait)) {
                Ok(c) => Some(c),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        };
        match cmd {
            Some(Cmd::Play { start, plan }) => {
                piece = None;
                spare = 0;
                mixer.set_plan(plan);
                if let Ok(mut q) = shared.track_peaks.lock() {
                    q.clear();
                }
                // Discard audio buffered for the previous position and wait for the callback to do it.
                shared.flush.store(true, Ordering::Release);
                let t = Instant::now();
                while shared.flush.load(Ordering::Acquire) && t.elapsed() < Duration::from_millis(300) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                shared.played.store(0, Ordering::SeqCst);
                cursor = Some(start);
            }
            Some(Cmd::Plan { plan, live }) => {
                spare = if live { samples(AHEAD - LIVE_AHEAD, rate) } else { 0 };
                mixer.set_plan(plan);
            }
            Some(Cmd::Scrub { start, plan }) => {
                cursor = None;
                // The next one is taken first, when there is one already.
                piece = Some((start, plan));
                continue;
            }
            Some(Cmd::Stop) => {
                (cursor, piece) = (None, None);
                shared.flush.store(true, Ordering::Release);
            }
            None => {}
        }
        let heard = producer.slots() == producer.buffer().capacity() && !shared.flush.load(Ordering::Acquire);
        if let Some((start, plan)) = piece.take_if(|_| heard) {
            mixer.set_plan(plan);
            for n in 0..PIECE {
                for e in mixer.render(start + (n * CHUNK) as i64, CHUNK, &mut buf) {
                    let _ = errors.send(e);
                }
                for (i, s) in buf.iter_mut().enumerate() {
                    let at = n * CHUNK + i / 2;
                    let edge = at.min(PIECE * CHUNK - 1 - at);
                    *s *= (edge as f32 / PIECE_FADE as f32).min(1.0);
                }
                if let Ok(chunk) = producer.write_chunk_uninit(CHUNK * 2) {
                    chunk.fill_from_iter(buf.iter().copied());
                }
            }
        }
        let Some(pos) = cursor.as_mut() else { continue };
        let mut wrote = false;
        while producer.slots() >= spare + CHUNK * 2 {
            for e in mixer.render(*pos, CHUNK, &mut buf) {
                let _ = errors.send(e);
            }
            if let Ok(chunk) = producer.write_chunk_uninit(CHUNK * 2) {
                chunk.fill_from_iter(buf.iter().copied());
            }
            if let Ok(mut q) = shared.track_peaks.lock() {
                // Bounded in case nobody reads the meters.
                if q.len() >= 1024 {
                    q.pop_front();
                }
                q.push_back((*pos, mixer.track_peaks().iter().map(|(t, p)| (*t, *p)).collect()));
            }
            *pos += CHUNK as i64;
            wrote = true;
        }
        if !wrote {
            std::thread::sleep(Duration::from_millis(3));
        }
    }
}

/// Takes the chunks that start before timeline sample `pos` and returns each track's highest peak.
fn drain_played(q: &mut PeakQueue, pos: i64) -> HashMap<TrackId, f32> {
    let mut out = HashMap::new();
    while q.front().is_some_and(|(start, _)| *start < pos) {
        for (t, p) in q.pop_front().map(|(_, v)| v).unwrap_or_default() {
            let e = out.entry(t).or_insert(0.0f32);
            *e = e.max(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two seconds: silence, then a tone.
    fn half_silent() -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("yarumi-scrub-{}.wav", std::process::id()));
        let n = 96_000u32;
        let mut f = b"RIFF".to_vec();
        f.extend((36 + n * 2).to_le_bytes());
        f.extend(b"WAVEfmt ");
        f.extend(16u32.to_le_bytes());
        f.extend([1, 0, 1, 0]);
        f.extend(48_000u32.to_le_bytes());
        f.extend(96_000u32.to_le_bytes());
        f.extend([2, 0, 16, 0]);
        f.extend(b"data");
        f.extend((n * 2).to_le_bytes());
        for i in 0..n {
            let v = (i as f32 * 0.06).sin() * if i < n / 2 { 0.0 } else { 16_000.0 };
            f.extend((v as i16).to_le_bytes());
        }
        std::fs::write(&path, f).unwrap();
        path
    }

    #[test]
    fn scrubbing_plays_short_faded_pieces_and_skips_to_the_last() {
        let path = half_silent();
        let plan = Plan::from(vec![crate::Segment {
            sound: path.clone().into(),
            start: 0,
            end: 96_000,
            source_offset: 0,
            speed: 1.0,
            keep_pitch: false,
            gain: 1.0,
            envelope: None,
            balance: [1.0, 1.0],
            track: TrackId::new(),
            eq: [0.0; 3],
            comp: crate::CompSettings {
                threshold_db: 0.0,
                ratio: 1.0,
                attack_ms: 10.0,
                release_ms: 100.0,
                makeup_db: 0.0,
            },
            fx: Default::default(),
            bus: None,
            send: None,
        }]);
        let shared = Arc::new(Shared {
            played: AtomicU64::new(0),
            start: AtomicI64::new(0),
            playing: AtomicBool::new(true),
            scrubbing: AtomicBool::new(true),
            flush: AtomicBool::new(false),
            underruns: AtomicU64::new(0),
            peaks: [AtomicU32::new(0), AtomicU32::new(0)],
            track_peaks: Mutex::new(VecDeque::new()),
        });
        let (tx, rx) = channel();
        let (producer, mut out) = rtrb::RingBuffer::<f32>::new(samples(AHEAD, 48_000));
        let (errors, failed) = channel();
        let feed = std::thread::spawn(move || feeder(rx, producer, shared, 48_000, errors));
        let scrub = |start| {
            let plan = plan.clone();
            tx.send(Cmd::Scrub { start, plan }).unwrap();
        };
        let whole = PIECE * CHUNK * 2;
        let wait = |out: &rtrb::Consumer<f32>| {
            let t = Instant::now();
            while out.slots() < whole && t.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(out.slots(), whole);
        };
        let hear = |out: &mut rtrb::Consumer<f32>| -> Vec<f32> { std::iter::from_fn(|| out.pop().ok()).collect() };
        scrub(60_000);
        wait(&out);
        // Asked for while that one is still to be heard.
        for at in [70_000, 80_000, 1_000] {
            scrub(at);
        }
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(out.slots(), whole, "it is not cut short, nor do they pile up");
        let first = hear(&mut out);
        let loud = |s: &[f32]| s.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(loud(&first) > 0.3 && loud(&first[..20]) < 0.02 && loud(&first[whole - 20..]) < 0.02);
        wait(&out);
        assert_eq!(
            loud(&hear(&mut out)),
            0.0,
            "the last one asked for is in the silent half"
        );
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(out.slots(), 0, "and nothing follows");
        assert_eq!(failed.try_iter().count(), 0);
        drop(tx);
        feed.join().unwrap();
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn track_peaks_wait_for_the_device_position() {
        let (a, b) = (TrackId::new(), TrackId::new());
        let mut q = VecDeque::from([
            (0, vec![(a, 0.5)]),
            (512, vec![(a, 0.25), (b, 0.75)]),
            (1024, vec![(b, 1.0)]),
        ]);
        assert!(drain_played(&mut q, 0).is_empty());
        let got = drain_played(&mut q, 600);
        assert_eq!((got[&a], got[&b]), (0.5, 0.75));
        assert_eq!(q.len(), 1);
        assert_eq!(drain_played(&mut q, 2000)[&b], 1.0);
        assert!(q.is_empty());
    }
}
