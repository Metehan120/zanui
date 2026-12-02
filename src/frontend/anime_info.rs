//! Media-aware detail/preview metadata and anime airing schedules.

use crate::frontend::i18n::tr;
use chrono::{DateTime, Local};
use eframe::egui::{self, RichText};
use std::time::Duration;
use zanui::backend::cache::{AnimePage, MediaKind, Status, StudioLink, storage::now};

use super::{ACCENT, MUTED};

pub(super) fn has_supplementary(page: &AnimePage) -> bool {
    (page.media_type != Some(MediaKind::Manga) && !page.studios.is_empty())
        || page.source.is_some()
        || page.start_date.is_some()
        || page.end_date.is_some()
        || page.popularity.is_some()
        || page.favourites.is_some()
}

pub(super) fn countdown(airing_at: i64, now: u64) -> String {
    let seconds = airing_at.saturating_sub(i64::try_from(now).unwrap_or(i64::MAX));
    if seconds <= 0 {
        return tr!(scheduled_time_passed).into();
    }
    let minutes = seconds / 60;
    if minutes == 0 {
        tr!(in_less_than_a_minute).into()
    } else if minutes < 60 {
        tr!(in_minutes_m; minutes = minutes)
    } else if minutes < 24 * 60 {
        tr!(airing_countdown_hours; minutes / 60, minutes % 60)
    } else {
        tr!(in_d_h; minutes / (24 * 60), minutes / 60 % 24)
    }
}

pub(super) fn airing(ui: &mut egui::Ui, page: &AnimePage, compact: bool) {
    if page.media_type == Some(MediaKind::Manga)
        || matches!(page.status, Some(Status::Ended | Status::Cancelled))
    {
        return;
    }
    let Some(next) = &page.next_airing else {
        return;
    };
    let Some(date) = DateTime::from_timestamp(next.airing_at, 0) else {
        return;
    };
    let now = now();
    let future = next.airing_at > i64::try_from(now).unwrap_or(i64::MAX);
    ui.add_space(if compact { 2.0 } else { 8.0 });
    let prefix = if future {
        tr!(next)
    } else {
        tr!(last_schedule)
    };
    let remaining = countdown(next.airing_at, now);
    let local = date.with_timezone(&Local);
    let schedule_hint = tr!(anilist_s_broadcast_schedule_not_a_guarantee);
    if compact {
        let label = if future {
            tr!(detail_episode_countdown; next.episode, remaining)
        } else {
            tr!(prefix_episode; next.episode, remaining, prefix = prefix)
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(label).size(13.0).color(ACCENT()))
                .on_hover_text(schedule_hint);
            let time = local.format(tr!(detail_airing_date_format));
            ui.label(RichText::new(format!("· {time}")).size(12.0).color(MUTED()))
                .on_hover_text(format!(
                    "{time} (UTC{})\n{schedule_hint}",
                    local.format("%:z")
                ));
        });
    } else {
        ui.label(
            RichText::new(tr!(prefix_episode; next.episode, remaining, prefix = prefix))
                .size(13.0)
                .color(ACCENT()),
        )
        .on_hover_text(schedule_hint);
        ui.label(
            RichText::new(
                local
                    .format("%a, %b %-d · %H:%M %Z (local time)")
                    .to_string(),
            )
            .size(12.0)
            .color(MUTED()),
        );
    }
    if future {
        let remaining = (next.airing_at as u64).saturating_sub(now);
        ui.ctx()
            .request_repaint_after(Duration::from_secs(remaining.clamp(1, 60)));
    }
}

pub(super) fn supplementary(ui: &mut egui::Ui, page: &AnimePage) -> Option<StudioLink> {
    if !has_supplementary(page) {
        return None;
    }
    let mut selected_studio = None;
    ui.push_id(("anime-more-information", page.id), |ui| {
        let response = ui.add(super::widgets::ripple_button(
            egui::Button::new(
                RichText::new(tr!(more_information))
                    .size(12.0)
                    .color(MUTED()),
            )
            .frame(false),
        ));
        if !ui.is_enabled() {
            return;
        }
        egui::Popup::menu(&response).show(|ui| {
            selected_studio = supplementary_fields(ui, page);
            if let Some(count) = page.popularity {
                ui.label(
                    RichText::new(tr!(count_tracking; count = count))
                        .size(12.0)
                        .color(MUTED()),
                )
                .on_hover_text(tr!(anilist_users_who_have_this_title_on));
            }
            if let Some(count) = page.favourites {
                ui.label(
                    RichText::new(tr!(count_favorites; count = count))
                        .size(12.0)
                        .color(MUTED()),
                );
            }
            if selected_studio.is_some() {
                ui.close();
            }
        });
    });
    selected_studio
}

/// Shared fields for the detail and preview metadata popups.
pub(super) fn supplementary_fields(ui: &mut egui::Ui, page: &AnimePage) -> Option<StudioLink> {
    let mut selected_studio = None;
    let manga = page.media_type == Some(MediaKind::Manga);
    for name in page.studios.iter().filter(|_| !manga) {
        if let Some(studio) = page.studio_links.iter().find(|studio| studio.name == *name) {
            if ui
                .link(RichText::new(tr!(studio_name; name = name)).size(12.0))
                .on_hover_text(tr!(open_this_studio))
                .clicked()
            {
                selected_studio = Some(studio.clone());
            }
        } else {
            field(ui, tr!(studio), name);
        }
    }
    for (label, value) in [
        (tr!(source), &page.source),
        (
            if manga {
                tr!(first_published)
            } else {
                tr!(first_aired)
            },
            &page.start_date,
        ),
        (
            if manga {
                tr!(last_published)
            } else {
                tr!(last_aired)
            },
            &page.end_date,
        ),
    ] {
        if let Some(value) = value {
            field(ui, label, value);
        }
    }
    selected_studio
}

fn field(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.label(
        RichText::new(format!("{label} · {value}"))
            .size(12.0)
            .color(MUTED()),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::cache::NextAiring;

    #[test]
    fn opening_more_information_does_not_move_content_below() {
        let ctx = egui::Context::default();
        let page = AnimePage {
            popularity: Some(45249),
            favourites: Some(1131),
            ..Default::default()
        };
        let render = |events| {
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            supplementary(ui, &page);
                            ui.add_space(40.0);
                            ui.label("Relations below");
                        });
                    });
                },
            )
        };
        let position = |output: &egui::FullOutput, label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => Some(text.pos),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing {label}"))
        };
        let before = render(vec![]);
        let below = position(&before, "Relations below");
        let pointer = position(&before, "> More info") + egui::vec2(20.0, 5.0);
        for pressed in [true, false] {
            render(vec![
                egui::Event::PointerMoved(pointer),
                egui::Event::PointerButton {
                    pos: pointer,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        let after = render(vec![]);
        assert_eq!(position(&after, "Relations below"), below);
        position(&after, "45249 tracking");
        position(&after, "1131 favorites");
    }

    #[test]
    fn countdown_uses_current_time_and_handles_expired_schedules() {
        for (seconds, expected) in [
            (-1, "scheduled time passed"),
            (0, "scheduled time passed"),
            (30, "in less than a minute"),
            (120, "in 2m"),
            (3660, "in 1h 1m"),
            (180000, "in 2d 2h"),
        ] {
            assert_eq!(countdown(1000 + seconds, 1000), expected);
        }
    }

    #[test]
    fn schedule_is_visible_for_airing_titles_but_not_finished_titles() {
        for status in [Status::Airing, Status::Ended, Status::Cancelled] {
            let ctx = egui::Context::default();
            let page = AnimePage {
                status: Some(status),
                next_airing: Some(NextAiring {
                    episode: 7,
                    airing_at: now() as i64 + 7200,
                }),
                ..Default::default()
            };
            let output = crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |ui| airing(ui, &page, true));
                });
            });
            let visible = output.shapes.iter().any(|shape| {
                matches!(&shape.shape,
                    egui::Shape::Text(text) if text.galley.job.text.starts_with("Episode 7 in ")
                )
            });
            assert_eq!(visible, status == Status::Airing);
        }
    }
}
