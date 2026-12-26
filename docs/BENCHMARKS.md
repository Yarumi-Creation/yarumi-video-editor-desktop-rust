# Benchmarks

Measured, not estimated. Re-run on your machine with:

```
cargo run --release -p yarumi-compositor --example bench
```

The example composites a generated 1080p frame (no decoding, so it measures the compositor alone) and
prints the median of 20 runs after a warm-up, CPU path against GPU path, with the same layers.

## Results: 2026-12-08, Windows 11, AMD Radeon RX 6650 XT (Vulkan), release build

| 1080p frame | CPU ms | GPU ms |
|---|---:|---:|
| one layer, no effects | 6.8 | 6.4 |
| blur (1 % of height) | 157.3 | 8.3 |
| sharpen | 250.8 | 7.2 |
| 33³ LUT | 74.1 | 6.8 |
| chroma key | 33.9 | 6.4 |
| 4 layers, scaled + rotated + 50 % opacity | 161.1 | 14.8 |

What the numbers say:

- With the GPU compositor, every case fits a 30 fps budget (33 ms) at 1080p. The GPU time includes
  uploading the frame and reading the result back, which is most of the ~6 ms floor.
- The CPU fallback keeps up only for plain layers and the key. Blur, sharpen, LUTs and stacks of
  transformed layers drop well below real time on the CPU. The preview drops frames rather than slowing
  down, and export simply takes longer.
- CPU sharpen is slow because, at its 1.5 px sigma, it uses an exact Gaussian kernel (kept so the CPU and
  GPU agree) rather than the box-blur approximation used for large radii.

Not measured here: decoding (depends on codec and file; the preview overlay shows live decode and render
times), export encoding speed, and audio mixing.

## Mattes and nested compositions: 2026-12-26, Windows 11, NVIDIA GTX 1080 Ti (Vulkan), release build

Same example as above.

| 1080p frame | CPU ms | GPU ms |
|---|---:|---:|
| track matte (one layer cut out by another) | 147.0 | 17.2 |
| nested composition of 2 layers | 129.7 | 18.3 |

Before they were drawn on the GPU, both took the CPU time even with a GPU present.

## Particles: 2026-12-26, Windows 11, NVIDIA GTX 1080 Ti (Direct3D 12), release build

| 1080p frame | Planning ms (CPU) | CPU ms | GPU ms |
|---|---:|---:|---:|
| 2,000 particles, 16 px, with turbulence | 0.2 | 107.5 | 6.8 |
| 20,000 particles, 16 px, with turbulence | 1.3 | 149.7 | 11.0 |

A plain layer took 5.2 ms on the GPU in the same run, reading the picture back included.

## VFX compositions: 2026-12-26, Windows 11, NVIDIA GTX 1080 Ti (Direct3D 12), release build

`cargo run --release -p yarumi-compositor --example bench`, before and after a frame's finished layer pictures were kept
until the frame is done. Without decoding. The CPU leaves shader effects out.

| 1080p frame | GPU ms before | after |
|---|---:|---:|
| one layer, no effects | 5.0 | 5.0 |
| 4 layers of the same picture | 12.0 | 5.3 |
| glow | 12.7 | 13.8 |
| lens blur | 10.5 | 11.0 |
| pixel sorting | – | 48.4 |
| footage, 9 shapes, 2,000 particles, 4 shader effects, blur | 28.7 | 29.8 |
| one node used 8 times | 119.9 | 15.7 |

## Playback with decoding: 2026-12-23, Windows 11, NVIDIA GTX 1080 Ti (Vulkan), release build

```
cargo run --release -p yarumi-compositor --example playback -- <video file>
```

Plays a file through the preview's own decoder pool and compositor. The source here is 5 s of 1080p30
H.264 at 44 Mb/s with noise (hard to decode). Each frame has 33.3 ms. The first 10 frames, which include
opening the file, are left out.

| Layers | Full: median / 95 % / late | 1/2 | 1/4 |
|---|---:|---:|---:|
| one layer | 10.1 / 18.9 ms / 0 | 5.7 / 14.6 / 0 | 3.8 / 11.1 / 0 |
| 65³ LUT | 10.2 / 17.2 ms / 0 | 6.2 / 13.0 / 0 | 4.4 / 11.6 / 0 |
| blur + sharpen | 12.9 / 20.1 ms / 0 | 7.5 / 14.4 / 0 | 5.2 / 12.3 / 0 |
| 4 layers of the same file | 26.3 / 33.1 ms / 5 of 110 | 14.8 / 21.3 / 0 | 9.4 / 16.2 / 0 |

Time effects, 2026-12-26, same file, Direct3D 12 (one layer took 9.8 / 16.7 ms at Full in that run):

| Layers | Full: median / 95 % / late | 1/2 | 1/4 |
|---|---:|---:|---:|
| motion blur, 16 samples | 19.9 / 27.2 ms / 0 | 10.1 / 17.0 / 0 | 6.4 / 13.4 / 0 |
| motion blur, 6 samples (while playing) | 17.8 / 24.6 ms / 0 | 8.9 / 15.4 / 0 | 5.6 / 12.8 / 0 |
| denoise, 2 frames to each side | 28.8 / 35.1 ms / 8 of 110 | 11.9 / 18.7 / 1 | 6.1 / 13.4 / 1 |
| mean, 8 frames to each side | 83.0 / 118.9 ms / all | 21.1 / 23.6 / 1 | 8.6 / 9.3 / 1 |
| half speed, blended (every other frame) | 14.0 / 22.8 ms / 0 | 7.1 / 15.7 / 0 | 4.3 / 12.7 / 0 |
| half speed, optical flow (every other frame) | 272.8 / 302.5 ms / 55 | 232.5 / 253.8 / 55 | 217.0 / 246.9 / 55 |

What the numbers decided:

- **LUT textures are cached.** Uploading a 65³ LUT every frame cost about 2 ms (12.4 ms at Full before).
- **Frame textures are not reused.** Reusing them instead of making new ones changed nothing measurable, so
  that code was dropped.
- **Auto preview quality** steps down after three late frames in a row and tries the next larger size only
  after a run of frames that took less than half their time, because a size up costs up to about 1.8×.
