//! The project bin: finding, sorting, selecting, renaming and removing items.

use super::{App, effects::open_external};
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use yarumi_core::AssetId;
use yarumi_project::{Asset, AssetSource};
use yarumi_ui::{AssetRow, MainWindow};

#[derive(Default)]
pub struct State {
    find: String,
    /// Place in `SORTS`.
    sort: usize,
    /// Folders that are closed.
    closed: HashSet<String>,
    /// All that are selected; the window's `selected-asset` is the last one of them.
    pub selected: HashSet<AssetId>,
}

const SORTS: [&str; 4] = ["Added", "Name", "Kind", "Length"];

fn kind(a: &Asset) -> u8 {
    match &a.source {
        AssetSource::Media { info, .. } => match (&info.video, &info.audio) {
            (Some(v), _) if v.still => 1,
            (Some(_), _) => 0,
            _ => 2,
        },
        AssetSource::Sequence { .. } => 3,
        _ => 4,
    }
}

fn seconds(a: &Asset) -> f64 {
    match &a.source {
        AssetSource::Media { info, .. } => info.duration.map_or(0.0, yarumi_core::Rational::to_f64),
        _ => 0.0,
    }
}

fn order(sort: usize, a: &Asset, b: &Asset) -> Ordering {
    let name = || a.name.to_lowercase().cmp(&b.name.to_lowercase());
    match sort {
        1 => name(),
        2 => kind(a).cmp(&kind(b)).then_with(name),
        3 => seconds(b).total_cmp(&seconds(a)).then_with(name),
        _ => Ordering::Equal,
    }
}

impl App {
    /// The rows that are shown, from those of all assets in their order.
    pub(super) fn bin_rows(&self, rows: Vec<AssetRow>) -> Vec<AssetRow> {
        let find = self.bin.find.trim().to_lowercase();
        let mut shown: Vec<(&Asset, AssetRow)> = self
            .project
            .assets
            .iter()
            .zip(rows)
            .filter(|(a, r)| a.name.to_lowercase().contains(&find) || r.info.to_lowercase().contains(&find))
            .collect();
        shown.sort_by(|a, b| order(self.bin.sort, a.0, b.0));
        let mut out = Vec::new();
        for (n, folder) in self.folders().into_iter().enumerate() {
            let inside = |a: &Asset| self.project.folders.get(&a.id) == Some(&folder);
            let count = shown.iter().filter(|(a, _)| inside(a)).count();
            if count == 0 {
                continue;
            }
            // What was looked for is shown, also in a closed folder.
            let open = !find.is_empty() || !self.bin.closed.contains(&folder);
            out.push(AssetRow {
                index: -2 - n as i32,
                name: folder.as_str().into(),
                info: format!("{count}").into(),
                open,
                ..Default::default()
            });
            if open {
                let rows = shown.iter().filter(|(a, _)| inside(a));
                out.extend(rows.map(|(_, r)| AssetRow {
                    inside: true,
                    ..r.clone()
                }));
            }
        }
        shown.retain(|(a, _)| !self.project.folders.contains_key(&a.id));
        out.extend(shown.into_iter().map(|(_, r)| r));
        out
    }

    /// Names of the folders in use, in order.
    fn folders(&self) -> Vec<String> {
        let names: std::collections::BTreeSet<_> = self.project.folders.values().cloned().collect();
        names.into_iter().collect()
    }

    /// The folder of a row with a negative index.
    fn folder_at(&self, index: i32) -> Option<String> {
        self.folders().into_iter().nth(usize::try_from(-2 - index).ok()?)
    }

    /// Puts an item and those selected with it into a new folder, or takes all items of a folder out of it.
    fn change_folder(&mut self, index: i32, new: bool) {
        if new {
            let asset = usize::try_from(index).ok().and_then(|i| self.project.assets.get(i));
            let Some(id) = asset.map(|a| a.id) else { return };
            let used = self.folders();
            let name = (1..).map(|n| format!("Folder {n}")).find(|n| !used.contains(n));
            self.file(id, name.expect("unbounded"));
        } else if let Some(folder) = self.folder_at(index) {
            self.project.folders.retain(|_, f| *f != folder);
            self.assets_dirty = true;
        }
        self.refresh();
    }

    fn file(&mut self, id: AssetId, folder: String) {
        for a in self.picked_with(id) {
            self.project.folders.insert(a.id, folder.clone());
        }
        self.assets_dirty = true;
    }

    /// Drops items dragged from the bin onto a folder.
    fn file_dropped(&mut self, index: i32, data: &slint::DataTransfer) {
        if let (Some(id), Some(folder)) = (super::drag::bin_item(data), self.folder_at(index)) {
            self.file(id, folder);
            self.refresh();
        }
    }

    fn pick_asset(&mut self, index: i32, add: bool) {
        if let Some(folder) = self.folder_at(index) {
            if !self.bin.closed.remove(&folder) {
                self.bin.closed.insert(folder);
            }
            return self.refresh();
        }
        let asset = usize::try_from(index).ok().and_then(|i| self.project.assets.get(i));
        let Some(id) = asset.map(|a| a.id) else { return };
        if !add {
            self.bin.selected.clear();
        }
        if !self.bin.selected.insert(id) {
            self.bin.selected.remove(&id);
        }
        if let Some(ui) = self.ui.upgrade() {
            ui.set_selected_asset(index);
        }
        self.refresh();
    }

    /// The item and all selected with it, in the order of the project.
    pub(super) fn picked_with(&self, id: AssetId) -> Vec<Asset> {
        let all = self.bin.selected.contains(&id);
        let mine = |a: &&Asset| a.id == id || all && self.bin.selected.contains(&a.id);
        self.project.assets.iter().filter(mine).cloned().collect()
    }

    fn rename_asset(&mut self, index: i32, name: &str) {
        let name = name.trim();
        if let Some(folder) = self.folder_at(index) {
            if !name.is_empty() {
                // Two of the same name become one.
                let inside = self.project.folders.values_mut().filter(|f| **f == folder);
                inside.for_each(|f| *f = name.into());
                self.assets_dirty = true;
            }
            return self.refresh();
        }
        let asset = usize::try_from(index).ok().and_then(|i| self.project.assets.get_mut(i));
        if let Some(a) = asset.filter(|a| !name.is_empty() && a.name != name) {
            a.name = name.into();
            self.assets_dirty = true;
        }
        self.refresh();
    }

    fn asset_in_use(&self, id: AssetId) -> bool {
        self.editor.uses(id) || self.parked.values().any(|(e, _)| e.uses(id))
    }

    /// Takes items out of the project; their files stay. Those that clips use stay too, also clips that Undo brings back.
    fn remove_assets(&mut self, index: i32) {
        self.sync_project();
        let asset = usize::try_from(index).ok().and_then(|i| self.project.assets.get(i));
        let Some(id) = asset.map(|a| a.id) else { return };
        let all = self.picked_with(id);
        let in_sequences = |id| {
            let mut clips = self
                .project
                .sequences
                .iter()
                .flat_map(|s| &s.tracks)
                .flat_map(|t| &t.clips);
            clips.any(|c| c.asset == id)
        };
        let (kept, gone): (Vec<_>, Vec<_>) = all
            .into_iter()
            .partition(|a| in_sequences(a.id) || self.asset_in_use(a.id));
        let ids: HashSet<AssetId> = gone.iter().map(|a| a.id).collect();
        self.project.assets.retain(|a| !ids.contains(&a.id));
        self.project.manim_links.retain(|l| !ids.contains(&l.asset));
        self.project.marks.retain(|a, _| !ids.contains(a));
        self.project.folders.retain(|a, _| !ids.contains(a));
        self.bin.selected.retain(|a| !ids.contains(a));
        self.assets_dirty |= !ids.is_empty();
        if let Some(ui) = self.ui.upgrade() {
            ui.set_selected_asset(-1);
        }
        let names: Vec<&str> = kept.iter().map(|a| a.name.as_str()).collect();
        if kept.is_empty() {
            self.status(
                format!("Removed {} item(s) from the project; files are not deleted", gone.len()),
                false,
            );
        } else {
            self.status(
                format!(
                    "Kept {}: clips use it, or Undo could bring back clips that do",
                    names.join(", ")
                ),
                true,
            );
        }
        self.refresh();
    }

    fn reveal_asset(&self, index: i32) {
        let asset = usize::try_from(index).ok().and_then(|i| self.project.assets.get(i));
        let Some(AssetSource::Media { path, .. }) = asset.map(|a| &a.source) else {
            return self.status("This item is made by Yarumi and has no file", true);
        };
        let folder: PathBuf = path.parent().map(Into::into).unwrap_or_default();
        if !folder.is_dir() {
            return self.status(format!("{} is not there any more", folder.display()), true);
        }
        if let Err(e) = open_external(folder.as_os_str()) {
            self.status(format!("Could not open the folder: {e}"), true);
        }
    }
}

pub(super) fn wire(ui: &MainWindow, app: &Rc<RefCell<App>>) {
    let a = app.clone();
    ui.on_pick_asset(move |i, add| a.borrow_mut().pick_asset(i, add));
    let a = app.clone();
    ui.on_find_asset(move |text| {
        let mut a = a.borrow_mut();
        a.bin.find = text.into();
        a.refresh();
    });
    let a = app.clone();
    ui.on_folder_asset(move |i, new| a.borrow_mut().change_folder(i, new));
    ui.on_can_file(|data| super::drag::bin_item(&data).is_some());
    let a = app.clone();
    ui.on_file_asset(move |i, data| a.borrow_mut().file_dropped(i, &data));
    ui.set_bin_sort(SORTS[0].into());
    let a = app.clone();
    ui.on_next_bin_sort(move || {
        let mut a = a.borrow_mut();
        a.bin.sort = (a.bin.sort + 1) % SORTS.len();
        if let Some(ui) = a.ui.upgrade() {
            ui.set_bin_sort(SORTS[a.bin.sort].into());
        }
        a.refresh();
    });
    let a = app.clone();
    ui.on_rename_asset(move |i, name| a.borrow_mut().rename_asset(i, &name));
    let a = app.clone();
    ui.on_remove_asset(move |i| a.borrow_mut().remove_assets(i));
    let a = app.clone();
    ui.on_reveal_asset(move |i| a.borrow().reveal_asset(i));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_sort_by_name_without_regard_to_case_and_by_kind() {
        let item = |name: &str, source| Asset {
            id: AssetId::new(),
            name: name.into(),
            source,
        };
        let mut v = [
            item("b", AssetSource::Title {}),
            item("C", AssetSource::Null {}),
            item(
                "A",
                AssetSource::Sequence {
                    id: yarumi_core::SequenceId::new(),
                },
            ),
        ];
        let names = |v: &[Asset]| v.iter().map(|a| a.name.clone()).collect::<String>();
        v.sort_by(|a, b| order(0, a, b));
        assert_eq!(names(&v), "bCA");
        v.sort_by(|a, b| order(1, a, b));
        assert_eq!(names(&v), "AbC");
        v.sort_by(|a, b| order(2, a, b));
        assert_eq!(names(&v), "AbC", "sequences before made items");
    }
}
