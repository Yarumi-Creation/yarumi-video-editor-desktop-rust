//! Decodes synthetic media generated with the ffmpeg CLI. When the CLI is missing these tests print
//! "SKIPPED" and return early; they are never reported as having verified anything in that case.

use std::path::{Path, PathBuf};
use std::process::Command;
use yarumi_core::Rational;
use yarumi_media::{AudioDecoder, VideoDecoder, probe};

fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("yarumi-media-tests-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ffmpeg(args: &[&str]) -> bool {
    match Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .status()
    {
        Ok(s) => s.success(),
        Err(_) => false,
    }
}

/// 1 s red then 1 s blue at 25 fps (keyframe every 10 frames) with a 1 kHz stereo tone.
fn red_blue() -> Option<PathBuf> {
    static MEDIA: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    MEDIA.get_or_init(make_red_blue).clone()
}

fn make_red_blue() -> Option<PathBuf> {
    let p = dir().join("red_blue.mp4");
    let ok = ffmpeg(&[
        "-filter_complex",
        "color=red:s=64x48:r=25:d=1[a];color=blue:s=64x48:r=25:d=1[b];[a][b]concat=n=2:v=1:a=0[v];sine=f=1000:sample_rate=44100:d=2,pan=stereo|c0=c0|c1=c0[s]",
        "-map",
        "[v]",
        "-map",
        "[s]",
        "-c:v",
        "libx264",
        "-g",
        "10",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        p.to_str().unwrap(),
    ]);
    if ok {
        Some(p)
    } else {
        eprintln!("SKIPPED: ffmpeg CLI not available to generate test media");
        None
    }
}

fn center_rgb(f: &yarumi_media::VideoFrame) -> [u8; 3] {
    let i = ((f.height / 2 * f.width + f.width / 2) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
}

fn is_red(c: [u8; 3]) -> bool {
    c[0] > 200 && c[1] < 60 && c[2] < 60
}
fn is_blue(c: [u8; 3]) -> bool {
    c[2] > 200 && c[0] < 60 && c[1] < 60
}

fn secs(n: i64, d: i64) -> Rational {
    Rational::new(n, d).unwrap()
}

#[test]
fn probes_streams() {
    let Some(p) = red_blue() else { return };
    let info = probe(&p).unwrap();
    let v = info.video.as_ref().unwrap();
    assert_eq!((v.width, v.height, v.still), (64, 48, false));
    assert_eq!(v.frame_rate.unwrap().0, Rational::integer(25));
    let a = info.audio.as_ref().unwrap();
    assert_eq!((a.sample_rate, a.channels), (44100, 2));
    let d = info.duration.unwrap().to_f64();
    assert!((1.9..2.2).contains(&d), "duration {d}");
    assert!(info.summary().contains("h264 64×48"));
}

#[test]
fn video_frames_are_frame_accurate_with_seeks() {
    let Some(p) = red_blue() else { return };
    let mut dec = VideoDecoder::open(&p).unwrap();
    let f = dec.frame_at(secs(1, 2), 1920, 1080).unwrap();
    assert_eq!((f.width, f.height), (1440, 1080), "fits the box, aspect preserved");
    assert!(is_red(center_rgb(&f)), "{:?}", center_rgb(&f));
    // Exactly on a frame boundary vs just before it.
    assert_eq!(dec.frame_at(secs(13, 25), 64, 48).unwrap().time, secs(13, 25));
    assert_eq!(dec.frame_at(secs(129, 250), 64, 48).unwrap().time, secs(12, 25));
    let f = dec.frame_at(secs(3, 2), 64, 48).unwrap();
    assert!(is_blue(center_rgb(&f)));
    // Backward seek.
    let f = dec.frame_at(secs(1, 5), 64, 48).unwrap();
    assert!(is_red(center_rgb(&f)));
    assert_eq!(f.time, secs(1, 5));
    // Last frame of red / first of blue.
    assert!(is_red(center_rgb(&dec.frame_at(secs(24, 25), 64, 48).unwrap())));
    assert!(is_blue(center_rgb(&dec.frame_at(secs(25, 25), 64, 48).unwrap())));
    // Frame blending asks for pairs: the frame before the current one comes back without a seek.
    let f = dec.frame_at(secs(24, 25), 64, 48).unwrap();
    assert!(is_red(center_rgb(&f)));
    assert_eq!(f.time, secs(24, 25));
    assert_eq!(dec.frame_at(secs(25, 25), 64, 48).unwrap().time, secs(25, 25));
    // Past the end holds the last frame.
    let f = dec.frame_at(secs(10, 1), 32, 24).unwrap();
    assert!(is_blue(center_rgb(&f)));
    assert_eq!((f.width, f.height), (32, 24));
}

#[test]
fn audio_reads_are_contiguous_and_seekable() {
    let Some(p) = red_blue() else { return };
    let mut dec = AudioDecoder::open(&p, 48_000).unwrap();
    let rms = |s: &[f32]| (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt();
    let a = dec.read(4800, 4800).unwrap();
    assert_eq!(a.len(), 9600);
    assert!((0.05..0.15).contains(&rms(&a)), "rms {}", rms(&a));
    let b = dec.read(9600, 4800).unwrap(); // sequential, no seek
    assert!((0.05..0.15).contains(&rms(&b)));
    let c = dec.read(72_000, 4800).unwrap(); // jump to 1.5 s
    assert!((0.05..0.15).contains(&rms(&c)));
    let d = dec.read(10 * 48_000, 4800).unwrap(); // past end
    assert_eq!(rms(&d), 0.0);
    let e = dec.read(0, 480).unwrap(); // backwards
    assert_eq!(e.len(), 960);
}

#[test]
fn still_images_and_bad_files() {
    let d = dir();
    let png = d.join("still.png");
    if !ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=green:s=40x30",
        "-frames:v",
        "1",
        png.to_str().unwrap(),
    ]) {
        eprintln!("SKIPPED: ffmpeg CLI not available");
        return;
    }
    let info = probe(&png).unwrap();
    assert!(info.video.as_ref().unwrap().still);
    let f = VideoDecoder::open(&png)
        .unwrap()
        .frame_at(secs(7, 1), 100, 100)
        .unwrap();
    assert_eq!((f.width, f.height), (100, 75));
    let c = center_rgb(&f);
    assert!(c[1] > 100 && c[0] < 40, "{c:?}");

    let junk = d.join("junk.mp4");
    std::fs::write(&junk, b"definitely not a video").unwrap();
    assert!(probe(&junk).is_err());
    assert!(probe(Path::new("Z:/does/not/exist.mov")).is_err());
}

/// A jump to any frame shows that frame, also just before a keyframe that earlier frames follow (open GOP).
#[test]
fn every_frame_is_found_by_seeking() {
    let p = dir().join("seek_160.mp4");
    let make = "-f lavfi -i testsrc2=s=160x90:r=30:d=2 -c:v libx264 -g 20 -bf 3 -x264-params open-gop=1:b-adapt=0 -pix_fmt yuv420p";
    let mut args: Vec<&str> = make.split(' ').collect();
    args.push(p.to_str().unwrap());
    if !ffmpeg(&args) {
        eprintln!("SKIPPED: ffmpeg CLI not available to generate test media");
        return;
    }
    let mut d = VideoDecoder::open_software(&p).unwrap();
    // Backwards, so that each one is a seek.
    for f in (0..60).rev() {
        assert_eq!(d.frame_at(secs(f, 30), 160, 90).unwrap().time, secs(f, 30), "frame {f}");
        d.frame_at(secs(if f < 30 { 59 } else { 0 }, 30), 160, 90).unwrap();
    }
}

/// Hardware decoding gives the same pictures and timing as software decoding, including after seeks.
/// Reports SKIPPED (and verifies nothing about hardware) when no hardware decoder is used here.
#[test]
fn hardware_and_software_decoding_agree() {
    let p = dir().join("hw_640.mp4");
    if !ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=640x360:r=25:d=2",
        "-c:v",
        "libx264",
        "-g",
        "12",
        "-pix_fmt",
        "yuv420p",
        p.to_str().unwrap(),
    ]) {
        eprintln!("SKIPPED: ffmpeg CLI not available to generate test media");
        return;
    }
    let mut hw = VideoDecoder::open(&p).unwrap();
    let mut sw = VideoDecoder::open_software(&p).unwrap();
    // Forward, a backward seek, a far jump, and the last frame.
    for t in [
        secs(0, 1),
        secs(1, 25),
        secs(13, 25),
        secs(3, 25),
        secs(37, 25),
        secs(49, 25),
    ] {
        let (a, b) = (hw.frame_at(t, 640, 360).unwrap(), sw.frame_at(t, 640, 360).unwrap());
        assert_eq!((a.time, a.width, a.height), (b.time, b.width, b.height));
        // Downloaded NV12 is repacked to planar 4:2:0 and converted like software frames. D3D11VA matches
        // byte for byte; VideoToolbox differs at colour edges (mean 1.08 / 255, 2 % of values over 16 on
        // macOS CI), so the picture check allows that while timing above stays exact.
        let diffs: Vec<u8> = a.rgba.iter().zip(&b.rgba).map(|(x, y)| x.abs_diff(*y)).collect();
        let mean = diffs.iter().map(|&d| d as f64).sum::<f64>() / diffs.len() as f64;
        let max = diffs.iter().copied().max().unwrap_or(0);
        let far = diffs.iter().filter(|&&d| d > 16).count() as f64 / diffs.len() as f64;
        assert!(
            mean <= 2.0 && far <= 0.05,
            "pictures differ at {t:?}: mean {mean:.3}, max {max}, {:.3} % over 16",
            far * 100.0
        );
    }
    assert_eq!(sw.hardware(), None);
    match hw.hardware() {
        Some(api) => eprintln!("hardware decoding verified through {api}"),
        None => eprintln!(
            "SKIPPED: no hardware decoder used here ({:?})",
            yarumi_media::hardware_decoding()
        ),
    }
}

#[test]
fn manims_colours_lose_the_alpha_they_were_multiplied_by() {
    let make = |name: &str, comment: &str| {
        let p = dir().join(name);
        let comment = format!("comment={comment}");
        let picture = "color=c=0x804000@0.5:s=64x48:r=5:d=1,format=argb";
        let args = ["-f", "lavfi", "-i", picture, "-c:v", "qtrle", "-metadata", &comment];
        ffmpeg(&[&args[..], &[p.to_str().unwrap()]].concat()).then_some(p)
    };
    let files = [
        make("manim.mov", "Rendered with Manim Community v0.22.1"),
        make("other.mov", "Something else"),
    ];
    let [Some(manim), Some(other)] = files else {
        return eprintln!("SKIPPED: ffmpeg CLI not available to generate test media");
    };
    let first = |p: &Path| {
        VideoDecoder::open(p)
            .unwrap()
            .frame_at(Rational::ZERO, 32, 24)
            .unwrap()
            .rgba[..4]
            .to_vec()
    };
    let near = |a: &[u8], b: [u8; 4]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 2);
    assert!(near(&first(&manim), [255, 128, 0, 128]), "{:?}", first(&manim));
    assert!(near(&first(&other), [128, 64, 0, 128]), "{:?}", first(&other));
}

/// Numbered pictures play as a video at the rate asked for; OpenEXR light is shown as sRGB, with straight alpha.
#[test]
fn numbered_pictures_are_a_video() {
    let d = dir().join("50% [x]");
    std::fs::create_dir_all(&d).unwrap();
    // Twelve pictures from number 7, each a little brighter; the left half is half transparent.
    let graph =
        "color=black:s=64x32:r=24:d=0.5,format=gbrapf32le,geq=r='0.05*(N+1)':g='0.05*(N+1)':b=0:a='if(lt(X,32),0.5,1)'";
    for (ext, codec) in [("exr", "exr"), ("png", "png")] {
        let to = d.join(format!("s.%03d.{ext}"));
        let to = to.to_str().unwrap().replace("50%", "50%%");
        if !ffmpeg(&["-f", "lavfi", "-i", graph, "-c:v", codec, "-start_number", "7", &to]) {
            return eprintln!("SKIPPED: ffmpeg CLI not available");
        }
        let rate = yarumi_core::FrameRate::ntsc(24);
        let n = yarumi_media::Numbered::find(&d.join(format!("s.010.{ext}")), rate).unwrap();
        assert_eq!((n.first, n.last), (7, 18));
        let path = n.path();
        let info = probe(&path).unwrap();
        let v = info.video.unwrap();
        assert_eq!((v.still, v.frame_rate, v.width), (false, Some(rate), 64));
        // Exactly, or the last picture would be missing on the timeline.
        assert_eq!(info.duration, Some(rate.frame_to_seconds(12)));
        // OpenEXR wants light times alpha. ffmpeg 9 writes that, 8.0 the plain light, which is then divided too.
        let halved = ext == "exr" && {
            let stored = std::fs::read(d.join("s.007.exr")).unwrap();
            let twice = [0.025f32.to_le_bytes(); 2].concat();
            stored.windows(8).any(|w| w == twice)
        };
        let mut dec = VideoDecoder::open(&path).unwrap();
        for i in [0, 1, 5, 11, 3] {
            let f = dec.frame_at(rate.frame_to_seconds(i), 64, 32).unwrap();
            let light = 0.05 * (i + 1) as f64;
            let screen = |v: f64| 255.0 * (1.055 * v.powf(1.0 / 2.4) - 0.055);
            let px = |x: usize| &f.rgba[(16 * 64 + x) * 4..][..4];
            let near = |a: u8, b: f64| (a as f64 - b).abs() < 3.0;
            if ext == "exr" {
                assert!(near(px(50)[0], screen(light)), "{i}: {:?}", px(50));
                let seen = if halved { light } else { (light * 2.0).min(1.0) };
                assert!(near(px(10)[0], screen(seen)), "{i}: {:?}", px(10));
            } else {
                assert!(
                    near(px(50)[0], light * 255.0) && near(px(10)[0], light * 255.0),
                    "{i}: {:?}",
                    px(50)
                );
            }
            assert!(near(px(10)[3], 127.5) && px(50)[3] == 255);
            // Smaller, which goes through the scaler.
            let half = dec.frame_at(rate.frame_to_seconds(i), 32, 16).unwrap();
            assert_eq!(half.width, 32);
            for x in [5, 25] {
                let (small, full) = (&half.rgba[(8 * 32 + x) * 4..][..4], px(2 * x));
                let same = small.iter().zip(full).all(|(a, b)| a.abs_diff(*b) <= 2);
                assert!(same, "{ext} {i}: {small:?} instead of {full:?}");
            }
        }
    }
    std::fs::remove_file(d.join("s.009.png")).unwrap();
    let gap = d.join("s.[007-018@24].png");
    assert!(probe(&gap).is_err() && !yarumi_media::present(&gap));
}

/// Range and matrix come from the file, with and without the graphics card's decoder.
#[test]
fn colours_follow_the_files_labels() {
    for (label, matrix, range) in [
        ("bt709", "bt709", "pc"),
        ("bt709", "bt709", "tv"),
        ("smpte170m", "bt601", "pc"),
    ] {
        let p = dir().join(format!("label-{label}-{range}.mp4"));
        let ok = ffmpeg(&[
            "-f",
            "lavfi",
            "-i",
            "color=0x1EA046:s=640x360:r=25:d=0.4,format=rgb24",
            "-vf",
            &format!("scale=out_color_matrix={matrix}:out_range={range},format=yuv420p"),
            "-c:v",
            "libx264",
            "-color_range",
            range,
            "-colorspace",
            label,
            &p.to_string_lossy(),
        ]);
        if !ok {
            return eprintln!("SKIPPED: ffmpeg CLI not available");
        }
        for mut d in [
            VideoDecoder::open(&p).unwrap(),
            VideoDecoder::open_software(&p).unwrap(),
        ] {
            let px = d.frame_at(Rational::ZERO, 640, 360).unwrap().rgba;
            let near = px[..3].iter().zip([30u8, 160, 70]).all(|(a, b)| a.abs_diff(b) <= 5);
            assert!(near, "{label} {range} through {:?}: {:?}", d.hardware(), &px[..3]);
        }
    }
}
