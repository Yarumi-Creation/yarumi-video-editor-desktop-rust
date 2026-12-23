//! Playback of a real file, decoding included: how long each frame takes at every preview size, against the
//! time it is shown for. Run with
//! `cargo run --release -p yarumi-compositor --example playback -- <video file>`; numbers go to
//! docs/BENCHMARKS.md.

use std::time::Instant;
use yarumi_compositor::{Compositor, DecoderPool, Layer, Xform};
use yarumi_core::Rational;

const FRAMES: i64 = 120;

fn main() {
    let path = std::env::args_os()
        .nth(1)
        .map(std::path::PathBuf::from)
        .expect("usage: playback <video file>");
    let info = yarumi_media::probe(&path).expect("read the file");
    let video = info.video.expect("a video stream");
    let fps = video.frame_rate.map_or(30.0, |r| r.to_f64());
    let lut = std::env::temp_dir().join(format!("yarumi-playback-{}.cube", std::process::id()));
    let mut cube = String::from("LUT_3D_SIZE 65\n");
    for i in 0..65 * 65 * 65 {
        let v = |c: i32| (c as f32 / 64.0).powf(0.8);
        cube += &format!("{} {} {}\n", v(i % 65), v(i / 65 % 65), v(i / 4225));
    }
    std::fs::write(&lut, cube).expect("write the LUT");

    let small = |l: Layer, i: i32| Layer {
        xform: Xform {
            scale: 0.5,
            x: 0.1 * i as f32,
            ..Xform::IDENTITY
        },
        ..l
    };
    type Build<'a> = Box<dyn Fn(Rational) -> Vec<Layer> + 'a>;
    let one = |t| Layer::media(&path, t);
    let cases: Vec<(&str, Build)> = vec![
        ("one layer", Box::new(|t| vec![one(t)])),
        (
            "65³ LUT",
            Box::new(|t| {
                vec![Layer {
                    lut: Some(lut.clone()),
                    ..one(t)
                }]
            }),
        ),
        (
            "blur + sharpen",
            Box::new(|t| {
                vec![Layer {
                    blur: 0.01,
                    sharpen: 1.0,
                    ..one(t)
                }]
            }),
        ),
        (
            "4 layers of the same file",
            Box::new(|t| vec![one(t), small(one(t), 0), small(one(t), 1), small(one(t), 2)]),
        ),
    ];
    let mut comp = Compositor::new();
    println!("{} · {fps:.0} fps, {:.1} ms per frame\n", comp.describe(), 1000.0 / fps);
    println!(
        "| {}×{} source | size | median ms | 95th percentile ms | late frames |",
        video.width, video.height
    );
    println!("|---|---|---:|---:|---:|");
    for (name, layers) in &cases {
        for (size, div) in [("Full", 1), ("1/2", 2), ("1/4", 4)] {
            let (w, h) = ((video.width / div) & !1, (video.height / div) & !1);
            let mut pool = DecoderPool::new(8);
            let mut ms: Vec<f64> = (0..FRAMES)
                .map(|f| {
                    let time = Rational::new((f as f64 / fps * 1e6) as i64, 1_000_000).expect("non-zero");
                    let t = Instant::now();
                    let (_, errors) = comp.render(&layers(time), &mut pool, w, h);
                    assert!(errors.is_empty(), "{errors:?}");
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .skip(10) // opening the file
                .collect();
            let late = ms.iter().filter(|m| **m > 1000.0 / fps).count();
            ms.sort_by(f64::total_cmp);
            println!(
                "| {name} | {size} | {:.1} | {:.1} | {late} of {} |",
                ms[ms.len() / 2],
                ms[ms.len() * 95 / 100],
                ms.len()
            );
        }
    }
    let _ = std::fs::remove_file(&lut);
}
