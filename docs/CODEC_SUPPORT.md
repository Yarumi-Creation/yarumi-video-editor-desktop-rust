# Codec support

Yarumi decodes and encodes through the FFmpeg libraries it is linked against (FFmpeg 9.1 shared build
in development). What works on a machine depends on that FFmpeg build and the drivers present, so
Yarumi checks at run time and does not promise a fixed list.

## Decoding (import)

Any video or audio file the linked FFmpeg can open is importable; probing reads streams, size, frame
rate, duration and audio layout. Video is decoded frame-accurately (`crates/media/src/video.rs`), audio
is resampled to the sequence rate (`crates/media/src/audio.rs`). Source files are only ever read.

Numbered pictures (`crates/media/src/numbered.rs`) open as one video at the frame rate they were imported with; the
run ends at the first missing number. OpenEXR light is shown as sRGB with straight alpha. Yarumi works with 8 bits per
channel, so light brighter than white is cut off, and only the main picture of a file is read, not its other layers.

Hardware decoding is described in [GPU_SUPPORT.md](GPU_SUPPORT.md).

## Encoding (export and the File Converter)

The encoder registry (`crates/export/src/registry.rs`) lists these candidates. Each one is **opened
with a small test configuration** when the Export workspace starts; only encoders that open are offered,
and the others show why ("not compiled into the linked FFmpeg" or the open error).

| Video | Encoders tried |
|---|---|
| H.264 | libx264, h264_amf, h264_nvenc, h264_qsv, h264_mf, h264_vaapi, h264_videotoolbox |
| HEVC | libx265, hevc_amf, hevc_nvenc, hevc_qsv, hevc_videotoolbox |
| AV1 | libsvtav1, libaom-av1, av1_amf, av1_nvenc, av1_qsv |
| VP9 | libvpx-vp9 |
| Intermediate | prores_ks (ProRes), dnxhd (DNxHR), ffv1 (lossless), mjpeg |
| Other | mpeg4 (MPEG-4 Part 2) |

| Audio | AAC, Opus (libopus), MP3 (libmp3lame), FLAC, PCM 16-bit, PCM 24-bit |
|---|---|

Encoders ending in `_amf`, `_nvenc`, `_qsv`, `_vaapi` or `_videotoolbox` are marked as hardware.
`h264_mf` is **not**, because Windows Media Foundation may pick a software transform.

### Options

- **Containers:** chosen by the file extension (MP4, MOV, MKV, WebM and others FFmpeg can mux). The
  codec/container pairing is FFmpeg's; an impossible pair fails with FFmpeg's error.
- **Pixel format:** 8-bit 4:2:0 where the encoder accepts it (4:2:2 for DNxHR, full-range for MJPEG).
- **HDR:** 10-bit BT.2020 PQ or HLG, only with encoders that accept a 10-bit 4:2:0 format
  (`yuv420p10le` or `p010le`, e.g. libx265, hevc_amf); other encoders refuse HDR instead of writing a
  mislabelled file. Reference white is placed at BT.2408 levels; there is no tone mapping of HDR sources.
- **Two-pass:** libx264 only.
- **Soft subtitles:** mov_text in MP4/MOV, styled ASS in MKV, WebVTT in WebM; other containers are
  refused before anything is written.

### Not supported

- Smart rendering / stream copy: every exported frame is decoded, composited and re-encoded.
- GIF palettes: `.gif` output uses FFmpeg's GIF encoder with a fixed 256-colour palette and dithering
  (no per-file palette generation), and carries no audio.

Image sequences are written when the output name holds a frame-number pattern (`shot_%04d.png`, also
`.jpg`, `.tif`, `.bmp`, `.webp`): one file per frame, numbered from 1, no audio. A failed or cancelled
export removes the numbered files it wrote. Audio-only and single still-image output are chosen by the file
extension; see [CONVERTER_SUPPORT.md](CONVERTER_SUPPORT.md).
