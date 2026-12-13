use crate::yoru_frontend::theme;
mod custom_lists;
mod editor;
mod search;

use crate::yoru_frontend::{action_button, motion};
use search::TitleQuery;

use crate::yoru_frontend::controls::Button;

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
    utils::{Area, Color, Size, Vec2},
    widgets::{ScrollAreaHandle, Text},
};
use zanui::backend::{
    cache::{AnimePage, MediaKind, storage::now},
    library::{Entry, Library, LibraryStore, ListStatus, SyncFields},
    settings::TitleLanguage,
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
        let (library, changed) =
            self.update(|library| edit(library).map(|changed| (changed, changed)))?;
        if changed && self == Self::Catalog {
            super::sync::catalog_changed();
        }
        Ok(library)
    }

    fn update<T>(
        self,
        edit: impl FnOnce(&mut Library) -> Result<(bool, T), String>,
    ) -> Result<(Library, T), String> {
        let store = self.store()?;
        let mut library = store.load()?;
        let (changed, result) = edit(&mut library)?;
        if changed {
            store.save(&library)?;
        }
        Ok((library, result))
    }
}

#[derive(Default)]
struct Filters {
    query: String,
    kind: Option<MediaKind>,
    status: Option<ListStatus>,
    view: View,
    page: usize,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum View {
    #[default]
    Grid,
    List,
}

struct Results {
    root: NodeId,
    notice: NodeId,
    entries: RefCell<Vec<Entry>>,
    language: TitleLanguage,
    saving: Cell<bool>,
}

impl Results {
    fn replace_entries(&self, mut entries: Vec<Entry>) {
        entries.sort_by_cached_key(|entry| {
            (
                entry_title(entry, self.language).to_lowercase(),
                entry.media_id,
            )
        });
        self.entries.replace(entries);
    }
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
            let status = editor::status_slot(ui);
            if !notice.is_empty() {
                editor::message(ui, status, notice);
            }
            row(ui, |ui| {
                let screen = self.clone();
                action(ui, "Reload", 90.0, move |ui| screen.load(ui));
                let screen = self.clone();
                action(ui, "My Lists", 92.0, move |ui| screen.open_my_lists(ui));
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
            if library.entries.is_empty() {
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

            let (mut query, mut kinds, mut statuses, mut layout) = (None, None, None, None);
            panel(ui, |ui| {
                let filter = self.filters.borrow();
                let field = theme::input(FIELD_WIDTH)
                    .placeholder("Search titles or aliases")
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
                layout = Some(
                    theme::dropdown(["Grid view", "List view"], 124.0)
                        .selected(usize::from(filter.view == View::List))
                        .build(ui),
                );
            });
            let results = Rc::new(Results {
                root: ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(12.0),
                    |_| {},
                ),
                notice: status,
                entries: RefCell::default(),
                language,
                saving: Cell::default(),
            });
            results.replace_entries(library.entries);
            let screen = self.clone();
            let list = results.clone();
            query.unwrap().set_on_change(move |ui, text| {
                screen.filters.borrow_mut().query = text.to_owned();
                screen.filter_changed(ui, &list);
            });
            let screen = self.clone();
            let list = results.clone();
            kinds.unwrap().set_on_change(move |ui, index| {
                screen.filters.borrow_mut().kind =
                    [None, Some(MediaKind::Anime), Some(MediaKind::Manga)][index];
                screen.filter_changed(ui, &list);
            });
            let screen = self.clone();
            let list = results.clone();
            statuses.unwrap().set_on_change(move |ui, index| {
                screen.filters.borrow_mut().status =
                    index.checked_sub(1).map(|i| ListStatus::ALL[i]);
                screen.filter_changed(ui, &list);
            });
            let screen = self.clone();
            let list = results.clone();
            layout.unwrap().set_on_change(move |ui, index| {
                screen.filters.borrow_mut().view = [View::Grid, View::List][index];
                screen.results(ui, &list);
            });
            self.results(ui, &results);
        });
    }

    fn open_my_lists(&self, ui: &mut Ui) {
        custom_lists::open(ui, self);
    }

    fn filter_changed(&self, ui: &mut Ui, results: &Rc<Results>) {
        self.filters.borrow_mut().page = 0;
        self.results(ui, results);
    }

    fn results(&self, ui: &mut Ui, results: &Rc<Results>) {
        const PAGE_SIZE: usize = 12;
        let entries = results.entries.borrow();
        let (matching, page, pages, view) = {
            let mut filters = self.filters.borrow_mut();
            let matching = TitleQuery::new(&filters.query).ranked(entries.iter().filter(|entry| {
                filters.kind.is_none_or(|kind| kind == entry.media_kind)
                    && filters.status.is_none_or(|status| status == entry.status)
            }));
            let pages = matching.len().div_ceil(PAGE_SIZE);
            filters.page = filters.page.min(pages.saturating_sub(1));
            (matching, filters.page, pages, filters.view)
        };
        ui.clear_children(results.root);
        ui.child_of(results.root, |ui| {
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
                            let results = results.clone();
                            action(ui, title, 94.0, move |ui| {
                                screen.filters.borrow_mut().page = target;
                                screen.area.scroll_to(ui, yoru::utils::Vec2::ZERO);
                                screen.results(ui, &results);
                            });
                        }
                    }
                });
            }
            let cards = |ui: &mut Ui| {
                for entry in matching.into_iter().skip(page * PAGE_SIZE).take(PAGE_SIZE) {
                    self.card(ui, entry, view, results);
                }
            };
            match view {
                View::Grid => ui.grid(
                    GridLayout::new(Size::Fill, Size::Auto)
                        .min_cell(320.0)
                        .gap(12.0),
                    cards,
                ),
                View::List => ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
                    cards,
                ),
            };
        });
    }

    fn card(&self, ui: &mut Ui, entry: &Entry, view: View, results: &Rc<Results>) {
        panel(ui, |ui| {
            let color = status_color(entry.status);
            row(ui, |ui| {
                if self.shelf == Shelf::Catalog && view == View::Grid {
                    if entry.image.starts_with("https://") {
                        let art = self.cx.artwork(ui, &entry.image, 64.0, 90.0);
                        motion::poster_hover(ui, art, &self.cx.settings);
                    } else {
                        let cover = Frame::new(Size::Px(64.0), Size::Px(90.0), theme::rail());
                        ui.frame(cover.radius(7).border(1.0, theme::border()));
                    }
                }
                column(ui, |ui| {
                    theme::text(&format!(
                        "{} · {}",
                        if entry.is_manga() { "MANGA" } else { "ANIME" },
                        entry.status.label_for(entry.media_kind),
                    ))
                    .font_size(12.0)
                    .bold()
                    .color(color)
                    .selectable(false)
                    .build(ui);
                    crate::yoru_frontend::catalog::styled_text_block(
                        ui,
                        entry_title(entry, results.language),
                        17.0,
                        |text| text.bold(),
                    );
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
            self.progress_controls(ui, entry, results);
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

    fn progress_controls(&self, ui: &mut Ui, entry: &Entry, results: &Rc<Results>) {
        let unit = if entry.is_manga() { "ch." } else { "ep." };
        row(ui, |ui| {
            for (step, sign) in [(ProgressStep::Back, "−"), (ProgressStep::Forward, "+")] {
                let title = format!("{sign}1 {unit}");
                if step.next(entry).is_some() {
                    let screen = self.clone();
                    let results = results.clone();
                    let id = entry.media_id;
                    action(ui, &title, 62.0, move |ui| {
                        screen.save_progress(ui, &results, id, step);
                    });
                } else {
                    action_button(&title, 62.0).disabled().build(ui);
                }
            }
        });
    }

    fn save_progress(&self, ui: &mut Ui, results: &Rc<Results>, id: u32, step: ProgressStep) {
        if results.saving.replace(true) {
            return;
        }
        editor::message(ui, results.notice, "Saving progress…");
        let screen = self.clone();
        let shelf = self.shelf;
        let results = results.clone();
        storage_task(
            &LIBRARY_IO,
            ui,
            &self.cx,
            results.notice,
            move || shelf.change(|library| step.apply(library, id)),
            move |ui, result| {
                results.saving.set(false);
                match result {
                    Ok(library) => {
                        results.replace_entries(library.entries);
                        editor::message(ui, results.notice, "Progress saved.");
                        screen.results(ui, &results);
                    }
                    Err(error) => editor::message(ui, results.notice, &error),
                }
            },
        );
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
    label(ui, "In your library");
}

#[derive(Clone, Copy)]
enum ProgressStep {
    Back,
    Forward,
}

impl ProgressStep {
    fn next(self, entry: &Entry) -> Option<u32> {
        let max = progress_limit(entry.progress_total().filter(|&total| total > 0));
        match self {
            Self::Back => entry.progress.checked_sub(1).map(|next| next.min(max)),
            Self::Forward => (entry.progress < max).then(|| entry.progress + 1),
        }
    }

    fn apply(self, library: &mut Library, id: u32) -> Result<bool, String> {
        // Apply a relative edit to the latest stored entry, not the displayed snapshot.
        let entry = library
            .entry_mut(id)
            .ok_or("This title is no longer in the library. Reload to refresh the list.")?;
        let Some(next) = self.next(entry) else {
            return Ok(false);
        };
        if next > entry.progress {
            entry.last_watched_at = Some(now());
        }
        entry.progress = next;
        entry.mark_dirty(SyncFields::PROGRESS);
        Ok(true)
    }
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

fn progress_limit(total: Option<u32>) -> u32 {
    total.unwrap_or(i32::MAX as u32).min(i32::MAX as u32)
}

fn progress_value(input: &str, total: Option<u32>, label: &str) -> Result<u32, String> {
    let max = progress_limit(total);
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
                Ok(None) => detail_add(ui, &callback_cx, controls, &page, id),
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

fn detail_add(ui: &mut Ui, cx: &Context, controls: NodeId, page: &Rc<AnimePage>, id: u32) {
    let mode = cx.settings.borrow().default_add_mode.without_sync();
    let busy = Rc::new(Cell::new(false));
    let mut primary = None;
    let mut alternatives = None;
    row(ui, |ui| {
        primary = Some(if mode.is_some() {
            super::super::modal::primary("＋ Add to library", 120.0).build(ui)
        } else {
            super::super::modal::primary("＋ Add to my library", 156.0).build(ui)
        });
        if mode.is_some() {
            alternatives = Some(
                Button::new("▾", 28.0, 38.0)
                    .style(theme::glass_button())
                    .build(ui),
            );
        }
    });
    let notice = ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |_| {});
    let add = {
        let cx = cx.clone();
        let page = page.clone();
        move |ui: &mut Ui, local_only| {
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
                            library.add(&entry_page).set_sync_disabled(local_only);
                            Ok(true)
                        })
                        .map(|_| ())
                },
                move |ui, result| {
                    busy.set(false);
                    match result {
                        Ok(()) => check_detail(ui, &view, controls, page, id),
                        Err(error) => {
                            ui.clear_children(notice);
                            ui.child_of(notice, |ui| label(ui, &error));
                        }
                    }
                },
            );
        }
    };
    let primary = primary.unwrap();
    if let Some(local_only) = mode {
        let add = add.clone();
        primary.set_on_click(ui, move |ui| add(ui, local_only));
    }
    let menu = alternatives.unwrap_or(primary);
    let cx = cx.clone();
    menu.set_on_click(ui, move |ui| {
        let Some(anchor): Option<Area> = ui.frame_mut(menu.root).map(|frame| frame.geometry.area())
        else {
            return;
        };
        let dialog = cx
            .modals
            .popover(ui, anchor, "Add to my library", Vec2::new(258.0, 184.0));
        dialog.body.add(ui, |ui| {
            for (text, local_only) in [("Add (queue sync)", false), ("Add without sync", true)] {
                let add = add.clone();
                let host = cx.modals.clone();
                action(ui, text, 210.0, move |ui| {
                    host.close(ui);
                    add(ui, local_only);
                });
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_progress_respects_bounds_without_changing_status_or_volumes() {
        let mut library = Library::default();
        let entry = library.add(&AnimePage {
            id: 42,
            media_type: Some(MediaKind::Manga),
            chapters: Some(2),
            volumes: Some(2),
            ..Default::default()
        });
        entry.volume_progress = 1;
        entry.progress = 1;
        entry.status = ListStatus::Watching;
        entry.sync_fields = SyncFields::NONE;
        assert_eq!(ProgressStep::Forward.apply(&mut library, 42), Ok(true));
        let entry = library.entry(42).unwrap();
        assert_eq!(entry.progress, 2);
        assert_eq!(entry.status, ListStatus::Watching);
        assert_eq!(entry.volume_progress, 1);
        assert_eq!(entry.sync_fields, SyncFields::PROGRESS);
        let watched_at = entry.last_watched_at;
        let revision = entry.revision;
        assert!(watched_at.is_some());
        assert_eq!(ProgressStep::Forward.apply(&mut library, 42), Ok(false));
        assert_eq!(library.entry(42).unwrap().revision, revision);
        assert_eq!(ProgressStep::Back.apply(&mut library, 42), Ok(true));
        assert_eq!(ProgressStep::Back.apply(&mut library, 42), Ok(true));
        assert_eq!(ProgressStep::Back.apply(&mut library, 42), Ok(false));
        let entry = library.entry(42).unwrap();
        assert_eq!(entry.progress, 0);
        assert_eq!(entry.last_watched_at, watched_at);
        assert_eq!(entry.status, ListStatus::Watching);
    }

    #[test]
    fn quick_progress_for_manual_titles_is_local_and_caps_unknown_totals() {
        let mut library = Library::default();
        let id = library
            .add_manual("Local", MediaKind::Anime, None, None)
            .unwrap();
        let entry = library.entry_mut(id).unwrap();
        entry.progress = i32::MAX as u32 - 1;
        assert_eq!(ProgressStep::Forward.apply(&mut library, id), Ok(true));
        assert_eq!(ProgressStep::Forward.apply(&mut library, id), Ok(false));
        let entry = library.entry(id).unwrap();
        assert_eq!(entry.progress, i32::MAX as u32);
        assert!(!entry.pending_sync());
        assert!(ProgressStep::Forward.apply(&mut library, 42).is_err());
    }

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
