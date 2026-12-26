//! Collection cards, list rows and shared item controls.

use crate::frontend::i18n::tr;
use crate::frontend::preview::NavigationResponse;
use eframe::egui::{self, RichText, vec2};
use zanui::backend::library::{Entry, ListStatus, SyncFields};

use super::super::{
    ACCENT, BORDER, GOLD, MUTED, TEXT,
    data::entry_artwork,
    images::Images,
    widgets::{
        Icon, animate_bool, card_target, clamped_link, contextual_panel, icon_button, secondary,
    },
};
use super::{
    ItemAction,
    metadata::{recorded_progress, recorded_volumes, title, valid_score},
    visibility::cached_item,
};

pub(super) const CARD_GAP: f32 = 16.0;

pub(super) fn grid_layout(width: f32, minimum: f32, maximum: usize) -> (usize, f32) {
    let width = width.max(1.0);
    let columns = ((width + CARD_GAP) / (minimum + CARD_GAP))
        .floor()
        .clamp(1.0, maximum as f32) as usize;
    (
        columns,
        ((width - CARD_GAP * (columns - 1) as f32) / columns as f32)
            .floor()
            .max(1.0),
    )
}

pub(super) fn empty_state(ui: &mut egui::Ui, heading: &str, explanation: &str) {
    contextual_panel(ui).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.add_space(8.0);
        ui.label(RichText::new(heading).size(20.0).strong().color(TEXT()));
        ui.add_space(4.0);
        ui.label(RichText::new(explanation).color(MUTED()));
        ui.add_space(8.0);
    });
}

fn cover(ui: &mut egui::Ui, images: &mut Images, entry: &Entry, size: egui::Vec2) -> bool {
    let title = title(entry, super::super::data::title_language(ui.ctx()));
    let image = ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::LEFT), |ui| {
        if !entry.is_manual() || !super::manual_detail::paint_poster(ui, entry.media_id, size) {
            images.paint_with_radius_zoomed(ui, &entry_artwork(&entry.image), size, title, 10);
        }
    });
    let response = card_target(
        ui,
        image.response.rect,
        ui.scope_id().with("cover"),
        title,
        10,
    )
    .on_hover_text(if entry.is_manual() {
        tr!(title_details)
    } else {
        tr!(open_media_details_alt_shift_click_or)
    });
    super::super::card_menu::show_entry(&response, entry);
    response.navigation_clicked()
}

fn title_link(ui: &mut egui::Ui, entry: &Entry) -> bool {
    let response = ui
        .add(
            egui::Button::new(
                RichText::new(title(entry, super::super::data::title_language(ui.ctx())))
                    .strong()
                    .color(TEXT()),
            )
            .frame(false)
            .wrap_mode(egui::TextWrapMode::Truncate),
        )
        .on_hover_text(title(entry, super::super::data::title_language(ui.ctx())));
    super::super::card_menu::show_entry(&response, entry);
    response.navigation_clicked()
}

pub(super) fn custom_list_row(
    ui: &mut egui::Ui,
    images: &mut Images,
    entry: &Entry,
    adding: bool,
) -> (bool, bool) {
    let (rect, row) =
        ui.allocate_exact_size(vec2(ui.available_width(), 72.0), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return (false, false);
    }
    let inset = rect.shrink2(vec2(10.0, 8.0));
    let hover = animate_bool(ui.ctx(), row.id.with("hover"), row.contains_pointer(), 0.14);
    let painter = ui.painter();
    painter.rect(
        rect,
        9,
        ACCENT().gamma_multiply(0.07 * hover),
        egui::Stroke::new(
            1.0,
            BORDER()
                .lerp_to_gamma(ACCENT(), 0.14 * hover)
                .gamma_multiply(0.7),
        ),
        egui::StrokeKind::Inside,
    );

    // Reserve actual rectangles: horizontal egui layouts can shrink nested UIs
    // to their contents, which lets short titles pull the action column left.
    let action_rect = egui::Rect::from_min_size(
        egui::pos2(
            (inset.right() - 36.0).max(inset.left()),
            rect.center().y - 18.0,
        ),
        vec2(36.0, 36.0),
    );
    let mut action_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("action")
            .max_rect(action_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    let (symbol, label) = if adding {
        (Icon::Plus, tr!(add_to_list))
    } else {
        (Icon::Minus, tr!(remove_from_list))
    };
    let changed = icon_button(&mut action_ui, symbol, label).clicked();
    let show_cover = inset.width() >= 142.0;
    let mut open_cover = false;
    if show_cover {
        let cover_rect = egui::Rect::from_min_size(inset.min, vec2(40.0, 56.0));
        let mut cover_ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("artwork")
                .max_rect(cover_rect)
                .layout(egui::Layout::top_down(egui::Align::LEFT)),
        );
        open_cover = cover(&mut cover_ui, images, entry, cover_rect.size());
    }
    let left = inset.left() + if show_cover { 52.0 } else { 0.0 };
    let text_rect = egui::Rect::from_min_max(
        egui::pos2(left, rect.center().y - 18.0),
        egui::pos2((action_rect.left() - 10.0).max(left + 1.0), inset.bottom()),
    );
    let mut text_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("metadata")
            .max_rect(text_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    text_ui.set_clip_rect(ui.clip_rect().intersect(text_rect));
    text_ui.spacing_mut().item_spacing.y = 3.0;
    let name = title(entry, super::super::data::title_language(ui.ctx()));
    let title_link = clamped_link(&mut text_ui, name, 14.0, 1).on_hover_text(name);
    super::super::card_menu::show_entry(&title_link, entry);
    let kind = if entry.is_manga() {
        tr!(collection_manga)
    } else {
        tr!(anime)
    };
    let metadata = egui::RichText::new(kind).size(11.0).color(MUTED());
    let status = egui::RichText::new(crate::frontend::data::library_status_label(
        entry.status,
        Some(entry.media_kind),
    ))
    .size(11.0)
    .color(status_color(entry.status));
    text_ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(metadata);
        ui.label(RichText::new("·").small().color(MUTED()));
        ui.add(egui::Label::new(status).truncate());
    });
    (open_cover || title_link.navigation_clicked(), changed)
}

pub(super) fn status_color(status: ListStatus) -> egui::Color32 {
    match status {
        ListStatus::Watching | ListStatus::Repeating => ACCENT(),
        ListStatus::Completed => GOLD(),
        _ => MUTED(),
    }
}

pub(super) fn progress_label(entry: &Entry) -> String {
    let unit = if entry.is_manga() {
        "chapters"
    } else {
        "episodes"
    };
    let mut label = match entry.progress_total().filter(|total| *total > 0) {
        Some(total) => format!("{} / {total} {unit}", recorded_progress(entry)),
        None => format!("{} {unit} · ? total", entry.progress),
    };
    if entry.is_manga() {
        let volumes = recorded_volumes(entry);
        label.push_str(&entry.volumes.filter(|total| *total > 0).map_or_else(
            || format!(" · {volumes} volumes · ? total"),
            |total| format!(" · {volumes} / {total} volumes"),
        ));
    }
    label
}

fn progress_bar(ui: &mut egui::Ui, entry: &Entry, width: f32) {
    let fraction = entry
        .progress_total()
        .filter(|total| *total > 0)
        .map_or(0.0, |total| recorded_progress(entry) as f32 / total as f32);
    ui.add(
        egui::ProgressBar::new(fraction)
            .desired_width(width.max(1.0))
            .desired_height(4.0)
            .fill(status_color(entry.status)),
    );
}

pub(super) fn increment(entry: &mut Entry) -> bool {
    let next = entry.progress.saturating_add(1);
    let next = entry
        .progress_total()
        .filter(|n| *n > 0)
        .map_or(next, |total| next.min(total));
    if next <= entry.progress {
        return false;
    }
    entry.progress = next;
    entry.last_watched_at = Some(zanui::backend::cache::storage::now());
    entry.mark_dirty(SyncFields::PROGRESS);
    true
}

pub(super) fn decrement(entry: &mut Entry) -> bool {
    if entry.progress == 0 {
        return false;
    }
    let next = entry.progress - 1;
    entry.progress = entry
        .progress_total()
        .filter(|total| *total > 0)
        .map_or(next, |total| next.min(total));
    entry.mark_dirty(SyncFields::PROGRESS);
    true
}

fn controls(ui: &mut egui::Ui, entry: &mut Entry, action: &mut ItemAction) {
    let manga = entry.is_manga();
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(8.0, 5.0);
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled_ui(entry.progress > 0, |ui| {
                    secondary(
                        ui,
                        if manga {
                            tr!(text_1_ch)
                        } else {
                            tr!(text_1_ep)
                        },
                    )
                })
                .inner
                .on_hover_text(tr!(remove_one_episode_or_chapter_status_is))
                .clicked()
            {
                action.changed |= decrement(entry);
            }
            let can_increment = entry.progress
                < entry
                    .progress_total()
                    .filter(|n| *n > 0)
                    .unwrap_or(u32::MAX);
            if ui
                .add_enabled_ui(can_increment, |ui| {
                    secondary(
                        ui,
                        if manga {
                            tr!(collection_text_1_ch)
                        } else {
                            tr!(collection_text_1_ep)
                        },
                    )
                })
                .inner
                .on_hover_text(tr!(record_one_more_episode_or_chapter_status))
                .clicked()
            {
                action.changed |= increment(entry);
            }
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(if entry.favorite { "★" } else { "☆" }).color(GOLD()),
                    )
                    .min_size(vec2(36.0, 36.0)),
                )
                .on_hover_text(if entry.favorite {
                    tr!(remove_local_favorite_not_synced)
                } else {
                    tr!(add_local_favorite_not_synced)
                })
                .clicked()
            {
                entry.favorite = !entry.favorite;
                action.changed = true;
            }
            let edit = secondary(ui, tr!(edit));
            if edit.clicked() {
                action.edit = Some(edit.rect);
            }
        });
    });
}

pub(super) fn card(
    ui: &mut egui::Ui,
    images: &mut Images,
    entry: &mut Entry,
    width: f32,
) -> ItemAction {
    cached_item(ui, entry, width, 0, |ui, entry| {
        card_contents(ui, images, entry, width)
    })
}

fn card_contents(
    ui: &mut egui::Ui,
    images: &mut Images,
    entry: &mut Entry,
    width: f32,
) -> ItemAction {
    let mut action = ItemAction::default();
    let content = (width - 26.0).max(1.0);
    contextual_panel(ui).inner_margin(12).show(ui, |ui| {
        ui.style_mut().interaction.selectable_labels = false;
        ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.set_width(content);
            action.open |= cover(ui, images, entry, vec2(content, (content * 1.3).min(300.0)));
            ui.add_space(10.0);
            action.open |= title_link(ui, entry);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(crate::frontend::data::library_status_label(
                        entry.status,
                        Some(entry.media_kind),
                    ))
                    .small()
                    .color(status_color(entry.status)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let score = valid_score(entry.score);
                    ui.label(
                        RichText::new(if score > 0.0 {
                            format!("{score:.1} / 10")
                        } else {
                            tr!(unrated).into()
                        })
                        .small()
                        .color(if score > 0.0 { GOLD() } else { MUTED() }),
                    );
                });
            });
            ui.add_space(4.0);
            ui.label(RichText::new(progress_label(entry)).small().color(MUTED()));
            progress_bar(ui, entry, content);
            ui.add_space(6.0);
            controls(ui, entry, &mut action);
        });
    });
    action
}

fn table_cell(ui: &mut egui::Ui, width: f32, height: f32, contents: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        vec2(width, height),
        egui::Layout::top_down(egui::Align::LEFT).with_main_align(egui::Align::Center),
        |ui| {
            ui.set_width(width);
            ui.set_min_height(height);
            contents(ui);
        },
    );
}

pub(super) fn table_heading(ui: &mut egui::Ui) {
    let width = ui.available_width();
    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: 13,
            right: 13,
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                for (label, cell_width) in [
                    (tr!(title), (width - 610.0).max(1.0)),
                    (tr!(collection_status), 90.0),
                    (tr!(progress), 130.0),
                    (tr!(score), 55.0),
                    (tr!(quick_edit), 245.0),
                ] {
                    table_cell(ui, cell_width, 20.0, |ui| {
                        ui.label(RichText::new(label).size(10.0).color(MUTED()).strong());
                    });
                }
            });
        });
    ui.add_space(4.0);
}

pub(super) fn list_row(
    ui: &mut egui::Ui,
    images: &mut Images,
    entry: &mut Entry,
    wide: bool,
) -> ItemAction {
    let width = ui.available_width();
    cached_item(ui, entry, width, if wide { 1 } else { 2 }, |ui, entry| {
        list_row_contents(ui, images, entry, wide)
    })
}

fn list_row_contents(
    ui: &mut egui::Ui,
    images: &mut Images,
    entry: &mut Entry,
    wide: bool,
) -> ItemAction {
    let mut action = ItemAction::default();
    let width = ui.available_width();
    let poster_size = if wide {
        vec2(84.0, 120.0)
    } else {
        vec2(72.0, 103.0)
    };
    let row_height = poster_size.y + 4.0;
    contextual_panel(ui).inner_margin(12).show(ui, |ui| {
        ui.set_width((width - 26.0).max(1.0));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            if wide {
                let title_width = (width - 610.0).max(1.0);
                table_cell(ui, title_width, row_height, |ui| {
                    ui.horizontal(|ui| {
                        action.open |= cover(ui, images, entry, poster_size);
                        ui.vertical(|ui| {
                            ui.set_width(
                                (title_width - poster_size.x - ui.spacing().item_spacing.x)
                                    .max(1.0),
                            );
                            action.open |= title_link(ui, entry);
                            if entry.sync_disabled {
                                ui.label(
                                    RichText::new(tr!(excluded_from_sync))
                                        .small()
                                        .color(MUTED()),
                                );
                            } else if entry.pending_sync() {
                                ui.label(
                                    RichText::new(tr!(collection_pending_sync))
                                        .small()
                                        .color(MUTED()),
                                );
                            }
                        });
                    });
                });
                table_cell(ui, 90.0, row_height, |ui| {
                    ui.label(
                        RichText::new(crate::frontend::data::library_status_label(
                            entry.status,
                            Some(entry.media_kind),
                        ))
                        .small()
                        .color(status_color(entry.status)),
                    );
                });
                table_cell(ui, 130.0, row_height, |ui| {
                    ui.label(RichText::new(progress_label(entry)).small().color(MUTED()));
                    progress_bar(ui, entry, 125.0);
                });
                table_cell(ui, 55.0, row_height, |ui| {
                    let score = valid_score(entry.score);
                    ui.label(
                        RichText::new(if score > 0.0 {
                            format!("{score:.1}")
                        } else {
                            "—".into()
                        })
                        .color(GOLD()),
                    );
                });
                table_cell(ui, 245.0, row_height, |ui| controls(ui, entry, &mut action));
            } else {
                action.open |= cover(ui, images, entry, poster_size);
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width().max(1.0));
                    action.open |= title_link(ui, entry);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(crate::frontend::data::library_status_label(
                                entry.status,
                                Some(entry.media_kind),
                            ))
                            .small()
                            .color(status_color(entry.status)),
                        );
                        if valid_score(entry.score) > 0.0 {
                            ui.label(
                                RichText::new(format!("{:.1} / 10", entry.score))
                                    .small()
                                    .color(GOLD()),
                            );
                        }
                    });
                    ui.label(RichText::new(progress_label(entry)).small().color(MUTED()));
                    progress_bar(ui, entry, ui.available_width());
                    controls(ui, entry, &mut action);
                });
            }
        });
    });
    action
}
