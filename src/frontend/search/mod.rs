use crate::frontend::i18n::tr;

mod form;
mod history;
#[cfg(test)]
mod tests;

use eframe::egui;
use zanui::backend::settings::{MAX_SEARCH_PRESET_TAG, SearchPreset};

use self::{
    form::{filter_controls, title_input},
    history::{HistoryAction, search_history, summary},
};
use super::{
    ACCENT, List, Listing, MUTED, View, Zanui,
    data::{BrowseMedia, Request, SearchSpec},
    widgets::{Icon, action, eyebrow, secondary, toolbar_panel},
};

fn saved_search_preset(name: String, spec: &SearchSpec) -> SearchPreset {
    SearchPreset {
        name,
        manga: spec.media == BrowseMedia::Manga,
        genre: if spec.genre != "Hentai" {
            spec.genre.clone()
        } else {
            String::new()
        },
        tag: spec
            .tag
            .trim()
            .chars()
            .take(MAX_SEARCH_PRESET_TAG)
            .collect(),
        format: spec.format,
        status: spec.status,
        sort: Some(spec.sort),
        season: spec.season,
        year: spec.year,
        minimum_score: spec.minimum_score,
    }
}

fn search_preset_filters(preset: &SearchPreset) -> SearchSpec {
    let media = if preset.manga {
        BrowseMedia::Manga
    } else {
        BrowseMedia::Anime
    };
    let mut spec = SearchSpec {
        media,
        genre: if super::data::GENRES.contains(&preset.genre.as_str()) {
            preset.genre.clone()
        } else {
            String::new()
        },
        tag: preset.tag.clone(),
        format: preset.format,
        status: preset.status.filter(|status| {
            media
                .statuses()
                .iter()
                .any(|(value, _)| *value == Some(*status))
        }),
        season: preset.season,
        year: preset.year,
        minimum_score: preset.minimum_score,
        ..Default::default()
    };
    if let Some(sort) = preset.sort {
        spec.sort = sort;
    }
    spec.set_media(media);
    spec.disable_adult();
    spec
}

impl Zanui {
    fn search_preset_controls(&mut self, ui: &mut egui::Ui) -> bool {
        use super::filter_presets::{self, Action};
        match filter_presets::menu(
            ui,
            &self.workspace.search_presets,
            |preset| (&preset.name, preset.manga),
            self.workspace.settings_ready,
        ) {
            Some(Action::Apply(index)) => {
                self.search_filters = search_preset_filters(&self.workspace.search_presets[index]);
                return true;
            }
            Some(Action::Delete(index)) => {
                self.workspace.search_presets.remove(index);
                self.workspace.persist_settings_if_changed();
            }
            Some(Action::Save(name)) => {
                self.workspace
                    .search_presets
                    .push(saved_search_preset(name, &self.search_filters));
                self.workspace.persist_settings_if_changed();
            }
            None => {}
        }
        false
    }

    pub(super) fn search_page(&mut self, ui: &mut egui::Ui) {
        let mut submit = false;
        let mut title_response = None;
        let mut clear = false;
        let mut history_action = None;
        let available = ui.available_width();
        let side_history = available >= 1030.0 && !self.recent_searches.is_empty();
        let filter_width = if side_history {
            available - 354.0
        } else {
            available
        };
        super::jumps::anchor(ui, super::jumps::Jump::SearchFilters);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let filters = ui.allocate_ui_with_layout(
                egui::vec2(filter_width, 0.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    toolbar_panel(ui).show(ui, |ui| {
                        ui.set_width((filter_width - 34.0).max(1.0));
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(tr!(find_your_next_favorite))
                                    .size(18.0)
                                    .strong(),
                            )
                            .selectable(false),
                        );
                        ui.add_space(8.0);

                        if ui.available_width() < 440.0 {
                            let response = title_input(
                                ui,
                                &mut self.query,
                                ui.available_width(),
                                self.search_filters.media,
                            );
                            submit |= response.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            title_response = Some(response);
                            ui.add_space(8.0);
                            submit |= action(ui, Icon::Search, tr!(search), true).clicked();
                        } else {
                            let input_width = ui.available_width() - 110.0;
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                let response = title_input(
                                    ui,
                                    &mut self.query,
                                    input_width,
                                    self.search_filters.media,
                                );
                                submit |= response.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                title_response = Some(response);
                                submit |= action(ui, Icon::Search, tr!(search), true).clicked();
                            });
                        }
                        ui.add_space(8.0);
                        egui::CollapsingHeader::new(tr!(filters))
                            .id_salt("search-filter-options")
                            .default_open(false)
                            .show(ui, |ui| {
                                submit |= filter_controls(
                                    ui,
                                    &mut self.search_filters,
                                    self.year,
                                    self.workspace.enable_hentai,
                                );
                                if self.workspace.enable_hentai {
                                    if ui
                                        .checkbox(
                                            &mut self.search_filters.include_adult,
                                            tr!(search_include_adult_18),
                                        )
                                        .changed()
                                        && !self.search_filters.include_adult
                                    {
                                        self.search_filters.disable_adult();
                                    }
                                }
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                                    if secondary(ui, tr!(reset_filters))
                                        .on_hover_text(tr!(
                                            reset_the_filters_without_clearing_your_title
                                        ))
                                        .clicked()
                                    {
                                        self.search_filters =
                                            SearchSpec::for_media(self.search_filters.media);
                                    }
                                    clear = secondary(ui, tr!(clear_all))
                                        .on_hover_text(tr!(
                                            clear_the_title_filters_and_current_results
                                        ))
                                        .clicked();
                                    submit |= self.search_preset_controls(ui);
                                });
                            });
                        ui.add_space(8.0);
                        let mut draft = self.search_filters.clone();
                        draft.query = self.query.trim().into();
                        draft.tag = draft.tag.trim().into();
                        let pending = self.listings[&List::Search].request.as_ref()
                            != Some(&Request::Search(draft));
                        let emphasis = ui.ctx().animate_bool_with_time(
                            ui.scope_id().with("search-draft-status"),
                            pending,
                            0.16,
                        );
                        // Keep the same footprint when a search is applied, so results do not jump.
                        ui.label(
                            egui::RichText::new(if pending {
                                tr!(unapplied_changes_press_search)
                            } else {
                                tr!(filters_applied_ready_to_refine)
                            })
                            .small()
                            .color(MUTED().lerp_to_gamma(ACCENT(), emphasis * 0.65)),
                        );
                    });
                },
            );
            if side_history {
                let history_width = (available - filter_width - 14.0).max(1.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(history_width, 0.0),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        super::jumps::anchor(ui, super::jumps::Jump::RecentSearches);
                        history_action = search_history(
                            ui,
                            &self.recent_searches,
                            self.listings[&List::Search].request.as_ref(),
                            filters.response.rect.height(),
                        );
                    },
                );
            }
        });
        if !side_history && !self.recent_searches.is_empty() {
            ui.add_space(8.0);
            super::jumps::anchor(ui, super::jumps::Jump::RecentSearches);
            history_action = search_history(
                ui,
                &self.recent_searches,
                self.listings[&List::Search].request.as_ref(),
                0.0,
            );
        }
        let corrected = title_response.as_ref().is_some_and(|response| {
            self.title_suggestion_popup(
                response,
                self.search_filters.media,
                submit || clear || history_action.is_some(),
            )
        });
        if clear {
            self.clear_search();
        } else if submit || corrected {
            self.search(ui.ctx());
        }

        match history_action {
            Some(HistoryAction::Clear) => self.recent_searches.clear(),
            Some(HistoryAction::Restore(index)) => {
                if let Some(spec) = self.recent_searches.get(index).cloned() {
                    self.query = spec.query.clone();
                    self.search_filters = SearchSpec {
                        query: String::new(),
                        ..spec
                    };
                    self.search(ui.ctx());
                }
            }
            None => {}
        }
        ui.add_space(16.0);
        if let Some(Request::Search(spec)) = &self.listings[&List::Search].request {
            eyebrow(ui, &summary(spec));
            let state = &self.listings[&List::Search];
            ui.label(
                egui::RichText::new(format!(
                    "{} titles loaded{}",
                    state.items.len(),
                    if state.has_next_page {
                        " · more available"
                    } else {
                        ""
                    }
                ))
                .small()
                .color(MUTED()),
            );
            ui.add_space(12.0);
            self.cards(ui, List::Search);
            self.list_feedback(ui, List::Search, true);
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.label(tr!(try_a_title));
                let suggestions = match self.search_filters.media {
                    BrowseMedia::Anime => ["Cowboy Bebop", "Frieren", "One Piece", "Spirited Away"],
                    BrowseMedia::Manga => ["Berserk", "Frieren", "One Piece", "Vagabond"],
                };
                for suggestion in suggestions {
                    if secondary(ui, suggestion).clicked() {
                        self.query = suggestion.into();
                        self.search(ui.ctx());
                    }
                }
            });
        }
    }

    pub(super) fn search(&mut self, ctx: &egui::Context) {
        let query = self.query.trim().to_string();
        let mut spec = self.search_filters.clone();
        spec.set_media(spec.media);
        spec.query = query.clone();
        spec.tag = spec.tag.trim().to_owned();
        if !self.workspace.enable_hentai {
            spec.disable_adult();
        }

        if self.view == View::Search
            && self.listings[&List::Search]
                .request
                .as_ref()
                .is_some_and(|request| request != &Request::Search(spec.clone()))
        {
            self.remember_location(self.location());
        }
        self.visit(View::Search);
        self.submitted_query = query;
        self.recent_searches.retain(|previous| previous != &spec);
        self.recent_searches.insert(0, spec.clone());
        self.recent_searches.truncate(8);
        self.load(ctx, List::Search, Request::Search(spec), false);
    }

    pub(super) fn clear_search(&mut self) {
        self.query.clear();
        self.submitted_query.clear();
        self.search_filters = SearchSpec::for_media(self.search_filters.media);
        let state = self.listings.get_mut(&List::Search).unwrap();
        if let Some(task) = state.task.take() {
            task.abort();
        }
        *state = Listing {
            generation: state.generation + 1,
            ..Default::default()
        };
    }
}
