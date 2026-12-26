//! Local collection views. Persistence, synchronization and navigation belong to the parent.

mod custom_lists;
mod editor;
mod filtering;
mod manual;
mod manual_detail;
mod metadata;
mod statistics;
mod view;
mod visibility;
mod widgets;

#[cfg(test)]
mod tests;

use zanui::backend::{
    cache::{AnimePage, MediaKind},
    library::ListStatus,
};

use editor::Editor;
use filtering::Sort;

pub(super) use manual::{ManualAction, ManualLibrary};
pub(super) use metadata::title as library_title;
pub use statistics::statistics;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum View {
    #[default]
    Grid,
    Table,
}

#[derive(Default, PartialEq, Eq)]
pub(super) enum Section {
    #[default]
    Titles,
    UpNext,
    MyLists,
}

#[derive(Default)]
pub struct CollectionUi {
    manual: bool,
    media_kind: Option<MediaKind>,
    status: Option<ListStatus>,
    section: Section,
    custom_lists: custom_lists::ListUi,
    search: String,
    favorites_only: bool,
    sort: Sort,
    index_cache: Option<filtering::IndexCache>,
    view: View,
    editing: Option<Editor>,
    removal_requested: Option<u32>,
}

impl CollectionUi {
    pub(super) fn set_section(&mut self, section: Section) {
        self.section = section;
    }

    pub(in crate::frontend) fn is_up_next(&self) -> bool {
        self.section == Section::UpNext
    }

    pub(in crate::frontend) fn is_my_lists(&self) -> bool {
        self.section == Section::MyLists
    }

    pub fn media_kind(&self) -> Option<MediaKind> {
        self.media_kind
    }

    pub fn media_selector(&mut self, ui: &mut eframe::egui::Ui) {
        ui.horizontal(|ui| {
            for (kind, label) in [
                (None, "All media"),
                (Some(MediaKind::Anime), "Anime"),
                (Some(MediaKind::Manga), "Manga"),
            ] {
                if super::widgets::segmented(ui, label, self.media_kind == kind).clicked() {
                    self.media_kind = kind;
                }
            }
        });
    }
}

#[derive(Default)]
pub struct CollectionAction {
    pub changed: bool,
    pub(crate) local_changed: bool,
    pub open: Option<AnimePage>,
    open_local: Option<u32>,
}

impl CollectionAction {
    fn open_entry(&mut self, entry: &zanui::backend::library::Entry) {
        if entry.is_manual() {
            self.open_local = Some(entry.media_id);
        } else {
            self.open = Some(super::data::entry_page(entry));
        }
    }
}

#[derive(Default)]
struct ItemAction {
    changed: bool,
    open: bool,
    edit: Option<eframe::egui::Rect>,
}
