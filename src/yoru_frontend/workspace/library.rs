use crate::yoru_frontend::Work;
use crate::yoru_frontend::theme;
pub(in crate::yoru_frontend) mod card;
mod collection;
mod custom_lists;
mod editor;
mod manual;
mod search;

pub(super) use manual::mount as mount_manual_title;

use crate::yoru_frontend::{action_button, i18n::tr, page, skeleton::Skeleton};

use crate::yoru_frontend::controls::{Button, detail_action};

use super::{Context, LIBRARY_IO, Route, action, label, row, storage_task};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use yoru::{
    NodeId, Ui,
    layout::{Align, Padding, StackLayout},
    raw_elements::frame::Frame,
    utils::{Color, Icon, Size, Vec2},
    widgets::{Panel, ScrollAreaHandle},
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
            Self::Catalog => tr("my_library"),
            Self::Manual => tr("manual_library"),
        }
    }

    pub(super) fn title_route(self, id: u32) -> Route {
        match self {
            Self::Catalog => Route::Detail(id),
            Self::Manual => Route::ManualDetail(id),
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

#[derive(Clone)]
struct Screen {
    cx: Context,
    /// Stays above the scrolling `area`. The page of a single title has none.
    head: Option<NodeId>,
    area: ScrollAreaHandle,
    shelf: Shelf,
    filters: Rc<RefCell<collection::Filters>>,
    loading: Rc<Cell<bool>>,
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, head: NodeId, area: ScrollAreaHandle, shelf: Shelf) {
    let screen = Screen {
        cx: cx.clone(),
        head: Some(head),
        area,
        shelf,
        filters: cx.kept(),
        loading: Rc::default(),
    };
    screen.load(ui);
    let loading = screen.loading.clone();
    if shelf == Shelf::Catalog {
        mount_sync(ui, &screen);
    }
    let work = move || {
        if loading.get() {
            Work::Busy
        } else if shelf == Shelf::Catalog {
            super::sync::work()
        } else {
            Work::Idle
        }
    };
    cx.refresh_action(ui, work, move |ui| screen.load(ui));
}

/// A "Sync" button with a menu of one-shot variants beside Refresh, as in the old GUI.
/// Shown only while an AniList account is signed in.
fn mount_sync(ui: &mut Ui, screen: &Screen) {
    let screen = screen.clone();
    let scope = screen.area.root;
    let cx = screen.cx.clone();
    cx.task(
        ui,
        scope,
        super::account::session_owner(),
        move |ui, owner| {
            let Some(owner) = owner else {
                return;
            };
            let busy = Rc::new(Cell::new(false));
            let start = {
                let (screen, busy) = (screen.clone(), busy.clone());
                move |ui: &mut Ui, push: bool, with_removed: bool| {
                    if busy.replace(true) {
                        return;
                    }
                    let (reload, release) = (screen.clone(), busy.clone());
                    let started = super::account::run_sync(
                        ui,
                        &screen.cx,
                        screen.area.root,
                        owner,
                        push,
                        with_removed,
                        move |ui| {
                            release.set(false);
                            reload.load(ui);
                        },
                    );
                    if !started {
                        busy.set(false);
                    }
                }
            };
            let nav = screen.cx.navigation.borrow();
            let Some(bar) = &nav.topbar else {
                return;
            };
            bar.set_sync(ui, &nav, |ui| {
                const SYNC_WIDTH: f32 = 72.0;
                const MENU_WIDTH: f32 = 28.0;
                let click = start.clone();
                Button::new(tr("sync"), SYNC_WIDTH, theme::ACTION_HEIGHT)
                    .style(theme::button())
                    .on_click(move |ui| click(ui, true, false))
                    .build(ui);
                let host = screen.cx.modals.clone();
                let click = start.clone();
                let menu = Button::new("", MENU_WIDTH, theme::ACTION_HEIGHT)
                    .icon(Icon::ChevronDown)
                    .style(theme::button())
                    .build(ui);
                menu.set_on_click(ui, move |ui| {
                    let click = click.clone();
                    host.choose(
                        ui,
                        menu.root,
                        200.0,
                        [
                            tr("sync_with_removed"),
                            tr("pull_from_anilist"),
                            tr("pull_with_removed"),
                        ],
                        move |ui, index| match index {
                            0 => click(ui, true, true),
                            1 => click(ui, false, false),
                            _ => click(ui, false, true),
                        },
                    );
                });
                SYNC_WIDTH + MENU_WIDTH + 4.0
            });
        },
    );
}

impl Screen {
    /// `head` fills the top of the page and `body` the rest, below a place for messages.
    fn show(&self, ui: &mut Ui, head: impl FnOnce(&mut Ui), body: impl FnOnce(&mut Ui, NodeId)) {
        {
            let nav = self.cx.navigation.borrow();
            if let Some(bar) = &nav.topbar {
                bar.clear_media(ui, &nav);
            }
        }
        self.area.clear(ui);
        self.area.scroll_to(ui, Vec2::ZERO);
        if let Some(node) = self.head {
            ui.clear_children(node);
            ui.child_of(node, head);
        }
        self.area.add(ui, |ui| {
            let status = editor::status_slot(ui);
            body(ui, status);
        });
    }

    fn page_title(&self, ui: &mut Ui) -> NodeId {
        let (title, about) = match self.shelf {
            Shelf::Catalog => (
                tr("my_collection"),
                tr("your_stories_at_your_own_pace_pick"),
            ),
            Shelf::Manual => (self.shelf.title(), tr("manual_library_description")),
        };
        page::title(ui, title, about)
    }

    fn load(&self, ui: &mut Ui) {
        if self.loading.replace(true) {
            return;
        }
        self.show(
            ui,
            |ui| {
                self.page_title(ui);
                // The filters take this place once the titles are there.
                ui.frame(Frame::new(
                    Size::Fill,
                    Size::Px(32.0),
                    crate::yoru_frontend::CLEAR,
                ));
            },
            |ui, _| collection::placeholders(ui, &self.cx),
        );
        let shelf = self.shelf;
        let screen = self.clone();
        storage_task(
            &LIBRARY_IO,
            ui,
            &self.cx,
            self.area.root,
            move || shelf.load(),
            move |ui, result| {
                screen.loading.set(false);
                screen.loaded(ui, result);
            },
        );
    }

    fn loaded(&self, ui: &mut Ui, result: Result<Library, String>) {
        match result {
            Ok(library) => {
                self.list(ui, library, "");
                let shelf = self.shelf;
                if shelf == Shelf::Catalog {
                    let (head, area) = (self.head, self.area);
                    let filters = Rc::downgrade(&self.filters);
                    let loading = self.loading.clone();
                    crate::yoru_frontend::jumps::register(
                        ui,
                        &self.cx,
                        crate::yoru_frontend::jumps::Jump::MyLists,
                        area.root,
                        move |ui, cx| {
                            if let Some(filters) = filters.upgrade() {
                                Screen {
                                    cx: cx.clone(),
                                    head,
                                    area,
                                    shelf,
                                    filters,
                                    loading: loading.clone(),
                                }
                                .open_my_lists(ui);
                            }
                        },
                    );
                }
            }
            Err(error) => self.show(
                ui,
                |ui| {
                    self.page_title(ui);
                },
                |ui, _| {
                    page::empty(ui, Icon::Info, &error, tr("lib_no_changes"), |ui| {
                        let screen = self.clone();
                        action(ui, tr("retry"), 90.0, move |ui| screen.load(ui));
                    });
                },
            ),
        }
    }

    fn link(&self, ui: &mut Ui, title: &str, route: impl Fn() -> Route + 'static) {
        let cx = self.cx.clone();
        action(ui, title, 74.0, move |ui| cx.navigate(ui, route()));
    }

    fn open_my_lists(&self, ui: &mut Ui) {
        custom_lists::open(ui, self);
    }

    fn progress_controls(
        &self,
        ui: &mut Ui,
        entry: &Entry,
        results: &Rc<collection::Results>,
        wide: bool,
    ) {
        let unit = if entry.is_manga() {
            tr("unit_chapter_short")
        } else {
            tr("unit_episode_short")
        };
        row(ui, |ui| {
            for (step, sign) in [(ProgressStep::Back, "−"), (ProgressStep::Forward, "+")] {
                let title = format!("{sign}1 {unit}");
                if step.next(entry).is_some() {
                    let screen = self.clone();
                    let results = results.clone();
                    let id = entry.media_id;
                    let button = action_button(&title, 62.0)
                        .on_click(move |ui| screen.save_progress(ui, &results, id, step))
                        .build(ui);
                    share_row(ui, button.root, wide);
                } else {
                    let button = action_button(&title, 62.0).disabled().build(ui);
                    share_row(ui, button.root, wide);
                }
            }
        });
    }

    fn save_progress(
        &self,
        ui: &mut Ui,
        results: &Rc<collection::Results>,
        id: u32,
        step: ProgressStep,
    ) {
        if results.saving.replace(true) {
            return;
        }
        editor::message(ui, results.notice, tr("home_saving_progress"));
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
                        editor::message(ui, results.notice, tr("lib_progress_saved"));
                        screen.results(ui, &results);
                    }
                    Err(error) => editor::message(ui, results.notice, &error),
                }
            },
        );
    }
}

pub(super) fn page_header(ui: &mut Ui, title: &str, subtitle: &str) {
    page::title(ui, title, subtitle);
}

pub(super) fn page_width(ui: &Ui) -> f32 {
    let width = ui.window_size().x();
    (width
        - crate::yoru_frontend::rail_width(width)
        - 2.0 * crate::yoru_frontend::chrome::page_inset(width))
    .max(1.0)
}

pub(super) const CARD_GAP: f32 = page::GAP;

pub(super) fn columns_for(width: f32, min: f32, max: usize) -> usize {
    (((width + CARD_GAP) / (min + CARD_GAP)) as usize).clamp(1, max)
}

pub(super) fn panel(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    surface(ui, Size::Auto, page::GAP, body);
}

pub(super) fn surface(ui: &mut Ui, height: Size, padding: f32, body: impl FnOnce(&mut Ui)) {
    Panel::new(Size::Fill, height, theme::card_fill())
        .radius(theme::radius(12))
        .border(theme::border_width(), theme::border())
        .build(ui, |ui| {
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto)
                    .padding(padding)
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

pub(super) fn status_label(status: ListStatus, kind: Option<MediaKind>) -> &'static str {
    use ListStatus::*;
    tr(match (kind, status) {
        (Some(MediaKind::Manga), Watching) => "library_reading",
        (Some(MediaKind::Manga), Repeating) => "library_rereading",
        (Some(MediaKind::Manga), Planned) => "plan_to_read",
        (None, Watching) => "library_watching_reading",
        (None, Repeating) => "library_repeating_rereading",
        (_, Watching) => "library_watching",
        (_, Repeating) => "library_repeating",
        (_, Planned) => "library_planned",
        (_, Completed) => "library_completed",
        (_, Paused) => "library_paused",
        (_, Dropped) => "library_dropped",
    })
}

pub(super) fn recorded(count: u32, total: Option<u32>) -> u32 {
    total.filter(|&n| n > 0).map_or(count, |n| count.min(n))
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

/// In a card, buttons split the row evenly instead of keeping their fixed widths.
pub(super) fn share_row(ui: &mut Ui, button: NodeId, wide: bool) {
    if wide && let Some(mut frame) = ui.frame_mut(button) {
        frame.geometry.width = Size::Fill;
    }
}

fn edit_button(
    ui: &mut Ui,
    editor: editor::Editor,
    entry: &Entry,
    title: &str,
    width: f32,
    wide: bool,
) {
    let entry = entry.clone();
    let button = action_button(title, width).build(ui);
    share_row(ui, button.root, wide);
    button.set_on_click(ui, move |ui| {
        let anchor = ui.frame_mut(button.root).map(|frame| frame.geometry.area());
        editor.open(ui, anchor, &entry);
    });
}

/// The buttons for the cast and the staff of a title, and one with a menu that can take their
/// place: on every page, or only for anime in the library, whose controls need the room.
#[derive(Clone, Copy)]
pub(in crate::yoru_frontend) struct Credits {
    pub(in crate::yoru_frontend) separate: [NodeId; 2],
    pub(in crate::yoru_frontend) merged: NodeId,
}

impl Credits {
    pub(in crate::yoru_frontend) fn merge(self, ui: &mut Ui, merge: bool) {
        let [cast, staff] = self.separate;
        for (node, visible) in [(cast, !merge), (staff, !merge), (self.merged, merge)] {
            if let Some(mut frame) = ui.frame_mut(node) {
                frame.visible = visible;
            }
        }
    }
}

#[derive(Clone, Copy)]
struct DetailControls {
    actions: NodeId,
    quick: NodeId,
    credits: Credits,
}

fn detail_edit(
    ui: &mut Ui,
    cx: &Context,
    controls: DetailControls,
    page: &Rc<AnimePage>,
    entry: &Entry,
) {
    let id = entry.media_id;
    let view = cx.clone();
    let title = page.clone();
    let editor = editor::Editor {
        cx: cx.clone(),
        shelf: Shelf::Catalog,
        saved: Rc::new(move |ui, _, _| {
            if ui.root_of(controls.actions).is_some() {
                check_detail(ui, &view, controls, title.clone(), id);
            }
        }),
    };
    let manga = entry.is_manga();
    ui.stack(
        StackLayout::horizontal(Size::Auto, Size::Auto).gap(8.0),
        |ui| {
            let button = detail_action(
                ui,
                tr("editor_edit_library_entry"),
                Icon::Pencil,
                !manga,
                true,
            );
            let entry = entry.clone();
            let selected = entry.clone();
            button.set_on_click(ui, move |ui| {
                let anchor = ui.frame_mut(button.root).map(|frame| frame.geometry.area());
                editor.open(ui, anchor, &selected);
            });
            if !manga {
                let label = if entry.favorite {
                    tr("favorited")
                } else {
                    tr("favorite")
                };
                let change = detail_change(cx, controls, page, id);
                detail_action(ui, label, Icon::Heart, false, true)
                    .set_on_click(ui, move |ui| change(ui, DetailEdit::Favorite));
            }
        },
    );
    ui.child_of(controls.quick, |ui| {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .align(Align::Center)
                .padding(Padding {
                    top: 6.0,
                    ..Padding::ZERO
                })
                .gap(8.0),
            |ui| {
                theme::text(tr("your_rating"))
                    .font_size(12.0)
                    .color(theme::muted())
                    .width(Size::Auto)
                    .build(ui);
                let change = detail_change(cx, controls, page, id);
                let cx_for_rating = cx.clone();
                let rating = theme::input(68.0)
                    .on_submit(move |ui, value| {
                        if let Ok(score) = value.trim().parse::<f32>()
                            && (0.0..=10.0).contains(&score)
                        {
                            change(ui, DetailEdit::Score((score * 10.0).round() / 10.0));
                        } else {
                            cx_for_rating.notifications.push(
                                ui,
                                tr("your_rating"),
                                tr("lib_rating_hint"),
                            );
                        }
                    })
                    .build(ui);
                rating.set_text(ui, &format!("{:.1}", entry.score));
                let unit = if manga {
                    tr("unit_chapter_short")
                } else {
                    tr("unit_episode_short")
                };
                // Sets the progress apart from the rating.
                ui.frame(Frame::new(
                    Size::Px(8.0),
                    Size::Px(1.0),
                    crate::yoru_frontend::CLEAR,
                ));
                theme::text(&format!(
                    "{} {unit}",
                    count(entry.progress, entry.progress_total())
                ))
                .font_size(12.0)
                .color(theme::muted())
                .width(Size::Auto)
                .build(ui);
                for (step, sign) in [(ProgressStep::Back, "−"), (ProgressStep::Forward, "+")] {
                    let label = format!("{sign}1 {unit}");
                    let button = Button::new(&label, 62.0, theme::input_style().height);
                    if step.next(entry).is_some() {
                        let change = detail_change(cx, controls, page, id);
                        button
                            .on_click(move |ui| change(ui, DetailEdit::Progress(step)))
                            .build(ui);
                    } else {
                        button.disabled().build(ui);
                    }
                }
            },
        );
    });
}

#[derive(Clone, Copy)]
enum DetailEdit {
    Favorite,
    Progress(ProgressStep),
    Score(f32),
}

fn detail_change(
    cx: &Context,
    controls: DetailControls,
    page: &Rc<AnimePage>,
    id: u32,
) -> impl Fn(&mut Ui, DetailEdit) + 'static {
    let cx = cx.clone();
    let page = page.clone();
    move |ui, edit| {
        let mut notice = controls.quick;
        ui.child_of(controls.quick, |ui| notice = editor::status_slot(ui));
        editor::message(ui, notice, tr("lib_saving"));
        let view = cx.clone();
        let page = page.clone();
        storage_task(
            &LIBRARY_IO,
            ui,
            &cx,
            controls.actions,
            move || {
                Shelf::Catalog.change(|library| {
                    let entry = library.entry_mut(id).ok_or(tr("lib_title_missing"))?;
                    match edit {
                        DetailEdit::Favorite => entry.favorite = !entry.favorite,
                        DetailEdit::Score(score) => {
                            if entry.score == score {
                                return Ok(false);
                            }
                            entry.score = score;
                            entry.mark_dirty(SyncFields::SCORE);
                        }
                        DetailEdit::Progress(step) => return step.apply(library, id),
                    }
                    Ok(true)
                })
            },
            move |ui, result| {
                ui.remove_element(notice);
                if let Err(error) = result {
                    view.notifications.push_as(
                        ui,
                        crate::yoru_frontend::notifications::Kind::Problem,
                        tr("my_library"),
                        error,
                    );
                }
                check_detail(ui, &view, controls, page, id);
            },
        );
    }
}

#[derive(Clone, Copy)]
pub(in crate::yoru_frontend) enum ProgressStep {
    Back,
    Forward,
}

impl ProgressStep {
    pub(in crate::yoru_frontend) fn next(self, entry: &Entry) -> Option<u32> {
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
            .ok_or(tr("lib_title_missing_reload"))?;
        let Some(next) = self.next(entry) else {
            return Ok(false);
        };
        if next > entry.progress {
            entry.last_watched_at = Some(now());
        }
        entry.progress = next;
        let mut fields = SyncFields::PROGRESS;
        if matches!(self, Self::Forward)
            && reaches_total(entry.progress_total(), next)
            && entry.status != ListStatus::Completed
        {
            entry.status = ListStatus::Completed;
            fields |= SyncFields::STATUS;
        }
        entry.mark_dirty(fields);
        Ok(true)
    }
}

pub(super) fn entry_title(entry: &Entry, language: TitleLanguage) -> &str {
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
        tr("unit_chapters")
    } else {
        tr("unit_episodes")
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
        .ok_or_else(|| tr("lib_positive_whole").replace("{label}", label))
}

fn reaches_total(total: Option<u32>, progress: u32) -> bool {
    progress > 0 && total == Some(progress)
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
        .ok_or_else(|| {
            tr("lib_whole_range")
                .replace("{label}", label)
                .replace("{max}", &max.to_string())
        })
}

fn check_current(library: &Library, original: &Entry) -> Result<(), String> {
    let current = library
        .entry(original.media_id)
        .ok_or(tr("lib_title_missing_short"))?;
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
        return Err(tr("lib_title_changed").into());
    }
    Ok(())
}

fn edit_entry(library: &mut Library, original: &Entry, edited: Entry) -> Result<bool, String> {
    check_current(library, original)?;
    let entry = library
        .entry_mut(original.media_id)
        .ok_or(tr("lib_title_missing_short"))?;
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

pub(super) fn mount_detail_add(
    ui: &mut Ui,
    cx: &Context,
    parent: NodeId,
    quick: NodeId,
    credits: Credits,
    page: &AnimePage,
) {
    let Ok(id) = u32::try_from(page.id) else {
        return;
    };
    if id == 0 || id > i32::MAX as u32 {
        return;
    }
    let mut controls = None;
    ui.child_of(parent, |ui| {
        controls = Some(ui.stack(
            StackLayout::vertical(Size::Auto, Size::Auto).gap(6.0),
            |ui| {
                detail_action(ui, tr("add_to_my_library"), Icon::Plus, false, false);
            },
        ));
    });
    let controls = DetailControls {
        actions: controls.unwrap(),
        quick,
        credits,
    };
    let cx = cx.clone();
    let page = Rc::new(page.clone());
    check_detail(ui, &cx, controls, page, id);
}

fn check_detail(ui: &mut Ui, cx: &Context, controls: DetailControls, page: Rc<AnimePage>, id: u32) {
    let callback_cx = cx.clone();
    storage_task(
        &LIBRARY_IO,
        ui,
        cx,
        controls.actions,
        move || Ok(Shelf::Catalog.load()?.entry(id).cloned()),
        move |ui, result| {
            ui.clear_children(controls.actions);
            ui.clear_children(controls.quick);
            let (always, separate) = {
                let look = &callback_cx.settings.borrow().look;
                (look.merge_all_credits, look.separate_credits)
            };
            // Manga has no "Where to watch", so there is room for both.
            let manga = page.media_type == Some(MediaKind::Manga);
            let in_library = matches!(result, Ok(Some(_)));
            let merge = always || (!separate && !manga && in_library);
            controls.credits.merge(ui, merge);
            ui.child_of(controls.actions, |ui| match result {
                Ok(Some(entry)) => detail_edit(ui, &callback_cx, controls, &page, &entry),
                Ok(None) => detail_add(ui, &callback_cx, controls, &page, id),
                Err(error) => {
                    label(ui, &error);
                    action(ui, tr("lib_retry_lookup"), 174.0, move |ui| {
                        check_detail(ui, &callback_cx, controls, page.clone(), id)
                    });
                }
            });
        },
    );
}

fn detail_add(ui: &mut Ui, cx: &Context, controls: DetailControls, page: &Rc<AnimePage>, id: u32) {
    let mode = cx.settings.borrow().default_add_mode.without_sync();
    let busy = Rc::new(Cell::new(false));
    let mut primary = None;
    let mut alternatives = None;
    ui.stack(
        StackLayout::horizontal(Size::Auto, Size::Auto).gap(8.0),
        |ui| {
            primary = Some(detail_action(
                ui,
                tr("add_to_my_library"),
                Icon::Plus,
                page.media_type != Some(MediaKind::Manga),
                true,
            ));
            if mode.is_some() {
                alternatives = Some(
                    Button::new("", 28.0, 38.0)
                        .icon(Icon::ChevronDown)
                        .style(theme::glass_button())
                        .build(ui),
                );
            }
        },
    );
    let mut notice = controls.quick;
    ui.child_of(controls.quick, |ui| notice = editor::status_slot(ui));
    let add = {
        let cx = cx.clone();
        let page = page.clone();
        move |ui: &mut Ui, local_only| {
            if busy.replace(true) {
                return;
            }
            ui.clear_children(notice);
            ui.child_of(notice, |ui| label(ui, tr("lib_saving")));
            let entry_page = (*page).clone();
            let view = cx.clone();
            let page = page.clone();
            let busy = busy.clone();
            storage_task(
                &LIBRARY_IO,
                ui,
                &cx,
                controls.actions,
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
        let width = ui
            .frame_mut(primary.root)
            .map_or(170.0, |frame| frame.geometry.size.x())
            .max(150.0);
        let add = add.clone();
        cx.modals.choose(
            ui,
            menu.root,
            width,
            [tr("add_with_sync"), tr("add_without_sync")],
            move |ui, index| add(ui, index == 1),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_progress_completes_at_the_known_total_without_changing_volumes() {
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
        assert_eq!(entry.status, ListStatus::Completed);
        assert_eq!(entry.volume_progress, 1);
        assert_eq!(entry.sync_fields, SyncFields::PROGRESS | SyncFields::STATUS);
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
        assert_eq!(entry.status, ListStatus::Completed);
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
        assert_ne!(entry.status, ListStatus::Completed);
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
