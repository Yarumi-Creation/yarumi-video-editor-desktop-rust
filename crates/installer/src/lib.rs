//! Per-user install of Yarumi: unpack the embedded package into a folder, register it with Windows
//! (Start menu shortcut, Settings → Apps entry) and take it away again. Nothing here needs administrator
//! rights, and projects and settings (%APPDATA%\Yarumi) are never touched.

use std::cell::Cell;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

#[cfg(windows)]
pub mod shell;

/// Written into every install; only folders that have it (or are empty) are ever replaced or removed.
pub const MARKER: &str = "yarumi-install.txt";
pub const APP_EXE: &str = "yarumi.exe";
pub const UNINSTALL_EXE: &str = "yarumi-uninstall.exe";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// %LOCALAPPDATA%\Programs\Yarumi, where Windows keeps per-user programs.
pub fn default_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Programs")
        .join("Yarumi")
}

fn refuse(msg: String) -> io::Error {
    io::Error::other(msg)
}

/// A folder Yarumi may install into: missing, empty, or an earlier Yarumi install. Never unknown data.
pub fn check_target(dir: &Path) -> io::Result<()> {
    if !dir.is_absolute() {
        return Err(refuse(format!("{} is not a full path", dir.display())));
    }
    if !dir.exists() {
        return Ok(());
    }
    if !dir.is_dir() {
        return Err(refuse(format!("{} is a file", dir.display())));
    }
    if dir.join(MARKER).is_file() || std::fs::read_dir(dir)?.next().is_none() {
        return Ok(());
    }
    Err(refuse(format!(
        "{} already holds other files and is not a Yarumi install; choose another folder",
        dir.display()
    )))
}

/// Counts how much of the compressed payload has been read, for the progress bar.
struct Counting<'a> {
    data: &'a [u8],
    pos: &'a Cell<usize>,
}

impl Read for Counting<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = (&self.data[self.pos.get()..]).read(buf)?;
        self.pos.set(self.pos.get() + n);
        Ok(n)
    }
}

/// Unpacks `payload` (a .tar.gz of the Yarumi folder) into `dir`, replacing an earlier install there.
/// `progress` gets 0..=1. Returns the installed size in KiB.
pub fn install(payload: &[u8], dir: &Path, mut progress: impl FnMut(f32)) -> io::Result<u64> {
    if payload.is_empty() {
        return Err(refuse(
            "this setup was built without Yarumi inside it (no YARUMI_SETUP_PAYLOAD)".into(),
        ));
    }
    check_target(dir)?;
    if dir.exists() {
        discard(dir).map_err(|e| {
            refuse(format!(
                "could not replace the earlier install in {} ({e}); close Yarumi and try again",
                dir.display()
            ))
        })?;
    }
    std::fs::create_dir_all(dir)?;
    // The marker goes first, so a failed or interrupted install can be retried or removed.
    std::fs::write(
        dir.join(MARKER),
        format!("Yarumi {VERSION} installed by yarumi-setup\n"),
    )?;
    let pos = Cell::new(0);
    let reader = Counting {
        data: payload,
        pos: &pos,
    };
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(reader));
    let mut files = 0;
    for entry in archive.entries()? {
        // unpack_in refuses paths that would leave `dir` (absolute or with ..).
        if entry?.unpack_in(dir)? {
            files += 1;
        }
        progress(pos.get() as f32 / payload.len() as f32);
    }
    if files == 0 || !dir.join(APP_EXE).is_file() {
        return Err(refuse(format!("the package has no {APP_EXE}")));
    }
    progress(1.0);
    Ok(size_kib(dir))
}

fn size_kib(dir: &Path) -> u64 {
    fn walk(p: &Path) -> u64 {
        std::fs::read_dir(p)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| match e.file_type() {
                Ok(t) if t.is_dir() => walk(&e.path()),
                _ => e.metadata().map_or(0, |m| m.len()),
            })
            .sum()
    }
    walk(dir) / 1024
}

/// Removes an install folder, only if it carries the marker.
pub fn remove(dir: &Path) -> io::Result<()> {
    if !dir.join(MARKER).is_file() {
        return Err(refuse(format!(
            "{} is not a Yarumi install (no {MARKER}); nothing removed",
            dir.display()
        )));
    }
    discard(dir)
}

/// A program running from `dir` (Yarumi itself). Windows still lets its folder be renamed, so this is
/// checked before anything is deleted. Processes are asked, not files: opening files to test them makes
/// virus scanners lock them in turn.
#[cfg(windows)]
fn in_use(dir: &Path) -> Option<PathBuf> {
    shell::running_from(dir)
}

#[cfg(not(windows))]
fn in_use(_: &Path) -> Option<PathBuf> {
    None
}

/// Deletes a folder, but only when nothing in it is in use, so an install is never left half removed.
/// The folder is renamed aside first, so a failure part-way leaves a clearly named leftover, not a
/// broken install.
fn discard(dir: &Path) -> io::Result<()> {
    if let Some(p) = in_use(dir) {
        return Err(refuse(format!("{} is in use; close Yarumi first", p.display())));
    }
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let trash = dir.with_file_name(format!(".{name}-removing-{}", std::process::id()));
    std::fs::rename(dir, &trash)?;
    std::fs::remove_dir_all(&trash)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(files: &[(&str, &[u8])]) -> Vec<u8> {
        let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut b = tar::Builder::new(gz);
        for (name, data) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            b.append_data(&mut h, name, *data).unwrap();
        }
        b.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn installs_reinstalls_and_removes_only_its_own_folders() {
        let root = std::env::temp_dir().join(format!("yarumi-installer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("Yarumi");
        let pkg = package(&[("yarumi.exe", b"exe"), ("licenses/a.txt", b"lic")]);

        let mut seen = Vec::new();
        install(&pkg, &dir, |p| seen.push(p)).unwrap();
        assert_eq!(std::fs::read(dir.join("licenses/a.txt")).unwrap(), b"lic");
        assert!(dir.join(MARKER).is_file());
        assert_eq!(seen.last(), Some(&1.0));
        assert!(seen.windows(2).all(|w| w[0] <= w[1]));

        // A reinstall replaces the earlier one, stale files included.
        std::fs::write(dir.join("stale.dll"), b"old").unwrap();
        install(&pkg, &dir, |_| {}).unwrap();
        assert!(!dir.join("stale.dll").exists());

        // Folders with other data are never replaced or removed.
        let other = root.join("Documents");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("thesis.docx"), b"keep").unwrap();
        assert!(install(&pkg, &other, |_| {}).is_err());
        assert!(remove(&other).is_err());
        assert_eq!(std::fs::read(other.join("thesis.docx")).unwrap(), b"keep");

        // A package without the app is refused; so is an empty (payload-less) setup.
        assert!(install(&package(&[("readme.txt", b"x")]), &root.join("x"), |_| {}).is_err());
        assert!(install(&[], &root.join("y"), |_| {}).is_err());
        assert!(install(&pkg, Path::new("relative"), |_| {}).is_err());

        // While a program runs from the install (here a copy of ping standing in for Yarumi) nothing
        // is deleted and the install stays whole.
        #[cfg(windows)]
        {
            let exe = dir.join("yarumi.exe");
            std::fs::copy(r"C:\Windows\System32\PING.EXE", &exe).unwrap();
            let mut running = std::process::Command::new(&exe)
                .args(["-n", "30", "127.0.0.1"])
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(300));
            assert!(remove(&dir).is_err());
            assert!(install(&pkg, &dir, |_| {}).is_err());
            assert!(dir.join(MARKER).is_file() && dir.join("licenses/a.txt").is_file());
            running.kill().unwrap();
            running.wait().unwrap();
        }

        remove(&dir).unwrap();
        assert!(!dir.exists());
        assert_eq!(
            std::fs::read_dir(&root).unwrap().count(),
            2,
            "only Documents and x remain"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
