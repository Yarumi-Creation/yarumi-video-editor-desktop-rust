# VFX Studio plan

The full requirement is in [VFX_STUDIO_SPEC.md](VFX_STUDIO_SPEC.md). This page says what exists, how it is built
and what comes next. Nothing listed under "Next" exists yet.

## Design

- **A composition is a sequence** with `comp` set (background colour and fixed length) and usually one track per
  layer. Preview, export, undo, autosave, nesting, loop checks and the Inspector therefore work on compositions
  without a second implementation.
- **A layer is a clip.** `clip.layer` adds a parent, a track matte and a label colour. Other sequences ignore the
  VFX Studio but still draw these fields, so nesting a composition never changes how it looks.
- **Nodes will describe, not replace.** The node graph in phase 2 is to be compiled into the compositor's layer
  list, so the CPU reference and the GPU path stay the only two renderers.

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

## Next

| Phase | Content |
|---|---|
| 2 | Mattes and nested compositions on the GPU *(done)*; graph editor *(done)*; node graph compiled to layers |
| 3 | Expressions, shape and gradient generators, templates, custom WGSL effects |
| 4 | Point tracking, stabilization, animated roto masks, better keying |
| 5 | 3D layers, cameras, lights, particles |
| 6 | Rigging, deformation, time effects, audio-driven parameters, Manim as layers |
| 7 | Plugin nodes, interchange, optimization, documentation |
