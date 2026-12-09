# Accessibility and security reviews

Reviews of the 0.1.0 code base (2026-12-08). Fixed findings name their regression test or how they were
checked. Open findings are not fixed yet.

## Accessibility

### Fixed

- **Buttons, chips and toggles could not be reached from the keyboard.** The shared widgets
  (`crates/ui/ui/widgets.slint`) are drawn shapes with a pointer area, so Tab skipped them. Each now holds a
  focus scope: Tab and Shift+Tab move between them, Space or Enter activates, and a white outline shows the
  focused control. Disabled controls are skipped. A mouse click does not move focus, so the single-key
  timeline shortcuts keep working, and keys a button does not use go on to the shortcut handler.
  Checked in the running app: two Tabs outlined the Open button, and the `\` shortcut still fitted the
  timeline.
- **Timeline clips were invisible to screen readers.** Each clip is now a focusable button named
  "V1: name, 00:00:00:00 to 00:00:06:00" (plus ", selected" / ", disabled"); Space, Enter or the default
  action selects it, and the Inspector then gives its properties. Checked with Windows UI Automation.
- **Chips did not say whether they were selected.** They now report a checked state and a default action
  to screen readers.

### Already in place

- Buttons, toggles and icon buttons expose role, label (icon buttons use their tooltip), enabled state and
  a default action through Slint's accessibility support (UI Automation on Windows).
- The script editor and the text fields have accessible labels. Colour is never the only signal: offline
  media says "OFFLINE" and "Missing:", and errors are written out in the status bar.
- Three themes (AMOLED, Dark, Light), and the single-key shortcuts can be remapped.

### Open

- **Waveforms, scopes and the viewer are pictures.** They have labels but no description of their content.
- **Not tested with a screen reader** (Narrator, NVDA, VoiceOver). Names and actions were checked through
  Windows UI Automation, which is what Narrator and NVDA read, but no one has listened to it.
- **No UI scaling setting** beyond the operating system's display scale, which Slint honours.

## Security

Untrusted input: project files and timelines (OTIO, EDL) from other people, media files, subtitle files,
LUTs, filter plugin manifests, whisper.cpp model files and Manim scripts.

### Fixed

- **"Collect files" could copy arbitrary files into an archive.** A crafted project can list any path as
  "media" (a private key, a password store), and collecting would copy it into the folder the user then hands
  on. Collect now copies only files with media or `.cube` extensions. Anything else keeps its path and is
  reported as "not copied". Test: `archive::tests::collect_copies_media_without_clobbering_and_the_folder_can_move`.
- **Filter plugins could read a file.** `selectivecolor` was on the allowlist, and its `psfile` option can be
  given by position, with no `file` in the text. FFmpeg's quoting and escaping (`psf'i'le`) could also hide
  an option name from the check. `selectivecolor` is removed, and chains with quotes or backslashes are
  refused. Test: `filter::tests::chains_run_on_frames_and_unsafe_ones_are_refused`.

### Reviewed, by design

- **Manim scripts are Python programs and run with the user's rights.** Manim Studio runs only what is in
  its editor, and only when Render is clicked. A project's linked Manim clip loads its script into the
  editor, in view, on "Edit in Manim", and nothing runs until Render. "Set up Manim" installs from PyPI
  into Yarumi's own environment, only on that click.
- **Media, subtitles, OTIO, EDL and LUTs are only read.** Nothing in a project can make Yarumi write
  anywhere except where the user picks (save, export, collect) and its own data folder. Export refuses to
  overwrite a source file. Relative paths in a project are resolved against its folder, for reading only.
- **Decoding goes through FFmpeg**, so FFmpeg's own vulnerabilities apply to hostile media. Keep the
  FFmpeg build current. The package's BUILD-NOTE.txt names the FFmpeg build it carries.
- **whisper.cpp model files are parsed by whisper.cpp.** Use models from the whisper.cpp project.
- **Yarumi has no network code.** The only network use is pip, run by "Set up Manim" when it is
  clicked. Transcription runs on the computer, and nothing is uploaded.

### Open

- Filter chains still go through FFmpeg's option parser. The allowlist keeps the reachable filters small,
  but a parser bug in an allowed filter would still be reachable from a plugin.
- Project files are size-unbounded JSON. A huge file costs memory, not safety.
