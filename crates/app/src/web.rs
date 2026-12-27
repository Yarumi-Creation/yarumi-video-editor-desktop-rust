//! Videos from the web through yt-dlp: finding the shipped tools, looking a link up, downloading and updating.
//! yt-dlp runs as an external process with a list of arguments (never through a shell) and without the
//! computer's own yt-dlp settings and plugins, which could run commands.

use crate::manim::command;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;

pub const QUALITIES: [&str; 6] = ["Best", "2160p", "1440p", "1080p", "720p", "Sound only"];
pub const DEFAULT_QUALITY: usize = 3;
const SOUND: usize = 5;
/// Videos of a playlist or channel that are listed.
pub const LISTED: usize = 500;
const PINNED: &str = include_str!("../../../packaging/web-tools.txt");
const YT_DLP: &str = "https://github.com/yt-dlp/yt-dlp/releases";
const CANCELLED: &str = "cancelled";

// ------------------------------------------------------------------------------------------ tools

/// Version of the yt-dlp that comes with this version of Yarumi.
fn pinned() -> &'static str {
    PINNED
        .lines()
        .find_map(|l| l.strip_prefix("yt-dlp "))
        .and_then(|l| l.split(' ').next())
        .unwrap_or_default()
}

/// A tool shipped with Yarumi, else (development builds) one on PATH.
fn tool(name: &str) -> Option<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let shipped = std::env::var_os("YARUMI_WEB_TOOLS").map(PathBuf::from).or_else(|| {
        let exe = std::env::current_exe().ok()?;
        let dir = exe.parent()?;
        // ffmpeg.exe needs the DLLs beside it.
        Some(if cfg!(windows) {
            dir.into()
        } else {
            dir.join("../lib/tools")
        })
    });
    shipped
        .into_iter()
        .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()))
        .map(|d| d.join(&file))
        .find(|p| p.is_file())
}

fn data_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "Yarumi", "Yarumi").map(|d| d.data_local_dir().join("web"))
}

/// The newest `yt-dlp-<version>` that "Update yt-dlp" put into `dir`, unless Yarumi ships a newer one by now.
fn updated(dir: &Path, shipped: &str) -> Option<(String, PathBuf)> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let version = name.strip_prefix("yt-dlp-")?;
            let version = version.strip_suffix(std::env::consts::EXE_SUFFIX)?;
            // Versions are dates (2026.12.12, 2026.12.12.1), so they sort as text.
            (is_version(version) && version > shipped).then(|| (version.to_string(), e.path()))
        })
        .max()
}

fn is_version(v: &str) -> bool {
    v.starts_with("20") && v.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// yt-dlp and its version, as far as that is known without starting it.
pub fn yt_dlp() -> Option<(String, PathBuf)> {
    data_dir().and_then(|d| updated(&d, pinned())).or_else(|| {
        let path = tool("yt-dlp")?;
        Some((pinned().into(), path))
    })
}

// --------------------------------------------------------------------------------- what is asked

/// The link when it is a web address; anything else (a file, an option) never reaches yt-dlp.
pub fn link(text: &str) -> Option<&str> {
    let t = text.trim();
    let rest = t.strip_prefix("https://").or_else(|| t.strip_prefix("http://"))?;
    (!rest.is_empty() && !t.contains(|c: char| c.is_whitespace() || c.is_control())).then_some(t)
}

/// Seconds of `90`, `1:30` or `1:02:03.5`.
pub fn seconds(text: &str) -> Option<f64> {
    let parts: Vec<&str> = text.trim().split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    parts.iter().enumerate().try_fold(0.0, |sum, (i, p)| {
        let digits = p
            .chars()
            .all(|c| c.is_ascii_digit() || (c == '.' && i + 1 == parts.len()));
        let v: f64 = p.parse().ok().filter(|_| digits)?;
        (i == 0 || v < 60.0).then_some(sum * 60.0 + v)
    })
}

/// `1:02:03`, as the panel shows lengths.
pub fn clock(secs: f64) -> String {
    let s = secs.round() as u64;
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

/// The part to keep, from the panel's two fields; an empty one means the video's start or end.
pub fn part(from: &str, to: &str, length: Option<f64>) -> Result<(f64, Option<f64>), String> {
    let read = |t: &str| match t.trim() {
        "" => Ok(None),
        t => seconds(t)
            .map(Some)
            .ok_or_else(|| format!("“{t}” is not a time; write 90, 1:30 or 1:02:03")),
    };
    let (from, to) = (read(from)?.unwrap_or(0.0), read(to)?);
    if to.is_some_and(|t| t <= from) {
        return Err("The part must end after it starts".into());
    }
    if length.is_some_and(|l| from >= l) {
        return Err("The part starts after the video's end".into());
    }
    Ok((from, to))
}

pub struct Order {
    pub quality: usize,
    /// Subtitle language, and whether ones made by speech recognition will do.
    pub subtitles: Option<(String, bool)>,
    pub part: Option<(f64, Option<f64>)>,
}

/// Whether `code` is a language code such as `en` or `pt-BR` (yt-dlp would read more as a pattern).
pub fn is_language(code: &str) -> bool {
    !code.is_empty() && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !code.starts_with('-')
}

fn common_args() -> Vec<String> {
    let mut a: Vec<String> = [
        "--ignore-config",
        "--no-plugin-dirs",
        "--encoding",
        "utf-8",
        "--no-playlist",
    ]
    .map(String::from)
    .into();
    if let Some(deno) = tool("deno") {
        a.extend(["--js-runtimes".into(), format!("deno:{}", deno.display())]);
    }
    if let Some(dir) = tool("ffmpeg").and_then(|p| p.parent().map(Path::to_path_buf)) {
        a.extend(["--ffmpeg-location".into(), dir.display().to_string()]);
    }
    a
}

fn look_up_args(url: &str) -> Vec<String> {
    let mut a: Vec<String> = ["-J", "--flat-playlist", "-I"].map(String::from).into();
    a.extend([format!("1:{LISTED}"), "--".into(), url.into()]);
    a
}

/// Finished files go to `done` in the working folder, unfinished ones to a folder in that.
fn download_args(url: &str, o: &Order) -> Vec<String> {
    let mut a: Vec<String> = [
        "-P",
        "home:done",
        "-P",
        "temp:parts",
        "-o",
        "%(title).100B [%(id).50B].%(ext)s",
        "--windows-filenames",
        // Missing subtitles must not cost the video. The files are checked afterwards in any case.
        "--ignore-errors",
        // A live stream would never end.
        "--match-filters",
        "!is_live",
        "--newline",
        "--progress",
        "--progress-template",
        "download:YRP|%(progress.status)s|%(progress.downloaded_bytes)s|%(progress.total_bytes,progress.total_bytes_estimate)s|%(progress.speed)s|%(info.vcodec)s",
    ]
    .map(String::from)
    .into();
    let mut add = |args: &[&str]| a.extend(args.iter().map(|s| s.to_string()));
    match o.quality {
        // Sites without separate sound: from a small version of the video.
        SOUND => add(&["-f", "ba/b[height<=480]/b", "-S", "acodec:aac,channels:2", "-x"]),
        q => {
            // H.264 and AAC play most smoothly while editing; sites offer them up to 1080p.
            match q {
                3 => add(&["-S", "res:1080,vcodec:h264,acodec:aac,channels:2"]),
                4 => add(&["-S", "res:720,vcodec:h264,acodec:aac,channels:2"]),
                1 => add(&["-S", "res:2160,channels:2"]),
                2 => add(&["-S", "res:1440,channels:2"]),
                _ => {}
            }
            add(&["--merge-output-format", "mp4/mkv"]);
        }
    }
    if let Some((language, automatic)) = &o.subtitles {
        add(&["--write-subs", "--sub-langs", language, "--convert-subs", "srt"]);
        if *automatic {
            add(&["--write-auto-subs"]);
        }
    }
    if let Some((from, to)) = o.part {
        let to = to.map_or("inf".into(), |t| t.to_string());
        add(&["--download-sections", &format!("*{from}-{to}")]);
    }
    add(&["--", url]);
    a
}

// ------------------------------------------------------------------------------- what is answered

#[derive(Debug, Clone, PartialEq)]
pub struct Video {
    pub url: String,
    pub title: String,
    pub length: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub title: String,
    pub site: String,
    pub videos: Vec<Video>,
    pub playlist: bool,
    /// Languages with subtitles, and with automatic ones.
    pub subtitles: Vec<String>,
    pub automatic: Vec<String>,
}

fn found(json: &str) -> Result<Found, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("yt-dlp's answer could not be read: {e}"))?;
    let text = |v: &Value, key: &str| v[key].as_str().unwrap_or_default().to_string();
    let live = |v: &Value| {
        v["is_live"] == Value::Bool(true) || matches!(v["live_status"].as_str(), Some("is_live" | "is_upcoming"))
    };
    let video = |v: &Value| {
        let url = ["webpage_url", "url"].iter().find_map(|k| link(v[*k].as_str()?))?;
        let title = Some(text(v, "title")).filter(|t| !t.is_empty());
        Some(Video {
            url: url.into(),
            title: title.unwrap_or_else(|| url.into()),
            length: v["duration"].as_f64(),
        })
    };
    let languages = |key: &str| {
        let all = v[key].as_object().into_iter().flat_map(|o| o.keys().cloned());
        all.filter(|l| is_language(l) && l != "live-chat").collect()
    };
    let playlist = v["entries"].is_array();
    let mut videos = Vec::new();
    // A channel holds playlists of its own (videos, shorts, …).
    let mut lists = vec![&v];
    while let Some(list) = lists.pop() {
        for e in list["entries"].as_array().into_iter().flatten().filter(|e| !live(e)) {
            if e["entries"].is_array() {
                lists.push(e);
            } else {
                videos.extend(video(e));
            }
        }
    }
    if !playlist {
        if live(&v) {
            return Err("This is a live stream; it can be downloaded once it has ended".into());
        }
        videos.extend(video(&v));
    }
    if videos.is_empty() {
        return Err("No video was found at this link".into());
    }
    videos.truncate(LISTED);
    Ok(Found {
        title: text(&v, "title"),
        site: text(&v, "extractor_key"),
        videos,
        playlist,
        subtitles: languages("subtitles"),
        automatic: languages("automatic_captions"),
    })
}

/// Percent (when the size is known) and a line for the panel, from yt-dlp's progress output.
fn progress(line: &str) -> Option<(Option<f32>, String)> {
    let mut f = line.trim().strip_prefix("YRP|")?.split('|');
    let (status, done) = (f.next()?, f.next()?.parse::<f64>().ok());
    let (total, speed) = (f.next()?.parse::<f64>().ok(), f.next()?.parse::<f64>().ok());
    if status == "finished" {
        return Some((None, "Finishing…".into()));
    }
    let what = if f.next() == Some("none") { "Sound" } else { "Picture" };
    let done = done?;
    let percent = total
        .filter(|t| *t > 0.0)
        .map(|t| (done / t * 100.0).clamp(0.0, 100.0) as f32);
    let mut text = match percent {
        Some(p) => format!("{what} {p:.0} %"),
        None => format!("{what} {:.1} MB", done / 1e6),
    };
    if let Some(s) = speed {
        text += &format!(" · {:.1} MB/s", s / 1e6);
    }
    Some((percent, text))
}

/// yt-dlp's last error in plain words, with the original after it.
fn explain(stderr: &str) -> String {
    let error = stderr.lines().rev().find_map(|l| l.trim().strip_prefix("ERROR:"));
    let Some(error) = error.map(str::trim) else {
        return "yt-dlp stopped without saying why".into();
    };
    let low = error.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| low.contains(w));
    let plain = if has(&["unsupported url"]) {
        "This site or page is not supported"
    } else if has(&["drm"]) {
        "This video is copy-protected and cannot be downloaded"
    } else if has(&[
        "failed to resolve",
        "getaddrinfo",
        "network is unreachable",
        "timed out",
        "connection refused",
    ]) {
        "The site could not be reached; check the link and your internet connection"
    } else if has(&["private video", "video is private"]) {
        "This video is private"
    } else if has(&[
        "sign in",
        "log in",
        "login",
        "cookies",
        "members-only",
        "confirm your age",
    ]) {
        "This video needs you to be signed in, which Yarumi does not do"
    } else if has(&["unavailable", "removed", "http error 404", "not available"]) {
        "This video is not available"
    } else if has(&["http error 403", "http error 429"]) {
        "The site refused the download; try again a little later"
    } else if has(&["no space left", "not enough space"]) {
        "The disk is full"
    } else {
        "The site's answer was not understood; Update yt-dlp often fixes this"
    };
    let error: String = error.chars().take(300).collect();
    format!("{plain} ({error})")
}

// ----------------------------------------------------------------------------------------- running

/// A running look-up, download or update. Cancelling ends yt-dlp and everything it started.
#[derive(Default)]
pub struct Job(Mutex<(bool, Option<u32>)>);

impl Job {
    pub fn cancel(&self) {
        let mut j = self.0.lock().unwrap_or_else(|e| e.into_inner());
        j.0 = true;
        if let Some(pid) = j.1.take() {
            // yt-dlp's own program starts a second one, and that starts ffmpeg and Deno.
            let _ = if cfg!(windows) {
                let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
                command(&format!(r"{root}\System32\taskkill.exe"))
                    .args(["/T", "/F", "/PID", &pid.to_string()])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
            } else {
                command("kill").args(["-KILL", "--", &format!("-{pid}")]).status()
            };
        }
    }

    pub fn cancelled(&self) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).0
    }

    /// Runs a program in `cwd`, handing over each line it prints. Returns what it wrote as errors and whether it
    /// succeeded.
    fn run(
        &self,
        program: &Path,
        args: &[String],
        cwd: &Path,
        mut line: impl FnMut(&str),
    ) -> Result<(bool, String), String> {
        let mut c = command(&program.display().to_string());
        // yt-dlp unpacks itself there, and leaves that behind when it is stopped.
        let tmp = Scratch::new(&std::env::temp_dir())?;
        c.args(args).current_dir(cwd);
        c.envs(["TMPDIR", "TMP", "TEMP"].map(|v| (v, &tmp.0)));
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        let mut child = {
            let mut j = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if j.0 {
                return Err(CANCELLED.into());
            }
            let child = c
                .spawn()
                .map_err(|e| format!("could not start {}: {e}", program.display()))?;
            j.1 = Some(child.id());
            child
        };
        let err = child.stderr.take().map(|mut e| {
            std::thread::spawn(move || {
                let mut all = Vec::new();
                let _ = e.read_to_end(&mut all);
                String::from_utf8_lossy(&all).into_owned()
            })
        });
        if let Some(out) = child.stdout.take() {
            for l in BufReader::new(out).split(b'\n').map_while(Result::ok) {
                line(&String::from_utf8_lossy(&l));
            }
        }
        let err = err.and_then(|t| t.join().ok()).unwrap_or_default();
        self.0.lock().unwrap_or_else(|e| e.into_inner()).1 = None;
        let status = child.wait().map_err(|e| e.to_string())?;
        if self.cancelled() {
            return Err(CANCELLED.into());
        }
        Ok((status.success(), err))
    }
}

/// A new folder that is removed with all it holds when it goes out of scope.
struct Scratch(PathBuf);

impl Scratch {
    fn new(parent: &Path) -> Result<Self, String> {
        let dir = parent.join(format!(".yarumi-web-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Windows frees the files of a stopped program a moment later.
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        tracing::warn!("could not remove {}", self.0.display());
    }
}

fn program() -> Result<PathBuf, String> {
    yt_dlp()
        .map(|t| t.1)
        .ok_or_else(|| "This build of Yarumi comes without yt-dlp; Update yt-dlp downloads it".into())
}

pub fn look_up(job: &Job, url: &str) -> Result<Found, String> {
    let dir = Scratch::new(&std::env::temp_dir())?;
    let args = [common_args(), look_up_args(url)].concat();
    let mut json = String::new();
    let (ok, err) = job.run(&program()?, &args, &dir.0, |l| json.push_str(l))?;
    if ok { found(&json) } else { Err(explain(&err)) }
}

/// Downloads one video into `folder` and returns the new files, the video first. `check` tells whether a file is
/// usable: yt-dlp calls some failed cuts a success.
pub fn download(
    job: &Job,
    url: &str,
    order: &Order,
    folder: &Path,
    check: impl FnOnce(&Path) -> Result<(), String>,
    mut on_progress: impl FnMut(Option<f32>, String),
) -> Result<Vec<PathBuf>, String> {
    // Inside the folder, so that finished files only need renaming.
    let dir = Scratch::new(folder)?;
    let args = [common_args(), download_args(url, order)].concat();
    let is_srt = |p: &PathBuf| p.extension().is_some_and(|e| e == "srt");
    let mut run = || -> Result<(Vec<PathBuf>, String), String> {
        let (_, err) = job.run(&program()?, &args, &dir.0, |l| {
            if let Some((percent, text)) = progress(l) {
                on_progress(percent, text);
            }
        })?;
        let done = std::fs::read_dir(dir.0.join("done"));
        let files = done.into_iter().flatten().flatten().map(|e| e.path());
        Ok((files.filter(|p| p.is_file()).collect(), err))
    };
    let (mut files, mut err) = run()?;
    // YouTube refuses the address it has just given now and then; a new one usually works.
    if files.iter().all(is_srt) && err.contains("HTTP Error 403") {
        (files, err) = run()?;
    }
    files.sort_by_key(is_srt);
    let main = files.first().filter(|p| !is_srt(p)).ok_or_else(|| explain(&err))?;
    check(main).map_err(|e| format!("the download is not usable: {e}"))?;
    place(&files, folder)
}

/// Moves the files into `folder`, all with the same number after their name when one of them exists already.
fn place(files: &[PathBuf], folder: &Path) -> Result<Vec<PathBuf>, String> {
    let main = files.first().and_then(|f| f.file_stem()).unwrap_or_default();
    let main = main.to_string_lossy();
    let targets = |n: usize| -> Vec<PathBuf> {
        let named = files.iter().map(|f| {
            let name = f.file_name().unwrap_or_default().to_string_lossy();
            match name.strip_prefix(&*main) {
                Some(rest) if n > 1 => folder.join(format!("{main} ({n}){rest}")),
                _ => folder.join(&*name),
            }
        });
        named.collect()
    };
    let to = (1..1000)
        .map(targets)
        .find(|t| t.iter().all(|p| !p.exists()))
        .ok_or("too many files with this name")?;
    for (from, to) in files.iter().zip(&to) {
        std::fs::rename(from, to).map_err(|e| format!("could not write {}: {e}", to.display()))?;
    }
    Ok(to)
}

// ---------------------------------------------------------------------------------------- updating

/// The checksum of `file` in a `SHA2-256SUMS` list.
fn listed_sum<'a>(sums: &'a str, file: &str) -> Option<&'a str> {
    sums.lines().find_map(|l| {
        let (sum, name) = l.split_once(char::is_whitespace)?;
        (name.trim().trim_start_matches('*') == file && sum.len() == 64).then_some(sum)
    })
}

/// A 64-digit SHA-256 in the output of the system's checksum program.
fn printed_sum(out: &str) -> Option<String> {
    out.split_whitespace()
        .find(|w| w.len() == 64 && w.chars().all(|c| c.is_ascii_hexdigit()))
        .map(str::to_lowercase)
}

/// Downloads yt-dlp's latest release into Yarumi's data folder, checked and started once. Returns its version, or
/// `None` when the one in use is the latest already.
pub fn update(job: &Job, curl: &str) -> Result<Option<String>, String> {
    let file = match std::env::consts::OS {
        "windows" => "yt-dlp.exe",
        "macos" => "yt-dlp_macos",
        _ => "yt-dlp_linux",
    };
    let data = data_dir().ok_or("no data folder")?;
    let dir = Scratch::new(&data)?;
    let get = |url: String, name: &str| {
        let args = [
            "-fsSL",
            "--proto",
            "=https",
            "--connect-timeout",
            "20",
            "-o",
            name,
            &url,
        ]
        .map(String::from);
        let (ok, err) = job.run(Path::new(curl), &args, &dir.0, |_| {})?;
        ok.then_some(())
            .ok_or_else(|| format!("yt-dlp's page could not be reached ({})", err.trim()))
    };
    let mut address = String::new();
    let args = [
        "-fsSL",
        "--connect-timeout",
        "20",
        "-o",
        "page",
        "-w",
        "%{url_effective}",
    ];
    let args: Vec<_> = args
        .iter()
        .map(|s| s.to_string())
        .chain([format!("{YT_DLP}/latest")])
        .collect();
    job.run(Path::new(curl), &args, &dir.0, |l| address.push_str(l))?;
    let version = address.trim().rsplit('/').next().unwrap_or_default().to_string();
    if !is_version(&version) {
        return Err("yt-dlp's page could not be reached".into());
    }
    let in_use = yt_dlp();
    if in_use.is_some_and(|(v, _)| v >= version) {
        return Ok(None);
    }
    get(format!("{YT_DLP}/download/{version}/SHA2-256SUMS"), "sums")?;
    get(format!("{YT_DLP}/download/{version}/{file}"), file)?;
    let sums = std::fs::read_to_string(dir.0.join("sums")).map_err(|e| e.to_string())?;
    let (hasher, args) = match std::env::consts::OS {
        "windows" => ("certutil", vec!["-hashfile", file, "SHA256"]),
        "macos" => ("shasum", vec!["-a", "256", file]),
        _ => ("sha256sum", vec![file]),
    };
    let mut out = String::new();
    let args: Vec<_> = args.into_iter().map(String::from).collect();
    job.run(Path::new(hasher), &args, &dir.0, |l| out = format!("{out}{l}\n"))?;
    let sum = printed_sum(&out).ok_or("the download could not be checked")?;
    if listed_sum(&sums, file) != Some(&sum) {
        return Err("the downloaded yt-dlp does not match its checksum; nothing was changed".into());
    }
    let new = dir.0.join(file);
    #[cfg(unix)]
    std::fs::set_permissions(&new, std::os::unix::fs::PermissionsExt::from_mode(0o755)).map_err(|e| e.to_string())?;
    let mut says = String::new();
    let (ok, err) = job.run(&new, &["--version".into()], &dir.0, |l| says.push_str(l.trim()))?;
    if !ok || says != version {
        return Err(format!(
            "the new yt-dlp does not start; nothing was changed ({})",
            err.trim()
        ));
    }
    let old = updated(&data, "");
    let target = data.join(format!("yt-dlp-{version}{}", std::env::consts::EXE_SUFFIX));
    std::fs::rename(&new, &target).map_err(|e| format!("could not write {}: {e}", target.display()))?;
    if let Some((_, old)) = old {
        let _ = std::fs::remove_file(old);
    }
    Ok(Some(version))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(quality: usize) -> Order {
        Order {
            quality,
            subtitles: None,
            part: None,
        }
    }

    #[test]
    fn only_web_addresses_reach_yt_dlp() {
        assert_eq!(
            link(" https://example.com/a?b=c&d=%20 "),
            Some("https://example.com/a?b=c&d=%20")
        );
        for bad in [
            "",
            "https://",
            "--exec=calc",
            "file:///etc/passwd",
            "ytsearch:cats",
            "http://a b",
            "http://a\n--exec",
        ] {
            assert_eq!(link(bad), None, "{bad:?}");
        }
        let args = download_args("https://example.com/\"$(x)", &order(3));
        assert_eq!(args[args.len() - 2..], ["--", "https://example.com/\"$(x)"]);
        assert!(common_args().starts_with(&["--ignore-config".into(), "--no-plugin-dirs".into()]));
    }

    #[test]
    fn options_become_arguments() {
        let has = |o: &Order, want: &[&str]| download_args("http://x", o).windows(want.len()).any(|w| w == want);
        assert!(has(&order(3), &["-S", "res:1080,vcodec:h264,acodec:aac,channels:2"]));
        assert!(has(&order(SOUND), &["-x"]) && !has(&order(3), &["-x"]));
        assert!(!has(&order(0), &["-S"]) && !has(&order(0), &["--write-subs"]));
        let mut o = order(1);
        o.subtitles = Some(("pt-BR".into(), true));
        o.part = Some((3.5, None));
        assert!(has(&o, &["--sub-langs", "pt-BR"]) && has(&o, &["--write-auto-subs"]));
        assert!(has(&o, &["--download-sections", "*3.5-inf"]));
        assert!(
            is_language("en") && !is_language("") && !is_language(".*") && !is_language("-en") && !is_language("en,de")
        );
    }

    #[test]
    fn times_are_read() {
        assert_eq!(seconds("90"), Some(90.0));
        assert_eq!(seconds("1:02:03.5"), Some(3723.5));
        for bad in ["", "1:", "a", "-1", "1:75", "1:2:3:4", "1.5:10", "inf", "1e3"] {
            assert_eq!(seconds(bad), None, "{bad:?}");
        }
        assert_eq!(clock(3723.4), "1:02:03");
        assert_eq!(part("", "0:10", Some(60.0)), Ok((0.0, Some(10.0))));
        assert!(part("10", "5", None).is_err() && part("70", "", Some(60.0)).is_err() && part("x", "", None).is_err());
    }

    #[test]
    fn answers_are_read() {
        let one = found(
            r#"{"title":"A","extractor_key":"Youtube","duration":12.5,"webpage_url":"https://y/1","is_live":false,
            "subtitles":{"en":[],"live_chat":[]},"automatic_captions":{"de":[]}}"#,
        )
        .unwrap();
        assert_eq!(
            (one.playlist, one.videos.len(), one.videos[0].length),
            (false, 1, Some(12.5))
        );
        assert_eq!(
            (one.subtitles, one.automatic),
            (vec!["en".to_string()], vec!["de".to_string()])
        );
        let list = found(
            r#"{"title":"L","entries":[{"title":"a","url":"https://y/1","duration":null},{"url":"file:///x"},
            {"title":"live","url":"https://y/2","live_status":"is_live"},{"entries":[{"url":"https://y/3"}]}]}"#,
        )
        .unwrap();
        let urls: Vec<_> = list.videos.iter().map(|v| v.url.as_str()).collect();
        assert_eq!((list.playlist, urls), (true, vec!["https://y/1", "https://y/3"]));
        for bad in [
            "null",
            "",
            r#"{"entries":[]}"#,
            r#"{"webpage_url":"https://y/1","is_live":true}"#,
        ] {
            assert!(found(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn progress_and_errors_are_worded() {
        let (p, t) = progress("YRP|downloading|500000|1000000|2000000.5|avc1").unwrap();
        assert_eq!((p, t.as_str()), (Some(50.0), "Picture 50 % · 2.0 MB/s"));
        let (p, t) = progress("YRP|downloading|500000|NA|NA|none").unwrap();
        assert_eq!((p, t.as_str()), (None, "Sound 0.5 MB"));
        assert_eq!(progress("[download] 5%"), None);
        assert!(explain("WARNING: x\nERROR: Unsupported URL: https://e/").starts_with("This site or page"));
        assert!(explain("ERROR: [youtube] x: This video is unavailable").starts_with("This video is not available"));
        assert!(explain("ERROR: [x] odd").contains("Update yt-dlp"));
    }

    #[test]
    fn updates_are_checked_and_chosen() {
        let sum = "4ecf269cf8d492df9a1e5c8b52658a2b531bb18cb7739045229707fa3d8c76b6";
        let sums = format!("{}  yt-dlp\n{sum}  yt-dlp.exe\n", "0".repeat(64));
        assert_eq!(listed_sum(&sums, "yt-dlp.exe"), Some(sum));
        assert_eq!(listed_sum(&sums, "yt-dlp_linux"), None);
        let said = format!("SHA256 hash of yt-dlp.exe:\n{}\nCertUtil: done", sum.to_uppercase());
        assert_eq!(printed_sum(&said).as_deref(), Some(sum));
        assert!(is_version(pinned()));
        let dir = Scratch::new(&std::env::temp_dir()).unwrap();
        let exe = std::env::consts::EXE_SUFFIX;
        for v in ["2026.01.02", "2026.03.04.1", "2026.03.04", "x"] {
            std::fs::write(dir.0.join(format!("yt-dlp-{v}{exe}")), "").unwrap();
        }
        assert_eq!(
            updated(&dir.0, "2026.02.01").map(|u| u.0).as_deref(),
            Some("2026.03.04.1")
        );
        assert_eq!(updated(&dir.0, "2026.04.01"), None);
    }

    #[test]
    fn files_never_replace_others() {
        let dir = Scratch::new(&std::env::temp_dir()).unwrap();
        for (n, want) in ["a [1].mp4", "a [1] (2).mp4", "a [1] (3).mp4"].iter().enumerate() {
            let done = dir.0.join(format!("done{n}"));
            std::fs::create_dir(&done).unwrap();
            let files = ["a [1].mp4", "a [1].en.srt"].map(|f| done.join(f));
            files.iter().for_each(|f| std::fs::write(f, n.to_string()).unwrap());
            let to = place(&files, &dir.0).unwrap();
            assert_eq!(to[0], dir.0.join(want));
            assert_eq!(std::fs::read_to_string(&to[0]).unwrap(), n.to_string());
            assert_eq!(
                to[1].file_name().unwrap().to_string_lossy().replace(".en.srt", ".mp4"),
                *want
            );
        }
    }

    /// The real yt-dlp against a web server on this computer: whole, part, sound only, missing and cancelled.
    #[test]
    fn downloads_from_a_local_server() {
        use std::io::Write;
        let (Some(_), Some(ffmpeg), Some(_)) = (yt_dlp(), tool("ffmpeg"), tool("ffprobe")) else {
            return eprintln!("SKIPPED: needs yt-dlp, ffmpeg and ffprobe");
        };
        let dir = Scratch::new(&std::env::temp_dir()).unwrap();
        let clip = dir.0.join("clip.mp4");
        let made = command(&ffmpeg.display().to_string())
            .args(
                "-v error -f lavfi -i testsrc2=s=320x180:r=25:d=20 -f lavfi -i sine=d=20 -c:v libx264 -g 25 -c:a aac"
                    .split(' '),
            )
            .arg(&clip)
            .status();
        if !made.is_ok_and(|s| s.success()) {
            return eprintln!("SKIPPED: ffmpeg could not make the test video");
        }
        let data = std::sync::Arc::new(std::fs::read(&clip).unwrap());
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        let refused = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        std::thread::spawn(move || {
            for mut s in server.incoming().flatten() {
                let (data, refused) = (data.clone(), refused.clone());
                std::thread::spawn(move || {
                    let mut head = String::new();
                    let mut r = BufReader::new(s.try_clone().unwrap());
                    while r.read_line(&mut head).is_ok_and(|n| n > 2) {}
                    let head = head.to_lowercase();
                    if head.contains("/none") {
                        return drop(
                            s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
                        );
                    }
                    if head.contains("/moody") && !refused.swap(true, std::sync::atomic::Ordering::SeqCst) {
                        return drop(
                            s.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
                        );
                    }
                    let range = head
                        .split("range: bytes=")
                        .nth(1)
                        .and_then(|r| r.lines().next()?.split_once('-'));
                    let last = data.len() - 1;
                    let (a, b) = range.map_or((0, last), |(a, b)| {
                        (a.parse().unwrap(), b.trim().parse().unwrap_or(last))
                    });
                    let b = b.min(last);
                    let status = if range.is_some() {
                        "206 Partial Content"
                    } else {
                        "200 OK"
                    };
                    let _ = write!(
                        s,
                        "HTTP/1.1 {status}\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len(),
                        b + 1 - a
                    );
                    if head.starts_with("head") {
                        return;
                    }
                    for piece in data[a..=b].chunks(20_000) {
                        if head.contains("/slow") {
                            std::thread::sleep(std::time::Duration::from_millis(500));
                        }
                        if s.write_all(piece).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        let out = dir.0.join("out");
        std::fs::create_dir(&out).unwrap();
        let seconds = |p: &Path| {
            yarumi_media::probe(p)
                .ok()
                .and_then(|i| i.duration)
                .map_or(0.0, |d| d.to_f64())
        };
        let check = |p: &Path| yarumi_media::probe(p).map(|_| ()).map_err(|e| e.to_string());
        let (url, job) = (format!("{base}/clip.mp4"), Job::default());
        let get = |o: Order| download(&job, &url, &o, &out, check, |_, _| {}).unwrap();

        let f = look_up(&job, &url).unwrap();
        assert_eq!((f.title.as_str(), f.videos.len(), f.playlist), ("clip", 1, false));
        assert!((seconds(&get(order(3))[0]) - 20.0).abs() < 0.2);
        let mut cut = order(3);
        cut.part = Some((3.5, Some(7.0)));
        let cut = seconds(&get(cut)[0]);
        assert!((3.4..4.8).contains(&cut), "{cut}");
        let sound = yarumi_media::probe(&get(order(SOUND))[0]).unwrap();
        assert!(sound.video.is_none() && sound.audio.is_some());
        // Refused once, then given.
        download(&job, &format!("{base}/moody.mp4"), &order(3), &out, check, |_, _| {}).unwrap();
        let missing = look_up(&job, &format!("{base}/none.mp4")).unwrap_err();
        assert!(missing.starts_with("This video is not available"), "{missing}");
        assert_eq!(
            std::fs::read_dir(&out).unwrap().count(),
            4,
            "only the finished files are left"
        );

        let job = std::sync::Arc::new(Job::default());
        let stop = job.clone();
        let mut started = false;
        let begun = std::time::Instant::now();
        let slow = download(&job, &format!("{base}/slow.mp4"), &order(3), &out, check, |_, _| {
            if !std::mem::replace(&mut started, true) {
                let stop = stop.clone();
                std::thread::spawn(move || stop.cancel());
            }
        });
        assert_eq!(slow.unwrap_err(), CANCELLED);
        assert!(started && begun.elapsed().as_secs() < 15, "{:?}", begun.elapsed());
        assert_eq!(
            std::fs::read_dir(&out).unwrap().count(),
            4,
            "a cancelled download leaves nothing"
        );
    }
}
