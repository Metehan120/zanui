use crate::frontend::widgets::ComboBoxRipple;
use anilist_moe::enums::media::{MediaSeason, MediaSort};
use eframe::egui;

use crate::frontend::{
    data::{BrowseMedia, GENRES, filter_label, genre_label},
    i18n::tr,
};

pub(in crate::frontend) fn choice<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    id: &str,
    width: f32,
    value: &mut T,
    fallback: &str,
    choices: &[(T, &str)],
) {
    let label = choices
        .iter()
        .find(|(item, _)| item == value)
        .map_or(fallback, |(_, label)| *label);
    egui::ComboBox::from_id_salt(id)
        .width(width)
        .selected_text(filter_label(label))
        .show_ui_with_ripple(ui, |ui| {
            for &(item, label) in choices {
                ui.selectable_value(value, item, filter_label(label));
            }
        });
}

pub(in crate::frontend) fn genre_picker(
    ui: &mut egui::Ui,
    id: &str,
    width: f32,
    value: &mut String,
    adult_enabled: bool,
    include_adult: &mut bool,
) {
    egui::ComboBox::from_id_salt(id)
        .width(width)
        .selected_text(if value.is_empty() {
            tr!(all_genres)
        } else {
            genre_label(value)
        })
        .show_ui_with_ripple(ui, |ui| {
            ui.selectable_value(value, String::new(), tr!(all_genres));
            for &genre in GENRES {
                if genre == "Hentai" && !adult_enabled {
                    continue;
                }
                if ui
                    .selectable_value(value, genre.into(), genre_label(genre))
                    .changed()
                    && genre == "Hentai"
                {
                    *include_adult = true;
                }
            }
        });
}

pub(in crate::frontend) fn season_choices(all: &str) -> [(Option<MediaSeason>, &str); 5] {
    [
        (None, all),
        (Some(MediaSeason::Winter), tr!(winter)),
        (Some(MediaSeason::Spring), tr!(spring)),
        (Some(MediaSeason::Summer), tr!(summer)),
        (Some(MediaSeason::Fall), tr!(fall)),
    ]
}

fn sort_choices<T>(
    media: BrowseMedia,
    first: (T, &'static str),
    wrap: impl Fn(MediaSort) -> T,
    [score, trending, favorites, newest, oldest, title]: [&'static str; 6],
) -> [(T, &'static str); 9] {
    let (length, length_label) = media.length_sort();
    [
        first,
        (wrap(MediaSort::PopularityDesc), tr!(most_popular)),
        (wrap(MediaSort::ScoreDesc), score),
        (wrap(MediaSort::TrendingDesc), trending),
        (wrap(MediaSort::FavouritesDesc), favorites),
        (wrap(MediaSort::StartDateDesc), newest),
        (wrap(MediaSort::StartDate), oldest),
        (wrap(MediaSort::TitleRomaji), title),
        (wrap(length), length_label),
    ]
}

pub(in crate::frontend) fn discover_sort_choices(
    media: BrowseMedia,
) -> [(Option<MediaSort>, &'static str); 9] {
    sort_choices(
        media,
        (None, tr!(feed_order)),
        Some,
        [
            tr!(highest_rated),
            tr!(trending),
            tr!(most_favorited),
            tr!(newest_releases),
            tr!(oldest_releases),
            tr!(discover_title_a_z),
        ],
    )
}

pub(in crate::frontend) fn search_sort_choices(
    media: BrowseMedia,
) -> [(MediaSort, &'static str); 9] {
    sort_choices(
        media,
        (MediaSort::SearchMatch, tr!(best_match)),
        std::convert::identity,
        [
            tr!(form_highest_rated),
            tr!(form_trending),
            tr!(form_most_favorited),
            tr!(form_newest_releases),
            tr!(form_oldest_releases),
            tr!(title_a_z),
        ],
    )
}

/// Builds the edit without allocating space, assigning an ID, or handling focus and keys.
pub(in crate::frontend) fn search_field<'a>(
    query: &'a mut String,
    hint: impl Into<egui::WidgetText>,
) -> egui::TextEdit<'a> {
    egui::TextEdit::singleline(query)
        .align(egui::Align2::LEFT_CENTER)
        .hint_text(hint)
}
