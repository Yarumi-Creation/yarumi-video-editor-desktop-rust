//! Background preview renderer. The UI thread sends render plans; the worker always skips to the newest
//! request so scrubbing never queues up stale frames, and posts finished frames back to the event loop.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;
use yarumi_compositor::{Compositor, DecoderPool, Layer};

pub struct Job {
    pub id: u64,
    pub layers: Vec<Layer>,
    pub width: u32,
    pub height: u32,
    /// Files whose decoders to close before rendering.
    pub release: Vec<std::path::PathBuf>,
}

pub struct Done {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub errors: Vec<String>,
    pub render_ms: f64,
    /// Requests superseded before they were rendered (dropped frames while playing).
    pub skipped: u64,
    /// Which compositor rendered this frame (GPU adapter or CPU with the reason).
    pub compositor: String,
    pub gpu: bool,
    /// Hardware decoding API used for this frame's video, `None` when decoded in software (or no video).
    pub hw_decode: Option<&'static str>,
}

pub struct Preview {
    tx: Sender<Job>,
    next_id: u64,
    last: Option<(Vec<Layer>, u32, u32)>,
    release: Vec<std::path::PathBuf>,
}

impl Preview {
    /// `deliver` runs on the worker thread and must forward the result to the UI thread.
    pub fn spawn(deliver: impl Fn(Done) + Send + 'static) -> Self {
        let (tx, rx) = channel::<Job>();
        std::thread::Builder::new()
            .name("preview".into())
            .spawn(move || worker(rx, deliver))
            .expect("spawn preview thread");
        Self {
            tx,
            next_id: 0,
            last: None,
            release: Vec::new(),
        }
    }

    /// Queues a render unless it is identical to the previous request.
    pub fn request(&mut self, layers: Vec<Layer>, width: u32, height: u32) {
        let key = (layers, width, height);
        if self.last.as_ref() == Some(&key) {
            return;
        }
        self.next_id += 1;
        self.last = Some(key.clone());
        let (layers, width, height) = key;
        // The worker only ends when this sender is dropped, so a send error means it crashed.
        if self
            .tx
            .send(Job {
                id: self.next_id,
                layers,
                width,
                height,
                release: std::mem::take(&mut self.release),
            })
            .is_err()
        {
            tracing::error!("preview worker is not running");
        }
    }

    /// Forces the next request to render even if unchanged (e.g. after relinking media).
    pub fn invalidate(&mut self) {
        self.last = None;
    }

    /// Closes the worker's decoder of `path` with the next request.
    pub fn release(&mut self, path: std::path::PathBuf) {
        self.release.push(path);
        self.invalidate();
    }
}

fn worker(rx: Receiver<Job>, deliver: impl Fn(Done)) {
    let mut pool = DecoderPool::new(8);
    let mut comp = Compositor::new();
    while let Ok(mut job) = rx.recv() {
        let mut skipped = 0;
        let mut release = std::mem::take(&mut job.release);
        // Cancel obsolete work: keep only the newest pending request.
        while let Ok(mut newer) = rx.try_recv() {
            release.append(&mut newer.release);
            job = newer;
            skipped += 1;
        }
        for p in &release {
            pool.close(p);
        }
        let t = Instant::now();
        let (rgba, errors) = comp.render(&job.layers, &mut pool, job.width, job.height);
        deliver(Done {
            id: job.id,
            width: job.width,
            height: job.height,
            rgba,
            errors,
            render_ms: t.elapsed().as_secs_f64() * 1000.0,
            skipped,
            compositor: comp.describe(),
            gpu: comp.is_gpu(),
            hw_decode: pool.take_hardware(),
        });
    }
}
