# Architecture

Cargo workspace, one crate per subsystem. Dependencies only point downward.

```
app (binary: state, interaction, wiring; preview worker thread)
 ├── ui          Slint markup compiled at build time (crates/ui/ui/*.slint)
 ├── export      encoder registry (probed by test-opening), render → encode → mux pipeline
 │    ├── compositor  timeline evaluation, CPU reference + WGPU/WGSL compositing; shared by preview and export
 │    └── audio       timeline audio plan, mixer, CPAL output engine (audio-master clock)
 ├── media       FFmpeg/libav (ffmpeg-next): probe, video decoder, resampled audio decoder
 ├── project     versioned .yvproj format, assets, atomic save, migration
 │    └── timeline
 ├── timeline    Sequence/Track/Clip model, edit operations, EditCommand + Editor (undo/redo), snapping
 │    ├── track    2D motion tracking on pictures in memory: points and flat regions (no dependencies)
 │    └── core
 ├── gpu         WGPU adapter discovery (wgpu 30)
 └── core        Rational time, FrameRate, timecode, typed ids
```

Crates planned for later phases (created only when they have real code): `effects`, `color`,
`animation`, `subtitles`, `converter`, `plugins`, `cache` (SQLite).

The workspaces live in the app crate, one module each under `crates/app/src/app/` (`effects`, `media`, `vfx`,
`mixer`, `subtitles`, `manim_studio`, `export`, `params`) with pure helpers beside them (`scopes.rs`,
`manim.rs`). Manim runs as a separate Python process (`python -m manim render …`, interpreter from
`YARUMI_PYTHON`); its output is imported like any other media file, each render as a new file.

## Media, preview and export

- `media` decoders are long-lived and stateful: sequential requests decode forward, seeks happen only on
  backward jumps or jumps of more than 2 s. Each thread owns its decoders (`compositor::DecoderPool`, LRU).
- `compositor::plan` turns a sequence frame into layers (bottom to top); `render` (CPU) and
  `GpuCompositor::render` (WGSL, pixel-parity tested against the CPU path) draw them. `Compositor` picks the
  GPU and falls back to the CPU with a reason. The preview worker and the exporter use the same code, so the
  export matches the monitor.
- Clip parameters (`timeline::ClipParams`) hold a value or keyframes per property; keyframes are stored in
  source frames so trims, slips and razor cuts keep them on the same picture.
- The preview worker drains its queue to the newest request (obsolete frames are skipped and counted as
  dropped while playing).
- `audio::Mixer` mixes the timeline's audio segments into stereo f32. The CPAL callback only pops a
  lock-free ring buffer (no locks, no allocation); a feeder thread renders into it. The played-sample
  counter is the playback clock at 1× forward.
- `export` probes encoders by opening them with a small test configuration, so hardware encoders (AMF,
  NVENC, Quick Sync, VA-API, VideoToolbox) are listed as usable only when the driver really works.
  Media Foundation is never labelled hardware because it may choose a software transform.

## Time

- Authoritative time is exact: `core::Rational` (i64 num/den, i128 intermediates) and `FrameRate`.
- Sequence positions are integer frames at the sequence rate. `Clip::source_in` is also in sequence
  frames; conversion to source timestamps happens at decode time through rationals.
- Audio sample positions come from `FrameRate::frame_to_sample` (sample-accurate, no float drift).
- Floats are only used for display (pixels, zoom).

## Editing

Every change goes through a typed, serializable `EditCommand`. `Editor::execute` applies it to a working
copy, validates invariants in debug builds, then swaps it in — a failed edit never leaves partial state.
Drag edits clamp to the legal range (source handles, neighbours, frame 0). Undo history stores sequence
snapshots (bounded to 500); this is a deliberate shortcut, marked in code, to revisit for very large projects.

Track clip lists are sorted and non-overlapping, so `Track::clips_in_range` finds visible clips by binary
search. The UI only builds rows for visible clips (timeline virtualization).

## Compositions

A composition is a `Sequence` with `comp` set; its layers are clips, normally one per track. `timeline::layer` holds
parenting, mattes and labels. `compositor::plan_at` resolves parents into each layer's placement and wraps a matted
layer in `Source::Matted`, so preview and export need no special cases. See [docs/VFX_PLAN.md](docs/VFX_PLAN.md).

## UI

- Slint, default renderer. The Rust side owns all state; Slint holds view models only.
- Models are updated in place when their length is unchanged, so live pointer grabs survive refreshes.
- Drags show local visual feedback in Slint and commit a single command on release (one undo step).
- Expensive work (GPU enumeration) runs on a worker thread and posts back with `upgrade_in_event_loop`.

## GPU plan

Slint 1.19 can share GPU resources only with wgpu 29/30 (`unstable-wgpu-30`), so the workspace pins
`wgpu = 30`. Today the compositor renders offscreen and reads the frame back; the next step is a shared device so Slint
displays the texture without the CPU round-trip.

## Playback clock

`app::transport` derives the current frame from a monotonic `Instant` and the exact frame rate; the UI
timer only samples it. While audio plays at 1× forward, the audio device's played-sample position is
the master clock instead; shuttle speeds and reverse use the `Instant` clock without sound.
