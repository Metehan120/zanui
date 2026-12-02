use super::{
    Message, Workspace,
    file_dialog::{choose_json, run_json_job},
    view::section,
};
use crate::frontend::i18n::tr;
use crate::frontend::{GOLD, MUTED, primary, widgets::secondary};
use eframe::egui::{self, RichText};
use std::io::Read;
use zanui::{
    backend::library::Library,
    persistence::{json_payload, open_regular_import, seal_json, write_json_export},
};

const MAX_BACKUP_BYTES: u64 = 32 * 1024 * 1024;

impl Workspace {
    pub(super) fn merge_import(&mut self, backup: Library) -> Result<usize, String> {
        if let (Some(owner), Some(imported)) = (self.library.owner_id, backup.owner_id)
            && owner != imported
        {
            return Err(tr!(backup_belongs_to_a_different_anilist_account).into());
        }
        if let (Some(viewer), Some(owner)) = (&self.viewer, backup.owner_id)
            && viewer.id != owner
        {
            return Err(tr!(sign_out_before_importing_another_account_s).into());
        }
        if self.library.owner_id.is_none() {
            self.library.owner_id = backup.owner_id;
        }
        // Existing local decisions win. Imported removals only fill missing IDs,
        // and get fresh tokens so an older in-flight restore cannot clear them.
        for (id, stamp) in backup.removed {
            if self.library.entry(id).is_none() && !self.library.is_removed(id) {
                self.library.stamp_removed(id);
                self.library.removed.get_mut(&id).unwrap().removed_at = stamp.removed_at;
            }
        }
        let mut added = 0;
        for entry in backup.entries {
            if self.library.entry(entry.media_id).is_none()
                && !self.library.is_removed(entry.media_id)
            {
                self.library.entries.push(entry);
                added += 1;
            }
        }
        Ok(added)
    }

    pub(super) fn backup(&mut self, ctx: &egui::Context, import: bool) {
        if self.backup_busy || !self.ready {
            return;
        }
        let previous_path = self.backup_path.clone();
        self.backup_busy = true;
        let library = self.library.clone();
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        self.runtime.spawn(async move {
            let title = if import {
                tr!(import_backup_file)
            } else {
                tr!(export_backup_file)
            };
            run_json_job(
                choose_json(import, &previous_path, "zanui-backup.json", title),
                &sender,
                &ctx,
                Message::BackupDialogCancelled,
                Message::BackupPathSelected,
                move |path| {
                    if import {
                        Message::Imported(read_backup(&path))
                    } else {
                        Message::Exported(write_backup(&path, &library))
                    }
                },
                |error| {
                    if import {
                        Message::Imported(Err(error.to_string()))
                    } else {
                        Message::Exported(Err(error.to_string()))
                    }
                },
            )
            .await;
        });
    }
}

impl Workspace {
    pub(super) fn backup_settings(&mut self, ui: &mut egui::Ui) {
        section(ui, tr!(library_backups), |ui| {
            if !self.library_feedback(ui) {
                return;
            }
            ui.label(RichText::new(tr!(a_portable_copy_of_your_library_in)).color(MUTED()));
            ui.add_space(10.0);
            if !self.backup_path.is_empty() {
                ui.label(RichText::new(tr!(last_selected_backup_file)).strong());
                ui.add(egui::Label::new(&self.backup_path).wrap());
                ui.add_space(6.0);
            }
            ui.add_enabled_ui(!self.backup_busy, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if primary(ui, tr!(export_backup_file)).clicked() {
                        self.backup(ui.ctx(), false);
                    }
                    if secondary(ui, tr!(import_backup_file)).clicked() {
                        self.backup(ui.ctx(), true);
                    }
                    if secondary(ui, tr!(copy_backup_json)).clicked() {
                        match self.library.to_json() {
                            Ok(json) => {
                                ui.ctx().copy_text(seal_json(&json));
                                self.backup_notice = Some(
                                    tr!(backup_copied_to_clipboard_includes_your_notes).into(),
                                );
                            }
                            Err(error) => {
                                self.notifications.push(tr!(backup_error), error.clone());
                                self.backup_notice = Some(error);
                            }
                        }
                    }
                });
            });
            if self.backup_busy {
                ui.add(egui::Spinner::new().size(16.0));
            }
            ui.add_space(10.0);
            ui.label(
                RichText::new(tr!(backups_include_private_notes_and_account_id))
                    .small()
                    .color(GOLD()),
            );
            ui.label(
                RichText::new(tr!(import_adds_missing_titles_and_removal_stamps))
                    .small()
                    .color(MUTED()),
            );
            if let Some(notice) = &self.backup_notice {
                ui.add_space(8.0);
                ui.label(RichText::new(notice).color(GOLD()));
            }
        });
    }
}

pub(super) fn read_backup(path: &std::path::Path) -> Result<Library, String> {
    let _activity = zanui::backend::timing::span(zanui::backend::timing::Category::Persistence);
    let file = open_regular_import(path)
        .map_err(|error| tr!(could_not_open_backup_error; error = error))?;
    let mut bytes = Vec::new();
    file.take(MAX_BACKUP_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_BACKUP_BYTES {
        return Err(tr!(backup_exceeds_32_mib).into());
    }
    let json = std::str::from_utf8(json_payload(&bytes)?)
        .map_err(|error| tr!(backup_is_not_utf_8_error; error = error))?;
    Library::from_json(json)
}

pub(super) fn write_backup(path: &std::path::Path, library: &Library) -> Result<(), String> {
    let _activity = zanui::backend::timing::span(zanui::backend::timing::Category::Persistence);
    let json = seal_json(&library.to_json()?);
    write_json_export(path, &json, MAX_BACKUP_BYTES).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            tr!(could_not_create_backup_existing_files_are; error = error)
        } else {
            tr!(could_not_write_backup_error; error = error)
        }
    })
}
