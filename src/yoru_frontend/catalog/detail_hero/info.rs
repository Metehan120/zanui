use std::{rc::Rc, time::Duration};

use yoru::{
    Ui,
    input::MouseButton,
    utils::{Cursor, Vec2},
    widgets::Text,
};
use zanui::backend::cache::{AnimePage, MediaKind, NextAiring, Status, storage::now};

use super::super::{Context, detail::links::released_inside, title, wrapped};
use super::{Inline, accent, inline_text, styled_text_block, text_width};

fn alternate_titles<'a>(page: &'a AnimePage, primary: &str) -> Vec<&'a str> {
    let mut titles = Vec::new();
    for candidate in [
        Some(page.title.as_str()),
        page.title_english.as_deref(),
        page.title_romaji.as_deref(),
        page.title_native.as_deref(),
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
        ("Source", page.source.as_deref()),
        (
            if manga {
                "First published"
            } else {
                "First aired"
            },
            page.start_date.as_deref(),
        ),
        (
            if manga {
                "Last published"
            } else {
                "Last aired"
            },
            page.end_date.as_deref(),
        ),
    ] {
        if let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) {
            fields.push(format!("{label}: {value}"));
        }
    }
    if !manga && !page.studios.is_empty() {
        fields.push(format!("Studios: {}", page.studios.join(", ")));
    }
    if let Some(count) = page.popularity {
        fields.push(format!("Tracking on AniList: {count}"));
    }
    if let Some(count) = page.favourites {
        fields.push(format!("AniList favorites: {count}"));
    }
    fields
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
    let mut inline_subtitle = subtitle;
    if let Some(value) = subtitle.filter(|value| text_width(ui, value, 14.0) > 240.0) {
        styled_text_block(ui, value, 14.0, |text| {
            text.color(super::muted()).selectable(false)
        });
        inline_subtitle = None;
    }
    if inline_subtitle.is_none() && titles.is_none() && fields.is_empty() {
        return None;
    }
    Some(Inline::new(ui, 20.0, 6.0, 3.0, |ui, items| {
        if let Some(subtitle) = inline_subtitle {
            items.push(inline_text(ui, subtitle, 14.0, |text| text));
        }
        if let Some(titles) = titles {
            items.push(disclosure(ui, cx, "More titles", "› More titles", titles));
        }
        if !fields.is_empty() {
            items.push(disclosure(
                ui,
                cx,
                "More information",
                "› More info",
                fields,
            ));
        }
    }))
}

fn disclosure(
    ui: &mut Ui,
    cx: &Context,
    title: &'static str,
    label: &str,
    values: Vec<String>,
) -> super::InlineItem {
    let cx = cx.clone();
    inline_text(ui, label, 12.0, |text| {
        text.change_cursor(Cursor::Click)
            .on_mouse(move |ui, node, event| {
                if !released_inside(event, MouseButton::Left) {
                    return;
                }
                let Some(anchor) = ui.text_mut(node).map(|text| text.geometry.area()) else {
                    return;
                };
                let height = (112.0 + values.len() as f32 * 40.0).min(400.0);
                let dialog = cx
                    .modals
                    .popover(ui, anchor, title, Vec2::new(400.0, height));
                dialog.body.add(ui, |ui| {
                    for value in &values {
                        wrapped(ui, value);
                    }
                });
            })
    })
}

fn countdown(seconds: i64) -> String {
    match seconds / 60 {
        _ if seconds <= 0 => "scheduled time passed".into(),
        0 => "in less than a minute".into(),
        minutes @ 1..60 => format!("in {minutes}m"),
        minutes @ 60..1440 => format!("in {}h {}m", minutes / 60, minutes % 60),
        minutes => format!("in {}d {}h", minutes / 1440, minutes / 60 % 24),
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
            &format!("· {}", time.format("%a, %b %-d at %H:%M")),
            12.0,
            |text| text,
        ));
    }));
    refresh_countdown(ui, row.clone(), next);
    Some(row)
}

fn remaining(next: &NextAiring) -> i64 {
    next.airing_at
        .saturating_sub(i64::try_from(now()).unwrap_or(i64::MAX))
}

fn airing_caption(next: &NextAiring, seconds: i64) -> String {
    let episode = next.episode;
    let delay = countdown(seconds);
    if seconds > 0 {
        format!("Episode {episode} {delay}")
    } else {
        format!("Episode {episode} · {delay}")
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
