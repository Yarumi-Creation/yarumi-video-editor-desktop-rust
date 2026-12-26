# VFX Studio plan

The full requirement is in [VFX_STUDIO_SPEC.md](VFX_STUDIO_SPEC.md). This page says what exists, how it is built
and what does not: see [Not built](#not-built).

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
- Parenting a layer that already has position, scale or rotation keyframes keeps their values, so it may jump. The
  status bar says so.
- The layer timeline always shows the whole composition; it has no zoom.
- Layers that share a track (only after "From clips") go by their clip's name, which cannot be changed there.

## Phase 2: GPU nesting, curves and nodes — done, with limits

- Mattes and nested compositions on the GPU; Bézier curves and a large keyframe graph.
- Node graph: each layer is a node drawing over its input, so an adjustment layer is an effect node, and a null
  applies its transform and effects to what it is given. Merge nodes blend two branches, matte nodes cut one out by
  another. Only nodes the output uses are evaluated.
- Limits: a node used twice is planned twice, and without a GPU also drawn twice (graphs that would exceed 512 node
  visits are refused); a new layer has
  to be connected by hand; no node groups, comments, copy and paste, multi-selection, search or thumbnails yet.

## Phase 3: procedural animation and graphics — done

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

## Phase 4: tracking, stabilization, masks and keys — in progress

- `crates/track` looks at pictures and nothing else; it has no dependencies. Points: the pattern's best match (normalized
  cross-correlation, from small to full size), then Lucas–Kanade to a fraction of a pixel. Regions: many corners
  followed there and back, one motion fitted to those that agree (RANSAC), measured against the first picture so
  errors do not add up. Every result has a score; a poor one ends the track instead of guessing.
- `timeline/src/tracker.rs` turns tracks into ordinary keyframes: following, masks, corner pins, steadying. They can be
  edited afterwards, and changing the track later does not change them until it is applied again.
- `app/src/app/track.rs` runs the search on a worker thread and writes the result as one undo step.
- OpenCV was considered and left out: it would add a large native library to every package for these few methods.
- Limits: this is 2D tracking of video files. It does not solve the camera's place in space, and nested compositions,
  titles and stills cannot be tracked. A changed speed ramp does not move a track. A pinned layer ignores its parent, and
  the mask tool cannot be used on it in the viewer. Pinned pictures drawn much smaller than they are may shimmer.
- Several masks per clip (`MaskStack` in `timeline/src/model.rs`): the one being edited sits where the single mask always
  was, so the mask tool, keyframes, formulas and tracking work on it unchanged. Formulas elsewhere and template settings
  read the first mask, whichever is being edited.
- Still to do: open-ended Bézier masks, variable feather, difference
  keys, light wrap, true camera solving, optional AI selection.

## Phase 6: rigging, deformation, time, sound, Manim — done, with limits

- Sound (`audio/src/analyse.rs`, `timeline/src/sound.rs`): an audio clip is measured once, in the background and with a
  Stop button: loudness, 16 frequency bands (Fourier transform, 40 Hz to 14 kHz) and sudden rises. The numbers are kept
  in the project by time in the media, so trims, speed and reversing stay in step, and preview and export read the same
  ones. Smoothing and sensitivity are formulas (`average(0.2, bass) * 50`).
- Limits of sound: `beat` marks hits, it does not work out a tempo. The file is measured as it is, before volume, EQ and
  compressor. Only media files, not nested sequences, and their first 30 minutes. Text letters cannot read
  it yet, and there is no waveform graphic.

- Rigging (`timeline/src/rig.rs`): ties are worked out inside `Sequence::placement`, so masks, tracking, particles, matte
  layers, preview and export all see them. Reach is the exact two-bone solution, not an iteration. Ties that would make a
  layer follow itself are refused, and a damaged file cannot hang the editor.
- Limits of rigging: flat layers only, and arms of two bones. An outline is right for shapes and for pictures with the
  frame's proportions. Copying another layer's position, rotation or scale, and keeping a distance, are done with formulas
  (`layer("Ball").x`), whose values are those before the parents.

- Puppet pins (`timeline/src/puppet.rs`, `compositor/src/puppet.rs`, `puppet.wgsl`): every place of the picture moves as
  rigidly as the pins allow (moving least squares, Schaefer and others 2006), computed directly at any frame, so nothing
  is simulated or baked. The layer is drawn with its effects and masks in its own frame, and a mesh of 4 to 64 cells
  across bends that picture. Pins hang on layers through the same `placement` as rigging.
- Limits of puppet pins: the mesh covers the whole frame of the layer, not its outline, so two legs close together pull
  on each other. No stiffness or order of overlapping parts. Keys hold all pins at once and move in straight lines. A
  layer in space or with pinned corners is cut off at its frame; others may reach three times as far. At most 32 pins.

- Motion blur and time effects (`timeline/src/time_fx.rs`, `compositor/src/moments.rs`, `moments.wgsl`): a layer is planned
  at several frames and the pictures are put together in one pass each, into the same textures, so more of them need more
  time but not more memory. A picture that only moves is made once. At most 17 frames per effect and 128 pictures per
  layer. The decoder keeps up to 384 MB of frames once something looks back. Playing uses at most 6 samples of motion
  blur unless the preview quality is Full; export uses all.
- Optical flow (`track/src/dense.rs`): TV-L1 at up to 384 pixels wide, with a block search for small things the smallest
  sizes lose, both ways, on the CPU. Each pixel weighs both motions and standing still by how well their two ends agree.
  About a quarter of a second per pair of 1080p frames, so while playing the frames are blended unless the preview
  quality is Full.
- Limits of optical flow: thin rims beside what moves can smear, since what was hidden is not known; repeating patterns,
  glass, flicker and motion of more than about a tenth of the width per frame can be followed wrongly.
- Limits of time effects: between two frames, movement is taken as even, so at most a curve within one frame is cut
  short; a turn of more than half a circle per frame goes the short way. Particles are not blurred, they have streaks.
  Movement inside a video is not blurred. Denoise compares places and does not follow what moves. The numbers have no
  keyframes yet.

- Manim scenes as layers (`app/src/manim.rs`, `app/src/app/manim_studio.rs`): the settings are literals in the script
  itself, read and rewritten without running Python, so the project format only gained `transparent`. A render is named by
  a hash of script, settings, data, sound and size and found again by it. Manim's colours are multiplied by their alpha;
  the decoder undoes that after scaling for files that carry Manim's name.
- Limits of Manim layers: a setting has one value per render, so it takes no keyframes or formulas. A changed scene must
  not get shorter. One scene renders at a time. Renders are never deleted. Settings are outside undo.

## Phase 5: 3D layers, cameras, lights, particles — done, with limits

- `timeline/src/space.rs` places clips in space (a 3×4 matrix per clip, parents included). `compositor/src/space.rs` turns
  that into what the compositor already has: a corner pin per layer, plus its depth and light. So preview, export, CPU and
  GPU draw layers in space with the code they use for pinned ones.
- A camera's position is the point it looks at. Its turns go around that point, and its distance is a percentage of the
  one from which depth 0 fills the frame exactly. Without a camera, 3D layers are seen from there.
- Neighbouring 3D layers are drawn from far to near; a flat layer between them separates them. Lights reach 3D layers only.
- Limits: layers are sorted by their middles and do not cut through each other. A layer that reaches behind the camera is
  not clipped at a near plane. No depth of field, shadows, reflections, materials, extruded shapes or imported models.
  At most 8 lights. Titles are drawn at frame size, so they soften when the camera goes close.
- Particles (`timeline/src/particles.rs`, `compositor/src/particles.rs`, `particles.wgsl`): a particle's place follows from
  its number, birth and age by a formula, not from the frame before. So there is nothing to cache or replay: any frame
  draws at once, and preview and export are the same. Gravity, wind and drag are exact; turbulence is moving noise added
  to the way. Motion is computed on the CPU and drawn on the GPU, with a CPU version as reference.
- Limits of particles: at most 20,000 at once, beyond which the oldest are left out. They do not collide with anything or
  feel each other, and "Smoke-like" is soft pictures, not a fluid simulation. Streaks but no lasting trails. An emitting
  layer is used as it looks halfway through its length. Lights do not reach them, and as a whole they are in front of or
  behind another 3D layer, not around it.

## Phase 7: plugins, interchange, optimization — done, with limits

- Transparent export (`export/src/alpha.rs`, `Compositor::render_clear`): the frame is drawn on a transparent canvas and
  written as straight colour. For lossy codecs, pixels nobody sees take the mean colour of their block, so edges do not
  darken. Colours are 8 bits per channel, also in ProRes 4444.
- Effect nodes: "+ Effect" adds an adjustment layer and puts its node into the chain (`NodeGraph::insert`). It takes
  shader effects, colour, blur and masks, but no FFmpeg filters. Adding one is two undo steps.
- 21 shader effects ship; new ones are directional, zoom/spin and lens blur, wave, VHS tape, old film, lens flare, heat
  distortion and pixel sorting. Pixel sorting takes 48 ms at 1080p, so it plays below full quality, and sorts at most
  256 pixels at once. The lens flare does not hide behind objects.
- Numbered pictures as clips, OpenEXR included, through import, relinking, collecting, proxies and OpenTimelineIO
  (`media/src/numbered.rs`).
- A frame's finished layer pictures are kept until it is done, so a node used 8 times costs 16 ms instead of 120. A mixed
  composition takes 29 ms at 1080p ([BENCHMARKS.md](BENCHMARKS.md)).
- Motion data (`compositor/src/motion.rs`): "Export timeline…" also writes a CSV table with the place of every moving layer,
  camera and tracked point in each frame, parents and formulas included, and every other animated number.
- Plugins say which version of the interface they are written for; [PLUGIN_DEVELOPMENT.md](PLUGIN_DEVELOPMENT.md) describes
  both kinds.
- Timeline export names what is lost (`left_out` in `project/src/interchange.rs`).
- One test goes the whole way: track, follow, effect, nodes, nest, save, open, export
  (`a_composition_goes_from_tracking_to_the_exported_video`).

## Not built

What the specification asks for and Yarumi does not have. The limits above say more about the parts that exist.

- **Compositions:** colour space, pixel aspect ratio and quality of their own; another frame rate than the sequence.
- **Layers:** 3D models, layer groups, searching properties.
- **Nodes:** groups, comments, copy and paste, multi-selection, search, thumbnails, templates; channel, colour-space, depth
  and normal nodes.
- **Animation:** velocity graph, motion paths in the viewer, reversing keyframes, turning in 3D by quaternions.
- **Formulas:** autocompletion and automation with Python.
- **Rigging:** more than two bones, ties for layers in space.
- **Tracking:** solving the camera in 3D, object recognition, steadying perspective, limits for steadying.
- **Masks:** open Bézier masks, feather that varies along the edge, choosing a subject by AI.
- **Keying:** difference key, light wrap, matching colours, working in linear light, views of single channels.
- **3D:** depth of field, shadows, materials, image-based light, extruded shapes, glTF and OBJ, layers cutting through each
  other.
- **Particles:** collisions, lasting trails, 3D shapes.
- **Shapes and text:** repeaters, path trimming and offsets, merging, animated strokes, morphing, text along a path,
  counters without Manim.
- **Characters:** bones that bend a mesh, lip synchronization.
- **Time:** keyframes for the numbers of time effects, denoise that follows motion.
- **Effects:** liquify, mesh warp, datamosh, blur and compositing by depth.
- **Shaders:** a second picture, the mouse, use as transitions or generators; curves, formulas and
  timeline marks for the keyframes of effect settings.
- **Sound:** waveform graphics, tempo.
- **Speed:** frames kept on disk or drawn ahead, tiles, a limit for graphics memory, a restart after the graphics driver
  fails.
- **Export:** OpenEXR and more than 8 bits per channel from the compositor, 3D scenes and vector paths.
- **Plugins:** see the limits in [PLUGIN_DEVELOPMENT.md](PLUGIN_DEVELOPMENT.md).
