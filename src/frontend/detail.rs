use super::data::{self, Request};
use super::theme::{ACCENT, BACKGROUND, GOLD, MUTED};
use super::widgets;
use super::widgets::{
    Icon, action, badge,
    favorite::{FavoriteButton, favorite_toggle},
    library_add::{self, ChoiceLayout},
    pill, secondary,
};
use super::{List, View, Zanui, markdown};
use crate::frontend::i18n::tr;

use eframe::egui::{self, RichText, vec2};
use std::sync::Arc;
use std::time::Duration;
use zanui::backend::cache::{AnimePage, MediaKind};

mod artwork;

pub(super) use artwork::{Artwork, ArtworkAction, ArtworkImage};

fn alternate_title_candidates<'a>(
    main: &'a str,
    page: &'a AnimePage,
) -> impl Iterator<Item = &'a str> {
    let main = main.trim();
    page.title_romaji
        .as_deref()
        .into_iter()
        .chain(page.title_native.as_deref())
        .chain(page.title_english.as_deref())
        .chain(page.synonyms.iter().map(String::as_str))
        .map(str::trim)
        .filter(move |title| !title.is_empty() && *title != main)
}

fn alternate_titles<'a>(candidates: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut titles = Vec::new();
    for title in candidates {
        if !titles.contains(&title) {
            titles.push(title);
        }
    }
    titles
}

fn inline_subtitle(title: &str) -> bool {
    title.split_whitespace().count() <= 12
}

fn more_titles(ui: &mut egui::Ui, main: &str, page: &AnimePage) {
    let response = ui.add(widgets::ripple_button(
        egui::Button::new(RichText::new(tr!(more_titles)).size(12.0).color(MUTED()))
            .frame(false)
            .wrap_mode(egui::TextWrapMode::Extend),
    ));
    if !ui.is_enabled() {
        return;
    }
    let viewport = ui.ctx().content_rect();
    let frame = widgets::glass_panel();
    let margins = frame.total_margin().sum();
    let width = (viewport.width() - 32.0 - margins.x).clamp(1.0, 360.0);
    egui::Popup::menu(&response)
        .frame(frame)
        .width(width)
        .show(|ui| {
            ui.set_max_width(width);
            egui::ScrollArea::vertical()
                .max_height((viewport.height() - 64.0 - margins.y).max(1.0))
                .show(ui, |ui| {
                    ui.set_max_width(width);
                    for title in alternate_titles(alternate_title_candidates(main, page)) {
                        ui.add(
                            egui::Label::new(RichText::new(title).size(12.0).color(MUTED())).wrap(),
                        );
                    }
                });
        });
}

#[cfg(test)]
mod alternate_title_tests {
    use super::*;

    #[test]
    fn subtitle_threshold_counts_whitespace_words() {
        let twelve = "one two three four five six seven eight nine ten eleven twelve";
        assert!(inline_subtitle(twelve));
        assert!(inline_subtitle("one\t two\nthree"));
        assert!(!inline_subtitle(
            "one two three four five six seven eight nine ten eleven twelve thirteen"
        ));
    }

    #[test]
    fn popup_preserves_hidden_subtitle_and_variants_without_synonyms() {
        let long = "one two three four five six seven eight nine ten eleven twelve thirteen";
        let page = AnimePage {
            title_romaji: Some(format!("  {long}  ")),
            title_native: Some(" Native title ".into()),
            title_english: Some("Main title".into()),
            ..Default::default()
        };
        let candidates = || alternate_title_candidates(" Main title ", &page);
        assert_eq!(
            candidates().next().filter(|title| inline_subtitle(title)),
            None
        );
        assert_eq!(alternate_titles(candidates()), vec![long, "Native title"]);
    }

    #[test]
    fn popup_trims_deduplicates_and_excludes_empty_and_main_titles() {
        let page = AnimePage {
            synonyms: [
                "Main",
                "  ",
                " Alternate ",
                "Alternate",
                "Native",
                " Native ",
                "",
            ]
            .map(str::to_owned)
            .to_vec(),
            ..Default::default()
        };
        assert_eq!(
            alternate_titles(alternate_title_candidates(" Main ", &page)),
            vec!["Alternate", "Native"]
        );
    }
}

fn removal_notice_remaining(removed_at: u64, now: Duration) -> Option<Duration> {
    let elapsed = now.checked_sub(Duration::from_secs(removed_at))?;
    // Removal timestamps have whole-second precision: this displays for 2–3 seconds.
    Duration::from_secs(3)
        .checked_sub(elapsed)
        .filter(|remaining| !remaining.is_zero())
}

#[cfg(test)]
mod removal_notice_tests {
    use super::*;

    #[test]
    fn removed_notice_expires_without_touching_the_persistent_stamp() {
        assert_eq!(
            removal_notice_remaining(100, Duration::from_millis(100_500)),
            Some(Duration::from_millis(2500))
        );
        assert_eq!(
            removal_notice_remaining(100, Duration::from_secs(103)),
            None
        );
        assert_eq!(
            removal_notice_remaining(100, Duration::from_secs(200)),
            None
        );
        assert_eq!(removal_notice_remaining(100, Duration::from_secs(99)), None);
    }
}

impl Zanui {
    pub(super) fn detail_tools(&mut self, ui: &mut egui::Ui, page: &AnimePage) {
        let id = u32::try_from(page.id).ok();
        let entry = id
            .and_then(|id| self.workspace.library.entry(id))
            .map(|entry| (entry.media_id, entry.favorite));

        let manga = page.media_type == Some(MediaKind::Manga);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            if manga {
                self.detail_read_menu(ui, page);
            }

            if let Some((media_id, favorite)) = entry {
                let edit = action(ui, Icon::Library, tr!(editor_edit_library_entry), !manga);
                if edit.clicked() {
                    self.workspace.collection.edit_at(media_id, edit.rect);
                }
                if !manga
                    && favorite_toggle(
                        ui,
                        favorite,
                        FavoriteButton::Labeled {
                            emphasize_saved: false,
                        },
                        if favorite {
                            tr!(favorited)
                        } else {
                            tr!(favorite)
                        },
                        tr!(favorites_stay_on_this_device),
                    )
                    .clicked()
                {
                    if let Some(local) = self.workspace.library.entry_mut(media_id) {
                        local.favorite = !local.favorite;
                    }
                    self.workspace.changed();
                }
            } else {
                let removal_notice = id
                    .and_then(|id| self.workspace.library.removed.get(&id))
                    .and_then(|stamp| {
                        let now = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .ok()?;
                        removal_notice_remaining(stamp.removed_at, now)
                    });
                if let Some(remaining) = removal_notice {
                    ui.ctx().request_repaint_after(remaining);
                    ui.label(RichText::new(tr!(removed)).color(GOLD()))
                        .on_hover_text(tr!(removed_locally_normal_sync_will_not_restore));
                }
                let enabled = self.workspace.ready && super::card_menu::valid_id(page.id);
                let without_sync = self.workspace.default_add_mode.without_sync();
                let add = ui
                    .add_enabled_ui(enabled, |ui| {
                        action(ui, Icon::Plus, tr!(add_to_my_library), !manga)
                    })
                    .inner;
                if add.clicked()
                    && let Some(without_sync) = without_sync
                {
                    self.workspace.add_direct(page, without_sync);
                }
                let add_width = add.rect.width();
                let trigger = if without_sync.is_some() {
                    ui.add_enabled(enabled, egui::Button::new("▾"))
                        .on_hover_text(tr!(choose_how_to_add))
                } else {
                    add
                };
                let frame = egui::Frame::popup(ui.style());
                let width = add_width.min(ui.ctx().content_rect().width());
                let inner_width = (width - frame.total_margin().sum().x).max(0.0);
                // Popup's Area supplies the theme-timed opening fade and viewport constraints.
                egui::Popup::menu(&trigger)
                    .width(width)
                    .frame(frame)
                    .show(|ui| {
                        ui.set_width(inner_width);
                        ui.add_enabled_ui(enabled, |ui| {
                            if let Some(without_sync) =
                                library_add::choices(ui, ChoiceLayout::FullWidth)
                            {
                                self.workspace.add_direct(page, without_sync);
                                ui.close();
                            }
                        });
                    });
            }
            self.detail_people_tools(ui, page);
        });

        if let Some((media_id, _)) = entry {
            ui.add_space(2.0);
            if self
                .workspace
                .collection
                .quick_controls(ui, &mut self.workspace.library, media_id)
            {
                self.workspace.changed();
            }
        }
        ui.add_space(12.0);
    }

    fn detail_people_tools(&mut self, ui: &mut egui::Ui, page: &AnimePage) {
        if ui
            .add_enabled_ui(
                self.workspace.ready
                    && !self.refreshing_cache
                    && super::card_menu::valid_id(page.id),
                |ui| action(ui, Icon::Characters, tr!(meet_the_characters), false),
            )
            .inner
            .clicked()
        {
            super::card_menu::queue_characters(ui.ctx(), Arc::new(page.clone()));
        }
        if ui
            .add_enabled_ui(!self.refreshing_cache, |ui| {
                action(ui, Icon::Characters, tr!(view_staff_info), false)
            })
            .inner
            .clicked()
            && let Ok(media_id) = u32::try_from(page.id)
            && media_id > 0
        {
            super::preview::queue(
                ui.ctx(),
                super::preview::Target::Staff {
                    media_id,
                    entries: Arc::new(Vec::new()),
                },
            );
        }
    }

    fn detail_tools_width(&self, ui: &egui::Ui, page: &AnimePage) -> f32 {
        let button = |text| widgets::action_width(ui, text);
        let width = button(tr!(meet_the_characters)) + button(tr!(view_staff_info)) + 16.0;
        let entry = u32::try_from(page.id)
            .ok()
            .and_then(|id| self.workspace.library.entry(id));
        let manga = page.media_type == Some(MediaKind::Manga);
        let library = if let Some(entry) = entry {
            let favorite = if manga {
                0.0
            } else {
                button(if entry.favorite {
                    tr!(favorited)
                } else {
                    tr!(favorite)
                }) + 8.0
            };
            button(tr!(editor_edit_library_entry)) + favorite
        } else {
            let dropdown = if self.workspace.default_add_mode.without_sync().is_some() {
                ui.spacing().interact_size.x + 8.0
            } else {
                0.0
            };
            button(tr!(add_to_my_library)) + dropdown
        };
        let reader = if manga {
            button(tr!(read_local_manga)) + 8.0
        } else {
            0.0
        };
        (width + library + reader).ceil() + 2.0
    }

    pub(super) fn detail_jump_available(&self, target: super::jumps::Jump) -> bool {
        let Some(detail) = self.detail.as_ref().filter(|_| self.view == View::Detail) else {
            return false;
        };
        match target {
            super::jumps::Jump::DetailStory => true,
            super::jumps::Jump::DetailRelations => self.detail_relations_visible(detail.page.id),
            super::jumps::Jump::DetailRecommendations => {
                data::nonzero_media_id(detail.page.id).is_some()
            }
            _ => false,
        }
    }

    pub(super) fn detail_page(&mut self, ui: &mut egui::Ui) {
        let Some(detail) = &self.detail else {
            return;
        };
        let page = Arc::clone(&detail.page);
        let loading = detail.loading;
        let error = detail.error.clone();
        let width = ui.available_width();
        let side_by_side = width >= 640.0;
        let framed = side_by_side && page.banner.is_some();
        let cover_inset = if framed {
            (width * 0.03).clamp(16.0, 44.0)
        } else {
            0.0
        };
        let hero_width = width - cover_inset * 2.0;
        let mut cover_origin = ui.cursor().min + vec2(cover_inset, 0.0);
        let mut heading_offset = 0.0;
        if let Some(source) = &page.banner {
            let banner = self.images.paint_with_radius(
                ui,
                source,
                vec2(width, (width * 0.23).clamp(140.0, 250.0)),
                data::anime_title(ui.ctx(), &page),
                12,
            );
            let mut fade = banner.rect;
            fade.min.y += fade.height() * 0.48;
            widgets::gradient(ui, fade, egui::Color32::TRANSPARENT, BACKGROUND());
            cover_origin.y = banner.rect.bottom() - banner.rect.height() * 0.40;
            heading_offset = banner.rect.height() * 0.24;
            match Artwork::Banner.title_inline_action(
                ui,
                banner,
                &page,
                !self.saving_detail_artwork,
            ) {
                Some(ArtworkAction::Enlarge) => {
                    self.detail_artwork = Some((page.id, Artwork::Banner))
                }
                Some(ArtworkAction::Save) => self.save_artwork(ui.ctx(), &page, Artwork::Banner),
                None => {}
            }
        }
        let poster = if side_by_side {
            let base = (width * 0.22).clamp(160.0, 205.0);
            let limit = (width * 0.26).clamp(base, 300.0);
            self.detail_cover_width(ui, &page, hero_width, base, limit)
        } else {
            width.min(150.0)
        };
        // The banner owns its normal layout space. Paint the poster over it in a
        // child UI, then advance past the lowest part of the hero.
        let mut cover_ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("detail-cover")
                .max_rect(egui::Rect::from_min_size(
                    cover_origin,
                    vec2(poster, poster * 1.42),
                ))
                .layout(egui::Layout::top_down(egui::Align::LEFT)),
        );
        if self.detail_cover(&mut cover_ui, &page, poster) {
            self.detail_artwork = Some((page.id, Artwork::Poster));
        }
        let mut hero_bottom = cover_ui.min_rect().bottom();
        if side_by_side {
            let content = (hero_width - poster - 24.0).max(1.0);
            let mut content_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("detail-content")
                    .max_rect(egui::Rect::from_min_size(
                        cover_origin + vec2(poster + 24.0, heading_offset),
                        vec2(content, 0.0),
                    ))
                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
            );
            content_ui.set_width(content);
            let gap = 24.0;
            let tools = if content >= 900.0 {
                self.detail_tools_width(&content_ui, &page)
            } else {
                f32::INFINITY
            };
            let facts = content - gap - tools;
            if facts >= 400.0 {
                content_ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.allocate_ui_with_layout(
                        vec2(facts, 0.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_width(facts);
                            self.detail_title_metadata(ui, &page);
                        },
                    );
                    ui.allocate_ui_with_layout(
                        vec2(tools, 0.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_width(tools);
                            ui.add_space(10.0);
                            self.detail_tools(ui, &page);
                        },
                    );
                });
            } else {
                self.detail_title_metadata(&mut content_ui, &page);
                self.detail_tools(&mut content_ui, &page);
            }
            hero_bottom = hero_bottom.max(content_ui.min_rect().bottom());
        }
        ui.advance_cursor_after_rect(egui::Rect::from_min_max(
            cover_origin,
            egui::pos2(
                cover_origin.x + hero_width,
                hero_bottom.max(ui.cursor().top()),
            ),
        ));
        if !side_by_side {
            ui.add_space(16.0);
            self.detail_heading(ui, &page);
        }

        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(
                (cover_inset * 0.6).round() as i8,
                0,
            ))
            .show(ui, |ui| {
                ui.add_space(4.0);
                widgets::divider(ui);
                ui.add_space(6.0);
                let story_width = ui.available_width().min(1220.0);
                ui.scope(|ui| {
                    ui.set_max_width(story_width);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    ui.spacing_mut().item_spacing.y = 5.0;
                    self.detail_story(ui, &page, loading, error.as_deref());
                });
                if self.detail_relations_visible(page.id) {
                    super::jumps::anchor(ui, super::jumps::Jump::DetailRelations);
                }
                self.detail_relations(ui, page.id);
                self.detail_recommendations(ui, page.id);
            });
    }

    pub(super) fn detail_recommendations(&mut self, ui: &mut egui::Ui, source: usize) {
        let Some(id) = data::nonzero_media_id(source) else {
            return;
        };
        let request = Request::Recommendations {
            id,
            include_adult: self.workspace.enable_hentai,
        };
        if !self.refreshing_cache
            && self.listings[&List::Recommendations].request.as_ref() != Some(&request)
        {
            self.load(ui.ctx(), List::Recommendations, request, false);
        }
        ui.add_space(28.0);
        super::jumps::anchor(ui, super::jumps::Jump::DetailRecommendations);
        ui.heading(RichText::new(tr!(you_might_also_like)).size(23.0));
        let manga = self.detail.as_ref().is_some_and(|detail| {
            detail.page.id == source && detail.page.media_type == Some(MediaKind::Manga)
        });
        ui.label(
            RichText::new(if manga {
                tr!(community_picks_for_your_next_read_ranked)
            } else {
                tr!(community_picks_for_your_next_watch_ranked)
            })
            .color(MUTED()),
        );
        ui.add_space(16.0);
        if !self.listings[&List::Recommendations].items.is_empty() {
            self.shelf(
                ui,
                List::Recommendations,
                ui.available_width().clamp(1.0, 188.0),
                None,
            );
        }
        let state = &self.listings[&List::Recommendations];
        if state.items.is_empty() && !state.loading && state.error.is_none() {
            ui.label(
                RichText::new(if state.has_next_page {
                    tr!(no_matching_titles_on_this_page_there)
                } else {
                    tr!(no_recommendations_available_for_this_title_yet)
                })
                .color(MUTED()),
            );
            if state.has_next_page && super::listing::near_vertical_end(ui) {
                self.load_next_listing(ui.ctx(), List::Recommendations);
            }
        } else {
            self.list_feedback(ui, List::Recommendations, false);
        }
    }

    // Start fresh on every layout so shrinking content, style changes and resizing
    // cannot retain an oversized cover. Only non-action header content is measured;
    // library controls and story rendering run in the real layout only.
    fn detail_cover_width(
        &mut self,
        ui: &mut egui::Ui,
        page: &AnimePage,
        width: f32,
        base: f32,
        limit: f32,
    ) -> f32 {
        widgets::adaptive_cover_width(
            ui,
            "detail-header-measure",
            base..=limit,
            0.5,
            |poster| (width - poster - 24.0).max(1.0),
            |measure| self.detail_title_metadata(measure, page),
        )
    }

    pub(super) fn detail_cover(&mut self, ui: &mut egui::Ui, page: &AnimePage, width: f32) -> bool {
        let poster = self.images.paint_with_radius(
            ui,
            &page.image,
            vec2(width, width * 1.42),
            data::anime_title(ui.ctx(), page),
            10,
        );
        widgets::adult_badge(ui, poster.rect, page.is_adult);
        let action =
            Artwork::Poster.title_inline_action(ui, poster, page, !self.saving_detail_artwork);
        if matches!(action, Some(ArtworkAction::Save)) {
            self.save_artwork(ui.ctx(), page, Artwork::Poster);
        }
        let can_copy_link = super::card_menu::valid_id(page.id);
        let url = if can_copy_link {
            Some(data::anilist_url(page))
        } else {
            data::checked_anilist_url(&page.url).map(String::from)
        };
        if let Some(url) = url {
            ui.add_space(12.0);
            let link = ui.hyperlink_to(
                RichText::new(tr!(view_on_anilist))
                    .size(12.0)
                    .color(ACCENT()),
                url,
            );
            let rect =
                egui::Rect::from_min_size(link.rect.right_top() + vec2(5.0, 1.0), vec2(12.0, 12.0));
            widgets::icon(ui.painter(), rect, Icon::External, ACCENT());
            if can_copy_link {
                widgets::context_menu(&link, |ui| {
                    if ui.button(tr!(copy_anilist_link)).clicked() {
                        super::card_menu::copy_anilist_link(ui.ctx(), page);
                        ui.close();
                    }
                });
            }
        }
        matches!(action, Some(ArtworkAction::Enlarge))
    }

    pub(super) fn detail_heading(&mut self, ui: &mut egui::Ui, page: &AnimePage) {
        self.detail_title_metadata(ui, page);
        ui.add_space(16.0);
        self.detail_tools(ui, page);
    }

    pub(super) fn detail_title(&mut self, ui: &mut egui::Ui, page: &AnimePage) {
        let title = data::anime_title(ui.ctx(), page);
        let title_size = if ui.available_width() < 480.0 {
            28.0
        } else {
            34.0
        };
        let title_label = || {
            egui::Label::new(RichText::new(title).size(title_size).strong())
                .wrap()
                .selectable(false)
        };
        let first = alternate_title_candidates(title, page).next();
        if first.is_none() && !super::anime_info::has_supplementary(page) {
            ui.add(title_label());
            return;
        }
        let subtitle = first.filter(|title| inline_subtitle(title));
        if subtitle.is_some() {
            ui.add(title_label());
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 3.0);
            ui.spacing_mut().button_padding.x = 4.0;
            if let Some(subtitle) = subtitle {
                ui.add(
                    egui::Label::new(RichText::new(subtitle).size(14.0).color(MUTED()))
                        .selectable(false),
                );
            } else {
                ui.add(title_label());
                ui.add_space(8.0);
            }
            if first.is_some() {
                more_titles(ui, title, page);
            }
            if let Some(studio) = super::anime_info::supplementary(ui, page)
                && !self.refreshing_cache
            {
                self.visit(View::Studios);
                self.studios.open_studio(
                    ui.ctx(),
                    zanui::backend::studios::Studio {
                        id: studio.id,
                        name: studio.name,
                        is_animation_studio: studio.is_animation_studio,
                        ..Default::default()
                    },
                );
            }
        });
    }

    fn detail_title_metadata(&mut self, ui: &mut egui::Ui, page: &AnimePage) {
        self.detail_title(ui, page);
        self.detail_metadata(ui, page);
    }

    fn detail_read_menu(&mut self, ui: &mut egui::Ui, page: &AnimePage) {
        let read = action(ui, Icon::Library, tr!(read_manga), true);
        egui::Popup::menu(&read).show(|ui| {
            if ui
                .add_enabled(
                    super::card_menu::valid_id(page.id),
                    egui::Button::new(tr!(read_local_manga)),
                )
                .on_hover_text(tr!(open_the_local_chapter_reader_and_manage))
                .clicked()
            {
                self.reader.open(page);
                ui.close();
            }
            if ui.button(tr!(read_online_manga)).clicked() {
                self.reader.open_online(page, ui.ctx());
                ui.close();
            }
        });
    }

    fn detail_metadata(&mut self, ui: &mut egui::Ui, page: &AnimePage) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            badge(
                ui,
                data::media_status_label(page.status, page.media_type),
                ACCENT(),
            );
            super::widgets::metadata_fields(ui, page, true);
        });
        super::anime_info::airing(ui, page, true);
        if !page.genres.is_empty() {
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(7.0, 7.0);
                for genre in &page.genres {
                    pill(ui, genre);
                }
            });
        }

        ui.add_space(5.0);
    }

    pub(super) fn detail_story(
        &mut self,
        ui: &mut egui::Ui,
        page: &Arc<AnimePage>,
        loading: bool,
        error: Option<&str>,
    ) {
        let description = markdown::cached_source(ui.ctx(), &page.description);
        let loading_delay = Duration::from_millis(200);
        if loading
            && description.is_empty()
            && let Some(since) = self.detail_loading_since
        {
            let elapsed = since.elapsed();
            if elapsed < loading_delay {
                ui.ctx().request_repaint_after(loading_delay - elapsed);
            } else {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr!(loading_full_details))
                            .size(12.0)
                            .color(MUTED()),
                    );
                });
                ui.add_space(10.0);
            }
        }
        if let Some(error) = error {
            ui.colored_label(GOLD(), tr!(full_details_unavailable))
                .on_hover_text(error);
            if secondary(ui, tr!(retry_details)).clicked() {
                self.open(ui.ctx(), Arc::clone(page));
            }
            ui.add_space(12.0);
        }
        super::jumps::anchor(ui, super::jumps::Jump::DetailStory);
        ui.heading(RichText::new(tr!(the_story)).size(23.0));
        ui.add_space(4.0);
        markdown::show(
            ui,
            &mut self.markdown,
            if description.is_empty() {
                tr!(no_synopsis_available_yet)
            } else {
                &description
            },
        );
    }
}
