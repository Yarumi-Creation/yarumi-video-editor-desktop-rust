# Project format (`.yvproj`)

UTF-8 JSON. Current `format_version`: **3**. Version 1 (0.1.x) had no adjustment layers or blend modes and version 2
(0.2.0–0.3.0) no compositions; both are read as they are. Version 3 is written since 0.4.0.

```jsonc
{
  "format_version": 3,
  "name": "My project",
  "assets": [ { "id": "<uuid>", "name": "Violet Matte", "source": { "ColorMatte": { "rgba": [124, 77, 230, 255] } } } ],
  "sequences": [ {
    "id": "<uuid>", "name": "Sequence 01", "rate": [30, 1], "width": 1920, "height": 1080, "sample_rate": 48000,
    "tracks": [ { "id": "<uuid>", "name": "V1", "kind": "Video", "locked": false, "hidden": false,
                  "muted": false, "solo": false, "targeted": true, "height": 48,
                  "clips": [ { "id": "<uuid>", "asset": "<uuid>", "name": "Violet Matte", "start": 0,
                               "duration": 150, "source_in": 0, "source_len": null, "link": null, "enabled": true } ] } ],
    "markers": [ { "frame": 30, "name": "Marker 1" } ],
    "in_point": null, "out_point": null
  } ],
  "active_sequence": 0
}
```

- Asset sources: `ColorMatte { rgba }`, `Media { path, info }`, `Title {}` (the text lives on each clip), `Adjustment {}` (the clip's colour, blur and sharpen settings apply to the tracks below), `Null {}` (never drawn; other layers can follow it), `Camera {}` and `Light {}` (never drawn; for layers in space), `Pattern {}` and `Particles {}` (the look lives on each clip), `Sequence { id }` (a nested sequence of the same project).
- Optional clip fields, omitted when default: `blend_mode` (`"Multiply"`, `"Screen"` or `"Add"`; `"Normal"` when absent), `params.ramp` (speed ramp multiplier in percent, keyframable; omitted at 100 % without keys), `effects` (filter-plugin effects in order: `{ id, name, filter, params: [{ id, label, min, max, value, integer? }] }`; the filter is re-checked against the allowlist when rendering), `blend` (true mixes the two nearest media frames for slow or ramped motion), `reversed` (true plays the source range backwards; `source_in` then counts from the end of the media), `speed` (1 = normal; `source_in`, `source_len`, key frames and `dissolve_in` count retimed frames, and the media frame is the source frame × speed), `params` (per-property `{ value, keys: [{ frame, value,
  interp }] }`; key frames are source frames; `interp` is `"Linear"`, `"Ease"`, `"Hold"` or `{ "Bezier": [x1, y1, x2, y2] }`, a curve's two handles as fractions of the time and value between the keys; an effect's settings take the same `keys` beside their `value`), `params.blur` (Gaussian blur radius in sequence pixels, default 0), `params.sharpen` (unsharp-mask amount in %, default 0), `params.crop_left` / `crop_top` / `crop_right` / `crop_bottom` (% of the picture's width or height cut off, omitted when 0), `curves` (omitted when straight: `{ master, r, g, b }`, each a list of `[input, output]` points in 0–1 from input 0 to 1; empty = straight), `wheels` (omitted when neutral: `{ lift, gamma, gain }`, each `{ x, y, master }` — puck inside the unit circle with 0° = red, master −1..1), `key` (chroma key, omitted when off: `{ color: [r,g,b], tolerance, softness, spill }`, percentages 0–100; optional `by`: `"Dark"` or `"Bright"` instead of `"Colour"`, `grow` −30..30 and `feather` 0..30 in pixels of a 1080-line picture, `show_matte`), `mask` (omitted when none: `{ shape: "Rectangle" | "Ellipse" | { "Freeform": [[x, y], …] }, x, y, width, height, feather, invert }`; a freeform shape lists 3–12 corners in order, each 0–1 inside the mask's box, so the box (centre and size) moves, scales and keyframes it like the other shapes, centre and size in % of the clip frame, feather in % of its height; when keyframed, `params.mask_x` / `mask_y` / `mask_width` / `mask_height` / `mask_feather` hold the keys and override the matching `mask` value, and they are omitted while not keyframed), `lut` (absolute path of a 3D `.cube` file; omitted when none — the file is only read and reported if missing), `dissolve_in` (frames), `transition` (`"CrossDissolve"` when absent, `"DipToBlack"`, `"DipToWhite"`, `"WipeRight"`, `"WipeLeft"`, `"WipeDown"`, `"WipeUp"`, `"Iris"`, `"ClockWipe"`, `"WipeDiagonal"`, `"BoxWipe"`, `"BarnDoor"`), `text` (title clips), `style` (title clips; omitted when default: `{ font: "" (system sans-serif), bold: false, size: 10.0 (% of frame height), color: [255,255,255,255], align: "Center" | "Left" | "Right" }`).
- Optional track fields: `volume` (dB), `pan` (-1..1) `eq` (`[low, mid, high]` in dB, ±18; omitted when flat) and `comp` (`threshold_db`, `ratio`, `attack_ms`, `release_ms`, `makeup_db`; omitted when the ratio is 1 and there is no makeup) for audio tracks.
- Optional sequence field `limiter` (`true` = master peak limiter at −1 dBFS; omitted when off).
- Optional sequence field `buses` (omitted when empty): `[{ id, name, volume (dB), muted, comp }]`, `comp` shaped like a track's; optional audio track field `bus` (a bus `id`; omitted = master) and `send` (`{ bus, level }`, level in dB; omitted = no aux send).
- Optional parameter field `expr`: a formula (at most 1000 characters; see `crates/timeline/src/expr.rs`), not for
  the speed ramp.
- An entry of `effects` may have `shader` (WGSL code, at most 20,000 characters) instead of `filter`; its parameters
  are read as `p.<id>`. The code is checked again before it runs (`crates/compositor/src/shader.rs`).
- Optional sequence field `controls` (compositions): `[{id, name, layer, field}]`, the settings clips may change; a
  control whose layer is gone is ignored. Optional clip field `settings`: `{control id: value}` for the composition the
  clip shows; a value of the wrong type is ignored and numbers are clamped. Optional `comp.hold`: the frame where a
  longer clip waits and a shorter one skips. Optional clip field `fill`: RGBA in place of a solid's colour. Older
  versions ignore all four.
- Optional clip field `masks`, for a clip with several: `{ at, op, others: [{ mask, op, params, shape }] }`. The mask in
  `mask` (keyframes in `params`) is number `at` in the order they are applied; `others` are the rest, each with its five
  parameters (x, y, width, height, feather) and shape keys. `op` is `"Add"`, `"Subtract"` or `"Intersect"`.
- Optional clip fields in `layer`: `motion_blur`, and `time` (`kind`: `Echo`, `Average`, `Denoise` or `Displace`; `count`, `step`
  in frames, `amount` in per cent, `look`, and `by`, the layer that displaces time). A composition's optional `shutter` has
  `angle` and `offset` in degrees and `samples`.
- Optional clip field `flow`: with `blend`, frames in between follow the motion.
- Optional clip field `puppet`: `pins` (`rest` as fractions of the clip's frame, `turns`, and `on` with the `layer`, `offset` in
  its pixels and `turn` in degrees), `poses` by source frame (`at` and `turn` per pin; one pose unless `animated`) and
  `detail` (mesh cells across).
- Optional clip field `sound` (measured audio clips): hexadecimal digits, 36 for every 1/30 second of the media from its
  start: one byte each for loudness, beat and 16 bands from 40 Hz to 14 kHz, 255 being the loudest moment. At most 30
  minutes.
- Optional clip field `trackers`: `[{ name, region, pattern, search, start, samples: [{ points: [[x, y], …], score }] }]`.
  `start` is the source frame of the first sample, the rest follow frame by frame; points are fractions of the clip's
  picture; a `region` has its four corners. Optional `params.pin`: `[{ frame, corners }]`, where the picture's corners
  (top-left, top-right, bottom-right, bottom-left) are on the canvas (0–1); it replaces position, scale and rotation.
- A template is a folder with an ordinary project file whose active sequence is the composition, and its media.
- Optional clip field `pattern` (pattern clips; omitted when default): `{ kind, from: [r, g, b, a], to, detail, seed }`.
  `kind` is `"Linear"`, `"Radial"`, `"Conical"`, `"Stripes"`, `"Rings"`, `"Waves"`, `"Checker"`, `"Grid"`, `"Dots"`,
  `"Noise"`, `"Turbulence"` or `"Cells"`. `params.pattern_size` (% of the frame height, default 25), `pattern_angle`
  (degrees), `pattern_shift` (repeats) and `pattern_soft` (%, default 100) are omitted when default.
- Optional composition field `graph`: `{ on, nodes: [{ id, kind, at: [x, y], inputs: [id or null, id or null] }] }`.
  `kind` is `"Output"` (exactly one), `"Background"`, `{ "Layer": track id }`, `{ "Merge": blend mode }` or
  `{ "Matte": matte mode }`. With `on` false the layers are drawn from bottom to top. A graph with loops, missing
  nodes or too much reuse is dropped when the project is opened.
- Optional sequence field `comp` (makes the sequence a composition): `{ background: [r, g, b, a], duration }`, the
  duration in frames. Its picture ends there, whatever its clips' lengths.
- Optional clip field `layer` (omitted when default): `{ parent, matte: { layer, mode }, label,
  tie: { kind, target, on }, own_turn, own_size }`. `kind` is `"LookAt"`, `"Reach"` or `"Outline"`, `on` its switch (bend the
  other way, turn with the outline); `params.tie` is its strength in percent and `params.along` the percent of the way round.
  `own_turn` and `own_size` keep the parent's rotation or scale out. `parent` and
  `matte.layer` are clip `id`s of the same sequence; a missing clip counts as none. `mode` is `"Alpha"`,
  `"AlphaInverted"`, `"Luma"` or `"LumaInverted"`. `params.anchor_x` / `anchor_y` (omitted while zero) move the point
  a clip scales and turns around, in sequence pixels.
- In `layer`, `space` (omitted when false) puts the clip in space and `light` (omitted for `"Point"`) is `"Ambient"`,
  `"Point"`, `"Sun"` or `"Spot"` for clips of a light, whose colour is the clip's `fill`. x points right, y down and z
  away from the viewer, in sequence pixels from the middle of the frame. The parameters, each omitted at its default:
  `pos_z`, `tilt`, `turn` (degrees); `view_angle`, `distance` of cameras; `intensity`, `reach`, `cone`, `cone_soft` of
  lights.
- Optional clip field `particles` (particles clips; omitted when default): `{ emitter, from, look, sprite, colours, start,
  end, add, running, burst, seed }`. `emitter` is `"Point"`, `"Line"`, `"Box"`, `"Sphere"` or `"Layer"` (then `from` is a
  clip `id` of the same sequence); `look` is `"Soft"`, `"Disc"`, `"Square"`, `"Ring"`, `"Sparkle"` or `"Layer"` (then
  `sprite` is one); `colours` is `"Life"`, `"Random"` or `"Layer"`. Its numbers are in `params.particles`: `rate`, `life`,
  `speed`, `direction`, `spread`, `vary`, `emit_width`, `emit_height`, `emit_depth`, `gravity`, `wind`, `drag`,
  `turbulence`, `dot_size`, `end_size`, `spin`, `streak`, `fade_in`, `fade_out`.
- Rationals are `[numerator, denominator]`. Positions are frames at the sequence rate.
- Video tracks are stored V1 upward; audio A1 downward.
- Saving writes `<file>.tmp`, fsyncs, copies the old file to `<file>.bak`, then renames.
- A media path such as `renders/shot_[0001-0120@24].exr` stands for the pictures `shot_0001.exr` to `shot_0120.exr` at 24
  frames per second. Versions before this one show it as offline.
- Media and LUT paths inside the project file's folder are stored relative to it (`media/clip.mp4`) and
  resolved against the folder on load, so a folder made by "Collect files" can be moved; other paths stay
  absolute.
- Optional project field `manim_links` (omitted when empty): `[{ asset, scene, script, draft, transparent }]`
  (`transparent` only when true), the Manim
  scene each rendered asset came from, for "Edit in Manim".
- Optional clip field `angle` (multicam clips: the angle, 1–9, whose video track draws). A freeform mask's
  outline is either a corner list or `{ "points": [[x, y], …], "smooth": true }` for a curved mask, and
  `params.shape` (omitted when empty) holds `[{ frame, corners }]` shape keys at source frames.
- Files with a newer `format_version` are refused. Older versions are migrated by `project::migrate`.
