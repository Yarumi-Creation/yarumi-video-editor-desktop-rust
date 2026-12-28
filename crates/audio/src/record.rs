//! Recording from an input device into a WAV file.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::sync_channel;
use std::thread::JoinHandle;
use std::time::Duration;

/// Names of the devices that can be recorded from.
pub fn input_devices() -> Vec<String> {
    let found = cpal::default_host().input_devices().ok();
    found.into_iter().flatten().map(|d| crate::engine::name(&d)).collect()
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    frames: AtomicU64,
    /// Highest |sample| since it was last read, as f32 bits.
    peak: AtomicU32,
    /// Samples that came while the disk was too slow.
    lost: AtomicU64,
}

/// Records from when it is made until `finish` (or until it is dropped).
pub struct Recorder {
    shared: Arc<Shared>,
    writer: Option<JoinHandle<Result<(), String>>>,
    pub path: PathBuf,
    pub device: String,
    pub rate: u32,
}

impl Recorder {
    /// Into a new file; one that exists is never written over. `wanted` is a device by name, else the default one.
    pub fn start(path: PathBuf, wanted: Option<String>) -> Result<Self, String> {
        let shared = Arc::new(Shared::default());
        let (tx, rx) = sync_channel(1);
        let (sh, to) = (shared.clone(), path.clone());
        let writer = std::thread::Builder::new()
            .name("record".into())
            .spawn(move || {
                let (stream, mut samples, name, rate, channels) = match open(&sh, wanted.as_deref()) {
                    Ok(o) => o,
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        return Ok(());
                    }
                };
                let mut wav = match Wav::create(&to, rate, channels) {
                    Ok(w) => w,
                    Err(e) => {
                        let _ = tx.send(Err(format!("{}: {e}", to.display())));
                        return Ok(());
                    }
                };
                let _ = tx.send(Ok((name, rate)));
                let result = loop {
                    let last = sh.stop.load(Ordering::Acquire);
                    let waiting = samples.slots();
                    let ready = samples.read_chunk(waiting).map(|c| c.into_iter().collect::<Vec<f32>>());
                    if let Err(e) = wav.write(&ready.unwrap_or_default()) {
                        break Err(e.to_string());
                    }
                    if last {
                        break Ok(());
                    }
                    std::thread::sleep(Duration::from_millis(20));
                };
                drop(stream);
                result.and(wav.finish().map_err(|e| e.to_string()))
            })
            .map_err(|e| e.to_string())?;
        let (device, rate) = rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|_| Err("the input device does not answer".into()))
            .inspect_err(|_| shared.stop.store(true, Ordering::Release))?;
        Ok(Self {
            shared,
            writer: Some(writer),
            path,
            device,
            rate,
        })
    }

    pub fn seconds(&self) -> f64 {
        self.shared.frames.load(Ordering::Relaxed) as f64 / self.rate as f64
    }

    /// Peak level (0..=1) since the previous call.
    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.shared.peak.swap(0, Ordering::Relaxed))
    }

    /// Stops and closes the file; an error when not all of the sound is in it.
    pub fn finish(mut self) -> Result<PathBuf, String> {
        self.close()?;
        match self.shared.lost.load(Ordering::Relaxed) {
            0 => Ok(self.path.clone()),
            n => Err(format!("the disk was too slow, {n} samples are missing")),
        }
    }

    fn close(&mut self) -> Result<(), String> {
        self.shared.stop.store(true, Ordering::Release);
        match self.writer.take().map(JoinHandle::join) {
            Some(Err(_)) => Err("the recording stopped unexpectedly".into()),
            Some(Ok(r)) => r,
            None => Ok(()),
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

type Opened = (cpal::Stream, rtrb::Consumer<f32>, String, u32, u16);

fn open(shared: &Arc<Shared>, wanted: Option<&str>) -> Result<Opened, String> {
    let host = cpal::default_host();
    let device = wanted
        .and_then(|w| host.input_devices().ok()?.find(|d| crate::engine::name(d) == w))
        .or_else(|| host.default_input_device())
        .ok_or("no microphone or other input found")?;
    let supported = device.default_input_config().map_err(|e| e.to_string())?;
    let config = supported.config();
    let (rate, channels) = (config.sample_rate, config.channels);
    // Devices with many inputs: the first two.
    let kept = channels.clamp(1, 2);
    // Two seconds, should the disk be busy.
    let (tx, rx) = rtrb::RingBuffer::new(rate as usize * kept as usize * 2);
    let err = |e: cpal::Error| tracing::error!("recording: {e}");
    let sh = shared.clone();
    let stream = match supported.sample_format() {
        SampleFormat::F32 => device.build_input_stream::<f32, _, _>(config, callback(tx, sh, channels), err, None),
        SampleFormat::I16 => device.build_input_stream::<i16, _, _>(config, callback(tx, sh, channels), err, None),
        SampleFormat::I32 => device.build_input_stream::<i32, _, _>(config, callback(tx, sh, channels), err, None),
        SampleFormat::U16 => device.build_input_stream::<u16, _, _>(config, callback(tx, sh, channels), err, None),
        other => return Err(format!("unsupported sample format {other:?}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, rx, crate::engine::name(&device), rate, kept))
}

fn callback<T>(
    mut to: rtrb::Producer<f32>,
    shared: Arc<Shared>,
    channels: u16,
) -> impl FnMut(&[T], &cpal::InputCallbackInfo) + Send + 'static
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let (all, kept) = (channels.max(1) as usize, channels.clamp(1, 2) as usize);
    move |data: &[T], _| {
        let mut peak = 0f32;
        for frame in data.chunks_exact(all) {
            // Whole frames only, or left and right would change places.
            let room = to.slots() >= kept;
            for s in &frame[..kept] {
                let v = f32::from_sample(*s);
                peak = peak.max(v.abs());
                if room {
                    let _ = to.push(v);
                } else {
                    shared.lost.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        shared.peak.fetch_max(peak.to_bits(), Ordering::Relaxed);
        shared.frames.fetch_add((data.len() / all) as u64, Ordering::Relaxed);
    }
}

/// A WAV file of 32-bit floats, readable up to its last second even when it is never finished.
struct Wav {
    file: BufWriter<File>,
    bytes: u64,
    /// Bytes per second, and of data when the sizes at the start were last written.
    second: u64,
    noted: u64,
}

const HEADER: u64 = 44;

impl Wav {
    fn create(path: &Path, rate: u32, channels: u16) -> std::io::Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut file = BufWriter::new(File::create_new(path)?);
        let frame = channels as u32 * 4;
        let mut h = Vec::new();
        h.extend(b"RIFF\0\0\0\0WAVEfmt ");
        h.extend(16u32.to_le_bytes());
        h.extend(3u16.to_le_bytes()); // floats
        h.extend(channels.to_le_bytes());
        h.extend(rate.to_le_bytes());
        h.extend((rate * frame).to_le_bytes());
        h.extend((frame as u16).to_le_bytes());
        h.extend(32u16.to_le_bytes());
        h.extend(b"data\0\0\0\0");
        file.write_all(&h)?;
        Ok(Self {
            file,
            bytes: 0,
            second: (rate * frame) as u64,
            noted: 0,
        })
    }

    fn write(&mut self, samples: &[f32]) -> std::io::Result<()> {
        let more = samples.len() as u64 * 4;
        if self.bytes + more > u32::MAX as u64 - HEADER {
            return Err(std::io::Error::other("a WAV file cannot be longer than 4 GB"));
        }
        for s in samples {
            self.file.write_all(&s.to_le_bytes())?;
        }
        self.bytes += more;
        if self.bytes - self.noted >= self.second {
            self.finish()?;
        }
        Ok(())
    }

    /// Writes how long it is by now.
    fn finish(&mut self) -> std::io::Result<()> {
        let n = self.bytes as u32;
        self.file.seek(SeekFrom::Start(4))?;
        self.file.write_all(&(n + HEADER as u32 - 8).to_le_bytes())?;
        self.file.seek(SeekFrom::Start(HEADER - 4))?;
        self.file.write_all(&n.to_le_bytes())?;
        self.file.seek(SeekFrom::End(0))?;
        self.file.flush()?;
        self.noted = self.bytes;
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn recordings_are_read_back_as_they_were_and_never_replace_a_file() {
    let path = std::env::temp_dir().join(format!("yarumi-record-{}.wav", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let sound: Vec<f32> = (0..96_000).map(|i| (i as f32 * 0.01).sin() * 0.5).collect();
    let mut wav = Wav::create(&path, 48_000, 2).unwrap();
    for part in sound.chunks(1000) {
        wav.write(part).unwrap();
    }
    wav.finish().unwrap();
    assert!(Wav::create(&path, 48_000, 2).is_err());
    drop(wav);
    let mut dec = yarumi_media::AudioDecoder::open(&path, 48_000).unwrap();
    assert_eq!(dec.read(0, 48_000).unwrap(), sound);
    assert_eq!(dec.read(48_000, 10).unwrap(), [0.0; 20]);
    let _ = std::fs::remove_file(&path);
}
