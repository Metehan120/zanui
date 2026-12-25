use super::{
    Context, LIBRARY_IO, action, heading, label,
    library::{
        CARD_GAP, Shelf, caption, columns_for, entry_title, indicator, page_header, page_width,
        panel, recorded, status_color, status_label, surface,
    },
    row, storage_task,
};
use crate::yoru_frontend::{catalog::styled_text_block, i18n::tr, theme};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};
use yoru::{
    Ui,
    layout::{Align, GridLayout, Justify, StackLayout},
    raw_elements::frame::Frame,
    utils::{Color, Size, TextAlign, Vec2, Wrap},
    widgets::{VirtualList, VirtualListStyle},
};
use zanui::backend::{
    library::{Library, ListStatus},
    settings::TitleLanguage,
};

pub(super) fn mount(ui: &mut Ui, cx: &Context, area: super::ScrollAreaHandle) {
    area.clear(ui);
    area.scroll_to(ui, Vec2::ZERO);
    area.add(ui, |ui| {
        page_header(
            ui,
            tr("your_library_in_numbers"),
            tr("a_snapshot_of_your_local_collection_based"),
        );
    });
    let root = {
        let mut root = area.content;
        area.add(ui, |ui| {
            root = ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto).gap(CARD_GAP),
                |ui| {
                    label(ui, tr("stats_reading"));
                },
            );
        });
        root
    };
    let callback = cx.clone();
    let language = cx.settings.borrow().title_language;
    storage_task(
        &LIBRARY_IO,
        ui,
        cx,
        root,
        move || {
            Ok([Shelf::Catalog, Shelf::Manual].map(|shelf| {
                shelf.load().map(|library| {
                    let stats = Statistics::from_library(&library, language);
                    (library, stats)
                })
            }))
        },
        move |ui, result| {
            ui.clear_children(root);
            ui.child_of(root, |ui| {
                action(ui, tr("reload"), 90.0, move |ui| mount(ui, &callback, area));
                match result {
                    Ok(libraries) => {
                        for (shelf, library) in
                            [Shelf::Catalog, Shelf::Manual].into_iter().zip(libraries)
                        {
                            heading(ui, shelf.title());
                            match library {
                                Ok(data) => {
                                    let data = Rc::new(data);
                                    let mut layout = DashboardLayout::new(page_width(ui));
                                    let dashboard = ui.stack(
                                        StackLayout::vertical(Size::Fill, Size::Auto).gap(CARD_GAP),
                                        |ui| {
                                            summary(ui, &data, shelf, language, layout);
                                        },
                                    );
                                    crate::yoru_frontend::page::watch(
                                        ui,
                                        dashboard,
                                        move |ui, node| {
                                            let next = DashboardLayout::new(page_width(ui));
                                            if next != layout {
                                                layout = next;
                                                ui.clear_children(node);
                                                ui.child_of(node, |ui| {
                                                    summary(ui, &data, shelf, language, layout)
                                                });
                                            }
                                        },
                                    );
                                }
                                Err(error) => panel(ui, |ui| muted(ui, &error)),
                            }
                        }
                    }
                    Err(error) => panel(ui, |ui| muted(ui, &error)),
                }
            });
        },
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct DashboardLayout {
    metrics: usize,
    charts: usize,
}

impl DashboardLayout {
    fn new(width: f32) -> Self {
        Self {
            metrics: columns_for(width, 185.0, 3),
            charts: if width >= 760.0 { 2 } else { 1 },
        }
    }
}

#[derive(Default)]
struct Statistics {
    anime: usize,
    manga: usize,
    completed_anime: usize,
    completed_manga: usize,
    favorites: usize,
    pending: usize,
    episodes: u64,
    chapters: u64,
    volumes: u64,
    minutes: u64,
    unknown: u64,
    statuses: [[usize; 2]; ListStatus::ALL.len()],
    genres: Vec<(String, usize)>,
    scores: [usize; 10],
    mean: Option<f64>,
    highest: Vec<usize>,
}

impl Statistics {
    fn from_library(library: &Library, language: TitleLanguage) -> Self {
        let mut stats = Self::default();
        let mut sum = 0.0;
        let mut genres = BTreeMap::new();
        for (i, entry) in library.entries.iter().enumerate() {
            let progress = u64::from(recorded(entry.progress, entry.progress_total()));
            if entry.is_manga() {
                stats.manga += 1;
                stats.chapters += progress;
                stats.volumes += u64::from(recorded(entry.volume_progress, entry.volumes));
                stats.completed_manga += usize::from(entry.status == ListStatus::Completed);
            } else {
                stats.anime += 1;
                stats.episodes += progress;
                stats.minutes = stats
                    .minutes
                    .saturating_add(progress * u64::from(entry.duration_minutes));
                if entry.duration_minutes == 0 {
                    stats.unknown += progress;
                }
                stats.completed_anime += usize::from(entry.status == ListStatus::Completed);
            }
            if let Some(i) = ListStatus::ALL
                .iter()
                .position(|status| *status == entry.status)
            {
                stats.statuses[i][usize::from(entry.is_manga())] += 1;
            }
            stats.favorites += usize::from(entry.favorite);
            stats.pending += usize::from(entry.pending_sync());
            if entry.score > 0.0 && entry.score <= 10.0 {
                sum += f64::from(entry.score);
                stats.scores[entry.score.ceil() as usize - 1] += 1;
                stats.highest.push(i);
            }
            for genre in entry
                .genres
                .iter()
                .map(|g| g.trim())
                .filter(|g| !g.is_empty())
                .collect::<BTreeSet<_>>()
            {
                *genres.entry(genre).or_insert(0usize) += 1;
            }
        }
        let rated = stats.highest.len();
        stats.mean = (rated > 0).then(|| sum / rated as f64);
        stats.genres = genres
            .into_iter()
            .map(|(genre, count)| (genre.to_owned(), count))
            .collect();
        stats
            .genres
            .sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        stats.highest.sort_by_cached_key(|&i| {
            let entry = &library.entries[i];
            (
                Reverse(entry.score.to_bits()),
                entry_title(entry, language).to_lowercase(),
                entry.media_id,
            )
        });
        stats
    }
}

fn summary(
    ui: &mut Ui,
    data: &Rc<(Library, Statistics)>,
    shelf: Shelf,
    language: TitleLanguage,
    layout: DashboardLayout,
) {
    let (library, stats) = data.as_ref();
    let total = library.entries.len();
    let rated = stats.highest.len();
    ui.grid(
        GridLayout::new(Size::Fill, Size::Auto)
            .columns(layout.metrics)
            .gap(CARD_GAP),
        |ui| {
            for (key, value, hint) in [
                (
                    "anime_titles",
                    stats.anime.to_string(),
                    tr("stats_completed_anime")
                        .replace("{count}", &stats.completed_anime.to_string()),
                ),
                (
                    "manga_titles",
                    stats.manga.to_string(),
                    tr("stats_completed_manga")
                        .replace("{count}", &stats.completed_manga.to_string()),
                ),
                (
                    "statistics_chapters_read",
                    stats.chapters.to_string(),
                    tr("recorded_manga_chapter_progress").into(),
                ),
                (
                    "statistics_volumes_read",
                    stats.volumes.to_string(),
                    tr("independent_of_chapter_progress").into(),
                ),
                (
                    "statistics_episodes_watched",
                    stats.episodes.to_string(),
                    tr("anime_episode_progress_only").into(),
                ),
                (
                    "hours_watched",
                    format!("{:.1}", stats.minutes as f64 / 60.0),
                    tr("anime_only_known_episode_durations").into(),
                ),
                (
                    "completed",
                    (stats.completed_anime + stats.completed_manga).to_string(),
                    tr("titles_marked_completed").into(),
                ),
                (
                    "mean_score",
                    stats
                        .mean
                        .map_or_else(|| "—".into(), |score| format!("{score:.1}")),
                    tr("stats_rated").replace("{count}", &rated.to_string()),
                ),
                (
                    "favorites",
                    stats.favorites.to_string(),
                    tr("personal_local_only_favorites").into(),
                ),
            ] {
                metric(ui, key, &value, &hint);
            }
            if shelf == Shelf::Catalog {
                metric(
                    ui,
                    "pending_sync",
                    &stats.pending.to_string(),
                    tr("entries_with_unsynced_list_edits"),
                );
            }
        },
    );
    if total == 0 {
        crate::yoru_frontend::page::empty(
            ui,
            yoru::utils::Icon::Heart,
            tr("your_story_is_still_unwritten"),
            tr("add_anime_or_manga_and_record_episodes"),
            |_| {},
        );
        return;
    }
    muted(
        ui,
        &tr("stats_note").replace("{count}", &stats.unknown.to_string()),
    );
    ui.grid(
        GridLayout::new(Size::Fill, Size::Auto)
            .columns(layout.charts)
            .gap(CARD_GAP),
        |ui| {
            surface(ui, Size::Px(332.0), 16.0, |ui| {
                panel_heading(ui, "where_you_are_now", "titles_by_list_status");
                for (status, [anime, manga]) in ListStatus::ALL.into_iter().zip(stats.statuses) {
                    labeled_bar(
                        ui,
                        status_label(status, None),
                        anime + manga,
                        total,
                        status_color(status),
                        Some(
                            &tr("stats_anime_manga")
                                .replace("{anime}", &anime.to_string())
                                .replace("{manga}", &manga.to_string()),
                        ),
                    );
                }
            });
            surface(ui, Size::Px(332.0), 16.0, |ui| {
                panel_heading(
                    ui,
                    "your_favorite_worlds",
                    "most_represented_genres_titles_can_have_several",
                );
                if stats.genres.is_empty() {
                    muted(ui, tr("no_genre_metadata_yet_genres_appear_when"));
                }
                for (genre, count) in stats.genres.iter().take(6) {
                    labeled_bar(
                        ui,
                        crate::yoru_frontend::i18n::genre_name(genre),
                        *count,
                        total,
                        theme::accent(),
                        None,
                    );
                }
            });
            surface(ui, Size::Px(300.0), 16.0, |ui| {
                panel_heading(ui, "how_you_rate", "score_distribution_zero_is_unrated");
                if let Some(max) = stats.scores.into_iter().max().filter(|&max| max > 0) {
                    histogram(ui, stats.scores, max);
                } else {
                    muted(ui, tr("give_a_title_a_score_in_its"));
                }
                caption(
                    ui,
                    &tr("stats_rated_unrated")
                        .replace("{rated}", &rated.to_string())
                        .replace("{unrated}", &(total - rated).to_string()),
                );
            });
            surface(ui, Size::Px(300.0), 16.0, |ui| {
                panel_heading(
                    ui,
                    "the_ones_that_stayed_with_you",
                    "your_rated_titles_highest_first",
                );
                if stats.highest.is_empty() {
                    muted(ui, tr("no_scores_yet_your_personal_standouts_will"));
                } else {
                    highest(ui, data.clone(), language);
                }
            });
        },
    );
}

fn muted(ui: &mut Ui, value: &str) {
    styled_text_block(ui, value, 12.0, |text| {
        text.color(theme::muted()).selectable(false)
    });
}

fn panel_heading(ui: &mut Ui, title: &'static str, subtitle: &'static str) {
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(3.0),
        |ui| {
            styled_text_block(ui, tr(title), 18.0, |text| text.bold().selectable(false));
            muted(ui, tr(subtitle));
        },
    );
}

fn metric(ui: &mut Ui, key: &'static str, value: &str, hint: &str) {
    surface(ui, Size::Px(114.0), 12.0, |ui| {
        theme::text(tr(key))
            .font_size(10.0)
            .bold()
            .color(theme::muted())
            .selectable(false)
            .build(ui);
        theme::text(value)
            .font_size(32.0)
            .bold()
            .color(if key == "mean_score" {
                theme::gold()
            } else {
                theme::foreground()
            })
            .selectable(false)
            .build(ui);
        muted(ui, hint);
    });
}

fn labeled_bar(
    ui: &mut Ui,
    label: &str,
    count: usize,
    total: usize,
    color: Color,
    hint: Option<&str>,
) {
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(4.0),
        |ui| {
            ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Px(24.0))
                    .align(Align::Center)
                    .gap(6.0),
                |ui| {
                    let text = theme::text(label)
                        .width(Size::Fill)
                        .wrap(Wrap::None)
                        .selectable(false)
                        .build(ui);
                    theme::tooltip(hint.unwrap_or(label)).attach(ui, text);
                    theme::text(&count.to_string())
                        .width(Size::Px(44.0))
                        .align(TextAlign::Right)
                        .color(color)
                        .selectable(false)
                        .build(ui);
                },
            );
            indicator(ui, count as f32 / total as f32, color);
        },
    );
}

fn histogram(ui: &mut Ui, scores: [usize; 10], max: usize) {
    row(ui, |ui| {
        for (i, count) in scores.into_iter().enumerate() {
            let bin = ui.frame(Frame::new(
                Size::Fill,
                Size::Auto,
                crate::yoru_frontend::CLEAR,
            ));
            ui.child_of(bin, |ui| {
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(3.0),
                    |ui| {
                        ui.stack(
                            StackLayout::vertical(Size::Fill, Size::Px(130.0))
                                .justify(Justify::End),
                            |ui| {
                                if count > 0 {
                                    theme::text(&count.to_string())
                                        .font_size(10.0)
                                        .centered(true)
                                        .selectable(false)
                                        .build(ui);
                                    let height = (110.0 * count as f32 / max as f32).max(2.0);
                                    ui.frame(
                                        Frame::new(Size::Fill, Size::Px(height), theme::gold())
                                            .radius(3),
                                    );
                                }
                            },
                        );
                        theme::text(&(i + 1).to_string())
                            .font_size(10.0)
                            .color(theme::muted())
                            .centered(true)
                            .selectable(false)
                            .build(ui);
                    },
                );
            });
            theme::tooltip(
                &tr("stats_bin_tooltip")
                    .replace("{from}", &i.to_string())
                    .replace("{to}", &(i + 1).to_string())
                    .replace("{count}", &count.to_string()),
            )
            .attach(ui, bin);
        }
    });
}

fn highest(ui: &mut Ui, data: Rc<(Library, Statistics)>, language: TitleLanguage) {
    const HEIGHT: f32 = 200.0;
    // Only the first frame uses this width; the list then follows its panel.
    let width = page_width(ui);
    let columns = DashboardLayout::new(width).charts;
    let panel_width = (width - CARD_GAP * (columns - 1) as f32) / columns as f32;
    let list = VirtualList::new((panel_width - 32.0).max(1.0), HEIGHT)
        .fill()
        .style(VirtualListStyle {
            gap: 2.0,
            ..VirtualListStyle::default()
        })
        .count(data.1.highest.len())
        .row(move |ui, rank, _| {
            let entry = &data.0.entries[data.1.highest[rank]];
            ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Px(24.0))
                    .align(Align::Center)
                    .gap(8.0),
                |ui| {
                    theme::text(&format!("{:02}", rank + 1))
                        .width(Size::Px(36.0))
                        .font_size(12.0)
                        .color(theme::muted())
                        .selectable(false)
                        .build(ui);
                    let title = entry_title(entry, language);
                    let text = theme::text(title)
                        .width(Size::Fill)
                        .wrap(Wrap::None)
                        .bold()
                        .selectable(false)
                        .build(ui);
                    theme::tooltip(title).attach(ui, text);
                    theme::text(&format!("{:.1}", entry.score))
                        .width(Size::Px(40.0))
                        .bold()
                        .color(theme::gold())
                        .selectable(false)
                        .build(ui);
                },
            );
        });
    let slot = ui.frame(Frame::new(
        Size::Fill,
        Size::Px(HEIGHT),
        crate::yoru_frontend::CLEAR,
    ));
    ui.child_of(slot, |ui| {
        list.build(ui);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::{
        cache::{AnimePage, MediaKind},
        library::Entry,
    };

    #[test]
    fn dashboard_uses_egui_column_thresholds() {
        assert_eq!(DashboardLayout::new(385.0).metrics, 1);
        assert_eq!(DashboardLayout::new(386.0).metrics, 2);
        assert_eq!(DashboardLayout::new(759.0).metrics, 3);
        assert_eq!(DashboardLayout::new(759.0).charts, 1);
        assert_eq!(DashboardLayout::new(760.0).charts, 2);
        assert_eq!(DashboardLayout::new(2000.0).metrics, 3);
    }

    #[test]
    fn stats_use_recorded_media_totals_and_rank_all_valid_scores() {
        let entry = |id, title: &str, english: &str, kind| {
            Entry::from_page(&AnimePage {
                id,
                title: title.into(),
                title_english: Some(english.into()),
                media_type: Some(kind),
                ..Default::default()
            })
        };
        let mut anime = entry(1, "Alpha", "Zulu", MediaKind::Anime);
        anime.progress = 4;
        anime.episodes = Some(2);
        anime.duration_minutes = 24;
        anime.status = ListStatus::Completed;
        anime.score = 8.2;
        anime.genres = vec!["Adventure".into(), " Adventure ".into()];
        let mut manga = entry(2, "Zulu", "Alpha", MediaKind::Manga);
        manga.progress = 30;
        manga.chapters = Some(25);
        manga.volume_progress = 5;
        manga.volumes = Some(4);
        manga.duration_minutes = 500;
        manga.score = 8.2;
        let mut unknown = entry(3, "Unknown", "Unknown", MediaKind::Anime);
        unknown.progress = 3;
        unknown.duration_minutes = 0;
        unknown.score = f32::NAN;
        let mut library = Library::default();
        library.entries = vec![anime, manga, unknown];
        let stats = Statistics::from_library(&library, TitleLanguage::English);
        assert_eq!((stats.episodes, stats.minutes, stats.unknown), (5, 48, 3));
        assert_eq!((stats.chapters, stats.volumes), (25, 4));
        assert_eq!((stats.completed_anime, stats.completed_manga), (1, 0));
        assert_eq!(stats.genres, [("Adventure".into(), 1)]);
        assert_eq!(stats.highest, [1, 0]);
        assert_eq!(stats.scores[8], 2);
    }
}
