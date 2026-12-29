# Core editing audit

State of the code at version 0.6.0 (commit efbeb3b), 2026-12-28, found by following each workflow from the window through
its callback, the app state, the edit command, the renderer or audio engine, the project file and the export. The last
column says what has been done about it since; [DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md) describes the result.

## Implemented and verified by tests

Edit commands with undo (insert, overwrite, razor, trim, ripple, roll, slip, slide, speed, reverse, delete), keyframes,
transitions, colour, masks, titles, compositor (CPU and GPU give the same picture), mixer (faders, pan, EQ, compressor,
buses, sends, limiter), export, project files, autosave. Sources: `crates/timeline`, `crates/compositor`, `crates/audio`,
`crates/export`, `crates/project`.

## Implemented, but hard to reach

| Finding | Where | Now |
|---|---|---|
| Tracks can be renamed, reordered and deleted by command, but nothing on the timeline does it | `command.rs` `RenameTrack`, `MoveTrack`, `RemoveTrack`; `timeline.slint` `TrackHeader` | done: right-click a track's header |
| A clip's volume is only a number in the Inspector, among the picture's settings | `params.rs` `param_rows` | done: line on the clip, "Sound of the clip" in the Inspector |
| Track height is stored but cannot be changed | `model.rs` `Track::height` | done: drag the header's lower edge |
| Clip labels exist only for layers in VFX Studio | `SetLabel` | done: right-click menu, shown on the clip |

## Partial

| # | Finding | How to see it | Done when | Where | Now |
|---|---|---|---|---|---|
| P1 | Volume is silent until released: `param_preview` returns for `Prop::Volume`; faders and pan only report on release | Play, drag Volume in the Inspector or a fader in Audio | The sound follows the drag, one undo step at the end | `params.rs`, `mixer.slint` `Slider` | done |
| P2 | A mix change jumps at a block edge (a click), and an EQ change clears the filter's memory | Play a tone, change its volume or EQ | No step between two samples larger than the signal's own | `mixer.rs` `set_plan`, `render` | done, tested |
| P3 | Changes are heard after what is already buffered, 250 ms | As P1 | Well under 100 ms while dragging | `engine.rs` ring buffer | done: 60 ms while dragging |
| P4 | Inside a nested sequence, its tracks' EQ, compressors and buses are ignored, and the nest's own volume keyframes and transitions | Nest a clip on a track with EQ | The nest sounds like the sequence played alone | `plan.rs` `nested` | done, tested |
| P5 | Dragging several selected clips moves only the one under the pointer | Select two clips, drag one | All move, distances kept, one undo step | `app.rs` `clip_dragged`, `edit.rs` `move_clip` | done, tested |
| P6 | Moving always overwrites; there is no insert, no copy while dragging, and Escape does not cancel | Drag a clip onto another | Modifiers for insert and copy; Escape leaves all as it was | `app.rs` `clip_dragged` | done: Ctrl inserts, Alt copies, Shift keeps the time, Escape cancels |
| P7 | While dragging, only the clip's own box moves: no snapping shown, other tracks, trims of neighbours or linked sound | Drag a linked clip near another | What is shown while dragging is what the release does | `timeline.slint` `visual` | done: the timeline draws the result of the edit itself |
| P8 | A drag holds a row number of the visible clips, and the view cannot scroll during it | Drag to the window's edge | Stable ids; the view scrolls at the edges | `timeline.slint`, `app.rs` `visible` | done |
| P9 | Dropping from the bin shows a line, not the length or tracks | Drag media to the timeline | The clips show where they will land | `drag.rs` | done |
| P10 | A transition's length can only be typed | Look at a transition on the timeline | Its edge can be dragged | `params.rs` `dissolve_row` | done |
| P11 | The bin is one list: no search, multiple selection, renaming, removing or sorting | Import ten files | Each works, removal asks when clips use the file | `bin.rs`, `BinPanel` | done, with folders one level deep; other views open |
| P12 | Double-clicking media overwrites the timeline at the playhead | Double-click an item in the bin | It opens for viewing, the timeline is untouched | `main.slint` `BinPanel` | done |
| P13 | Encoders come from a fixed list | Compare with `ffmpeg -encoders` | Found by asking FFmpeg | `registry.rs` | done: found by asking FFmpeg, opened before they are offered; those that write bad files are left out by name |

## Missing

| # | Finding | Done when | Now |
|---|---|---|---|
| M1 | Files cannot be dragged into the window from the system: Slint 1.19 passes no such event on | Files and folders dropped on the bin, timeline, source monitor and converter arrive there | built for Windows and X11; not yet tried with a real drag. macOS: into the bin only. Wayland: not possible with winit 0.30 |
| M2 | Waveforms on the timeline | Drawn from decoded sound, right for trims, speed and reverse | done, except nested sequences |
| M3 | Pictures on video clips | Decoded in the background and kept | done |
| M4 | Volume and opacity lines and fade handles on clips | Dragging them edits the model and is heard or seen | done |
| M5 | Source monitor | Own playhead, in and out, playback; insert, overwrite and drag of the marked part | done |
| M6 | Linking, unlinking and grouping | Commands with undo, in the menu and on keys | done, tested |
| M7 | Clip gain, normalising, master fader | Separate stages, the same in preview and export | done, tested against an export |
| M8 | Moving, scaling and rotating in the program monitor | Handles that edit the clip's transform | done for flat layers; crop and anchor included; not for 3D, pinned and parented ones |
| M8b | Looking closer in the program monitor, whole screen, saving a frame | Zoom at the pointer, moving, full screen, a picture in the sequence's size | done; open: a checkerboard for transparency, before / after, an external display |
| M9 | Recording, device choice, scrubbing sound, pitch-keeping speed, filters, gate, de-esser, reverb, delay, noise reduction | Each heard in preview and export alike | partly: cuts, gate, de-esser, echo, reverb, output device, pitch-keeping speed (not on ramps) and recording done, recording not yet tried with a real microphone; scrubbing sound done, not yet judged by ear; noise reduction done for steady noise, likewise |
| M10 | Tests of whole workflows through the app's own state (all tests stop at the crates below it) | Workflows A–D run in `cargo test` | partly: sound from edit to exported file; not through the window |

## Known bugs from outside

`cargo audit` fails on RUSTSEC-2026-0724 in zbus 5 (Linux only). It is fixed in zbus 6.9, which Slint 1.19.1, the newest,
does not accept.
