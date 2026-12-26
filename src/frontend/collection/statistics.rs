//! Read-only statistics derived from recorded local data and their dashboard.

use crate::frontend::i18n::tr;
use eframe::egui::{self, RichText, vec2};
use std::collections::{BTreeMap, BTreeSet};
use zanui::backend::{
    library::{Library, ListStatus},
    settings::TitleLanguage,
};

use super::super::{
    ACCENT, GOLD, MUTED, TEXT,
    data::library_status_label,
    widgets::{contextual_panel, page_header},
};
use super::{
    metadata::{recorded_progress, recorded_volumes, status_index, title, valid_score},
    widgets::{CARD_GAP, empty_state, grid_layout, status_color},
};

#[derive(Default)]
struct Statistics {
    anime_titles: usize,
    manga_titles: usize,
    chapters: u64,
    volumes: u64,
    completed_anime: usize,
    completed_manga: usize,
    episodes: u64,
    minutes: u64,
    unknown_duration_episodes: u64,
    completed: usize,
    favorites: usize,
    pending: usize,
    rated: usize,
    mean_score: Option<f64>,
    statuses: [usize; 6],
    genres: Vec<(String, usize)>,
    distribution: [usize; 10],
    highest: Vec<usize>,
}

impl Statistics {
    fn from_library(library: &Library, language: TitleLanguage) -> Self {
        let mut stats = Self::default();
        let mut score_sum = 0.0;
        let mut genres = BTreeMap::<&str, usize>::new();
        for (index, entry) in library.entries.iter().enumerate() {
            if let Some(status) = status_index(entry.status) {
                stats.statuses[status] += 1;
            }
            let progress = u64::from(recorded_progress(entry));
            if entry.is_manga() {
                stats.manga_titles += 1;
                stats.chapters = stats.chapters.saturating_add(progress);
                stats.volumes = stats
                    .volumes
                    .saturating_add(u64::from(recorded_volumes(entry)));
                stats.completed_manga += usize::from(entry.status == ListStatus::Completed);
            } else {
                stats.anime_titles += 1;
                stats.episodes = stats.episodes.saturating_add(progress);
                stats.minutes = stats
                    .minutes
                    .saturating_add(progress * u64::from(entry.duration_minutes));
                if entry.duration_minutes == 0 {
                    stats.unknown_duration_episodes =
                        stats.unknown_duration_episodes.saturating_add(progress);
                }
                stats.completed_anime += usize::from(entry.status == ListStatus::Completed);
            }
            stats.completed += usize::from(entry.status == ListStatus::Completed);
            stats.favorites += usize::from(entry.favorite);
            stats.pending += usize::from(entry.pending_sync());
            let score = valid_score(entry.score);
            if score > 0.0 {
                score_sum += f64::from(score);
                stats.rated += 1;
                stats.distribution[(score.ceil() as usize - 1).min(9)] += 1;
                stats.highest.push(index);
            }
            // Count a genre once per title, not once per duplicate metadata tag.
            for genre in entry
                .genres
                .iter()
                .map(|genre| genre.trim())
                .filter(|genre| !genre.is_empty())
                .collect::<BTreeSet<_>>()
            {
                *genres.entry(genre).or_default() += 1;
            }
        }
        stats.mean_score = (stats.rated > 0).then(|| score_sum / stats.rated as f64);
        stats.genres = genres
            .into_iter()
            .map(|(genre, count)| (genre.to_owned(), count))
            .collect();
        stats
            .genres
            .sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        stats.highest.sort_by_cached_key(|&index| {
            let entry = &library.entries[index];
            // Only finite positive scores are included, so their bit order matches total_cmp.
            (
                std::cmp::Reverse(entry.score.to_bits()),
                title(entry, language).to_lowercase(),
                entry.media_id,
            )
        });

        stats
    }
}

/// A read-only dashboard of recorded local data, without inferred watch history.
pub fn statistics(ui: &mut egui::Ui, library: &Library) {
    let stats = Statistics::from_library(library, super::super::data::title_language(ui.ctx()));
    page_header(
        ui,
        None,
        tr!(your_library_in_numbers),
        tr!(a_snapshot_of_your_local_collection_based),
    );
    let metrics = [
        (
            tr!(anime_titles),
            stats.anime_titles.to_string(),
            format!("{} completed anime", stats.completed_anime),
        ),
        (
            tr!(manga_titles),
            stats.manga_titles.to_string(),
            format!("{} completed manga", stats.completed_manga),
        ),
        (
            tr!(statistics_chapters_read),
            stats.chapters.to_string(),
            tr!(recorded_manga_chapter_progress).to_owned(),
        ),
        (
            tr!(statistics_volumes_read),
            stats.volumes.to_string(),
            tr!(independent_of_chapter_progress).to_owned(),
        ),
        (
            tr!(statistics_episodes_watched),
            stats.episodes.to_string(),
            tr!(anime_episode_progress_only).to_owned(),
        ),
        (
            tr!(hours_watched),
            format!("{:.1}", stats.minutes as f64 / 60.0),
            tr!(anime_only_known_episode_durations).to_owned(),
        ),
        (
            tr!(completed),
            stats.completed.to_string(),
            tr!(titles_marked_completed).to_owned(),
        ),
        (
            tr!(mean_score),
            stats
                .mean_score
                .map_or_else(|| "—".into(), |score| format!("{score:.1}")),
            format!("{} rated anime + manga · out of 10", stats.rated),
        ),
        (
            tr!(favorites),
            stats.favorites.to_string(),
            tr!(personal_local_only_favorites).to_owned(),
        ),
        (
            tr!(pending_sync),
            stats.pending.to_string(),
            tr!(entries_with_unsynced_list_edits).to_owned(),
        ),
    ];
    let (columns, width) = grid_layout(ui.available_width(), 185.0, 3);
    for row in metrics.chunks(columns) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = CARD_GAP;
            for (label, value, hint) in row {
                contextual_panel(ui).show(ui, |ui| {
                    ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                        ui.set_width((width - 42.0).max(1.0));
                        ui.set_min_height(88.0);
                        ui.label(RichText::new(*label).size(10.0).strong().color(MUTED()));
                        ui.label(RichText::new(value).size(32.0).strong().color(
                            if *label == tr!(mean_score) {
                                GOLD()
                            } else {
                                TEXT()
                            },
                        ));
                        ui.add(
                            egui::Label::new(RichText::new(hint).small().color(MUTED())).truncate(),
                        )
                        .on_hover_text(hint);
                    });
                });
            }
        });
        ui.add_space(CARD_GAP);
    }
    if library.entries.is_empty() {
        empty_state(
            ui,
            tr!(your_story_is_still_unwritten),
            tr!(add_anime_or_manga_and_record_episodes),
        );
        return;
    }
    ui.label(RichText::new(format!("Watch hours are anime-only and exclude {} episodes with unknown duration. Chapters and volumes are tracked separately; rewatch/reread history is not inferred.", stats.unknown_duration_episodes)).small().color(MUTED()));
    ui.add_space(14.0);
    if ui.available_width() >= 760.0 {
        ui.spacing_mut().item_spacing.x = CARD_GAP;
        ui.columns(2, |columns| {
            status_panel(&mut columns[0], &stats, library.entries.len());
            genres_panel(&mut columns[1], &stats, library.entries.len());
        });
        ui.add_space(14.0);
        ui.columns(2, |columns| {
            scores_panel(&mut columns[0], &stats, library.entries.len());
            highest_panel(&mut columns[1], &stats, library);
        });
    } else {
        status_panel(ui, &stats, library.entries.len());
        ui.add_space(14.0);
        genres_panel(ui, &stats, library.entries.len());
        ui.add_space(14.0);
        scores_panel(ui, &stats, library.entries.len());
        ui.add_space(14.0);
        highest_panel(ui, &stats, library);
    }
}

fn panel_heading(ui: &mut egui::Ui, heading: &str, subtitle: &str) {
    ui.set_min_width(ui.available_width().max(0.0));
    ui.label(RichText::new(heading).size(18.0).strong().color(TEXT()));
    ui.label(RichText::new(subtitle).small().color(MUTED()));
    ui.add_space(12.0);
}

fn labeled_bar(ui: &mut egui::Ui, label: &str, count: usize, total: usize, color: egui::Color32) {
    ui.horizontal(|ui| {
        let label_width = (ui.available_width() - 48.0).max(1.0);
        ui.add_sized(
            vec2(label_width, 20.0),
            egui::Label::new(RichText::new(label).color(TEXT()))
                .truncate()
                .halign(egui::Align::LEFT),
        )
        .on_hover_text(label);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(count.to_string()).color(color));
        });
    });
    ui.add(
        egui::ProgressBar::new(count as f32 / total.max(1) as f32)
            .desired_width(ui.available_width())
            .desired_height(5.0)
            .fill(color),
    );
    ui.add_space(6.0);
}

fn status_panel(ui: &mut egui::Ui, stats: &Statistics, total: usize) {
    contextual_panel(ui).show(ui, |ui| {
        ui.set_min_height(300.0);
        panel_heading(ui, tr!(where_you_are_now), tr!(titles_by_list_status));
        for (index, status) in ListStatus::ALL.into_iter().enumerate() {
            labeled_bar(
                ui,
                library_status_label(status, None),
                stats.statuses[index],
                total,
                status_color(status),
            );
        }
    });
}

fn genres_panel(ui: &mut egui::Ui, stats: &Statistics, total: usize) {
    super::super::jumps::anchor(ui, super::super::jumps::Jump::StatisticsGenres);
    contextual_panel(ui).show(ui, |ui| {
        ui.set_min_height(300.0);
        panel_heading(
            ui,
            tr!(your_favorite_worlds),
            tr!(most_represented_genres_titles_can_have_several),
        );
        if stats.genres.is_empty() {
            ui.label(RichText::new(tr!(no_genre_metadata_yet_genres_appear_when)).color(MUTED()));
        }
        for (genre, count) in stats.genres.iter().take(6) {
            labeled_bar(ui, genre, *count, total, ACCENT());
        }
    });
}

fn scores_panel(ui: &mut egui::Ui, stats: &Statistics, total: usize) {
    contextual_panel(ui).show(ui, |ui| {
        ui.set_min_height(244.0);
        panel_heading(
            ui,
            tr!(how_you_rate),
            tr!(score_distribution_zero_is_unrated),
        );
        if stats.rated == 0 {
            ui.label(RichText::new(tr!(give_a_title_a_score_in_its)).color(MUTED()));
        } else {
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 160.0), egui::Sense::hover());
            let step = rect.width() / 10.0;
            let maximum = *stats.distribution.iter().max().unwrap_or(&1);
            for (index, count) in stats.distribution.iter().enumerate() {
                let x = rect.left() + index as f32 * step;
                let height = 110.0 * *count as f32 / maximum.max(1) as f32;
                let bar = egui::Rect::from_min_max(
                    egui::pos2(x + 3.0, rect.top() + 130.0 - height),
                    egui::pos2(x + step - 3.0, rect.top() + 130.0),
                );
                if *count > 0 {
                    ui.painter().rect_filled(bar, 3, GOLD());
                    ui.painter().text(
                        egui::pos2(x + step / 2.0, bar.top() - 4.0),
                        egui::Align2::CENTER_BOTTOM,
                        count.to_string(),
                        egui::FontId::proportional(10.0),
                        TEXT(),
                    );
                }
                ui.painter().text(
                    egui::pos2(x + step / 2.0, rect.bottom()),
                    egui::Align2::CENTER_BOTTOM,
                    (index + 1).to_string(),
                    egui::FontId::proportional(10.0),
                    MUTED(),
                );
                let hover = egui::Rect::from_min_max(
                    egui::pos2(x, rect.top()),
                    egui::pos2(x + step, rect.bottom()),
                );
                ui.interact(
                    hover,
                    ui.scope_id().with(("score-bin", index)),
                    egui::Sense::hover(),
                )
                .on_hover_text(format!(
                    "Above {} to {} / 10: {count} titles",
                    index,
                    index + 1
                ));
            }
        }
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!(
                "{} rated · {} unrated",
                stats.rated,
                total - stats.rated
            ))
            .small()
            .color(MUTED()),
        );
    });
}

fn highest_panel(ui: &mut egui::Ui, stats: &Statistics, library: &Library) {
    contextual_panel(ui).show(ui, |ui| {
        ui.set_min_height(244.0);
        panel_heading(
            ui,
            tr!(the_ones_that_stayed_with_you),
            tr!(your_rated_titles_highest_first),
        );
        if stats.highest.is_empty() {
            ui.label(RichText::new(tr!(no_scores_yet_your_personal_standouts_will)).color(MUTED()));
        }
        egui::ScrollArea::vertical()
            .id_salt("statistics-highest-rated")
            .scroll_source(egui::scroll_area::ScrollSource::ALL)
            .max_height(200.0)
            .auto_shrink([false, true])
            .show_rows(ui, 24.0, stats.highest.len(), |ui, rows| {
                for rank in rows {
                    let entry = &library.entries[stats.highest[rank]];
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{:02}", rank + 1)).color(MUTED()));
                        let title_width = (ui.available_width() - 64.0).max(1.0);
                        ui.add_sized(
                            vec2(title_width, 24.0),
                            egui::Label::new(
                                RichText::new(title(
                                    entry,
                                    super::super::data::title_language(ui.ctx()),
                                ))
                                .strong()
                                .color(TEXT()),
                            )
                            .truncate(),
                        )
                        .on_hover_text(title(entry, super::super::data::title_language(ui.ctx())));
                        ui.label(
                            RichText::new(format!("{:.1}", entry.score))
                                .strong()
                                .color(GOLD()),
                        );
                    });
                }
            });
    });
}

#[cfg(test)]
mod tests {
    use super::super::{
        CollectionUi,
        tests::{entry, library, manga_entry},
    };
    use super::*;
    use crate::frontend::data::entry_page;
    use zanui::backend::library::SyncFields;

    #[test]
    fn statistics_preserve_score_ties_genres_and_status_counts() {
        let mut first = entry(3, "Éclair");
        first.score = 8.0;
        first.genres = vec![" Drama ".into(), "Drama".into(), "".into()];
        let mut second = entry(2, "éclair");
        second.score = 8.0;
        second.status = ListStatus::Completed;
        second.genres = vec!["Drama".into(), "Action".into()];
        let mut invalid = entry(1, "First");
        invalid.score = f32::NAN;
        invalid.genres.clear();
        let library = Library {
            entries: vec![first, second, invalid],
            ..Default::default()
        };
        let stats = Statistics::from_library(&library, TitleLanguage::Preferred);
        assert_eq!(stats.highest, [1, 0]);
        assert_eq!(
            stats.statuses,
            super::super::metadata::status_counts(&library)
        );
        assert_eq!(stats.genres, [("Drama".into(), 2), ("Action".into(), 1)]);
        assert_eq!(stats.rated, 2);
    }

    #[test]
    fn highest_rated_includes_all_rated_titles_for_scrolling() {
        let library = Library {
            entries: (1..=20)
                .map(|id| {
                    let mut item = entry(id, &format!("Title {id}"));
                    item.score = id as f32 / 2.0;
                    item
                })
                .collect(),
            ..Default::default()
        };
        let stats = Statistics::from_library(&library, TitleLanguage::Preferred);
        assert_eq!(stats.highest.len(), 20);
        assert_eq!(stats.highest.first(), Some(&19));
        assert_eq!(stats.highest.last(), Some(&0));
    }

    #[test]
    fn title_language_controls_sorting_and_statistics_but_search_matches_all_aliases() {
        let mut library = library();
        library.entries[0].title_english = Some("Zulu".into());
        library.entries[0].title_romaji = Some("Romaji alias".into());
        library.entries[0].title_native = Some("日本語".into());
        library.entries[1].title_english = Some("Apple".into());
        for entry in &mut library.entries {
            entry.score = 8.0;
        }
        let mut collection = CollectionUi::default();
        assert_eq!(
            collection.filtered_indices(&library, TitleLanguage::English),
            [1, 0]
        );
        assert_eq!(
            Statistics::from_library(&library, TitleLanguage::English).highest,
            [1, 0]
        );
        assert_eq!(title(&library.entries[0], TitleLanguage::English), "Zulu");
        assert_eq!(
            title(&library.entries[0], TitleLanguage::Romaji),
            "Romaji alias"
        );
        assert_eq!(title(&library.entries[0], TitleLanguage::Native), "日本語");
        assert_eq!(title(&library.entries[1], TitleLanguage::Native), "beta");
        for query in ["ALPHA", "zulu", "ROMAJI", "日本語"] {
            collection.search = query.into();
            assert_eq!(
                collection.filtered_indices(&library, TitleLanguage::English),
                [0]
            );
        }
        let anime = entry_page(&library.entries[0]);
        assert_eq!(anime.title_english, library.entries[0].title_english);
        assert_eq!(anime.title_romaji, library.entries[0].title_romaji);
        assert_eq!(anime.title_native, library.entries[0].title_native);
    }

    #[test]
    fn excluded_dirty_titles_are_not_counted_as_pending_uploads() {
        let mut library = library();
        library.entries[0].mark_dirty(SyncFields::PROGRESS);
        library.entries[0].set_sync_disabled(true);
        assert_eq!(
            Statistics::from_library(&library, TitleLanguage::Preferred).pending,
            0
        );
        library.entries[0].set_sync_disabled(false);
        assert_eq!(
            Statistics::from_library(&library, TitleLanguage::Preferred).pending,
            1
        );
    }

    #[test]
    fn manga_statistics_never_contribute_to_anime_episodes_or_watch_time() {
        let mut anime = entry(1, "Anime");
        anime.progress = 6;
        anime.status = ListStatus::Completed;
        let mut manga = manga_entry(2, "Manga with stale anime metadata");
        manga.progress = 500;
        manga.volume_progress = 50;
        manga.duration_minutes = u32::MAX;
        manga.status = ListStatus::Completed;
        manga.score = 8.0;
        manga.sync_fields = SyncFields::SCORE;
        manga.sync_disabled = true;
        let mut unknown = manga_entry(3, "Ongoing manga");
        unknown.chapters = None;
        unknown.volumes = None;
        unknown.progress = 25;
        unknown.volume_progress = 3;
        unknown.duration_minutes = 0;
        let library = Library {
            entries: vec![anime, manga, unknown],
            ..Default::default()
        };
        let stats = Statistics::from_library(&library, TitleLanguage::Preferred);
        assert_eq!((stats.anime_titles, stats.manga_titles), (1, 2));
        assert_eq!(
            (
                stats.episodes,
                stats.minutes,
                stats.unknown_duration_episodes
            ),
            (6, 144, 0)
        );
        assert_eq!((stats.chapters, stats.volumes), (125, 13));
        assert_eq!(
            (
                stats.completed_anime,
                stats.completed_manga,
                stats.completed
            ),
            (1, 1, 2)
        );
        assert_eq!(stats.mean_score, Some(8.0));
        assert_eq!(stats.pending, 0);
        assert_eq!(stats.statuses, [1, 0, 2, 0, 0, 0]);
        let manga_only = Library {
            entries: library.entries[1..].to_vec(),
            ..Default::default()
        };
        let stats = Statistics::from_library(&manga_only, TitleLanguage::Preferred);
        assert_eq!(
            (
                stats.episodes,
                stats.minutes,
                stats.unknown_duration_episodes
            ),
            (0, 0, 0)
        );
    }

    #[test]
    fn statistics_use_recorded_progress_known_durations_and_nonzero_scores() {
        let mut library = library();
        library.entries[0].progress = 12;
        library.entries[0].status = ListStatus::Completed;
        library.entries[0].score = 10.0;
        library.entries[0].favorite = true;
        library.entries[0].sync_fields =
            SyncFields::STATUS | SyncFields::PROGRESS | SyncFields::SCORE;
        library.entries[0].genres =
            vec!["Drama".into(), " Drama ".into(), "".into(), "Action".into()];
        library.entries[1].episodes = None;
        library.entries[1].progress = 4;
        library.entries[1].duration_minutes = 0;
        library.entries[1].score = 0.5;
        library.entries.push(entry(3, "Unrated"));
        let stats = Statistics::from_library(&library, TitleLanguage::Preferred);
        assert_eq!(stats.episodes, 19);
        assert_eq!(stats.minutes, 360);
        assert_eq!(stats.unknown_duration_episodes, 4);
        assert_eq!(stats.completed, 1);
        assert_eq!(stats.favorites, 1);
        assert_eq!(stats.pending, 1);
        assert_eq!(stats.rated, 2);
        assert_eq!(stats.mean_score, Some(5.25));
        assert_eq!(stats.distribution, [1, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
        assert_eq!(stats.highest, [0, 1]);
        assert_eq!(stats.genres, [("Drama".into(), 3), ("Action".into(), 1)]);
        let empty = Statistics::from_library(&Library::default(), TitleLanguage::Preferred);
        assert_eq!(empty.mean_score, None);
        assert_eq!(empty.minutes, 0);
        assert!(empty.highest.is_empty());
    }
}
