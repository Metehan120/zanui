use super::{
    Context, LIBRARY_IO, action, heading, label,
    library::{Shelf, caption, indicator, panel, status_color},
    row, screen, storage_task,
};
use crate::yoru_frontend::theme;
use std::collections::{BTreeMap, BTreeSet};
use yoru::{
    Ui,
    layout::{GridLayout, Justify, StackLayout},
    raw_elements::frame::Frame,
    utils::Size,
    widgets::ScrollAreaHandle,
};
use zanui::backend::library::{Library, ListStatus};

pub(super) fn mount(ui: &mut Ui, cx: &Context, area: ScrollAreaHandle) {
    screen(ui, area, "Statistics", |ui| {
        label(ui, "Reading your local libraries…")
    });
    let callback = cx.clone();
    storage_task(
        &LIBRARY_IO,
        ui,
        cx,
        area.root,
        || Ok((Shelf::Catalog.load(), Shelf::Manual.load())),
        move |ui, result| {
            screen(ui, area, "Statistics", |ui| {
                heading(ui, "Your library in numbers");
                caption(
                    ui,
                    "A snapshot of recorded local progress, not inferred watch or read history.",
                );
                action(ui, "Reload", 90.0, move |ui| mount(ui, &callback, area));
                match result {
                    Ok((catalog, manual)) => {
                        for (shelf, library) in [(Shelf::Catalog, catalog), (Shelf::Manual, manual)]
                        {
                            heading(ui, shelf.title());
                            match library {
                                Ok(library) => summary(ui, &library, shelf),
                                Err(error) => panel(ui, |ui| label(ui, &error)),
                            }
                        }
                    }
                    Err(error) => panel(ui, |ui| label(ui, &error)),
                }
            });
        },
    );
}

fn summary(ui: &mut Ui, library: &Library, shelf: Shelf) {
    let total = library.entries.len();
    if total == 0 {
        panel(ui, |ui| {
            heading(ui, "No titles recorded yet");
            caption(
                ui,
                "Add a title and record progress to see your statistics here.",
            );
        });
        return;
    }
    let (mut anime, mut manga, mut favorites, mut pending) = (0, 0, 0, 0);
    let (mut episodes, mut chapters, mut volumes, mut minutes) = (0u64, 0u64, 0u64, 0u64);
    let mut score = 0.0;
    let mut statuses = [[0usize; 2]; ListStatus::ALL.len()];
    let mut genres = BTreeMap::new();
    let mut scores = [0usize; 10];
    let mut completed = 0;
    let mut unknown = 0;
    for entry in &library.entries {
        let progress = u64::from(entry.progress);
        if entry.is_manga() {
            manga += 1;
            chapters += progress;
            volumes += u64::from(entry.volume_progress);
        } else {
            anime += 1;
            episodes += progress;
            minutes = minutes.saturating_add(progress * u64::from(entry.duration_minutes));
            if entry.duration_minutes == 0 {
                unknown += progress;
            }
        }
        if let Some(i) = ListStatus::ALL
            .iter()
            .position(|status| *status == entry.status)
        {
            statuses[i][usize::from(entry.is_manga())] += 1;
        }
        favorites += usize::from(entry.favorite);
        pending += usize::from(entry.pending_sync());
        completed += usize::from(entry.status == ListStatus::Completed);
        if entry.score > 0.0 && entry.score <= 10.0 {
            score += f64::from(entry.score);
            scores[entry.score.ceil() as usize - 1] += 1;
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
    let rated: usize = scores.iter().sum();
    let mean = if rated == 0 {
        "—".into()
    } else {
        format!("{:.1} / 10", score / rated as f64)
    };
    ui.grid(
        GridLayout::new(Size::Fill, Size::Auto)
            .min_cell(166.0)
            .gap(10.0),
        |ui| {
            for (name, value) in [
                ("Anime titles", anime.to_string()),
                ("Manga titles", manga.to_string()),
                ("Episodes watched", episodes.to_string()),
                ("Hours watched", format!("{:.1}", minutes as f64 / 60.0)),
                ("Chapters read", chapters.to_string()),
                ("Volumes read", volumes.to_string()),
                ("Completed", completed.to_string()),
                ("Mean score", mean),
                ("Favorites", favorites.to_string()),
            ] {
                metric(ui, name, &value);
            }
            if shelf == Shelf::Catalog {
                metric(ui, "Pending AniList edits", &pending.to_string());
            }
        },
    );
    caption(
        ui,
        &format!("Watch time excludes {unknown} episodes with unknown duration."),
    );

    let mut genres: Vec<_> = genres.into_iter().collect();
    genres.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));

    ui.grid(
        GridLayout::new(Size::Fill, Size::Auto)
            .min_cell(310.0)
            .gap(10.0),
        |ui| {
            panel(ui, |ui| {
                heading(ui, "Where you are now");
                caption(ui, "Titles by list status");
                for (status, [anime, manga]) in ListStatus::ALL.into_iter().zip(statuses) {
                    let name = match status {
                        ListStatus::Watching => "Watching / reading",
                        ListStatus::Repeating => "Rewatching / rereading",
                        _ => status.label(),
                    };
                    caption(ui, &format!("{name} · {anime} anime · {manga} manga"));
                    indicator(
                        ui,
                        (anime + manga) as f32 / total as f32,
                        status_color(status),
                    );
                }
            });
            panel(ui, |ui| {
                heading(ui, "Your favorite worlds");
                caption(ui, "Most represented genres · a title can have several");
                if genres.is_empty() {
                    label(ui, "No genre metadata yet.");
                }
                for (genre, count) in genres.into_iter().take(6) {
                    caption(ui, &format!("{genre} · {count}"));
                    indicator(ui, count as f32 / total as f32, theme::accent());
                }
            });
            panel(ui, |ui| {
                heading(ui, "How you rate");
                caption(ui, &format!("{rated} rated · {} unrated", total - rated));
                if let Some(max) = scores.into_iter().max().filter(|&max| max > 0) {
                    histogram(ui, scores, max);
                } else {
                    label(ui, "Give a title a score to start your distribution.");
                }
            });
        },
    );
}

fn metric(ui: &mut Ui, name: &str, value: &str) {
    panel(ui, |ui| {
        caption(ui, name);
        let color = if name == "Mean score" {
            theme::gold()
        } else {
            theme::foreground()
        };
        theme::text(value)
            .font_size(26.0)
            .bold()
            .color(color)
            .build(ui);
    });
}

fn histogram(ui: &mut Ui, scores: [usize; 10], max: usize) {
    caption(
        ui,
        "Score distribution · rounded up to the next whole score",
    );
    row(ui, |ui| {
        for (i, count) in scores.into_iter().enumerate() {
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto).gap(3.0),
                |ui| {
                    ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Px(82.0)).justify(Justify::End),
                        |ui| {
                            if count > 0 {
                                theme::text(&count.to_string())
                                    .font_size(10.0)
                                    .centered(true)
                                    .build(ui);
                                let height = (62.0 * count as f32 / max as f32).max(2.0);
                                ui.frame(
                                    Frame::new(Size::Fill, Size::Px(height), theme::gold())
                                        .radius(3),
                                );
                            }
                        },
                    );
                    theme::text(&(i + 1).to_string())
                        .font_size(11.0)
                        .color(theme::muted())
                        .centered(true)
                        .build(ui);
                },
            );
        }
    });
}
