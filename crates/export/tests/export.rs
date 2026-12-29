//! Exports a real sequence and checks the file with ffprobe and our own decoders. Prints SKIPPED and
//! returns when the ffmpeg CLI (used to make source media and probe output) is missing.

use std::path::PathBuf;
use std::process::Command;
use yarumi_core::{AssetId, FrameRate, Rational};
use yarumi_export::{ExportError, Kind, Settings, encoders, export};
use yarumi_media::{AudioDecoder, VideoDecoder};
use yarumi_project::{Asset, AssetSource, Project};
use yarumi_timeline::{Clip, Sequence, TrackKind};

fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("yarumi-export-tests-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// 1 s red then 1 s blue, 160x120 at 25 fps, with a stereo 1 kHz tone. Made once: the tests run in
/// parallel and would otherwise read each other's half-written copy.
fn source() -> Option<PathBuf> {
    static SOURCE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    SOURCE.get_or_init(make_source).clone()
}

fn make_source() -> Option<PathBuf> {
    let p = dir().join("src.mp4");
    let ok = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-filter_complex"])
        .arg("color=red:s=160x120:r=25:d=1[a];color=blue:s=160x120:r=25:d=1[b];[a][b]concat=n=2:v=1:a=0[v];sine=f=1000:sample_rate=48000:d=2,pan=stereo|c0=c0|c1=c0[s]")
        .args(["-map", "[v]", "-map", "[s]", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"])
        .arg(&p)
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        Some(p)
    } else {
        eprintln!("SKIPPED: ffmpeg CLI not available");
        None
    }
}

fn project(src: PathBuf) -> (Project, Sequence) {
    let info = yarumi_media::probe(&src).unwrap();
    let asset = Asset {
        id: AssetId::new(),
        name: "src".into(),
        source: AssetSource::Media { path: src, info },
    };
    let mut seq = Sequence::new("s", FrameRate::fps(25), 320, 240);
    for kind in [TrackKind::Video, TrackKind::Audio] {
        let t = seq.tracks.iter_mut().find(|t| t.kind == kind).unwrap();
        t.clips.push(Clip::new(asset.id, "src", 0, 50, Some(50)));
    }
    let mut p = Project::new("t");
    p.assets.push(asset);
    (p, seq)
}

fn ffprobe(path: &std::path::Path, entries: &str) -> String {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", entries, "-of", "default=nw=1"])
        .arg(path)
        .output()
        .expect("ffprobe runs");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn center(f: &yarumi_media::VideoFrame) -> [u8; 3] {
    let i = ((f.height / 2 * f.width + f.width / 2) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
}

#[test]
fn exports_h264_aac_mp4_matching_the_timeline() {
    let Some(src) = source() else { return };
    let (p, seq) = project(src);
    let out = dir().join("out.mp4");
    let settings = Settings::for_sequence(&seq, out.clone());
    assert_eq!(settings.range, (0, 50));
    let mut calls = 0;
    let report = export(&p, &seq, &settings, |pr| {
        calls += 1;
        assert!(pr.done <= pr.total);
        true
    })
    .unwrap();
    assert_eq!(calls, 50);
    assert!(report.media_errors.is_empty(), "{:?}", report.media_errors);
    assert!(!report.hardware);

    let streams = ffprobe(&out, "stream=codec_name,width,height");
    assert!(streams.contains("codec_name=h264"), "{streams}");
    assert!(streams.contains("codec_name=aac"), "{streams}");
    assert!(
        streams.contains("width=320") && streams.contains("height=240"),
        "{streams}"
    );
    let frames = ffprobe(&out, "stream=nb_frames");
    assert!(frames.contains("nb_frames=50"), "{frames}");
    let dur: f64 = ffprobe(&out, "format=duration")
        .trim()
        .trim_start_matches("duration=")
        .parse()
        .unwrap();
    assert!((dur - 2.0).abs() < 0.1, "duration {dur}");

    // Content: red first second, blue second; the 4:3 source fills the 4:3 output.
    let mut v = VideoDecoder::open(&out).unwrap();
    let red = center(&v.frame_at(Rational::new(1, 2).unwrap(), 320, 240).unwrap());
    let blue = center(&v.frame_at(Rational::new(3, 2).unwrap(), 320, 240).unwrap());
    assert!(red[0] > 200 && red[2] < 60, "{red:?}");
    assert!(blue[2] > 200 && blue[0] < 60, "{blue:?}");

    let mut a = AudioDecoder::open(&out, 48_000).unwrap();
    let s = a.read(24_000, 4800).unwrap();
    let rms = (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt();
    assert!(rms > 0.05, "audio present: {rms}");
}

#[test]
fn two_pass_h264_runs_both_passes_and_cleans_up() {
    let Some(src) = source() else { return };
    let (p, seq) = project(src);
    let out = dir().join("two-pass.mp4");
    let settings = Settings {
        two_pass: true,
        ..Settings::for_sequence(&seq, out.clone())
    };
    assert!(yarumi_export::supports_two_pass(&settings.video_encoder));
    let mut seen = Vec::new();
    export(&p, &seq, &settings, |pr| {
        seen.push((pr.done, pr.total));
        true
    })
    .unwrap();
    assert_eq!(seen.len(), 100, "one call per frame per pass");
    assert_eq!(seen.last(), Some(&(100, 100)));
    assert!(seen.windows(2).all(|w| w[0].0 < w[1].0), "one rising bar");
    let streams = ffprobe(&out, "stream=codec_name,nb_frames");
    assert!(
        streams.contains("codec_name=h264") && streams.contains("codec_name=aac"),
        "{streams}"
    );
    assert!(streams.contains("nb_frames=50"), "{streams}");
    // x264 records the pass in its SEI options string.
    let bytes = std::fs::read(&out).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("rc=2pass"), "second-pass rate control");
    let leftovers = std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(&format!("yarumi-2pass-{}-", std::process::id()))
        })
        .count();
    assert_eq!(leftovers, 0, "scratch folder removed");
}

#[test]
fn cancelling_removes_partial_output() {
    let Some(src) = source() else { return };
    let (p, seq) = project(src);
    let out = dir().join("cancel.mkv");
    let settings = Settings::for_sequence(&seq, out.clone());
    let r = export(&p, &seq, &settings, |pr| pr.done < 5);
    assert!(matches!(r, Err(ExportError::Cancelled)), "{r:?}");
    assert!(!out.exists());
}

#[test]
fn registry_reports_real_capabilities() {
    let list = encoders();
    for e in &list {
        eprintln!(
            "{:<18} {:?} hw={} compiled={} usable={} {}",
            e.name, e.kind, e.hardware, e.compiled, e.usable, e.note
        );
        assert!(!e.usable || e.compiled);
        assert!(e.usable || !e.note.is_empty(), "{} unusable without a reason", e.name);
    }
    // The built-in AAC encoder is part of every FFmpeg build.
    assert!(
        list.iter()
            .any(|e| e.name == "aac" && e.kind == Kind::Audio && e.usable)
    );
}

/// Hardware-dependent: exports with every hardware video encoder that opened on this machine.
#[test]
fn usable_hardware_encoders_produce_valid_files() {
    let Some(src) = source() else { return };
    let (p, seq) = project(src);
    let hw: Vec<_> = encoders().into_iter().filter(|e| e.hardware && e.usable).collect();
    if hw.is_empty() {
        eprintln!("SKIPPED: no usable hardware encoder on this machine");
    }
    for e in hw {
        let out = dir().join(format!("hw_{}.mp4", e.name));
        let mut s = Settings::for_sequence(&seq, out.clone());
        s.video_encoder = e.name.into();
        // It opened a moment ago; now other tests may hold all it can do at once.
        let mut tries = 0;
        let report = loop {
            match export(&p, &seq, &s, |_| true) {
                Ok(r) => break r,
                Err(err) if tries < 20 && err.to_string().contains("open video encoder") => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                Err(err) => panic!("{}: {err}", e.name),
            }
        };
        assert!(report.hardware);
        let frames = ffprobe(&out, "stream=nb_frames");
        assert!(frames.contains("nb_frames=50"), "{}: {frames}", e.name);
        eprintln!("{} exported 50 frames in {:.2}s", e.name, report.elapsed_s);
    }
}

#[test]
fn converts_a_file_at_its_own_size_and_rate() {
    let Some(src) = source() else { return };
    let info = yarumi_media::probe(&src).unwrap();
    let (project, seq) = yarumi_export::conversion_project(&src, &info).unwrap();
    assert_eq!((seq.width, seq.height, seq.duration()), (160, 120, 50));
    let out = dir().join("converted.mkv");
    let mut s = Settings::for_sequence(&seq, out.clone());
    s.gpu = false;
    let report = export(&project, &seq, &s, |_| true).unwrap();
    assert_eq!(report.frames, 50);
    let probe = ffprobe(&out, "stream=codec_type,width,height");
    assert!(probe.contains("width=160") && probe.contains("height=120"), "{probe}");
    assert!(probe.contains("codec_type=audio"), "{probe}");
    let mut d = VideoDecoder::open(&out).unwrap();
    let px = center(&d.frame_at(Rational::new(3, 2).unwrap(), 16, 12).unwrap());
    assert!(px[2] > 200 && px[0] < 40, "second half is blue: {px:?}");
}

/// Audio and image extensions write the mix only or one still; audio-only files and stills convert
/// to their own kind and are refused otherwise.
#[test]
fn converts_audio_only_and_still_images() {
    use yarumi_export::{Output, check_conversion, output_kind};
    let Some(src) = source() else { return };
    let info = yarumi_media::probe(&src).unwrap();
    let (project, seq) = yarumi_export::conversion_project(&src, &info).unwrap();
    let convert = |p: &Project, seq: &Sequence, out: &std::path::Path| {
        let mut s = Settings::for_sequence(seq, out.to_path_buf());
        s.gpu = false;
        export(p, seq, &s, |_| true).unwrap()
    };
    // Video file → .wav (mix only) and → .png (first frame only).
    let wav = dir().join("conv-audio.wav");
    convert(&project, &seq, &wav);
    let probe = ffprobe(&wav, "stream=codec_type,codec_name");
    assert!(
        probe.contains("codec_name=pcm_s16le") && !probe.contains("codec_type=video"),
        "{probe}"
    );
    let png = dir().join("conv-still.png");
    let report = convert(&project, &seq, &png);
    assert_eq!((report.frames, report.video_encoder.as_str()), (1, "png"));
    assert!(ffprobe(&png, "stream=codec_name,width").contains("codec_name=png"));
    // The .wav, audio-only, converts to FLAC at its own length; not to a video.
    let info = yarumi_media::probe(&wav).unwrap();
    assert_eq!(output_kind(&wav), Output::Audio("pcm_s16le"));
    assert!(check_conversion(&info, Output::Av).unwrap_err().contains("audio-only"));
    let (p2, s2) = yarumi_export::conversion_project(&wav, &info).unwrap();
    assert_eq!(s2.duration(), 200, "2 s at 100 frames a second");
    let flac = dir().join("conv-audio.flac");
    convert(&p2, &s2, &flac);
    let dur = ffprobe(&flac, "format=duration");
    assert!(dur.contains("duration=2.0") || dur.contains("duration=1.99"), "{dur}");
    // The .png, a still, converts to JPEG; not to audio or video.
    let info = yarumi_media::probe(&png).unwrap();
    assert!(check_conversion(&info, Output::Av).unwrap_err().contains("still image"));
    assert!(check_conversion(&info, Output::Image("mjpeg")).is_ok());
    let (p3, s3) = yarumi_export::conversion_project(&png, &info).unwrap();
    let jpg = dir().join("conv-still.jpg");
    convert(&p3, &s3, &jpg);
    assert!(ffprobe(&jpg, "stream=codec_name,width,height").contains("width=160"));
    let mut d = VideoDecoder::open(&jpg).unwrap();
    let px = center(&d.frame_at(Rational::ZERO, 16, 12).unwrap());
    assert!(px[0] > 200 && px[2] < 40, "first frame is red: {px:?}");
}

/// `.gif` writes every frame as an animated GIF; a `%04d` counter in a still-image name writes one
/// numbered file per frame, and a failed export leaves none of them behind.
#[test]
fn writes_animated_gifs_and_numbered_image_sequences() {
    use yarumi_export::{Output, is_sequence_pattern, output_kind, sequence_file};
    let Some(src) = source() else { return };
    let (project, mut seq) = project(src);
    seq.in_point = Some(20);
    seq.out_point = Some(30);
    let run = |out: PathBuf| {
        let mut s = Settings::for_sequence(&seq, out);
        s.gpu = false;
        export(&project, &seq, &s, |_| true)
    };
    let gif = dir().join("anim.gif");
    assert_eq!(output_kind(&gif), Output::Frames("gif"));
    assert_eq!(run(gif.clone()).unwrap().frames, 10);
    let probe = ffprobe(&gif, "stream=codec_name,nb_read_frames:stream_tags");
    let frames = ffprobe(&gif, "stream=nb_frames");
    assert!(probe.contains("codec_name=gif"), "{probe}");
    let n = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-count_frames",
            "-show_entries",
            "stream=nb_read_frames",
            "-of",
            "csv=p=0",
        ])
        .arg(&gif)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&n.stdout).trim(), "10", "{frames}");
    // The last GIF frame is blue (frames 25..30 of the range come from the second second).
    let mut d = VideoDecoder::open(&gif).unwrap();
    let px = center(&d.frame_at(Rational::new(36, 100).unwrap(), 16, 12).unwrap());
    let blue = px[2] > 150 && px[0] < 80;

    let pattern = dir().join("seq_%04d.png");
    assert!(is_sequence_pattern(&pattern) && !is_sequence_pattern(&dir().join("100%.png")));
    assert_eq!(sequence_file(&pattern, 7), dir().join("seq_0007.png"));
    assert_eq!(output_kind(&pattern), Output::Frames("png"));
    assert_eq!(run(pattern.clone()).unwrap().frames, 10);
    assert!(sequence_file(&pattern, 10).exists() && !sequence_file(&pattern, 11).exists());
    assert!(
        !pattern.exists(),
        "no empty file named after the pattern is left behind"
    );
    let mut d = VideoDecoder::open(&sequence_file(&pattern, 1)).unwrap();
    let px = center(&d.frame_at(Rational::ZERO, 16, 12).unwrap());
    assert!(px[0] > 200 && px[2] < 40, "frame 20 is red: {px:?}");
    let mut d = VideoDecoder::open(&sequence_file(&pattern, 10)).unwrap();
    let px = center(&d.frame_at(Rational::ZERO, 16, 12).unwrap());
    assert!(px[2] > 150 && px[0] < 80, "frame 29 is blue: {px:?}");
    assert!(blue, "GIF frame 9 is blue");

    // Cancelling part-way removes the frames already written.
    let cancelled = dir().join("cut_%03d.png");
    let mut s = Settings::for_sequence(&seq, cancelled.clone());
    s.gpu = false;
    assert!(matches!(
        export(&project, &seq, &s, |p| p.done < 4),
        Err(ExportError::Cancelled)
    ));
    assert!(!sequence_file(&cancelled, 1).exists());
}

/// Subtitle cues become a soft subtitle track that FFmpeg reads back with the same times and text,
/// shifted to the export range.
#[test]
fn muxes_subtitle_tracks() {
    use yarumi_timeline::Cue;
    let Some(src) = source() else { return };
    let (p, mut seq) = project(src);
    seq.in_point = Some(5); // 0.2 s
    seq.out_point = Some(50);
    let cues = [
        Cue {
            start_ms: 0,
            end_ms: 700,
            text: "First line\nsecond line".into(),
        },
        Cue {
            start_ms: 1000,
            end_ms: 1500,
            text: "Ünïcode ✓".into(),
        },
        Cue {
            start_ms: 2500,
            end_ms: 3000,
            text: "after the range".into(),
        },
    ];
    // The second line yellow, to see styles survive in Matroska.
    let lines: Vec<yarumi_timeline::AssLine> = cues
        .iter()
        .enumerate()
        .map(|(i, c)| yarumi_timeline::AssLine {
            cue: c.clone(),
            style: yarumi_timeline::TextStyle {
                color: if i == 1 { [255, 255, 0, 255] } else { [255; 4] },
                ..Default::default()
            },
            scale: 100.0,
        })
        .collect();
    let names: Vec<&str> = encoders().into_iter().filter(|e| e.usable).map(|e| e.name).collect();
    let has = |n: &str| names.contains(&n);
    for (ext, venc, aenc, codec) in [
        ("mp4", "libx264", "aac", "mov_text"),
        ("mkv", "libx264", "aac", "ass"),
        ("webm", "libvpx-vp9", "libopus", "webvtt"),
    ] {
        if !has(venc) || !has(aenc) {
            eprintln!("SKIPPED .{ext}: {venc} or {aenc} not usable here");
            continue;
        }
        let out = dir().join(format!("subs.{ext}"));
        let mut s = Settings::for_sequence(&seq, out.clone());
        (s.video_encoder, s.audio_encoder) = (venc.into(), Some(aenc.into()));
        s.subtitles = lines.clone();
        export(&p, &seq, &s, |_| true).unwrap();
        if ext == "mkv" {
            // The track keeps each title's look.
            let ass = Command::new("ffmpeg")
                .args(["-v", "error", "-i"])
                .arg(&out)
                .args(["-map", "0:s", "-f", "ass", "-"])
                .output()
                .unwrap();
            let ass = String::from_utf8_lossy(&ass.stdout);
            assert!(
                ass.contains("Style: Y1,Arial,24,&H00FFFFFF") && ass.contains("Style: Y2,Arial,24,&H0000FFFF"),
                "{ass}"
            );
        }
        assert!(
            ffprobe(&out, "stream=codec_name").contains(&format!("codec_name={codec}")),
            ".{ext}"
        );
        let srt = Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(&out)
            .args(["-map", "0:s", "-f", "srt", "-"])
            .output()
            .unwrap();
        let mut back = yarumi_timeline::parse_srt(&String::from_utf8_lossy(&srt.stdout)).unwrap();
        // The mov_text decoder wraps text in <font> tags for the default style.
        for c in &mut back {
            while let (Some(i), Some(j)) = (c.text.find('<'), c.text.find('>')) {
                c.text.replace_range(i..=j, "");
            }
        }
        // Times land within one frame (40 ms at 25 fps). FFmpeg 9 reads them back exactly; FFmpeg 8's
        // Matroska muxer shifts streams for the AAC priming delay, moving them by part of a frame.
        let expected = [
            Cue {
                start_ms: 0,
                end_ms: 500,
                text: "First line\nsecond line".into(),
            },
            Cue {
                start_ms: 800,
                end_ms: 1300,
                text: "Ünïcode ✓".into(),
            },
        ];
        let close = back.len() == expected.len()
            && back.iter().zip(&expected).all(|(b, e)| {
                b.text == e.text && (b.start_ms - e.start_ms).abs() <= 40 && (b.end_ms - e.end_ms).abs() <= 40
            });
        assert!(close, ".{ext}: read back {back:?}");
    }
    // Containers without subtitle support are refused before anything is written.
    let out = dir().join("subs.avi");
    let mut s = Settings::for_sequence(&seq, out.clone());
    s.subtitles = lines;
    assert!(matches!(export(&p, &seq, &s, |_| true), Err(ExportError::Subtitles(_))));
    assert!(!out.exists());
}

#[test]
fn hdr_exports_are_10_bit_bt2020_with_reference_white_at_bt2408_levels() {
    use yarumi_export::Hdr;
    if Command::new("ffprobe").arg("-version").output().is_err() {
        return eprintln!("SKIPPED: ffprobe not available");
    }
    let white = Asset {
        id: AssetId::new(),
        name: "white".into(),
        source: AssetSource::ColorMatte { rgba: [255; 4] },
    };
    let mut seq = Sequence::new("s", FrameRate::fps(25), 320, 240);
    seq.tracks[0].clips.push(Clip::new(white.id, "white", 0, 10, None));
    let mut p = Project::new("t");
    p.assets.push(white);
    let usable: Vec<&str> = encoders().iter().filter(|e| e.usable).map(|e| e.name).collect();
    // An 8-bit-only encoder refuses HDR instead of writing a mislabelled file.
    let sdr_only = Settings {
        video_encoder: "mpeg4".into(),
        hdr: Some(Hdr::Pq),
        audio_encoder: None,
        ..Settings::for_sequence(&seq, dir().join("hdr-mpeg4.mp4"))
    };
    assert!(matches!(
        export(&p, &seq, &sdr_only, |_| true),
        Err(ExportError::NoHdr(_))
    ));
    if !usable.contains(&"libx265") {
        return eprintln!("SKIPPED: libx265 not usable");
    }
    for (hdr, trc, white_y) in [(Hdr::Pq, "smpte2084", 575), (Hdr::Hlg, "arib-std-b67", 721)] {
        let out = dir().join(format!("hdr-{trc}.mkv"));
        let s = Settings {
            video_encoder: "libx265".into(),
            hdr: Some(hdr),
            audio_encoder: None,
            ..Settings::for_sequence(&seq, out.clone())
        };
        export(&p, &seq, &s, |_| true).unwrap();
        let info = ffprobe(&out, "stream=pix_fmt,color_primaries,color_transfer,color_space");
        for want in ["pix_fmt=yuv420p10le", "color_primaries=bt2020", "color_space=bt2020nc"] {
            assert!(info.contains(want), "{want} in {info}");
        }
        assert!(info.contains(&format!("color_transfer={trc}")), "{info}");
        // First luma sample of the decoded picture.
        let raw = Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(&out)
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "yuv420p10le", "-"])
            .output()
            .unwrap()
            .stdout;
        let y = u16::from_le_bytes([raw[2000], raw[2001]]) as i32;
        assert!((y - white_y).abs() <= 4, "{trc}: white at {y}, want ≈{white_y}");
    }
    // GPU encoders take P010 (10 bits in the high bits of each word); the levels must come out the same.
    for name in ["hevc_amf", "hevc_nvenc", "hevc_qsv"]
        .into_iter()
        .filter(|n| usable.contains(n))
    {
        let codec = ffmpeg_next::encoder::find_by_name(name).unwrap();
        if yarumi_export::hdr_format(codec).is_none() {
            eprintln!("{name}: no 10-bit input in this driver");
            continue;
        }
        let out = dir().join(format!("hdr-{name}.mp4"));
        let s = Settings {
            video_encoder: name.into(),
            hdr: Some(Hdr::Pq),
            audio_encoder: None,
            ..Settings::for_sequence(&seq, out.clone())
        };
        export(&p, &seq, &s, |_| true).unwrap();
        let raw = Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(&out)
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "yuv420p10le", "-"])
            .output()
            .unwrap()
            .stdout;
        let y = u16::from_le_bytes([raw[2000], raw[2001]]) as i32;
        assert!((y - 575).abs() <= 6, "{name}: white at {y}");
        eprintln!("{name}: HDR10 white at {y}");
    }
}

/// Integrated loudness and true peak of a file, from the ffmpeg CLI's own summary.
fn cli_loudness(path: &std::path::Path) -> (f64, f64) {
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-nostats", "-i"])
        .arg(path)
        .args(["-af", "ebur128=peak=true:framelog=quiet", "-f", "null", "-"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    let summary = text.rsplit("Summary:").next().unwrap();
    let value = |key: &str| {
        let rest = summary.split(key).nth(1).unwrap_or_else(|| panic!("{key} in {text}"));
        rest.split_whitespace().next().unwrap().parse::<f64>().unwrap()
    };
    (value("I:"), value("Peak:"))
}

#[test]
fn loudness_reaches_the_target_or_reports_the_peak_limit() {
    let wav = |name: &str, expr: &str| {
        let p = dir().join(name);
        Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!("aevalsrc='{expr}|{expr}':s=48000:d=4"))
            .arg(&p)
            .status()
            .is_ok_and(|s| s.success())
            .then_some(p)
    };
    let cases = [
        ("quiet", "0.01*sin(2*PI*997*t)", false),
        ("loud", "0.95*sin(2*PI*997*t)", false),
        // Short clicks: little loudness, full-scale peaks.
        ("clicks", "0.5*sin(2*PI*997*t)*lt(mod(t,0.5),0.004)", true),
    ];
    for (name, expr, limited) in cases {
        let Some(src) = wav(&format!("{name}-src.wav"), expr) else {
            return eprintln!("SKIPPED: ffmpeg CLI not available");
        };
        let info = yarumi_media::probe(&src).unwrap();
        let (p, seq) = yarumi_export::conversion_project(&src, &info).unwrap();
        let out = dir().join(format!("{name}-out.wav"));
        let mut s = Settings::for_sequence(&seq, out.clone());
        s.loudness = Some(-14.0);
        let r = export(&p, &seq, &s, |_| true).unwrap().loudness.unwrap();
        let (lufs, peak) = cli_loudness(&out);
        eprintln!("{name}: {r} — ffmpeg measures {lufs} LUFS, peak {peak} dBTP");
        assert_eq!(r.peak_limited, limited, "{name}");
        assert!(
            (lufs - r.reached().unwrap()).abs() < 0.5,
            "{name}: the report matches the file"
        );
        assert!(peak <= yarumi_export::PEAK_CEILING_DB + 0.1, "{name}: peak {peak}");
        if limited {
            assert!(lufs < -14.5 && r.to_string().contains("not reached"), "{r}");
        } else {
            assert!((lufs + 14.0).abs() < 0.5, "{name}: {lufs}");
        }
    }
}

#[test]
fn transparent_exports_keep_alpha_and_clean_edges() {
    let asset = |colour| Asset {
        id: AssetId::new(),
        name: "m".into(),
        source: AssetSource::ColorMatte { rgba: colour },
    };
    let mut seq = Sequence::new("s", FrameRate::fps(25), 320, 240);
    let mut p = Project::new("t");
    // Half-clear orange in the middle of nothing.
    let orange = asset([255, 128, 0, 128]);
    let mut c = Clip::new(orange.id, "m", 0, 4, None);
    c.params.get_mut(yarumi_timeline::Prop::Scale).value = 50.0;
    seq.tracks[0].clips.push(c);
    p.assets.push(orange);
    let usable: Vec<&str> = encoders().iter().filter(|e| e.usable).map(|e| e.name).collect();
    for (name, encoder, decoder, off) in [
        ("a.mov", "prores_ks", "prores", 4),
        ("a.mkv", "ffv1", "ffv1", 0),
        ("a.webm", "libvpx-vp9", "libvpx-vp9", 6),
        ("a.png", "", "png", 0),
        ("a_%03d.png", "", "png", 0),
    ] {
        if !encoder.is_empty() && !usable.contains(&encoder) {
            eprintln!("SKIPPED: {encoder} is not usable");
            continue;
        }
        let out = dir().join(name);
        assert!(yarumi_export::supports_alpha(encoder, &out), "{name}");
        for gpu in [false, true] {
            let s = Settings {
                video_encoder: encoder.into(),
                audio_encoder: None,
                alpha: true,
                gpu,
                ..Settings::for_sequence(&seq, out.clone())
            };
            let report = export(&p, &seq, &s, |_| true).unwrap();
            assert!(report.media_errors.is_empty());
            let raw = Command::new("ffmpeg")
                .args(["-v", "error", "-c:v", decoder, "-i"])
                .arg(&out)
                .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
                .output()
                .unwrap();
            assert_eq!(
                raw.stdout.len(),
                320 * 240 * 4,
                "{}",
                String::from_utf8_lossy(&raw.stderr)
            );
            let at = |x: usize, y: usize| &raw.stdout[(y * 320 + x) * 4..][..4];
            // The middle, a pixel inside the edge, and outside.
            for (x, y) in [(160, 120), (82, 120), (160, 62)] {
                let near = at(x, y)
                    .iter()
                    .zip([255u8, 128, 0, 128])
                    .all(|(a, b)| a.abs_diff(b) <= off);
                assert!(near, "{name}, gpu {gpu}: {:?} at {x},{y}", at(x, y));
            }
            assert!(at(20, 20)[3] <= off, "{name}: {:?}", at(20, 20));
        }
    }
    for (name, encoder) in [("a.mp4", "libx264"), ("a.mp4", "libvpx-vp9"), ("a.jpg", "")] {
        assert!(!yarumi_export::supports_alpha(encoder, &dir().join(name)), "{name}");
        let s = Settings {
            video_encoder: encoder.into(),
            audio_encoder: None,
            alpha: true,
            ..Settings::for_sequence(&seq, dir().join(name))
        };
        let refused = export(&p, &seq, &s, |_| true);
        assert!(
            matches!(refused, Err(ExportError::NoAlpha(_) | ExportError::NoEncoder(_))),
            "{name}"
        );
    }
}

/// The whole way: footage in a composition is tracked, a layer with an effect follows it, nodes join them, the
/// composition goes into a video sequence, and the project is saved, opened again and exported.
#[test]
fn a_composition_goes_from_tracking_to_the_exported_video() {
    use std::rc::Rc;
    use yarumi_timeline::*;
    let shot = dir().join("moving.mkv");
    let made = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-filter_complex"])
        .arg("color=0x303030:s=320x240:r=25:d=1[a];color=white:s=20x20:r=25:d=1[b];[a][b]overlay=x='40+6*n':y=60[v]")
        .args(["-map", "[v]", "-c:v", "ffv1"])
        .arg(&shot)
        .status();
    if !made.is_ok_and(|s| s.success()) {
        return eprintln!("SKIPPED: ffmpeg CLI not available");
    }
    let sticker = dir().join("tag.png");
    let made = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
        .arg("color=0x00c800:s=320x240,format=rgb24")
        .args(["-frames:v", "1"])
        .arg(&sticker)
        .status();
    assert!(made.unwrap().success());
    let asset = |name: &str, source| Asset {
        id: AssetId::new(),
        name: name.into(),
        source,
    };
    let info = yarumi_media::probe(&sticker).unwrap();
    let green = asset("tag", AssetSource::Media { path: sticker, info });
    let info = yarumi_media::probe(&shot).unwrap();
    let footage = asset(
        "shot",
        AssetSource::Media {
            path: shot.clone(),
            info,
        },
    );

    // Track the white square.
    let mut decoder = VideoDecoder::open(&shot).unwrap();
    let mut picture = |n: i64| {
        let f = decoder.frame_at(Rational::new(n, 25).unwrap(), 320, 240).unwrap();
        Rc::new(yarumi_track::Frame::new(&f.rgba, 320, 240).unwrap())
    };
    let point = |[x, y]: [f32; 2], score| Sample {
        points: vec![[(x + 0.5) / 320.0, (y + 0.5) / 240.0]],
        score,
    };
    let start = [49.5, 69.5];
    let mut tracker = yarumi_track::PointTracker::new(&picture(0), start, 14.0, 20.0).unwrap();
    let mut track = MotionTrack {
        name: "square".into(),
        region: false,
        pattern: 6.0,
        search: 10.0,
        start: 0,
        samples: vec![point(start, 1.0)],
    };
    for n in 1..25 {
        let found = tracker.step(&picture(n)).expect("the square is in every picture");
        track.samples.push(point(found.at, found.score));
    }

    // A composition: the footage, and a green tag 100 pixels below the square that turns magenta by an effect.
    let comp = Sequence::composition("Comp", FrameRate::fps(25), 320, 240, 25);
    let comp_id = comp.id;
    let mut ed = Editor::new(comp);
    let below = Clip::new(footage.id, "shot", 0, 25, Some(25));
    let mut tag = Clip::new(green.id, "tag", 0, 25, None);
    tag.params.scale = Param::constant(10.0);
    (tag.params.pos_x, tag.params.pos_y) = (Param::constant(-110.0), Param::constant(50.0));
    let (below_id, tag_id) = (below.id, tag.id);
    ed.execute(EditCommand::AddLayers {
        items: vec![
            (TrackKind::Video, "Shot".into(), below),
            (TrackKind::Video, "Tag".into(), tag.clone()),
        ],
        above: None,
    })
    .unwrap();
    ed.execute(EditCommand::SetTrackers {
        clip: below_id,
        trackers: vec![track.clone()],
    })
    .unwrap();
    ed.execute(EditCommand::SetEffects {
        clip: tag_id,
        effects: vec![PluginEffect {
            off: false,
            id: "negate".into(),
            name: "Negate".into(),
            filter: "negate".into(),
            shader: String::new(),
            params: Vec::new(),
        }],
    })
    .unwrap();
    let follow = {
        let seq = ed.sequence();
        let get = |id| seq.find_clip(id).map(|(t, c)| &seq.tracks[t].clips[c]).unwrap();
        seq.follow_track(
            (get(below_id), &track, (320.0, 240.0)),
            get(tag_id),
            Follow::Position,
            0,
        )
        .unwrap()
    };
    ed.execute(EditCommand::SetParams {
        clip: tag_id,
        params: Box::new(follow),
    })
    .unwrap();
    // Nodes: the tag added to the footage by a merge node.
    let mut graph = NodeGraph::from_layers(ed.sequence(), |_| false);
    let of = |g: &NodeGraph, name: &str| {
        let t = ed.sequence().tracks.iter().find(|t| t.name == name).unwrap().id;
        g.nodes.iter().find(|n| n.kind == NodeKind::Layer(t)).unwrap().id
    };
    let (shot_node, tag_node) = (of(&graph, "Shot"), of(&graph, "Tag"));
    let out = graph.output().unwrap().id;
    let merge = graph.add(NodeKind::Merge(BlendMode::Normal), [0.0; 2]);
    graph.link(None, tag_node, 0).unwrap();
    graph.link(Some(shot_node), merge, 0).unwrap();
    graph.link(Some(tag_node), merge, 1).unwrap();
    graph.link(Some(merge), out, 0).unwrap();
    ed.execute(EditCommand::SetGraph { graph: Some(graph) }).unwrap();
    // Undo takes the graph away, redo brings it back.
    assert!(ed.undo().is_some() && ed.sequence().graph.is_none() && ed.redo().is_some());

    // Into a sequence, ten frames in; then save and open again.
    let nested = asset("Comp", AssetSource::Sequence { id: comp_id });
    let mut main = Sequence::new("Main", FrameRate::fps(25), 320, 240);
    main.tracks[0]
        .clips
        .push(Clip::new(nested.id, "Comp", 10, 25, Some(25)));
    let mut project = Project::new("whole way");
    project.assets.extend([footage, green, nested]);
    project.sequences = vec![main, ed.sequence().clone()];
    let file = dir().join("whole.yvproj");
    project.save(&file).unwrap();
    let project = Project::load(&file).unwrap();

    for gpu in [false, true] {
        let out = dir().join(format!("whole-{gpu}.mkv"));
        let seq = &project.sequences[0];
        let s = Settings {
            video_encoder: "ffv1".into(),
            audio_encoder: None,
            gpu,
            ..Settings::for_sequence(seq, out.clone())
        };
        let report = export(&project, seq, &s, |_| true).unwrap();
        assert!(report.media_errors.is_empty(), "{:?}", report.media_errors);
        let mut decoder = VideoDecoder::open(&out).unwrap();
        for n in [0, 9, 20, 24] {
            let f = decoder.frame_at(Rational::new(10 + n, 25).unwrap(), 320, 240).unwrap();
            let at = |x: i64, y: i64| {
                let i = (y * 320 + x) as usize * 4;
                [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
            };
            let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 12);
            let x = 50 + 6 * n;
            assert!(near(at(x, 70), [255; 3]), "the square at {n}: {:?}", at(x, 70));
            // 32×24 around the place 100 pixels below the square.
            for dx in [-12, 0, 12] {
                assert!(
                    near(at(x + dx, 170), [255, 55, 255]),
                    "gpu {gpu}, {n}: {:?}",
                    at(x + dx, 170)
                );
            }
            for dx in [-20, 20] {
                assert!(
                    near(at(x + dx, 170), [48; 3]),
                    "gpu {gpu}, beside it at {n}: {:?}",
                    at(x + dx, 170)
                );
            }
        }
        let before = decoder.frame_at(Rational::new(5, 25).unwrap(), 320, 240).unwrap();
        assert!(
            before.rgba.as_chunks::<4>().0.iter().all(|p| p[..3] == [0; 3]),
            "black before the composition"
        );
    }
}

/// The last frame lasts as long as the others with every encoder, so a file is as long as the timeline.
#[test]
fn files_are_as_long_as_the_timeline() {
    let asset = Asset {
        id: AssetId::new(),
        name: "m".into(),
        source: AssetSource::ColorMatte {
            rgba: [90, 20, 200, 255],
        },
    };
    let mut seq = Sequence::new("s", FrameRate::ntsc(30), 320, 240);
    seq.tracks[0].clips.push(Clip::new(asset.id, "m", 0, 7, None));
    let mut p = Project::new("t");
    p.assets.push(asset);
    let (mut checked, mut wrong) = (0, Vec::new());
    for e in encoders().iter().filter(|e| e.usable && e.kind == Kind::Video) {
        let ext = if e.name.starts_with("libvpx") { "webm" } else { "mkv" };
        for ext in [ext, "mov"] {
            let out = dir().join(format!("long-{}.{ext}", e.name));
            let s = Settings {
                video_encoder: e.name.into(),
                audio_encoder: None,
                gpu: false,
                ..Settings::for_sequence(&seq, out.clone())
            };
            if let Err(why) = export(&p, &seq, &s, |_| true) {
                eprintln!("{} in .{ext} left out: {why}", e.name);
                continue;
            }
            match yarumi_media::probe(&out).map(|i| i.duration) {
                Ok(d) if d == Some(seq.rate.frame_to_seconds(7)) => checked += 1,
                other => wrong.push(format!("{} in .{ext}: {other:?}", e.name)),
            }
        }
    }
    assert!(checked >= 2);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Keyframes of effect settings reach the exported file, for FFmpeg filters and for shaders.
#[test]
fn animated_effect_settings_are_exported() {
    let Some(src) = source() else { return };
    for (filter, shader) in [
        ("lutrgb=r={v}:g={v}:b={v}", ""),
        (
            "",
            "// @name Grey\n// @param v 0 255 0 Level\nfn effect(uv: vec2f, colour: vec4f) -> vec4f { return vec4f(vec3f(p.v / 255.0), 1.0); }",
        ),
    ] {
        let (p, mut seq) = project(src.clone());
        let mut value = yarumi_timeline::Param::constant(20.0);
        value.set_animated(0, true);
        value.set(40, 220.0);
        let clip = seq.tracks.iter_mut().flat_map(|t| &mut t.clips).next().unwrap();
        clip.effects.push(yarumi_timeline::PluginEffect {
            off: false,
            id: "grey".into(),
            name: "Grey".into(),
            filter: filter.into(),
            shader: shader.into(),
            params: vec![yarumi_timeline::PluginParam {
                id: "v".into(),
                label: "Level".into(),
                min: 0.0,
                max: 255.0,
                value,
                integer: false,
            }],
        });
        let out = dir().join(format!("animated-{}.mp4", shader.is_empty()));
        let report = export(&p, &seq, &Settings::for_sequence(&seq, out.clone()), |_| true).unwrap();
        if !shader.is_empty() && !report.media_errors.is_empty() {
            eprintln!("SKIPPED the shader: {:?}", report.media_errors);
            continue;
        }
        assert!(report.media_errors.is_empty(), "{:?}", report.media_errors);
        let mut v = VideoDecoder::open(&out).unwrap();
        for (frame, grey) in [(0, 20u8), (20, 120), (45, 220)] {
            let px = center(&v.frame_at(Rational::new(frame, 25).unwrap(), 320, 240).unwrap());
            assert!(
                px.iter().all(|c| c.abs_diff(grey) <= 6),
                "frame {frame}: {px:?}, not {grey}"
            );
        }
        // Turned off, it leaves the red picture alone.
        let clip = seq.tracks.iter_mut().flat_map(|t| &mut t.clips).next().unwrap();
        clip.effects[0].off = true;
        export(&p, &seq, &Settings::for_sequence(&seq, out.clone()), |_| true).unwrap();
        let mut v = VideoDecoder::open(&out).unwrap();
        let px = center(&v.frame_at(Rational::new(0, 25).unwrap(), 320, 240).unwrap());
        assert!(px[0] > 200 && px[1] < 60, "off: {px:?}");
    }
}

/// Files say which colours they hold, so what is read from them is what the timeline showed.
#[test]
fn colours_survive_every_encoder() {
    let encoders = encoders();
    let mut wrong = Vec::new();
    // Small and HD: without a label they are read with different matrices.
    for (w, h) in [(320, 240), (256, 720)] {
        for rgb in [[30u8, 160, 70], [220, 60, 40]] {
            let asset = Asset {
                id: AssetId::new(),
                name: "m".into(),
                source: AssetSource::ColorMatte {
                    rgba: [rgb[0], rgb[1], rgb[2], 255],
                },
            };
            let mut seq = Sequence::new("s", FrameRate::fps(25), w, h);
            seq.tracks[0].clips.push(Clip::new(asset.id, "m", 0, 2, None));
            let mut p = Project::new("t");
            p.assets.push(asset);
            let video = encoders.iter().filter(|e| e.usable && e.kind == Kind::Video);
            let mut files: Vec<_> = video
                .map(|e| (Some(e.name), format!("colour-{}.mkv", e.name)))
                .collect();
            files.extend(["jpg", "webp", "tiff", "png"].map(|x| (None, format!("colour.{x}"))));
            let mut checked = 0;
            for (encoder, file) in files {
                let out = dir().join(&file);
                let mut s = Settings::for_sequence(&seq, out.clone());
                s.audio_encoder = None;
                s.gpu = false; // starting it takes longer than the export
                match encoder {
                    Some(e) => s.video_encoder = e.into(),
                    None => s.range = (0, 1),
                }
                if let Err(why) = export(&p, &seq, &s, |_| true) {
                    eprintln!("{file} left out: {why}");
                    continue;
                }
                let read = VideoDecoder::open(&out).and_then(|mut v| v.frame_at(Rational::ZERO, w, h));
                match read.map(|f| center(&f)) {
                    Ok(px) if px.iter().zip(rgb).all(|(a, b)| a.abs_diff(b) <= 5) => checked += 1,
                    other => wrong.push(format!("{file} at {w}x{h}: {other:?}, not {rgb:?}")),
                }
            }
            assert!(checked >= 6, "{checked}");
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Clip gain, fades, a volume line, the track's and the master's fader: what plays is what is written, and a level in
/// decibels is the amplitude it stands for.
#[test]
fn exported_sound_is_the_sound_that_plays() {
    use yarumi_timeline::{EditCommand, Editor, Prop, SoundChange};
    let Some(src) = source() else { return };
    let (p, seq) = project(src);
    let track = seq.tracks.iter().find(|t| t.kind == TrackKind::Audio).unwrap();
    let (track, clip) = (track.id, track.clips[0].id);
    let render = |seq: &Sequence| {
        let mut mixer = yarumi_audio::Mixer::new(48000);
        mixer.set_plan(yarumi_audio::plan(&p, seq, 48000));
        let mut out = vec![0f32; 96000 * 2];
        assert!(mixer.render(0, 96000, &mut out).is_empty());
        out
    };
    let level = |s: &[f32], from: f64, to: f64| {
        let s = &s[(from * 96000.0) as usize..(to * 96000.0) as usize];
        (s.iter().map(|v| (v * v) as f64).sum::<f64>() / s.len() as f64).sqrt()
    };
    let plain = render(&seq);
    let mut ed = Editor::new(seq);
    let sound = |change| EditCommand::SetClipSound {
        clips: vec![clip],
        change,
    };
    let gain = |gain| SoundChange {
        gain: Some(gain),
        ..Default::default()
    };
    ed.execute(sound(gain(-6.0))).unwrap();
    let ratio = level(&render(ed.sequence()), 0.5, 1.5) / level(&plain, 0.5, 1.5);
    assert!((ratio - 0.501).abs() < 0.002, "-6 dB is {ratio}");

    let fades = SoundChange {
        fade_in: Some(10),
        fade_out: Some(10),
        ..Default::default()
    };
    ed.execute(sound(fades)).unwrap();
    let key = |frame, value| EditCommand::SetParam {
        clip,
        prop: Prop::Volume,
        frame,
        value,
    };
    ed.execute(EditCommand::SetAnimated {
        clip,
        prop: Prop::Volume,
        frame: 20,
        on: true,
    })
    .unwrap();
    ed.execute(key(35, -12.0)).unwrap();
    ed.execute(EditCommand::SetTrackMix {
        track,
        volume: Some(-3.0),
        pan: Some(0.0),
    })
    .unwrap();
    ed.execute(EditCommand::SetMaster {
        volume: 2.0,
        muted: false,
    })
    .unwrap();
    let fx = yarumi_timeline::TrackFx {
        low_cut: 300.0,
        gate_db: -70.0,
        denoise_db: 6.0,
        echo_ms: 120.0,
        echo: 10.0,
        reverb: 5.0,
        ..Default::default()
    };
    let dry = render(ed.sequence());
    ed.execute(EditCommand::SetTrackFx { track, fx }).unwrap();
    let mixed = render(ed.sequence());
    assert!(mixed != dry, "the track's effects are heard");
    let out = dir().join("sound.wav");
    let mut s = Settings::for_sequence(ed.sequence(), out.clone());
    s.audio_encoder = Some("pcm_s16le".into());
    export(&p, ed.sequence(), &s, |_| true).unwrap();
    let mut written = AudioDecoder::open(&out, 48000).unwrap();
    let written = written.read(0, 96000).unwrap();
    // Within 0.1 dB, tenth by tenth of a second; near silence, by amplitude.
    for i in 0..20 {
        let (a, b) = (i as f64 / 10.0, (i + 1) as f64 / 10.0);
        let (x, y) = (level(&mixed, a, b), level(&written, a, b));
        assert!((x - y).abs() < (x * 0.012).max(0.0002), "{a} s: plays {x}, written {y}");
    }
    let before = level(&dry, 0.5, 0.75);
    let after = level(&dry, 1.4, 1.55);
    assert!((after / before - 0.251).abs() < 0.01, "the line falls by 12 dB");
    assert!(level(&dry, 0.0, 0.05) < before * 0.2, "fades in");

    // Undone step by step, it is the sound it was.
    while ed.undo().is_some() {}
    assert_eq!(render(ed.sequence()), plain);
}

#[test]
fn constant_quality_levels_order_the_file_sizes() {
    // Flat colours take the same room at any quality.
    let src = dir().join("detail.mp4");
    let made = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc2=s=320x240:r=25:d=2,noise=alls=20:allf=t")
        .args([
            "-f", "lavfi", "-i", "sine=d=2", "-c:v", "libx264", "-crf", "10", "-pix_fmt", "yuv420p", "-c:a", "aac",
        ])
        .arg(&src)
        .status();
    if !made.is_ok_and(|s| s.success()) {
        return eprintln!("SKIPPED: ffmpeg CLI not available");
    }
    let (p, seq) = project(src);
    for e in yarumi_export::encoders() {
        if !e.usable || !yarumi_export::supports_quality(e.name) {
            continue;
        }
        let size = |level| {
            let ext = if e.name.starts_with("libvpx") { "webm" } else { "mp4" };
            let mut s = Settings::for_sequence(&seq, dir().join(format!("quality-{}-{level}.{ext}", e.name)));
            s.video_encoder = e.name.into();
            s.audio_encoder = None;
            s.gpu = false;
            (s.width, s.height) = (160, 120);
            s.range = (0, 5);
            s.quality = Some(level);
            export(&p, &seq, &s, |_| true).unwrap();
            std::fs::metadata(&s.path).unwrap().len()
        };
        let sizes = [size(0), size(1), size(2)];
        println!("{}: {sizes:?}", e.name);
        assert!(sizes[0] > sizes[1] && sizes[1] > sizes[2], "{}: {sizes:?}", e.name);
    }
}

#[test]
fn key_frames_effort_and_sound_bitrate_reach_the_file() {
    let Some(src) = source() else { return };
    let (p, seq) = project(src);
    let write = |name: &str, change: &dyn Fn(&mut Settings)| {
        let out = dir().join(name);
        let mut s = Settings::for_sequence(&seq, out.clone());
        s.gpu = false;
        change(&mut s);
        export(&p, &seq, &s, |_| true).unwrap();
        out
    };
    let keys = |f: &std::path::Path| {
        let shown = ffprobe(f, "packet=flags");
        (shown.matches("flags=K").count(), shown.matches("flags=").count())
    };
    let (plain, all) = keys(&write("keys-plain.mkv", &|s| s.audio_encoder = None));
    assert!(plain < 5 && all == 50, "{plain} of {all}");
    let every = keys(&write("keys-every.mkv", &|s| {
        s.audio_encoder = None;
        s.gop = Some(1);
    }));
    assert_eq!(every, (50, 50));
    // Every encoder offered takes both.
    let usable = encoders()
        .into_iter()
        .filter(|e| e.usable && yarumi_export::supports_effort(e.name));
    for e in usable {
        for effort in [0, 1] {
            write(&format!("effort-{}-{effort}.mkv", e.name), &|s| {
                s.video_encoder = e.name.into();
                s.audio_encoder = None;
                (s.width, s.height) = (160, 120);
                s.range = (0, 5);
                s.effort = Some(effort);
            });
        }
    }
    let size = |rate| {
        let f = write(&format!("sound-{rate}.mp3"), &|s| {
            s.audio_bitrate = rate;
        });
        std::fs::metadata(f).unwrap().len()
    };
    if encoders().iter().any(|e| e.name == "libmp3lame" && e.usable) {
        assert!(size(320_000) > size(128_000) * 2);
    }
}

/// What an encoder of sound writes can be read again, about as loud as it was.
#[test]
fn sound_survives_every_encoder() {
    let Some(src) = source() else { return };
    let (p, seq) = project(src.clone());
    let level = |path: &std::path::Path| {
        let mut d = AudioDecoder::open(path, 48_000)?;
        let heard = d.read(12_000, 24_000)?;
        Ok::<_, yarumi_media::MediaError>((heard.iter().map(|s| s * s).sum::<f32>() / heard.len() as f32).sqrt())
    };
    let was = level(&src).unwrap();
    let mut wrong = Vec::new();
    for e in encoders().iter().filter(|e| e.usable && e.kind == Kind::Audio) {
        for ext in yarumi_export::containers(e.name) {
            let mut s = Settings::for_sequence(&seq, dir().join(format!("sound-{}.{ext}", e.name)));
            s.video_encoder = if ext == "webm" { "libvpx-vp9" } else { "libx264" }.into();
            s.audio_encoder = Some(e.name.into());
            s.gpu = false;
            (s.width, s.height) = (64, 64);
            s.range = (0, 25);
            let got = export(&p, &seq, &s, |_| true).map_err(|e| e.to_string());
            match got.and_then(|_| level(&s.path).map_err(|e| e.to_string())) {
                Ok(l) if (l / was - 1.0).abs() < 0.1 => {}
                other => wrong.push(format!("{} in .{ext}: {other:?}, not {was}", e.name)),
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
