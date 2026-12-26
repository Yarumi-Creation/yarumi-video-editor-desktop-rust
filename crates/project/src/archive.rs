//! Portable projects: paths inside the project's folder are stored relative to it, and "collect files"
//! copies every media file and LUT next to a copy of the project. Source files are only read.

use crate::{AssetSource, EXTENSION, Project, ProjectError, io};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// What `collect` copied and what it could not find.
#[derive(Debug, Default, PartialEq)]
pub struct Collected {
    pub project: PathBuf,
    pub copied: usize,
    pub bytes: u64,
    /// Referenced files that do not exist; the copy keeps their original paths.
    pub missing: Vec<PathBuf>,
    /// Referenced files `collect` was told not to copy (not media or LUT files); they keep their paths.
    pub skipped: Vec<PathBuf>,
}

impl Project {
    /// Rewrites every stored file path (media assets and clip LUTs) with `f`; `None` keeps the path.
    pub(crate) fn map_paths(&mut self, mut f: impl FnMut(&Path) -> Option<PathBuf>) {
        for a in &mut self.assets {
            if let AssetSource::Media { path, .. } = &mut a.source
                && let Some(p) = f(path)
            {
                *path = p;
            }
        }
        let clips = self
            .sequences
            .iter_mut()
            .flat_map(|s| &mut s.tracks)
            .flat_map(|t| &mut t.clips);
        for lut in clips.filter_map(|c| c.lut.as_mut()) {
            if let Some(p) = f(lut) {
                *lut = p;
            }
        }
    }

    /// Copies the project to `dir/<name>.yvproj` with its media under `dir/media` and LUTs under `dir/luts`,
    /// stored relative to the project. Existing files in `dir` are never overwritten (copies get a `-2`, `-3`…
    /// suffix); missing sources are listed and keep their paths. Only files `allowed` accepts are copied: a
    /// project file is untrusted input, and could otherwise name any file on the machine (a key, a password
    /// store) for the archive to carry off.
    ///
    /// `progress` gets the bytes copied so far and in total; returning `false` cancels. A cancelled or failed
    /// run removes the files and folders it made itself, and nothing else.
    pub fn collect(
        &self,
        dir: &Path,
        allowed: impl Fn(&Path) -> bool,
        mut progress: impl FnMut(u64, u64) -> bool,
    ) -> Result<Collected, ProjectError> {
        let mut made = Vec::new();
        let result = self.collect_into(dir, allowed, &mut progress, &mut made);
        if result.is_err() {
            // Newest first, so folders are empty by the time they are reached; `remove_dir` keeps them if not.
            for p in made.iter().rev() {
                let _ = if p.is_dir() {
                    std::fs::remove_dir(p)
                } else {
                    std::fs::remove_file(p)
                };
            }
        }
        result
    }

    fn collect_into(
        &self,
        dir: &Path,
        allowed: impl Fn(&Path) -> bool,
        progress: &mut dyn FnMut(u64, u64) -> bool,
        made: &mut Vec<PathBuf>,
    ) -> Result<Collected, ProjectError> {
        let mut sources = HashSet::new();
        self.clone().map_paths(|p| {
            sources.insert(p.to_path_buf());
            None
        });
        let total = sources
            .iter()
            .filter(|p| allowed(p))
            .flat_map(|p| files(p))
            .filter_map(|p| p.metadata().ok())
            .filter(|m| m.is_file())
            .map(|m| m.len())
            .sum();
        let file = dir.join(format!("{}.{EXTENSION}", self.name));
        if file.exists() {
            return Err(ProjectError::Io {
                path: file,
                source: std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "the folder already holds this project",
                ),
            });
        }
        let mut out = Collected {
            project: file.clone(),
            ..Default::default()
        };
        let mut copied: HashMap<PathBuf, PathBuf> = HashMap::new();
        let mut taken: HashSet<String> = HashSet::new();
        let mut err = None;
        let mut p = self.clone();
        let mut place = |src: &Path, sub: &str| -> Option<PathBuf> {
            if err.is_some() {
                return None;
            }
            if let Some(rel) = copied.get(src) {
                return Some(rel.clone());
            }
            if !yarumi_media::present(src) {
                if !out.missing.iter().any(|m| m == src) {
                    out.missing.push(src.to_path_buf());
                }
                return None;
            }
            if !allowed(src) {
                if !out.skipped.iter().any(|m| m == src) {
                    out.skipped.push(src.to_path_buf());
                }
                return None;
            }
            let stem = src
                .file_stem()
                .map_or("file".into(), |s| s.to_string_lossy().into_owned());
            let ext = src
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy()))
                .unwrap_or_default();
            // Numbered pictures get a folder of their own, so their numbers never clash.
            let numbered = yarumi_media::Numbered::parse(src).filter(|_| !src.is_file());
            let (stem, ext) = match &numbered {
                Some(n) => match n.prefix.trim_matches(['_', '-', '.', ' ']) {
                    "" => ("sequence".into(), String::new()),
                    p => (p.to_string(), String::new()),
                },
                None => (stem, ext),
            };
            let rel = (1..)
                .map(|n| {
                    let name = if n == 1 {
                        format!("{stem}{ext}")
                    } else {
                        format!("{stem}-{n}{ext}")
                    };
                    Path::new(sub).join(name)
                })
                .find(|rel| !taken.contains(&rel.to_string_lossy().to_lowercase()) && !dir.join(rel).exists())?;
            let to = dir.join(&rel);
            let before = out.bytes;
            let result = make_dir(&dir.join(sub), made).and_then(|_| match &numbered {
                None => copy(src, &to, made, &mut |n| progress(before + n, total)),
                Some(n) => {
                    make_dir(&to, made)?;
                    n.files().try_fold(0, |done, from| {
                        let to = to.join(from.file_name().unwrap_or_default());
                        Ok(done + copy(&from, &to, made, &mut |n| progress(before + done + n, total))?)
                    })
                }
            });
            match result {
                Ok(n) => {
                    out.copied += 1;
                    out.bytes += n;
                    taken.insert(rel.to_string_lossy().to_lowercase());
                    let rel = match numbered {
                        Some(_) => rel.join(src.file_name().unwrap_or_default()),
                        None => rel,
                    };
                    copied.insert(src.to_path_buf(), rel.clone());
                    Some(rel)
                }
                Err(e) => {
                    err = Some(if e.kind() == std::io::ErrorKind::Interrupted {
                        ProjectError::Cancelled
                    } else {
                        io(&to)(e)
                    });
                    None
                }
            }
        };
        for a in &mut p.assets {
            if let AssetSource::Media { path, .. } = &mut a.source
                && let Some(rel) = place(path, "media")
            {
                *path = dir.join(rel);
            }
        }
        let clips = p
            .sequences
            .iter_mut()
            .flat_map(|s| &mut s.tracks)
            .flat_map(|t| &mut t.clips);
        for lut in clips.filter_map(|c| c.lut.as_mut()) {
            if let Some(rel) = place(lut, "luts") {
                *lut = dir.join(rel);
            }
        }
        if let Some(e) = err {
            return Err(e);
        }
        make_dir(dir, made).map_err(io(dir))?;
        p.save(&file)?;
        Ok(out)
    }
}

/// The files a stored path stands for: itself, or the pictures of a sequence.
fn files(path: &Path) -> Vec<PathBuf> {
    match yarumi_media::Numbered::parse(path) {
        Some(n) if !path.is_file() => n.files().collect(),
        _ => vec![path.to_path_buf()],
    }
}

/// `create_dir_all`, noting each folder it had to make.
fn make_dir(dir: &Path, made: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let missing: Vec<_> = dir.ancestors().take_while(|d| !d.exists()).collect();
    for d in missing.into_iter().rev() {
        std::fs::create_dir(d)?;
        made.push(d.to_path_buf());
    }
    Ok(())
}

/// Copies `src` to the new file `to`; `go_on` gets the bytes copied so far. Fails with `Interrupted` when
/// told to stop.
fn copy(src: &Path, to: &Path, made: &mut Vec<PathBuf>, go_on: &mut dyn FnMut(u64) -> bool) -> std::io::Result<u64> {
    use std::io::{Read, Write};
    let mut from = std::fs::File::open(src)?;
    let mut file = std::fs::File::create_new(to)?;
    made.push(to.to_path_buf());
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0;
    loop {
        if !go_on(done) {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let n = match from.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        file.write_all(&buf[..n])?;
        done += n as u64;
    }
    if let Ok(t) = from.metadata().and_then(|m| m.modified()) {
        let _ = file.set_modified(t);
    }
    Ok(done)
}

/// `path` relative to `base` when it lies inside it, with `/` separators so the project opens on every
/// platform (Windows accepts `/` too). Names that are not valid UTF-8 keep the absolute path.
pub(crate) fn relative(path: &Path, base: &Path) -> Option<PathBuf> {
    let parts = path
        .strip_prefix(base)
        .ok()?
        .components()
        .map(|c| c.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()?;
    (!parts.is_empty()).then(|| PathBuf::from(parts.join("/")))
}

#[cfg(test)]
mod tests {
    use crate::{Asset, AssetSource, Project};
    use yarumi_core::AssetId;
    use yarumi_media::MediaInfo;

    fn media(p: &mut Project, path: std::path::PathBuf) {
        p.assets.push(Asset {
            id: AssetId::new(),
            name: "m".into(),
            source: AssetSource::Media {
                path,
                info: MediaInfo {
                    container: "mp4".into(),
                    duration: None,
                    bit_rate: 0,
                    video: None,
                    audio: None,
                },
            },
        });
    }

    fn paths(p: &Project) -> Vec<std::path::PathBuf> {
        p.assets
            .iter()
            .filter_map(|a| match &a.source {
                AssetSource::Media { path, .. } => Some(path.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn collect_copies_numbered_pictures() {
        let root = std::env::temp_dir().join(format!("yarumi-collect-numbered-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (folder, text) in [("a", "one"), ("b", "three")] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
            for i in 1..=3 {
                std::fs::write(root.join(folder).join(format!("shot_{i:02}.png")), text).unwrap();
            }
        }
        let mut p = Project::new("Show");
        media(&mut p, root.join("a/shot_[01-03@24].png"));
        media(&mut p, root.join("b/shot_[01-03@24].png"));
        media(&mut p, root.join("b/shot_[01-04@24].png"));
        let to = root.join("out");
        let png = |f: &std::path::Path| f.extension().is_some_and(|e| e == "png");
        // Stopped in the second sequence: nothing stays.
        assert!(p.collect(&to, png, |done, _| done < 12).is_err() && !to.exists());
        let mut most = (0, 0);
        let done = p.collect(&to, png, |a, b| {
            most = (a, b);
            true
        });
        let done = done.unwrap();
        assert_eq!((done.copied, done.bytes, done.missing.len()), (2, 24, 1));
        assert_eq!(most.0, 24);
        assert_eq!(std::fs::read(to.join("media/shot-2/shot_03.png")).unwrap(), b"three");
        let copy = Project::load(&done.project).unwrap();
        for p in &paths(&copy)[..2] {
            assert!(p.starts_with(&to) && yarumi_media::present(p), "{p:?}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn collect_copies_media_without_clobbering_and_the_folder_can_move() {
        let root = std::env::temp_dir().join(format!("yarumi-collect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (a, b) = (root.join("src/a"), root.join("src/b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("clip.mp4"), b"first").unwrap();
        std::fs::write(b.join("clip.mp4"), b"second").unwrap();
        let mut p = Project::new("Show");
        media(&mut p, a.join("clip.mp4"));
        media(&mut p, b.join("clip.mp4"));
        media(&mut p, a.join("clip.mp4")); // the same file twice is copied once
        media(&mut p, root.join("gone.mov"));
        std::fs::write(root.join("id_rsa"), b"secret").unwrap();
        media(&mut p, root.join("id_rsa"));

        let out_dir = root.join("archive");
        let media_only = |f: &std::path::Path| f.extension().is_some_and(|e| e == "mp4" || e == "mov");
        // Cancelled halfway through the second file: only what it made is gone, what was there stays.
        std::fs::create_dir_all(out_dir.join("media")).unwrap();
        std::fs::write(out_dir.join("media/notes.txt"), b"mine").unwrap();
        let cancelled = p.collect(&out_dir, media_only, |done, _| done < 5);
        assert!(
            matches!(cancelled, Err(crate::ProjectError::Cancelled)),
            "{cancelled:?}"
        );
        let left: Vec<_> = std::fs::read_dir(out_dir.join("media"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(left, ["notes.txt"]);
        let fresh = root.join("fresh");
        assert!(p.collect(&fresh, media_only, |_, _| false).is_err());
        assert!(!fresh.exists(), "folders it made are removed too");

        let mut last = (0, 0);
        let got = p
            .collect(&out_dir, media_only, |done, total| {
                last = (done, total);
                true
            })
            .unwrap();
        assert_eq!(last, (11, 11));
        assert_eq!((got.copied, got.bytes), (2, 11));
        assert_eq!(got.missing, [root.join("gone.mov")]);
        assert_eq!(got.skipped, [root.join("id_rsa")]);
        assert!(!out_dir.join("media").join("id_rsa").exists());
        assert!(
            p.collect(&out_dir, media_only, |_, _| true).is_err(),
            "never overwrites an archived project"
        );
        let json = std::fs::read_to_string(out_dir.join(format!("Show.{}", crate::EXTENSION))).unwrap();
        assert!(json.contains("\"media/clip-2.mp4\""), "portable separators: {json}");

        // Moving the folder keeps it working: media paths are stored relative to the project file.
        let moved = root.join("moved");
        std::fs::rename(&out_dir, &moved).unwrap();
        let q = Project::load(&moved.join(format!("Show.{}", crate::EXTENSION))).unwrap();
        let ps = paths(&q);
        assert_eq!(std::fs::read(&ps[0]).unwrap(), b"first");
        assert_eq!(std::fs::read(&ps[1]).unwrap(), b"second");
        assert_eq!(ps[0], ps[2]);
        assert_eq!(ps[1], moved.join("media").join("clip-2.mp4"));
        assert_eq!(ps[3], root.join("gone.mov"));
        assert_eq!(
            std::fs::read(a.join("clip.mp4")).unwrap(),
            b"first",
            "sources are untouched"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
