# Changelog

## Unreleased

- Clips on the timeline show what is in them: pictures along video clips and the real sound wave on audio clips.
- Dragging shows the result before you let go: length, tracks, linked sound and where it snaps. Several clips move
  together, Ctrl inserts instead of overwriting, Alt copies, Shift keeps the time, Escape cancels, and the timeline
  scrolls at its edges.
- Files and folders can be dropped on the window from the system: onto the timeline, the bin, the source monitor or the
  File Converter (Windows and Linux with X11; on macOS into the bin; not on Wayland).
- Source monitor: double-click an item in the bin to watch it on its own, mark In and Out, and insert, overwrite or drag
  only that part, also only its picture or sound. F shows the source of the frame under the playhead. Double-clicking
  used to overwrite the timeline.
- Volume, pan, EQ and compressor changes are heard while you drag, without clicks. New master fader and mute.
- Volume and opacity lines on clips, to drag as a whole or by their keys (Ctrl+click adds one), and fade handles.
- Clip gain, mute, fades with three curves, normalising to a peak or to a loudness.
- Link and unlink (Shift+L), group (Shift+G), duplicate (Shift+D), replace (Shift+R), mute a clip (Shift+S), loop
  playback (Shift+K), label colours.
- Track headers: volume, height, rename, duplicate, reorder and delete.
- Move, scale and turn clips directly in the program monitor; clicking the picture selects its clip. Safe areas to show.
- Program monitor: the wheel zooms into the picture (up to 16 times), the middle button moves it, and handles can be
  held as finely as one sees them. The picture fills the screen with Shift+F, and Shift+P saves the frame as a PNG,
  JPEG, TIFF, WebP or BMP in the sequence's own size.
- File Converter: "Streams: copied as they are" changes only the kind of file, for example MKV to MP4 or the sound of a
  video to M4A, without encoding: quick and without loss.
- Noise reduction for audio tracks (Audio page, under the track effects): takes steady noise such as hum, hiss or a fan
  out of recordings. It learns the noise from the quiet moments by itself.
- Dragging the playhead, or stepping it frame by frame, lets you hear the sound there, also in the source monitor
  (Shift+J turns it on and off).
- Sequence settings: the resolution and now also the frame rate of a sequence can be changed at any time; clips,
  keyframes, fades and markers stay where they are in time. Right-click items in the bin for a new sequence with their
  resolution and frame rate.
- Clips copied into a sequence of another frame rate keep their length and place in the media (they used to change).
- Crop: drag the middle of an edge in the program monitor, or set it in the Inspector. It can have keyframes and
  formulas. The ring is the anchor the picture turns and scales around; dragging it leaves the picture in place.
- Bin: find, sort, select several with Ctrl+click and drag them together, and a right-click menu to rename, show the
  file's folder or remove. Items that clips use are not removed.
- "Find missing…" in Media looks for all missing files in a folder by name.
- Export at a constant quality instead of a bitrate, with x264, x265, SVT-AV1, libaom and VP9.
- Audio tracks have low and high cut, a gate, a de-esser, echo and reverb, and the output device can be chosen.
- "Keep pitch" for clips at another speed (not for speed ramps).
- Record a voice onto the timeline: "Record" in the mixer or in an audio track's menu. The input can be chosen, and
  recordings are saved in Music/Yarumi.
- Effects on a clip can be switched off, moved up and down and duplicated. The effect lists have a search.
- Folders in the bin: select items, right-click, "New folder with the selected", or drag them onto a folder.
- Export and File Converter offer every other encoder of the FFmpeg in use that opens and fits an MP4, MOV, MKV or WebM
  file, among them CineForm, HAP, H.266, PNG, Vorbis and ALAC, and show which files each one fits. A combination that
  cannot work is refused before the export starts.
- Export: faster or slower encoding, distance of key frames, and the bitrate of the sound.
- Converting several files now keeps the chosen loudness for each; it was ignored.
- Nested sequences sound as they do on their own, with their tracks' EQ, compressors, buses and transitions.

## 0.6.0 — 2026-12-27

- Right-click menu on the timeline: cut, copy, split, delete, reverse, green screen and more on a clip; paste, title,
  marker and tracks on empty space.
- The green screen key is easier to find: its settings are in the Inspector, and Effects has a button for it. It was only
  in the Color workspace before.
- "New project" asks for the resolution (720p to 4K, vertical, square or your own) and the frame rate (23.976 to 60).
- Hold the middle mouse button on the timeline and drag to move through it, with any tool, also over clips and the ruler.

## 0.5.0 — 2026-12-27

- "From the web…" in Media downloads videos with yt-dlp, which comes with Yarumi: paste a link, choose a quality up to
  2160p, the best there is, or the sound only, and the file lands in the bin. Playlists with a choice of videos, a part of a
  video by its times, and subtitles as SRT beside the video.
- "Update yt-dlp" fetches its latest version from its GitHub page and checks it before using it, so a site's change
  does not need a new Yarumi.
- The packages now contain yt-dlp, Deno, ffmpeg and ffprobe, and are larger for it.

## 0.4.0 — 2026-12-26

- Fixed: colours of imported videos. Yarumi ignored whether a file uses the full range of values and which colour matrix
  it has, so full-range videos had too much contrast and HD videos slightly shifted colours. Projects may look a little
  different, and right, in this version.
- Fixed: exported H.264 used the full range of values and no file said which matrix it has, which some players show
  wrongly. Videos are now BT.709 with the usual range, and labelled. TIFF pictures are lossless RGB.
- VFX Studio workspace, first part: compositions with their own size, length and background, made new or from
  selected clips, and usable as clips in any sequence with the same frame rate.
- Layers: solids, text, shapes, null objects, adjustments and bin items, with order, solo, lock, labels, trimming
  and moving.
- Parenting between layers, anchor points for every clip, and alpha or luma track mattes.
- Keyframe curves: Bézier easing with two handles to drag, ready-made curves (ease in, ease out, overshoot and
  more) for the segment at the playhead, and a large graph in the VFX Studio that also moves the playhead.
- Node graphs for compositions: every layer is a node, joined by merge and matte nodes in a node editor with zoom,
  automatic layout and a view of any node's picture. Null objects pass their transform and effects on to whatever
  is connected to them. Preview and export draw the graph with the same code as layers.
- Formulas for clip parameters (the "=" beside each one): wiggle, swing, loops, springs, bounces, smoothing, and
  references to other parameters and layers, with a reference and ready-made formulas in the VFX Studio. They cannot
  reach files, programs or the network.
- Pattern layers, drawn on the GPU: gradients, stripes, rings, waves, checks, grids, dots, noise, turbulence and
  cells, in two colours. Size, angle, shift and softness take keyframes and formulas; noise repeats exactly for a
  given seed. They also work as mattes.
- Fixed: with an NVIDIA card on Windows, a nested sequence or an effect could come out black in single frames while
  the preview and an export used the GPU at the same time. Yarumi now draws with Direct3D 12 there, not Vulkan.
- Motion graphics templates: a lower third, a title card and a captioned picture, placed from Motion Graphics. Each clip
  has its own text, colours, fonts, sizes, pictures and switches in the Inspector, and can be made longer or shorter
  while its beginning and end keep their speed. Any composition can become a template: choose under "Controls" in the
  VFX Studio what clips may change, and save it with its media in your template folder.
- Shader effects: glow, light rays, turbulent displacement, ripple, swirl, lens distortion, kaleidoscope, halftone,
  posterize, CRT screen, digital glitch, plasma, directional blur, zoom and spin blur, lens blur, wave, VHS tape and
  old film. They work on footage, solids and adjustment layers. The VFX Studio
  has an editor for their code (WGSL) with colours, mistakes by line and a live picture, and saves your own effects.
  Shader effects need a GPU; without one they are left out and reported.
- Three more shader effects: lens flare, heat distortion and pixel sorting.
- Effect settings take keyframes: ◇ beside each setting in Effects adds one at the playhead, ◀ and ▶ go between them.
  The effects of the selected clip now stand at the top of that panel.
- Fixed: "Paste attributes" moved the puppet poses of the clip that was pasted onto.
- Motion tracking in the VFX Studio: one, two or four points, or a flat region in perspective, followed through a video
  layer forwards, backwards or both, with the match shown for every frame. It stops and says so where something is
  lost; you move it by hand there and track on. A track can move a layer or a new null object, move a mask, pin a
  picture's corners to a screen or sign, hold the shot steady (enlarged just enough to hide the borders), or be saved
  as a table.
- A clip can have up to 8 masks, each with its own shape and keyframes, that add to, subtract from or intersect with
  the ones before (Color workspace).
- 3D layers in the VFX Studio: any picture layer can stand in space, with depth and turns, be seen through a camera (its
  view angle, distance and turns take keyframes) and be lit by ambient, point, sun and spot lights. A 3D panel shows the
  scene from the front, above and the side to move things in; dragging in the viewer turns the camera.
- Particles: 12 presets (rain, snow, dust, sparks, embers, smoke-like, confetti, stars and more) to change freely. They
  come from a point, a line, a box, a sphere or another layer's picture such as a title, look like shapes or like
  another layer, and fly through gravity, wind, drag and turbulence, flat or in depth past the camera. Every number takes
  keyframes and formulas, and the same seed always gives the same picture. Up to 20,000 at once.
- Motion that follows sound: Measure sound on an audio clip finds its loudness, frequencies and hits. Formulas can then
  use `loudness`, `bass`, `mids`, `treble`, `beat` and `band(1)` to `band(16)`, for any parameter, also while the track is
  muted. A new Spectrum pattern draws the bands as bars.
- Rigging in compositions: a layer can look at another one, reach for it (its two parents bend like an arm, to either
  side) or move along the outline of a shape. The strength takes keyframes, so animation by hand and by reaching blend.
  A layer can also keep its own turn or size while its parent moves it.
- Puppet pins in compositions: click pins onto a layer's picture and drag them, and it bends like rubber, with keyframes.
  A pin can turn what is around it, and hang on another layer such as a null in an arm, like flesh on a bone.
- Motion blur for layers of a composition, from their real movement, with shutter angle, offset and samples.
- Time effects: Echo leaves fading copies behind, Mean averages the frames around, Denoise does so only where they are
  alike, and Displace shows earlier moments where another layer is dark.
- Optical flow for slow and ramped clips: new frames in between that follow what moves, instead of fading. Across a cut it
  shows one shot or the other.
- Numbered pictures (`shot_0001.exr`, …) import as one video: "Image sequence…" in the Media workspace. OpenEXR, DPX and
  TGA pictures can be chosen too.
- Fourteen more blend modes, among them overlay, soft and hard light, dodge, burn, difference, hue and luminosity, for
  clips and merge nodes. Both are now chosen from a list.
- Motion data as a table: "Export timeline…" writes the movement of layers, cameras and tracked points as CSV.
- Plugins may name the plugin version they need, and the guide for writing them now covers shader effects.
- Pictures used by several nodes or clips of a frame are drawn once with a GPU.
- Fixed: after choosing an export preset, the file dialog still suggested .mp4.
- Fixed: exported videos were one frame shorter than the timeline to players and editors, as the last frame had no
  length.
- Fixed: 23.976 and 29.97 fps files could lose their last frame on the timeline.
- "+ Effect" in the node editor adds an effect node after the selected one.
- Transparent export: ProRes 4444, FFV1, VP9 (WebM) and PNG, TIFF or WebP pictures keep the places no clip covers
  transparent.
- Exporting a timeline to OpenTimelineIO or EDL now says what the format cannot hold.
- Manim scenes as composition layers: transparent renders, settings that a scene offers (text, numbers, colours, switches,
  data files) shown as fields in the Inspector and in Manim Studio, scenes that move with the measured sound, and
  templates for a bar chart from CSV or JSON and for sound. Unchanged scenes use their last render again.
- A Manim script that came with a project asks before it runs on this computer for the first time.
- Media in nested sequences uses proxies too when they are on.
- Solids have their colour in the Inspector.
- Fixed: template settings for a mask's place, size or feather had no effect.
- Keys can also take out the dark or the bright parts, grow, shrink and soften the edge, and show the matte.
- Fixed: jumping to one of the last frames before a keyframe could show the keyframe instead, in videos with open GOPs
  such as Yarumi's own H.264 exports.
- Fixed: a freeform mask's shape keyframes did not move along when a clip was reversed or its speed changed.
- Nested sequences and track mattes are drawn on the GPU, about 7 to 8 times faster than before at 1080p.
- Projects are saved in format 3. Earlier projects open as before; earlier versions of Yarumi cannot open new ones.
- Yarumi's own code is now under the MIT licence. The packages as a whole are under GPL-3.0 because of FFmpeg.

## 0.3.0 — 2026-12-24

- Update notice on the Home page: Yarumi asks GitHub for the latest version at most once a day. Settings turns it off.
- "Update now" for the Windows setup and the one-line installs: downloads and checks the new version while you
  work, then "Restart to update" closes Yarumi, installs it and opens it again. Other packages get a button to the
  download page.
- The terminal installer copies the new version first and swaps it in at the end, so a failed update leaves the
  earlier version working.

## 0.2.0 — 2026-12-23

Editing
- Blend modes per clip: Normal, Multiply, Screen and Add, in the Inspector.
- Adjustment layers: a clip whose colour, LUT, wheels, curves, blur and sharpen change every track below it,
  limited by its mask and opacity.
- Drag and drop: bin items onto a track, transitions and plugins (the bin's new Effects tab) onto a clip.
- Paste attributes (Ctrl+Alt+V): give selected clips the copied clip's look and sound in one undo step.
- Export loudness: −14, −16 or −23 LUFS (EBU R128) with one gain for the whole export. Peaks stay under
  −1 dBTP, and the result says when that kept it from the target.

Preview and speed
- Preview quality on the program monitor: Full, 1/2, 1/4 or Auto. It was fixed at 960 px wide.
- LUT textures stay on the GPU between frames (about 2 ms per frame with a 65³ LUT).
- A playback benchmark that includes decoding (docs/BENCHMARKS.md).

Ease of use
- The Home page lists the last eight projects, and first steps while there are none.
- Multicam sync, relinking and timeline import no longer freeze the window.
- Collect files shows its progress and can be cancelled; that removes only what it had copied.

Fixes
- "Open with Yarumi" and files on the command line are opened. The Linux menu entry offered this, but the
  files were ignored.
- One-line install from a terminal: `irm … | iex` on Windows, `curl … | sh` on Linux (see the README).
- Linux: the window opens on X11 systems without `libxkbcommon-x11`; the packages now bring it. Before, Yarumi
  stopped at startup there.
- Linux: Yarumi no longer stops at startup when `libva` is not installed; it decodes in software then.
- Windows with NVIDIA: Yarumi could hang when answering the "Recover unsaved work?" question at startup.
- Linux and macOS: "Open plugins folder" opens the folder (it tried to start Windows Explorer).

Projects are saved as format 2, which 0.1.x cannot open; projects from 0.1.x open as before.

## 0.1.1 — 2026-12-10

- New application icon (window, Windows programs, Linux menus and packages).

## 0.1.0 — 2026-12-09

- Timeline import: Ctrl+I opens OpenTimelineIO (`.otio`) and CMX 3600 EDL (`.edl`) files as new sequences.
- Animated GIF and numbered image-sequence output (`name_%04d.png`) from Export.
- GPU effects: blur, sharpen, 3D LUTs, chroma key, colour wheels and curves run as WGSL compute passes in
  the GPU compositor (6–15 ms per 1080p frame on an RX 6650 XT; see docs/BENCHMARKS.md).
- Curved freeform masks and animated mask shapes (corner keyframes).
- Multicam: sync 2–9 cameras by their sound and cut angles with keys 1–9, or click an angle in the
  program monitor's "Angles" grid.
- Local transcription with whisper.cpp: Subtitles "Transcribe selected clip…" (pick a ggml model once;
  nothing is uploaded). Long subtitle and title lines now wrap.
- Manim Studio: choose the Python interpreter or let "Set up Manim" create an environment; renders are
  linked to their scene, and "Edit in Manim" re-renders a bin asset in place. The script editor colours
  Python syntax.
- Collect files: copy a project with its media and LUTs into one folder. Paths inside a project's folder
  are now saved relative to it, so the folder can be moved.
- Keyboard: Tab reaches buttons, chips and toggles (Space or Enter activates). Timeline clips are
  focusable and named for screen readers.
- Fixes: image-sequence export no longer leaves an empty `name_%04d.png` file; multicam no longer counts
  empty tracks as angles; collected projects store `/` paths.
- Security: filter plugins can no longer reach `selectivecolor`'s file option or hide names with quotes;
  Collect files copies media and LUT files only. See docs/REVIEWS.md.
- Windows setup program written in Rust (`crates/installer`): per-user install with progress, Start menu
  and Settings → Apps entries, an uninstaller, and silent modes. GitHub Actions builds it and tests a real
  install / uninstall on every packaging run (`.github/workflows/package.yml`); CI uses FFmpeg 9.1.
- Linux packages: portable tar.gz, AppImage, .deb, .rpm, Arch package and Flatpak, each installed and
  started in CI. A terminal installer, `yarumi-install`, for Windows and Linux (per-user, no root).
- App icon: the violet Y logo, embedded in the Windows programs and used for the window and menus.
- macOS packaging script (`scripts/package-macos.sh`), not yet run on macOS.

- FFmpeg media backend: probe, frame-accurate video decode, resampled audio decode; import with
  thumbnails and offline detection; linked video + audio placement.
- Program monitor shows decoded frames through a background preview renderer (frame dropping, stats).
- CPAL audio playback with lock-free mixing and the audio device as master clock at 1×.
- Export workspace: encoder registry probed on the real machine (GPU encoders only when they open),
  H.264/HEVC/AV1/VP9/ProRes/DNxHR/FFV1 and AAC/Opus/MP3/FLAC/PCM, progress, cancel (partial file removed).
- Autosave every 60 s with crash recovery on the next start.
- WGPU/WGSL compositor matched against the CPU reference renderer; preview and export report which one ran.
- Clip position, scale, rotation, opacity and volume, editable in the Inspector (type or drag-scrub),
  with keyframes that follow the source media through trims and razor cuts.
- Brightness / contrast / saturation per clip (keyframable), on the GPU and CPU paths.
- Audio workspace: track faders, balance, mute/solo, 3-band track EQ, per-track and master peak meters.
- 3D LUTs (.cube) per clip from the Color workspace, applied before the grade.
- Curves (master and per channel) in the Color workspace.
- Lift / gamma / gain colour wheels in the Color workspace.
- Chroma key per clip in the Color workspace (green / blue presets or any colour; tolerance, softness, spill suppression).
- Sharpen (unsharp mask) clip parameter, keyframable, for media and titles.
- Gaussian blur clip parameter (keyframable) for media and titles.
- Color workspace scopes refresh when the workspace is opened.
- Motion Graphics workspace: title font (installed families, searchable), bold, size, colour, alignment, keyframable transform, add title at playhead; `
` in title text fields makes a line break.
- Manim Studio: scene script editor, Manim detection through `YARUMI_PYTHON` / `python`, render as a separate process with live output and cancel, automatic import of each render as a new file.
- Batch conversion in the File Converter: several inputs converted in turn into one folder, with per-file status and cancel.
- WebVTT subtitle import and export next to SRT; exported MP4 / MOV / MKV / WebM files can carry the title clips as a soft subtitle track.
- Track compressor (threshold, ratio, attack, release, makeup) and a master limiter (−1 dBFS) in the Audio workspace, in playback and export.
- Remappable single-key shortcuts in Settings.
- Animation presets in Motion Graphics: fade, slide, rise, pop and slow zoom on any video clip, from or to its own values, one undo step each.
- Styled soft subtitles: MKV exports carry title clips as an ASS track with each title's font, size, colour and alignment.
- Diagonal, Box and Barn Door wipe transitions.
- Freeform (polygon) masks: add, move and remove corners with the Mask tool; feathered and keyframable through the mask box.
- Docs: codec support, GPU support, Manim integration and File Converter references.
- Timeline export to OpenTimelineIO (.otio) and CMX 3600 EDL (.edl) from the Export workspace.
- Audio-only (.mp3, .m4a, .flac, .wav, .opus) and still-image (.png, .jpg, .webp, .bmp, .tif) output; the File Converter now takes audio files and still images.
- Manim Studio starter templates: title card, lower third, function graph, counter.
- Keyframe graph in the Inspector: drag keys in time and value, switch easing between linear, ease and hold.
- Iris and Clock Wipe transitions (CPU and GPU).
- Range tool (G) sets In/Out by dragging; Lift (;) and Extract (') remove that range.
- Export queue: add several sequence exports and render them in order. Export presets (Web, Master, Archive, WebM).
- Text tool (T) adds a title where you click; Pen tool (P) toggles opacity / volume keyframes on clips.
- Per-user installer and uninstaller scripts in the Windows package; optional code signing in the packaging script (needs your certificate).
- Filter plugins: JSON manifests that wrap allowlisted FFmpeg filters as clip effects with parameters; four built in, more from the plugins folder.
- Resizable editing panels (drag the edges) with the sizes remembered, and named saved layouts in Settings.
- HDR export: 10-bit BT.2020 PQ (HDR10) or HLG from 10-bit-capable encoders, including GPU HEVC through P010; the SDR edit is placed at the BT.2408 reference white.
- Frame blending per clip (Inspector Blend frames): slow and ramped motion mixes the two nearest media frames.
- Speed ramps: a keyframable Speed ramp % in the Inspector speeds up or slows down the media inside a clip; picture and sound follow, linked partners share it.
- Rolling and slide edits now move linked audio/video partners together.
- Reverse playback per clip (Inspector Direction); video and audio play the same source range backwards.
- Clip speed 10–1000 % (Inspector, Rate stretch tool R); audio is resampled, so pitch follows the speed.
- Duplicate and delete sequences (delete asks for a second click; refused for the last or a nested sequence).
- Sequence nesting: put a sequence in the bin and place it in another (cycles refused), or "Nest" the selected clips into a new sequence; nested content is composited on the CPU (no GPU, no proxies), must share the outer sequence's frame rate, and its audio takes the outer track's EQ/compressor/bus in place of its own; outer-clip transitions and keyframes apply to video only.
- `scripts/package-windows.ps1`: portable Windows test build with the FFmpeg DLLs (not a release; licences unsettled).
- Several sequences per project, each with its own undo history.
- Audio submix buses: route tracks to a bus with its own fader, mute, compressor and meter.
- Switching sequences keeps each one's playhead, zoom and scroll.
- Sequence frame size can be changed (field next to the sequence name; undoable).
- Pen tool: drag a keyframe mark to move it, click it to remove it.
- Mask tool (Shift+M): draw, move and resize a clip's mask directly on the program monitor.
- Two-pass x264 export (Export workspace toggle).
- Saved title looks in Motion Graphics (save by name, apply, delete; kept in the user's settings).
- Shape layers: Add rectangle / Add ellipse in Motion Graphics (a violet matte with a mask).
- Aux sends: each audio track can send a post-fader copy to a bus at its own level (Audio workspace, SEND column).
- ASS / SSA subtitle import (each cue keeps its style's font, size, colour, bold and alignment), and .ass export that keeps each title's font, size, colour and alignment.
- Rectangle and ellipse clip masks (feather, invert) in the Color workspace; they follow the clip's transform. Centre, size and feather are keyframable in the Inspector.
- Wipe transitions (right, left, down, up) with a soft edge, on the GPU and CPU paths.
- Vectorscope in the Color workspace.
- Timeline box selection (Shift adds) and Ctrl+C / Ctrl+X / Ctrl+V for clips, keeping links between pasted clips.
- Hardware video decoding (D3D11VA / DXVA2, VideoToolbox, VAAPI / CUDA) with automatic software fallback, byte-identical to software decoding; the program monitor shows which decoder produced each frame. `YARUMI_HWDEC=0` turns it off.
- Preview proxies: make, cancel and delete 540p proxies per asset in the Media workspace; the preview reads them when "Use proxies in preview" is on, export never does.
- Export uses a 2-second key frame interval by default.
- Media workspace: every asset with stream details and usage, offline detection ("Check files") and validated relinking.
- Subtitles workspace: cue list of the title clips (jump to a cue, edit its text) with SRT import and export.
- Effects workspace: transition browser with Dip to Black and Dip to White (no handles needed; audio dips through silence) next to the built-in clip effects.
- Color workspace: program monitor with luma waveform and RGB histogram from the preview frame, next to the grade parameters.
- Keyframe markers on timeline clips; SRT export of title clips.
- Titles: a Title generator in the bin; text edited per clip in the Inspector, rendered on GPU and CPU.
- SRT import: Ctrl+I on a .srt places each cue as a title clip in the lower third of the top video track.
- File Converter workspace: convert one video file with any usable encoder (same path as export).
- Cross dissolve (Ctrl+D) with a constant-power audio crossfade, limited to the media available past the cut.

- Initial workspace: core time model, timeline engine with undo/redo, project format v1, WGPU adapter
  discovery, Slint editor shell with timeline, bin (colour mattes), program monitor, inspector, themes.
