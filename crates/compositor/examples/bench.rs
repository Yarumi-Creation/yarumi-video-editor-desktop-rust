//! Compositor timings at 1080p, CPU against GPU, without decoding (a generated frame stands in for media).
//! Run with `cargo run --release -p yarumi-compositor --example bench`; numbers go to docs/BENCHMARKS.md.

use std::time::Instant;
use yarumi_compositor::{FrameSource, GpuCompositor, Layer, Source, Xform, render};
use yarumi_core::Rational;
use yarumi_media::VideoFrame;

const W: u32 = 1920;
const H: u32 = 1080;
const RUNS: usize = 20;

/// One 1080p gradient frame, made once and cloned (as a decoder hands over a fresh frame).
struct Generated(VideoFrame);

impl FrameSource for Generated {
    fn frame(&mut self, _: &std::path::Path, time: Rational, _: u32, _: u32) -> Result<VideoFrame, String> {
        Ok(VideoFrame { time, ..self.0.clone() })
    }
}

/// Median milliseconds of `RUNS` calls after one warm-up call.
fn time(mut f: impl FnMut()) -> f64 {
    f();
    let mut ms: Vec<f64> = (0..RUNS)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    ms.sort_by(f64::total_cmp);
    ms[RUNS / 2]
}

fn main() {
    let mut rgba = Vec::with_capacity((W * H * 4) as usize);
    for y in 0..H {
        for x in 0..W {
            rgba.extend_from_slice(&[(x / 8) as u8, (y / 5) as u8, ((x + y) / 12) as u8, 255]);
        }
    }
    let mut src = Generated(VideoFrame {
        width: W,
        height: H,
        rgba,
        time: Rational::ZERO,
    });
    let lut = std::env::temp_dir().join("yarumi-bench-33.cube");
    let mut cube = String::from("LUT_3D_SIZE 33\n");
    for b in 0..33 {
        for g in 0..33 {
            for r in 0..33 {
                let v = |c: i32| (c as f32 / 32.0).powf(0.8);
                cube.push_str(&format!("{} {} {}\n", v(r), v(g), v(b)));
            }
        }
    }
    std::fs::write(&lut, cube).expect("write LUT");

    let plain = Layer::media("bench", Rational::ZERO);
    let half = Layer {
        xform: Xform {
            opacity: 0.5,
            scale: 0.8,
            rotation: 10.0,
            ..Xform::IDENTITY
        },
        ..plain.clone()
    };
    let cases: Vec<(&str, Vec<Layer>)> = vec![
        ("one layer, no effects", vec![plain.clone()]),
        (
            "blur (1 % of height)",
            vec![Layer {
                blur: 0.01,
                ..plain.clone()
            }],
        ),
        (
            "sharpen",
            vec![Layer {
                sharpen: 1.0,
                ..plain.clone()
            }],
        ),
        (
            "33³ LUT",
            vec![Layer {
                lut: Some(lut.clone()),
                ..plain.clone()
            }],
        ),
        (
            "chroma key",
            vec![Layer {
                key: Some(yarumi_timeline::ChromaKey::new([30, 160, 60])),
                ..plain.clone()
            }],
        ),
        (
            "4 layers, scaled + rotated + 50 % opacity",
            vec![plain.clone(), half.clone(), half.clone(), half.clone()],
        ),
        (
            "track matte",
            vec![Layer {
                source: Source::Matted {
                    fill: Box::new(plain.clone()),
                    matte: Some(Box::new(half.clone())),
                    mode: yarumi_timeline::MatteMode::Luma,
                },
                ..Layer::matte([0; 4])
            }],
        ),
        (
            "nested composition of 2 layers",
            vec![Layer {
                source: Source::Nested {
                    layers: vec![plain.clone(), half],
                    width: W,
                    height: H,
                },
                ..Layer::matte([0; 4])
            }],
        ),
    ];

    // Particles: working out where they are is part of planning a frame.
    let mut cases = cases;
    for rate in [500.0, 5000.0] {
        use yarumi_timeline::{Clip, Emitter, Prop, Sequence};
        let mut project = yarumi_project::Project::new("bench");
        let asset = yarumi_core::AssetId::new();
        project.assets.push(yarumi_project::Asset {
            id: asset,
            name: "particles".into(),
            source: yarumi_project::AssetSource::Particles {},
        });
        let mut c = Clip::new(asset, "particles", 0, 300, None);
        c.particles.emitter = Emitter::Box;
        for (p, v) in [
            (Prop::Rate, rate),
            (Prop::Life, 4.0),
            (Prop::Vary, 0.0),
            (Prop::Turbulence, 100.0),
            (Prop::EmitWidth, 1600.0),
            (Prop::EmitHeight, 800.0),
        ] {
            c.params.get_mut(p).value = v;
        }
        let mut seq = Sequence::new("s", yarumi_core::FrameRate::new(30, 1).expect("a rate"), W, H);
        seq.tracks[0].clips.push(c);
        let layers = yarumi_compositor::plan(&project, &seq, 200);
        println!(
            "planning {} particles: {:.1} ms",
            rate * 4.0,
            time(|| drop(yarumi_compositor::plan(&project, &seq, 200)))
        );
        cases.push((
            if rate > 1000.0 {
                "20,000 particles"
            } else {
                "2,000 particles"
            },
            layers,
        ));
    }

    let mut gpu = GpuCompositor::new().map_err(|e| eprintln!("GPU unavailable: {e}")).ok();
    println!("| 1080p frame | CPU ms | GPU ms |");
    println!("|---|---:|---:|");
    for (name, layers) in &cases {
        let cpu = time(|| drop(render(layers, &mut src, W, H)));
        let gpu_ms = gpu.as_mut().map_or("n/a".to_string(), |g| {
            format!(
                "{:.1}",
                time(|| drop(g.render(layers, &mut src, W, H, false).expect("GPU render")))
            )
        });
        println!("| {name} | {cpu:.1} | {gpu_ms} |");
    }
    if let Some(g) = &gpu {
        println!("\nGPU: {}", g.adapter);
    }
    let _ = std::fs::remove_file(lut);
}
