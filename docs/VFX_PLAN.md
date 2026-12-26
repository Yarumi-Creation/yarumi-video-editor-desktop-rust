# VFX Studio plan

The full requirement is in [VFX_STUDIO_SPEC.md](VFX_STUDIO_SPEC.md). This page says what exists, how it is built
and what comes next. Nothing listed under "Next" exists yet.

## Design

- **A composition is a sequence** with `comp` set (background colour and fixed length) and usually one track per
  layer. Preview, export, undo, autosave, nesting, loop checks and the Inspector therefore work on compositions
  without a second implementation.
- **A layer is a clip.** `clip.layer` adds a parent, a track matte and a label colour. Other sequences ignore the
  VFX Studio but still draw these fields, so nesting a composition never changes how it looks.
- **Nodes describe, they don't replace.** A composition's node graph (`timeline/src/nodes.rs`) is compiled into the
  compositor's layer list (`node_layers` in `compositor/src/lib.rs`), so the CPU reference and the GPU path stay the only two renderers.

## Phase 1: compositions and layers — done

- Compositions: size, length, background, independent copies, nesting, "From clips" from a timeline selection.
- Layers: solids, text, rectangles, ellipses, nulls, adjustments and bin items; order, hide, solo, lock, rename,
  label colour, duplicate, delete, move, trim.
- Parenting (position, scale, rotation; loops refused; the layer stays in place when parented), anchor points,
  track mattes (alpha, luma and their inverses).
- Everything is undoable, saved in project format 3 and drawn by the same code in preview and export.

### Known limits

- Without a usable GPU, a matte or nested composition takes over 0.1 s per 1920×1080 frame, so playback drops
  frames or lowers its quality. Filter plugins on a nested composition also run on the CPU.
- A nested composition must have the frame rate of the sequence it is placed in.
- Export draws over black; there is no output with transparency.
- Parenting a layer that already has position, scale or rotation keyframes keeps their values, so it may jump. The
  status bar says so.
- The layer timeline always shows the whole composition; it has no zoom.
- Layers that share a track (only after "From clips") go by their clip's name, which cannot be changed there.

## Phase 2: GPU nesting, curves and nodes — done, with limits

- Mattes and nested compositions on the GPU; Bézier curves and a large keyframe graph.
- Node graph: each layer is a node drawing over its input, so an adjustment layer is an effect node, and a null
  applies its transform and effects to what it is given. Merge nodes blend two branches, matte nodes cut one out by
  another. Only nodes the output uses are evaluated.
- Limits: a node used twice is drawn twice (graphs that would exceed 512 node visits are refused); a new layer has
  to be connected by hand; no node groups, comments, copy and paste, multi-selection, search or thumbnails yet.

## Phase 3: procedural animation and graphics — in progress

- Formulas for every clip parameter except the speed ramp (`timeline/src/expr.rs`). `Sequence::param` applies them, so
  preview, export and the mixer agree; `Clip::param` is the plain value that the Inspector edits.
- Pattern layers (`compositor/src/pattern.wgsl` and its CPU reference `pattern.rs`): 12 kinds of gradients, shapes and
  noise. Their numbers are ordinary clip parameters.
- Shader effects (`compositor/src/shader.rs`, `assets/shaders`): a WGSL function `effect(uv, colour)`; name and parameters
  come from comments. An effect on a clip carries its code, so projects do not depend on the plugins folder. FFmpeg
  filter effects always run before shaders, because they need the decoded picture on the CPU.
- Templates (`timeline/src/control.rs`): a composition lists `controls`, a clip showing it holds `settings`. The
  compositor applies them to a copy of the composition when it plans a frame, so caches, export and undo need nothing
  new. The library is project files, written by the same code as "collect files".

## Next

| Phase | Content |
|---|---|
| 3 | Expressions *(done)*, patterns *(done)*, templates *(done)*, custom WGSL effects *(done)* |
| 4 | Point tracking, stabilization, animated roto masks, better keying |
| 5 | 3D layers, cameras, lights, particles |
| 6 | Rigging, deformation, time effects, audio-driven parameters, Manim as layers |
| 7 | Plugin nodes, interchange, optimization, documentation |
