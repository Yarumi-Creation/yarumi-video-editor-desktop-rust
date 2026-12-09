# File Converter

The **File Converter** workspace re-encodes video files without building a sequence.

## How it works

Each input file is wrapped in a one-clip project at the file's own frame size and frame rate
(`crates/export/src/convert.rs`). It then goes through the same render → encode → mux path as sequence
export, so every encoder, bitrate and container option in [CODEC_SUPPORT.md](CODEC_SUPPORT.md) applies.
Input files are only read.

- **Output:** chosen by the file extension in the save dialog:
  - video: MP4, MOV, MKV or WebM;
  - audio only: `.mp3` (LAME), `.m4a` (AAC), `.flac`, `.wav` (PCM 16-bit), `.opus` (Opus);
  - one still image: `.png`, `.jpg`, `.webp`, `.bmp`, `.tif` (the first frame of a video).
  For audio and image outputs the encoder lists are not used.
- **Inputs:** video files, audio-only files (convert to audio) and still images (convert to images).
  Other pairings are refused with the reason.
- **Size:** the file's own size, or a chosen size (letterboxed to keep the aspect).
- **Audio:** written only when the input has audio. No silent track is added to video-only files.
- **Batch:** choosing several inputs converts them one after another with the same settings. Sizes,
  rates and automatic bitrates follow each file. Results go to `<name>-converted.<ext>` in the chosen
  folder, numbered (`-converted-2`, …) instead of overwriting. Each file gets a status line.
- **Cancel:** stops the current file, removes its partial output and skips the rest.

## Not supported

- Image sequences, archives and GIF.
- Stream copy (remux without re-encoding). Every frame is decoded and encoded again.
- Parallel conversions.
- Two-pass encoding and HDR output (sequence export only).
