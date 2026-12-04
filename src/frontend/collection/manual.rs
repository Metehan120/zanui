use eframe::egui;
use zanui::backend::{
    cache::{AnimePage, MediaKind},
    library::{Library, LibraryStore},
};

use super::{
    CollectionUi, Section,
    manual_detail::{Details, ManualArt},
};
use crate::frontend::{
    i18n::tr,
    images::Images,
    primary,
    widgets::{Icon, icon_button, page_header, secondary},
};

#[derive(Default)]
pub(in crate::frontend) struct ManualLibrary {
    store: Option<(LibraryStore, Library)>,
    error: Option<String>,
    collection: CollectionUi,
    draft: Option<NewTitle>,
    detail_id: Option<u32>,
    details: Details,
    art: Option<ManualArt>,
}

#[derive(Default)]
pub(in crate::frontend) enum ManualAction {
    #[default]
    None,
    Open(u32),
    Back,
    Read(AnimePage),
}

struct NewTitle {
    title: String,
    kind: MediaKind,
    total: String,
    volumes: String,
    error: Option<String>,
}

impl Default for NewTitle {
    fn default() -> Self {
        Self {
            title: String::new(),
            kind: MediaKind::Anime,
            total: String::new(),
            volumes: String::new(),
            error: None,
        }
    }
}

fn parse_total(text: &str) -> Result<Option<i32>, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        Ok(None)
    } else {
        text.parse::<i32>()
            .ok()
            .filter(|&n| n > 0)
            .map(Some)
            .ok_or_else(|| tr!(manual_invalid_total))
    }
}

impl NewTitle {
    fn add(&self, library: &mut Library) -> Result<u32, String> {
        let volumes = if self.kind == MediaKind::Manga {
            parse_total(&self.volumes)?
        } else {
            None
        };
        library.add_manual(&self.title, self.kind, parse_total(&self.total)?, volumes)
    }
}

impl ManualLibrary {
    fn load(&mut self) {
        match LibraryStore::open_manual().and_then(|store| {
            let library = store.load()?;
            Ok((store, library))
        }) {
            Ok(store) => {
                self.collection.manual = true;
                self.art = Some(ManualArt::new(
                    store.0.path().with_file_name("manual_titles"),
                ));
                self.store = Some(store);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn save(&mut self) {
        if let Some((store, library)) = &self.store {
            self.error = store.save(library).err();
        }
    }

    pub(in crate::frontend) fn detail_id(&self) -> Option<u32> {
        self.detail_id
    }

    pub(in crate::frontend) fn set_detail(&mut self, id: Option<u32>) {
        self.detail_id = id;
    }

    pub(in crate::frontend) fn toolbar(
        &mut self,
        ui: &mut egui::Ui,
        compact: bool,
        icon_only: bool,
    ) {
        let add = if icon_only {
            icon_button(ui, Icon::Plus, tr!(add_manually))
        } else {
            primary(ui, tr!(add_manually))
        };
        if add.clicked() {
            self.draft = Some(NewTitle::default());
        }
        if !self.collection.is_my_lists() {
            if compact {
                let media = &mut self.collection.media_kind;
                let choices = [
                    (None, tr!(all_media)),
                    (Some(MediaKind::Anime), tr!(anime)),
                    (Some(MediaKind::Manga), tr!(collection_manga)),
                ];
                egui::ComboBox::from_id_salt("manual-media")
                    .width(78.0)
                    .selected_text(
                        choices
                            .iter()
                            .find(|(kind, _)| kind == media)
                            .map_or(tr!(all_media), |(_, label)| *label),
                    )
                    .show_ui(ui, |ui| {
                        for (kind, label) in choices {
                            ui.selectable_value(media, kind, label);
                        }
                    });
            } else {
                self.collection.media_selector(ui);
            }
        }
    }

    pub(in crate::frontend) fn show(
        &mut self,
        ui: &mut egui::Ui,
        images: &mut Images,
        runtime: &tokio::runtime::Handle,
    ) -> ManualAction {
        if self.store.is_none() && self.error.is_none() {
            self.load();
        }
        if self.detail_id.is_none() {
            page_header(
                ui,
                None,
                tr!(manual_library),
                tr!(manual_library_description),
            );
        }
        if let Some(error) = &self.error {
            ui.label(error);
            if secondary(ui, tr!(retry)).clicked() {
                if self.store.is_some() {
                    self.save();
                } else {
                    self.load();
                }
            }
        }
        let (Some((_, library)), Some(art)) = (&mut self.store, &self.art) else {
            return ManualAction::None;
        };
        art.prepare(ui.ctx());
        if let Some(id) = self.detail_id {
            let Some(entry) = library.entry(id) else {
                return ManualAction::Back;
            };
            if ui.link(tr!(manual_back_to_library)).clicked() {
                return ManualAction::Back;
            }
            ui.add_space(6.0);
            let action = self.details.show(ui, entry, art, runtime);
            if action.edit {
                self.collection.edit(id);
            }
            if action.read && entry.is_manga() {
                return ManualAction::Read(crate::frontend::data::entry_page(entry));
            }
            return ManualAction::None;
        }
        let action = self.collection.show(ui, library, images);
        if action.changed || action.local_changed {
            self.save();
        }
        action
            .open_local
            .map_or(ManualAction::None, ManualAction::Open)
    }

    pub(in crate::frontend) fn overlays(&mut self, ctx: &egui::Context) -> Option<u32> {
        let (_, library) = self.store.as_mut()?;
        let edited = self.collection.editor(ctx, library);
        let removed = self
            .collection
            .take_removal()
            .is_some_and(|id| library.remove(id));
        let mut added = None;
        if let Some(draft) = &mut self.draft {
            let modal = egui::Modal::new(egui::Id::unique("manual-library-add")).show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 64.0).clamp(160.0, 380.0));
                ui.heading(tr!(add_manually));
                ui.label(tr!(title));
                ui.add(egui::TextEdit::singleline(&mut draft.title).desired_width(f32::INFINITY));
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut draft.kind, MediaKind::Anime, tr!(anime));
                    ui.selectable_value(&mut draft.kind, MediaKind::Manga, tr!(collection_manga));
                });
                let manga = draft.kind == MediaKind::Manga;
                ui.label(if manga {
                    tr!(manual_chapters)
                } else {
                    tr!(manual_episodes)
                });
                ui.text_edit_singleline(&mut draft.total);
                if manga {
                    ui.label(tr!(manual_volumes));
                    ui.text_edit_singleline(&mut draft.volumes);
                }
                if let Some(error) = &draft.error {
                    ui.label(error);
                }
                ui.horizontal_wrapped(|ui| {
                    let add = ui
                        .add_enabled_ui(!draft.title.trim().is_empty(), |ui| {
                            primary(ui, tr!(add_manually)).clicked()
                        })
                        .inner;
                    (add, secondary(ui, tr!(cancel)).clicked())
                })
                .inner
            });
            if modal.inner.1 || modal.should_close() {
                self.draft = None;
            } else if modal.inner.0 {
                match draft.add(library) {
                    Ok(id) => {
                        self.draft = None;
                        self.collection.set_section(Section::Titles);
                        self.collection.clear_filters();
                        added = Some(id);
                    }
                    Err(error) => draft.error = Some(error),
                }
            }
        }
        if edited || removed || added.is_some() {
            self.save();
        }
        added
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_clicks_never_return_a_catalog_destination() {
        let mut library = Library::default();
        let id = library
            .add_manual("Local", MediaKind::Anime, None, None)
            .unwrap();
        let mut action = super::super::CollectionAction::default();
        action.open_entry(library.entry(id).unwrap());
        assert!(action.open.is_none());
        assert_eq!(action.open_local, Some(id));
    }

    #[test]
    fn optional_totals_are_positive_and_fit_the_progress_range() {
        assert_eq!(parse_total("  "), Ok(None));
        assert_eq!(parse_total(" 12 "), Ok(Some(12)));
        for value in ["0", "-1", "1.5", "2147483648"] {
            assert!(parse_total(value).is_err());
        }
    }
}
