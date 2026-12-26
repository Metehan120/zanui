//! A compact shelf for Library → Up Next.

use crate::frontend::i18n::tr;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use eframe::egui::{self, RichText, vec2};
use zanui::backend::{
    cache::storage::now,
    library::{Entry, Library, ListStatus, SyncFields},
    watching::WatchingMetadata,
};

use super::{
    ACCENT, MUTED, Zanui, card_menu,
    data::{entry_artwork, entry_page},
    preview::NavigationResponse,
    widgets::{self, Icon},
};

const RECENT_AIRING: u64 = 7 * 24 * 60 * 60;
const UNDO_WINDOW: Duration = Duration::from_secs(12);

pub(super) struct ProgressUndo {
    media_id: u32,
    owner_id: Option<u32>,
    removal_revision: u64,
    revision: u64,
    episode: u32,
    last_watched_at: Option<u64>,
    until: Instant,
}

impl ProgressUndo {
    fn log(
        library: &mut Library,
        media_id: u32,
        episode: u32,
        confirmed: u32,
        clock: Instant,
        timestamp: u64,
    ) -> Option<Self> {
        let owner_id = library.owner_id;
        let removal_revision = library.removal_revision;
        let entry = library.entry_mut(media_id)?;
        if next_to_log(entry, confirmed) != Some(episode) {
            return None;
        }
        let last_watched_at = entry.last_watched_at;
        entry.progress = episode;
        entry.last_watched_at = Some(timestamp);
        entry.mark_dirty(SyncFields::PROGRESS);
        Some(Self {
            media_id,
            owner_id,
            removal_revision,
            revision: entry.revision,
            episode,
            last_watched_at,
            until: clock + UNDO_WINDOW,
        })
    }

    fn available(&self, library: &Library, clock: Instant) -> bool {
        clock < self.until
            && library.owner_id == self.owner_id
            && library.removal_revision == self.removal_revision
            && library.entry(self.media_id).is_some_and(|entry| {
                !entry.is_manga()
                    && entry.revision == self.revision
                    && entry.progress == self.episode
            })
    }

    fn apply(self, library: &mut Library, clock: Instant) -> bool {
        if !self.available(library, clock) {
            return false;
        }
        if let Some(entry) = library.entry_mut(self.media_id) {
            entry.progress = self.episode - 1;
            entry.last_watched_at = self.last_watched_at;
            // An upload of the increment may already be in flight or acknowledged.
            entry.mark_dirty(SyncFields::PROGRESS);
            return true;
        }
        false
    }
}

fn next_to_log(entry: &Entry, confirmed: u32) -> Option<u32> {
    if entry.is_manga() || !matches!(entry.status, ListStatus::Watching | ListStatus::Repeating) {
        return None;
    }
    entry
        .progress
        .checked_add(1)
        .filter(|next| *next <= confirmed && *next <= entry.progress_total().unwrap_or(u32::MAX))
}

fn recent_release(
    entry: &Entry,
    metadata: &WatchingMetadata,
    timestamp: u64,
) -> Option<(u64, u32, u32)> {
    let aired = metadata.latest_episode_at.filter(|at| {
        *at > 0
            && timestamp
                .checked_sub(*at)
                .is_some_and(|age| age < RECENT_AIRING)
    })?;
    let confirmed = metadata.latest_episode?;
    Some((aired, confirmed, next_to_log(entry, confirmed)?))
}

fn eligible_resume(entry: &Entry) -> bool {
    entry.is_manga()
        && matches!(
            entry.status,
            ListStatus::Watching | ListStatus::Repeating | ListStatus::Planned
        )
}

fn backlog_pick(entries: &[Entry], exclude: Option<u32>, day: u64) -> Option<&Entry> {
    let mut planned: Vec<_> = entries
        .iter()
        .filter(|entry| entry.status == ListStatus::Planned && Some(entry.media_id) != exclude)
        .collect();
    planned.sort_unstable_by_key(|entry| entry.media_id);
    if planned.is_empty() {
        return None;
    }
    Some(planned[(day % planned.len() as u64) as usize])
}

enum Reason {
    Release { confirmed: u32, next: u32 },
    Resume { chapter: u32, page: usize },
    Backlog,
}

impl Reason {
    fn kicker(&self) -> &'static str {
        match self {
            Self::Release { .. } => tr!(recently_aired),
            Self::Resume { .. } => tr!(continue_reading),
            Self::Backlog => tr!(from_your_backlog),
        }
    }
}

enum Command {
    Details,
    Resume,
    Log { episode: u32, confirmed: u32 },
}

impl Zanui {
    pub(super) fn tonight(&mut self, ui: &mut egui::Ui) {
        if !self.workspace.ready {
            return;
        }
        let timestamp = now();
        let clock = Instant::now();
        if self
            .tonight_undo
            .as_ref()
            .is_some_and(|undo| !undo.available(&self.workspace.library, clock))
        {
            self.tonight_undo = None;
        }

        let library = &self.workspace.library;
        let release = library
            .entries
            .iter()
            .filter_map(|entry| {
                let metadata = self.workspace.watching_metadata(entry.media_id)?;
                let (aired, confirmed, next) = recent_release(entry, metadata, timestamp)?;
                Some((aired, entry, Reason::Release { confirmed, next }))
            })
            .max_by_key(|(aired, entry, _)| (*aired, std::cmp::Reverse(entry.media_id)));
        let resume_points = if library.entries.iter().any(eligible_resume) {
            self.reader.resume_points(ui.ctx())
        } else {
            &[]
        };
        let resume = resume_points
            .iter()
            .filter_map(|point| {
                let entry = library.entry(point.media_id)?;
                eligible_resume(entry).then_some((
                    entry,
                    Reason::Resume {
                        chapter: point.chapter,
                        page: point.page.saturating_add(1),
                    },
                ))
            })
            .max_by_key(|(entry, _)| {
                (
                    entry.last_watched_at.unwrap_or(entry.updated_at),
                    std::cmp::Reverse(entry.media_id),
                )
            });
        let backlog = backlog_pick(
            &library.entries,
            resume.as_ref().map(|(entry, _)| entry.media_id),
            timestamp / 86_400,
        );
        let mut cards = Vec::with_capacity(3);
        if let Some((_, entry, reason)) = release {
            cards.push((entry.clone(), reason));
        }
        if let Some((entry, reason)) = resume {
            cards.push((entry.clone(), reason));
        }
        if let Some(entry) = backlog {
            cards.push((entry.clone(), Reason::Backlog));
        }

        if cards.is_empty() && self.tonight_undo.is_none() {
            widgets::contextual_panel(ui).show(ui, |ui| {
                ui.label(RichText::new(tr!(nothing_queued_yet)).strong());
                ui.label(RichText::new(tr!(add_a_planned_title_follow_an_airing)).color(MUTED()));
            });
            return;
        }

        ui.push_id("tonight", |ui| {
            if let Some(undo) = &self.tonight_undo {
                ui.ctx()
                    .request_repaint_after(undo.until.saturating_duration_since(clock));
                let undone = widgets::contextual_panel(ui)
                    .inner_margin(10)
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(tr!(episode_logged; undo.episode)).color(ACCENT()),
                            );
                            widgets::secondary(ui, tr!(undo)).clicked()
                        })
                        .inner
                    })
                    .inner;
                if undone
                    && self
                        .tonight_undo
                        .take()
                        .is_some_and(|undo| undo.apply(&mut self.workspace.library, Instant::now()))
                {
                    self.workspace.changed();
                    ui.ctx().request_repaint();
                    return;
                }
                ui.add_space(10.0);
            }

            let gap = 14.0;
            let available = ui.available_width();
            let columns =
                (((available + gap) / (250.0 + gap)) as usize).clamp(1, cards.len().max(1));
            let width =
                ((available - gap * (columns - 1) as f32) / columns as f32).clamp(1.0, 470.0);
            for row in cards.chunks(columns) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for (entry, reason) in row {
                        ui.push_id((reason.kicker(), entry.media_id), |ui| {
                            ui.allocate_ui_with_layout(
                                vec2(width, 0.0),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| {
                                    self.tonight_card(ui, entry, reason);
                                },
                            );
                        });
                    }
                });
                ui.add_space(8.0);
            }
        });
    }

    fn tonight_card(&mut self, ui: &mut egui::Ui, entry: &Entry, reason: &Reason) {
        let title = self.workspace.title_language.select(
            &entry.title,
            entry.title_english.as_deref(),
            entry.title_romaji.as_deref(),
            entry.title_native.as_deref(),
        );
        let (detail, tooltip, label, icon, command) = match *reason {
            Reason::Release { confirmed, next } => (
                tr!(episode_confirmed_aired; confirmed = confirmed),
                tr!(confirmed_anilist_broadcast_not_a_guarantee_of),
                tr!(log_episode_next; next = next),
                Icon::Plus,
                Command::Log {
                    episode: next,
                    confirmed,
                },
            ),
            Reason::Resume { chapter, page } => (
                tr!(chapter_chapter_page_page; chapter = chapter, page = page),
                tr!(saved_page_in_your_local_reader),
                tr!(resume_reading).into(),
                Icon::Library,
                Command::Resume,
            ),
            Reason::Backlog => (
                if entry.is_manga() {
                    tr!(plan_to_read)
                } else {
                    tr!(plan_to_watch)
                }
                .into(),
                tr!(a_daily_pick_from_your_planned_titles),
                tr!(view_details).into(),
                Icon::Info,
                Command::Details,
            ),
        };
        let frame = widgets::contextual_panel(ui).inner_margin(14);
        let width = (ui.available_width() - frame.total_margin().sum().x).max(1.0);
        let selected = frame
            .show(ui, |ui| {
                ui.set_width(width);
                widgets::eyebrow(ui, reason.kicker());
                ui.add_space(7.0);
                let open = ui
                    .horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let mut open = false;
                        if width >= 140.0 {
                            let poster = self.images.paint_with_radius_zoomed(
                                ui,
                                &entry_artwork(&entry.image),
                                vec2(48.0, 68.0),
                                title,
                                8,
                            );
                            let cover = widgets::card_target(
                                ui,
                                poster.rect,
                                ui.make_persistent_id("cover"),
                                title,
                                8,
                            )
                            .on_hover_text(tr!(open_title_details));
                            card_menu::show_entry(&cover, entry);
                            open = cover.navigation_clicked();
                        }
                        ui.vertical(|ui| {
                            let title_link =
                                widgets::clamped_link(ui, title, 16.0, 2).on_hover_text(title);
                            card_menu::show_entry(&title_link, entry);
                            open |= title_link.navigation_clicked();
                            ui.add_space(3.0);
                            widgets::clamped_text(ui, &detail, 12.0, MUTED(), 2)
                                .on_hover_text(tooltip);
                        });
                        open
                    })
                    .inner;
                ui.add_space(8.0);
                let allow_log =
                    !matches!(command, Command::Log { .. }) || self.tonight_undo.is_none();
                let clicked = ui
                    .add_enabled_ui(allow_log, |ui| {
                        widgets::action(ui, icon, &label, !matches!(command, Command::Details))
                    })
                    .inner
                    .on_disabled_hover_text(tr!(undo_or_wait_for_the_last_progress))
                    .clicked();
                if clicked {
                    Some(command)
                } else if open {
                    Some(Command::Details)
                } else {
                    None
                }
            })
            .inner;
        match selected {
            Some(Command::Details) => self.open(ui.ctx(), Arc::new(entry_page(entry))),
            Some(Command::Resume) => self.reader.open(&entry_page(entry)),
            Some(Command::Log { episode, confirmed }) => {
                self.tonight_undo = ProgressUndo::log(
                    &mut self.workspace.library,
                    entry.media_id,
                    episode,
                    confirmed,
                    Instant::now(),
                    now(),
                );
                if self.tonight_undo.is_some() {
                    self.workspace.changed();
                    ui.ctx().request_repaint();
                }
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::cache::AnimePage;

    fn entry(id: usize, status: ListStatus) -> Entry {
        let mut entry = Entry::from_page(&AnimePage {
            id,
            episodes: Some(12),
            ..Default::default()
        });
        entry.status = status;
        entry
    }

    #[test]
    fn up_next_tab_and_title_click_open_library_details() {
        use crate::frontend::{View, configure_style, tests::run_ui};

        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let mut app = Zanui::empty(runtime);
        app.images.set_paused(true);
        app.workspace.ready = true;
        app.view = View::Library;
        let mut planned = entry(42, ListStatus::Planned);
        planned.title = "The next title".into();
        app.workspace.library.entries.push(planned);
        let ctx = egui::Context::default();
        configure_style(&ctx);
        let render = |app: &mut Zanui, events| {
            run_ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(1280.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.draw(ui),
            )
        };
        let text_position = |output: &egui::FullOutput, label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing label: {label}"))
        };
        let click_text = |app: &mut Zanui, label: &str| {
            render(app, vec![]);
            let pos = text_position(&render(app, vec![]), label);
            for pressed in [true, false] {
                render(
                    app,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        };
        assert!(!app.workspace.collection.is_up_next());
        render(&mut app, vec![]);
        let output = render(&mut app, vec![]);
        let all = text_position(&output, "All  1");
        let up_next = text_position(&output, "Up Next");
        assert!(all.x < up_next.x && (all.y - up_next.y).abs() < 1.0);
        assert!(text_position(&output, "My collection").y < up_next.y);
        click_text(&mut app, "Up Next");
        assert!(app.workspace.collection.is_up_next());
        click_text(&mut app, "The next title");
        assert_eq!(app.view, View::Detail);
        assert_eq!(app.detail.as_ref().unwrap().page.id, 42);
        app.go_back(&ctx);
        assert_eq!(app.view, View::Library);
        assert!(app.workspace.collection.is_up_next());
        click_text(&mut app, "All  1");
        assert!(!app.workspace.collection.is_up_next());
    }

    #[test]
    fn tonight_fits_compact_and_wide_themed_layouts() {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let mut app = Zanui::empty(runtime);
        app.images.set_paused(true);
        app.workspace.ready = true;
        for width in [280.0, 1200.0] {
            for dark in [false, true] {
                let ctx = egui::Context::default();
                super::super::configure_style(&ctx);
                ctx.set_visuals(if dark {
                    egui::Visuals::dark()
                } else {
                    egui::Visuals::light()
                });
                let _ = super::super::tests::run_pass(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(width, 640.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            let before = ui.next_widget_position();
                            app.workspace.library.entries.clear();
                            app.tonight(ui);
                            assert!(ui.next_widget_position().y > before.y);
                            let mut planned = entry(1, ListStatus::Planned);
                            planned.title = "A deliberately long backlog title that needs to wrap on compact screens".into();
                            app.workspace.library.entries.push(planned);
                            let right = ui.max_rect().right();
                            app.tonight(ui);
                            assert!(ui.next_widget_position().y > before.y);
                            assert!(ui.min_rect().right() <= right + 1.0, "Tonight overflow at {width}px (dark={dark})");
                        });
                    });
                    },
                );
            }
        }
    }

    #[test]
    fn release_requires_recent_confirmed_unlogged_progress_and_never_skips() {
        let mut entry = entry(1, ListStatus::Watching);
        entry.progress = 2;
        let mut metadata = WatchingMetadata {
            latest_episode_at: Some(100),
            latest_episode: Some(5),
            ..Default::default()
        };
        assert_eq!(recent_release(&entry, &metadata, 101), Some((100, 5, 3)));
        assert_eq!(recent_release(&entry, &metadata, 99), None);
        assert_eq!(recent_release(&entry, &metadata, 100 + RECENT_AIRING), None);
        entry.progress = 5;
        assert_eq!(recent_release(&entry, &metadata, 101), None);
        entry.progress = 2;
        metadata.latest_episode = None;
        assert_eq!(recent_release(&entry, &metadata, 101), None);
    }

    #[test]
    fn backlog_pick_rotates_stably_and_excludes_resume() {
        let entries = [
            entry(3, ListStatus::Planned),
            entry(1, ListStatus::Planned),
            entry(2, ListStatus::Watching),
        ];
        assert_eq!(backlog_pick(&entries, None, 0).unwrap().media_id, 1);
        assert_eq!(backlog_pick(&entries, None, 1).unwrap().media_id, 3);
        assert_eq!(backlog_pick(&entries, Some(1), 0).unwrap().media_id, 3);
    }

    #[test]
    fn undo_restores_progress_and_watch_time_without_reusing_a_revision() {
        let mut entry = entry(1, ListStatus::Watching);
        entry.progress = 4;
        entry.last_watched_at = Some(5);
        entry.sync_fields = SyncFields::NONE;
        let mut library = Library {
            entries: vec![entry],
            ..Default::default()
        };
        let clock = Instant::now();
        let undo = ProgressUndo::log(&mut library, 1, 5, 7, clock, 9).unwrap();
        let entry = library.entry_mut(1).unwrap();
        let revision = entry.revision;
        assert_eq!(entry.sync_fields, SyncFields::PROGRESS);
        entry.sync_fields = SyncFields::NONE;
        assert!(!undo.available(&library, clock + UNDO_WINDOW));
        assert!(undo.apply(&mut library, clock));
        let entry = library.entry(1).unwrap();
        assert_eq!((entry.progress, entry.last_watched_at), (4, Some(5)));
        assert_ne!(entry.revision, revision);
        assert_eq!(entry.sync_fields, SyncFields::PROGRESS);
        let undo = ProgressUndo::log(&mut library, 1, 5, 7, clock, 10).unwrap();
        library.entry_mut(1).unwrap().mark_dirty(SyncFields::NOTES);
        assert!(!undo.apply(&mut library, clock));
        assert_eq!(library.entry(1).unwrap().progress, 5);
    }
}
