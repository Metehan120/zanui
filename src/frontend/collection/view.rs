//! Collection toolbar and grid/list orchestration.

use crate::frontend::data::library_status_label;
use crate::frontend::i18n::tr;
use crate::frontend::widgets::ComboBoxRipple;
use eframe::egui::{self, RichText, vec2};
use zanui::backend::library::{Entry, Library, ListStatus};

use super::super::{
    MUTED,
    images::Images,
    primary,
    widgets::{page_header, secondary, segmented, toolbar_panel},
};
use super::{
    CollectionAction, CollectionUi, ItemAction, Section, Sort, View,
    metadata::status_counts_for,
    widgets::{CARD_GAP, card, empty_state, grid_layout, list_row, table_heading},
};

impl CollectionUi {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        library: &mut Library,
        images: &mut Images,
    ) -> CollectionAction {
        let mut action = CollectionAction::default();
        if !self.manual {
            page_header(
                ui,
                None,
                tr!(my_collection),
                tr!(your_stories_at_your_own_pace_pick),
            );
        }

        toolbar_panel(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);

            let counts = status_counts_for(library, self.media_kind);
            let media_count: usize = counts.iter().sum();
            ui.horizontal_wrapped(|ui| {
                if segmented(
                    ui,
                    &format!("All  {media_count}"),
                    self.section == Section::Titles && self.status.is_none(),
                )
                .clicked()
                {
                    self.section = Section::Titles;
                    self.status = None;
                }
                if !self.manual && segmented(ui, tr!(up_next), self.is_up_next()).clicked() {
                    self.section = Section::UpNext;
                }
                if segmented(ui, tr!(collection_my_lists), self.is_my_lists()).clicked() {
                    self.section = Section::MyLists;
                }
                for (index, status) in ListStatus::ALL.into_iter().enumerate() {
                    if segmented(
                        ui,
                        &format!(
                            "{}  {}",
                            library_status_label(status, self.media_kind),
                            counts[index]
                        ),
                        self.section == Section::Titles && self.status == Some(status),
                    )
                    .clicked()
                    {
                        self.section = Section::Titles;
                        self.status = Some(status);
                    }
                }
            });
            if self.section != Section::Titles {
                return;
            }
            ui.add_space(12.0);
            ui.add_sized(
                vec2(ui.available_width().min(520.0), 36.0),
                egui::TextEdit::singleline(&mut self.search)
                    .align(egui::Align2::LEFT_CENTER)
                    .hint_text(tr!(search_your_library_by_title)),
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.scope(|ui| {
                    ui.spacing_mut().interact_size.y = 36.0;
                    egui::ComboBox::from_id_salt("collection-sort")
                        .width(ui.available_width().clamp(1.0, 200.0))
                        .wrap_mode(egui::TextWrapMode::Truncate)
                        .selected_text(if self.favorites_only {
                            tr!(favorites_only)
                        } else {
                            self.sort.label()
                        })
                        .show_ui_with_ripple(ui, |ui| {
                            for sort in [
                                Sort::Title,
                                Sort::Recent,
                                Sort::Score,
                                Sort::Progress,
                                Sort::Volumes,
                            ] {
                                if ui
                                    .selectable_label(
                                        !self.favorites_only && self.sort == sort,
                                        sort.label(),
                                    )
                                    .clicked()
                                {
                                    self.sort = sort;
                                    self.favorites_only = false;
                                }
                            }
                            if ui
                                .selectable_label(self.favorites_only, tr!(favorites_only))
                                .on_hover_text(tr!(show_local_favorites_using_the_current_sort))
                                .clicked()
                            {
                                self.favorites_only = true;
                            }
                        });
                });
                for (view, label) in [(View::Grid, tr!(grid)), (View::Table, tr!(list))] {
                    if segmented(ui, label, self.view == view).clicked() {
                        self.view = view;
                    }
                }
                if self.has_filters() && secondary(ui, tr!(clear_filters)).clicked() {
                    self.clear_filters();
                }
            });
        });
        ui.add_space(16.0);
        if self.is_my_lists() {
            return self.custom_lists.show(ui, library, images);
        }
        if self.is_up_next() {
            return action;
        }

        let indices = self.cached_indices(library, super::super::data::title_language(ui.ctx()));
        if library.entries.is_empty() {
            empty_state(
                ui,
                tr!(a_new_collection_starts_here),
                if self.manual {
                    tr!(manual_library_description)
                } else {
                    tr!(open_an_anime_or_manga_and_add)
                },
            );
        } else if indices.is_empty() {
            empty_state(
                ui,
                tr!(no_titles_match_these_filters),
                tr!(try_another_title_media_kind_or_status),
            );
            if primary(ui, tr!(reset_filters)).clicked() {
                self.clear_filters();
            }
        } else {
            ui.label(
                RichText::new(format!(
                    "{} of {} titles",
                    indices.len(),
                    library.entries.len()
                ))
                .small()
                .color(MUTED()),
            );
            ui.add_space(10.0);
            if self.view == View::Grid {
                let (columns, width) = grid_layout(ui.available_width(), 230.0, 6);
                for row in indices.chunks(columns) {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = CARD_GAP;
                        for &index in row {
                            let entry = &mut library.entries[index];
                            let result = ui
                                .push_id(entry.media_id, |ui| card(ui, images, entry, width))
                                .inner;
                            self.accept_item(entry, result, &mut action);
                        }
                    });
                    ui.add_space(CARD_GAP);
                }
            } else {
                let wide = ui.available_width() >= 780.0;
                if wide {
                    table_heading(ui);
                }
                for &index in indices.iter() {
                    let entry = &mut library.entries[index];
                    let result = ui
                        .push_id(entry.media_id, |ui| list_row(ui, images, entry, wide))
                        .inner;
                    self.accept_item(entry, result, &mut action);
                    ui.add_space(8.0);
                }
            }
        }
        action
    }

    fn accept_item(&mut self, entry: &Entry, item: ItemAction, action: &mut CollectionAction) {
        action.changed |= item.changed;
        if item.open {
            action.open_entry(entry);
        }
        if let Some(anchor) = item.edit {
            self.edit_at(entry.media_id, anchor);
        }
    }
}
