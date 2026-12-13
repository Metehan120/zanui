use crate::yoru_frontend::theme;
mod editor;

use crate::yoru_frontend::action_button;

use super::{
    Context, FIELD_WIDTH, LIBRARY_IO, Route, action, column, heading, input, label, row, screen,
    storage_task,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use yoru::{
    NodeId, Ui,
    layout::{GridLayout, StackLayout},
    raw_elements::frame::Frame,
    utils::{Color, Size},
    widgets::{Button, ScrollAreaHandle, Text},
};
use zanui::backend::{
    cache::{AnimePage, MediaKind, storage::now},
    library::{Entry, Library, LibraryStore, ListStatus, SyncFields},
    settings::{DefaultAddMode, TitleLanguage},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Shelf {
    Catalog,
    Manual,
}

impl Shelf {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Catalog => "Library",
            Self::Manual => "Manual Library",
        }
    }

    fn store(self) -> Result<LibraryStore, String> {
        match self {
            Self::Catalog => LibraryStore::open(),
            Self::Manual => LibraryStore::open_manual(),
        }
    }

    pub(super) fn load(self) -> Result<Library, String> {
        self.store()?.load()
    }

    fn change(
        self,
        edit: impl FnOnce(&mut Library) -> Result<bool, String>,
    ) -> Result<Library, String> {
        let store = self.store()?;
        let mut library = store.load()?;
        if edit(&mut library)? {
            store.save(&library)?;
        }
        Ok(library)
    }
}

#[derive(Default)]
struct Filters {
    query: String,
    kind: Option<MediaKind>,
    status: Option<ListStatus>,
    page: usize,
}

#[derive(Clone)]
struct Screen {
    cx: Context,
    area: ScrollAreaHandle,
    shelf: Shelf,
    filters: Rc<RefCell<Filters>>,
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, area: ScrollAreaHandle, shelf: Shelf) {
    Screen {
        cx: cx.clone(),
        area,
        shelf,
        filters: Default::default(),
    }
    .load(ui);
}

impl Screen {
    fn show(&self, ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
        screen(ui, self.area, self.shelf.title(), body);
    }

    fn load(&self, ui: &mut Ui) {
        self.show(ui, |ui| label(ui, "Opening your local library…"));
        let shelf = self.shelf;
        let screen = self.clone();
        storage_task(
            &LIBRARY_IO,
            ui,
            &self.cx,
            self.area.root,
            move || shelf.load(),
            move |ui, result| match result {
                Ok(library) => screen.list(ui, library, ""),
                Err(error) => screen.show(ui, |ui| {
                    label(ui, &error);
                    label(ui, "No changes were made to your library.");
                    let screen = screen.clone();
                    action(ui, "Retry", 90.0, move |ui| screen.load(ui));
                }),
            },
        );
    }

    fn list(&self, ui: &mut Ui, library: Library, notice: &str) {
        let language = self.cx.settings.borrow().title_language;
        let mut entries = library.entries;
        entries.sort_by_cached_key(|entry| {
            (entry_title(entry, language).to_lowercase(), entry.media_id)
        });
        let entries = Rc::new(entries);
        self.show(ui, |ui| {
            caption(
                ui,
                match self.shelf {
                    Shelf::Catalog => "Your anime and manga collection, at your own pace.",
                    Shelf::Manual => {
                        "Track anime and manga locally, without linking to the catalog."
                    }
                },
            );
            if !notice.is_empty() {
                label(ui, notice);
            }
            row(ui, |ui| {
                let screen = self.clone();
                action(ui, "Reload", 90.0, move |ui| screen.load(ui));
                if self.shelf == Shelf::Manual {
                    let screen = self.clone();
                    action(ui, "Add manual title", 154.0, move |ui| screen.create(ui));
                } else {
                    let cx = self.cx.clone();
                    action(ui, "Discover titles", 138.0, move |ui| {
                        cx.navigate(ui, Route::Discover)
                    });
                }
            });
            if entries.is_empty() {
                panel(ui, |ui| {
                    heading(ui, "A new collection starts here");
                    caption(
                        ui,
                        if self.shelf == Shelf::Manual {
                            "Add an anime or manga to start tracking it locally."
                        } else {
                            "Open an anime or manga and add it from its detail page."
                        },
                    );
                });
                return;
            }

            let (mut query, mut kinds, mut statuses) = (None, None, None);
            panel(ui, |ui| {
                let filter = self.filters.borrow();
                let field = theme::input(FIELD_WIDTH)
                    .placeholder("Search your library by title")
                    .build(ui);
                field.set_text(ui, &filter.query);
                query = Some(field);
                row(ui, |ui| {
                    let kind_index = match filter.kind {
                        Some(MediaKind::Anime) => 1,
                        Some(MediaKind::Manga) => 2,
                        _ => 0,
                    };
                    kinds = Some(
                        theme::dropdown(["All media", "Anime", "Manga"], 124.0)
                            .selected(kind_index)
                            .build(ui),
                    );
                    let status_index = ListStatus::ALL
                        .iter()
                        .position(|&status| Some(status) == filter.status);
                    statuses = Some(
                        theme::dropdown(
                            std::iter::once("All statuses")
                                .chain(ListStatus::ALL.map(ListStatus::label)),
                            136.0,
                        )
                        .selected(status_index.map_or(0, |i| i + 1))
                        .build(ui),
                    );
                });
            });
            let results = ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto).gap(12.0),
                |_| {},
            );
            let screen = self.clone();
            let list = entries.clone();
            query.unwrap().set_on_change(move |ui, text| {
                screen.filters.borrow_mut().query = text.to_owned();
                screen.filter_changed(ui, results, &list, language);
            });
            let screen = self.clone();
            let list = entries.clone();
            kinds.unwrap().set_on_change(move |ui, index| {
                screen.filters.borrow_mut().kind =
                    [None, Some(MediaKind::Anime), Some(MediaKind::Manga)][index];
                screen.filter_changed(ui, results, &list, language);
            });
            let screen = self.clone();
            let list = entries.clone();
            statuses.unwrap().set_on_change(move |ui, index| {
                screen.filters.borrow_mut().status =
                    index.checked_sub(1).map(|i| ListStatus::ALL[i]);
                screen.filter_changed(ui, results, &list, language);
            });
            self.results(ui, results, &entries, language);
        });
    }

    fn filter_changed(
        &self,
        ui: &mut Ui,
        parent: NodeId,
        entries: &Rc<Vec<Entry>>,
        language: TitleLanguage,
    ) {
        self.filters.borrow_mut().page = 0;
        self.results(ui, parent, entries, language);
    }

    fn results(
        &self,
        ui: &mut Ui,
        parent: NodeId,
        entries: &Rc<Vec<Entry>>,
        language: TitleLanguage,
    ) {
        const PAGE_SIZE: usize = 12;
        let (matching, page, pages) = {
            let mut filters = self.filters.borrow_mut();
            let query = filters.query.trim().to_lowercase();
            let matching: Vec<_> = entries
                .iter()
                .filter(|entry| {
                    filters.kind.is_none_or(|kind| kind == entry.media_kind)
                        && filters.status.is_none_or(|status| status == entry.status)
                        && (query.is_empty()
                            || [
                                Some(entry.title.as_str()),
                                entry.title_english.as_deref(),
                                entry.title_romaji.as_deref(),
                                entry.title_native.as_deref(),
                            ]
                            .into_iter()
                            .flatten()
                            .any(|title| title.to_lowercase().contains(&query)))
                })
                .collect();
            let pages = matching.len().div_ceil(PAGE_SIZE);
            filters.page = filters.page.min(pages.saturating_sub(1));
            (matching, filters.page, pages)
        };
        ui.clear_children(parent);
        ui.child_of(parent, |ui| {
            if matching.is_empty() {
                panel(ui, |ui| {
                    heading(ui, "No titles match these filters");
                    caption(ui, "Try another title, media type, or status.");
                });
                return;
            }
            caption(
                ui,
                &format!(
                    "{} of {} titles · Page {} of {pages}",
                    matching.len(),
                    entries.len(),
                    page + 1
                ),
            );
            if pages > 1 {
                row(ui, |ui| {
                    for (target, title) in [
                        (page.checked_sub(1), "Previous"),
                        ((page + 1 < pages).then_some(page + 1), "Next"),
                    ] {
                        if let Some(target) = target {
                            let screen = self.clone();
                            let entries = entries.clone();
                            action(ui, title, 94.0, move |ui| {
                                screen.filters.borrow_mut().page = target;
                                screen.area.scroll_to(ui, yoru::utils::Vec2::ZERO);
                                screen.results(ui, parent, &entries, language);
                            });
                        }
                    }
                });
            }
            ui.grid(
                GridLayout::new(Size::Fill, Size::Auto)
                    .min_cell(320.0)
                    .gap(12.0),
                |ui| {
                    for entry in matching.into_iter().skip(page * PAGE_SIZE).take(PAGE_SIZE) {
                        self.card(ui, entry, language);
                    }
                },
            );
        });
    }

    fn card(&self, ui: &mut Ui, entry: &Entry, language: TitleLanguage) {
        panel(ui, |ui| {
            let color = status_color(entry.status);
            row(ui, |ui| {
                let manga = entry.is_manga();
                if self.shelf == Shelf::Catalog {
                    if entry.image.starts_with("https://") {
                        self.cx.artwork(ui, &entry.image, 64.0, 90.0);
                    } else {
                        let cover = Frame::new(Size::Px(64.0), Size::Px(90.0), theme::rail());
                        ui.frame(cover.radius(7).border(1.0, theme::border()));
                    }
                }
                column(ui, |ui| {
                    caption(ui, if manga { "MANGA" } else { "ANIME" });
                    theme::text(entry_title(entry, language))
                        .font_size(17.0)
                        .bold()
                        .height(Size::Px(42.0))
                        .build(ui);
                    theme::text(entry.status.label_for(entry.media_kind))
                        .font_size(13.0)
                        .bold()
                        .color(color)
                        .build(ui);
                });
            });
            let total = entry.progress_total().filter(|&total| total > 0);
            let mut progress = format!("{} {}", count(entry.progress, total), progress_unit(entry));
            if entry.is_manga() && (entry.volume_progress > 0 || entry.volumes.is_some()) {
                progress.push_str(&format!(
                    " · {} volumes read",
                    count(entry.volume_progress, entry.volumes)
                ));
            }
            caption(ui, &progress);
            if let Some(total) = total {
                indicator(ui, entry.progress as f32 / total as f32, color);
            }
            let mut badges = vec![if (0.0 < entry.score) && (entry.score <= 10.0) {
                format!("{:.1} / 10", entry.score)
            } else {
                "Unrated".into()
            }];
            if entry.favorite {
                badges.push("Favorite".into());
            }
            if self.shelf == Shelf::Catalog && entry.sync_disabled {
                badges.push("Local only".into());
            } else if entry.pending_sync() {
                badges.push("Pending sync".into());
            }
            caption(ui, &badges.join(" · "));
            row(ui, |ui| {
                let id = entry.media_id;
                let shelf = self.shelf;
                if shelf == Shelf::Catalog {
                    self.link(ui, "Details", move || Route::Detail(id));
                }
                let editor = editor::Editor {
                    cx: self.cx.clone(),
                    shelf,
                    saved: Rc::new({
                        let screen = self.clone();
                        move |ui, library, notice| {
                            let position = screen.area.scroll(ui);
                            screen.list(ui, library, notice);
                            screen.area.scroll_to(ui, position);
                        }
                    }),
                };
                edit_button(ui, editor, entry, "Edit", 66.0);
                if entry.is_manga() {
                    self.link(ui, "Read", move || match shelf {
                        Shelf::Catalog => Route::Reader(id),
                        Shelf::Manual => Route::ManualReader(id),
                    });
                }
            });
        });
    }

    fn link(&self, ui: &mut Ui, title: &str, route: impl Fn() -> Route + 'static) {
        let cx = self.cx.clone();
        action(ui, title, 74.0, move |ui| cx.navigate(ui, route()));
    }

    fn create(&self, ui: &mut Ui) {
        self.show(ui, |ui| {
            heading(ui, "New manual title");
            let name = input(ui, "Title", "", false);
            label(ui, "Media type");
            let kind = theme::dropdown(["Anime", "Manga"], FIELD_WIDTH)
                .selected(0)
                .build(ui);
            let total = input(ui, "Total episodes or chapters (optional)", "", false);
            let volumes = input(ui, "Total volumes (manga only, optional)", "", false);
            let notice = theme::text("").build(ui);
            let busy = Rc::new(Cell::new(false));
            row(ui, |ui| {
                let screen = self.clone();
                let busy_save = busy.clone();
                action(ui, "Add title", 100.0, move |ui| {
                    if busy_save.get() {
                        return;
                    }
                    let title = name.text();
                    let kind = if kind.selected() == Some(1) {
                        MediaKind::Manga
                    } else {
                        MediaKind::Anime
                    };
                    let totals = optional_total(&total.text(), "Episode or chapter total")
                        .and_then(|total| {
                            Ok((total, optional_total(&volumes.text(), "Volume total")?))
                        });
                    match totals {
                        Ok((total, volumes)) => {
                            screen.change(ui, notice, &busy_save, "Title added.", move |library| {
                                library
                                    .add_manual(&title, kind, total, volumes)
                                    .map(|_| true)
                            })
                        }
                        Err(error) => Text::set_text(ui, notice, &error),
                    }
                });
                self.back(ui, busy);
            });
        });
    }

    fn back(&self, ui: &mut Ui, busy: Rc<Cell<bool>>) {
        let screen = self.clone();
        action(ui, "Back to list", 115.0, move |ui| {
            if !busy.get() {
                screen.load(ui);
            }
        });
    }

    fn change(
        &self,
        ui: &mut Ui,
        notice: NodeId,
        busy: &Rc<Cell<bool>>,
        message: &'static str,
        edit: impl FnOnce(&mut Library) -> Result<bool, String> + Send + 'static,
    ) {
        if busy.replace(true) {
            return;
        }
        Text::set_text(ui, notice, "Saving…");
        let screen = self.clone();
        let shelf = self.shelf;
        let busy = busy.clone();
        storage_task(
            &LIBRARY_IO,
            ui,
            &self.cx,
            notice,
            move || shelf.change(edit),
            move |ui, result| {
                busy.set(false);
                match result {
                    Ok(library) => screen.list(ui, library, message),
                    Err(error) => Text::set_text(ui, notice, &error),
                }
            },
        );
    }
}

pub(super) fn panel(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    let surface = ui.frame(
        Frame::new(Size::Fill, Size::Auto, theme::surface())
            .radius(10)
            .border(1.0, theme::border()),
    );
    ui.child_of(surface, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto)
                .padding(12.0)
                .gap(6.0),
            body,
        );
    });
}

pub(super) fn caption(ui: &mut Ui, text: &str) {
    theme::text(text)
        .font_size(12.0)
        .color(theme::muted())
        .build(ui);
}

pub(super) fn status_color(status: ListStatus) -> Color {
    match status {
        ListStatus::Watching | ListStatus::Repeating => theme::accent(),
        ListStatus::Completed => theme::gold(),
        _ => theme::muted(),
    }
}

pub(super) fn indicator(ui: &mut Ui, fraction: f32, color: Color) {
    let height = Size::Px(5.0);
    let track = ui.frame(Frame::new(Size::Fill, height, theme::border()).radius(3));
    if fraction > 0.0 {
        ui.child_of(track, |ui| {
            ui.frame(Frame::new(Size::Percent(100.0 * fraction.min(1.0)), height, color).radius(3));
        });
    }
}

fn edit_button(ui: &mut Ui, editor: editor::Editor, entry: &Entry, title: &str, width: f32) {
    let entry = entry.clone();
    let button = action_button(title, width).build(ui);
    button.set_on_click(ui, move |ui| {
        let anchor = ui.frame_mut(button.root).map(|frame| frame.geometry.area());
        editor.open(ui, anchor, &entry);
    });
}

fn detail_edit(ui: &mut Ui, cx: &Context, controls: NodeId, page: &Rc<AnimePage>, entry: &Entry) {
    let id = entry.media_id;
    let view = cx.clone();
    let page = page.clone();
    label(ui, "In your library");
    edit_button(
        ui,
        editor::Editor {
            cx: cx.clone(),
            shelf: Shelf::Catalog,
            saved: Rc::new(move |ui, _, _| {
                if ui.root_of(controls).is_some() {
                    check_detail(ui, &view, controls, page.clone(), id);
                }
            }),
        },
        entry,
        "Edit library entry",
        150.0,
    );
}

fn entry_title(entry: &Entry, language: TitleLanguage) -> &str {
    if entry.is_manual() && !entry.title.trim().is_empty() {
        return &entry.title;
    }
    language.select(
        &entry.title,
        entry.title_english.as_deref(),
        entry.title_romaji.as_deref(),
        entry.title_native.as_deref(),
    )
}

fn progress_unit(entry: &Entry) -> &'static str {
    if entry.is_manga() {
        "chapters"
    } else {
        "episodes"
    }
}

fn count(value: u32, total: Option<u32>) -> String {
    total.map_or_else(|| value.to_string(), |total| format!("{value}/{total}"))
}

fn total_text(total: Option<u32>) -> String {
    total.map(|n| n.to_string()).unwrap_or_default()
}

fn optional_total(input: &str, label: &str) -> Result<Option<i32>, String> {
    let input = input.trim();
    if input.is_empty() {
        return Ok(None);
    }
    input
        .parse::<i32>()
        .ok()
        .filter(|&n| n > 0)
        .map(Some)
        .ok_or_else(|| format!("{label} must be a positive whole number or blank"))
}

fn progress_value(input: &str, total: Option<u32>, label: &str) -> Result<u32, String> {
    let max = total.unwrap_or(i32::MAX as u32).min(i32::MAX as u32);
    input
        .trim()
        .parse()
        .ok()
        .filter(|&n| n <= max)
        .ok_or_else(|| format!("{label} must be a whole number from 0 to {max}"))
}

fn check_current(library: &Library, original: &Entry) -> Result<(), String> {
    let current = library
        .entry(original.media_id)
        .ok_or("This title is no longer in the library")?;
    // Favorite and manual metadata are local-only and can change without a sync revision.
    if current.revision != original.revision
        || current.title != original.title
        || current.media_kind != original.media_kind
        || current.progress_total() != original.progress_total()
        || current.volumes != original.volumes
        || current.status != original.status
        || current.progress != original.progress
        || current.volume_progress != original.volume_progress
        || current.score != original.score
        || current.notes != original.notes
        || current.favorite != original.favorite
        || current.sync_disabled != original.sync_disabled
    {
        return Err(
            "This title changed since you opened it. Return to the list and reopen it.".into(),
        );
    }
    Ok(())
}

fn edit_entry(library: &mut Library, original: &Entry, edited: Entry) -> Result<bool, String> {
    check_current(library, original)?;
    let entry = library
        .entry_mut(original.media_id)
        .ok_or("This title is no longer in the library")?;
    let mut fields = SyncFields::NONE;
    for (changed, field) in [
        (entry.status != edited.status, SyncFields::STATUS),
        (entry.progress != edited.progress, SyncFields::PROGRESS),
        (
            entry.volume_progress != edited.volume_progress,
            SyncFields::VOLUME_PROGRESS,
        ),
        (entry.score != edited.score, SyncFields::SCORE),
        (entry.notes != edited.notes, SyncFields::NOTES),
    ] {
        if changed {
            fields |= field;
        }
    }
    let local_change = entry.favorite != edited.favorite
        || entry.sync_disabled != edited.sync_disabled
        || entry.title != edited.title
        || entry.progress_total() != edited.progress_total()
        || entry.volumes != edited.volumes;
    if edited.progress > entry.progress || edited.volume_progress > entry.volume_progress {
        entry.last_watched_at = Some(now());
    }
    if entry.is_manual() {
        entry.title = edited.title;
        entry.episodes = edited.episodes;
        entry.chapters = edited.chapters;
        entry.volumes = edited.volumes;
    }
    entry.status = edited.status;
    entry.progress = edited.progress;
    entry.volume_progress = edited.volume_progress;
    entry.score = edited.score;
    entry.notes = edited.notes;
    entry.favorite = edited.favorite;
    entry.set_sync_disabled(edited.sync_disabled);
    entry.mark_dirty(fields);
    Ok(local_change || !fields.is_empty())
}

pub(super) fn mount_detail_add(ui: &mut Ui, cx: &Context, parent: NodeId, page: &AnimePage) {
    let Ok(id) = u32::try_from(page.id) else {
        return;
    };
    if id == 0 || id > i32::MAX as u32 {
        return;
    }
    let mut controls = None;
    ui.child_of(parent, |ui| {
        controls = Some(ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(6.0),
            |ui| {
                label(ui, "Checking your library…");
            },
        ));
    });
    let controls = controls.unwrap();
    let cx = cx.clone();
    let page = Rc::new(page.clone());
    check_detail(ui, &cx, controls, page, id);
}

fn check_detail(ui: &mut Ui, cx: &Context, controls: NodeId, page: Rc<AnimePage>, id: u32) {
    let callback_cx = cx.clone();
    storage_task(
        &LIBRARY_IO,
        ui,
        cx,
        controls,
        move || Ok(Shelf::Catalog.load()?.entry(id).cloned()),
        move |ui, result| {
            ui.clear_children(controls);
            ui.child_of(controls, |ui| match result {
                Ok(Some(entry)) => detail_edit(ui, &callback_cx, controls, &page, &entry),
                Ok(None) => {
                    let mode = callback_cx.settings.borrow().default_add_mode;
                    let busy = Rc::new(Cell::new(false));
                    let notice = ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |_| {});
                    row(ui, |ui| {
                        for (title, local_only) in
                            [("Add (queue sync)", false), ("Add without sync", true)]
                        {
                            if mode.without_sync().is_some_and(|value| value != local_only) {
                                continue;
                            }
                            let cx = callback_cx.clone();
                            let page = page.clone();
                            let busy = busy.clone();
                            let button = Button::new(
                                if mode.without_sync().is_some() {
                                    "Add to my library"
                                } else {
                                    title
                                },
                                152.0,
                                34.0,
                            );
                            let button = if !local_only || mode == DefaultAddMode::WithoutSync {
                                button.style(super::super::modal::primary_style())
                            } else {
                                button.style(theme::button())
                            };
                            button
                                .on_click(move |ui| {
                                    if busy.replace(true) {
                                        return;
                                    }
                                    ui.clear_children(notice);
                                    ui.child_of(notice, |ui| label(ui, "Saving…"));
                                    let entry_page = (*page).clone();
                                    let view = cx.clone();
                                    let page = page.clone();
                                    let busy = busy.clone();
                                    storage_task(
                                        &LIBRARY_IO,
                                        ui,
                                        &cx,
                                        controls,
                                        move || {
                                            Shelf::Catalog
                                                .change(|library| {
                                                    if library.entry(id).is_some() {
                                                        return Ok(false);
                                                    }
                                                    library
                                                        .add(&entry_page)
                                                        .set_sync_disabled(local_only);
                                                    Ok(true)
                                                })
                                                .map(|_| ())
                                        },
                                        move |ui, result| {
                                            busy.set(false);
                                            match result {
                                                Ok(()) => {
                                                    check_detail(ui, &view, controls, page, id)
                                                }
                                                Err(error) => {
                                                    ui.clear_children(notice);
                                                    ui.child_of(notice, |ui| label(ui, &error));
                                                }
                                            }
                                        },
                                    );
                                })
                                .build(ui);
                        }
                    });
                    if mode != DefaultAddMode::WithoutSync {
                        label(ui, "Use Sync in Account to send queued changes.");
                    }
                }
                Err(error) => {
                    label(ui, &error);
                    action(ui, "Retry library lookup", 174.0, move |ui| {
                        check_detail(ui, &callback_cx, controls, page.clone(), id)
                    });
                }
            });
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_progress_marks_only_the_edited_field() {
        let mut library = Library::default();
        let entry = library.add(&AnimePage {
            id: 42,
            episodes: Some(12),
            ..Default::default()
        });
        entry.sync_fields = SyncFields::NONE;
        let original = entry.clone();
        let mut edited = original.clone();
        edited.progress = 2;
        edited.favorite = true;
        assert!(edit_entry(&mut library, &original, edited).unwrap());
        let entry = library.entry(42).unwrap();
        assert_eq!(entry.sync_fields, SyncFields::PROGRESS);
        assert!(entry.last_watched_at.is_some());
        assert!(entry.favorite);
    }

    #[test]
    fn manual_progress_stays_local_and_stale_edits_do_not_overwrite() {
        let mut library = Library::default();
        let id = library
            .add_manual("Local", MediaKind::Manga, Some(10), None)
            .unwrap();
        let original = library.entry(id).unwrap().clone();
        let mut edited = original.clone();
        edited.progress = 4;
        assert!(edit_entry(&mut library, &original, edited.clone()).unwrap());
        assert!(!library.entry(id).unwrap().pending_sync());
        edited.progress = 5;
        assert!(edit_entry(&mut library, &original, edited).is_err());
        assert_eq!(library.entry(id).unwrap().progress, 4);
    }
}
