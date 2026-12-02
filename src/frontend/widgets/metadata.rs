use eframe::egui::{self, RichText};
use zanui::backend::cache::{AnimePage, MediaKind, Season};

use super::badge;
use crate::frontend::{GOLD, MUTED, data::media_format_label, i18n::tr};

pub(in crate::frontend) fn metadata(ui: &mut egui::Ui, page: &AnimePage) {
    ui.horizontal_wrapped(|ui| metadata_fields(ui, page, false));
}

pub(in crate::frontend) fn metadata_fields(ui: &mut egui::Ui, page: &AnimePage, details: bool) {
    if let Some(score) = page.average_score {
        badge(ui, &format!("{:.1} / 10", score as f32 / 10.0), GOLD());
    }
    ui.label(RichText::new(media_format_label(page.format, page.media_type)).color(MUTED()));
    if page.media_type == Some(MediaKind::Manga) {
        if let Some(total) = page.chapters.filter(|total| *total > 0) {
            ui.label(RichText::new(tr!(metadata_chapters; total = total)).color(MUTED()));
        }
        if let Some(total) = page.volumes.filter(|total| *total > 0) {
            ui.label(RichText::new(tr!(metadata_volumes; total = total)).color(MUTED()));
        }
        return;
    }
    let season = page.season.filter(|_| details).map(|season| match season {
        Season::Winter => tr!(winter),
        Season::Spring => tr!(spring),
        Season::Summer => tr!(summer),
        Season::Fall => tr!(fall),
    });
    match (season, page.season_year) {
        (Some(season), Some(year)) => {
            ui.label(
                RichText::new(tr!(metadata_season_year; season = season, year = year))
                    .color(MUTED()),
            );
        }
        (Some(season), None) => {
            ui.label(RichText::new(format!("·  {season}")).color(MUTED()));
        }
        (None, Some(year)) => {
            ui.label(RichText::new(format!("·  {year}")).color(MUTED()));
        }
        (None, None) => {}
    }
    if let Some(episodes) = page.episodes {
        ui.label(RichText::new(tr!(metadata_episodes; episodes = episodes)).color(MUTED()));
    }
    if details && let Some(minutes) = page.duration_minutes.filter(|minutes| *minutes > 0) {
        ui.label(
            RichText::new(tr!(metadata_minutes_per_episode; minutes = minutes)).color(MUTED()),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::cache::{Format, Season};

    fn labels(page: &AnimePage, details: bool) -> Vec<String> {
        let ctx = egui::Context::default();
        let output = crate::frontend::tests::run_ui(&ctx, Default::default(), |ui| {
            ui.horizontal_wrapped(|ui| metadata_fields(ui, page, details));
        });
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn manga_card_metadata_uses_formats_and_totals_without_broadcast_fields() {
        for details in [false, true] {
            for (format, expected) in [
                (None, "Manga"),
                (Some(Format::Manga), "Manga"),
                (Some(Format::Novel), "Novel"),
                (Some(Format::OneShot), "One-shot"),
            ] {
                let page = AnimePage {
                    media_type: Some(MediaKind::Manga),
                    format,
                    chapters: Some(80),
                    volumes: Some(8),
                    average_score: Some(85),
                    episodes: Some(12),
                    duration_minutes: Some(24),
                    season: Some(Season::Fall),
                    season_year: Some(2026),
                    ..Default::default()
                };
                let labels = labels(&page, details);
                for expected in [expected, "8.5 / 10", "·  80 chapters", "·  8 volumes"] {
                    assert!(
                        labels.iter().any(|label| label == expected),
                        "Missing {expected}: {labels:?}"
                    );
                }
                for forbidden in ["Anime", "Fall", "2026", "episodes", "min/ep"] {
                    assert!(
                        !labels.iter().any(|label| label.contains(forbidden)),
                        "Unexpected {forbidden}: {labels:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn manga_card_metadata_omits_unknown_and_nonpositive_totals_independently() {
        for details in [false, true] {
            for (chapters, volumes, expected) in [
                (None, None, None),
                (Some(0), Some(-1), None),
                (Some(80), None, Some("·  80 chapters")),
                (None, Some(8), Some("·  8 volumes")),
            ] {
                let page = AnimePage {
                    media_type: Some(MediaKind::Manga),
                    chapters,
                    volumes,
                    ..Default::default()
                };
                let mut expected_labels = vec!["Manga"];
                if let Some(total) = expected {
                    expected_labels.push(total);
                }
                assert_eq!(labels(&page, details), expected_labels);
            }
        }
    }

    #[test]
    fn anime_card_metadata_preserves_year_episodes_and_detail_only_fields() {
        for kind in [None, Some(MediaKind::Anime)] {
            let page = AnimePage {
                media_type: kind,
                format: Some(Format::Tv),
                episodes: Some(12),
                duration_minutes: Some(24),
                season: Some(Season::Fall),
                season_year: Some(2026),
                chapters: Some(80),
                volumes: Some(8),
                ..Default::default()
            };
            assert_eq!(
                labels(&page, false),
                ["TV series", "·  2026", "·  12 episodes"]
            );
            assert_eq!(
                labels(&page, true),
                [
                    "TV series",
                    "·  Fall 2026",
                    "·  12 episodes",
                    "·  24 min/ep"
                ]
            );
        }
    }
}

pub(in crate::frontend) fn fact(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.vertical(|ui| {
        ui.label(RichText::new(label).size(10.0).color(MUTED()));
        ui.add_space(3.0);
        ui.label(RichText::new(value).size(14.0).strong());
    });
}
