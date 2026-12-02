use crate::frontend::i18n::tr;
use crate::frontend::preview::NavigationResponse;
use eframe::egui::{self, RichText, vec2};
use zanui::backend::{
    cache::{AnimePage, MediaKind},
    community::{Character, CharacterMedia},
    settings::TitleLanguage,
};

use super::super::{
    ACCENT, GOLD, MUTED,
    data::{checked_anilist_url, entry_artwork},
    detail::Artwork,
    images::Images,
    widgets::{contextual_panel, page_header},
};
use super::CharacterBrowser;
use super::widgets::{CARD_GAP, card_layout, loading, note, portrait_card, retry_panel};

impl CharacterBrowser {
    pub(super) fn show_detail(
        &mut self,
        ui: &mut egui::Ui,
        images: &mut Images,
        favorites: &mut std::collections::BTreeSet<u32>,
    ) -> Option<AnimePage> {
        let detail = self.detail.as_mut().unwrap();
        let character = &detail.character;
        let header = contextual_panel(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let portrait_width = ui.available_width().clamp(1.0, 176.0);
            let source = entry_artwork(&character.image);
            let mut portrait = |ui: &mut egui::Ui| {
                let response = images.paint_with_radius(
                    ui,
                    &source,
                    vec2(portrait_width, portrait_width * 1.42),
                    &character.name,
                    10,
                );
                Artwork::Portrait.standalone(ui, response, &source, &character.name, || {
                    format!("anilist-character-{}", character.id)
                });
            };
            if ui.available_width() >= 520.0 {
                ui.horizontal_top(|ui| {
                    portrait(ui);
                    ui.add_space(16.0);
                    ui.vertical(|ui| character_heading(ui, character));
                });
            } else {
                portrait(ui);
                ui.add_space(20.0);
                character_heading(ui, character);
            }
        });
        super::widgets::favorite_in_rect(ui, favorites, character.id, header.response.rect);
        ui.add_space(24.0);
        contextual_panel(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 28.0;
                for (label, value) in [
                    (tr!(gender), character.gender.as_str()),
                    (tr!(age), character.age.as_str()),
                    (tr!(blood_type), character.blood_type.as_str()),
                ] {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(label).size(9.0).color(MUTED()));
                        ui.label(
                            RichText::new(if value.trim().is_empty() {
                                "—"
                            } else {
                                value
                            })
                            .strong(),
                        );
                    });
                }
            });
        });
        ui.add_space(24.0);
        if detail.loading {
            loading(ui, tr!(loading_character_details));
        }
        let retry = detail
            .error
            .as_ref()
            .is_some_and(|error| retry_panel(ui, error));
        ui.heading(RichText::new(tr!(about)).size(20.0));
        let description = super::super::markdown::cached_source(ui.ctx(), &character.description);
        if description.contains("~!") {
            ui.checkbox(&mut detail.show_spoilers, tr!(show_spoilers));
        }
        let description = spoiler_text(&description, detail.show_spoilers);
        super::super::markdown::show(
            ui,
            &mut self.markdown,
            if description.trim().is_empty() {
                tr!(no_description_available_yet)
            } else {
                &description
            },
        );
        ui.add_space(28.0);
        ui.heading(RichText::new(tr!(related_titles)).size(20.0));
        ui.add_space(14.0);
        let (columns, width) = card_layout(ui.available_width());
        let mut selected = None;
        let language = super::super::data::title_language(ui.ctx());
        for row in character.media.chunks(columns) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = CARD_GAP;
                for media in row {
                    if portrait_card(
                        ui,
                        images,
                        ("character-media", media.id),
                        width,
                        media_title(media, language),
                        &media.image,
                        media_label(media.media_type),
                        tr!(open_title),
                    )
                    .navigation_clicked()
                    {
                        selected = Some(anime_placeholder(media));
                    }
                }
            });
            ui.add_space(CARD_GAP);
        }
        if character.media.is_empty() && !detail.loading {
            note(
                ui,
                tr!(no_related_titles_yet),
                tr!(related_titles_will_appear_here_when_they),
            );
        }
        if retry {
            self.load_detail(ui.ctx());
        }
        selected
    }
}

pub(in crate::frontend) fn anime_placeholder(media: &CharacterMedia) -> AnimePage {
    AnimePage {
        id: media.id as usize,
        media_type: media.media_type,
        episodes: media.episodes.and_then(|total| i32::try_from(total).ok()),
        chapters: media.chapters.and_then(|total| i32::try_from(total).ok()),
        volumes: media.volumes.and_then(|total| i32::try_from(total).ok()),
        title: media.title.clone(),
        title_english: media.title_english.clone(),
        title_romaji: media.title_romaji.clone(),
        title_native: media.title_native.clone(),
        image: entry_artwork(&media.image),
        ..Default::default()
    }
}

pub(in crate::frontend) fn media_title(media: &CharacterMedia, language: TitleLanguage) -> &str {
    language.select(
        &media.title,
        media.title_english.as_deref(),
        media.title_romaji.as_deref(),
        media.title_native.as_deref(),
    )
}

pub(in crate::frontend) fn media_label(kind: Option<MediaKind>) -> &'static str {
    match kind {
        Some(MediaKind::Anime) => tr!(anime),
        Some(MediaKind::Manga) => tr!(manga),
        None => tr!(media),
    }
}

fn character_heading(ui: &mut egui::Ui, character: &Character) {
    let subtitle = if character.native_name != character.name {
        character.native_name.as_str()
    } else {
        ""
    };
    page_header(ui, None, &character.name, subtitle);
    ui.label(RichText::new(tr!(favourites; character.favourites)).color(GOLD()));
    if let Some(url) = checked_anilist_url(&character.site_url) {
        ui.hyperlink_to(
            RichText::new(tr!(view_on_anilist)).color(ACCENT()),
            url.as_str(),
        );
    }
}

pub(in crate::frontend) fn spoiler_text(text: &str, show_spoilers: bool) -> String {
    let mut output = String::new();
    let mut remaining = text;
    let mut depth = 0_usize;
    while !remaining.is_empty() {
        if let Some(rest) = remaining.strip_prefix("~!") {
            if depth == 0 && !show_spoilers {
                output.push_str(tr!(spoiler_hidden));
            }
            depth += 1;
            remaining = rest;
        } else if depth > 0
            && let Some(rest) = remaining.strip_prefix("!~")
        {
            depth -= 1;
            remaining = rest;
        } else {
            let character = remaining.chars().next().unwrap();
            if show_spoilers || depth == 0 {
                output.push(character);
            }
            remaining = &remaining[character.len_utf8()..];
        }
    }
    // An unclosed spoiler stays hidden through the end of the description.
    output
}
