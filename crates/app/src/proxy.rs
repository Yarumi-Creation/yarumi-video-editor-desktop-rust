//! Preview proxies: smaller H.264 copies of video files, written to the app's data folder and used only
//! by the preview. Export always reads the original files; source media is never modified.
//! A proxy's name comes from the source's path, size and modification time, so editing or replacing the
//! source makes the old proxy unused (it is not loaded) instead of showing stale frames.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use yarumi_media::MediaInfo;

/// Proxies are at most this tall.
pub const MAX_HEIGHT: u32 = 540;
/// Key frame every this many frames, so scrubbing seeks cheaply.
const GOP: u32 = 12;

pub fn dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "Yarumi", "Yarumi").map(|d| d.data_local_dir().join("proxies"))
}

/// FNV-1a: stable across Rust versions, unlike `DefaultHasher`.
fn fnv(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    })
}

/// Proxy file for `src` inside `dir` (whether or not it exists yet); `None` if `src` cannot be read.
pub fn path_in(dir: &Path, src: &Path) -> Option<PathBuf> {
    // shortcut: of numbered pictures only the last is looked at; a proxy outlives changes to the others.
    let last = yarumi_media::Numbered::parse(src).and_then(|n| n.files().last());
    let meta = std::fs::metadata(last.as_deref().unwrap_or(src)).ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let key = src
        .to_string_lossy()
        .bytes()
        .chain(meta.len().to_le_bytes())
        .chain(modified.to_le_bytes())
        .collect::<Vec<_>>();
    let stem = src
        .file_stem()
        .map_or("media".into(), |s| s.to_string_lossy().into_owned());
    let stem: String = stem
        .chars()
        .filter(|c| c.is_alphanumeric() || "-_".contains(*c))
        .take(40)
        .collect();
    Some(dir.join(format!("{stem}-{:016x}.mp4", fnv(key))))
}

/// The ready proxy of `src`, if one was made for this exact version of the file.
pub fn existing(src: &Path) -> Option<PathBuf> {
    path_in(&dir()?, src).filter(|p| p.is_file())
}

/// Proxy size for a `w`×`h` video: at most `MAX_HEIGHT` tall, same aspect, even dimensions.
pub fn size(w: u32, h: u32) -> (u32, u32) {
    let s = (MAX_HEIGHT as f64 / h.max(1) as f64).min(1.0);
    let even = |v: u32| ((v as f64 * s).round() as u32 & !1).max(2);
    (even(w), even(h))
}

/// Why `info` cannot get a proxy, if it cannot.
pub fn unsupported(info: &MediaInfo) -> Option<&'static str> {
    match &info.video {
        None => Some("audio only"),
        Some(v) if v.still => Some("still image"),
        Some(v) if v.height <= MAX_HEIGHT => Some("already small enough"),
        _ => None,
    }
}

/// Writes the proxy of `src` to `out` (through a temporary file, so an interrupted run leaves nothing
/// that looks finished). `progress` gets 0..1; `cancel` stops it.
pub fn make(
    src: &Path,
    info: &MediaInfo,
    out: &Path,
    cancel: &Arc<AtomicBool>,
    mut progress: impl FnMut(f32),
) -> Result<(), String> {
    if let Some(why) = unsupported(info) {
        return Err(format!("no proxy needed: {why}"));
    }
    let (project, seq) = yarumi_export::conversion_project(src, info)?;
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let tmp = out.with_extension("part.mp4");
    let mut s = yarumi_export::Settings::for_sequence(&seq, tmp.clone());
    (s.width, s.height) = size(seq.width, seq.height);
    s.video_bitrate = yarumi_export::default_bitrate(s.width, s.height, seq.rate.to_f64()) * 2;
    s.audio_encoder = None; // playback reads audio from the original
    s.gop = Some(GOP);
    let result = yarumi_export::export(&project, &seq, &s, |p| {
        progress(p.done as f32 / p.total.max(1) as f32);
        !cancel.load(Ordering::Relaxed)
    })
    .map_err(|e| e.to_string())
    .and_then(|_| std::fs::rename(&tmp, out).map_err(|e| format!("{}: {e}", out.display())));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_names() {
        assert_eq!(size(1920, 1080), (960, 540));
        assert_eq!(size(3840, 2160), (960, 540));
        assert_eq!(size(1080, 1920), (304, 540), "portrait keeps its aspect, even width");
        assert_eq!(size(640, 360), (640, 360), "never upscaled");

        let dir = std::env::temp_dir().join(format!("yarumi-proxy-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("clip one!.mov");
        std::fs::write(&src, b"a").unwrap();
        let p1 = path_in(&dir, &src).unwrap();
        assert_eq!(p1, path_in(&dir, &src).unwrap(), "stable");
        assert!(p1.file_name().unwrap().to_string_lossy().starts_with("clipone-"));
        // Changing the file changes the proxy name, so a stale proxy is never used.
        std::fs::write(&src, b"ab").unwrap();
        assert_ne!(p1, path_in(&dir, &src).unwrap());
        assert_eq!(path_in(&dir, &dir.join("missing.mov")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
