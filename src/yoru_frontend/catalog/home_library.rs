use crate::yoru_frontend::i18n::{fill as fill_template, tr};
use std::{cell::RefCell, cmp::Reverse, collections::BTreeMap, rc::Rc, time::Duration};

use yoru::{
    NodeId, Ui,
    layout::{Align, StackLayout},
    raw_elements::frame::Frame,
    utils::Size,
};
use zanui::backend::{
    cache::{AnimePage, MediaKind, storage::now},
    library::{Entry, Library, LibraryStore, ListStatus},
    settings::{ContinueWatchingSort, TitleLanguage},
    watching::{WatchingMetadata, cached_watching_metadata, watching_metadata},
};

use super::{Context, Update, cache_then_parts, label, poster, replace, slot};
use crate::yoru_frontend::{
    controls::ButtonHandle,
    jumps::{Anchor, Jump},
    page, theme,
    workspace::{ProgressStep, card, completed, submit_library},
};

use super::{
    feed::rail::Rail,
    home::{
        SLOT_GAP, arrows, follow, home_width, open_on_click, panel, panel_fill, section_title,
        space,
    },
};

pub(super) const SPACE_ABOVE: f32 = page::SECTION - SLOT_GAP;
const BATCH: usize = 10;
const GAP: f32 = page::GAP;
const CARD_HEIGHT: f32 = 196.0;
pub(super) type Metadata = BTreeMap<u32, WatchingMetadata>;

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
    cards: NodeId,
    ranking: NodeId,
    arrows: Option<[ButtonHandle; 2]>,
    state: Rc<RefCell<State>>,
}

struct State {
    library: Rc<Library>,
    saving_progress: bool,
    sort: ContinueWatchingSort,
    metadata: Metadata,
    ranking_error: bool,
    loading: bool,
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
        if !library.entries.iter().any(|entry| active(entry, media)) {
            return;
        }
        let manga = media == MediaKind::Manga;
        // Only anime can be sorted by what these say.
        let anime_ids: Vec<_> = library
            .entries
            .iter()
            .filter(|entry| !manga && active(entry, media))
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
            saving_progress: false,
            sort,
            metadata: Metadata::new(),
            ranking_error: false,
            loading: !anime_ids.is_empty(),
            offset: 0.0,
            limit: BATCH,
            order: None,
        }));
        let mut picker = None;
        let mut sections = anchor.sections(8.0);
        sections.track(space(ui, SPACE_ABOVE));
        sections.mark(
            ui,
            cx,
            if manga {
                Jump::ContinueReading
            } else {
                Jump::ContinueWatching
            },
        );
        let mut arrows = None;
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .align(Align::Center)
                .gap(8.0),
            |ui| {
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(2.0),
                    |ui| {
                        let (title, about) = if manga {
                            (tr("continue_reading"), tr("continue_reading_subtitle"))
                        } else {
                            (
                                tr("continue_watching_title"),
                                tr("continue_watching_subtitle"),
                            )
                        };
                        section_title(ui, title, Size::Fill);
                        theme::text(about)
                            .color(theme::muted())
                            .max_lines(1)
                            .ellipsis()
                            .selectable(false)
                            .build(ui);
                    },
                );
                if !manga {
                    picker = Some(
                        theme::dropdown(
                            ContinueWatchingSort::ALL.map(ContinueWatchingSort::label),
                            180.0,
                        )
                        .selected(
                            ContinueWatchingSort::ALL
                                .iter()
                                .position(|sort| *sort == state.borrow().sort)
                                .unwrap_or(1),
                        )
                        .build(ui),
                    );
                }
                arrows = Some(self::arrows(ui));
            },
        );
        let ranking = slot(ui);
        let cards = slot(ui);
        let view = View {
            cx: cx.clone(),
            media,
            cards,
            ranking,
            arrows,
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
        view.draw_continue(ui);
        if !anime_ids.is_empty() {
            let cached_ids = anime_ids.clone();
            cache_then_parts(
                ui,
                cx,
                ranking,
                async move { cached_watching_metadata(&cached_ids).await },
                move |parts| async move {
                    watching_metadata(&anime_ids, |items| parts.show(items.to_vec())).await
                },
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
                            // A part must not hide what the cache already had.
                            let items = items.into_iter().map(|item| (item.media_id, item));
                            state.metadata.extend(items);
                        }
                    }
                    view.draw_continue(ui);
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
            let mut arrows = self
                .arrows
                .map(|arrows| follow(ui, &self.cx, &rail, arrows, width + GAP));

            ui.on_update(scroll.root, move |ui, _| {
                if let Some(arrows) = &mut arrows {
                    arrows(ui, true);
                }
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
        });
    }

    fn step_progress(&self, ui: &mut Ui, id: u32, step: ProgressStep) {
        {
            let mut state = self.state.borrow_mut();
            if state.saving_progress {
                return;
            }
            state.saving_progress = true;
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
            .task(ui, self.cards, completed(write), move |ui, result| {
                view.state.borrow_mut().saving_progress = false;
                match result {
                    Ok(library) => {
                        view.state.borrow_mut().library = Rc::new(library);
                        view.draw_continue(ui);
                    }
                    Err(error) => view.cx.notifications.push_as(
                        ui,
                        crate::yoru_frontend::notifications::Kind::Problem,
                        tr("my_library"),
                        tr("home_progress_save_failed").replace("{error}", &error),
                    ),
                }
            });
    }
}

pub(super) fn valid(entry: &Entry) -> bool {
    (1..=i32::MAX as u32).contains(&entry.media_id)
}

pub(super) fn active(entry: &Entry, media: MediaKind) -> bool {
    valid(entry)
        && entry.media_kind == media
        && matches!(entry.status, ListStatus::Watching | ListStatus::Repeating)
}

pub(super) fn latest(entry: &Entry) -> u64 {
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

pub(super) fn entry_title(entry: &Entry, language: TitleLanguage) -> &str {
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
        image: cover(entry).map(str::to_owned),
        episodes: count(entry.episodes),
        chapters: count(entry.chapters),
        volumes: count(entry.volumes),
        ..Default::default()
    }
}

pub(super) fn cover(entry: &Entry) -> Option<&str> {
    Some(entry.image.as_str()).filter(|url| !url.trim().is_empty())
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
                        poster(ui, cx, cover(entry), 66.0, 94.0);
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
        assert_eq!(card_width(736.0), 360.0);
        assert_eq!(card_width(1112.0), 360.0);
        assert_eq!(card_width(1800.0), 520.0);
    }
}
