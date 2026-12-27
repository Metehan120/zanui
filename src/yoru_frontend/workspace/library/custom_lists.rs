use crate::yoru_frontend::i18n::tr;
use std::{cell::RefCell, collections::HashSet, rc::Rc};

use yoru::{
    NodeId, Ui,
    layout::StackLayout,
    utils::{Size, Vec2},
};
use zanui::backend::library::{CustomList, Entry, Library};

use super::{Screen as LibraryScreen, Shelf, caption, editor, entry_title, search::TitleQuery};
use crate::yoru_frontend::{
    Route, action,
    catalog::{styled_text_block, wrapped},
    modal::{self, Dialog},
    page, row, theme,
    workspace::{FIELD_WIDTH, LIBRARY_IO, storage_task},
};

const PICKER_LIMIT: usize = 20;

#[derive(Default)]
struct View {
    selected: Option<u64>,
    adding: bool,
    query: String,
    saving: bool,
}

fn boxed(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    let frame = ui.frame(page::inner(Size::Fill, Size::Auto));
    ui.child_of(frame, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto)
                .padding(page::GAP)
                .gap(6.0),
            body,
        );
    });
}

impl View {
    fn select(&mut self, id: Option<u64>) {
        self.selected = id;
        self.set_adding(false);
    }

    fn set_adding(&mut self, adding: bool) {
        self.adding = adding;
        self.query.clear();
    }
}

#[derive(Clone)]
struct Screen {
    parent: LibraryScreen,
    view: Rc<RefCell<View>>,
}

pub(super) fn open(ui: &mut Ui, parent: &LibraryScreen) {
    Screen {
        parent: parent.clone(),
        view: Default::default(),
    }
    .load(ui);
}

impl Screen {
    fn load(&self, ui: &mut Ui) {
        self.parent.show(
            ui,
            |ui| {
                self.parent.page_title(ui);
            },
            |ui, _| wrapped(ui, tr("cl_opening")),
        );
        let screen = self.clone();
        let shelf = self.parent.shelf;
        storage_task(
            &LIBRARY_IO,
            ui,
            &self.parent.cx,
            self.parent.area.root,
            move || shelf.load(),
            move |ui, result| match result {
                Ok(library) => screen.show(ui, library, ""),
                Err(error) => screen.parent.show(
                    ui,
                    |ui| {
                        screen.parent.page_title(ui);
                    },
                    |ui, _| {
                        wrapped(ui, &error);
                        row(ui, |ui| {
                            screen.back_button(ui);
                            let screen = screen.clone();
                            action(ui, tr("retry"), 82.0, move |ui| screen.load(ui));
                        });
                    },
                ),
            },
        );
    }

    fn back_button(&self, ui: &mut Ui) {
        let screen = self.clone();
        action(ui, tr("cl_all_titles"), 94.0, move |ui| {
            if !screen.view.borrow().saving {
                screen.parent.load(ui);
            }
        });
    }

    fn show(&self, ui: &mut Ui, library: Library, notice: &str) {
        let library = Rc::new(library);
        let index = {
            let mut view = self.view.borrow_mut();
            library
                .custom_lists
                .iter()
                .position(|list| Some(list.id) == view.selected)
                .or_else(|| {
                    view.select(library.custom_lists.first().map(|list| list.id));
                    view.selected.map(|_| 0)
                })
        };
        let shown = library.clone();
        let head = |ui: &mut Ui| {
            self.parent.page_title(ui);
            let view = self.view.clone();
            self.parent
                .list_tabs(ui, &shown, move || view.borrow().saving);
        };
        self.parent.show(ui, head, |ui, _| {
            styled_text_block(ui, tr("collection_my_lists"), page::HEADING, |text| {
                text.bold()
            });
            caption(ui, tr("cl_organize"));
            let screen = self.clone();
            action(ui, tr("new_list"), 94.0, move |ui| {
                screen.name_dialog(ui, None)
            });
            let status = editor::status_slot(ui);
            if !notice.is_empty() {
                editor::message(ui, status, notice);
            }
            let Some(index) = index else {
                boxed(ui, |ui| wrapped(ui, tr("cl_first_list")));
                return;
            };
            let selector = theme::dropdown(
                library.custom_lists.iter().map(|list| list.name.as_str()),
                FIELD_WIDTH,
            )
            .selected(index)
            .build(ui);
            // The dropdown popup is outside the page tree; don't open it while
            // a save can replace its trigger.
            if let Some(mut frame) = ui.frame_mut(selector.root) {
                let view = self.view.clone();
                let selector = selector.clone();
                frame.set_on_click(move |ui, _| {
                    if !view.borrow().saving {
                        selector.open(ui);
                    }
                });
            }
            let content = editor::status_slot(ui);
            self.contents(ui, content, status, &library);
            let screen = self.clone();
            selector.set_on_change(move |ui, index| {
                screen
                    .view
                    .borrow_mut()
                    .select(Some(library.custom_lists[index].id));
                screen.contents(ui, content, status, &library);
            });
        });
    }

    fn contents(&self, ui: &mut Ui, root: NodeId, status: NodeId, library: &Rc<Library>) {
        let view = self.view.borrow();
        let Some(list) = active_list(library, view.selected) else {
            return;
        };
        let adding = view.adding;
        let query = view.query.clone();
        drop(view);

        ui.clear_children(root);
        ui.child_of(root, |ui| {
            boxed(ui, |ui| {
                styled_text_block(ui, &list.name, 19.0, |text| text.bold());
                let count = list.media_ids.len();
                caption(
                    ui,
                    &tr(if count == 1 {
                        "cl_count_one"
                    } else {
                        "cl_count_other"
                    })
                    .replace("{count}", &count.to_string()),
                );
                row(ui, |ui| {
                    let screen = self.clone();
                    let snapshot = library.clone();
                    let title = if adding { tr("done") } else { tr("add_titles") };
                    action(ui, title, 96.0, move |ui| {
                        screen.view.borrow_mut().set_adding(!adding);
                        screen.contents(ui, root, status, &snapshot);
                    });
                    if !adding {
                        let screen = self.clone();
                        let name = list.name.clone();
                        let id = list.id;
                        action(ui, tr("presets_rename"), 86.0, move |ui| {
                            screen.name_dialog(ui, Some((id, &name)))
                        });
                        let screen = self.clone();
                        let name = list.name.clone();
                        action(ui, tr("delete_list"), 106.0, move |ui| {
                            screen.delete_dialog(ui, id, &name)
                        });
                    }
                });
                let field = adding.then(|| {
                    let field = theme::input(FIELD_WIDTH)
                        .placeholder(tr("cl_search_placeholder"))
                        .build(ui);
                    field.set_text(ui, &query);
                    field
                });
                let results = editor::status_slot(ui);
                self.titles(ui, results, status, library);
                if let Some(field) = field {
                    let screen = self.clone();
                    let library = library.clone();
                    field.set_on_change(move |ui, text| {
                        screen.view.borrow_mut().query = text.to_owned();
                        screen.titles(ui, results, status, &library);
                    });
                }
            });
        });
    }

    fn titles(&self, ui: &mut Ui, root: NodeId, status: NodeId, library: &Library) {
        let view = self.view.borrow();
        let Some(list) = active_list(library, view.selected) else {
            return;
        };
        let adding = view.adding;
        let mut entries = matching_titles(library, list, adding, &view.query).peekable();
        drop(view);

        ui.clear_children(root);
        ui.child_of(root, |ui| {
            if entries.peek().is_none() {
                wrapped(
                    ui,
                    if adding {
                        tr("cl_no_matches")
                    } else {
                        tr("cl_empty_list")
                    },
                );
            }
            let limit = if adding { PICKER_LIMIT } else { usize::MAX };
            for entry in entries.by_ref().take(limit) {
                self.title_row(ui, entry, list.id, adding, status);
            }
            if entries.next().is_some() {
                caption(ui, tr("showing_the_first_20_matches_search_to"));
            }
        });
    }

    fn title_row(&self, ui: &mut Ui, entry: &Entry, list: u64, adding: bool, status: NodeId) {
        let cx = &self.parent.cx;
        let language = cx.settings.borrow().title_language;
        boxed(ui, |ui| {
            styled_text_block(ui, entry_title(entry, language), 15.0, |text| text.bold());
            caption(
                ui,
                if entry.is_manga() {
                    tr("manga")
                } else {
                    tr("anime")
                },
            );
            row(ui, |ui| {
                let media = entry.media_id;
                let shelf = self.parent.shelf;
                self.parent
                    .link(ui, tr("details"), move || shelf.title_route(media));
                if shelf == Shelf::Manual {
                    let screen = self.clone();
                    let entry = entry.clone();
                    let manga = entry.is_manga();
                    action(ui, tr("edit"), 60.0, move |ui| {
                        screen.edit_manual(ui, &entry)
                    });
                    if manga {
                        self.parent
                            .link(ui, tr("read_manga"), move || Route::ManualReader(media));
                    }
                }
                let screen = self.clone();
                let label = if adding {
                    tr("add_to_list")
                } else {
                    tr("remove_from_list")
                };
                action(ui, label, 140.0, move |ui| {
                    screen.save(
                        ui,
                        status,
                        None,
                        Edit::Membership {
                            list,
                            media,
                            add: adding,
                        },
                    );
                });
            });
        });
    }

    fn edit_manual(&self, ui: &mut Ui, entry: &Entry) {
        if self.view.borrow().saving {
            return;
        }
        let screen = self.clone();
        editor::Editor {
            cx: self.parent.cx.clone(),
            shelf: Shelf::Manual,
            saved: Rc::new(move |ui, library, notice| {
                let area = screen.parent.area;
                let position = area.scroll(ui);
                screen.show(ui, library, notice);
                area.scroll_to(ui, position);
            }),
        }
        .open(ui, None, entry);
    }

    fn name_dialog(&self, ui: &mut Ui, target: Option<(u64, &str)>) {
        if self.view.borrow().saving {
            return;
        }
        let cx = &self.parent.cx;
        let (id, name) = target.map_or((None, ""), |(id, name)| (Some(id), name));
        let title = if id.is_some() {
            tr("rename_list")
        } else {
            tr("new_list")
        };
        let dialog = cx.modals.show(ui, None, title, 250.0);
        dialog.body.add(ui, |ui| {
            let field = theme::input(dialog.field_width)
                .placeholder(tr("list_name"))
                .build(ui);
            field.set_text(ui, name);
            field.focus(ui);
            ui.child_of(dialog.footer, |ui| {
                let notice = editor::status_slot(ui);
                let submit = {
                    let screen = self.clone();
                    let dialog = dialog.clone();
                    move |ui: &mut Ui, name: &str| {
                        let name = name.trim();
                        if name.chars().count() > 80 {
                            if !dialog.busy.get() {
                                editor::message(ui, notice, tr("cl_name_too_long"));
                            }
                            return;
                        }
                        screen.save(ui, notice, Some(&dialog), Edit::Name(id, name.to_owned()));
                    }
                };
                field.set_on_submit(submit.clone());
                row(ui, |ui| {
                    modal::primary(
                        if id.is_some() {
                            tr("save_name")
                        } else {
                            tr("create_list")
                        },
                        112.0,
                    )
                    .on_click(move |ui| submit(ui, &field.text()))
                    .build(ui);
                    let host = cx.modals.clone();
                    action(ui, tr("cancel"), 82.0, move |ui| host.cancel(ui));
                });
            });
        });
    }

    fn delete_dialog(&self, ui: &mut Ui, id: u64, name: &str) {
        if self.view.borrow().saving {
            return;
        }
        let cx = &self.parent.cx;
        let dialog = cx
            .modals
            .show(ui, None, tr("custom_lists_delete_list"), 255.0);
        dialog.body.add(ui, |ui| {
            wrapped(ui, &tr("cl_delete_body").replace("{name}", &name));
        });
        ui.child_of(dialog.footer, |ui| {
            let notice = editor::status_slot(ui);
            row(ui, |ui| {
                let screen = self.clone();
                let dialog = dialog.clone();
                modal::danger(tr("custom_lists_delete_list_2"), 104.0)
                    .on_click(move |ui| screen.save(ui, notice, Some(&dialog), Edit::Delete(id)))
                    .build(ui);
                let host = cx.modals.clone();
                action(ui, tr("keep_list"), 92.0, move |ui| host.cancel(ui));
            });
        });
    }

    fn save(&self, ui: &mut Ui, notice: NodeId, dialog: Option<&Dialog>, edit: Edit) {
        if std::mem::replace(&mut self.view.borrow_mut().saving, true) {
            return;
        }
        if let Some(dialog) = dialog {
            dialog.busy.set(true);
        }
        editor::message(ui, notice, tr("lib_saving"));
        let dialog = dialog.cloned();
        let screen = self.clone();
        let shelf = self.parent.shelf;
        let success = edit.success();
        storage_task(
            &LIBRARY_IO,
            ui,
            &self.parent.cx,
            notice,
            move || shelf.update(|library| edit.apply(library)),
            move |ui, result| {
                screen.view.borrow_mut().saving = false;
                if let Some(dialog) = &dialog {
                    dialog.busy.set(false);
                }
                match result {
                    Ok((library, selected)) => {
                        if dialog.is_some() {
                            screen.parent.cx.modals.close(ui);
                        }
                        if let Some(id) = selected {
                            screen.view.borrow_mut().select(Some(id));
                        }
                        let area = screen.parent.area;
                        let position = area.scroll(ui);
                        screen.show(ui, library, success);
                        if dialog.is_none() {
                            area.scroll_to(ui, position);
                        }
                    }
                    Err(error) => {
                        editor::message(ui, notice, &error);
                        if dialog.is_none() {
                            screen.parent.area.scroll_to(ui, Vec2::ZERO);
                        }
                    }
                }
            },
        );
    }
}

fn active_list(library: &Library, id: Option<u64>) -> Option<&CustomList> {
    library.custom_lists.iter().find(|list| Some(list.id) == id)
}

fn matching_titles<'a>(
    library: &'a Library,
    list: &CustomList,
    adding: bool,
    query: &str,
) -> impl Iterator<Item = &'a Entry> + use<'a> {
    let members: HashSet<_> = list.media_ids.iter().copied().collect();
    let entries = library
        .entries
        .iter()
        .filter(|entry| members.contains(&entry.media_id) != adding);
    if adding {
        TitleQuery::new(query).ranked(entries)
    } else {
        entries.collect::<Vec<_>>()
    }
    .into_iter()
}

enum Edit {
    Name(Option<u64>, String),
    Delete(u64),
    Membership { list: u64, media: u32, add: bool },
}

impl Edit {
    fn success(&self) -> &'static str {
        match self {
            Self::Name(None, _) => tr("cl_created"),
            Self::Name(Some(_), _) => tr("cl_renamed"),
            Self::Delete(_) => tr("cl_deleted"),
            Self::Membership { add: true, .. } => tr("cl_title_added"),
            Self::Membership { add: false, .. } => tr("cl_title_removed"),
        }
    }

    fn apply(self, library: &mut Library) -> Result<(bool, Option<u64>), String> {
        match self {
            Self::Name(None, name) => library.create_custom_list(&name).map(|id| (true, Some(id))),
            Self::Name(Some(id), name) => library
                .rename_custom_list(id, &name)
                .map(|()| (true, Some(id))),
            Self::Delete(id) if library.remove_custom_list(id) => Ok((true, None)),
            Self::Delete(_) => Err(tr("cl_not_found").into()),
            Self::Membership { list, media, add } => {
                if active_list(library, Some(list)).is_none() {
                    return Err(tr("cl_not_found").into());
                }
                if add && library.entry(media).is_none() {
                    return Err(tr("cl_title_gone").into());
                }
                Ok((library.set_custom_list_membership(list, media, add), None))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::{
        cache::{AnimePage, MediaKind},
        library::SyncFields,
    };

    #[test]
    fn list_lifecycle_does_not_modify_catalog_titles_or_queue_sync() {
        let mut library = Library::default();
        let entry = library.add(&AnimePage {
            id: 42,
            ..Default::default()
        });
        entry.sync_fields = SyncFields::NONE;
        let revision = entry.revision;
        let (_, list) = Edit::Name(None, "  Weekend  ".into())
            .apply(&mut library)
            .unwrap();
        let list = list.unwrap();
        assert_eq!(active_list(&library, Some(list)).unwrap().name, "Weekend");
        assert!(
            Edit::Name(None, "weekend".into())
                .apply(&mut library)
                .is_err()
        );
        assert_eq!(
            Edit::Name(Some(list), "Queue".into()).apply(&mut library),
            Ok((true, Some(list)))
        );
        assert_eq!(active_list(&library, Some(list)).unwrap().name, "Queue");
        for (add, changed) in [(true, true), (true, false), (false, true), (true, true)] {
            assert_eq!(
                Edit::Membership {
                    list,
                    media: 42,
                    add
                }
                .apply(&mut library),
                Ok((changed, None))
            );
        }
        assert_eq!(active_list(&library, Some(list)).unwrap().media_ids, [42]);
        assert_eq!(Edit::Delete(list).apply(&mut library), Ok((true, None)));
        assert!(library.custom_lists.is_empty());
        let entry = library.entry(42).unwrap();
        assert_eq!(entry.revision, revision);
        assert!(!entry.pending_sync());
        assert!(
            Edit::Membership {
                list,
                media: 42,
                add: true
            }
            .apply(&mut library)
            .is_err()
        );
    }

    #[test]
    fn picker_excludes_members_and_ranks_aliases_and_typos() {
        let mut library = Library::default();
        library
            .add(&AnimePage {
                id: 7,
                title: "Neighbor".into(),
                ..Default::default()
            })
            .title_native = Some("となり".into());
        library.entry_mut(7).unwrap().title_romaji = Some("Tonari no Totoro".into());
        library.add(&AnimePage {
            id: 8,
            title: "となりの別の作品 (Tonrai)".into(),
            ..Default::default()
        });
        library.add(&AnimePage {
            id: 9,
            title: "Tonrai Stories".into(),
            ..Default::default()
        });
        let list = library.create_custom_list("Favorites").unwrap();
        assert!(library.set_custom_list_membership(list, 8, true));
        let list = active_list(&library, Some(list)).unwrap();
        let ids = |adding, query| {
            matching_titles(&library, list, adding, query)
                .map(|entry| entry.media_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(true, " となり "), [7]);
        assert_eq!(ids(true, "  TONRAI "), [9, 7]);
        assert_eq!(ids(false, "stale picker query"), [8]);
    }

    #[test]
    fn manual_titles_can_be_added_and_removed_without_leaving_the_library() {
        let mut library = Library::default();
        let media = library
            .add_manual("Local manga", MediaKind::Manga, None, None)
            .unwrap();
        let list = library.create_custom_list("To read").unwrap();
        assert!(
            Edit::Membership {
                list,
                media: 42,
                add: true
            }
            .apply(&mut library)
            .is_err()
        );
        let titles = |library: &Library, adding| {
            matching_titles(
                library,
                active_list(library, Some(list)).unwrap(),
                adding,
                " LOCAL ",
            )
            .map(|entry| entry.media_id)
            .collect::<Vec<_>>()
        };
        assert_eq!(titles(&library, true), [media]);
        assert_eq!(
            Edit::Membership {
                list,
                media,
                add: true
            }
            .apply(&mut library),
            Ok((true, None))
        );
        assert!(titles(&library, true).is_empty());
        assert_eq!(titles(&library, false), [media]);
        assert_eq!(
            Edit::Membership {
                list,
                media,
                add: false
            }
            .apply(&mut library),
            Ok((true, None))
        );
        assert_eq!(titles(&library, true), [media]);
        assert!(!library.entry(media).unwrap().pending_sync());
    }
}
