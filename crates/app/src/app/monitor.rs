//! Looking closer in the program monitor, showing its picture on the whole screen, and saving it as a file.

use super::{APP, App, post};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;
use yarumi_export::Settings;
use yarumi_ui::{MainWindow, PreviewUi};

/// How far the wheel turns (a notch is 60) until the picture is twice as large.
const DOUBLE: f32 = 240.0;

/// How the picture lies in the monitor.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Look {
    /// 1 fits into the monitor.
    pub zoom: f32,
    /// Where its middle is from the monitor's, in widths of the picture that fits.
    x: f32,
    y: f32,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            x: 0.0,
            y: 0.0,
        }
    }
}

impl Look {
    /// Larger or smaller around the point (x, y), measured from the monitor's middle.
    fn turned(self, wheel: f32, (x, y): (f32, f32), aspect: f32) -> Self {
        let zoom = (self.zoom * (wheel / DOUBLE).exp2()).clamp(0.25, 16.0);
        // Back where it fits, exactly.
        let zoom = if (zoom - 1.0).abs() < 0.004 { 1.0 } else { zoom };
        let by = zoom / self.zoom;
        let look = Self {
            zoom,
            x: x - (x - self.x) * by,
            y: y - (y - self.y) * by,
        };
        look.moved((0.0, 0.0), aspect)
    }

    /// Some of the picture always stays in the middle; one that fits stays there whole.
    fn moved(self, (dx, dy): (f32, f32), aspect: f32) -> Self {
        let room = if self.zoom > 1.0 { self.zoom / 2.0 } else { 0.0 };
        let high = room / aspect;
        Self {
            zoom: self.zoom,
            x: (self.x + dx).clamp(-room, room),
            y: (self.y + dy).clamp(-high, high),
        }
    }
}

impl App {
    fn change_look(&mut self, change: impl FnOnce(Look, f32) -> Look) {
        let aspect = self.seq().width.max(1) as f32 / self.seq().height.max(1) as f32;
        self.look = change(self.look, aspect);
        if let Some(ui) = self.ui.upgrade() {
            let g = ui.global::<PreviewUi>();
            g.set_zoom(self.look.zoom);
            g.set_pan_x(self.look.x);
            g.set_pan_y(self.look.y);
            self.refresh_transform(&ui);
        }
    }

    /// Whether the picture filled the screen until now.
    pub(super) fn leave_full(&mut self) -> bool {
        let full = self.ui.upgrade().is_some_and(|ui| ui.global::<PreviewUi>().get_full());
        if full {
            self.toggle_full();
        }
        full
    }

    pub(super) fn toggle_full(&mut self) {
        let Some(ui) = self.ui.upgrade() else { return };
        self.focus_program();
        let g = ui.global::<PreviewUi>();
        let full = !g.get_full();
        g.set_full(full);
        ui.window().set_fullscreen(full);
    }

    /// Writes the frame at `at` in the sequence's own size, from the original files, as an export does.
    fn save_still(&mut self, path: std::path::PathBuf, at: i64) {
        let (project, seq) = (self.project_snapshot(), self.seq().clone());
        if let Err(e) = self.check_target(&path, &project) {
            return self.status(e, true);
        }
        let settings = Settings {
            range: (at, at + 1),
            ..Settings::for_sequence(&seq, path)
        };
        self.status("Saving the frame…", false);
        std::thread::spawn(move || {
            let result = yarumi_export::export(&project, &seq, &settings, |_| true);
            post(move |a| match result {
                Ok(r) if !r.media_errors.is_empty() => a.status(
                    format!(
                        "Saved {}, but {} media file(s) could not be read",
                        r.path.display(),
                        r.media_errors.len()
                    ),
                    true,
                ),
                Ok(r) => a.status(format!("Saved {}", r.path.display()), false),
                Err(e) => a.status(format!("The frame was not saved: {e}"), true),
            });
        });
    }

    /// Asks for a name; from the event loop, as the dialog must not hold the app.
    pub(super) fn ask_still(&mut self) {
        self.focus_program();
        self.transport("stop");
        let at = self.playhead;
        let time = yarumi_core::format_timecode(at, self.seq().rate).replace([':', ';'], "-");
        let name =
            format!("{} {time}.png", self.seq().name).replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '%'], "-");
        let _ = slint::invoke_from_event_loop(move || {
            let picked = rfd::FileDialog::new()
                .add_filter("PNG", &["png"])
                .add_filter("JPEG", &["jpg"])
                .add_filter("TIFF", &["tif"])
                .add_filter("WebP", &["webp"])
                .add_filter("BMP", &["bmp"])
                .set_file_name(name)
                .save_file();
            let app = APP.with(|a| a.borrow().clone());
            let (Some(mut path), Some(app)) = (picked, app) else {
                return;
            };
            // Any other ending would write a film or a sound.
            if !matches!(yarumi_export::output_kind(&path), yarumi_export::Output::Image(_)) {
                path.as_mut_os_string().push(".png");
            }
            app.borrow_mut().save_still(path, at);
        });
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<RefCell<App>>) {
    let g = ui.global::<PreviewUi>();
    let a = app.clone();
    g.on_turn(move |by, x, y| a.borrow_mut().change_look(|l, aspect| l.turned(by, (x, y), aspect)));
    let a = app.clone();
    g.on_pan(move |x, y| a.borrow_mut().change_look(|l, aspect| l.moved((x, y), aspect)));
    let a = app.clone();
    g.on_fit(move || a.borrow_mut().change_look(|_, _| Look::default()));
    let a = app.clone();
    g.on_leave(move || {
        a.borrow_mut().leave_full();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zooming_keeps_the_point_under_the_pointer_and_comes_back() {
        let at = (0.3, -0.1);
        // The place in the picture that is seen at `at`.
        let seen = |l: Look| ((at.0 - l.x) / l.zoom, (at.1 - l.y) / l.zoom);
        let mut l = Look::default();
        for _ in 0..8 {
            let was = seen(l);
            l = l.turned(60.0, at, 1.78);
            let now = seen(l);
            assert!((was.0 - now.0).abs() < 1e-4 && (was.1 - now.1).abs() < 1e-4, "{l:?}");
        }
        assert!((l.zoom - 4.0).abs() < 1e-3);
        for _ in 0..8 {
            l = l.turned(-60.0, at, 1.78);
        }
        assert_eq!(l, Look::default());
    }

    #[test]
    fn the_picture_cannot_be_lost() {
        let far = Look::default().turned(240.0, (0.0, 0.0), 2.0).moved((9.0, -9.0), 2.0);
        assert_eq!((far.x, far.y), (1.0, -0.5));
        assert_eq!(Look::default().moved((9.0, 9.0), 2.0), Look::default());
        let small = far.turned(-9999.0, (0.4, 0.4), 2.0);
        assert_eq!((small.zoom, small.x, small.y), (0.25, 0.0, 0.0));
        assert_eq!(small.turned(99999.0, (0.0, 0.0), 2.0).zoom, 16.0);
    }
}
