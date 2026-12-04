//! Presentation for the entry editor; draft application stays in the parent.

use crate::frontend::i18n::tr;
use crate::frontend::widgets::ripple_button;
use crate::frontend::widgets::{ComboBoxRipple, menu_button};
use eframe::egui::{self, RichText};
use zanui::backend::library::{Entry, ListStatus};

use super::{Draft, progress_step_labels};
use crate::frontend::{
    data::{library_status_label, title_language},
    theme::{ACCENT, MUTED, TEXT},
    widgets::{
        eyebrow, primary,
        progress_stepper::{Step, StepButton},
        secondary, slider,
    },
};

const REMOVE: egui::Color32 = egui::Color32::from_rgb(245, 115, 115);

pub(super) fn header(ui: &mut egui::Ui) -> bool {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let close = ui
            .scope(|ui| {
                ui.spacing_mut().button_padding = egui::Vec2::ZERO;
                ui.add_sized(
                    [28.0, 28.0],
                    ripple_button(
                        egui::Button::new(RichText::new("×").size(22.0).color(REMOVE))
                            .small()
                            .fill(egui::Color32::from_rgba_unmultiplied(235, 105, 105, 12))
                            .stroke(egui::Stroke::new(
                                1.0_f32,
                                egui::Color32::from_rgba_unmultiplied(235, 105, 105, 85),
                            ))
                            .corner_radius(7),
                    ),
                )
                .on_hover_text(tr!(close_without_saving))
                .clicked()
            })
            .inner;
        ui.add(
            egui::Label::new(
                RichText::new(tr!(editor_edit_library_entry))
                    .size(20.0)
                    .color(TEXT()),
            )
            .selectable(false),
        );
        close
    })
    .inner
}

pub(super) fn body(ui: &mut egui::Ui, entry: &Entry, draft: &mut Draft) {
    ui.spacing_mut().item_spacing.y = 7.0;
    eyebrow(ui, tr!(your_list_your_way));
    ui.label(
        RichText::new(super::super::metadata::title(
            entry,
            title_language(ui.ctx()),
        ))
        .size(21.0)
        .strong()
        .color(TEXT()),
    );
    ui.add_space(14.0);
    status(ui, entry, draft);
    ui.add_space(8.0);
    progress(ui, entry, draft);
    if let Some(total) = entry.progress_total().filter(|total| *total > 0) {
        ui.add_space(5.0);
        ui.add(
            egui::ProgressBar::new((draft.progress as f32 / total as f32).clamp(0.0, 1.0))
                .desired_width(ui.available_width())
                .desired_height(4.0)
                .fill(ACCENT()),
        )
        .on_hover_text(if entry.is_manga() {
            tr!(editor_progress_chapters_hint; draft.progress, total = total)
        } else {
            tr!(editor_progress_episodes_hint; draft.progress, total = total)
        });
    }
    if entry.is_manga() {
        ui.add_space(8.0);
        volumes(ui, entry, draft);
    }
    ui.add_space(12.0);
    label(ui, tr!(your_rating));
    ui.scope(|ui| {
        ui.spacing_mut().slider_width = (ui.available_width() - 72.0).max(40.0);
        slider(
            ui,
            egui::Slider::new(&mut draft.score, 0.0..=10.0)
                .step_by(0.1)
                .fixed_decimals(1)
                .suffix(" / 10"),
        );
    });
    ui.label(
        RichText::new(tr!(text_0_means_unrated))
            .size(11.0)
            .color(MUTED()),
    );
    ui.add_space(12.0);
    ui.horizontal_wrapped(|ui| {
        label(ui, tr!(notes));
        let response = ui.label(
            RichText::new(if entry.is_manual() {
                tr!(on_this_device_only)
            } else if draft.sync_disabled {
                tr!(local_only_while_excluded)
            } else {
                tr!(synced_to_anilist)
            })
            .size(11.0)
            .color(MUTED()),
        );
        if !entry.is_manual() {
            response.on_hover_text(tr!(sync_uses_the_entry_s_existing_anilist));
        }
    });
    ui.add(
        egui::TextEdit::multiline(&mut draft.notes)
            .hint_text(tr!(what_will_you_remember_about_this_story))
            .desired_width(f32::INFINITY)
            .desired_rows(4)
            .margin(egui::vec2(10.0, 10.0)),
    );
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut draft.favorite, tr!(editor_favorite))
            .on_hover_text(tr!(favorites_stay_on_this_device_and_are));
        ui.label(
            RichText::new(tr!(on_this_device_only))
                .size(11.0)
                .color(MUTED()),
        );
    });
    if !entry.is_manual() {
        ui.add_space(8.0);
        ui.checkbox(&mut draft.sync_disabled, tr!(editor_exclude_from_sync))
            .on_hover_text(tr!(applies_to_all_sync_modes_including_sync));
        ui.label(
            RichText::new(tr!(local_only_no_uploads_or_remote_changes))
                .size(11.0)
                .color(MUTED()),
        );
    }
}

fn status(ui: &mut egui::Ui, entry: &Entry, draft: &mut Draft) {
    label(ui, tr!(status));
    egui::ComboBox::from_id_salt("edit-status")
        .selected_text(library_status_label(draft.status, Some(entry.media_kind)))
        .width(ui.available_width())
        .show_ui_with_ripple(ui, |ui| {
            for status in ListStatus::ALL {
                if ui
                    .selectable_label(
                        draft.status == status,
                        library_status_label(status, Some(entry.media_kind)),
                    )
                    .clicked()
                {
                    draft.choose_media_status(status, entry);
                }
            }
        });
}

fn progress(ui: &mut egui::Ui, entry: &Entry, draft: &mut Draft) {
    let (decrement, increment) = progress_step_labels(entry.is_manga());
    label(
        ui,
        if entry.is_manga() {
            tr!(chapters_read)
        } else {
            tr!(episodes_watched)
        },
    );
    let total = entry.progress_total().filter(|total| *total > 0);
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::DragValue::new(&mut draft.progress).range(0..=total.unwrap_or(u32::MAX)));
        ui.label(
            RichText::new(total.map_or_else(
                || tr!(total_unknown).into(),
                |total| tr!(editor_progress_of_total; total = total),
            ))
            .size(12.0)
            .color(MUTED()),
        );
        if Step::Decrement
            .show(
                ui,
                draft.progress,
                total,
                StepButton::Inline(egui::Button::new(decrement)),
            )
            .on_hover_text(tr!(remove_one_episode_or_chapter_from_this))
            .clicked()
        {
            draft.progress = draft.progress.saturating_sub(1);
        }
        if Step::Increment
            .show(
                ui,
                draft.progress,
                total,
                StepButton::Inline(
                    egui::Button::new(increment).wrap_mode(egui::TextWrapMode::Extend),
                ),
            )
            .on_hover_text(tr!(add_one_episode_or_chapter_to_this))
            .clicked()
        {
            draft.advance_progress(total);
        }
    });
}

fn volumes(ui: &mut egui::Ui, entry: &Entry, draft: &mut Draft) {
    label(ui, tr!(volumes_read));
    let total = entry.volumes.filter(|total| *total > 0);
    ui.horizontal_wrapped(|ui| {
        ui.add(
            egui::DragValue::new(&mut draft.volume_progress).range(0..=total.unwrap_or(u32::MAX)),
        );
        if let Some(total) = total {
            label(ui, &tr!(editor_progress_of_total; total = total));
        } else {
            label(ui, tr!(total_unknown));
        }
        if Step::Decrement
            .show(
                ui,
                draft.volume_progress,
                total,
                StepButton::Inline(egui::Button::new(tr!(text_1_volume))),
            )
            .clicked()
        {
            draft.volume_progress = draft.volume_progress.saturating_sub(1);
        }
        if Step::Increment
            .show(
                ui,
                draft.volume_progress,
                total,
                StepButton::Inline(egui::Button::new(tr!(editor_text_1_volume))),
            )
            .on_hover_text(tr!(volume_progress_is_independent_of_chapters_and))
            .clicked()
        {
            draft.volume_progress = draft.volume_progress.saturating_add(1);
        }
    });
}

fn label(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(MUTED()));
}

#[derive(Default)]
pub(super) struct Actions {
    pub apply: bool,
    pub remove: bool,
}

pub(super) fn footer(ui: &mut egui::Ui, manual: bool) -> Actions {
    let mut actions = Actions::default();
    ui.add_space(8.0);
    ui.separator();
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        actions.apply = primary(ui, tr!(apply_changes)).clicked();
        menu_button(
            ui,
            RichText::new(tr!(remove_from_library)).color(REMOVE),
            |ui| {
                ui.set_max_width(300.0);
                ui.label(tr!(remove_this_title_from_your_local_library));
                ui.label(
                    RichText::new(tr!(your_rating_progress_notes_and_favorite_will))
                        .small()
                        .color(MUTED()),
                );
                if !manual {
                    ui.label(
                        RichText::new(tr!(this_does_not_delete_the_anilist_entry))
                            .small()
                            .color(MUTED()),
                    );
                }
                if secondary(ui, tr!(confirm_removal)).clicked() {
                    actions.remove = true;
                    ui.close();
                }
            },
        );
    });
    ui.label(
        RichText::new(tr!(changes_are_saved_when_you_apply))
            .size(11.0)
            .color(MUTED()),
    );
    actions
}
