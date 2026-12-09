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
