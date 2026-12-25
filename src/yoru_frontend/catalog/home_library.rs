use crate::yoru_frontend::i18n::{fill as fill_template, tr};
use std::{
    cell::RefCell,
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    time::{Duration, Instant},
};

use yoru::{
    NodeId, Ui,
    layout::{Align, GridLayout, StackLayout},
    raw_elements::frame::Frame,
    utils::Size,
};
use zanui::backend::{
    cache::{AnimePage, ImageType, MediaKind, storage::now},
    chapters::ChapterStore,
    library::{Entry, Library, LibraryStore, ListStatus},
    settings::{ContinueWatchingSort, TitleLanguage},
    watching::{WatchingMetadata, cached_watching_metadata, watching_metadata},
};

use super::{Context, Route, Update, cache_first, label, poster, replace, slot};
use crate::yoru_frontend::{
    CLEAR,
    jumps::{self, Anchor, Jump},
    theme,
    workspace::{ProgressStep, card, completed, submit_library},
};

mod progress;
use progress::{Edit, Outcome, Release, Snapshot, Undo};

use super::{
    feed::rail::Rail,
    home::{eyebrow, home_width, open_on_click, panel, panel_fill, space},
};

pub(super) const SPACE_ABOVE: f32 = 24.0;
const BATCH: usize = 10;
const GAP: f32 = 14.0;
const CARD_HEIGHT: f32 = 196.0;
const RECENT_AIRING: u64 = 7 * 86_400;
type Metadata = BTreeMap<u32, WatchingMetadata>;

pub(super) fn load(
    ui: &mut Ui,
    cx: &Context,
    root: NodeId,
    done: impl FnOnce(&mut Ui, Result<Library, String>) + 'static,
) {
    let read = submit_library(cx.runtime.handle(), || LibraryStore::open()?.load());
    cx.task(ui, root, completed(read), done);
}

#[derive(Clone)]
struct View {
    cx: Context,
    media: MediaKind,
    queue: NodeId,
    cards: NodeId,
    ranking: NodeId,
    state: Rc<RefCell<State>>,
}

struct State {
    library: Rc<Library>,
    undo: Option<Undo>,
    saving_progress: bool,
    progress_error: Option<String>,
    sort: ContinueWatchingSort,
    metadata: Metadata,
    ranking_error: bool,
    loading: bool,
    queue_open: bool,
    linked_manga: BTreeSet<u32>,
    offset: f32,
    limit: usize,
    /// The order of the cards since progress was logged on one, so that it doesn't move away
    /// from under the pointer.
    order: Option<Vec<u32>>,
}

pub(super) fn mount(
    ui: &mut Ui,
    cx: &Context,
    root: NodeId,
    media: MediaKind,
    library: Rc<Library>,
    anchor: Anchor,
) {
    replace(ui, root, |ui| {
        if library.entries.is_empty() {
            return;
        }
        let anime_ids: Vec<_> = library
            .entries
            .iter()
            .filter(|entry| active(entry, MediaKind::Anime))
            .map(|entry| entry.media_id)
            .collect();
        let configured_sort = cx.settings.borrow().continue_watching_sort;
        let sort = cx
            .home
            .borrow()
            .continue_sort
            .filter(|(configured, _)| *configured == configured_sort)
            .map_or(configured_sort, |(_, chosen)| chosen);
        let state = Rc::new(RefCell::new(State {
            library: Rc::clone(&library),
            undo: None,
            saving_progress: false,
            progress_error: None,
            sort,
            metadata: Metadata::new(),
            ranking_error: false,
            loading: !anime_ids.is_empty(),
            queue_open: false,
            linked_manga: BTreeSet::new(),
            offset: 0.0,
            limit: BATCH,
            order: None,
        }));
        let mut picker = None;
        let mut toggle = None;
        let has_continue = library.entries.iter().any(|entry| active(entry, media));
        let manga = media == MediaKind::Manga;
        let mut sections = anchor.sections(8.0);
        sections.track(space(ui, SPACE_ABOVE));
        if has_continue {
            sections.mark(
                ui,
                cx,
                if manga {
                    Jump::ContinueReading
                } else {
                    Jump::ContinueWatching
                },
            );
        }
        sections.track(ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto).gap(8.0),
            |ui| {
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(6.0),
                    |ui| {
                        if has_continue {
                            eyebrow(
                                ui,
                                if manga {
                                    tr("continue_reading_heading")
                                } else {
                                    tr("continue_watching_heading")
                                },
                            );
                            theme::text(if manga {
                                tr("continue_reading")
                            } else {
                                tr("continue_watching_title")
                            })
                            .font_size(23.0)
                            .bold()
                            .selectable(false)
                            .build(ui);
                            label(
                                ui,
                                if manga {
                                    tr("continue_reading_subtitle")
                                } else {
                                    tr("continue_watching_subtitle")
                                },
                            );
                        }
                    },
                );
                toggle = Some(super::super::action_button(tr("up_next"), 90.0).build(ui));
            },
        ));
        if has_continue && !manga {
            sections.block(ui, 0.0, |ui| {
                ui.stack(
                    StackLayout::horizontal(Size::Fill, Size::Auto)
                        .gap(10.0)
                        .align(Align::Center),
                    |ui| {
                        theme::text(tr("sort_by"))
                            .font_size(11.0)
                            .color(theme::muted())
                            .width(Size::Auto)
                            .selectable(false)
                            .build(ui);
                        picker = Some(
                            theme::dropdown(
                                ContinueWatchingSort::ALL.map(ContinueWatchingSort::label),
                                190.0,
                            )
                            .selected(
                                ContinueWatchingSort::ALL
                                    .iter()
                                    .position(|sort| *sort == state.borrow().sort)
                                    .unwrap_or(1),
                            )
                            .build(ui),
                        );
                    },
                )
            });
        }
        let ranking = sections.track(slot(ui));
        if has_continue {
            sections.track(space(ui, 4.0));
        }
        let cards = sections.track(slot(ui));
        let queue = slot(ui);
        let view = View {
            cx: cx.clone(),
            media,
            queue,
            cards,
            ranking,
            state,
        };
        if let Some(picker) = picker {
            let view = view.clone();
            picker.set_on_change(move |ui, index| {
                let Some(sort) = ContinueWatchingSort::ALL.get(index).copied() else {
                    return;
                };
                let mut state = view.state.borrow_mut();
                if state.sort == sort {
                    return;
                }
                state.sort = sort;
                state.order = None;
                state.offset = 0.0;
                state.limit = BATCH;
                drop(state);
                view.cx.home.borrow_mut().continue_sort = Some((configured_sort, sort));
                view.draw_continue(ui);
            });
        }
        if let Some(toggle) = toggle {
            let view = view.clone();
            toggle.set_on_click(ui, move |ui| {
                let open = !view.state.borrow().queue_open;
                view.set_queue_open(ui, open);
            });
        }
        let queue_anchor = sections.next();
        let queue_state = Rc::downgrade(&view.state);
        jumps::register(ui, cx, Jump::UpNext, queue, move |ui, cx| {
            if let Some(state) = queue_state.upgrade() {
                let view = View {
                    cx: cx.clipped_to(queue_anchor.viewport()),
                    media,
                    queue,
                    cards,
                    ranking,
                    state,
                };
                view.set_queue_open(ui, true);
                queue_anchor.reveal(ui);
            }
        });
        view.draw_continue(ui);
        if !anime_ids.is_empty() {
            let cached_ids = anime_ids.clone();
            cache_first(
                ui,
                cx,
                ranking,
                async move { cached_watching_metadata(&cached_ids).await },
                async move { watching_metadata(&anime_ids).await },
                move |ui, update| {
                    {
                        let mut state = view.state.borrow_mut();
                        let items = match update {
                            Update::Preview(items) => Some(items),
                            Update::Finished(result) => {
                                state.loading = false;
                                state.ranking_error = result.is_err();
                                result.ok()
                            }
                        };
                        if let Some(items) = items {
                            state.metadata = items
                                .into_iter()
                                .map(|item| (item.media_id, item))
                                .collect();
                        }
                    }
                    view.draw_continue(ui);
                    view.draw_queue(ui);
                },
            );
        }
    });
}

impl View {
    fn draw_continue(&self, ui: &mut Ui) {
        let manga = self.media == MediaKind::Manga;
        let state = self.state.borrow();
        let sort = if manga {
            ContinueWatchingSort::LatestWatched
        } else {
            state.sort
        };
        let mut entries = sorted(&state.library, self.media, sort, &state.metadata);
        if let Some(order) = &state.order {
            keep_order(&mut entries, order);
        }
        if entries.is_empty() {
            ui.clear_children(self.ranking);
            ui.clear_children(self.cards);
            return;
        }
        replace(ui, self.ranking, |ui| {
            if sort != ContinueWatchingSort::LatestWatched {
                if state.loading && state.metadata.is_empty() {
                    label(ui, tr("watch_ranking_loading"));
                } else if state.ranking_error {
                    label(ui, tr("home_ranking_unavailable"));
                }
            }
        });
        let entries: Vec<_> = entries.into_iter().cloned().collect();
        let offset = state.offset;
        let limit = state.limit;
        drop(state);
        replace(ui, self.cards, |ui| {
            let width = card_width(home_width(ui.window_size().x()));
            let rail = Rail::mount(ui, &self.cx, CARD_HEIGHT, GAP, false);
            let scroll = rail.viewport;
            let view = Self {
                cx: rail.context(&self.cx),
                ..self.clone()
            };
            let mut count = entries.len().min(limit);
            let mut nodes = Vec::new();
            scroll.add(ui, |ui| {
                for entry in &entries[..count] {
                    nodes.push(continue_card(ui, &view, entry, width));
                }
            });
            rail.restore(ui, offset);
            let state = self.state.clone();
            let mut pixels = width;

            ui.on_update(scroll.root, move |ui, _| {
                let Some(g) = rail.metrics(ui) else {
                    return;
                };
                if g.extent <= 0.0 {
                    return;
                }
                state.borrow_mut().offset = g.offset;
                let width = card_width(g.width);
                if (width - pixels).abs() >= 0.5 {
                    pixels = width;
                    for node in &nodes {
                        if let Some(mut frame) = ui.frame_mut(*node) {
                            frame.geometry.width = Size::Px(width);
                        }
                    }
                }
                if count < entries.len() && g.near_end() && !view.cx.modals.is_open() {
                    let end = (count + BATCH).min(entries.len());
                    scroll.add(ui, |ui| {
                        for entry in &entries[count..end] {
                            nodes.push(continue_card(ui, &view, entry, width));
                        }
                    });
                    count = end;
                    state.borrow_mut().limit = end;
                    rail.settle(ui);
                }
            });
            space(ui, 14.0);
        });
    }

    fn set_queue_open(&self, ui: &mut Ui, open: bool) {
        if self.state.borrow().queue_open == open {
            return;
        }
        self.state.borrow_mut().queue_open = open;
        self.draw_queue(ui);
        if open
            && self
                .state
                .borrow()
                .library
                .entries
                .iter()
                .any(resume_eligible)
        {
            let view = self.clone();
            let cx = self.cx.clone();
            // The Reader route restores the exact chapter/page itself. Here
            // we only need to know which titles actually have local chapters.
            cx.task(
                ui,
                self.queue,
                async {
                    tokio::task::spawn_blocking(|| {
                        Ok::<_, String>(
                            ChapterStore::open()?
                                .load()?
                                .entries
                                .into_iter()
                                .filter(|(_, manga)| !manga.chapters.is_empty())
                                .map(|(id, _)| id as u32)
                                .collect::<BTreeSet<_>>(),
                        )
                    })
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_default()
                },
                move |ui, linked| {
                    view.state.borrow_mut().linked_manga = linked;
                    view.draw_queue(ui);
                },
            );
        }
    }

    fn draw_queue(&self, ui: &mut Ui) {
        let mut state = self.state.borrow_mut();
        if state
            .undo
            .is_some_and(|undo| !undo.available(&state.library, Instant::now()))
        {
            state.undo = None;
        }
        replace(ui, self.queue, |ui| {
            if !state.queue_open {
                return;
            }
            space(ui, 10.0);
            super::super::heading(ui, crate::yoru_frontend::i18n::tr("up_next"));
            if let Some(error) = &state.progress_error {
                super::wrapped(ui, error);
            }
            if state.saving_progress {
                label(ui, tr("home_saving_progress"));
            } else if let Some(undo) = state.undo {
                super::row(ui, |ui| {
                    label(
                        ui,
                        &fill_template(tr("episode_logged"), &[&undo.episode().to_string()]),
                    );
                    let button = super::super::action_button(tr("undo"), 74.0).build(ui);
                    let view = self.clone();
                    button.set_on_click(ui, move |ui| {
                        view.edit_progress(ui, Edit::Undo(undo, Instant::now()));
                    });
                });
            }
            let picks = up_next(&state.library, &state.metadata, &state.linked_manga, now());
            if picks.is_empty() {
                label(
                    ui,
                    if state.loading {
                        tr("home_queue_checking")
                    } else {
                        tr("home_queue_empty")
                    },
                );
                if !state.loading {
                    label(ui, tr("home_queue_empty_hint"));
                }
                return;
            }
            ui.grid(
                GridLayout::new(Size::Fill, Size::Auto)
                    .min_cell(250.0)
                    .gap(GAP),
                |ui| {
                    for (entry, reason) in picks {
                        queue_card(ui, self, &state, entry, reason);
                    }
                },
            );
        });
    }

    fn edit_progress(&self, ui: &mut Ui, edit: Edit) {
        {
            let mut state = self.state.borrow_mut();
            if state.saving_progress {
                return;
            }
            let undo = state
                .undo
                .filter(|undo| undo.available(&state.library, Instant::now()));
            match edit {
                Edit::Log(..) if undo.is_some() => return,
                Edit::Undo(requested, _)
                    if undo.is_none_or(|undo| undo.deadline != requested.deadline) =>
                {
                    drop(state);
                    self.draw_queue(ui);
                    return;
                }
                _ => {}
            }
            state.saving_progress = true;
            state.progress_error = None;
        }
        let write = submit_library(self.cx.runtime.handle(), move || edit.save());
        let view = self.clone();
        self.cx
            .task(ui, self.queue, completed(write), move |ui, result| {
                let mut state = view.state.borrow_mut();
                state.saving_progress = false;
                let refresh = match result {
                    Ok((library, outcome)) => {
                        state.library = Rc::new(library);
                        state.undo = match outcome {
                            Outcome::Logged(undo) => Some(undo),
                            Outcome::Undone => None,
                            Outcome::Unchanged(reason) => {
                                state.progress_error = Some(reason.into());
                                None
                            }
                        };
                        true
                    }
                    Err(error) => {
                        state.progress_error = Some(
                            tr("home_progress_save_failed").replace("{error}", &error.to_string()),
                        );
                        false
                    }
                };
                let undo = state.undo;
                drop(state);
                if refresh && view.media == MediaKind::Anime {
                    view.draw_continue(ui);
                }
                view.draw_queue(ui);
                if refresh && let Some(undo) = undo {
                    view.expire_undo(ui, undo.deadline);
                }
            });
        self.draw_queue(ui);
    }

    fn step_progress(&self, ui: &mut Ui, id: u32, step: ProgressStep) {
        {
            let mut state = self.state.borrow_mut();
            if state.saving_progress {
                return;
            }
            state.saving_progress = true;
            state.progress_error = None;
            if state.order.is_none() {
                let sort = if self.media == MediaKind::Manga {
                    ContinueWatchingSort::LatestWatched
                } else {
                    state.sort
                };
                let order = sorted(&state.library, self.media, sort, &state.metadata)
                    .iter()
                    .map(|entry| entry.media_id)
                    .collect();
                state.order = Some(order);
            }
        }
        let write = submit_library(self.cx.runtime.handle(), move || {
            card::step_progress(id, step)
        });
        let view = self.clone();
        self.cx
            .task(ui, self.queue, completed(write), move |ui, result| {
                view.state.borrow_mut().saving_progress = false;
                match result {
                    Ok(library) => {
                        view.state.borrow_mut().library = Rc::new(library);
                        view.draw_continue(ui);
                    }
                    Err(error) => view.cx.notifications.push(
                        ui,
                        tr("my_library"),
                        tr("home_progress_save_failed").replace("{error}", &error),
                    ),
                }
                view.draw_queue(ui);
            });
    }

    fn expire_undo(&self, ui: &mut Ui, deadline: Instant) {
        let view = self.clone();
        ui.after(
            self.queue,
            deadline.saturating_duration_since(Instant::now()),
            move |ui, _| {
                if view
                    .state
                    .borrow()
                    .undo
                    .is_some_and(|undo| undo.deadline == deadline)
                {
                    view.draw_queue(ui);
                }
            },
        );
    }
}

fn valid(entry: &Entry) -> bool {
    (1..=i32::MAX as u32).contains(&entry.media_id)
}

fn active(entry: &Entry, media: MediaKind) -> bool {
    valid(entry)
        && entry.media_kind == media
        && matches!(entry.status, ListStatus::Watching | ListStatus::Repeating)
}

fn latest(entry: &Entry) -> u64 {
    entry.last_watched_at.unwrap_or(entry.updated_at)
}

fn sorted<'a>(
    library: &'a Library,
    media: MediaKind,
    sort: ContinueWatchingSort,
    metadata: &Metadata,
) -> Vec<&'a Entry> {
    let mut entries: Vec<_> = library
        .entries
        .iter()
        .filter(|entry| active(entry, media))
        .collect();
    entries.sort_by_key(|entry| {
        let watched = latest(entry);
        let item = metadata.get(&entry.media_id);
        let rank = match sort {
            ContinueWatchingSort::LatestWatched => Some(watched),
            ContinueWatchingSort::LatestEpisode => item.and_then(|item| item.latest_episode_at),
            ContinueWatchingSort::Trending => item.map(|item| u64::from(item.trending)),
        };
        (Reverse(rank), Reverse(watched), entry.media_id)
    });
    entries
}

/// Sorts entries as they were shown, and new ones after them.
fn keep_order(entries: &mut [&Entry], order: &[u32]) {
    entries.sort_by_key(|entry| {
        order
            .iter()
            .position(|id| *id == entry.media_id)
            .unwrap_or(usize::MAX)
    });
}

fn card_width(available: f32) -> f32 {
    let columns = ((available + GAP) / (360.0 + GAP)).floor().clamp(1.0, 3.0);
    ((available - GAP * (columns - 1.0)) / columns).clamp(1.0, 520.0)
}

fn entry_title(entry: &Entry, language: TitleLanguage) -> &str {
    language.select(
        &entry.title,
        entry.title_english.as_deref(),
        entry.title_romaji.as_deref(),
        entry.title_native.as_deref(),
    )
}

/// What the library knows of a title, for its card menu.
fn page_of(entry: &Entry) -> AnimePage {
    let count = |total: Option<u32>| total.and_then(|total| i32::try_from(total).ok());
    AnimePage {
        id: entry.media_id as usize,
        title: entry.title.clone(),
        title_english: entry.title_english.clone(),
        title_romaji: entry.title_romaji.clone(),
        title_native: entry.title_native.clone(),
        media_type: Some(entry.media_kind),
        image: cover(entry),
        episodes: count(entry.episodes),
        chapters: count(entry.chapters),
        volumes: count(entry.volumes),
        ..Default::default()
    }
}

fn cover(entry: &Entry) -> ImageType {
    if entry.image.trim().is_empty() {
        ImageType::Missing
    } else {
        ImageType::ImageUrl(entry.image.clone())
    }
}

fn total(entry: &Entry) -> Option<u32> {
    entry.progress_total().filter(|total| *total > 0)
}

fn continue_card(ui: &mut Ui, view: &View, entry: &Entry, width: f32) -> NodeId {
    let cx = &view.cx;
    let glass = cx.settings.borrow().glass_home_page;
    let (fill, border) = if glass {
        (panel_fill(cx), theme::border())
    } else {
        (theme::surface(), theme::border())
    };
    let card = ui.frame(
        panel(Size::Px(width), Size::Px(CARD_HEIGHT), fill)
            .border(1.0, border)
            .clip(true),
    );
    open_on_click(ui, card, cx, entry.media_id);
    super::cards::install_context_menu(ui, cx, card, &page_of(entry));
    super::super::motion::poster_hover(ui, card, &cx.settings);
    let name = entry_title(entry, cx.settings.borrow().title_language);
    let status = match (entry.is_manga(), entry.status) {
        (true, ListStatus::Repeating) => tr("library_rereading"),
        (true, _) => tr("reading"),
        (false, ListStatus::Repeating) => tr("watch_rewatching"),
        (false, _) => tr("library_watching"),
    };
    let total = total(entry);
    let caught_up = total.is_some_and(|total| entry.progress >= total);
    let next = if caught_up {
        tr("watch_caught_up").into()
    } else {
        let next = entry.progress.saturating_add(1).to_string();
        tr(if entry.is_manga() {
            "watch_next_chapter"
        } else {
            "watch_next_episode"
        })
        .replace("{next}", &next)
    };
    ui.child_of(card, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Fill)
                .padding(16.0)
                .gap(8.0),
            |ui| {
                ui.stack(
                    StackLayout::horizontal(Size::Fill, Size::Px(104.0)).gap(GAP),
                    |ui| {
                        poster(ui, cx, &cover(entry), 66.0, 94.0);
                        ui.stack(
                            StackLayout::vertical(Size::Fill, Size::Fill).gap(3.0),
                            |ui| {
                                theme::text(name)
                                    .font_size(16.0)
                                    .bold()
                                    .max_lines(2)
                                    .height(Size::Px(39.0))
                                    .selectable(false)
                                    .build(ui);
                                theme::text(&next)
                                    .font_size(13.0)
                                    .color(theme::accent())
                                    .selectable(false)
                                    .build(ui);
                                theme::text(status)
                                    .font_size(11.0)
                                    .color(theme::muted())
                                    .selectable(false)
                                    .build(ui);
                                if let Some(airing) = entry
                                    .next_airing
                                    .as_ref()
                                    .filter(|airing| !entry.is_manga() && airing.episode > 0)
                                {
                                    let target = airing.airing_at;
                                    let caption = theme::text(&airing_text(target, now()))
                                        .font_size(11.0)
                                        .color(theme::accent())
                                        .selectable(false)
                                        .build(ui);
                                    refresh_countdown(
                                        ui,
                                        cx.clone(),
                                        caption,
                                        target,
                                        name.to_owned(),
                                        airing.episode,
                                    );
                                }
                            },
                        );
                    },
                );
                let track = ui.frame(
                    Frame::new(Size::Fill, Size::Px(5.0), theme::alpha(theme::muted(), 72))
                        .radius(3),
                );
                if let Some(total) = total.filter(|_| entry.progress > 0) {
                    ui.child_of(track, |ui| {
                        let fraction = (entry.progress as f32 / total as f32).clamp(0.0, 1.0);
                        ui.frame(
                            Frame::new(
                                Size::Percent(fraction * 100.0),
                                Size::Fill,
                                theme::accent(),
                            )
                            .radius(3),
                        );
                    });
                }
                let manga = entry.is_manga();
                let done = entry.progress.to_string();
                let progress = match (total, manga) {
                    (None, true) => fill_template(tr("watch_chapters_read"), &[&done]),
                    (None, false) => fill_template(tr("quick_editor_episodes"), &[&done]),
                    (Some(total), true) => fill_template(tr("watch_chapters_read_total"), &[&done])
                        .replace("{total}", &total.to_string()),
                    (Some(total), false) => {
                        fill_template(tr("quick_editor_episode_total"), &[&done])
                            .replace("{total}", &total.to_string())
                    }
                };
                let remaining = total.map_or_else(
                    || tr("watch_ongoing").into(),
                    |total| {
                        let left = total.saturating_sub(entry.progress);
                        let key = match (manga, left == 1) {
                            (true, true) => "watch_chapter_left",
                            (true, false) => "watch_chapters_left",
                            (false, true) => "watch_episode_left",
                            (false, false) => "watch_episodes_left",
                        };
                        tr(key).replace("{remaining}", &left.to_string())
                    },
                );
                ui.stack(
                    StackLayout::horizontal(Size::Fill, Size::Auto).gap(6.0),
                    |ui| {
                        ui.stack(
                            StackLayout::vertical(Size::Fill, Size::Auto).gap(3.0),
                            |ui| {
                                theme::text(&progress)
                                    .font_size(12.0)
                                    .selectable(false)
                                    .build(ui);
                                theme::text(&remaining)
                                    .font_size(11.0)
                                    .color(theme::muted())
                                    .selectable(false)
                                    .build(ui);
                            },
                        );
                        let unit = if manga {
                            tr("unit_chapter_short")
                        } else {
                            tr("unit_episode_short")
                        };
                        for (step, sign) in
                            [(ProgressStep::Back, "−"), (ProgressStep::Forward, "+")]
                        {
                            let button =
                                super::super::action_button(&format!("{sign}1 {unit}"), 62.0);
                            if step.next(entry).is_some() {
                                let (view, id) = (view.clone(), entry.media_id);
                                button
                                    .on_click(move |ui| view.step_progress(ui, id, step))
                                    .build(ui);
                            } else {
                                button.disabled().build(ui);
                            }
                        }
                    },
                );
            },
        );
    });
    card
}

fn airing_text(target: i64, timestamp: u64) -> String {
    let Ok(target) = u64::try_from(target) else {
        return String::new();
    };
    let Some(remaining) = target
        .checked_sub(timestamp)
        .filter(|remaining| *remaining > 0)
    else {
        return String::new();
    };
    let d = remaining / 86_400;
    let h = remaining / 3600 % 24;
    let m = remaining / 60 % 60;
    if d > 0 {
        tr("home_next_airs_dh")
            .replace("{d}", &d.to_string())
            .replace("{h}", &h.to_string())
    } else if h > 0 {
        tr("home_next_airs_hm")
            .replace("{h}", &h.to_string())
            .replace("{m}", &m.to_string())
    } else {
        tr("home_next_airs_m").replace("{m}", &m.max(1).to_string())
    }
}

fn refresh_countdown(
    ui: &mut Ui,
    cx: Context,
    caption: NodeId,
    target: i64,
    title: String,
    episode: u32,
) {
    let delay = u64::try_from(target)
        .unwrap_or_default()
        .saturating_sub(now())
        .min(60);
    if delay == 0 {
        return;
    }
    ui.after(caption, Duration::from_secs(delay), move |ui, caption| {
        yoru::widgets::Text::set_text(ui, caption, &airing_text(target, now()));
        if u64::try_from(target).is_ok_and(|target| target <= now()) {
            cx.notifications.push_event(
                ui,
                crate::yoru_frontend::notifications::Event::EpisodeAired,
                &title,
                tr("home_episode_aired").replace("{episode}", &episode.to_string()),
            );
        }
        refresh_countdown(ui, cx, caption, target, title, episode);
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reason {
    Release(Release),
    Resume,
    Backlog,
}

fn resume_eligible(entry: &Entry) -> bool {
    valid(entry)
        && entry.is_manga()
        && matches!(
            entry.status,
            ListStatus::Watching | ListStatus::Repeating | ListStatus::Planned
        )
}

fn up_next<'a>(
    library: &'a Library,
    metadata: &Metadata,
    linked: &BTreeSet<u32>,
    timestamp: u64,
) -> Vec<(&'a Entry, Reason)> {
    let release = library
        .entries
        .iter()
        .filter_map(|entry| {
            let item = metadata.get(&entry.media_id)?;
            Some((entry, Release::for_entry(entry, item, timestamp)?))
        })
        .max_by_key(|(entry, release)| (release.aired_at, Reverse(entry.media_id)));
    let resume = library
        .entries
        .iter()
        .filter(|entry| resume_eligible(entry) && linked.contains(&entry.media_id))
        .max_by_key(|entry| (latest(entry), Reverse(entry.media_id)));
    let mut planned: Vec<_> = library
        .entries
        .iter()
        .filter(|entry| {
            valid(entry)
                && entry.status == ListStatus::Planned
                && resume.is_none_or(|resume| resume.media_id != entry.media_id)
        })
        .collect();
    planned.sort_unstable_by_key(|entry| entry.media_id);
    let mut picks = Vec::new();
    if let Some((entry, release)) = release {
        picks.push((entry, Reason::Release(release)));
    }
    if let Some(entry) = resume {
        picks.push((entry, Reason::Resume));
    }
    if !planned.is_empty() {
        picks.push((
            planned[((timestamp / 86_400) % planned.len() as u64) as usize],
            Reason::Backlog,
        ));
    }
    picks
}

fn queue_card(ui: &mut Ui, view: &View, state: &State, entry: &Entry, reason: Reason) {
    let cx = &view.cx;
    let (tag, caption) = match reason {
        Reason::Release(release) => (
            tr("home_tag_recently_aired"),
            tr("episode_confirmed_aired").replace("{confirmed}", &release.confirmed.to_string()),
        ),
        Reason::Resume => (
            tr("continue_reading_heading"),
            tr("home_resume_hint").into(),
        ),
        Reason::Backlog => (tr("home_tag_backlog"), tr("home_backlog_hint").into()),
    };
    let card = ui.frame(panel(Size::Fill, Size::Px(160.0), panel_fill(cx)).clip(true));
    if !matches!(reason, Reason::Release(_)) {
        open_on_click(ui, card, cx, entry.media_id);
    }
    super::super::motion::poster_hover(ui, card, &cx.settings);
    ui.child_of(card, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Fill)
                .padding(12.0)
                .gap(5.0),
            |ui| {
                let body = |ui: &mut Ui| {
                    ui.stack(
                        StackLayout::horizontal(Size::Fill, Size::Auto).gap(12.0),
                        |ui| {
                            poster(ui, cx, &cover(entry), 60.0, 85.0);
                            ui.stack(
                                StackLayout::vertical(Size::Fill, Size::Auto).gap(4.0),
                                |ui| {
                                    eyebrow(ui, tag);
                                    theme::text(entry_title(
                                        entry,
                                        cx.settings.borrow().title_language,
                                    ))
                                    .bold()
                                    .max_lines(2)
                                    .height(Size::Px(36.0))
                                    .selectable(false)
                                    .build(ui);
                                    theme::text(&caption)
                                        .font_size(12.0)
                                        .max_lines(1)
                                        .color(theme::muted())
                                        .selectable(false)
                                        .build(ui);
                                    match reason {
                                        Reason::Resume => super::link(
                                            ui,
                                            cx,
                                            tr("resume"),
                                            74.0,
                                            Route::Reader(entry.media_id),
                                        ),
                                        Reason::Backlog => super::link(
                                            ui,
                                            cx,
                                            tr("details"),
                                            74.0,
                                            Route::Detail(entry.media_id),
                                        ),
                                        Reason::Release(_) => {}
                                    }
                                },
                            );
                        },
                    );
                };
                if let Reason::Release(release) = reason {
                    // A stack lays out the body, but a frame is needed to receive clicks.
                    let hit = ui.frame(Frame::new(Size::Fill, Size::Auto, CLEAR));
                    open_on_click(ui, hit, cx, entry.media_id);
                    ui.child_of(hit, body);
                    super::row(ui, |ui| {
                        let button = super::super::action_button(
                            &tr("log_episode_next").replace("{next}", &release.episode.to_string()),
                            140.0,
                        );
                        if state.saving_progress || state.undo.is_some() {
                            button.disabled().build(ui);
                        } else {
                            let previous = Snapshot::capture(&state.library, entry);
                            let view = view.clone();
                            button.build(ui).set_on_click(ui, move |ui| {
                                view.edit_progress(ui, Edit::Log(previous, release));
                            });
                        }
                        super::link(ui, cx, tr("details"), 74.0, Route::Detail(entry.media_id));
                    });
                } else {
                    body(ui);
                }
            },
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::cache::AnimePage;

    fn entry(id: usize, media: MediaKind, status: ListStatus, watched: u64) -> Entry {
        let mut entry = Entry::from_page(&AnimePage {
            id,
            media_type: Some(media),
            episodes: Some(12),
            ..Default::default()
        });
        entry.status = status;
        entry.last_watched_at = Some(watched);
        entry
    }

    #[test]
    fn continue_sorts_by_requested_rank_and_excludes_other_media_and_inactive_titles() {
        let library = Library {
            entries: vec![
                entry(1, MediaKind::Anime, ListStatus::Watching, 20),
                entry(2, MediaKind::Anime, ListStatus::Repeating, 10),
                entry(3, MediaKind::Manga, ListStatus::Watching, 30),
                entry(4, MediaKind::Anime, ListStatus::Planned, 40),
            ],
            ..Default::default()
        };
        let metadata = Metadata::from([(
            2,
            WatchingMetadata {
                latest_episode_at: Some(100),
                trending: 9,
                ..Default::default()
            },
        )]);
        let ids = |media, sort| {
            sorted(&library, media, sort, &metadata)
                .into_iter()
                .map(|entry| entry.media_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(MediaKind::Anime, ContinueWatchingSort::LatestWatched),
            [1, 2]
        );
        assert_eq!(
            ids(MediaKind::Anime, ContinueWatchingSort::LatestEpisode),
            [2, 1]
        );
        assert_eq!(
            ids(MediaKind::Anime, ContinueWatchingSort::Trending),
            [2, 1]
        );
        assert_eq!(
            ids(MediaKind::Manga, ContinueWatchingSort::LatestWatched),
            [3]
        );
    }

    #[test]
    fn card_width_respects_home_breakpoints_and_maximum() {
        assert_eq!(card_width(300.0), 300.0);
        assert_eq!(card_width(730.0), 520.0);
        assert_eq!(card_width(734.0), 360.0);
        assert_eq!(card_width(1108.0), 360.0);
        assert_eq!(card_width(1800.0), 520.0);
    }

    #[test]
    fn queue_picks_confirmed_release_linked_manga_and_distinct_daily_backlog() {
        let mut library = Library {
            entries: vec![
                entry(1, MediaKind::Anime, ListStatus::Watching, 20),
                entry(2, MediaKind::Anime, ListStatus::Watching, 30),
                entry(3, MediaKind::Manga, ListStatus::Planned, 10),
                entry(4, MediaKind::Anime, ListStatus::Planned, 10),
                entry(5, MediaKind::Manga, ListStatus::Planned, 10),
            ],
            ..Default::default()
        };
        library.entries[0].progress = 4;
        library.entries[1].progress = 6;
        let now = 86_400 * 10;
        let metadata = [1, 2]
            .into_iter()
            .map(|id| {
                (
                    id,
                    WatchingMetadata {
                        latest_episode_at: Some(now - 50 + u64::from(id)),
                        latest_episode: Some(6),
                        ..Default::default()
                    },
                )
            })
            .collect();
        let linked = BTreeSet::from([3]);
        let picks = |timestamp| {
            up_next(&library, &metadata, &linked, timestamp)
                .into_iter()
                .map(|(entry, reason)| (entry.media_id, reason))
                .collect::<Vec<_>>()
        };
        let release = Reason::Release(Release {
            episode: 5,
            confirmed: 6,
            aired_at: now - 49,
        });
        assert_eq!(
            picks(now),
            [(1, release), (3, Reason::Resume), (4, Reason::Backlog)]
        );
        assert_eq!(
            picks(now + 86_400),
            [(1, release), (3, Reason::Resume), (5, Reason::Backlog)]
        );
        assert!(
            picks(now + RECENT_AIRING - 50)
                .iter()
                .any(|(_, reason)| matches!(reason, Reason::Release(_)))
        );
        assert!(
            !picks(now + RECENT_AIRING - 49)
                .iter()
                .any(|(_, reason)| matches!(reason, Reason::Release(_)))
        );
    }
}
