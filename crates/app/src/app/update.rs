//! Update notice on the Home page and "Update now". The check asks GitHub for the latest release at most once
//! a day and can be turned off in Settings. Updating runs the same script as the one-line install
//! (install.ps1 / install.sh, built into the program): it downloads and checks the release while Yarumi
//! stays open, then waits for "Restart to update". Nothing is replaced before that.

use super::{App, MainWindow, confirm_discard, post};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::rc::Rc;
use yarumi_ui::UpdateUi;

const REPO: &str = "https://github.com/Yarumi-Creation/yarumi-video-editor-desktop-rust";
const DAY: u64 = 24 * 60 * 60;

/// Another address with the same layout; for trying an update before it is published.
fn repo() -> String {
    std::env::var("YARUMI_REPO_URL").unwrap_or_else(|_| REPO.into())
}

fn parse(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.strip_prefix('v').unwrap_or(version).split('.');
    let v = [
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ];
    parts.next().is_none().then_some(v)
}

fn is_newer(version: &str) -> bool {
    parse(version) > parse(env!("CARGO_PKG_VERSION"))
}

/// Windows 10 and later bring curl; the full path keeps another curl on PATH out of it.
pub(super) fn curl() -> String {
    std::env::var("SystemRoot").map_or_else(|_| "curl".into(), |r| format!(r"{r}\System32\curl.exe"))
}

/// The latest release's version: /releases/latest redirects to /releases/tag/v<version>.
fn latest() -> Option<String> {
    let out = crate::manim::command(&curl())
        .args(["-fsSL", "--max-time", "20", "-o"])
        .arg(if cfg!(windows) { "NUL" } else { "/dev/null" })
        .args(["-w", "%{url_effective}"])
        .arg(format!("{}/releases/latest", repo()))
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let url = String::from_utf8(out.stdout).ok()?;
    let version = url.trim().rsplit('/').next()?.trim_start_matches('v').to_string();
    (out.status.success() && parse(&version).is_some()).then_some(version)
}

/// The folder of a per-user install, which can replace itself. Packages (.deb, .rpm, Arch, Flatpak), the
/// AppImage and portable folders cannot; for them the button opens the download page.
fn install_dir(exe: &Path) -> Option<PathBuf> {
    exe.ancestors()
        .skip(1)
        .take(2) // yarumi.exe on Windows, bin/yarumi on Linux
        .find(|d| d.join("yarumi-install.txt").is_file())
        .map(Path::to_path_buf)
}

fn updater(dir: &Path, version: &str) -> std::io::Result<Child> {
    let mut c = if cfg!(windows) {
        let mut c = crate::manim::command("powershell.exe");
        c.args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(
                "try { & ([scriptblock]::Create($env:YARUMI_UPDATE_SCRIPT)) } \
                 catch { [Console]::Out.WriteLine($_.Exception.Message); exit 1 }",
            )
            .env("YARUMI_UPDATE_SCRIPT", include_str!("../../../../install.ps1"));
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", include_str!("../../../../install.sh")]);
        c
    };
    c.env("YARUMI_VERSION", version)
        .env("YARUMI_UPDATE_PID", std::process::id().to_string())
        .env("YARUMI_UPDATE_DIR", dir)
        .env_remove("YARUMI_UPDATE_FAILED")
        .current_dir(std::env::temp_dir()) // Windows cannot replace a folder a program works in
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
}

/// Reads the script's output up to "ready" (downloaded, checked and unpacked), or returns its last line.
fn wait_ready(out: impl std::io::Read) -> Result<(), String> {
    let mut last = String::new();
    for line in BufReader::new(out).split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line);
        match line.trim() {
            "ready" => return Ok(()),
            "" => {}
            l => last = l.to_string(),
        }
    }
    Err(last)
}

fn own_install() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|e| install_dir(&e))
}

impl App {
    fn update_message(&self, text: &str) {
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<UpdateUi>().set_message(text.into());
        }
    }

    fn show_update(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<UpdateUi>();
        g.set_enabled(!self.settings.no_update_check);
        let offer = !self.settings.no_update_check && is_newer(&self.settings.latest_version);
        g.set_version(
            if offer {
                self.settings.latest_version.as_str()
            } else {
                ""
            }
            .into(),
        );
    }

    fn check_updates(&mut self) {
        self.show_update();
        let now = std::time::SystemTime::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs());
        // A last check in the future (the clock was changed) does not count.
        if self.settings.no_update_check || now.checked_sub(self.settings.update_checked).is_some_and(|s| s < DAY) {
            return;
        }
        std::thread::spawn(move || {
            let Some(version) = latest() else {
                return tracing::info!("could not check for updates");
            };
            post(move |a| {
                a.settings.update_checked = now;
                a.settings.latest_version = version;
                a.save_settings();
                a.show_update();
            });
        });
    }

    fn update_now(&mut self) {
        let version = self.settings.latest_version.clone();
        let Some(dir) = own_install() else {
            let page = format!("{REPO}/releases/latest");
            if let Err(e) = super::effects::open_external(page.as_ref()) {
                self.update_message(&format!("Could not open {page}: {e}"));
            }
            return;
        };
        let mut child = match updater(&dir, &version) {
            Ok(c) => c,
            Err(e) => return self.update_message(&format!("Could not start the update: {e}")),
        };
        let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
        self.set_update_state(1);
        self.update_message("Downloading… You can keep working.");
        std::thread::spawn(move || {
            let result = stdout.map_or(Err(String::new()), wait_ready);
            post(move |a| match result {
                Ok(()) => {
                    a.updater = stdin;
                    a.set_update_state(2);
                    a.update_message("Downloaded and checked. Yarumi closes, updates and opens again.");
                }
                Err(e) => {
                    a.set_update_state(0);
                    a.update_message(&format!("The update could not be downloaded. {e}"));
                }
            });
            let _ = child.wait();
        });
    }

    /// 0 = offered, 1 = downloading, 2 = ready to restart.
    fn set_update_state(&self, state: i32) {
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<UpdateUi>().set_state(state);
        }
    }
}

fn restart(app: &Rc<RefCell<App>>) {
    if app.borrow().export.running() {
        return app
            .borrow()
            .update_message("An export is running; restart when it has finished.");
    }
    if !confirm_discard(app) {
        return;
    }
    let mut a = app.borrow_mut();
    let told = a
        .updater
        .take()
        .is_some_and(|mut s: ChildStdin| s.write_all(b"go\n").is_ok());
    if !told {
        a.set_update_state(0);
        return a.update_message("The update stopped; please try again.");
    }
    a.autosave.clear();
    let _ = slint::quit_event_loop();
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<RefCell<App>>) {
    let g = ui.global::<UpdateUi>();
    g.set_self_update(own_install().is_some());
    let a = app.clone();
    g.on_update(move || a.borrow_mut().update_now());
    let a = app.clone();
    g.on_restart(move || restart(&a));
    let a = app.clone();
    g.on_toggle_check(move || {
        let mut a = a.borrow_mut();
        a.settings.no_update_check = !a.settings.no_update_check;
        a.save_settings();
        a.check_updates();
    });
    app.borrow_mut().check_updates();
    // Set by the update script when it had to start the earlier version again.
    if let Ok(why) = std::env::var("YARUMI_UPDATE_FAILED") {
        app.borrow()
            .update_message(&format!("The update was not installed: {why}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_newer_releases_are_offered() {
        assert!(is_newer("999.0.0") && is_newer("v999.0.0"));
        assert!(!is_newer(env!("CARGO_PKG_VERSION")) && !is_newer("0.1.1"));
        assert!(!is_newer("") && !is_newer("latest") && !is_newer("999.0") && !is_newer("999.0.0-rc1"));
        assert!(parse("0.10.0") > parse("0.9.9"));
    }

    #[test]
    fn only_marked_installs_update_themselves() {
        let root = std::env::temp_dir().join(format!("yarumi-update-test-{}", std::process::id()));
        std::fs::create_dir_all(root.join("a/b/bin")).unwrap();
        assert_eq!(install_dir(&root.join("a/b/bin/yarumi")), None);
        std::fs::write(root.join("a/b/yarumi-install.txt"), "").unwrap();
        assert_eq!(install_dir(&root.join("a/b/bin/yarumi")), Some(root.join("a/b")));
        assert_eq!(install_dir(&root.join("a/b/yarumi.exe")), Some(root.join("a/b")));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_script_reports_ready_or_why_not() {
        assert_eq!(wait_ready(&b"Downloading\r\nready\r\nmore"[..]), Ok(()));
        assert_eq!(
            wait_ready(&b"Downloading\nwrong checksum\n\n"[..]),
            Err("wrong checksum".into())
        );
        assert_eq!(wait_ready(&b""[..]), Err(String::new()));
    }
}
