# Writing Yarumi plugins

Yarumi plugins are **filter plugins**: a small JSON file that wraps an FFmpeg filter chain as a clip
effect with numeric parameters. They are data only. A plugin cannot run code, load a library, or read or
write files.

## Where they live

- Built in: `assets/plugins/*.json` (film grain, vignette, pixelate, chromatic shift), compiled into the app.
- Yours: the `plugins` folder inside Yarumi's user config folder. On Windows this is
  `%APPDATA%\Yarumi\Yarumi\config\plugins`. **Effects → Open plugins folder** creates and opens it.
  **Reload** reads it again.

The file name without `.json` is the plugin's id. A user plugin with the same id as a built-in one
replaces it.

## Manifest

```json
{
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
| `name` | Shown in the Effects workspace (required, not empty) |
| `description` | One line under the name (optional) |
| `filter` | An FFmpeg filter chain: filters separated by `,` with `{param}` placeholders |
| `params[].id` | Letters, digits or `_`; must appear as `{id}` in `filter` |
| `params[].label`, `min`, `max`, `default` | Shown in the Effects workspace; `min ≤ default ≤ max` |
| `params[].integer` | Optional; writes the value as a whole number (for integer-only filter options) |

Values are clamped to `min…max` and substituted into the chain when a frame is rendered.

## What is allowed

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

## How effects are applied

- **Add** puts the plugin on the one selected video clip, with its default values. This is one undo step.
- The plugin's name, chain and parameters are copied into the clip, so the project renders the same on a
  machine that does not have the plugin file.
- Effects run in list order right after the frame is decoded. That is before the chroma key, LUT, colour
  wheels, curves, grade, blur and sharpen. They apply in preview and export, under both the CPU and GPU
  compositors.
- The filter runs on RGBA at the decode size. Filters that change the size (crop, pad, scale) change the
  picture that is fitted into the frame.

## Limits

- A new FFmpeg filter graph is built for every frame, so heavy filters slow playback.
- Parameters are not keyframable.
- There are no native-code (DLL / shared library) plugins and no audio plugins.
