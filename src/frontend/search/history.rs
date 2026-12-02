use crate::frontend::i18n::tr;

use eframe::egui;

use crate::frontend::{
    ACCENT, BORDER, MUTED, TEXT,
    data::{BrowseMedia, Request, SearchSpec, filter_label, genre_label, season_label},
    widgets::{self, contextual_panel},
};

pub(super) fn summary(spec: &SearchSpec) -> String {
    let mut parts = vec![spec.media.label().to_owned()];
    if !spec.query.is_empty() {
        parts.push(spec.query.clone());
    }
    if !spec.genre.is_empty() {
        parts.push(genre_label(&spec.genre).into());
    }
    if !spec.tag.is_empty() {
        parts.push(tr!(search_history_tag; spec.tag));
    }
    if let Some(format) = spec.format
        && let Some((_, label)) = spec
            .media
            .formats()
            .iter()
            .find(|(id, _)| *id == Some(format))
    {
        parts.push(filter_label(label).into());
    }
    if let Some(status) = spec.status {
        let label = spec
            .media
            .statuses()
            .iter()
            .find(|(value, _)| *value == Some(status))
            .map_or(tr!(unknown), |(_, label)| *label);
        parts.push(filter_label(label).into());
    }
    if spec.media == BrowseMedia::Anime
        && let Some(season) = spec.season
    {
        parts.push(season_label(season).into());
    }
    if let Some(year) = spec.year {
        parts.push(year.to_string());
    }
    if spec.minimum_score > 0 {
        parts.push(tr!(search_history_score; spec.minimum_score));
    }
    if spec.include_adult {
        parts.push(tr!(includes_18).into());
    }

    parts.join(" · ")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HistoryAction {
    Restore(usize),
    Clear,
}

pub(super) fn search_history(
    ui: &mut egui::Ui,
    recent: &[SearchSpec],
    applied: Option<&Request>,
    height: f32,
) -> Option<HistoryAction> {
    if recent.is_empty() {
        return None;
    }
    let mut selected = None;
    let frame = contextual_panel(ui).inner_margin(14);
    let inner_height = (height - frame.total_margin().sum().y).max(0.0);
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height(inner_height);
        let top = ui.cursor().top();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.label(
                egui::RichText::new(tr!(recent_searches))
                    .size(14.0)
                    .strong()
                    .color(TEXT()),
            );
            ui.label(
                egui::RichText::new(tr!(this_session))
                    .size(11.0)
                    .color(MUTED()),
            );
            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new(tr!(clear_history))
                            .size(12.0)
                            .color(MUTED()),
                    )
                    .frame(false)
                    .min_size(egui::vec2(0.0, 28.0))
                    .corner_radius(6),
                )
                .on_hover_text(tr!(forget_recent_searches_your_current_results_and))
                .clicked()
            {
                selected = Some(HistoryAction::Clear);
            }
        });
        ui.label(
            egui::RichText::new(tr!(pick_up_where_you_left_off))
                .small()
                .color(MUTED()),
        );
        ui.add_space(12.0);
        let body_height = (inner_height - (ui.cursor().top() - top)).max(1.0);
        let mut chips = |ui: &mut egui::Ui| {
            let available = ui.available_width();
            let columns = if height > 0.0 {
                1
            } else {
                ((available + 10.0) / 280.0).floor().clamp(1.0, 3.0) as usize
            };
            let width = ((available - 10.0 * (columns - 1) as f32) / columns as f32).max(1.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
                for (index, spec) in recent.iter().enumerate() {
                    let label = summary(spec);
                    let title = if spec.query.is_empty() {
                        if spec.media == BrowseMedia::Manga {
                            tr!(explore_manga)
                        } else {
                            tr!(explore_anime)
                        }
                    } else {
                        &spec.query
                    };
                    let mut filters = spec.clone();
                    filters.query.clear();
                    let detail = summary(&filters);
                    let active =
                        matches!(applied, Some(Request::Search(current)) if current == spec);
                    let selection = ui.ctx().animate_bool_with_time(
                        ui.scope_id().with(("recent-search-selection", index)),
                        active,
                        0.16,
                    );
                    let color = TEXT().lerp_to_gamma(ACCENT(), selection);
                    let response = ui.add_sized(
                        egui::vec2(width, 62.0),
                        egui::Button::new("")
                            .fill(
                                ui.visuals()
                                    .widgets
                                    .inactive
                                    .bg_fill
                                    .lerp_to_gamma(ACCENT(), selection * 0.08),
                            )
                            .stroke(egui::Stroke::new(
                                1.0,
                                BORDER().lerp_to_gamma(ACCENT(), selection * 0.6),
                            ))
                            .corner_radius(8),
                    );
                    let painter = ui.painter().with_clip_rect(response.rect.shrink(10.0));
                    for (text, y, size, color) in [
                        (title, 12.0, 13.0, color),
                        (detail.as_str(), 33.0, 11.0, MUTED()),
                    ] {
                        let mut job = egui::text::LayoutJob::simple_singleline(
                            text.to_owned(),
                            egui::FontId::proportional(size),
                            color,
                        );
                        job.wrap.max_width = (width - 28.0).max(1.0);
                        job.wrap.max_rows = 1;
                        job.wrap.break_anywhere = true;
                        let galley = painter.layout_job(job);
                        painter.galley(response.rect.min + egui::vec2(14.0, y), galley, color);
                    }
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &label)
                    });
                    widgets::card_hover(ui, &response, 8);
                    if response
                        .on_hover_text(tr!(search_history_restore; label = label))
                        .clicked()
                    {
                        selected = Some(HistoryAction::Restore(index));
                    }
                }
            });
        };
        if height > 0.0 {
            egui::ScrollArea::vertical()
                .id_salt("recent-search-chips")
                .scroll_source(egui::scroll_area::ScrollSource::ALL)
                .auto_shrink([false, false])
                .min_scrolled_height(0.0)
                .max_height(body_height)
                .show(ui, chips);
        } else {
            chips(ui);
        }
    });
    selected
}
