# Writing Yarumi plugins

There are two kinds of plugin, both one file each:

- **Filter plugins** (`.json`) wrap an FFmpeg filter chain as a clip effect.
- **Shader effects** (`.wgsl`) are a function in WGSL that the graphics card runs for each pixel.

Neither can load a library, reach the network, or read or write files. Templates, a third kind of thing to share, are
compositions saved from the VFX Studio and need no code.

## Versions

Both kinds may say which plugin version they are written for: `"version": 1` in a manifest, `// @version 1` in a
shader. Without it, 1 is meant. The number goes up when Yarumi offers plugins something new; what version 1 describes
here keeps working. A plugin written for a newer version is refused with a message instead of being drawn wrongly.

## Where they live

- Built in: `assets/plugins/*.json` (film grain, vignette, pixelate, chromatic shift) and the eighteen effects in
  `assets/shaders/*.wgsl`, compiled into the app. They are the examples to start from.
- Yours: the `plugins` folder inside Yarumi's user config folder. On Windows this is
  `%APPDATA%\Yarumi\Yarumi\config\plugins`. **Effects → Open plugins folder** creates and opens it.
  **Reload** reads it again.

The file name without its ending is the plugin's id. A user plugin with the same id as a built-in one
replaces it.

## Filter plugins

```json
{
  "version": 1,
  "name": "Pixelate",
  "description": "Averages the picture in square blocks",
  "filter": "pixelize=width={size}:height={size}",
  "params": [
    { "id": "size", "label": "Block size (px)", "min": 1, "max": 256, "default": 16, "integer": true }
  ]
}
```

| Field | Meaning |
|---|---|
| `version` | Plugin version (optional, 1) |
| `name` | Shown in the Effects workspace (required, not empty) |
| `description` | One line under the name (optional) |
| `filter` | An FFmpeg filter chain: filters separated by `,` with `{param}` placeholders |
| `params[].id` | Letters, digits or `_`; must appear as `{id}` in `filter` |
| `params[].label`, `min`, `max`, `default` | Shown in the Effects workspace; `min ≤ default ≤ max` |
| `params[].integer` | Optional; writes the value as a whole number (for integer-only filter options) |

Values are clamped to `min…max` and substituted into the chain when a frame is rendered.

### What is allowed

The chain must be **one linear chain**: no `;` and no `[labels]`. It may only use these per-frame filters:

boxblur, chromashift, colorbalance, colorchannelmixer, colorcontrast, colorcorrect, colorize, colorlevels,
colortemperature, convolution, crop, deband, dilation, drawbox, drawgrid, edgedetect, erosion, eq, exposure,
format, gblur, geq, hflip, hue, huesaturation, lenscorrection, lut, lutrgb, lutyuv, median, monochrome,
negate, noise, pad, pixelize, prewitt, rgbashift, roberts, rotate, scale, sobel, swapuv,
transpose, unsharp, vflip, vibrance, vignette.

No option may contain `file` (this rules out `curves=psfile=…` and similar), and quotes and backslashes are
refused because FFmpeg's unescaping could otherwise hide a name. Temporal filters (those that
need earlier frames) are not allowed, because every frame is filtered on its own.

Yarumi refuses a manifest that breaks these rules and lists it under the plugin list with the reason.
Chains stored in project files are checked again whenever a frame is rendered, so a hand-edited project
cannot get past the allowlist either. A refused chain draws the clip in the offline colour and reports the
error.

## Shader effects

The code editor in the VFX Studio writes these with a live picture and mistakes shown by line. A complete one:

```wgsl
// @version 1
// @name Tint
// @about Pulls the picture towards one colour
// @param amount 0 1 0.5 Amount
// @whole steps 2 32 8 Steps
fn effect(uv: vec2f, colour: vec4f) -> vec4f {
    let grey = dot(colour.rgb, vec3f(0.2126, 0.7152, 0.0722));
    let level = floor(grey * p.steps) / p.steps;
    return vec4f(mix(colour.rgb, level * vec3f(0.6, 0.4, 1.0), p.amount), colour.a);
}
```

| Line | Meaning |
|---|---|
| `// @name` | Shown in the effect list (required) |
| `// @about` | One line under the name |
| `// @version` | Plugin version (optional, 1) |
| `// @param id least most default label` | A number, up to 16 of them; read as `p.id` |
| `// @whole id least most default label` | The same in whole numbers (still an `f32` in the code) |

`effect` gets the place in the picture (`uv`, 0 to 1, from the top left) and the colour there, and returns the new
colour. Colours are 0 to 1 and not multiplied by their alpha. The code can also use:

| Name | What it is |
|---|---|
| `pick(uv)` | The picture's colour at another place, smooth between pixels; the border colour continues outside |
| `size` | The picture's size in pixels (`vec2f`); smaller in a reduced preview, so measure in shares of it |
| `time` | Seconds since the clip began |

Only the picture itself can be read: no second picture, earlier frames or mouse. The same input has to give the same
picture, because preview and export draw frames in any order.

### What is refused

Bindings, entry points, workgroup variables and overrides of its own; names containing `yr_`; more than 20,000
characters, 16 KB of variables, or too much work for each pixel. Loops are ended after a number of steps that depends on
how much the code does, so a mistake cannot block the graphics card. A shader needs a GPU: without one its clip is drawn
without the effect and the error is reported.

## How effects are applied

- **Add** puts the plugin on the one selected video clip, with its default values. This is one undo step.
- The plugin's name, chain and parameters are copied into the clip, so the project renders the same on a
  machine that does not have the plugin file.
- Filters run in list order right after the frame is decoded, then shaders in list order. Both come before the chroma
  key, LUT, colour wheels, curves, grade, blur and sharpen, in preview and export.
- Filters work on footage only; shaders also on solids, text, compositions and adjustment layers.
- The filter runs on RGBA at the decode size. Filters that change the size (crop, pad, scale) change the
  picture that is fitted into the frame.

## Limits

- A new FFmpeg filter graph is built for every frame, so heavy filters slow playback.
- Parameters take keyframes (◇ beside each setting) with straight lines between them; no formulas or curves.
- There are no plugins for transitions, trackers, masks, particles, 3D or formula functions, and no audio plugins.
- There are no native-code (DLL / shared library) plugins. That is also why OpenFX is not supported: its plugins are
  native libraries, which would run with every right the user has. After Effects plugins do not work either.
