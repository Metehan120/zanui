use crate::yoru_frontend::i18n::tr;
use std::{cell::Cell, io::Read, path::Path, rc::Rc};

use yoru::{NodeId, Ui};
use zanui::{
    backend::{
        account::AccountStore,
        library::{Library, LibraryStore},
    },
    persistence::{json_payload, open_regular_import, seal_json, write_json_export},
};

use super::{Context, LIBRARY_IO, action, heading, label, row, storage_task};

const MAX_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Clone, Copy)]
enum Operation {
    Export,
    Import,
    Copy,
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, scope: NodeId) {
    heading(ui, tr("library_backups"));
    label(ui, tr("backup_intro"));
    label(ui, tr("backup_import_intro"));
    let busy = Rc::new(Cell::new(false));
    super::with_notice(ui, |ui, notice| {
        row(ui, |ui| {
            for (title, operation) in [
                (tr("export_backup_file"), Operation::Export),
                (tr("import_backup_file"), Operation::Import),
                (tr("copy_backup_json"), Operation::Copy),
            ] {
                let cx = cx.clone();
                let busy = busy.clone();
                action(ui, title, 145.0, move |ui| {
                    if busy.replace(true) {
                        return;
                    }
                    super::set_notice(ui, notice, tr("backup_preparing"));
                    let busy = busy.clone();
                    if matches!(operation, Operation::Copy) {
                        storage_task(
                            &LIBRARY_IO,
                            ui,
                            &cx,
                            scope,
                            || backup_json(&LibraryStore::open()?.load()?),
                            move |ui, result| {
                                busy.set(false);
                                let message = match result {
                                    Ok(json) if yoru::clipboard::set(&json) => {
                                        tr("backup_copied").into()
                                    }
                                    Ok(_) => tr("backup_copy_failed").into(),
                                    Err(error) => error,
                                };
                                super::set_notice(ui, notice, &message);
                            },
                        );
                        return;
                    }
                    let context = cx.clone();
                    cx.task(
                        ui,
                        scope,
                        async move {
                            let dialog = rfd::AsyncFileDialog::new()
                                .set_title(title)
                                .add_filter("JSON", &["json"]);
                            let file = match operation {
                                Operation::Export => {
                                    dialog.set_file_name("zanui-backup.json").save_file().await
                                }
                                Operation::Import => dialog.pick_file().await,
                                Operation::Copy => unreachable!(),
                            }?;
                            Some(file.path().to_owned())
                        },
                        move |ui, path| {
                            let Some(path) = path else {
                                busy.set(false);
                                super::set_notice(ui, notice, tr("no_file_selected"));
                                return;
                            };
                            storage_task(
                                &LIBRARY_IO,
                                ui,
                                &context,
                                scope,
                                move || match operation {
                                    Operation::Export => {
                                        let data = backup_json(&LibraryStore::open()?.load()?)?;
                                        write_json_export(&path, &data, MAX_BYTES).map_err(
                                            |error| {
                                                if error.kind() == std::io::ErrorKind::AlreadyExists
                                                {
                                                    tr("backup_exists").to_string()
                                                } else {
                                                    tr("backup_write_failed")
                                                        .replace("{error}", &error.to_string())
                                                }
                                            },
                                        )?;
                                        Ok(tr("backup_written")
                                            .replace("{path}", &path.display().to_string()))
                                    }
                                    Operation::Import => {
                                        let backup = read_backup(&path)?;
                                        let store = LibraryStore::open()?;
                                        let mut library = store.load()?;
                                        let viewer = if backup.owner_id.is_some() {
                                            AccountStore::at(
                                                store.path().with_file_name("account.rkyv"),
                                            )
                                            .load()?
                                            .map(|account| account.viewer.id)
                                        } else {
                                            None
                                        };
                                        let added = merge(&mut library, backup, viewer)?;
                                        store.save(&library)?;
                                        super::sync::catalog_changed();
                                        Ok(tr("backup_imported")
                                            .replace("{count}", &added.to_string()))
                                    }
                                    Operation::Copy => unreachable!(),
                                },
                                move |ui, result| {
                                    busy.set(false);
                                    super::set_notice(
                                        ui,
                                        notice,
                                        &result.unwrap_or_else(|error| error),
                                    );
                                },
                            );
                        },
                    );
                });
            }
        });
    });
}

fn backup_json(library: &Library) -> Result<String, String> {
    Ok(seal_json(&library.to_json()?))
}

fn read_backup(path: &Path) -> Result<Library, String> {
    let mut bytes = Vec::new();
    open_regular_import(path)
        .map_err(|error| tr("backup_open_failed").replace("{error}", &error.to_string()))?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(tr("backup_too_large").into());
    }
    let json = std::str::from_utf8(json_payload(&bytes)?)
        .map_err(|error| tr("backup_not_utf8").replace("{error}", &error.to_string()))?;
    Library::from_json(json)
}

fn merge(library: &mut Library, backup: Library, viewer: Option<u32>) -> Result<usize, String> {
    if let Some(owner) = backup.owner_id {
        if library.owner_id.is_some_and(|existing| existing != owner) {
            return Err(tr("backup_other_account").into());
        }
        if viewer.is_some_and(|viewer| viewer != owner) {
            return Err(tr("backup_sign_out_first").into());
        }
        library.owner_id.get_or_insert(owner);
    }
    // Local decisions win. Give imported removals fresh tokens so an older
    // remote restore can't mistake them for the decisions it observed.
    for (id, stamp) in backup.removed {
        if library.entry(id).is_none() && !library.is_removed(id) {
            library.stamp_removed(id);
            library.removed.get_mut(&id).unwrap().removed_at = stamp.removed_at;
        }
    }
    let mut count = 0;
    for entry in backup.entries {
        if library.entry(entry.media_id).is_none() && !library.is_removed(entry.media_id) {
            library.entries.push(entry);
            count += 1;
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::{cache::AnimePage, library::Entry};

    #[test]
    fn backup_round_trip_and_merge_keep_local_choices() {
        let entry = |id, notes: &str| {
            let mut entry = Entry::from_page(&AnimePage {
                id,
                title: format!("Title {id}"),
                ..AnimePage::default()
            });
            entry.notes = notes.into();
            entry
        };
        let mut current = Library {
            entries: vec![entry(1, "local")],
            ..Library::default()
        };
        current.stamp_removed(2);
        let mut backup = Library {
            owner_id: Some(12),
            entries: vec![entry(1, "imported"), entry(2, "removed"), entry(3, "new")],
            ..Library::default()
        };
        backup.stamp_removed(4);
        let json = backup_json(&backup).unwrap();
        let payload = json_payload(json.as_bytes()).unwrap();
        let decoded = Library::from_json(std::str::from_utf8(payload).unwrap()).unwrap();
        assert_eq!(merge(&mut current, decoded, Some(12)), Ok(1));
        assert_eq!(current.owner_id, Some(12));
        assert_eq!(current.entry(1).unwrap().notes, "local");
        assert!(current.entry(2).is_none());
        assert!(current.entry(3).is_some());
        assert!(current.is_removed(4));
    }

    #[test]
    fn rejects_foreign_owner_before_mutating_library() {
        let mut library = Library {
            owner_id: Some(1),
            ..Library::default()
        };
        let mut backup = Library {
            owner_id: Some(2),
            ..Library::default()
        };
        backup.stamp_removed(3);
        assert!(merge(&mut library, backup.clone(), None).is_err());
        assert!(!library.is_removed(3));
        library.owner_id = None;
        assert!(merge(&mut library, backup, Some(1)).is_err());
        assert_eq!(library.owner_id, None);
    }
}
