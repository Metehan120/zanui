use crate::yoru_frontend::i18n::tr;
use crate::yoru_frontend::theme;
use std::rc::Rc;

use yoru::{
    NodeId, Ui,
    layout::StackLayout,
    utils::{Area, Size},
    widgets::{NumberInput, NumberInputHandle, TextInputHandle, TextInputStyle},
};
use zanui::backend::library::{Entry, Library, ListStatus};

use super::{
    Shelf, check_current, edit_entry, entry_title, optional_total, progress_limit, progress_unit,
    progress_value, reaches_total, total_text,
};
use crate::yoru_frontend::{
    Context, accent,
    catalog::wrapped,
    modal::{self, Dialog},
    muted, row,
    workspace::{LIBRARY_IO, storage_task},
};

type Saved = Rc<dyn Fn(&mut Ui, Library, &'static str)>;

#[derive(Clone)]
pub(super) struct Editor {
    pub(super) cx: Context,
    pub(super) shelf: Shelf,
    pub(super) saved: Saved,
}

impl Editor {
    pub(super) fn open(&self, ui: &mut Ui, anchor: Option<Area>, entry: &Entry) {
        let manual = entry.is_manual();
        let manga = entry.is_manga();
        let height = match (manual, manga) {
            (false, false) => 560.0,
            (false, true) => 620.0,
            (true, false) => 665.0,
            (true, true) => 740.0,
        };
        let dialog = self
            .cx
            .modals
            .show(ui, anchor, tr("editor_edit_library_entry"), height);
        let width = dialog.field_width;
        let language = self.cx.settings.borrow().title_language;
        dialog.body.add(ui, |ui| {
            theme::text(tr("your_list_your_way"))
                .font_size(11.0)
                .color(accent())
                .bold()
                .selectable(false)
                .build(ui);
            crate::yoru_frontend::catalog::styled_text_block(
                ui,
                entry_title(entry, language),
                21.0,
                |text| text.bold(),
            );
            let name = manual.then(|| field(ui, width, tr("title"), &entry.title, false));
            let total = manual.then(|| {
                field(
                    ui,
                    width,
                    tr("editor_total_optional"),
                    &total_text(entry.progress_total()),
                    false,
                )
            });
            let volumes = (manual && manga).then(|| {
                field(
                    ui,
                    width,
                    tr("manual_volumes"),
                    &total_text(entry.volumes),
                    false,
                )
            });
            caption(ui, tr("status"));
            let status = theme::dropdown(
                ListStatus::ALL.map(|s| s.label_for(entry.media_kind)),
                width,
            )
            .selected(
                ListStatus::ALL
                    .iter()
                    .position(|&status| status == entry.status)
                    .unwrap_or(0),
            )
            .build(ui);
            dialog.track_dropdown(&status);
            let status = Rc::new(status);
            // The totals of a manual title can still be typed, so those are checked when applying.
            let limit = |total: Option<u32>| {
                progress_limit(total.filter(|&total| total > 0 && !manual)) as f64
            };
            let progress = number_field(
                ui,
                &tr("editor_progress_in").replace("{unit}", progress_unit(entry)),
                NumberInput::new(width)
                    .range(0.0, limit(entry.progress_total()))
                    .value(entry.progress as f64),
            );
            let volume = manga.then(|| {
                number_field(
                    ui,
                    tr("volumes_read"),
                    NumberInput::new(width)
                        .range(0.0, limit(entry.volumes))
                        .value(entry.volume_progress as f64),
                )
            });
            let completed = ListStatus::ALL
                .iter()
                .position(|&status| status == ListStatus::Completed)
                .unwrap();
            let progress_total = entry.progress_total();
            let volume_total = entry.volumes;
            let progress_field = progress.clone();
            let volume_field = volume.clone();
            let total_field = total.clone();
            let volumes_field = volumes.clone();
            status.set_on_change(move |ui, selected| {
                if selected != completed {
                    return;
                }
                if let Some(max) = known_total(total_field.as_ref(), progress_total) {
                    progress_field.set_value(ui, max as f64);
                }
                if let Some(field) = &volume_field
                    && let Some(max) = known_total(volumes_field.as_ref(), volume_total)
                {
                    field.set_value(ui, max as f64);
                }
            });
            // The dropdown owns a callback with the progress handle; don't retain it back.
            let dropdown = Rc::downgrade(&status);
            let total_field = total.clone();
            progress.set_on_change(move |ui, value| {
                let total = known_total(total_field.as_ref(), progress_total);
                if reaches_total(total, value as u32)
                    && let Some(status) = dropdown.upgrade()
                {
                    status.set_selected(ui, Some(completed));
                }
            });
            let score = number_field(
                ui,
                tr("editor_rating"),
                NumberInput::new(width)
                    .range(0.0, 10.0)
                    .step(0.5)
                    .decimals(1)
                    .value(entry.score as f64),
            );
            let initial_score = score.value();
            let notes = field(ui, width, tr("notes"), &entry.notes, true);
            // Only replace original text if its displayed value was actually edited.
            let initial_notes = notes.text();
            let initial_name = name.as_ref().map(|field| field.text());
            let favorite = theme::checkbox(tr("editor_favorite_local"), width)
                .checked(entry.favorite)
                .build(ui);
            let excluded = (!manual).then(|| {
                theme::checkbox(tr("editor_exclude_sync"), width)
                    .checked(entry.sync_disabled)
                    .build(ui)
            });

            ui.child_of(dialog.footer, |ui| {
                let notice = status_slot(ui);
                row(ui, |ui| {
                    let editor = self.clone();
                    let original = entry.clone();
                    let apply = dialog.clone();
                    modal::primary(tr("apply_changes"), 128.0)
                        .on_click(move |ui| {
                            if apply.busy.get() {
                                return;
                            }
                            let pending = (|| {
                                let mut edited = original.clone();
                                if let Some(name) = name.as_ref().map(|field| field.text())
                                    && Some(&name) != initial_name.as_ref()
                                {
                                    edited.title = name.trim().to_owned();
                                    if edited.title.is_empty() {
                                        return Err(tr("editor_title_required").to_owned());
                                    }
                                }
                                if let Some(total) = total.as_ref().map(|field| field.text())
                                    && total != total_text(original.progress_total())
                                {
                                    let value = optional_total(&total, tr("editor_total_label"))?
                                        .map(|n| n as u32);
                                    if manga {
                                        edited.chapters = value;
                                    } else {
                                        edited.episodes = value;
                                    }
                                }
                                if let Some(volumes) = volumes.as_ref().map(|field| field.text())
                                    && volumes != total_text(original.volumes)
                                {
                                    edited.volumes =
                                        optional_total(&volumes, tr("editor_volume_total"))?
                                            .map(|n| n as u32);
                                }
                                edited.status = ListStatus::ALL[status.selected().unwrap_or(0)];
                                edited.progress = progress_value(
                                    progress.value() as u32,
                                    edited.progress_total(),
                                    tr("progress"),
                                )?;
                                if let Some(volume) = &volume {
                                    edited.volume_progress = progress_value(
                                        volume.value() as u32,
                                        edited.volumes,
                                        tr("editor_volume_progress"),
                                    )?;
                                }
                                // Only what was changed, as the field rounds what it shows.
                                if score.value() != initial_score {
                                    edited.score = score.value() as f32;
                                }
                                let notes = notes.text();
                                if notes != initial_notes {
                                    edited.notes = notes;
                                }
                                edited.favorite = favorite.is_checked();
                                edited.sync_disabled = excluded
                                    .as_ref()
                                    .map_or(original.sync_disabled, |control| control.is_checked());
                                Ok(edited)
                            })();
                            match pending {
                                Ok(edited) => {
                                    let original = original.clone();
                                    editor.save(
                                        ui,
                                        &apply,
                                        notice,
                                        tr("editor_changes_saved"),
                                        move |library| edit_entry(library, &original, edited),
                                    );
                                }
                                Err(error) => message(ui, notice, &error),
                            }
                        })
                        .build(ui);
                    let editor = self.clone();
                    let original = entry.clone();
                    let busy = dialog.busy.clone();
                    modal::danger(tr("editor_remove"), 172.0)
                        .on_click(move |ui| {
                            if !busy.get() {
                                editor.confirm_removal(ui, anchor, &original);
                            }
                        })
                        .build(ui);
                });
                caption(ui, tr("changes_are_saved_when_you_apply"));
            });
        });
    }

    pub(super) fn confirm_removal(&self, ui: &mut Ui, anchor: Option<Area>, entry: &Entry) {
        let dialog = self
            .cx
            .modals
            .show(ui, anchor, tr("editor_remove_title"), 255.0);
        let language = self.cx.settings.borrow().title_language;
        dialog.body.add(ui, |ui| {
            wrapped(ui, entry_title(entry, language));
            wrapped(ui, tr("editor_remove_body"));
        });
        ui.child_of(dialog.footer, |ui| {
            let notice = status_slot(ui);
            row(ui, |ui| {
                let editor = self.clone();
                let original = entry.clone();
                let confirm = dialog.clone();
                modal::danger(tr("editor_remove_confirm"), 124.0)
                    .on_click(move |ui| {
                        let original = original.clone();
                        editor.save(
                            ui,
                            &confirm,
                            notice,
                            tr("editor_title_removed"),
                            move |library| {
                                check_current(library, &original)?;
                                Ok(library.remove(original.media_id))
                            },
                        );
                    })
                    .build(ui);
                let host = self.cx.modals.clone();
                crate::yoru_frontend::action(ui, tr("cancel"), 84.0, move |ui| host.cancel(ui));
            });
        });
    }

    fn save(
        &self,
        ui: &mut Ui,
        dialog: &Dialog,
        notice: NodeId,
        success: &'static str,
        edit: impl FnOnce(&mut Library) -> Result<bool, String> + Send + 'static,
    ) {
        if dialog.busy.replace(true) {
            return;
        }
        message(ui, notice, tr("lib_saving"));
        let busy = dialog.busy.clone();
        let editor = self.clone();
        let shelf = self.shelf;
        storage_task(
            &LIBRARY_IO,
            ui,
            &self.cx,
            notice,
            move || shelf.change(edit),
            move |ui, result| {
                busy.set(false);
                match result {
                    Ok(library) => {
                        editor.cx.modals.close(ui);
                        (editor.saved)(ui, library, success);
                    }
                    Err(error) => message(ui, notice, &error),
                }
            },
        );
    }
}

fn known_total(field: Option<&TextInputHandle>, stored: Option<u32>) -> Option<u32> {
    match field {
        Some(field) => optional_total(&field.text(), tr("progress"))
            .ok()
            .flatten()
            .map(|n| n as u32),
        None => stored.filter(|&total| total > 0),
    }
}

pub(super) fn status_slot(ui: &mut Ui) -> NodeId {
    ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |_| {})
}

pub(super) fn message(ui: &mut Ui, notice: NodeId, text: &str) {
    ui.clear_children(notice);
    ui.child_of(notice, |ui| wrapped(ui, text));
}

fn caption(ui: &mut Ui, text: &str) {
    theme::text(text)
        .font_size(12.0)
        .color(muted())
        .selectable(false)
        .build(ui);
}

fn field(ui: &mut Ui, width: f32, name: &str, value: &str, multiline: bool) -> TextInputHandle {
    let mut field = None;
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(4.0),
        |ui| {
            caption(ui, name);
            let input = theme::input(width)
                .multiline(multiline)
                .style(TextInputStyle {
                    height: if multiline { 86.0 } else { 35.0 },
                    ..theme::input_style()
                })
                .build(ui);
            input.set_text(ui, value);
            field = Some(input);
        },
    );
    field.expect("editor field is mounted")
}

fn number_field(ui: &mut Ui, name: &str, input: NumberInput) -> NumberInputHandle {
    let mut field = None;
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(4.0),
        |ui| {
            caption(ui, name);
            let style = TextInputStyle {
                height: 35.0,
                ..theme::input_style()
            };
            field = Some(input.style(style).build(ui));
        },
    );
    field.expect("editor field is mounted")
}
