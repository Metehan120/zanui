//! Library actions of a title card, which has no library controls of its own.

use std::{cell::Cell, rc::Rc};

use yoru::{NodeId, Ui};
use zanui::backend::{cache::AnimePage, library::Entry};

use super::{ProgressStep, Shelf, editor::Editor};
use crate::yoru_frontend::{
    Context,
    i18n::tr,
    workspace::{LIBRARY_IO, storage_task},
};

thread_local! {
    static EDITS: Cell<u64> = const { Cell::new(0) };
}

/// Counts the edits made from cards, so that a page showing the library can follow them.
pub(in crate::yoru_frontend) fn edits() -> u64 {
    EDITS.get()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::yoru_frontend) enum CardAction {
    Add { local_only: bool },
    Edit,
    Favorite,
    ToggleSync,
    Remove,
}

/// What a card's menu offers for a title that is in the library as `entry`, or not in it.
pub(in crate::yoru_frontend) fn actions(
    entry: Option<&Entry>,
    add_local_only: Option<bool>,
) -> Vec<(&'static str, CardAction)> {
    let Some(entry) = entry else {
        return match add_local_only {
            Some(local_only) => vec![(tr("add_to_library"), CardAction::Add { local_only })],
            None => vec![
                (tr("add_with_sync"), CardAction::Add { local_only: false }),
                (tr("add_without_sync"), CardAction::Add { local_only: true }),
            ],
        };
    };
    let favorite = if entry.favorite {
        tr("unfavorite")
    } else {
        tr("favorite")
    };
    let sync = if entry.sync_disabled {
        tr("include_in_sync")
    } else {
        tr("exclude_from_sync")
    };
    vec![
        (tr("edit_library_entry"), CardAction::Edit),
        (favorite, CardAction::Favorite),
        (sync, CardAction::ToggleSync),
        (tr("remove_from_library"), CardAction::Remove),
    ]
}

/// Looks a title up in the library. `None` also stands for a library that can't be read, which
/// only the actions that need it have to report.
pub(in crate::yoru_frontend) fn lookup(
    ui: &mut Ui,
    cx: &Context,
    scope: NodeId,
    id: u32,
    done: impl FnOnce(&mut Ui, Result<Option<Entry>, String>) + 'static,
) {
    storage_task(
        &LIBRARY_IO,
        ui,
        cx,
        scope,
        move || Ok(Shelf::Catalog.load()?.entry(id).cloned()),
        done,
    );
}

pub(in crate::yoru_frontend) fn run(
    ui: &mut Ui,
    cx: &Context,
    scope: NodeId,
    page: &AnimePage,
    entry: Option<&Entry>,
    action: CardAction,
) {
    let editor = |cx: &Context| {
        let notifications = cx.notifications.clone();
        Editor {
            cx: cx.clone(),
            shelf: Shelf::Catalog,
            saved: Rc::new(move |ui, _, message| {
                EDITS.set(EDITS.get() + 1);
                notifications.push(ui, tr("my_library"), message);
            }),
        }
    };
    match (action, entry) {
        (CardAction::Edit, Some(entry)) => return editor(cx).open(ui, None, entry),
        (CardAction::Remove, Some(entry)) => return editor(cx).confirm_removal(ui, None, entry),
        _ => {}
    }
    let Ok(id) = u32::try_from(page.id) else {
        return;
    };
    let page = page.clone();
    let notifications = cx.notifications.clone();
    storage_task(
        &LIBRARY_IO,
        ui,
        cx,
        scope,
        move || {
            Shelf::Catalog
                .change(|library| {
                    if let CardAction::Add { local_only } = action {
                        if library.entry(id).is_some() {
                            return Ok(false);
                        }
                        library.add(&page).set_sync_disabled(local_only);
                        return Ok(true);
                    }
                    let entry = library.entry_mut(id).ok_or(tr("lib_title_missing"))?;
                    match action {
                        CardAction::Favorite => entry.favorite = !entry.favorite,
                        CardAction::ToggleSync => entry.set_sync_disabled(!entry.sync_disabled),
                        _ => return Ok(false),
                    }
                    Ok(true)
                })
                .map(|_| ())
        },
        move |ui, result| {
            let message = match result {
                Ok(()) => {
                    EDITS.set(EDITS.get() + 1);
                    if matches!(action, CardAction::Add { .. }) {
                        tr("lib_title_added").to_owned()
                    } else {
                        tr("editor_changes_saved").to_owned()
                    }
                }
                Err(error) => error,
            };
            notifications.push(ui, tr("my_library"), message);
        },
    );
}

/// Logs one episode or chapter more or less, for a caller that queues the write itself.
pub(in crate::yoru_frontend) fn step_progress(
    id: u32,
    step: ProgressStep,
) -> Result<zanui::backend::library::Library, String> {
    Shelf::Catalog.change(|library| step.apply(library, id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_follows_the_library_state_of_the_title() {
        let kinds = |entry, mode| -> Vec<CardAction> {
            actions(entry, mode).into_iter().map(|(_, a)| a).collect()
        };
        let [synced, local] = [false, true].map(|local_only| CardAction::Add { local_only });
        assert_eq!(kinds(None, Some(true)), [local]);
        assert_eq!(kinds(None, None), [synced, local]);

        let mut entry = Entry::from_page(&AnimePage {
            id: 42,
            ..Default::default()
        });
        assert_eq!(
            kinds(Some(&entry), None),
            [
                CardAction::Edit,
                CardAction::Favorite,
                CardAction::ToggleSync,
                CardAction::Remove
            ]
        );
        let before = actions(Some(&entry), None);
        entry.favorite = !entry.favorite;
        entry.sync_disabled = !entry.sync_disabled;
        let after = actions(Some(&entry), None);
        assert_ne!(before[1].0, after[1].0);
        assert_ne!(before[2].0, after[2].0);
    }
}
