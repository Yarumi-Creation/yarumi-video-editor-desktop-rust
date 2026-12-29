# Yarumi

A native, cross-platform non-linear video editor written in Rust with a Slint interface.

> **Status: pre-release.** [Downloads](https://github.com/Yarumi-Creation/yarumi-video-editor-desktop-rust/releases)
> for Windows and Linux. Editing, effects, colour, audio, titles, Manim Studio, subtitles with local
> transcription, multicam, interchange and export all work on Windows, where it is developed and tested. The
> Linux packages are built, installed and started by CI, but have not been used for editing on a real desktop.
> The code builds and passes its tests on macOS; there is no macOS download.
> See [DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md) for exactly what works and how it was
> checked.

## Install from a terminal

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/Yarumi-Creation/yarumi-video-editor-desktop-rust/main/install.ps1 | iex
```

Linux x86_64:

```sh
curl -fsSL https://raw.githubusercontent.com/Yarumi-Creation/yarumi-video-editor-desktop-rust/main/install.sh | sh
```

Both install the latest release for your user only, without administrator rights, after checking the download
against `SHA256SUMS`. Yarumi tells you on its Home page when a new version is out and can update itself; running the line again
updates it too. To remove Yarumi: Settings → Apps on Windows,
`~/.local/opt/yarumi/bin/yarumi-uninstall` on Linux.

## What works today

- Timeline with V/A tracks, targeting, lock, visibility, mute/solo, add tracks
- Frame-accurate edits: insert, overwrite, razor, delete, ripple delete, move (across tracks),
  trim, ripple trim, rolling, slip, slide — linked clips follow — with undo/redo
- Drag and drop from the bin to a track, and transitions or plugins onto a clip
- VFX Studio: compositions with layers, null objects, parenting, anchor points, track mattes, Bézier keyframe curves, formulas, shader effects, templates, a node editor, motion tracking, corner pinning, stabilization, 3D layers with cameras and lights, particles, rigging, puppet pins, motion blur, time effects, parameters that follow sound, and Manim scenes as layers (limits and what is missing: [docs/VFX_PLAN.md](docs/VFX_PLAN.md))
- 18 blend modes (Multiply, Screen, Overlay, Soft light and more), adjustment layers, and paste attributes
- Snapping, markers, in/out points, timecode (incl. 29.97/59.94 drop-frame)
- Instant-based playback clock (Space, J/K/L shuttle, frame stepping, edit-point jumps)
- Media import through FFmpeg (video, audio, images) with thumbnails, metadata and offline detection
- Program monitor with decoded frames from a background renderer (WGPU compositor, CPU fallback, frame dropping); hardware decoding where available (D3D11VA, VideoToolbox, VAAPI), shown per frame
- Clip position / scale / rotation / opacity / volume in the Inspector, with keyframes
- Clip speed (10–1000 %) from the Inspector or the Rate stretch tool, reverse playback, keyframed speed ramps, frame blending and optical flow
- Transitions: cross dissolve, dip to black, dip to white, wipes in four directions, diagonal, box, barn door, iris and clock wipes (video and audio), from the Effects workspace or Ctrl+D; brightness / contrast / saturation colour wheels (lift / gamma / gain), curves, Gaussian blur, sharpen, chroma key, rectangle / ellipse / freeform polygon masks (keyframable, drawn and dragged on the monitor with the Mask tool) and 3D LUTs (.cube) per clip
- Several sequences per project (tabs above the timeline: new, duplicate, delete, switch, rename), nestable in each other (or nest selected clips)
- Audio mixer: track volume, balance, mute/solo, 3-band EQ, compressor, submix buses with routing and aux sends, master limiter, per-track, bus and master peak meters
- Motion Graphics: styled titles (font, weight, size, colour, alignment) with keyframable transform; one-click animation presets (fade, slide, rise, pop, slow zoom) for any video clip
- Manim Studio: edit a scene script (or start from a template), render it with Manim at the sequence size and rate (or draft), with or without a background; settings of a scene are editable in the Inspector
- Videos from the web with the built-in yt-dlp: quality or sound only, playlists, a part of a video, subtitles (no sign-in, no copy-protected videos, no live streams)
- Media workspace: asset details, offline detection and relinking of moved files; preview proxies (540p copies in the app data folder, never used by export)
- Subtitles workspace: cue list with jump, text editing, SRT / WebVTT / ASS import and export (ASS keeps the title look); soft subtitle tracks in exported MP4 / MOV / MKV / WebM (styled ASS in MKV)
- Color workspace: luma waveform, RGB histogram and vectorscope beside brightness, contrast and saturation
- Audio playback through CPAL, with the audio device as the master clock at normal speed
- Preview quality: Full, 1/2, 1/4, or Auto, which follows what playback can keep up with
- Export loudness targets (−14, −16, −23 LUFS) that keep peaks under −1 dBTP
- Export to MP4/MOV/MKV/WebM: encoders probed on your machine (incl. AMD AMF / NVENC / Quick Sync when
  they actually work), progress and cancel, two-pass x264, 10-bit HDR (PQ / HLG), presets, and a queue of several exports
- Filter plugins: JSON manifests wrapping allowlisted FFmpeg filters as clip effects (see docs/PLUGIN_DEVELOPMENT.md)
- Resizable editing panels with remembered sizes and named saved layouts
- Titles (text generator) with the same transform, opacity, colour and keyframes as video
- SRT / WebVTT subtitle import as burned-in titles
- File Converter: re-encode one video file, or a batch of them, with the probed encoders, or copy the streams into another container without loss; audio files to MP3 / AAC / FLAC / WAV / Opus and images to PNG / JPEG / WebP
- Timeline export and import: OpenTimelineIO and CMX 3600 EDL; keyframe graph with linear / ease / hold easing
- Effects on the GPU: blur, sharpen, 3D LUTs, chroma key, colour wheels and curves (WGSL; CPU fallback)
- Masks: rectangle, ellipse, freeform and curved, with keyframed box and animated shape
- Multicam: cameras synced by their sound, angles cut with keys 1–9 or from an angle grid on the monitor
- Local transcription with whisper.cpp into subtitle cues (your model file; nothing is uploaded)
- Numbered pictures, OpenEXR included, as video clips
- Transparent export: ProRes 4444, FFV1, VP9 and PNG pictures
- Export to animated GIF and numbered image sequences
- Collect files: the project with its media and LUTs in one movable folder
- Versioned project files (`.yvproj`) with atomic save and `.bak` backup; autosave with crash recovery
- AMOLED / Dark / Light themes with selectable accent colour
- GPU adapter discovery through WGPU, shown on the Home page

## Build and run

```
cargo run -p yarumi --release
```

See [BUILDING.md](BUILDING.md) for platform dependencies.

Manim Studio is optional. Pick a Python that has Manim Community with "Interpreter…", or let "Set up
Manim" create an environment for it (downloads from PyPI). `YARUMI_PYTHON` overrides both. Without Manim
the workspace says so and rendering stays disabled.

Transcription needs a whisper.cpp model file (`ggml-*.bin`, e.g. from the whisper.cpp project), picked
once in the Subtitles workspace. Building it needs CMake and a C++ compiler (see BUILDING.md).

## Keyboard

| Key | Action | Key | Action |
|---|---|---|---|
| V | Selection | C | Razor (Shift-click: all tracks) |
| A / Shift+A | Track select fwd / back | Y / U | Slip / Slide |
| B / N | Ripple / Rolling edit | H / Z | Hand / Zoom |
| , / . | Insert / Overwrite from bin | Ctrl+K / Ctrl+Shift+K | Cut targeted / all tracks at playhead |
| Del / Shift+Del | Delete / Ripple delete | Space, J K L | Play/stop, shuttle |
| ← → (Shift ×5) | Step frames | ↑ ↓ | Previous / next edit |
| I / O / Shift+X | In / Out / clear | M | Marker |
| S | Snapping | = − \\ | Zoom in / out / fit |
| Ctrl+Z / Ctrl+Shift+Z | Undo / Redo | Ctrl+N/O/S, Ctrl+Shift+S | Project files |
| Ctrl+I | Import media | Ctrl+D | Cross dissolve into the selected clip(s) (toggle) |
| Ctrl+C / Ctrl+X | Copy / cut selected clips | Ctrl+V | Paste at the playhead (same tracks, overwrites) |
| Ctrl+Alt+V | Paste attributes onto the selected clips | Shift+F / Shift+P | Picture on the whole screen / save the frame |
| 1–9 | Cut to multicam angle | Shift+M | Mask tool |
| Tab / Shift+Tab | Move between buttons | Space / Enter | Press the focused button |

Mouse: wheel scrolls horizontally, Shift+wheel vertically, Ctrl+wheel zooms at the cursor. Hold the middle button and drag to move the timeline. Right-click a clip or empty space for a menu. Drag in empty lane space to box-select clips (Shift adds to the selection). On the program monitor the wheel zooms and the middle button moves the picture.

## Documentation

[ARCHITECTURE](ARCHITECTURE.md) · [BUILDING](BUILDING.md) · [DEVELOPMENT_STATUS](DEVELOPMENT_STATUS.md) ·
[ROADMAP](ROADMAP.md) · [CONTRIBUTING](CONTRIBUTING.md) · [SECURITY](SECURITY.md) ·
[CHANGELOG](CHANGELOG.md) · [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES.md) · [Project format](docs/PROJECT_FORMAT.md) · [Codecs](docs/CODEC_SUPPORT.md) · [GPU](docs/GPU_SUPPORT.md) · [Manim](docs/MANIM_INTEGRATION.md) · [Converter](docs/CONVERTER_SUPPORT.md)

## License

Yarumi's own code is under the [MIT licence](LICENSE). The packages also contain a GPL build of FFmpeg (with x264 and
x265) and Slint under GPL-3.0, so a package as a whole is under GPL-3.0; see
[THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES.md).
