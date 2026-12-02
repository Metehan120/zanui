use crate::frontend::i18n::tr;
use crate::frontend::listing::near_vertical_end;
use crate::frontend::preview::NavigationResponse;
use eframe::egui::{self, RichText, vec2};

use super::super::{
    BACKGROUND, MUTED, TEXT,
    images::Images,
    primary,
    widgets::{
        catalog_controls::search_field, contextual_panel, listing_feedback, page_header, secondary,
        segmented, toolbar_panel,
    },
};
use super::widgets::{CARD_GAP, card_layout, note, portrait_card, retry_panel};
use super::{CharacterBrowser, Source};

impl CharacterBrowser {
    pub(super) fn show_listing(
        &mut self,
        ui: &mut egui::Ui,
        images: &mut Images,
        favorites: &mut std::collections::BTreeSet<u32>,
    ) {
        let (heading, subtitle) = match &self.source {
            Source::Browse(search) if search.is_empty() => (
                tr!(popular_characters),
                tr!(discover_the_faces_behind_your_favorite_stories).to_owned(),
            ),
            Source::Browse(search) => (
                tr!(character_search),
                tr!(results_for_search; search = search),
            ),
            Source::Favorites { .. } => (
                tr!(favorite_characters),
                tr!(saved_locally; favorites.len()),
            ),
            Source::Cast { title, .. } => (tr!(characters_cast), title.clone()),
        };
        page_header(ui, None, heading, &subtitle);
        let mut search = false;
        let mut popular = false;
        let mut toggle_favorites = false;
        let favorites_only = matches!(self.source, Source::Favorites { .. });
        toolbar_panel(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let compact = ui.available_width() < 440.0;
            let mut controls = |ui: &mut egui::Ui| {
                let width = if compact {
                    ui.available_width()
                } else {
                    (ui.available_width() - 110.0).max(1.0)
                };
                let response = ui.add_sized(
                    vec2(width, 36.0),
                    search_field(&mut self.query, tr!(search_all_characters))
                        .id_salt("character-search"),
                );
                search |=
                    response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                search |= super::super::widgets::action(
                    ui,
                    super::super::widgets::Icon::Search,
                    tr!(search),
                    true,
                )
                .clicked();
            };
            if compact {
                controls(ui);
            } else {
                ui.horizontal(controls);
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if secondary(ui, tr!(refresh)).clicked() {
                    if favorites_only {
                        self.set_source(Source::Favorites {
                            ids: favorites.iter().copied().collect(),
                            search: self.query.trim().to_owned(),
                        });
                    }
                    self.refresh_cache(ui.ctx());
                }
                toggle_favorites = segmented(
                    ui,
                    &tr!(filter_by_favorites; favorites.len()),
                    favorites_only,
                )
                .clicked();
                if self.source != Source::Browse(String::new()) {
                    popular = segmented(ui, tr!(popular_characters), false).clicked();
                }
            });
        });
        if search || popular || toggle_favorites {
            let query = if popular {
                String::new()
            } else {
                self.query.trim().to_owned()
            };
            self.query.clone_from(&query);
            let use_favorites = !popular
                && (if toggle_favorites {
                    !favorites_only
                } else {
                    favorites_only
                });
            self.set_source(if use_favorites {
                Source::Favorites {
                    ids: favorites.iter().copied().collect(),
                    search: query,
                }
            } else {
                Source::Browse(query)
            });
            self.load_list(ui.ctx(), 1);
        }
        ui.add_space(16.0);

        let (columns, width) = card_layout(ui.available_width());
        let mut selected = None;
        let visible: Vec<_> = self
            .listing
            .items
            .iter()
            .filter(|character| self.matches_favorites(character, favorites))
            .collect();
        let no_visible = visible.is_empty();
        for row in visible.chunks(columns) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = CARD_GAP;
                for character in row {
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        let card = portrait_card(
                            ui,
                            images,
                            ("character", character.id),
                            width,
                            &character.name,
                            &character.image,
                            &character.native_name,
                            &tr!(favourites; character.favourites),
                        );
                        let heart = super::widgets::favorite_in_rect(
                            ui,
                            favorites,
                            character.id,
                            card.rect,
                        );
                        if card.navigation_clicked() && !heart.contains_pointer() {
                            selected = Some((**character).clone());
                        }
                    });
                }
            });
            ui.add_space(CARD_GAP);
        }
        if let Some(character) = selected {
            self.open(ui.ctx(), character);
            return;
        }
        if favorites_only && no_visible && !self.listing.loading && self.listing.error.is_none() {
            note(
                ui,
                tr!(no_favorite_characters_to_show),
                if favorites.is_empty() {
                    tr!(save_characters_with_the_heart_on_a)
                } else {
                    tr!(save_characters_with_the_heart_or_try)
                },
            );
        }
        self.list_feedback(ui);
    }

    pub(super) fn matches_favorites(
        &self,
        character: &zanui::backend::community::Character,
        favorites: &std::collections::BTreeSet<u32>,
    ) -> bool {
        match &self.source {
            Source::Favorites { search, .. } => {
                favorites.contains(&character.id)
                    && (character
                        .name
                        .to_lowercase()
                        .contains(&search.to_lowercase())
                        || character
                            .native_name
                            .to_lowercase()
                            .contains(&search.to_lowercase()))
            }
            _ => true,
        }
    }

    fn list_feedback(&mut self, ui: &mut egui::Ui) {
        if self.listing.loading {
            if !self.listing.items.is_empty() {
                ui.label(
                    RichText::new(tr!(updating_characters))
                        .small()
                        .color(MUTED()),
                );
            }
            if self.listing.items.is_empty() {
                let (columns, width) = card_layout(ui.available_width());
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = CARD_GAP;
                    for _ in 0..columns {
                        contextual_panel(ui).inner_margin(12).show(ui, |ui| {
                            ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                                let content = (width - 26.0).max(1.0);
                                ui.set_width(content);
                                listing_feedback::skeleton_block(
                                    ui,
                                    vec2(content, (content * 1.42).min(300.0)),
                                    8,
                                    BACKGROUND(),
                                    7.0,
                                );
                                ui.add_space(12.0);
                                listing_feedback::skeleton_line(ui, vec2(content * 0.65, 10.0));
                            });
                        });
                    }
                });
            }
        } else if let Some(error) = self.listing.error.clone() {
            if retry_panel(ui, &error) {
                self.load_list(ui.ctx(), self.listing.failed_page.unwrap_or(1));
            }
        } else if !self.listing.started {
            contextual_panel(ui).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                listing_feedback::note(
                    ui,
                    RichText::new(tr!(meet_your_next_favorite))
                        .size(20.0)
                        .strong()
                        .color(TEXT()),
                    RichText::new(tr!(find_a_familiar_face_or_explore_someone)).color(MUTED()),
                    0.0,
                );
                ui.add_space(12.0);
                if primary(ui, tr!(browse_characters)).clicked() {
                    self.browse(ui.ctx());
                }
            });
        } else if self.listing.items.is_empty()
            && !self.listing.has_next_page
            && !matches!(self.source, Source::Favorites { .. })
        {
            note(
                ui,
                tr!(no_characters_found),
                match self.source {
                    Source::Cast { .. } => tr!(no_cast_is_available_for_this_title),
                    Source::Favorites { .. } => {
                        tr!(save_characters_with_the_heart_or_try)
                    }
                    Source::Browse(_) => tr!(try_another_name_or_browse_popular_characters),
                },
            );
        } else if self.listing.has_next_page
            && self.listing.page < i32::MAX as u32
            && ui.is_visible()
            && !ui.is_sizing_pass()
            && ui.memory(|memory| memory.is_above_modal_layer(ui.layer_id()))
            && near_vertical_end(ui)
        {
            self.load_list(ui.ctx(), self.listing.page + 1);
        }
    }
}
