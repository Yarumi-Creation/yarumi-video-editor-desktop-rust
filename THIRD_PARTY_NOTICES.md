# Third-party notices

Direct dependencies (see Cargo.lock for the full tree; run `cargo tree` for details):

| Crate | License |
|---|---|
| slint, slint-build | GPLv3 / Slint Royalty-free Desktop / commercial — a license must be chosen for distribution |
| wgpu, pollster | MIT OR Apache-2.0 |
| serde, serde_json, thiserror, anyhow, uuid, tracing, tracing-subscriber, directories | MIT OR Apache-2.0 |
| rfd | MIT |
| ffmpeg-next | WTFPL (bindings); links FFmpeg, see below |
| cpal | Apache-2.0 |
| rtrb | MIT OR Apache-2.0 |
| ab_glyph | Apache-2.0 |
| fontdb | MIT |
| whisper-rs, whisper-rs-sys | Unlicense; compile and statically link whisper.cpp / ggml (MIT) |

Transcription models (ggml files) are not bundled; the user picks one, under that model's own licence.

Titles are drawn with a sans-serif font installed on the user's system (located through fontdb); no font
files are bundled.

FFmpeg is LGPL-2.1+ or GPL depending on build configuration. The development build links the FFmpeg
shared libraries found on the machine (the Gyan "full" build used during development is GPL because it
includes x264/x265). No FFmpeg binaries are bundled with this repository; redistribution rights will be
verified before any are.

The Linux packages also contain libxkbcommon, libxkbcommon-x11 and libxcb-xkb from Ubuntu, unmodified except for
their library search path (MIT-style licences; https://xkbcommon.org, https://xcb.freedesktop.org).
