//! The Up Next tab of the library: a new episode, a chapter that was left open and a planned title.

use std::{cell::RefCell, cmp::Reverse, collections::BTreeSet, rc::Rc, time::Instant};

use yoru::{
    NodeId, Ui,
    layout::{GridLayout, StackLayout},
    raw_elements::frame::Frame,
    utils::Size,
};
use zanui::backend::{
    cache::{MediaKind, storage::now},
    chapters::ChapterStore,
    library::{Entry, Library, ListStatus},
    watching::{cached_watching_metadata, watching_metadata},
};

use super::{
    Context, Route, Update, cache_then_parts,
    home::{eyebrow, open_on_click, panel, panel_fill},
    home_library::{self, Metadata, active, cover, entry_title, latest, valid},
    label, poster, replace, slot,
};
use crate::yoru_frontend::{
    CLEAR, failure,
    i18n::{fill as fill_template, tr},
    page, theme,
    workspace::{completed, submit_library},
};

mod progress;
use progress::{Edit, Outcome, Release, Snapshot, Undo};

const GAP: f32 = page::GAP;
const RECENT_AIRING: u64 = 7 * 86_400;

#[derive(Clone)]
struct View {
    cx: Context,
    root: NodeId,
    kind: Option<MediaKind>,
    state: Rc<RefCell<State>>,
    saved: Rc<dyn Fn(&Library)>,
}

struct State {
    library: Library,
    metadata: Metadata,
    linked_manga: BTreeSet<u32>,
    loading: bool,
    undo: Option<Undo>,
    saving_progress: bool,
    progress_error: Option<String>,
}

/// Calls `saved` with the library after an episode was logged or undone.
pub(in crate::yoru_frontend) fn mount(
    ui: &mut Ui,
    cx: &Context,
    kind: Option<MediaKind>,
    saved: impl Fn(&Library) + 'static,
) {
    let root = slot(ui);
    let context = cx.clone();
    home_library::load(ui, cx, root, move |ui, result| {
        let library = match result {
            Ok(library) => library,
            Err(error) => {
                return replace(ui, root, |ui| {
                    failure::note(ui, tr("home_library_load_failed"), &error, |_| {})
                });
            }
        };
        let anime: Vec<_> = library
            .entries
            .iter()
            .filter(|entry| kind != Some(MediaKind::Manga) && active(entry, MediaKind::Anime))
            .map(|entry| entry.media_id)
            .collect();
        let resumable = library.entries.iter().any(resume_eligible);
        let view = View {
            cx: context,
            root,
            kind,
            state: Rc::new(RefCell::new(State {
                library,
                metadata: Metadata::new(),
                linked_manga: BTreeSet::new(),
                loading: !anime.is_empty(),
                undo: None,
                saving_progress: false,
                progress_error: None,
            })),
            saved: Rc::new(saved),
        };
        view.draw(ui);
        if resumable && kind != Some(MediaKind::Anime) {
            view.load_linked(ui);
        }
        if !anime.is_empty() {
            view.load_airings(ui, anime);
        }
    });
}

impl View {
    /// The reader restores the exact page itself. This only finds titles with local chapters.
    fn load_linked(&self, ui: &mut Ui) {
        let view = self.clone();
        self.cx.task(
            ui,
            self.root,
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
                view.draw(ui);
            },
        );
    }

    fn load_airings(&self, ui: &mut Ui, ids: Vec<u32>) {
        let view = self.clone();
        let cached = ids.clone();
        cache_then_parts(
            ui,
            &self.cx,
            self.root,
            async move { cached_watching_metadata(&cached).await },
            move |parts| async move {
                watching_metadata(&ids, |items| parts.show(items.to_vec())).await
            },
            move |ui, update| {
                {
                    let mut state = view.state.borrow_mut();
                    let items = match update {
                        Update::Preview(items) => Some(items),
                        Update::Finished(result) => {
                            state.loading = false;
                            result.ok()
                        }
                    };
                    // A part must not hide what the cache already had.
                    let items = items.into_iter().flatten();
                    state
                        .metadata
                        .extend(items.map(|item| (item.media_id, item)));
                }
                view.draw(ui);
            },
        );
    }

    fn draw(&self, ui: &mut Ui) {
        let mut state = self.state.borrow_mut();
        if state
            .undo
            .is_some_and(|undo| !undo.available(&state.library, Instant::now()))
        {
            state.undo = None;
        }
        replace(ui, self.root, |ui| {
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
            let picks = up_next(
                &state.library,
                &state.metadata,
                &state.linked_manga,
                self.kind,
                now(),
            );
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
                    self.draw(ui);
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
            .task(ui, self.root, completed(write), move |ui, result| {
                let mut state = view.state.borrow_mut();
                state.saving_progress = false;
                let saved = match result {
                    Ok((library, outcome)) => {
                        (view.saved)(&library);
                        state.library = library;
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
                view.draw(ui);
                if saved && let Some(undo) = undo {
                    view.expire_undo(ui, undo.deadline);
                }
            });
        self.draw(ui);
    }

    fn expire_undo(&self, ui: &mut Ui, deadline: Instant) {
        let view = self.clone();
        ui.after(
            self.root,
            deadline.saturating_duration_since(Instant::now()),
            move |ui, _| {
                if view
                    .state
                    .borrow()
                    .undo
                    .is_some_and(|undo| undo.deadline == deadline)
                {
                    view.draw(ui);
                }
            },
        );
    }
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
    kind: Option<MediaKind>,
    timestamp: u64,
) -> Vec<(&'a Entry, Reason)> {
    let entries = || {
        let wanted = |entry: &&Entry| kind.is_none_or(|kind| kind == entry.media_kind);
        library.entries.iter().filter(wanted)
    };
    let release = entries()
        .filter_map(|entry| {
            let item = metadata.get(&entry.media_id)?;
            Some((entry, Release::for_entry(entry, item, timestamp)?))
        })
        .max_by_key(|(entry, release)| (release.aired_at, Reverse(entry.media_id)));
    let resume = entries()
        .filter(|entry| resume_eligible(entry) && linked.contains(&entry.media_id))
        .max_by_key(|entry| (latest(entry), Reverse(entry.media_id)));
    let mut planned: Vec<_> = entries()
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
                            poster(ui, cx, cover(entry), 60.0, 85.0);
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
    use zanui::backend::{cache::AnimePage, watching::WatchingMetadata};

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
            up_next(&library, &metadata, &linked, None, timestamp)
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

    #[test]
    fn choosing_anime_or_manga_leaves_the_other_out() {
        let library = Library {
            entries: vec![
                entry(3, MediaKind::Manga, ListStatus::Watching, 10),
                entry(4, MediaKind::Anime, ListStatus::Planned, 10),
            ],
            ..Default::default()
        };
        let linked = BTreeSet::from([3]);
        let picks = |kind| {
            up_next(&library, &Metadata::new(), &linked, kind, 0)
                .into_iter()
                .map(|(entry, _)| entry.media_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(picks(None), [3, 4]);
        assert_eq!(picks(Some(MediaKind::Anime)), [4]);
        assert_eq!(picks(Some(MediaKind::Manga)), [3]);
    }
}
