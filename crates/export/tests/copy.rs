//! Copies real files into other containers and compares the packets. Prints SKIPPED without the ffmpeg CLI.

use std::path::{Path, PathBuf};
use std::process::Command;
use yarumi_export::{ExportError, copy};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("yarumi-copy-tests-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Two seconds of picture and two sound tracks (the second one German).
fn make(path: &Path) -> bool {
    let ok = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=160x120:r=25:d=2"])
        .args([
            "-f",
            "lavfi",
            "-i",
            "sine=f=440:r=48000:d=2",
            "-f",
            "lavfi",
            "-i",
            "sine=f=880:r=48000:d=2",
        ])
        .args([
            "-map", "0", "-map", "1", "-map", "2", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac",
        ])
        .args(["-metadata:s:a:1", "language=ger", "-metadata", "title=Holiday"])
        .arg(path)
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        eprintln!("SKIPPED: ffmpeg CLI not available");
    }
    ok
}

/// Checksums of the decoded frames of one stream.
fn frames(path: &Path, stream: &str) -> Vec<String> {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-map", stream, "-f", "framemd5", "-"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.rsplit(',').next().unwrap().trim().to_string())
        .collect()
}

/// When a stream starts, in seconds.
fn start(path: &Path, stream: &str) -> f64 {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", &stream[2..]])
        .args(["-show_entries", "stream=start_time", "-of", "csv=p=0"])
        .arg(path)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let first = text.lines().next().unwrap_or_default().trim_end_matches(',');
    first.parse().unwrap_or_else(|_| panic!("{stream}: {text}"))
}

fn probe(path: &Path, entries: &str) -> String {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", entries, "-of", "default=nw=1"])
        .arg(path)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn every_stream_arrives_unchanged() {
    let d = dir("same");
    for (from, to) in [("a.mp4", "b.mkv"), ("a.mkv", "b.mov"), ("a.ts", "b.mp4")] {
        let (src, out) = (d.join(from), d.join(to));
        if !make(&src) {
            return;
        }
        let r = copy(&src, &out, |_| true).unwrap_or_else(|e| panic!("{from} → {to}: {e}"));
        assert_eq!(r.streams.len(), 3, "{from}: {:?}", r.streams);
        for s in ["0:v:0", "0:a:0", "0:a:1"] {
            let was = frames(&src, s);
            assert!(was.len() >= 50, "{from} {s}: {}", was.len());
            let now = frames(&out, s);
            // FFmpeg 8 does not mark AAC's warm-up block as such in Matroska: it is heard as 21 ms of near silence,
            // so there may be one block more in an .mkv, and one less in a copy of it.
            let extra = now.len() as i64 - was.len() as i64;
            assert!(
                extra == 0 || (s != "0:v:0" && extra == if to == "b.mkv" { 1 } else { -1 } && from != "a.ts"),
                "{from} → {to}, {s}: {extra} blocks more"
            );
            assert!(
                now.ends_with(&was) || was.ends_with(&now),
                "{from} → {to}, {s}: {now:?} instead of {was:?}"
            );
            // Sound stays where it was against the picture, that block or not.
            let lag = |f: &Path| start(f, s) - start(f, "0:v:0");
            let moved = lag(&out) + extra as f64 * 1024.0 / 48000.0 - lag(&src);
            assert!(moved.abs() < 0.003, "{from} → {to}, {s}: {moved} s out of sync");
        }
        let info = probe(
            &out,
            "stream_tags=language:format=start_time,duration:format_tags=title",
        );
        assert!(info.contains("language=ger"), "{from} → {to}: {info}");
        if from != "a.ts" {
            assert!(info.contains("title=Holiday"), "{from} → {to}: {info}");
        }
        let number = |key: &str| -> f64 {
            let line = info.lines().find_map(|l| l.strip_prefix(key)).unwrap();
            line.parse().unwrap()
        };
        assert!(number("start_time=").abs() < 0.1, "{from} → {to}: {info}");
        assert!((number("duration=") - 2.0).abs() < 0.15, "{from} → {to}: {info}");
    }
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn sound_comes_out_alone_and_subtitles_when_they_fit() {
    let d = dir("parts");
    let (src, srt) = (d.join("a.mkv"), d.join("a.srt"));
    std::fs::write(&srt, "1\n00:00:00,500 --> 00:00:01,500\nHello\n").unwrap();
    let srt = srt.to_string_lossy().into_owned();
    let plain = d.join("plain.mkv");
    if !make(&plain) {
        return;
    }
    let ok = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-i"])
        .arg(&plain)
        .args(["-i", &srt, "-map", "0", "-map", "1", "-c", "copy"])
        .arg(&src)
        .status()
        .unwrap()
        .success();
    assert!(ok);

    let sound = copy(&src, &d.join("s.m4a"), |_| true).unwrap();
    assert_eq!(sound.streams, ["audio (aac)"]);
    assert_eq!(sound.left_out.len(), 3);
    assert_eq!(frames(&d.join("s.m4a"), "0:a:0"), frames(&src, "0:a:0"));

    let mp4 = copy(&src, &d.join("c.mp4"), |_| true).unwrap();
    assert_eq!(mp4.left_out, ["subtitles (subrip)"]);
    let mkv = copy(&src, &d.join("c.mkv"), |_| true).unwrap();
    assert!(mkv.left_out.is_empty() && mkv.streams.len() == 4, "{mkv:?}");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn refusals_touch_nothing_and_cancelling_leaves_nothing() {
    let d = dir("no");
    let src = d.join("a.mp4");
    if !make(&src) {
        return;
    }
    let before = std::fs::read(&src).unwrap();
    assert!(matches!(copy(&src, &src, |_| true), Err(ExportError::Copy(_))));
    assert_eq!(before, std::fs::read(&src).unwrap());

    let webm = d.join("b.webm");
    std::fs::write(&webm, "mine").unwrap();
    let e = copy(&src, &webm, |_| true).unwrap_err().to_string();
    assert!(e.contains("h264"), "{e}");
    assert_eq!(std::fs::read(&webm).unwrap(), b"mine");

    let out = d.join("c.mkv");
    assert!(matches!(copy(&src, &out, |_| false), Err(ExportError::Cancelled)));
    assert!(!out.exists());
    let _ = std::fs::remove_dir_all(d);
}
