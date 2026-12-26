# GPU support

Yarumi uses the GPU in three separate places. Each one is detected at run time and reported in the UI
(Home tab, monitor header, export summary). When a part is not available, Yarumi uses its CPU path and
says so; it never claims GPU use that is not happening.

## 1. Adapter discovery (`crates/gpu`)

wgpu enumerates adapters on every native backend (Vulkan, DirectX 12, Metal, OpenGL). The Home tab
lists what was found. Nothing else is inferred from the GPU name.

## 2. Compositing (`crates/compositor`)

- The **GPU compositor** (`gpu.rs`, `composite.wgsl`) draws each layer with a WGSL shader: transform,
  opacity, grade (brightness, contrast, saturation), wipe transitions (edge, diagonal, iris, clock, box,
  barn door) and shape masks (rectangle, ellipse, freeform polygon). It asks wgpu for a high-performance
  adapter and reads the result back as RGBA. On Windows that is Direct3D 12, with Vulkan as the fallback: with
  several Vulkan devices at work at once, NVIDIA's driver 581.57 (GTX 1080 Ti) left about 2 % of intermediate
  pictures empty. `WGPU_BACKEND=vulkan` still selects Vulkan. Whether Vulkan on Linux has the fault is not known.
- The **CPU compositor** (`lib.rs`) renders the same layer plans and is the reference: an integration
  test (`tests/gpu.rs`) compares the two pixel by pixel when a GPU is present.
- If no adapter opens, or the export setting turns it off, the CPU compositor is used and the reason is
  shown.
- With the GPU compositor, per-layer **effects run as WGSL compute passes** (`effects.wgsl`) on the
  decoded pixels: chroma key, 3D LUT (trilinear from a 3D texture), colour wheels and curves (as one
  table per channel), Gaussian blur (separable, exact kernel) and sharpen (unsharp mask). The test
  `gpu_effects_match_cpu_one_by_one` checks each against the CPU reference: key and LUT match exactly,
  key edges, blur and sharpen within a mean of one 8-bit level.
- These still run **on the CPU in both modes**, before upload: decoding to RGBA, title rasterizing,
  nested sequences' inner layers, and **filter plugins** (they are FFmpeg filter graphs, which run on
  the CPU; Yarumi does not use FFmpeg's GPU filters).
- The CPU compositor runs all effects on the CPU (blur uses three box passes above sigma 2 and the
  exact kernel below).

Preview rendering runs on a background thread at up to 960 px wide.

## 3. Hardware video decoding (`crates/media/src/hw.rs`)

FFmpeg hwaccel is tried per decoder: D3D11VA then DXVA2 on Windows, VideoToolbox on macOS, VA-API then
CUDA on Linux. FFmpeg falls back to software when the hardware rejects a stream (profile, size), and
each decoder reports what it actually did; the program monitor header shows which decoder produced the
frame. Set `YARUMI_HWDEC=0` to turn hardware decoding off.

## 4. Hardware encoding

See [CODEC_SUPPORT.md](CODEC_SUPPORT.md): AMF, NVENC, Quick Sync, VA-API and VideoToolbox encoders are
offered only after they open on this machine.

## Verified hardware

Development and the GPU/CPU comparison test run on an AMD Radeon RX 6650 XT (Vulkan, D3D11VA decoding,
AMF encoding). NVIDIA, Intel, macOS and Linux paths are written against FFmpeg's and wgpu's APIs but
have not been tested on real hardware.
