# Manim integration

The **Manim Studio** workspace edits a [Manim Community](https://www.manim.community/) scene script,
renders it with your own Python, and imports the video into the project bin.

## Requirements

- Python with Manim Community installed: `python -m pip install manim` (plus Manim's own
  dependencies, such as a LaTeX install for `Tex` objects).
- Which Python runs Manim, in order: `YARUMI_PYTHON` if set; else the interpreter picked with
  **Interpreter…** (kept in settings); else the environment **Set up Manim** created, if any; else
  `python` (`python3` outside Windows).
- **Set up Manim** creates a virtual environment in Yarumi's data folder (`…/Yarumi/data/manim/env`) with
  the system Python, then runs `pip install --upgrade manim` in it. This downloads Manim and its
  dependencies from PyPI, and runs only when you click the button. Output streams to the panel, and
  Cancel stops it.
- Yarumi checks for Manim at start-up and after either button. Without it, the workspace explains the
  choices and rendering stays disabled.

## How it works

1. The script editor holds one script per machine. It is not stored in the project. **Start from a
   template** offers a title card, a lower third, a function graph, a counter, a bar chart and sound rings (none needs LaTeX);
   using one replaces the script, and **Restore my previous script** brings yours back once.
2. Scene classes are found by reading `class Name(...Scene):` lines; pick one to render.
3. Rendering runs `python -m manim render` as a separate process (no console window). Two choices:
   - **Draft:** Manim's `-ql` preset (854×480, 15 fps), fast for checking motion.
   - **Sequence:** the sequence's frame size and frame rate (`-r W,H --frame_rate FPS`).
   Output goes to Yarumi's local data folder (`…/Yarumi/data/manim`). Manim's log is shown live.
4. When the render finishes, the finished file (not Manim's partial-movie cache) is imported into the
   bin like any other media. The project keeps the scene name, script and quality with that asset.
5. **Edit in Manim** on such an asset (Media workspace) loads its script into the editor. **Render &
   update** then points the asset at the new render, so every clip that uses it changes. The new render
   must be at least as long as the old one, otherwise it is imported as a new asset. **Render as new**
   goes back to importing. Old renders are not deleted.

Yarumi never imports Python into its own process. Your script runs with your Python's permissions, so
only render scripts you trust.

## Settings, layers and data

A line at the left margin of a script such as

```python
TITLE = "Chapter One"  # param: Title
HOLD = 1.5             # param: Seconds shown
LOUD = True            # param: Loud
COLOR = "#8B5CF6"      # param: Line color
DATA = ""              # param file: Data (CSV or JSON)
SOUND = ""             # param sound: Sound
```

becomes a field in Manim Studio and, for a clip made from the scene, in the Inspector. Only plain texts, numbers and
`True`/`False` count; Yarumi changes the value in the script and never runs Python to read it. **Render again** in the
Inspector renders with the new values, and every clip of that render changes. If a render fails or is cancelled, the
clips keep the last one. Changed values are saved with the project once they are rendered.

- **Transparent background** renders a `.mov` with an alpha channel. **Render & add layer** puts the result into the open
  composition at the playhead.
- `param file` gives the script the path of a file you choose; the script reads it.
- `param sound` gives it the path of a JSON file with the sequence's measured sound, from the clip's start: `fps`, and
  `loudness`, `bass`, `mids`, `treble` and `beat` as lists with one number from 0 to 1 per frame. Use **Measure sound** on
  the clip with the music first.
- When the script, its settings, data files, sound and size are the same as for an earlier render, that one is used.
  Rendering again what a clip already shows always runs Manim, for scripts that read something else.
- Nothing renders by itself. A script that came with a project and has not run on this computer before asks first. The
  question is about the code: changing settings does not bring it back.

## Limits

- A setting has one value for the whole render: no keyframes or formulas, and no undo.
- The bar chart template expects numbers that are not negative.
- Renders are kept until you delete them from the folder shown in Manim Studio.

- Syntax colouring is a layer of coloured text drawn over the editor (Slint's text input cannot style
  spans). It assumes one character cell per character, so a tab or a wide glyph shifts the colours on
  that line.
- The working script is one per machine; a linked asset's script travels in the project.
- "Set up Manim" was run on Windows with Python 3.14: it installed Manim Community 0.22.1 from wheels
  (the environment is about 380 MB) and a draft render imported.
- The first Manim import on Windows can take about 40 seconds (Python start-up).
- Verified with Manim Community 0.22.1 in a separate virtual environment.

The code is in `crates/app/src/manim.rs` (scene discovery, arguments, output lookup; unit-tested) and
`crates/app/src/app/manim_studio.rs` (workspace).
