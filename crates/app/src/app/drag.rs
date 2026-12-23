//! Dragging bin items onto tracks, and transitions and plugins onto clips.

use super::App;
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use yarumi_core::ClipId;
use yarumi_timeline::PlaceMode;
use yarumi_ui::MainWindow;

/// What a drag carries. It never leaves this process, so other applications cannot send one.
#[derive(Clone, Copy)]
enum Dragged {
    /// Row in the bin. Rows are only ever added while a drag is running, so it stays the same item.
    Asset(i32),
    /// Row in the effects list: a transition, or the row that removes it.
    Transition(i32),
    Plugin(i32),
}

impl App {
    /// The clip under a point of the lanes, and its track index.
    fn clip_at(&self, x: f64, y: f64) -> Option<(ClipId, usize)> {
        let (f, track) = (self.view.frame_at(x), self.row_at(y)?.track);
        let t = self.seq().tracks.get(track)?;
        t.clips.iter().find(|c| c.contains(f)).map(|c| (c.id, track))
    }

    fn can_drop(&self, d: Dragged, x: f64, y: f64) -> bool {
        let open = |t: usize| self.seq().tracks.get(t).is_some_and(|t| !t.locked);
        match d {
            Dragged::Asset(_) => self.row_at(y).is_some_and(|r| open(r.track)),
            _ => self.clip_at(x, y).is_some_and(|(_, t)| open(t)),
        }
    }

    fn drop_at(&mut self, d: Dragged, x: f64, y: f64) {
        if !self.can_drop(d, x, y) {
            return;
        }
        if let Dragged::Asset(i) = d {
            if let (Ok(index), Some(track)) = (usize::try_from(i), self.row_at(y).map(|r| r.track)) {
                let frame = self.snap(self.view.frame_at(x).max(0), &HashSet::new()).max(0);
                self.place_asset_at(index, PlaceMode::Overwrite, Some((frame, track)));
            }
            return;
        }
        let Some((clip, _)) = self.clip_at(x, y) else { return };
        // The effect goes on the clip it was dropped on (with its linked sound), which also becomes selected.
        self.selection = self.seq().link_group(clip).into_iter().collect();
        match d {
            Dragged::Transition(i) => self.apply_effect(i),
            Dragged::Plugin(i) => self.add_plugin(i),
            Dragged::Asset(_) => {}
        }
        self.refresh();
    }
}

fn dragged(data: &slint::DataTransfer) -> Option<Dragged> {
    data.user_data()?.downcast_ref::<Dragged>().copied()
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<RefCell<App>>) {
    ui.on_drag_data(move |kind, i| {
        let mut data = slint::DataTransfer::default();
        let what = match kind.as_str() {
            "transition" => Dragged::Transition(i),
            "plugin" => Dragged::Plugin(i),
            _ => Dragged::Asset(i),
        };
        data.set_user_data(Rc::new(what) as Rc<dyn Any>);
        data
    });
    let a = app.clone();
    ui.on_can_drop(move |data, x, y| {
        dragged(&data).is_some_and(|d| a.try_borrow().is_ok_and(|a| a.can_drop(d, x as f64, y as f64)))
    });
    let a = app.clone();
    ui.on_dropped(move |data, x, y| {
        if let Some(d) = dragged(&data) {
            a.borrow_mut().drop_at(d, x as f64, y as f64);
        }
    });
}
