use crate::frontend::i18n::tr;
use crate::frontend::widgets::ComboBoxRipple;
use std::collections::BTreeSet;

use eframe::egui::{self, RichText, vec2};
use zanui::backend::{
    cache::AnimePage,
    studios::{Studio, StudioAnimeSort},
};

use crate::frontend::{
    ACCENT, MUTED, SURFACE, TEXT, Zanui,
    data::checked_anilist_url,
    images::Images,
    listing::near_vertical_end,
    widgets::{
        self, Icon, action, action_animated,
        catalog_controls::search_field,
        contextual_panel,
        favorite::{FavoriteButton, favorite_toggle},
        listing_feedback, page_header, primary, secondary,
    },
};

use super::{Listing, StudioBrowser};

impl StudioBrowser {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        images: &mut Images,
        favorites: &mut BTreeSet<u32>,
    ) -> Option<AnimePage> {
        self.sync_favorites(favorites);
        ui.push_id("studio-browser", |ui| {
            if self.state.selected.is_some() {
                self.show_catalog(ui, images, favorites)
            } else {
                self.show_listing(ui, favorites);
                None
            }
        })
        .inner
    }

    pub(super) fn show_listing(&mut self, ui: &mut egui::Ui, favorites: &mut BTreeSet<u32>) {
        page_header(
            ui,
            None,
            if self.state.favorites_only {
                tr!(favorite_studios)
            } else if self.state.search.is_empty() {
                tr!(popular_studios)
            } else {
                tr!(studio_search)
            },
            tr!(find_the_animation_studios_and_producers_behind),
        );
        let loading = self.state.listing.loading;
        let mut submit = false;
        let mut popular = false;
        let mut refresh = false;
        let mut suggestion = None;
        let mut favorites_only = self.state.favorites_only;
        widgets::toolbar_panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(RichText::new(tr!(find_a_studio)).strong());
            ui.add_space(8.0);
            let compact = ui.available_width() < 620.0;
            let search = &self.state.search;
            let query = &mut self.state.query;
            let mut field = |ui: &mut egui::Ui, query: &mut String| {
                let input = ui.add_sized(
                    vec2(ui.available_width(), 38.0),
                    search_field(query, tr!(studio_name_e_g_kyoto_animation))
                        .id_salt("studio-search")
                        .margin(vec2(12.0, 10.0)),
                );
                submit |= (input.has_focus() || input.lost_focus())
                    && ui.input(|input| input.key_pressed(egui::Key::Enter));
            };
            let mut buttons = |ui: &mut egui::Ui, query: &str| {
                let search_button = |ui: &mut egui::Ui| {
                    let updating_query = loading && query.trim() == search;
                    ui.add_enabled_ui(!updating_query, |ui| {
                        action_animated(ui, Icon::Search, tr!(search), true, updating_query)
                    })
                    .inner
                    .clicked()
                };
                let clear_button = |ui: &mut egui::Ui| {
                    (!query.is_empty() || !search.is_empty())
                        && secondary(ui, tr!(clear))
                            .on_hover_text(tr!(clear_search_and_show_popular_studios))
                            .clicked()
                };
                let refresh_button = |ui: &mut egui::Ui| {
                    ui.add_enabled_ui(!loading, |ui| {
                        widgets::icon_button(ui, Icon::Refresh, tr!(refresh_studio_results))
                    })
                    .inner
                    .clicked()
                };
                if compact {
                    let searched = search_button(ui);
                    popular = clear_button(ui);
                    refresh = refresh_button(ui);
                    searched
                } else {
                    refresh = refresh_button(ui);
                    popular = clear_button(ui);
                    search_button(ui)
                }
            };
            let searched = if compact {
                field(ui, query);
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| buttons(ui, query)).inner
            } else {
                // Place the content-sized buttons first so the field can take exactly what's left.
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 38.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let searched = buttons(ui, query);
                        field(ui, query);
                        searched
                    },
                )
                .inner
            };
            submit |= searched;
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(tr!(text_try)).small().color(MUTED()));
                for name in ["Kyoto Animation", "MAPPA", "ufotable", "WIT Studio"] {
                    if ui
                        .add(
                            egui::Button::new(RichText::new(name).size(12.0).color(ACCENT()))
                                .fill(ACCENT().gamma_multiply(0.07))
                                .corner_radius(6),
                        )
                        .clicked()
                    {
                        suggestion = Some(name);
                    }
                }
                ui.checkbox(
                    &mut favorites_only,
                    tr!(filter_by_favorites; favorites.len()),
                );
            });
        });
        if favorites_only != self.state.favorites_only {
            self.set_favorites_only(ui.ctx(), favorites_only);
        } else if popular || submit || suggestion.is_some() {
            let query = if popular {
                String::new()
            } else {
                suggestion.map_or_else(|| self.state.query.clone(), str::to_owned)
            };
            if !loading || query.trim() != self.state.search {
                self.search_name(ui.ctx(), &query);
            }
        } else if refresh {
            self.refresh_cache(ui.ctx());
        }
        ui.add_space(16.0);
        if self.state.favorites_only
            && self.state.listing.started
            && self.state.listing.page == 0
            && !favorites.is_empty()
        {
            ui.label(
                RichText::new(
                    "Saved favorites changed. Remaining cards are kept; use Refresh to restart from the first page.",
                )
                .small()
                .color(MUTED()),
            );
        }
        let visible = self.visible_studios();
        if !visible.is_empty() {
            let count = visible.len();
            ui.label(
                RichText::new(if self.state.search.is_empty() {
                    tr!(count_studios_to_explore; count = count)
                } else {
                    format!(
                        "{count} {} loaded for “{}”",
                        if count == 1 { "studio" } else { "studios" },
                        self.state.search
                    )
                })
                .small()
                .color(MUTED()),
            );
            ui.add_space(12.0);
        }
        let columns = ((ui.available_width() + 14.0) / 354.0)
            .floor()
            .clamp(1.0, 3.0) as usize;
        let width =
            ((ui.available_width() - (columns - 1) as f32 * 14.0) / columns as f32).max(1.0);
        let mut selected = None;
        let mut favorites_changed = false;
        for row in visible.chunks(columns) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                for &studio in row {
                    ui.push_id(studio.id, |ui| {
                        ui.allocate_ui_with_layout(
                            vec2(width, 0.0),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                let (card, favorite) =
                                    studio_card(ui, studio, width, favorites.contains(&studio.id));
                                if favorite.clicked() {
                                    toggle_favorite(favorites, studio.id);
                                    favorites_changed = true;
                                } else if card.clicked() {
                                    selected = Some(studio.clone());
                                }
                            },
                        );
                    });
                }
            });
            ui.add_space(14.0);
        }
        if let Some(studio) = selected {
            self.open_studio(ui.ctx(), studio);
            return;
        }
        let list = &self.state.listing;
        if list.loading && list.items.is_empty() {
            for row in 0..2 {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    for column in 0..columns {
                        ui.push_id(("studio-skeleton", row, column), |ui| {
                            listing_feedback::skeleton_block(
                                ui,
                                vec2(width, 116.0),
                                12,
                                SURFACE(),
                                12.0,
                            );
                        });
                    }
                });
                ui.add_space(14.0);
            }
        }
        if self.state.favorites_only && favorites.is_empty() {
            contextual_panel(ui).show(ui, |ui| {
                listing_feedback::note(
                    ui,
                    RichText::new(tr!(no_favorite_studios_yet)).heading(),
                    tr!(turn_off_filter_by_favorites_and_use),
                    0.0,
                );
            });
            return;
        } else if self.state.favorites_only
            && visible.is_empty()
            && !list.loading
            && list.error.is_none()
        {
            contextual_panel(ui).show(ui, |ui| {
                listing_feedback::note(
                    ui,
                    RichText::new(tr!(no_matching_favorites_loaded)).heading(),
                    "Clear the name search or refresh studio results.",
                    0.0,
                );
            });
        } else if list.started
            && !list.loading
            && list.error.is_none()
            && list.items.is_empty()
            && !list.has_next_page
        {
            contextual_panel(ui).show(ui, |ui| {
                listing_feedback::note(
                    ui,
                    RichText::new(tr!(no_studios_found)).heading(),
                    RichText::new(tr!(try_a_shorter_name_check_the_spelling)).color(MUTED()),
                    0.0,
                );
                ui.add_space(12.0);
                popular = action(ui, Icon::Discover, tr!(browse_popular_studios), false).clicked();
            });
            if popular {
                self.search_name(ui.ctx(), "");
            }
            return;
        }
        if let Some(page) = feedback(
            ui,
            list,
            if self.state.favorites_only {
                "favorite studios"
            } else {
                "studios"
            },
            // Changes made by a card are not reflected in the saved IDs until the next frame.
            !self.state.favorites_only || !favorites_changed,
        ) {
            self.load(ui.ctx(), page);
        }
    }

    fn show_catalog(
        &mut self,
        ui: &mut egui::Ui,
        images: &mut Images,
        favorites: &mut BTreeSet<u32>,
    ) -> Option<AnimePage> {
        let studio = self.state.selected.as_ref()?;
        page_header(
            ui,
            None,
            &studio.name,
            &tr!(studios_favourites; studio_kind(studio), studio.favourites),
        );
        let mut search = false;
        let mut refresh = false;
        let previous_sort = self.state.sort;
        ui.horizontal_wrapped(|ui| {
            let url = checked_anilist_url(&studio.site_url)
                .map(String::from)
                .unwrap_or_else(|| format!("https://anilist.co/studio/{}", studio.id));
            ui.hyperlink_to(tr!(studios_view_on_anilist), url);
            if favorite_button(ui, favorites.contains(&studio.id), false).clicked() {
                toggle_favorite(favorites, studio.id);
            }
            search = secondary(ui, tr!(search_studios)).clicked();
            refresh = secondary(ui, tr!(refresh)).clicked();
            ui.label(tr!(studios_sort_by));
            egui::ComboBox::from_id_salt("studio-anime-sort")
                .selected_text(self.state.sort.label())
                .show_ui_with_ripple(ui, |ui| {
                    for sort in StudioAnimeSort::ALL {
                        ui.selectable_value(&mut self.state.sort, sort, sort.label());
                    }
                });
        });
        if search {
            self.browse(ui.ctx());
            return None;
        }
        if self.state.sort != previous_sort {
            self.cancel();
            self.state.catalog = Listing::default();
            self.load(ui.ctx(), 1);
        } else if refresh {
            self.refresh_cache(ui.ctx());
        }
        ui.add_space(20.0);
        let available = ui.available_width();
        let gap = 16.0;
        let columns = ((available + gap) / (180.0 + gap)).floor().max(1.0) as usize;
        let width = ((available - gap * (columns - 1) as f32) / columns as f32).clamp(1.0, 200.0);
        let mut selected = None;
        let mut row_height = 0.0;
        let focus_key = ui.scope_id().with("studio-anime-focused-row");
        let focused_row = ui
            .ctx()
            .data(|data| data.get_temp::<(egui::Id, usize)>(focus_key))
            .filter(|(id, _)| ui.memory(|memory| memory.has_focus(*id)))
            .and_then(|(_, id)| {
                self.state
                    .catalog
                    .items
                    .iter()
                    .position(|page| page.id == id)
            })
            .map(|index| index / columns);
        for (index, row) in self.state.catalog.items.chunks(columns).enumerate() {
            let row_width = width * row.len() as f32 + gap * (row.len() - 1) as f32;
            let row_rect =
                egui::Rect::from_min_size(ui.next_widget_position(), vec2(row_width, row_height));
            // Always measure the first row and keep focused widgets alive offscreen.
            if index > 0 && !ui.is_rect_visible(row_rect) && focused_row != Some(index) {
                ui.allocate_space(vec2(row_width, row_height));
                ui.add_space(gap);
                continue;
            }
            let response = ui.push_id(("studio-anime-row", index), |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for page in row {
                        let response = Zanui::anime_card(ui, images, page, width);
                        if response.has_focus() {
                            ui.ctx().data_mut(|data| {
                                data.insert_temp(focus_key, (response.id, page.id));
                            });
                        }
                        if response.clicked()
                            || (response.has_focus()
                                && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                        {
                            selected = Some(page.clone());
                        }
                    }
                })
            });
            row_height = response.inner.response.rect.height();
            ui.add_space(gap);
        }
        if let Some(page) = feedback(ui, &self.state.catalog, "anime", selected.is_none()) {
            self.load(ui.ctx(), page);
        }
        selected
    }
}

pub(super) fn studio_card(
    ui: &mut egui::Ui,
    studio: &Studio,
    width: f32,
    saved: bool,
) -> (egui::Response, egui::Response) {
    let mut favorite = None;
    let card = contextual_panel(ui).inner_margin(16).show(ui, |ui| {
        ui.set_width((width - 34.0).max(1.0));
        ui.style_mut().interaction.selectable_labels = false;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let (badge, _) = ui.allocate_exact_size(vec2(40.0, 40.0), egui::Sense::hover());
            ui.painter()
                .rect_filled(badge, 10, ACCENT().gamma_multiply(0.1));
            widgets::icon(ui.painter(), badge.shrink(10.0), Icon::Library, ACCENT());
            let text_width = ui.available_width().max(1.0);
            ui.allocate_ui_with_layout(
                vec2(text_width, 58.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ui.set_width(text_width);
                    ui.allocate_ui_with_layout(
                        vec2(text_width, 38.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_min_height(38.0);
                            widgets::clamped_text(ui, &studio.name, 16.0, TEXT(), 2);
                        },
                    );
                    ui.label(RichText::new(studio_kind(studio)).small().color(MUTED()));
                },
            );
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let (heart, _) = ui.allocate_exact_size(vec2(13.0, 13.0), egui::Sense::hover());
            widgets::icon(ui.painter(), heart, Icon::Heart, MUTED());
            ui.add(
                egui::Label::new(
                    RichText::new(tr!(favourites; studio.favourites))
                        .size(11.0)
                        .color(MUTED()),
                )
                .truncate(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                favorite = Some(favorite_button(ui, saved, true));
            });
        });
    });
    let favorite = favorite.expect("studio favourite button");
    // Keep catalog navigation separate from the footer's favourite control.
    let mut body = card.response.rect;
    body.max.y = favorite.rect.top();
    let response = ui
        .interact(
            body,
            ui.make_persistent_id("studio-card"),
            egui::Sense::click(),
        )
        .union(card.response)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tr!(explore_anime_by; studio.name));
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), &studio.name)
    });
    widgets::card_hover(ui, &response, 12);
    (response, favorite)
}

fn favorite_button(ui: &mut egui::Ui, saved: bool, compact: bool) -> egui::Response {
    let (variant, label) = if compact {
        (
            FavoriteButton::Icon,
            if saved {
                tr!(unfavourite_studio)
            } else {
                tr!(favourite_studio)
            },
        )
    } else {
        (
            FavoriteButton::Labeled {
                emphasize_saved: true,
            },
            if saved {
                tr!(favourited)
            } else {
                tr!(favourite)
            },
        )
    };
    let tooltip = if saved {
        tr!(remove_from_your_local_studio_favourites_not)
    } else {
        tr!(save_to_your_local_studio_favourites_not)
    };
    favorite_toggle(ui, saved, variant, label, tooltip)
}

pub(super) fn toggle_favorite(favorites: &mut BTreeSet<u32>, id: u32) {
    if id > 0 && !favorites.remove(&id) {
        favorites.insert(id);
    }
}

fn studio_kind(studio: &Studio) -> &'static str {
    if studio.is_animation_studio {
        tr!(animation_studio)
    } else {
        tr!(producer)
    }
}

fn feedback<T>(
    ui: &mut egui::Ui,
    listing: &Listing<T>,
    noun: &str,
    allow_pagination: bool,
) -> Option<u32> {
    if listing.loading {
        ui.label(
            RichText::new(format!("Loading {noun}…"))
                .small()
                .color(MUTED()),
        );
    } else if let Some(error) = &listing.error {
        let retry = listing_feedback::retry_panel(
            contextual_panel(ui),
            ui,
            false,
            RichText::new(format!("Couldn’t update {noun}")).strong(),
            error,
            |ui| {
                if !listing.items.is_empty() {
                    ui.label(
                        RichText::new(tr!(previously_loaded_results_have_been_kept)).color(MUTED()),
                    );
                }
                secondary(ui, tr!(retry))
            },
        );
        if retry {
            return Some(listing.failed_page.unwrap_or(1));
        }
    } else if !listing.started {
        if primary(ui, &format!("Browse {noun}")).clicked() {
            return Some(1);
        }
    } else {
        if listing.items.is_empty() {
            ui.label(RichText::new(format!("No {noun} found.")).color(MUTED()));
        }
        // Page-zero favorites are only a preview; Refresh must load the first saved-ID page.
        if allow_pagination
            && listing.has_next_page
            && (1..i32::MAX as u32).contains(&listing.page)
            && ui.is_visible()
            && !ui.is_sizing_pass()
            && near_vertical_end(ui)
        {
            return Some(listing.page + 1);
        }
    }
    None
}
