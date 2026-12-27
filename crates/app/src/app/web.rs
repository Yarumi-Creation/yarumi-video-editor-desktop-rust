//! The "From the web…" panel of the Media workspace: links are looked up and downloaded with yt-dlp
//! (`crate::web`) on a thread, and the finished files imported.

use super::{App, make_thumb, post};
use crate::web::{self, Found, Job, Order};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::thread::JoinHandle;
use yarumi_ui::{MainWindow, WebRow, WebUi};

#[derive(Default)]
pub(super) struct State {
    found: Option<Found>,
    /// Which of the found videos are ticked.
    on: Vec<bool>,
    running: Option<(Arc<Job>, JoinHandle<()>)>,
}

impl App {
    fn web_message(&self, text: impl Into<slint::SharedString>, failed: bool) {
        if let Some(ui) = self.ui.upgrade() {
            let g = ui.global::<WebUi>();
            g.set_message(text.into());
            g.set_failed(failed);
        }
    }

    fn web_folder(&self) -> PathBuf {
        self.settings.web_folder.clone().unwrap_or_else(|| {
            let dirs = directories::UserDirs::new();
            let videos = dirs.as_ref().and_then(|d| d.video_dir().map(PathBuf::from));
            videos
                .or_else(|| dirs.map(|d| d.home_dir().join("Videos")))
                .unwrap_or_default()
                .join("Yarumi")
        })
    }

    fn web_quality(&self) -> usize {
        self.settings
            .web_quality
            .filter(|q| *q < web::QUALITIES.len())
            .unwrap_or(web::DEFAULT_QUALITY)
    }

    fn show_web(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<WebUi>();
        g.set_folder(self.web_folder().display().to_string().into());
        g.set_quality(self.web_quality() as i32);
        g.set_version(
            match web::yt_dlp() {
                Some((v, _)) => format!("yt-dlp {v}"),
                None => "yt-dlp is missing from this build".into(),
            }
            .into(),
        );
        let Some(f) = &self.web.found else {
            return g.set_found("".into());
        };
        let length = |v: &web::Video| v.length.map_or(String::new(), |l| format!(" · {}", web::clock(l)));
        g.set_playlist(f.playlist);
        g.set_found(
            if f.playlist {
                let on = self.web.on.iter().filter(|on| **on).count();
                let first = if f.videos.len() == web::LISTED {
                    "the first "
                } else {
                    ""
                };
                format!("{} · {on} of {first}{} videos", f.title, f.videos.len())
            } else {
                format!("{} · {}{}", f.videos[0].title, f.site, length(&f.videos[0]))
            }
            .into(),
        );
        let list = |name: &str, l: &[String]| match l.len() {
            0 => format!("{name}: none"),
            n => {
                let more = if n > 20 {
                    format!(" and {} more", n - 20)
                } else {
                    String::new()
                };
                format!("{name}: {}{more}", l[..n.min(20)].join(", "))
            }
        };
        g.set_languages(
            if f.playlist {
                String::new()
            } else {
                format!(
                    "{} · {}",
                    list("Subtitles", &f.subtitles),
                    list("automatic", &f.automatic)
                )
            }
            .into(),
        );
        let rows = f.videos.iter().zip(&self.web.on).map(|(v, on)| WebRow {
            text: format!("{}{}", v.title, length(v)).into(),
            on: *on,
        });
        g.set_videos(ModelRc::new(VecModel::from_iter(rows)));
    }

    /// Runs `work` on a thread; `kind` is what the panel shows meanwhile (see `WebUi.busy`).
    fn web_start(&mut self, kind: i32, message: &str, work: impl FnOnce(&Job) + Send + 'static) {
        let job = Arc::new(Job::default());
        self.web_message(message, false);
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<WebUi>().set_busy(kind);
            ui.global::<WebUi>().set_progress(-1.0);
        }
        let mine = job.clone();
        let thread = std::thread::spawn(move || {
            work(&mine);
            post(|a| {
                a.web.running = None;
                if let Some(ui) = a.ui.upgrade() {
                    ui.global::<WebUi>().set_busy(0);
                }
                a.show_web();
            });
        });
        self.web.running = Some((job, thread));
    }

    fn web_look_up(&mut self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let typed = ui.global::<WebUi>().get_link();
        self.web.found = None;
        self.show_web();
        let Some(url) = web::link(&typed).map(String::from) else {
            return self.web_message("This is not a web address; it starts with https://", true);
        };
        self.web_start(1, "Looking up…", move |job| {
            let found = web::look_up(job, &url);
            post(move |a| match found {
                Ok(f) => {
                    a.web.on = vec![true; f.videos.len()];
                    a.web.found = Some(f);
                    a.web_message("", false);
                }
                Err(e) => a.web_message(e, true),
            });
        });
    }

    /// What the panel asks for, or why that cannot be done.
    fn web_order(&self, ui: &MainWindow, f: &Found) -> Result<Order, String> {
        let g = ui.global::<WebUi>();
        let part = g.get_part() && !f.playlist;
        let language = g.get_language().trim().to_string();
        let subtitles = g.get_subtitles() && !part;
        if subtitles && !web::is_language(&language) {
            return Err("Write one language code for the subtitles, such as en or pt-BR".into());
        }
        Ok(Order {
            quality: self.web_quality(),
            subtitles: subtitles.then(|| (language, g.get_automatic())),
            part: if part {
                Some(web::part(&g.get_from(), &g.get_to(), f.videos[0].length)?)
            } else {
                None
            },
        })
    }

    fn web_download(&mut self) {
        let (Some(ui), Some(f)) = (self.ui.upgrade(), &self.web.found) else {
            return;
        };
        let order = match self.web_order(&ui, f) {
            Ok(o) => o,
            Err(e) => return self.web_message(e, true),
        };
        let videos: Vec<_> = f
            .videos
            .iter()
            .zip(&self.web.on)
            .filter(|v| *v.1)
            .map(|v| v.0.clone())
            .collect();
        if videos.is_empty() {
            return self.web_message("No video is ticked", true);
        }
        let (folder, loaded) = (self.web_folder(), self.loaded);
        self.web_start(2, "Starting…", move |job| {
            let (total, mut saved, mut failed) = (videos.len(), 0, Vec::new());
            let (mut without, mut elsewhere) = (0, false);
            for (i, v) in videos.iter().enumerate() {
                let count = if total > 1 {
                    format!("{} of {total}: ", i + 1)
                } else {
                    String::new()
                };
                let title = v.title.clone();
                let show = |percent: Option<f32>, text: String| {
                    let text = format!("{count}{title} — {text}");
                    post(move |a| {
                        a.web_message(text, false);
                        if let Some(ui) = a.ui.upgrade() {
                            ui.global::<WebUi>().set_progress(percent.unwrap_or(-1.0));
                        }
                    });
                };
                show(None, "starting…".into());
                let mut info = None;
                let result = web::download(
                    job,
                    &v.url,
                    &order,
                    &folder,
                    |p| {
                        let i = yarumi_media::probe(p).map_err(|e| e.to_string())?;
                        if i.duration.is_some_and(|d| d.to_f64() <= 0.0) {
                            return Err("it is empty".into());
                        }
                        info = Some(i);
                        Ok(())
                    },
                    show,
                );
                match (result, info) {
                    (Ok(files), Some(info)) => {
                        saved += 1;
                        without += usize::from(order.subtitles.is_some() && files.len() < 2);
                        let path = files[0].clone();
                        let thumb = info.video.is_some().then(|| make_thumb(&path, info.duration)).flatten();
                        post(move |a| {
                            // Another project was opened meanwhile: the file is not that one's.
                            if a.loaded == loaded {
                                a.on_imported(path, Ok(info), thumb);
                            }
                        });
                    }
                    _ if job.cancelled() => break,
                    (Err(e), _) => failed.push(format!("{}: {e}", v.title)),
                    (Ok(_), None) => {}
                }
            }
            let cancelled = job.cancelled();
            post(move |a| {
                elsewhere |= a.loaded != loaded;
                let mut text = match saved {
                    0 => String::new(),
                    n => format!("Saved {n} file(s) in {}", folder.display()),
                };
                let mut add = |t: String| {
                    if !text.is_empty() {
                        text += "\n";
                    }
                    text += &t;
                };
                if saved > 0 && elsewhere {
                    add("Another project was opened meanwhile, so import them from there yourself".into());
                }
                if without > 0 {
                    add(format!("{without} of them came without subtitles in this language"));
                }
                if cancelled {
                    add("Cancelled; nothing unfinished was kept".into());
                }
                let more = failed.len().saturating_sub(5);
                failed.iter().take(5).for_each(|f| add(format!("Failed — {f}")));
                if more > 0 {
                    add(format!("…and {more} more failed"));
                }
                a.web_message(text, !failed.is_empty());
            });
        });
    }

    fn web_update(&mut self) {
        self.web_start(3, "Asking for the latest yt-dlp…", |job| {
            let (text, failed) = match web::update(job, &super::update::curl()) {
                Ok(Some(v)) => (format!("yt-dlp {v} is ready"), false),
                Ok(None) => ("yt-dlp is up to date".into(), false),
                Err(e) => (e, true),
            };
            post(move |a| a.web_message(text, failed));
        });
    }

    fn web_cancel(&self) {
        if let Some((job, _)) = &self.web.running {
            job.cancel();
        }
    }

    /// Ends a running download with everything it started, and waits until its unfinished files are gone.
    pub fn web_quit(&mut self) {
        if let Some((job, thread)) = self.web.running.take() {
            job.cancel();
            let _ = thread.join();
        }
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<RefCell<App>>) {
    let g = ui.global::<WebUi>();
    g.set_qualities(ModelRc::new(VecModel::from_iter(web::QUALITIES.map(Into::into))));
    app.borrow().show_web();
    let a = app.clone();
    g.on_look_up(move || a.borrow_mut().web_look_up());
    let a = app.clone();
    g.on_toggle(move |i| {
        let mut a = a.borrow_mut();
        if let Some(on) = a.web.on.get_mut(i as usize) {
            *on = !*on;
        }
        a.show_web();
    });
    let a = app.clone();
    g.on_all(move |on| {
        let mut a = a.borrow_mut();
        a.web.on.fill(on);
        a.show_web();
    });
    let a = app.clone();
    g.on_set_quality(move |i| {
        let mut a = a.borrow_mut();
        a.settings.web_quality = Some(i as usize);
        a.save_settings();
        a.show_web();
    });
    let a = app.clone();
    g.on_choose_folder(move || {
        let start = a.borrow().web_folder();
        let picked = rfd::FileDialog::new()
            .set_title("Save downloaded videos in")
            .set_directory(start)
            .pick_folder();
        if let Some(dir) = picked {
            let mut a = a.borrow_mut();
            a.settings.web_folder = Some(dir);
            a.save_settings();
            a.show_web();
        }
    });
    let a = app.clone();
    g.on_download(move || a.borrow_mut().web_download());
    let a = app.clone();
    g.on_cancel(move || a.borrow().web_cancel());
    let a = app.clone();
    g.on_update(move || a.borrow_mut().web_update());
}
