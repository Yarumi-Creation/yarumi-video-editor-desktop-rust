# Third-party notices

Yarumi's own code is under the MIT licence (see LICENSE). The packages contain a GPL build of FFmpeg, so a package as a
whole is under GPL-3.0, and Slint is used under its GPL-3.0 option: its royalty-free licence cannot be combined with
GPL code. This is a summary, not legal advice.

Direct dependencies (see Cargo.lock for the full tree; run `cargo tree` for details):

| Crate | License |
|---|---|
| slint, slint-build | GPL-3.0-only (one of the three licences Slint offers) |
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
includes x264/x265). This repository holds no FFmpeg binaries. The packages contain unmodified third-party GPL builds
with their licence text; the release notes link to the builds and their source.

For downloads from the web the packages contain these unmodified programs, at the versions in
`packaging/web-tools.txt`; their licence texts are in the package's `licenses` folder:

- yt-dlp (https://github.com/yt-dlp/yt-dlp), the release's own executable. yt-dlp is under the Unlicense; the
  executable includes GPL-3.0-or-later code and is under that licence as a whole. Its source is at the same address,
  under the tag of its version.
- Deno (https://github.com/denoland/deno), MIT, which yt-dlp needs for some sites.
- ffmpeg and ffprobe, from the FFmpeg builds above.

"Update yt-dlp" downloads a newer yt-dlp from the same address into the user's data folder.

The Linux packages also contain libxkbcommon, libxkbcommon-x11 and libxcb-xkb from Ubuntu, unmodified except for
their library search path (MIT-style licences; https://xkbcommon.org, https://xcb.freedesktop.org).
