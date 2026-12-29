# File Converter

The **File Converter** workspace turns files into other kinds without building a sequence, either by encoding them
again or by copying their streams as they are.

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

## Copying without encoding

With **Streams: copied as they are**, picture, sound and subtitles move into the new file untouched
(`crates/export/src/copy.rs`): quick and without loss, for example MKV to MP4, or the sound of a video to `.m4a`.

- The new kind of file must be able to hold the codecs; otherwise it is refused and names the one that does not fit.
- All video and sound tracks are kept, with language, title and chapters. An audio extension takes the main sound
  track alone.
- Subtitles the new file cannot hold, cover pictures, attachments and data tracks are left out; the result says which.
- Size, quality, loudness and the encoder lists do not apply.

## Not supported

- Image sequences, archives and GIF.
- Parallel conversions.
- Two-pass encoding and HDR output (sequence export only).
