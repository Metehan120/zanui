use crate::frontend::i18n::tr;
use std::sync::Arc;

use eframe::egui::{self, RichText, vec2};
use zanui::backend::{
    cache::{AnimePage, ImageType},
    community,
};

use crate::frontend::{
    anime_info, card_menu, characters, data,
    detail::{Artwork, ArtworkAction, ArtworkImage},
    images::Images,
    listing::near_vertical_end,
    markdown,
    theme::{ACCENT, BACKGROUND, BORDER, GOLD, MUTED, SIDEBAR, TEXT, alpha},
    widgets,
};

use super::{
    NavigationResponse, Outcome, Preview, Target, animation_id, queue_studio_request, take_request,
};

pub(super) fn preview_card_glass(ui: &mut egui::Ui) {
    widgets::match_background(ui);
    let fill = alpha(SIDEBAR(), 120);
    ui.visuals_mut().widgets.inactive.bg_fill = fill;
    ui.visuals_mut().widgets.inactive.weak_bg_fill = fill;
}

pub(super) fn preview_card_frame(ui: &egui::Ui, glass: bool) -> egui::Frame {
    if glass {
        widgets::contextual_panel(ui)
            .fill(alpha(SIDEBAR(), 120))
            .stroke(egui::Stroke::new(1.0, alpha(TEXT(), 24)))
    } else {
        widgets::contextual_panel(ui)
    }
}

impl Preview {
    #[cfg(test)]
    pub(in crate::frontend) fn show(
        &mut self,
        ctx: &egui::Context,
        images: &mut Images,
        favorites: &mut std::collections::BTreeSet<u32>,
    ) -> Option<Target> {
        match self.show_with_tools(
            ctx,
            images,
            favorites,
            false,
            true,
            &mut card_menu::library_actions,
        ) {
            Some(Outcome::FullPage(target)) => Some(target),
            _ => None,
        }
    }

    /// Returns navigation or export requests to the parent, which also owns the image frame.
    pub(in crate::frontend) fn show_with_tools(
        &mut self,
        ctx: &egui::Context,
        images: &mut Images,
        favorites: &mut std::collections::BTreeSet<u32>,
        glass_cards: bool,
        can_save_artwork: bool,
        library_tools: &mut impl FnMut(&mut egui::Ui, &AnimePage),
    ) -> Option<Outcome> {
        self.handle_escape(ctx);
        let target = self.target.clone()?;
        if let Target::Anime(page) = &target {
            self.ensure_relations(ctx, page.id);
        }
        let viewport = ctx.content_rect();
        let width = (viewport.width() - 64.0).clamp(1.0, 960.0);
        let height = (viewport.height() - 64.0).max(1.0);
        let frame = widgets::glass_panel()
            .fill(alpha(BACKGROUND(), 224))
            .stroke(egui::Stroke::new(1.0, BORDER()));
        let margins = frame.total_margin().sum();
        let inner_width = (width - margins.x).max(1.0);
        let opacity = widgets::animate_bool(ctx, animation_id(), true, 0.16);
        let mut back = false;
        let mut close = false;
        let mut open_full = false;
        let mut characters = false;
        let mut retry = false;
        let mut linked = None;
        let mut cast_character = None;
        let mut related = None;
        let mut artwork_action = None;
        let mut more = false;
        let modal = egui::Modal::new(egui::Id::unique("peek-preview-modal"))
            .area(
                egui::Modal::default_area(egui::Id::unique("peek-preview-modal"))
                    .default_size(vec2(width, height))
                    .anchor(
                        egui::Align2::CENTER_CENTER,
                        vec2(0.0, 16.0 * (1.0 - opacity)),
                    )
                    .constrain_to(viewport)
                    .fade_in(false),
            )
            .frame(egui::Frame::NONE)
            .backdrop_color(egui::Color32::from_black_alpha((96.0 * opacity) as u8))
            .show(ctx, |ui| {
                ui.multiply_opacity(opacity);
                if self.editor_open {
                    ui.disable();
                }
                frame.show(ui, |ui| {
                    ui.set_width(inner_width);
                    // Clamp the preferred body height to the space left after chrome,
                    // so roomy previews still keep their controls on small screens.
                    let top = ui.cursor().top();
                    ui.horizontal_wrapped(|ui| {
                        if !self.history.is_empty() {
                            back = widgets::secondary(ui, tr!(back)).clicked();
                        }
                        close = widgets::tertiary(ui, tr!(close))
                            .on_hover_text(tr!(close_preview_esc))
                            .clicked();
                        if matches!(target, Target::Cast { .. }) {
                            open_full = widgets::primary(ui, tr!(open_characters_page)).clicked();
                        }
                        if !matches!(target, Target::Staff { .. } | Target::Cast { .. }) {
                            open_full = widgets::primary(ui, tr!(open_full_page)).clicked();
                        }
                        if let Target::Anime(page) = &target {
                            characters = widgets::secondary(ui, tr!(meet_the_characters))
                                .navigation_clicked()
                                && card_menu::queue_characters(ctx, Arc::clone(page));
                        }
                    });
                    ui.separator();
                    let chrome_height = ui.cursor().top() - top;
                    let body_height = (height - margins.y - chrome_height).max(1.0);
                    let mut scroll = egui::ScrollArea::vertical()
                        .id_salt("peek-body")
                        .scroll_source(egui::scroll_area::ScrollSource::ALL)
                        .auto_shrink([false, true])
                        .min_scrolled_height(body_height.min(560.0))
                        .max_height(body_height);
                    if self.reset_scroll {
                        scroll = scroll.scroll_offset(egui::Vec2::ZERO);
                    }
                    scroll.show(ui, |ui| {
                        ui.set_max_width(inner_width);
                        ui.set_min_height(body_height.min(560.0));
                        if self.loading {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(tr!(updating_details)).small().color(MUTED()),
                                );
                            });
                        }
                        if let Some(error) = &self.error {
                            ui.colored_label(
                                GOLD(),
                                tr!(couldn_t_update_details_existing_data_has),
                            );
                            ui.label(RichText::new(error).small().color(MUTED()));
                            retry = widgets::secondary(ui, tr!(retry_details)).clicked();
                            ui.add_space(8.0);
                        }
                        match &target {
                            Target::Anime(page) => {
                                artwork_action = self
                                    .anime(ui, images, page, library_tools, can_save_artwork)
                                    .and_then(|(kind, action)| {
                                        kind.title_image(ctx, page).map(|image| (image, action))
                                    });
                                related = self.relation_cards(ui, images, glass_cards);
                            }
                            Target::Character(character) => {
                                (related, artwork_action) = self.character(
                                    ui,
                                    images,
                                    character,
                                    favorites,
                                    glass_cards,
                                    can_save_artwork,
                                );
                            }
                            Target::Staff { entries, .. } => self.staff(ui, images, entries),
                            Target::Cast {
                                title,
                                entries,
                                page,
                                has_next_page,
                                ..
                            } => {
                                ui.heading(tr!(characters_title; title = title));
                                if entries.is_empty() && !self.loading && self.error.is_none() {
                                    ui.label(tr!(no_characters_available_yet));
                                }
                                use characters::widgets::{
                                    CARD_GAP, card_layout, favorite_in_rect, portrait_card,
                                };
                                let (columns, width) = card_layout(ui.available_width());
                                for row in entries.chunks(columns) {
                                    ui.horizontal_top(|ui| {
                                        ui.spacing_mut().item_spacing.x = CARD_GAP;
                                        for character in row {
                                            ui.vertical(|ui| {
                                                ui.set_width(width);
                                                let name = characters::spoiler_text(
                                                    &character.name,
                                                    false,
                                                );
                                                let native = characters::spoiler_text(
                                                    &character.native_name,
                                                    false,
                                                );
                                                let card = ui
                                                    .scope(|ui| {
                                                        if glass_cards {
                                                            preview_card_glass(ui);
                                                        }
                                                        portrait_card(
                                                            ui,
                                                            images,
                                                            ("cast-character", character.id),
                                                            width,
                                                            &name,
                                                            &character.image,
                                                            &native,
                                                            &tr!(favourites; character.favourites),
                                                        )
                                                    })
                                                    .inner;
                                                let heart = favorite_in_rect(
                                                    ui,
                                                    favorites,
                                                    character.id,
                                                    card.rect,
                                                );
                                                if card.navigation_clicked()
                                                    && !heart.contains_pointer()
                                                    && character.id > 0
                                                {
                                                    cast_character = Some(Target::Character(
                                                        Arc::new(character.clone()),
                                                    ));
                                                }
                                            });
                                        }
                                    });
                                    ui.add_space(CARD_GAP);
                                }
                                more = *has_next_page
                                    && *page < i32::MAX as u32
                                    && !self.loading
                                    && self.error.is_none()
                                    && ui.is_visible()
                                    && !ui.is_sizing_pass()
                                    && near_vertical_end(ui);
                            }
                        }
                        // markdown::show normally queues parent navigation.
                        // Capture it here so body links replace only this peek.
                        linked = markdown::take_navigation(ctx);
                    });
                });
            });
        self.reset_scroll = false;
        if !self.editor_open {
            match artwork_action {
                Some((image, ArtworkAction::Save)) => return Some(Outcome::SaveArtwork(image)),
                Some((image, ArtworkAction::Enlarge)) => self.artwork = Some(image),
                None => {}
            }
            if let Some(image) = self.artwork.take() {
                let (keep_open, save) = image.show(ctx, images, can_save_artwork);
                let outcome = save.then(|| Outcome::SaveArtwork(image.clone()));
                self.artwork = keep_open.then_some(image);
                return outcome;
            }
        }
        if !self.editor_open && (close || modal.should_close()) {
            self.close(ctx);
            return None;
        }
        if back {
            self.back(ctx);
            return None;
        }
        if characters {
            if let Some(target) = take_request(ctx) {
                self.navigate(ctx, target);
            }
            return None;
        }
        if let Some(page) = related {
            self.navigate(ctx, Target::Anime(Arc::new(page)));
            return None;
        }
        if let Some(character) = cast_character {
            self.navigate(ctx, character);
            return None;
        }

        if open_full {
            let target = self.target.clone();
            self.close(ctx);
            return target.map(Outcome::FullPage);
        }
        if let Some(linked) = linked {
            let target = match linked {
                markdown::Target::Anime(id) => Target::Anime(Arc::new(AnimePage {
                    id: id as usize,
                    title: format!("Anime {id}"),
                    media_type: Some(zanui::backend::cache::MediaKind::Anime),
                    ..Default::default()
                })),
                markdown::Target::Manga(id) => Target::Anime(Arc::new(AnimePage {
                    id: id as usize,
                    title: format!("Manga {id}"),
                    media_type: Some(zanui::backend::cache::MediaKind::Manga),
                    ..Default::default()
                })),
                markdown::Target::Character(id) => {
                    Target::Character(Arc::new(community::Character {
                        id,
                        name: format!("Character {id}"),
                        ..Default::default()
                    }))
                }
            };
            self.navigate(ctx, target);
        } else if retry {
            self.load(ctx, target);
        } else if more
            && modal.is_top_modal
            && !self.editor_open
            && let Target::Cast {
                media_id,
                title,
                entries,
                page,
                ..
            } = target
        {
            self.load_with_entrance(
                ctx,
                Target::Cast {
                    media_id,
                    title,
                    entries,
                    page: page + 1,
                    has_next_page: true,
                },
                false,
            );
        }
        None
    }

    fn anime(
        &mut self,
        ui: &mut egui::Ui,
        images: &mut Images,
        page: &AnimePage,
        library_tools: &mut impl FnMut(&mut egui::Ui, &AnimePage),
        can_save_artwork: bool,
    ) -> Option<(Artwork, ArtworkAction)> {
        let title = data::anime_title(ui.ctx(), page);
        let mut artwork_action = None;
        if let Some(banner) = &page.banner {
            let width = ui.available_width();
            let image = images.paint_with_radius(
                ui,
                banner,
                vec2(width, (width * 0.19).min(160.0)),
                title,
                10,
            );
            artwork_action = Artwork::Banner
                .title_inline_action(ui, image, page, can_save_artwork)
                .map(|action| (Artwork::Banner, action));
            ui.add_space(14.0);
        }
        let mut paint_poster = |ui: &mut egui::Ui, size| {
            let image = images.paint_with_radius(ui, &page.image, size, title, 10);
            if let Some(action) =
                Artwork::Poster.title_inline_action(ui, image, page, can_save_artwork)
            {
                artwork_action = Some((Artwork::Poster, action));
            }
        };
        let cover_width = ui.available_width().clamp(1.0, 136.0);
        if ui.available_width() >= 440.0 {
            anime_header(
                ui,
                |ui| {
                    anime_heading(ui, page);
                    card_menu::measure_library_actions(ui, page);
                },
                |ui| {
                    anime_heading(ui, page);
                    library_tools(ui, page);
                },
                paint_poster,
            );
        } else {
            paint_poster(ui, vec2(cover_width, cover_width * 1.42));
            ui.add_space(12.0);
            anime_heading(ui, page);
            library_tools(ui, page);
        }
        ui.add_space(16.0);
        ui.heading(tr!(synopsis));
        self.description(ui, &page.description, false);
        artwork_action
    }

    fn character(
        &mut self,
        ui: &mut egui::Ui,
        images: &mut Images,
        character: &community::Character,
        favorites: &mut std::collections::BTreeSet<u32>,
        glass_cards: bool,
        can_save_artwork: bool,
    ) -> (Option<AnimePage>, Option<(ArtworkImage, ArtworkAction)>) {
        let portrait = if character.image.trim().is_empty() {
            ImageType::Missing
        } else {
            ImageType::ImageUrl(character.image.clone())
        };
        let width = ui.available_width().clamp(1.0, 128.0);
        let name = characters::spoiler_text(&character.name, self.show_spoilers);
        let mut artwork_action = None;
        let mut paint_portrait = |ui: &mut egui::Ui| {
            let portrait = ui.scope(|ui| {
                let response =
                    images.paint_with_radius(ui, &portrait, vec2(width, width * 1.42), &name, 10);
                let kind = Artwork::Portrait;
                if let Some(action) = kind.inline_action(ui, response, &portrait, can_save_artwork)
                {
                    let image = ArtworkImage::new(
                        kind,
                        &portrait,
                        &name,
                        format!("anilist-character-{}", character.id),
                    );
                    artwork_action = Some((image, action));
                }
            });
            characters::widgets::favorite_in_rect(
                ui,
                favorites,
                character.id,
                portrait.response.rect,
            );
        };
        let heading = |ui: &mut egui::Ui| {
            ui.label(RichText::new(&name).size(28.0).strong());
            if character.native_name != character.name {
                ui.label(
                    RichText::new(characters::spoiler_text(
                        &character.native_name,
                        self.show_spoilers,
                    ))
                    .color(MUTED()),
                );
            }
            ui.horizontal_wrapped(|ui| {
                for (label, value) in [
                    (tr!(preview_gender), character.gender.as_str()),
                    (tr!(preview_age), character.age.as_str()),
                    (tr!(preview_blood_type), character.blood_type.as_str()),
                ] {
                    if !value.trim().is_empty() {
                        let value = characters::spoiler_text(value, self.show_spoilers);
                        widgets::fact(ui, label, &value);
                    }
                }
            });
            ui.label(
                RichText::new(tr!(favourites; character.favourites))
                    .small()
                    .color(MUTED()),
            );
        };
        if ui.available_width() >= 440.0 {
            let text_width = (ui.available_width() - width - 16.0).max(1.0);
            ui.horizontal_top(|ui| {
                paint_portrait(ui);
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.set_width(text_width);
                    heading(ui);
                });
            });
        } else {
            paint_portrait(ui);
            ui.add_space(12.0);
            heading(ui);
        }
        ui.add_space(16.0);

        ui.heading(tr!(about));
        if [
            &character.description,
            &character.name,
            &character.native_name,
            &character.gender,
            &character.age,
            &character.blood_type,
        ]
        .iter()
        .any(|text| text.contains("~!"))
        {
            ui.checkbox(&mut self.show_spoilers, tr!(show_spoilers));
        }
        self.description(ui, &character.description, true);
        let mut selected = None;
        let media: Vec<_> = character
            .media
            .iter()
            .filter(|media| media.id > 0)
            .collect();
        if !media.is_empty() {
            use characters::widgets::{CARD_GAP, card_layout, portrait_card};
            ui.add_space(12.0);
            ui.heading(tr!(related_titles));
            let (columns, width) = card_layout(ui.available_width());
            let language = data::title_language(ui.ctx());
            for row in media.chunks(columns) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = CARD_GAP;
                    for media in row {
                        let media_label = characters::media_label(media.media_type);
                        if ui
                            .scope(|ui| {
                                if glass_cards {
                                    preview_card_glass(ui);
                                }
                                portrait_card(
                                    ui,
                                    images,
                                    ("preview-character-media", media.id),
                                    width,
                                    characters::media_title(media, language),
                                    &media.image,
                                    "",
                                    &tr!(media_label_open_title; media_label = media_label),
                                )
                            })
                            .inner
                            .navigation_clicked()
                        {
                            selected = Some(characters::anime_placeholder(media));
                        }
                    }
                });
                ui.add_space(CARD_GAP);
            }
        }
        (selected, artwork_action)
    }

    fn staff(&mut self, ui: &mut egui::Ui, images: &mut Images, entries: &[community::Staff]) {
        ui.heading(tr!(staff));
        if entries.is_empty() && !self.loading && self.error.is_none() {
            ui.label(RichText::new(tr!(no_staff_information_available_yet)).color(MUTED()));
        }
        for (index, staff) in entries.iter().enumerate() {
            ui.push_id(index, |ui| {
                ui.add_space(12.0);
                ui.horizontal_top(|ui| {
                    let portrait = if staff.image.is_empty() {
                        ImageType::Missing
                    } else {
                        ImageType::ImageUrl(staff.image.clone())
                    };
                    images.paint_with_radius(ui, &portrait, vec2(64.0, 90.0), &staff.name, 8);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&staff.name).strong().size(18.0));
                        if !staff.native_name.is_empty() && staff.native_name != staff.name {
                            ui.label(RichText::new(&staff.native_name).color(MUTED()));
                        }
                        ui.label(&staff.role);
                        if let Some(url) = data::checked_anilist_url(&staff.site_url)
                            && url.path().starts_with("/staff/")
                        {
                            ui.hyperlink_to(tr!(view_on_anilist), url.as_str());
                        }
                    });
                });
                ui.collapsing(tr!(about), |ui| {
                    self.description(ui, &staff.description, false);
                });
                ui.separator();
            });
        }
    }

    pub(super) fn description(&mut self, ui: &mut egui::Ui, description: &str, character: bool) {
        let show_spoilers = character && self.show_spoilers;
        if self.prepared_description.as_ref().is_none_or(
            |(original, was_character, spoilers, _)| {
                original != description || *was_character != character || *spoilers != show_spoilers
            },
        ) {
            // Filter raw text before normalization so malformed spoilers stay hidden.
            let prepared = if character {
                markdown::source(&characters::spoiler_text(description, show_spoilers))
            } else {
                markdown::source(description)
            };
            self.prepared_description =
                Some((description.to_owned(), character, show_spoilers, prepared));
        }
        let text = &self.prepared_description.as_ref().unwrap().3;
        markdown::show(
            ui,
            &mut self.markdown,
            if text.trim().is_empty() {
                tr!(no_description_available_yet)
            } else {
                text
            },
        );
    }

    pub(super) fn relation_cards(
        &mut self,
        ui: &mut egui::Ui,
        images: &mut Images,
        glass_cards: bool,
    ) -> Option<AnimePage> {
        let mut selected = None;
        if self
            .relations
            .iter()
            .all(|state| state.items.is_empty() && !state.loading && state.error.is_none())
        {
            return None;
        }
        ui.add_space(12.0);
        ui.heading(tr!(prequel_sequel));
        for (index, label) in [tr!(prequel), tr!(sequel)].into_iter().enumerate() {
            let state = &self.relations[index];
            if state.items.is_empty() && !state.loading && state.error.is_none() {
                continue;
            }
            let mut label_width = None;
            for page in &state.items {
                let title = data::anime_title(ui.ctx(), page);
                let frame = preview_card_frame(ui, glass_cards)
                    .inner_margin(8)
                    .show(ui, |ui| {
                        ui.set_width((ui.available_width() - 2.0).max(1.0));
                        ui.horizontal(|ui| {
                            if ui.available_width() >= 140.0 {
                                images.paint_with_radius(
                                    ui,
                                    &page.image,
                                    vec2(42.0, 60.0),
                                    title,
                                    6,
                                );
                            }
                            let label_width = *label_width.get_or_insert_with(|| {
                                ui.fonts_mut(|fonts| {
                                    fonts
                                        .layout_no_wrap(
                                            label.to_owned(),
                                            egui::FontId::proportional(12.0),
                                            MUTED(),
                                        )
                                        .size()
                                        .x
                                })
                            });
                            let title_width =
                                (ui.available_width() - label_width - ui.spacing().item_spacing.x)
                                    .max(1.0);
                            ui.allocate_ui_with_layout(
                                vec2(title_width, 60.0),
                                egui::Layout::top_down(egui::Align::LEFT)
                                    .with_main_align(egui::Align::Center),
                                |ui| {
                                    ui.set_min_width(title_width);
                                    widgets::clamped_text(
                                        ui,
                                        title,
                                        14.0,
                                        ui.visuals().text_color(),
                                        2,
                                    );
                                    ui.label(
                                        RichText::new(data::media_format_label(
                                            page.format,
                                            page.media_type,
                                        ))
                                        .size(11.0)
                                        .color(MUTED()),
                                    );
                                },
                            );
                            ui.label(RichText::new(label).size(12.0).color(MUTED()));
                        });
                    });
                let response = widgets::card_target(
                    ui,
                    frame.response.rect,
                    ui.scope_id().with(("preview-relation", index, page.id)),
                    title,
                    8,
                );
                if response.navigation_clicked() {
                    selected = Some(page.clone());
                }
            }
            if state.loading {
                ui.label(
                    RichText::new(tr!(loading_story_connections))
                        .small()
                        .color(MUTED()),
                );
            }
            if let Some(error) = &state.error {
                ui.colored_label(GOLD(), tr!(couldn_t_update_connections_existing_data_has))
                    .on_hover_text(error);
            }
        }
        selected
    }
}

/// Measure only the heading; library actions must run exactly once in the visible pass.
pub(super) fn anime_header(
    ui: &mut egui::Ui,
    measure_content: impl Fn(&mut egui::Ui),
    content: impl FnOnce(&mut egui::Ui),
    cover: impl FnOnce(&mut egui::Ui, egui::Vec2),
) {
    let width = ui.available_width();
    let slot = (width * 0.34).clamp(136.0, 240.0);
    let origin = ui.cursor().min;
    let cover_width = widgets::adaptive_cover_width(
        ui,
        "preview-header-measure",
        136.0..=slot,
        0.0,
        |cover_width| (width - cover_width - 16.0).max(1.0),
        measure_content,
    );
    let text_rect = egui::Rect::from_min_size(
        origin + vec2(cover_width + 16.0, 0.0),
        vec2((width - cover_width - 16.0).max(1.0), ui.available_height()),
    );
    let mut text_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("anime-header-text")
            .max_rect(text_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    text_ui.set_width(text_rect.width());
    content(&mut text_ui);
    let height = text_ui.min_rect().height();

    let size = vec2(cover_width, cover_width * 1.42);
    let mut cover_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("anime-header-cover")
            .max_rect(egui::Rect::from_min_size(origin, size))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    cover(&mut cover_ui, size);
    ui.allocate_rect(
        egui::Rect::from_min_size(origin, vec2(width, height.max(size.y))),
        egui::Sense::hover(),
    );
}

pub(super) fn anime_heading(ui: &mut egui::Ui, page: &AnimePage) {
    ui.label(
        RichText::new(data::anime_title(ui.ctx(), page))
            .size(28.0)
            .strong(),
    );

    ui.horizontal_wrapped(|ui| {
        widgets::badge(
            ui,
            data::media_status_label(page.status, page.media_type),
            ACCENT(),
        );
        widgets::metadata_fields(ui, page, true);
        let response = ui
            .push_id(("preview-more-info", page.id), |ui| {
                ui.add(widgets::ripple_button(
                    egui::Button::new(RichText::new(tr!(more_info)).color(MUTED())).frame(false),
                ))
            })
            .inner;
        if !ui.is_enabled() || !ui.is_visible() {
            return;
        }
        egui::Popup::menu(&response).show(|ui| {
            let viewport = ui.ctx().content_rect();
            ui.set_max_width((viewport.width() - 32.0).clamp(1.0, 360.0));
            egui::ScrollArea::vertical()
                .max_height((viewport.height() - 64.0).max(1.0))
                .show(ui, |ui| {
                    anime_info::airing(ui, page, false);
                    ui.horizontal_wrapped(|ui| {
                        if let Some(count) = page.popularity {
                            ui.label(
                                RichText::new(tr!(count_tracking; count = count))
                                    .small()
                                    .color(MUTED()),
                            );
                        }
                        if let Some(count) = page.favourites {
                            ui.label(
                                RichText::new(tr!(count_favorites; count = count))
                                    .small()
                                    .color(MUTED()),
                            );
                        }
                    });
                    if let Some(studio) = anime_info::supplementary_fields(ui, page) {
                        queue_studio_request(ui.ctx(), studio);
                        ui.close();
                    }
                });
        });
    });
    if page.is_adult == Some(true) {
        ui.colored_label(GOLD(), tr!(text_18_adult_content));
    }
    ui.horizontal_wrapped(|ui| {
        for genre in page.genres.iter().take(12) {
            widgets::pill(ui, genre);
        }
    });
}
