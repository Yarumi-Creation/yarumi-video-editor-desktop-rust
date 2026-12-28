//! The WGSL compositor must match the CPU reference. Hardware-dependent: prints SKIPPED without a GPU.

use yarumi_compositor::{FrameSource, GpuCompositor, Grade, Layer, Source, Wipe, Xform, render};
use yarumi_core::Rational;
use yarumi_media::VideoFrame;

/// Returns a 64×36 gradient regardless of the requested size (exercises fit + bilinear scaling).
struct Gradient;
impl FrameSource for Gradient {
    fn frame(&mut self, _: &std::path::Path, time: Rational, _: u32, _: u32) -> Result<VideoFrame, String> {
        let (w, h) = (64u32, 36u32);
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                rgba.extend_from_slice(&[(x * 4) as u8, (y * 7) as u8, ((x + y) * 2) as u8, 255]);
            }
        }
        Ok(VideoFrame {
            width: w,
            height: h,
            rgba,
            time,
        })
    }
}

/// A wide picture of unordered greys.
struct Noise;
impl FrameSource for Noise {
    fn frame(&mut self, _: &std::path::Path, time: Rational, _: u32, _: u32) -> Result<VideoFrame, String> {
        let greys = (0..1920 * 8u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8);
        Ok(VideoFrame {
            width: 1920,
            height: 8,
            rgba: greys.flat_map(|v| [v, v, v, 255]).collect(),
            time,
        })
    }
}

#[test]
fn gpu_matches_cpu_reference() {
    let mut gpu = match GpuCompositor::new() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("SKIPPED: {e}");
            return;
        }
    };
    eprintln!("GPU compositor on {}", gpu.adapter);
    // A 3-point LUT that swaps red and blue and lifts the shadows: trilinear on both paths.
    let lut = std::env::temp_dir().join(format!("yarumi-gpu-lut-{}.cube", std::process::id()));
    let mut cube = String::from(
        "LUT_3D_SIZE 3
",
    );
    for b in 0..3 {
        for g in 0..3 {
            for r in 0..3 {
                let v = |i: i32| 0.1 + 0.9 * (i as f32 / 2.0).powf(1.3);
                cube += &format!(
                    "{} {} {}
",
                    v(b),
                    v(g),
                    v(r)
                );
            }
        }
    }
    std::fs::write(&lut, cube).unwrap();
    let layers = [
        Layer::matte([20, 40, 200, 255]),
        Layer {
            source: Source::Media {
                path: "g".into(),
                time: Rational::ZERO,
            },
            xform: Xform {
                x: 0.1,
                y: -0.05,
                scale: 0.7,
                rotation: 20.0,
                opacity: 0.8,
            },
            grade: Grade {
                brightness: 0.05,
                contrast: 1.3,
                saturation: 0.4,
            },
            blur: 0.02, // box-blur approximation on the CPU, true Gaussian in WGSL
            sharpen: 1.5,
            lut: Some(lut.clone()),
            key: Some(yarumi_timeline::ChromaKey::new([0, 200, 40])), // keyed alpha must blend the same on both paths
            wheels: Some(yarumi_timeline::ColorWheels {
                gamma: yarumi_timeline::Wheel {
                    x: 0.3,
                    y: -0.2,
                    master: 0.1,
                },
                ..Default::default()
            }),
            curves: Some(yarumi_timeline::Curves {
                master: vec![[0.0, 0.05], [0.4, 0.3], [1.0, 0.95]],
                ..Default::default()
            }),
            wipe: None,
            pin: None,
            depth: None,
            lit: None,
            mask: None,
            more_masks: Vec::new(),
            filters: Vec::new(),
            shaders: Vec::new(),
            blend: Default::default(),
        },
        Layer {
            source: Source::Matte([255, 0, 0, 160]),
            xform: Xform {
                x: -0.3,
                y: 0.25,
                scale: 0.3,
                rotation: -35.0,
                opacity: 0.9,
            },
            grade: Grade::IDENTITY,
            blur: 0.0,
            sharpen: 0.0,
            lut: None,
            key: None,
            wheels: None,
            curves: None,
            wipe: None,
            pin: None,
            depth: None,
            lit: None,
            mask: None,
            more_masks: Vec::new(),
            filters: Vec::new(),
            shaders: Vec::new(),
            blend: Default::default(),
        },
        // Turned in space, with one light of each kind.
        {
            use yarumi_compositor::space::{Camera, Light, Lit};
            use yarumi_timeline::{LightKind, Pose};
            let (w, h) = (640u32, 360u32);
            let pose = Pose::new([-60.0, 40.0, 80.0], [35.0, -50.0, 10.0], 0.7);
            let camera = Camera::new(Pose::new([0.0; 3], [5.0, 8.0, 0.0], 1.0), 60.0, 1.0, (w, h));
            let (bw, bh) = (w as f64, h as f64);
            let light = |kind| Light {
                kind,
                at: [-150.0, -60.0, -200.0],
                to: [0.45, 0.2, 0.87],
                colour: [0.5, 0.3, 0.4],
                reach: 700.0,
                cone: (0.99, 0.9),
            };
            Layer {
                pin: camera.pin(&pose, (w as f32, h as f32)).map(|p| p.0),
                lit: Some(Lit {
                    corner: pose.apply([-bw / 2.0, -bh / 2.0, 0.0]).map(|v| v as f32),
                    across: pose.axis(0).map(|v| (v * bw) as f32),
                    down: pose.axis(1).map(|v| (v * bh) as f32),
                    normal: pose.axis(2).map(|v| (v / -0.7) as f32),
                    lights: LightKind::ALL.map(light).to_vec(),
                }),
                ..Layer::matte([255, 220, 160, 255])
            }
        },
        // Bent into a corner, partly outside, with a mask in its own frame.
        Layer {
            pin: yarumi_compositor::pinned([[0.55, 0.5], [1.1, 0.4], [0.9, 0.95], [0.6, 0.8]]),
            mask: Some(yarumi_timeline::Mask::new(yarumi_timeline::MaskShape::Ellipse)),
            more_masks: [
                (yarumi_timeline::MaskOp::Add, 15.0, false),
                (yarumi_timeline::MaskOp::Subtract, 50.0, false),
                (yarumi_timeline::MaskOp::Intersect, 80.0, true),
            ]
            .map(|(op, x, invert)| {
                let shape = yarumi_timeline::MaskShape::Freeform(yarumi_timeline::Outline::hexagon());
                let m = yarumi_timeline::Mask::new(shape);
                (
                    op,
                    yarumi_timeline::Mask {
                        x,
                        width: 30.0,
                        feather: 8.0,
                        invert,
                        ..m
                    },
                )
            })
            .to_vec(),
            ..Layer::media("g", Rational::ZERO)
        },
        Layer::media("g", Rational::ZERO), // identity media: CPU fast path vs GPU general path
        Layer {
            wipe: Some(Wipe {
                shape: yarumi_timeline::WipeShape::Edge([0.0, -1.0]),
                progress: 0.4,
            }),
            ..Layer::matte([20, 200, 90, 255])
        },
        Layer {
            wipe: Some(Wipe {
                shape: yarumi_timeline::WipeShape::Iris,
                progress: 0.5,
            }),
            ..Layer::matte([200, 20, 90, 255])
        },
        Layer {
            wipe: Some(Wipe {
                shape: yarumi_timeline::WipeShape::Box([true, false]),
                progress: 0.45,
            }),
            ..Layer::matte([90, 20, 200, 255])
        },
        Layer {
            wipe: Some(Wipe {
                shape: yarumi_timeline::WipeShape::Clock,
                progress: 0.6,
            }),
            ..Layer::matte([20, 90, 200, 200])
        },
        Layer {
            mask: Some(yarumi_timeline::Mask {
                feather: 6.0,
                invert: true,
                ..yarumi_timeline::Mask::new(yarumi_timeline::MaskShape::Ellipse)
            }),
            ..Layer::matte([200, 200, 20, 255])
        },
        Layer {
            mask: Some(yarumi_timeline::Mask {
                feather: 3.0,
                x: 30.0,
                width: 40.0,
                ..yarumi_timeline::Mask::new(yarumi_timeline::MaskShape::Freeform(yarumi_timeline::Outline::hexagon()))
            }),
            xform: Xform {
                rotation: 15.0,
                scale: 0.8,
                ..Xform::IDENTITY
            },
            ..Layer::media("g", Rational::ZERO)
        },
        Layer {
            mask: Some(yarumi_timeline::Mask {
                feather: 2.0,
                ..yarumi_timeline::Mask::new(yarumi_timeline::MaskShape::Freeform(
                    yarumi_timeline::Outline::new(&[[0.0, 0.0], [1.0, 0.2], [0.6, 1.0], [0.1, 0.7]])
                        .unwrap()
                        .with_smooth(true),
                ))
            }),
            xform: Xform {
                rotation: 15.0,
                scale: 0.8,
                ..Xform::IDENTITY
            },
            ..Layer::media("g", Rational::ZERO)
        },
        Layer {
            mask: Some(yarumi_timeline::Mask::new(yarumi_timeline::MaskShape::Rectangle)),
            ..Layer::matte([200, 30, 200, 200])
        },
        Layer {
            source: Source::Text {
                text: "Yarumi".into(),
                style: Default::default(),
            },
            xform: Xform {
                rotation: 10.0,
                scale: 1.5,
                ..Xform::IDENTITY
            },
            grade: Grade::IDENTITY,
            blur: 0.0,
            sharpen: 0.0,
            lut: None,
            key: None,
            wheels: None,
            curves: None,
            wipe: None,
            pin: None,
            depth: None,
            lit: None,
            mask: None,
            more_masks: Vec::new(),
            filters: Vec::new(),
            shaders: Vec::new(),
            blend: Default::default(),
        },
    ];
    for (w, h) in [(160, 90), (320, 180)] {
        for n in 1..=layers.len() {
            let (cpu, _) = render(&layers[..n], &mut Gradient, w, h);
            let (gpu_px, errors) = gpu.render(&layers[..n], &mut Gradient, w, h, false).unwrap();
            assert!(errors.is_empty());
            assert_eq!(cpu.len(), gpu_px.len());
            let diffs: Vec<u8> = cpu.iter().zip(&gpu_px).map(|(a, b)| a.abs_diff(*b)).collect();
            let mean = diffs.iter().map(|&d| d as f64).sum::<f64>() / diffs.len() as f64;
            // Pixels exactly on an edge may round to the other side; everything else must agree closely.
            let large = diffs.iter().filter(|&&d| d > 8).count() as f64 / diffs.len() as f64;
            eprintln!("{w}x{h} layers={n}: mean diff {mean:.3}, >8: {:.3}%", large * 100.0);
            assert!(mean < 1.0, "mean diff {mean}");
            assert!(large < 0.01, "{:.2}% of channels differ by more than 8", large * 100.0);
        }
    }
    let _ = std::fs::remove_file(lut);
}

/// A 64×36 checkerboard of 4-pixel squares in two colours: detail for blur and sharpen to change.
struct Checker;
impl FrameSource for Checker {
    fn frame(&mut self, _: &std::path::Path, time: Rational, _: u32, _: u32) -> Result<VideoFrame, String> {
        let (w, h) = (64u32, 36u32);
        let rgba = (0..h)
            .flat_map(|y| {
                (0..w).map(move |x| {
                    if (x / 4 + y / 4) % 2 == 0 {
                        [230, 60, 40, 255]
                    } else {
                        [30, 90, 200, 255]
                    }
                })
            })
            .flatten()
            .collect();
        Ok(VideoFrame {
            width: w,
            height: h,
            rgba,
            time,
        })
    }
}

/// Each effect alone, at strengths where it visibly changes the picture, matches the CPU reference (at
/// the source size, so scaling differences between the paths stay out of it).
#[test]
fn gpu_effects_match_cpu_one_by_one() {
    let mut gpu = match GpuCompositor::new() {
        Ok(g) => g,
        Err(e) => return eprintln!("SKIPPED: {e}"),
    };
    let lut = std::env::temp_dir().join(format!("yarumi-gpu-lut1-{}.cube", std::process::id()));
    std::fs::write(
        &lut,
        "LUT_3D_SIZE 2\n1 1 1\n0 1 1\n1 0 1\n0 0 1\n1 1 0\n0 1 0\n1 0 0\n0 0 0\n",
    )
    .unwrap(); // invert
    let plain = Layer::media("g", Rational::ZERO);
    let cases = [
        (
            "key",
            Layer {
                key: Some(yarumi_timeline::ChromaKey::new([30, 90, 200])),
                ..plain.clone()
            },
        ),
        (
            "key edges",
            Layer {
                key: Some(yarumi_timeline::ChromaKey {
                    by: yarumi_timeline::KeyBy::Dark,
                    grow: -30.0,
                    feather: 30.0,
                    ..yarumi_timeline::ChromaKey::new([0; 3])
                }),
                ..plain.clone()
            },
        ),
        (
            "matte",
            Layer {
                key: Some(yarumi_timeline::ChromaKey {
                    by: yarumi_timeline::KeyBy::Bright,
                    show_matte: true,
                    ..yarumi_timeline::ChromaKey::new([0; 3])
                }),
                ..plain.clone()
            },
        ),
        (
            "lut",
            Layer {
                lut: Some(lut.clone()),
                ..plain.clone()
            },
        ),
        (
            "blur",
            Layer {
                blur: 0.1,
                ..plain.clone()
            },
        ),
        (
            "sharpen",
            Layer {
                sharpen: 2.0,
                ..plain.clone()
            },
        ),
    ];
    let (base, _) = render(std::slice::from_ref(&plain), &mut Checker, 64, 36);
    for (name, layer) in cases {
        let (cpu, _) = render(std::slice::from_ref(&layer), &mut Checker, 64, 36);
        let (gpu_px, errors) = gpu
            .render(std::slice::from_ref(&layer), &mut Checker, 64, 36, false)
            .unwrap();
        assert!(errors.is_empty(), "{name}: {errors:?}");
        let mean =
            |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(x, y)| x.abs_diff(*y) as f64).sum::<f64>() / a.len() as f64;
        let (changed, diff) = (mean(&base, &cpu), mean(&cpu, &gpu_px));
        eprintln!("{name}: effect changes {changed:.2}, GPU vs CPU {diff:.3}");
        assert!(changed > 1.0, "{name} changes the picture");
        assert!(diff < 1.0 && diff < changed / 4.0, "{name}: GPU vs CPU {diff}");
    }
    let _ = std::fs::remove_file(lut);
}

/// Blend modes and adjustment layers, alone and stacked, match the CPU reference.
#[test]
fn gpu_blend_modes_and_adjustments_match_cpu() {
    use yarumi_timeline::{BlendMode, Mask, MaskShape};
    let mut gpu = match GpuCompositor::new() {
        Ok(g) => g,
        Err(e) => return eprintln!("SKIPPED: {e}"),
    };
    let base = Layer::media("g", Rational::ZERO);
    let over = |blend, opacity| Layer {
        blend,
        xform: Xform {
            opacity,
            ..Xform::IDENTITY
        },
        ..Layer::matte([180, 90, 220, 255])
    };
    let adjust = Layer {
        source: Source::Adjustment,
        grade: Grade {
            brightness: 0.1,
            contrast: 1.4,
            saturation: 0.2,
        },
        blur: 0.1,
        mask: Some(Mask {
            shape: MaskShape::Ellipse,
            x: 40.0,
            y: 50.0,
            width: 60.0,
            height: 80.0,
            feather: 20.0,
            invert: false,
        }),
        xform: Xform {
            opacity: 0.5,
            ..Xform::IDENTITY
        },
        ..base.clone()
    };
    let nest = |layers| Layer {
        source: Source::Nested {
            layers,
            width: 64,
            height: 36,
        },
        ..base.clone()
    };
    let mut cases: Vec<(String, Vec<Layer>)> = BlendMode::ALL
        .iter()
        .flat_map(|m| [1.0, 0.5].map(|o| (format!("{m:?} at {o}"), vec![base.clone(), over(*m, o)])))
        .collect();
    cases.push(("adjustment".into(), vec![base.clone(), adjust.clone()]));
    cases.push((
        "adjustment first, twice, then a blend".into(),
        vec![
            adjust.clone(),
            base.clone(),
            adjust.clone(),
            adjust.clone(),
            over(BlendMode::Screen, 0.7),
        ],
    ));
    cases.push((
        "inside a nest".into(),
        vec![nest(vec![base.clone(), adjust.clone(), over(BlendMode::Multiply, 0.5)])],
    ));
    // A picture seen through a turned, half-transparent matte, blended over another; also inside a nest.
    let matted = Layer {
        source: Source::Matted {
            fill: Box::new(over(BlendMode::Normal, 0.8)),
            matte: Some(Box::new(Layer {
                xform: Xform {
                    scale: 0.5,
                    rotation: 30.0,
                    opacity: 0.6,
                    ..Xform::IDENTITY
                },
                ..base.clone()
            })),
            mode: yarumi_timeline::MatteMode::LumaInverted,
        },
        blend: BlendMode::Screen,
        ..Layer::matte([0; 4])
    };
    // On a transparent canvas: nothing opaque below, so every mode meets clear and half-clear pixels.
    for m in BlendMode::ALL {
        let small = |x: f32, layer: Layer| Layer {
            xform: Xform {
                x,
                scale: 0.6,
                ..layer.xform
            },
            ..layer
        };
        let layers = vec![small(-0.15, over(BlendMode::Normal, 0.6)), small(0.15, over(m, 0.7))];
        cases.push((
            format!("{m:?} in a clear nest"),
            vec![base.clone(), nest(layers.clone())],
        ));
        if m == BlendMode::Normal {
            let layers = [layers, vec![adjust.clone()]].concat();
            cases.push(("adjustment in a clear nest".into(), vec![base.clone(), nest(layers)]));
        }
    }
    cases.push(("matted".into(), vec![base.clone(), matted.clone()]));
    cases.push(("matted in a nest".into(), vec![base.clone(), nest(vec![matted])]));
    for (name, layers) in cases {
        let (cpu, e1) = render(&layers, &mut Checker, 64, 36);
        let (gpu_px, e2) = gpu.render(&layers, &mut Checker, 64, 36, false).unwrap();
        assert!(e1.is_empty() && e2.is_empty(), "{name}: {e1:?} {e2:?}");
        let worst = cpu.iter().zip(&gpu_px).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        eprintln!("{name}: worst {worst}");
        assert!(worst <= 4, "{name}: GPU and CPU differ by up to {worst}");
    }
}

/// Every pattern is the same picture on both paths, plain, turned and hard-edged.
#[test]
fn gpu_patterns_match_cpu() {
    use yarumi_compositor::PatternLook;
    use yarumi_timeline::{Pattern, PatternKind};
    let mut gpu = match GpuCompositor::new() {
        Ok(g) => g,
        Err(e) => return eprintln!("SKIPPED: {e}"),
    };
    for kind in PatternKind::ALL {
        for (size, angle, shift, soft) in [(0.4, 0.0, 0.0, 1.0), (0.23, 33.0, 5.37, 0.3), (1.7, -120.0, -0.6, 0.0)] {
            let look = PatternLook {
                pattern: Pattern {
                    kind,
                    from: [250, 40, 10, 255],
                    to: [20, 90, 240, 60],
                    detail: 5,
                    seed: 77,
                },
                size,
                angle,
                shift,
                soft,
                bands: std::array::from_fn(|i| ((i * 7) % 16) as f32 / 15.0),
            };
            let layers = [Layer {
                source: Source::Pattern(look),
                ..Layer::matte([0; 4])
            }];
            let (cpu, _) = render(&layers, &mut Gradient, 160, 90);
            let (got, errors) = gpu.render(&layers, &mut Gradient, 160, 90, false).unwrap();
            assert!(errors.is_empty(), "{errors:?}");
            // Rounding may put single pixels on the other side of a hard edge.
            let off = cpu.iter().zip(&got).filter(|(a, b)| a.abs_diff(**b) > 3).count();
            assert!(
                off * 500 < cpu.len(),
                "{kind:?} at size {size}: {off} of {} values differ",
                cpu.len()
            );
        }
    }
}

fn with_shader(code: &str) -> Layer {
    let (e, _) = yarumi_compositor::shader::parse("test", code).unwrap();
    Layer {
        shaders: vec![yarumi_compositor::shader::ShaderPass {
            name: e.name.clone(),
            code: e.shader.clone(),
            params: e.values(0),
            time: 0.4,
        }],
        ..Layer::media("g", Rational::ZERO)
    }
}

/// Custom shaders get the picture, their parameters, the size and the time; endless loops end; and code that
/// does not compile leaves the picture as it was.
#[test]
fn gpu_runs_custom_shaders() {
    let mut gpu = match GpuCompositor::new() {
        Ok(g) => g,
        Err(e) => return eprintln!("SKIPPED: {e}"),
    };
    let mut draw = |layers: &[Layer]| gpu.render(layers, &mut Gradient, 64, 36, false).unwrap();
    let (plain, _) = draw(&[Layer::media("g", Rational::ZERO)]);
    let head = "// @name T\n// @param a 0 1 0.25 A\n// @param b 0 1 0.5 B\n\
                fn effect(uv: vec2f, colour: vec4f) -> vec4f {";
    let (px, errors) = draw(&[with_shader(&format!("{head} return pick(uv); }}"))]);
    assert!(errors.is_empty(), "{errors:?}");
    assert!(px.iter().zip(&plain).all(|(a, b)| a.abs_diff(*b) <= 1));
    let (px, _) = draw(&[with_shader(&format!(
        "{head} return vec4f(p.a, p.b, time, size.x / 128.0); }}"
    ))]);
    // Half transparent over black.
    assert!(
        px[0].abs_diff(32) < 2 && px[1].abs_diff(64) < 2 && px[2].abs_diff(51) < 2,
        "{:?}",
        &px[..4]
    );
    let endless = format!("{head} var x = 0.0; while true {{ x += 0.001; }} return vec4f(x, 0.0, 0.0, 1.0); }}");
    let (px, errors) = draw(&[with_shader(&endless)]);
    assert!(errors.is_empty() && px[0] == 255, "{errors:?} {}", px[0]);
    let mut broken = with_shader(&format!("{head} return colour; }}"));
    broken.shaders[0].code = "fn effect(".into();
    let (px, errors) = draw(&[broken]);
    assert!(errors.len() == 1 && errors[0].contains("T is left out"), "{errors:?}");
    assert!(px.iter().zip(&plain).all(|(a, b)| a.abs_diff(*b) <= 1));
    // On a solid it draws a picture of its own; on an adjustment layer it changes everything below.
    let negative = with_shader(&format!(
        "{head} return vec4f(vec3f(1.0) - colour.rgb, 1.0) * vec4f(uv.x, 1.0, 1.0, 1.0); }}"
    ));
    let solid = Layer {
        source: Source::Matte([0, 0, 0, 255]),
        ..negative.clone()
    };
    let (px, _) = draw(&[solid]);
    assert!(px[0] < 5 && px[63 * 4] > 250 && px[1] == 255);
    let over = Layer {
        source: Source::Adjustment,
        ..negative
    };
    let (px, _) = draw(&[Layer::matte([255, 255, 0, 255]), over]);
    assert_eq!(px[..4], [0, 0, 255, 255]);
    // Without a GPU the clip stays and the reason is reported.
    let (_, errors) = render(
        &[with_shader(&format!("{head} return colour; }}"))],
        &mut Gradient,
        64,
        36,
    );
    assert!(errors[0].contains("need a GPU"));
}

/// A picture used again is made once, also where it is placed elsewhere, and is made anew for the next frame.
#[test]
fn gpu_makes_a_picture_once_a_frame() {
    struct Counted(usize, Gradient);
    impl FrameSource for Counted {
        fn frame(&mut self, p: &std::path::Path, t: Rational, w: u32, h: u32) -> Result<VideoFrame, String> {
            self.0 += 1;
            self.1.frame(p, t, w, h)
        }
    }
    let mut gpu = match GpuCompositor::new() {
        Ok(g) => g,
        Err(e) => return eprintln!("SKIPPED: {e}"),
    };
    let one = Layer::media("g", Rational::ZERO);
    let mut moved = one.clone();
    moved.xform.x = 0.25;
    moved.blend = yarumi_timeline::BlendMode::Add;
    let blurred = Layer {
        blur: 0.05,
        ..moved.clone()
    };
    let layers = [one, moved, blurred];
    let mut source = Counted(0, Gradient);
    let (first, _) = gpu.render(&layers, &mut source, 64, 36, false).unwrap();
    // The blurred one is another picture.
    assert_eq!(source.0, 2);
    let (again, _) = gpu.render(&layers, &mut source, 64, 36, false).unwrap();
    assert_eq!((source.0, first == again), (4, true));
    let (cpu, _) = render(&layers, &mut Gradient, 64, 36);
    assert!(first.iter().zip(&cpu).all(|(a, b)| a.abs_diff(*b) <= 3));
}

/// Every shader that ships compiles on this GPU and changes the picture.
#[test]
fn shipped_shaders_work() {
    let mut gpu = match GpuCompositor::new() {
        Ok(g) => g,
        Err(e) => return eprintln!("SKIPPED: {e}"),
    };
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/shaders");
    let (plain, _) = gpu
        .render(&[Layer::media("g", Rational::ZERO)], &mut Checker, 320, 180, false)
        .unwrap();
    let mut n = 0;
    for f in std::fs::read_dir(&dir).unwrap() {
        let path = f.unwrap().path();
        let layer = with_shader(&std::fs::read_to_string(&path).unwrap());
        let (px, errors) = gpu.render(&[layer], &mut Checker, 320, 180, false).unwrap();
        assert!(errors.is_empty(), "{path:?}: {errors:?}");
        let change = px.iter().zip(&plain).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / px.len() as f64;
        // One flat colour is sorted already.
        let sorts = path.ends_with("pixel-sort.wgsl");
        assert!(sorts || change > 1.0, "{path:?} changes the picture by {change}");
        n += 1;
    }
    assert_eq!(n, 21);

    // Sorting moves pixels within their line and invents none.
    let code = std::fs::read_to_string(dir.join("pixel-sort.wgsl")).unwrap();
    let layer = with_shader(
        &code
            .replace("above 0 1 0.35", "above 0 1 0")
            .replace("0.12 0.08", "0.12 0.12"),
    );
    let (plain, _) = gpu
        .render(&[Layer::media("g", Rational::ZERO)], &mut Noise, 1920, 8, false)
        .unwrap();
    let (sorted, _) = gpu.render(&[layer], &mut Noise, 1920, 8, false).unwrap();
    assert_ne!(sorted, plain);
    for (a, b) in sorted.chunks(1920 * 4).zip(plain.chunks(1920 * 4)) {
        let pixels = |line: &[u8]| {
            let mut v: Vec<[u8; 4]> = line.chunks(4).map(|p| p.try_into().unwrap()).collect();
            v.sort();
            v
        };
        assert_eq!(pixels(a), pixels(b));
        // Darkest first within each of the at most ten pieces of a line.
        let falls = a
            .chunks(4)
            .zip(a.chunks(4).skip(1))
            .filter(|(p, q)| p[0].saturating_sub(q[0]) > 1);
        assert!(falls.count() <= 9);
    }
}

/// Preview, multicam grid and export each have a GPU device of their own, and none may lose a picture.
#[test]
fn gpu_devices_at_work_together_lose_nothing() {
    let threads: Vec<_> = (0..4)
        .map(|_| {
            std::thread::spawn(|| {
                let Ok(mut gpu) = GpuCompositor::new() else { return };
                let inner = vec![Layer::matte([200, 90, 30, 255])];
                let nest = Source::Nested {
                    layers: inner,
                    width: 160,
                    height: 90,
                };
                let layers = [Layer {
                    source: nest,
                    ..Layer::matte([0; 4])
                }];
                let mut pool = yarumi_compositor::DecoderPool::new(1);
                for frame in 0..600 {
                    let (px, _) = gpu.render(&layers, &mut pool, 160, 90, false).unwrap();
                    assert!(px[0] > 150, "frame {frame} is blank: {:?}", &px[..4]);
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
}

/// Particles are the same picture on both paths: every look and colouring, flat and in space, and from a layer.
#[test]
fn gpu_particles_match_cpu() {
    use yarumi_core::{AssetId, FrameRate};
    use yarumi_project::{Asset, AssetSource, Project};
    use yarumi_timeline::{Clip, Colours, Emitter, Look, Mask, MaskShape, Particles, Prop, Sequence};
    let mut gpu = match GpuCompositor::new() {
        Ok(g) => g,
        Err(e) => return eprintln!("SKIPPED: {e}"),
    };
    let sources = [
        AssetSource::Particles {},
        AssetSource::ColorMatte {
            rgba: [250, 180, 20, 255],
        },
    ];
    let assets = sources.map(|source| Asset {
        id: AssetId::new(),
        name: "a".into(),
        source,
    });
    let mut seq = Sequence::new("s", FrameRate::new(30, 1).unwrap(), 640, 360);
    let mut p = Clip::new(assets[0].id, "p", 0, 90, None);
    let mut shape = Clip::new(assets[1].id, "shape", 0, 90, None);
    shape.mask = Some(Mask {
        shape: MaskShape::Ellipse,
        x: 30.0,
        y: 50.0,
        width: 25.0,
        height: 40.0,
        feather: 2.0,
        invert: false,
    });
    p.params.get_mut(Prop::Gravity).value = 200.0;
    p.params.get_mut(Prop::Turbulence).value = 60.0;
    p.params.get_mut(Prop::Spin).value = 90.0;
    p.params.get_mut(Prop::DotSize).value = 40.0;
    p.params.get_mut(Prop::Turn).value = 30.0;
    for (i, look) in Look::ALL.into_iter().enumerate() {
        p.particles = Particles {
            emitter: Emitter::ALL[i.min(4)],
            from: Some(shape.id),
            look,
            sprite: Some(shape.id),
            colours: Colours::ALL[i % 3],
            start: [255, 200, 90, 255],
            end: [90, 40, 255, 120],
            add: i % 2 == 1,
            ..Particles::default()
        };
        p.layer.space = i > 2;
        p.params.get_mut(Prop::Streak).value = if i % 3 == 1 { 0.1 } else { 0.0 };
        // The shape itself is hidden; the particles still find it.
        seq.tracks[0].clips = vec![shape.clone()];
        seq.tracks[0].hidden = true;
        seq.tracks[1].clips = vec![p.clone()];
        let project = Project {
            assets: assets.to_vec(),
            sequences: vec![seq.clone()],
            ..Project::new("p")
        };
        let layers = yarumi_compositor::plan(&project, &seq, 45);
        let (cpu, errors) = render(&layers, &mut Gradient, 320, 180);
        assert!(errors.is_empty(), "{errors:?}");
        let (got, errors) = gpu.render(&layers, &mut Gradient, 320, 180, false).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        let lit = cpu.as_chunks::<4>().0.iter().filter(|p| p[0] > 20).count();
        assert!(lit > 200, "{look:?} shows only {lit} pixels");
        let off = cpu.iter().zip(&got).filter(|(a, b)| a.abs_diff(**b) > 4).count();
        eprintln!("{look:?}: {lit} lit, {off} off");
        assert!(off * 500 < cpu.len(), "{look:?}: {off} of {} values differ", cpu.len());
    }
}

/// A picture bent by puppet pins, flat, turned and in space.
#[test]
fn gpu_puppets_match_cpu() {
    use yarumi_core::{AssetId, FrameRate};
    use yarumi_project::{Asset, AssetSource, Project};
    use yarumi_timeline::{Clip, Mask, MaskShape, PatternKind, Prop, Puppet, Sequence};
    let mut gpu = match GpuCompositor::new() {
        Ok(g) => g,
        Err(e) => return eprintln!("SKIPPED: {e}"),
    };
    let asset = Asset {
        id: AssetId::new(),
        name: "a".into(),
        source: AssetSource::Pattern {},
    };
    let mut c = Clip::new(asset.id, "p", 0, 90, None);
    c.pattern.kind = PatternKind::Checker;
    c.pattern.to = [250, 180, 20, 255];
    c.params.get_mut(Prop::PatternSoft).value = 40.0;
    c.mask = Some(Mask {
        shape: MaskShape::Rectangle,
        x: 50.0,
        y: 50.0,
        width: 70.0,
        height: 40.0,
        feather: 4.0,
        invert: false,
    });
    let mut p = Puppet::default();
    for at in [[0.2, 0.5], [0.5, 0.5], [0.8, 0.5]] {
        p.add(at, 16.0 / 9.0).unwrap();
    }
    p.pins[1].turns = true;
    p.edit(0, |k| {
        k.at = vec![[0.25, 0.75], [0.5, 0.4], [1.1, 0.7]];
        k.turn[1] = 40.0;
    });
    c.puppet = Some(p);
    for (space, scale, rotation) in [(false, 100.0, 0.0), (false, 140.0, 25.0), (true, 100.0, 10.0)] {
        c.layer.space = space;
        c.params.get_mut(Prop::Scale).value = scale;
        c.params.get_mut(Prop::Rotation).value = rotation;
        let mut seq = Sequence::composition("s", FrameRate::new(30, 1).unwrap(), 640, 360, 90);
        seq.push_track(yarumi_timeline::TrackKind::Video);
        seq.tracks[0].clips = vec![c.clone()];
        let project = Project {
            assets: vec![asset.clone()],
            sequences: vec![seq.clone()],
            ..Project::new("p")
        };
        let layers = yarumi_compositor::plan(&project, &seq, 0);
        let (cpu, errors) = render(&layers, &mut Gradient, 320, 180);
        assert!(errors.is_empty(), "{errors:?}");
        let (got, errors) = gpu.render(&layers, &mut Gradient, 320, 180, false).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        let lit = cpu.as_chunks::<4>().0.iter().filter(|p| p[0] > 20).count();
        assert!(lit > 5000, "only {lit} pixels are drawn");
        // Rounding may put single pixels on the other side of the edge of a triangle.
        let off = cpu.iter().zip(&got).filter(|(a, b)| a.abs_diff(**b) > 4).count();
        eprintln!("in space {space}, scale {scale}: {lit} lit, {off} off");
        assert!(off * 500 < cpu.len(), "{off} of {} values differ", cpu.len());
    }
}

/// Motion blur and time effects, flat and in space, on something with an effect.
#[test]
fn gpu_moments_match_cpu() {
    use yarumi_core::{AssetId, FrameRate};
    use yarumi_project::{Asset, AssetSource, Project};
    use yarumi_timeline::{Clip, Interp, Key, PatternKind, Prop, Sequence, TimeFx, TimeKind, TrackKind};
    let mut gpu = match GpuCompositor::new() {
        Ok(g) => g,
        Err(e) => return eprintln!("SKIPPED: {e}"),
    };
    let asset = Asset {
        id: AssetId::new(),
        name: "a".into(),
        source: AssetSource::Pattern {},
    };
    let mut c = Clip::new(asset.id, "p", 0, 90, None);
    c.pattern.kind = PatternKind::Checker;
    c.pattern.to = [250, 180, 20, 100];
    let key = |frame, value| Key {
        frame,
        value,
        interp: Interp::Linear,
    };
    c.params.get_mut(Prop::PosX).keys = vec![key(0, -300.0), key(20, 300.0)];
    c.params.get_mut(Prop::Rotation).keys = vec![key(0, 0.0), key(20, 160.0)];
    c.params.get_mut(Prop::Scale).keys = vec![key(0, 40.0), key(20, 90.0)];
    c.params.get_mut(Prop::Blur).value = 6.0;
    let mut guide = Clip::new(asset.id, "g", 0, 90, None);
    guide.params.get_mut(Prop::PatternSoft).value = 100.0;
    let fx = |kind| {
        Some(TimeFx {
            count: 3,
            by: Some(guide.id),
            ..TimeFx::new(kind)
        })
    };
    let cases = [
        (true, None, false),
        (true, None, true),
        (false, fx(TimeKind::Echo), false),
        (true, fx(TimeKind::Average), false),
        (false, fx(TimeKind::Denoise), false),
        (false, fx(TimeKind::Displace), false),
    ];
    for (blur, time, space) in cases {
        let mut c = c.clone();
        (c.layer.motion_blur, c.layer.time, c.layer.space) = (blur, time, space);
        let mut seq = Sequence::composition("s", FrameRate::new(30, 1).unwrap(), 640, 360, 90);
        seq.push_track(TrackKind::Video);
        seq.push_track(TrackKind::Video);
        seq.tracks[0].clips = vec![guide.clone()];
        seq.tracks[0].hidden = true;
        seq.tracks[1].clips = vec![c];
        let project = Project {
            assets: vec![asset.clone()],
            sequences: vec![seq.clone()],
            ..Project::new("p")
        };
        let layers = yarumi_compositor::plan(&project, &seq, 9);
        let (cpu, errors) = render(&layers, &mut Gradient, 320, 180);
        assert!(errors.is_empty(), "{errors:?}");
        let (got, errors) = gpu.render(&layers, &mut Gradient, 320, 180, false).unwrap();
        assert!(errors.is_empty(), "{errors:?}");
        let lit = cpu.as_chunks::<4>().0.iter().filter(|p| p[0] > 20).count();
        assert!(lit > 3000, "only {lit} pixels are drawn");
        let off = cpu.iter().zip(&got).filter(|(a, b)| a.abs_diff(**b) > 4).count();
        eprintln!(
            "blur {blur}, {:?}, in space {space}: {lit} lit, {off} off",
            time.map(|t| t.kind)
        );
        assert!(off * 200 < cpu.len(), "{off} of {} values differ", cpu.len());
    }
}

#[test]
fn gpu_keeps_transparency_like_the_cpu() {
    let mut gpu = match GpuCompositor::new() {
        Ok(g) => g,
        Err(e) => return eprintln!("SKIPPED: {e}"),
    };
    let mut low = Layer::matte([220, 40, 10, 255]);
    (low.xform.scale, low.xform.opacity, low.xform.rotation) = (0.6, 0.5, 20.0);
    let mut high = Layer::matte([20, 200, 90, 160]);
    (high.xform.scale, high.xform.x, high.blend) = (0.4, 200.0, yarumi_timeline::BlendMode::Screen);
    let layers = [low, high];
    let (cpu, _) = yarumi_compositor::render_clear(&layers, &mut Checker, 320, 180);
    let (got, errors) = gpu.render(&layers, &mut Checker, 320, 180, true).unwrap();
    assert!(errors.is_empty());
    let alphas: std::collections::BTreeSet<u8> = cpu.iter().skip(3).step_by(4).copied().collect();
    assert!(alphas.contains(&0) && alphas.contains(&128), "{alphas:?}");
    let off = cpu.iter().zip(&got).filter(|(a, b)| a.abs_diff(**b) > 4).count();
    assert!(off * 200 < cpu.len(), "{off} of {} values differ", cpu.len());
}

/// Both compositors cut off the same, from media-like pictures that are turned, and after as many masks as a clip can have.
#[test]
fn crops_are_the_same_on_both() {
    use yarumi_core::{AssetId, FrameRate};
    use yarumi_project::{Asset, AssetSource, Project};
    use yarumi_timeline::{Clip, Mask, MaskShape, MaskStack, Prop, Sequence};
    let asset = Asset {
        id: AssetId::new(),
        name: "a".into(),
        source: AssetSource::ColorMatte {
            rgba: [250, 180, 20, 255],
        },
    };
    let draw = |c: &Clip| {
        let mut seq = Sequence::new("s", FrameRate::new(30, 1).unwrap(), 640, 360);
        seq.tracks[0].clips = vec![c.clone()];
        let project = Project {
            assets: vec![asset.clone()],
            ..Project::new("p")
        };
        yarumi_compositor::plan(&project, &seq, 0)
    };
    let mut c = Clip::new(asset.id, "p", 0, 90, None);
    let whole = render(&draw(&c), &mut Gradient, 640, 360).0;
    for (p, v) in Prop::CROP.into_iter().zip([25.0, 50.0, 0.0, 10.0]) {
        c.params.get_mut(p).value = v;
    }
    let px = |b: &[u8], x: usize, y: usize| b[(y * 640 + x) * 4];
    let cut = render(&draw(&c), &mut Gradient, 640, 360).0;
    let seen = [
        (158, 200),
        (162, 200),
        (300, 178),
        (300, 182),
        (639, 200),
        (300, 322),
        (300, 326),
    ];
    let lit = seen.map(|(x, y)| px(&cut, x, y) > 100);
    assert_eq!(lit, [false, true, false, true, true, true, false]);
    assert_eq!(
        px(&cut, 639, 200),
        px(&whole, 639, 200),
        "an edge that is not cut stays"
    );
    let mut gpu = match GpuCompositor::new() {
        Ok(g) => g,
        Err(e) => return eprintln!("SKIPPED: {e}"),
    };
    let mut turned = c.clone();
    turned.params.get_mut(Prop::Rotation).value = 20.0;
    turned.params.get_mut(Prop::Scale).value = 70.0;
    let mut masked = turned.clone();
    let whole_mask = Mask {
        width: 200.0,
        height: 200.0,
        ..Mask::new(MaskShape::Rectangle)
    };
    masked.mask = Some(whole_mask);
    let mut all = c.clone();
    for p in Prop::CROP {
        all.params.get_mut(p).value = 100.0;
    }
    for (what, c) in [("plain", &c), ("turned", &turned), ("masked", &masked), ("all", &all)] {
        let mut layers = draw(c);
        if what == "masked" {
            let spare = MaskStack::MAX - 1;
            let more = &mut layers[0].more_masks;
            more.splice(0..0, vec![(yarumi_timeline::MaskOp::Intersect, whole_mask); spare]);
            assert_eq!(more.len(), MaskStack::MAX);
        }
        let (cpu, _) = render(&layers, &mut Gradient, 640, 360);
        let (got, _) = gpu.render(&layers, &mut Gradient, 640, 360, false).unwrap();
        let worst = cpu.iter().zip(&got).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(worst <= 4, "{what}: {worst} apart");
        let lit = cpu.as_chunks::<4>().0.iter().filter(|p| p[0] > 100).count();
        assert_eq!(lit == 0, what == "all", "{what}: {lit} lit");
    }
}
