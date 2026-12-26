use crate::yoru_frontend::{
    Route,
    i18n::{self, fill, tr},
    theme,
};
use std::{rc::Rc, time::Duration};

use yoru::{
    Ui,
    utils::{Cursor, Vec2},
    widgets::Text,
};
use zanui::backend::cache::{AnimePage, MediaKind, NextAiring, Status, storage::now};

use super::super::{Context, detail::links::on_text_click, media_id, title};
use super::{Inline, accent, inline_text, styled_text_block, text_width};

fn alternate_titles<'a>(page: &'a AnimePage, primary: &str) -> Vec<&'a str> {
    let mut titles = Vec::new();
    for candidate in [
        page.title_romaji.as_deref(),
        page.title_native.as_deref(),
        page.title_english.as_deref(),
    ]
    .into_iter()
    .flatten()
    .chain(page.synonyms.iter().map(String::as_str))
    .map(str::trim)
    {
        if !candidate.is_empty() && candidate != primary.trim() && !titles.contains(&candidate) {
            titles.push(candidate);
        }
    }
    titles
}

fn fields(page: &AnimePage) -> Vec<String> {
    let manga = page.media_type == Some(MediaKind::Manga);
    let mut fields = Vec::new();
    for (label, value) in [
        (tr("source"), page.source.as_deref()),
        (
            if manga {
                tr("first_published")
            } else {
                tr("first_aired")
            },
            page.start_date.as_deref(),
        ),
        (
            if manga {
                tr("last_published")
            } else {
                tr("last_aired")
            },
            page.end_date.as_deref(),
        ),
    ] {
        if let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) {
            fields.push(format!("{label}: {value}"));
        }
    }
    if let Some(count) = page.popularity {
        fields.push(tr("anilist_tracking_count").replace("{count}", &count.to_string()));
    }
    if let Some(count) = page.favourites {
        fields.push(tr("anilist_favorites_field").replace("{count}", &count.to_string()));
    }
    fields
}

pub(super) fn inline_with_title(page: &AnimePage, title: &str) -> bool {
    alternate_titles(page, title)
        .first()
        .is_none_or(|title| title.split_whitespace().count() > 12)
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, page: &AnimePage) -> Option<Inline> {
    let name = title(page, cx.settings.borrow().title_language);
    let alternatives = alternate_titles(page, name);
    let subtitle = alternatives
        .first()
        .copied()
        .filter(|s| s.split_whitespace().count() <= 12);
    let titles =
        (!alternatives.is_empty()).then(|| alternatives.into_iter().map(str::to_owned).collect());
    let fields = fields(page);
    let mut studios: Vec<_> = if page.media_type == Some(MediaKind::Manga) {
        Vec::new()
    } else {
        page.studios.clone()
    };
    let links = if page.media_type == Some(MediaKind::Manga) {
        Vec::new()
    } else {
        page.studio_links.clone()
    };
    for studio in &links {
        if !studios.contains(&studio.name) && !studio.name.trim().is_empty() {
            studios.push(studio.name.clone());
        }
    }
    let mut inline_subtitle = subtitle;
    if let Some(value) = subtitle.filter(|value| text_width(ui, value, 14.0) > 240.0) {
        styled_text_block(ui, value, 14.0, |text| text.color(super::muted()));
        inline_subtitle = None;
    }
    if inline_subtitle.is_none() && titles.is_none() && fields.is_empty() && studios.is_empty() {
        return None;
    }
    Some(Inline::new(ui, 20.0, 6.0, 3.0, |ui, items| {
        if let Some(subtitle) = inline_subtitle {
            items.push(inline_text(ui, subtitle, 14.0, |text| {
                text.selectable(true)
            }));
        }
        if let Some(titles) = titles {
            let titles: Vec<String> = titles;
            items.push(disclosure(
                ui,
                cx,
                tr("more_titles"),
                360.0,
                titles.len(),
                move |ui, _| {
                    for title in &titles {
                        popup_text(ui, title);
                    }
                },
            ));
        }
        if !fields.is_empty() || !studios.is_empty() {
            items.push(disclosure(
                ui,
                cx,
                tr("more_information"),
                300.0,
                fields.len() + studios.len(),
                move |ui, cx| {
                    for name in &studios {
                        let caption = format!("{} · {name}", tr("studio"));
                        if let Some(studio) = links.iter().find(|studio| {
                            studio.name == *name && media_id(studio.id as usize).is_some()
                        }) {
                            let id = studio.id;
                            let cx = cx.clone();
                            theme::text(&caption)
                                .font_size(12.0)
                                .color(accent())
                                .selectable(false)
                                .change_cursor(Cursor::Click)
                                .on_click(move |ui| cx.navigate(ui, Route::Studio(id)))
                                .build(ui);
                        } else {
                            popup_text(ui, &caption);
                        }
                    }
                    for value in &fields {
                        popup_text(ui, value);
                    }
                },
            ));
        }
    }))
}

fn popup_text(ui: &mut Ui, value: &str) {
    styled_text_block(ui, value, 12.0, |text| text.color(super::muted()));
}

fn disclosure(
    ui: &mut Ui,
    cx: &Context,
    label: &str,
    width: f32,
    rows: usize,
    content: impl Fn(&mut Ui, &Context) + 'static,
) -> super::InlineItem {
    let cx = cx.clone();
    let item = inline_text(ui, label, 12.0, |text| text.change_cursor(Cursor::Click));
    on_text_click(ui, item.node, move |ui, node| {
        let Some(anchor) = ui.text_mut(node).map(|text| text.geometry.area()) else {
            return;
        };
        let height = (16.0 + rows as f32 * 23.0).min(400.0);
        cx.modals
            .menu(ui, anchor, Vec2::new(width, height))
            .body
            .add(ui, |ui| content(ui, &cx));
    });
    item
}

fn countdown(seconds: i64) -> String {
    match seconds / 60 {
        _ if seconds <= 0 => tr("scheduled_time_passed").into(),
        0 => tr("in_less_than_a_minute").into(),
        minutes @ 1..60 => tr("in_minutes_m").replace("{minutes}", &minutes.to_string()),
        minutes @ 60..1440 => fill(
            tr("airing_countdown_hours"),
            &[&(minutes / 60).to_string(), &(minutes % 60).to_string()],
        ),
        minutes => fill(
            tr("in_d_h"),
            &[
                &(minutes / 1440).to_string(),
                &(minutes / 60 % 24).to_string(),
            ],
        ),
    }
}

pub(super) fn airing(ui: &mut Ui, page: &AnimePage) -> Option<Rc<Inline>> {
    if page.media_type == Some(MediaKind::Manga)
        || matches!(page.status, Some(Status::Ended | Status::Cancelled))
    {
        return None;
    }
    let next = page.next_airing.clone()?;
    let time = chrono::DateTime::from_timestamp(next.airing_at, 0)?.with_timezone(&chrono::Local);
    let caption = airing_caption(&next, remaining(&next));
    let row = Rc::new(Inline::new(ui, 24.0, 14.0, 4.0, |ui, items| {
        items.push(inline_text(ui, &caption, 13.0, |text| text.color(accent())));
        items.push(inline_text(
            ui,
            &format!("· {}", airing_time(&time)),
            12.0,
            |text| text,
        ));
    }));
    refresh_countdown(ui, row.clone(), next);
    Some(row)
}

fn airing_time(time: &chrono::DateTime<chrono::Local>) -> String {
    use chrono::{Datelike, Timelike};
    tr("airing_time_format")
        .replace("{weekday}", i18n::weekday_short(time.weekday()))
        .replace("{month}", i18n::month_short(time.month0()))
        .replace("{day}", &time.day().to_string())
        .replace(
            "{time}",
            &format!("{:02}:{:02}", time.hour(), time.minute()),
        )
}

fn remaining(next: &NextAiring) -> i64 {
    next.airing_at
        .saturating_sub(i64::try_from(now()).unwrap_or(i64::MAX))
}

fn airing_caption(next: &NextAiring, seconds: i64) -> String {
    let episode = next.episode;
    let delay = countdown(seconds);
    if seconds > 0 {
        fill(
            tr("detail_episode_countdown"),
            &[&episode.to_string(), &delay],
        )
    } else {
        tr("week_episode_time")
            .replace("{episode}", &episode.to_string())
            .replace("{time}", &delay)
    }
}

fn refresh_countdown(ui: &mut Ui, row: Rc<Inline>, next: NextAiring) {
    let seconds = remaining(&next);
    if seconds <= 0 {
        return;
    }
    let node = row.items[0].node;
    ui.after(
        node,
        Duration::from_secs((seconds % 60 + 1) as u64),
        move |ui, node| {
            let caption = airing_caption(&next, remaining(&next));
            Text::set_text(ui, node, &caption);
            row.items[0].width.set(text_width(ui, &caption, 13.0));
            row.layout(ui, row.layout_width.get());
            refresh_countdown(ui, row, next);
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alternate_titles_include_synonyms_without_empty_or_duplicate_titles() {
        let page = AnimePage {
            title: "Main".into(),
            title_english: Some(" Main ".into()),
            title_romaji: Some("Romaji".into()),
            title_native: Some("  ".into()),
            synonyms: vec!["Romaji ".into(), "AKA".into()],
            ..Default::default()
        };
        assert_eq!(alternate_titles(&page, "Main"), ["Romaji", "AKA"]);
    }

    #[test]
    fn airing_countdown_distinguishes_past_and_upcoming_schedules() {
        assert_eq!(countdown(0), "scheduled time passed");
        assert_eq!(countdown(59), "in less than a minute");
        assert_eq!(countdown(60 * 75), "in 1h 15m");
        assert_eq!(countdown(3600 * 26), "in 1d 2h");
    }

    #[test]
    fn manga_info_shows_publication_and_anilist_counts_but_not_studios() {
        let page = AnimePage {
            media_type: Some(MediaKind::Manga),
            end_date: Some("2020".into()),
            studios: vec!["Not a manga field".into()],
            popularity: Some(42),
            favourites: Some(3),
            ..Default::default()
        };
        assert_eq!(
            fields(&page),
            [
                "Last published: 2020",
                "Tracking on AniList: 42",
                "AniList favorites: 3"
            ]
        );
    }
}
