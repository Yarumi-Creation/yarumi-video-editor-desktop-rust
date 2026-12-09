//! Periodic autosave and crash recovery.
//!
//! Each running instance writes `session-<id>.yvproj` into the autosave folder and holds an exclusive
//! lock on `session-<id>.lock` for its lifetime. At startup, session files whose lock can be taken belong
//! to an instance that is no longer running (crash or power loss) and are offered for recovery. A clean
//! save or an explicit discard deletes the session file.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use yarumi_project::Project;

pub const INTERVAL: Duration = Duration::from_secs(60);

pub fn dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "Yarumi", "Yarumi").map(|d| d.data_local_dir().join("autosave"))
}

pub struct Autosave {
    file: Option<PathBuf>,
    _lock: Option<File>,
    last: Instant,
    /// Change key (edit revision, asset count) of the last autosave.
    saved: Option<(u64, usize)>,
}

impl Autosave {
    pub fn start() -> Self {
        let mut this = Self {
            file: None,
            _lock: None,
            last: Instant::now(),
            saved: None,
        };
        let Some(dir) = dir() else {
            tracing::warn!("no data directory; autosave disabled");
            return this;
        };
        let id = uuid::Uuid::new_v4().simple().to_string();
        let lock = std::fs::create_dir_all(&dir)
            .and_then(|()| File::create(dir.join(format!("session-{id}.lock"))))
            .and_then(|f| f.try_lock().map(|()| f).map_err(std::io::Error::other));
        match lock {
            Ok(f) => {
                this._lock = Some(f);
                this.file = Some(dir.join(format!("session-{id}.yvproj")));
            }
            Err(e) => tracing::warn!("autosave disabled: {e}"),
        }
        this
    }

    pub fn due(&self, key: (u64, usize)) -> bool {
        self.file.is_some() && self.saved != Some(key) && self.last.elapsed() >= INTERVAL
    }

    pub fn write(&mut self, project: &Project, key: (u64, usize)) -> Result<(), String> {
        self.last = Instant::now();
        let Some(file) = &self.file else { return Ok(()) };
        project.save(file).map_err(|e| e.to_string())?;
        self.saved = Some(key);
        Ok(())
    }

    /// Removes this session's autosave (after a successful save or an explicit discard).
    pub fn clear(&mut self) {
        self.saved = None;
        if let Some(f) = &self.file {
            remove(f);
        }
    }
}

impl Drop for Autosave {
    fn drop(&mut self) {
        // Reached only on a normal exit; the close handler has already saved or discarded.
        if let Some(f) = &self.file {
            remove(f);
            let _ = std::fs::remove_file(f.with_extension("lock"));
        }
    }
}

fn remove(project_file: &Path) {
    let _ = std::fs::remove_file(project_file);
    let _ = std::fs::remove_file(project_file.with_extension("yvproj.bak"));
}

/// Autosaves left behind by instances that are not running, newest first.
pub fn orphans(dir: &Path) -> Vec<(PathBuf, SystemTime)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(PathBuf, SystemTime)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "yvproj"))
        .filter(|p| {
            // A live instance holds the lock; taking it means the owner is gone.
            File::options()
                .write(true)
                .create(true)
                .truncate(false)
                .open(p.with_extension("lock"))
                .is_ok_and(|f| f.try_lock().is_ok())
        })
        .filter_map(|p| Some((p.clone(), p.metadata().ok()?.modified().ok()?)))
        .collect();
    found.sort_by_key(|(_, t)| std::cmp::Reverse(*t));
    found
}

/// Deletes an orphaned autosave and its lock file.
pub fn discard(project_file: &Path) {
    remove(project_file);
    let _ = std::fs::remove_file(project_file.with_extension("lock"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unlocked_sessions_are_orphans() {
        let dir = std::env::temp_dir().join(format!("yarumi-autosave-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = Project::new("x");
        let live = dir.join("session-live.yvproj");
        let dead = dir.join("session-dead.yvproj");
        p.save(&live).unwrap();
        p.save(&dead).unwrap();
        let lock = File::create(live.with_extension("lock")).unwrap();
        lock.try_lock().unwrap();
        let found: Vec<_> = orphans(&dir).into_iter().map(|(p, _)| p).collect();
        assert_eq!(found, vec![dead.clone()]);
        discard(&dead);
        assert!(!dead.exists() && !dead.with_extension("lock").exists());
        drop(lock);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
