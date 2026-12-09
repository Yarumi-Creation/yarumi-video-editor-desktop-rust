//! Editing workspace panel sizes: restored at start, stored when a splitter drag ends, and saved under
//! names in the Settings workspace.

use super::App;
use crate::theme::PanelLayout;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::rc::Rc;
use yarumi_ui::{LayoutUi, MainWindow};

fn current(ui: &MainWindow) -> PanelLayout {
    let g = ui.global::<LayoutUi>();
    PanelLayout {
        bin: g.get_bin_width(),
        inspector: g.get_inspector_width(),
        timeline: g.get_timeline_share(),
    }
}

fn show(ui: &MainWindow, l: PanelLayout) {
    let l = l.clamped();
    let g = ui.global::<LayoutUi>();
    g.set_bin_width(l.bin);
    g.set_inspector_width(l.inspector);
    g.set_timeline_share(l.timeline);
}

impl App {
    fn refresh_layouts(&self, ui: &MainWindow) {
        let names: Vec<SharedString> = self.settings.layouts.keys().map(|k| k.as_str().into()).collect();
        ui.global::<LayoutUi>()
            .set_names(ModelRc::from(Rc::new(VecModel::from(names))));
    }

    fn use_layout(&mut self, ui: &MainWindow, l: Option<PanelLayout>) {
        show(ui, l.unwrap_or_default());
        self.settings.layout = l;
        self.save_settings();
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<std::cell::RefCell<App>>) {
    {
        let a = app.borrow();
        if let Some(l) = a.settings.layout {
            show(ui, l);
        }
        a.refresh_layouts(ui);
    }
    let g = ui.global::<LayoutUi>();
    let (a, w) = (app.clone(), ui.as_weak());
    g.on_changed(move || {
        if let Some(ui) = w.upgrade() {
            let mut a = a.borrow_mut();
            a.settings.layout = Some(current(&ui));
            a.save_settings();
        }
    });
    let (a, w) = (app.clone(), ui.as_weak());
    g.on_save(move |name| {
        let Some(ui) = w.upgrade() else { return };
        let mut a = a.borrow_mut();
        let name = name.trim();
        if name.is_empty() {
            return a.status("Type a name for the layout", true);
        }
        a.settings.layouts.insert(name.into(), current(&ui));
        a.save_settings();
        a.refresh_layouts(&ui);
        a.status(format!("Saved the layout \"{name}\""), false);
    });
    let (a, w) = (app.clone(), ui.as_weak());
    g.on_apply(move |name| {
        let Some(ui) = w.upgrade() else { return };
        let mut a = a.borrow_mut();
        let Some(l) = a.settings.layouts.get(name.as_str()).copied() else {
            return a.status(format!("No saved layout \"{name}\""), true);
        };
        a.use_layout(&ui, Some(l));
        a.status(format!("Layout \"{name}\""), false);
    });
    let (a, w) = (app.clone(), ui.as_weak());
    g.on_delete(move |name| {
        let Some(ui) = w.upgrade() else { return };
        let mut a = a.borrow_mut();
        if a.settings.layouts.remove(name.as_str()).is_some() {
            a.save_settings();
            a.refresh_layouts(&ui);
            a.status(format!("Deleted the layout \"{name}\""), false);
        }
    });
    let (a, w) = (app.clone(), ui.as_weak());
    g.on_reset(move || {
        if let Some(ui) = w.upgrade() {
            let mut a = a.borrow_mut();
            a.use_layout(&ui, None);
            a.status("Default panel layout", false);
        }
    });
}
