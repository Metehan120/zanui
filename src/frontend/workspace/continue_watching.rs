use super::{Message, Workspace};
use crate::frontend::widgets::ComboBoxRipple;
use crate::frontend::{
    ACCENT, MUTED, TEXT,
    data::{entry_artwork, entry_page},
    eyebrow,
    images::Images,
    widgets::{
        self, contextual_panel,
        progress_stepper::{Step, StepButton},
    },
};
use crate::frontend::{data::library_status_label, i18n::tr, preview::NavigationResponse};
use eframe::egui::{self, RichText, vec2};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use tokio::task::JoinHandle;
use zanui::backend::{
    cache::AnimePage,
    library::{Entry, ListStatus},
    settings::ContinueWatchingSort,
    watching::WatchingMetadata,
};

#[derive(Default)]
pub(super) struct SortMetadata {
    ids: Vec<u32>,
    items: BTreeMap<u32, WatchingMetadata>,
    generation: u64,
    loading: bool,
    ready_at: Option<Instant>,
    error: Option<String>,
    task: Option<JoinHandle<()>>,
}

impl Drop for SortMetadata {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

fn sort_entries(
    entries: &mut [&Entry],
    sort: ContinueWatchingSort,
    metadata: &BTreeMap<u32, WatchingMetadata>,
) {
    use std::cmp::Reverse;
    entries.sort_by_key(|entry| {
        let watched = entry.last_watched_at.unwrap_or(entry.updated_at);
        let rank = match sort {
            ContinueWatchingSort::LatestWatched => Some(watched),
            ContinueWatchingSort::LatestEpisode => metadata
                .get(&entry.media_id)
                .and_then(|item| item.latest_episode_at),
            ContinueWatchingSort::Trending => metadata
                .get(&entry.media_id)
                .map(|item| u64::from(item.trending)),
        };
        (Reverse(rank), Reverse(watched), entry.media_id)
    });
}

fn active_entry(entry: &Entry, manga: bool) -> bool {
    entry.is_manga() == manga
        && matches!(entry.status, ListStatus::Watching | ListStatus::Repeating)
}

fn watch_sort_label(sort: ContinueWatchingSort) -> &'static str {
    match sort {
        ContinueWatchingSort::LatestEpisode => tr!(watch_sort_release),
        ContinueWatchingSort::LatestWatched => tr!(watch_sort_watched),
        ContinueWatchingSort::Trending => tr!(trending),
    }
}

fn watch_next(manga: bool, next: u32) -> String {
    if manga {
        tr!(watch_next_chapter; next = next)
    } else {
        tr!(watch_next_episode; next = next)
    }
}

fn airing_countdown(entry: &Entry, now: u64) -> Option<String> {
    if entry.is_manga() {
        return None;
    }
    let next = entry.next_airing.as_ref()?;
    (next.episode > 0 && next.airing_at > i64::try_from(now).unwrap_or(i64::MAX)).then(|| {
        tr!(watch_next_airing;
            crate::frontend::anime_info::countdown(next.airing_at, now)
        )
    })
}

impl Workspace {
    pub fn invalidate_watching_metadata(&mut self) {
        let state = &mut self.watching_metadata;
        if let Some(task) = state.task.take() {
            task.abort();
        }
        state.generation = state.generation.wrapping_add(1);
        state.loading = false;
        state.ready_at = None;
        state.error = None;
        state.items.clear();
    }

    pub fn refresh_watching_metadata(&mut self, ctx: &egui::Context) {
        // Airing notifications need this metadata regardless of the shelf's sort order.
        if !self.ready {
            return;
        }
        let mut ids: Vec<_> = self
            .library
            .entries
            .iter()
            .filter(|entry| active_entry(entry, false))
            .map(|entry| entry.media_id)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            if !self.watching_metadata.ids.is_empty() {
                self.invalidate_watching_metadata();
                self.watching_metadata.ids.clear();
            }
            return;
        }
        let state = &mut self.watching_metadata;
        if state.ids == ids {
            if state.loading {
                return;
            }
            if let Some(deadline) = state.ready_at.filter(|deadline| *deadline > Instant::now()) {
                ctx.request_repaint_after(deadline.saturating_duration_since(Instant::now()));
                return;
            }
        }
        let entries: Vec<_> = self
            .library
            .entries
            .iter()
            .filter(|entry| active_entry(entry, false))
            .cloned()
            .collect();
        if let Some(task) = state.task.take() {
            task.abort();
        }
        state.generation = state.generation.wrapping_add(1);
        let generation = state.generation;
        state.items.retain(|id, _| ids.binary_search(id).is_ok());
        state.ids.clone_from(&ids);
        state.loading = true;
        state.error = None;
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        state.task = Some(self.runtime.spawn(async move {
            let result = crate::frontend::request_timeout::run_background(async {
                if let Some(items) =
                    zanui::backend::watching::cached_watching_metadata_for_entries(&entries).await
                {
                    let _ = sender.send(Message::WatchingMetadata {
                        generation,
                        finished: false,
                        result: Ok(items),
                    });
                    ctx.request_repaint();
                }
                zanui::backend::watching::watching_metadata_for_entries(&entries).await
            })
            .await;
            let _ = sender.send(Message::WatchingMetadata {
                generation,
                finished: true,
                result,
            });
            ctx.request_repaint();
        }));
    }

    pub(super) fn accept_watching_metadata(
        &mut self,
        generation: u64,
        finished: bool,
        result: Result<Vec<WatchingMetadata>, String>,
    ) {
        if generation != self.watching_metadata.generation || !self.watching_metadata.loading {
            return;
        }
        if let Ok(items) = &result {
            self.observe_notification_releases(items, zanui::backend::cache::storage::now());
        }
        let state = &mut self.watching_metadata;
        match result {
            Ok(items) => {
                state.items = items
                    .into_iter()
                    .map(|item| (item.media_id, item))
                    .collect()
            }
            Err(error) => {
                if self.notifications.notify_background_metadata_errors {
                    if error == crate::frontend::request_timeout::TIMEOUT_MESSAGE {
                        crate::frontend::request_timeout::report_timeout();
                    } else {
                        self.notifications.push("Metadata error", error.clone());
                    }
                }
                state.error = Some(error);
            }
        }
        if finished {
            state.loading = false;
            state.task = None;
            let retry = if state.error.is_some() {
                Duration::from_secs(60)
            } else {
                zanui::backend::cache::storage::CACHE_TTL
            };
            state.ready_at = Some(Instant::now() + retry);
        }
    }

    pub(in crate::frontend) fn watching_metadata(
        &self,
        media_id: u32,
    ) -> Option<&WatchingMetadata> {
        self.watching_metadata.items.get(&media_id)
    }

    pub fn continue_watching(
        &mut self,
        ui: &mut egui::Ui,
        images: &mut Images,
    ) -> Option<AnimePage> {
        self.continue_media(ui, images, false)
    }

    /// Manga-only shelf, ordered by the most recent chapter or volume increase.
    /// Returns a media-aware page for the same navigation path as Continue Watching.
    pub fn continue_reading(
        &mut self,
        ui: &mut egui::Ui,
        images: &mut Images,
    ) -> Option<AnimePage> {
        self.continue_media(ui, images, true)
    }

    pub(in crate::frontend) fn has_continue_media(&self, manga: bool) -> bool {
        self.library
            .entries
            .iter()
            .any(|entry| active_entry(entry, manga))
    }

    fn continue_media(
        &mut self,
        ui: &mut egui::Ui,
        images: &mut Images,
        manga: bool,
    ) -> Option<AnimePage> {
        if !self.has_continue_media(manga) {
            return None;
        }
        let mut open = None;
        ui.add_space(24.0);
        use crate::frontend::jumps::{self, Jump};
        jumps::anchor(
            ui,
            if manga {
                Jump::ContinueReading
            } else {
                Jump::ContinueWatching
            },
        );
        eyebrow(
            ui,
            if manga {
                tr!(continue_reading_heading)
            } else {
                tr!(continue_watching_heading)
            },
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new(if manga {
                tr!(continue_reading)
            } else {
                tr!(continue_watching_title)
            })
            .size(23.0)
            .strong(),
        );
        ui.label(
            RichText::new(if manga {
                tr!(continue_reading_subtitle)
            } else {
                tr!(continue_watching_subtitle)
            })
            .color(MUTED()),
        );
        ui.add_space(10.0);
        let previous_sort = self.continue_watching_sort;
        if !manga {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(tr!(sort_by)).small().color(MUTED()));
                egui::ComboBox::from_id_salt("continue-watching-sort")
                    .width(190.0)
                    .selected_text(watch_sort_label(self.continue_watching_sort))
                    .show_ui_with_ripple(ui, |ui| {
                        for sort in ContinueWatchingSort::ALL {
                            ui.selectable_value(
                                &mut self.continue_watching_sort,
                                sort,
                                watch_sort_label(sort),
                            );
                        }
                    })
                    .response
                    .on_hover_text(match self.continue_watching_sort {
                        ContinueWatchingSort::LatestEpisode => tr!(watch_sort_release_hint),
                        ContinueWatchingSort::LatestWatched => tr!(watch_sort_watched_hint),
                        ContinueWatchingSort::Trending => tr!(watch_sort_trending_hint),
                    });
                if self.continue_watching_sort != ContinueWatchingSort::LatestWatched
                    && self.watching_metadata.loading
                {
                    ui.spinner();
                }
            });
            if previous_sort != self.continue_watching_sort {
                self.refresh_watching_metadata(ui.ctx());
            }
            if self.continue_watching_sort != ContinueWatchingSort::LatestWatched {
                if let Some(error) = &self.watching_metadata.error {
                    ui.label(
                        RichText::new(tr!(watch_ranking_failed))
                            .small()
                            .color(MUTED()),
                    )
                    .on_hover_text(error);
                } else if self.watching_metadata.items.is_empty() && self.watching_metadata.loading
                {
                    ui.label(
                        RichText::new(tr!(watch_ranking_loading))
                            .small()
                            .color(MUTED()),
                    );
                }
            }
        }
        ui.add_space(16.0);
        let mut entries: Vec<_> = self
            .library
            .entries
            .iter()
            .filter(|entry| active_entry(entry, manga))
            .collect();
        sort_entries(
            &mut entries,
            if manga {
                ContinueWatchingSort::LatestWatched
            } else {
                self.continue_watching_sort
            },
            &self.watching_metadata.items,
        );
        let shelf_id = if manga {
            "continue-reading"
        } else {
            "continue-watching"
        };
        let limit_id = ui.scope_id().with(if manga {
            "continue-reading-limit"
        } else {
            "continue-watching-limit"
        });
        let mut limit = ui
            .data(|data| data.get_temp::<usize>(limit_id))
            .unwrap_or(10);
        if previous_sort != self.continue_watching_sort {
            limit = 10;
        }
        let columns = ((ui.available_width() + 14.0) / 374.0)
            .floor()
            .clamp(1.0, 3.0) as usize;
        let width = ((ui.available_width() - 14.0 * (columns - 1) as f32) / columns as f32)
            .clamp(1.0, 520.0);
        let now = zanui::backend::cache::storage::now();
        let header_height = self.watching_header_height(ui, &entries, width, manga, now);
        let total = entries.len();
        let entries: Vec<_> = entries.into_iter().take(limit).cloned().collect();
        let scroll = egui::ScrollArea::horizontal()
            .id_salt(if manga {
                "continue-reading-scroll"
            } else {
                "continue-watching-scroll"
            })
            .scroll_source(widgets::background_scroll_source(ui.ctx()))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    for entry in &entries {
                        ui.push_id((shelf_id, entry.media_id), |ui| {
                            ui.allocate_ui_with_layout(
                                vec2(width, 0.0),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| {
                                    if let Some(page) = self.watching_card(
                                        ui,
                                        images,
                                        entry,
                                        width,
                                        header_height,
                                        now,
                                    ) {
                                        open = Some(page);
                                    }
                                },
                            );
                        });
                    }
                });
            });
        if limit < total && crate::frontend::listing::near_horizontal_end(ui, &scroll) {
            limit = limit.saturating_add(10);
            ui.ctx().request_repaint();
        }
        ui.data_mut(|data| data.insert_temp(limit_id, limit));
        ui.add_space(14.0);
        open
    }

    fn watching_header_height(
        &self,
        ui: &egui::Ui,
        entries: &[&Entry],
        width: f32,
        manga: bool,
        now: u64,
    ) -> f32 {
        // Include entries beyond the current limit so pagination doesn't shift existing cards.
        let content_width = (width - 114.0).max(1.0);
        ui.fonts_mut(|fonts| {
            entries
                .iter()
                .map(|item| {
                    let title = self.title_language.select(
                        &item.title,
                        item.title_english.as_deref(),
                        item.title_romaji.as_deref(),
                        item.title_native.as_deref(),
                    );
                    let mut job = egui::text::LayoutJob::simple(
                        title.to_owned(),
                        egui::FontId::proportional(16.0),
                        TEXT(),
                        content_width,
                    );
                    job.wrap.max_rows = 2;
                    let mut height = fonts.layout_job(job).size().y + 8.0;
                    for (text, size) in [
                        (watch_next(manga, item.progress.saturating_add(1)), 13.0),
                        (
                            if manga {
                                tr!(library_rereading)
                            } else {
                                tr!(watch_rewatching)
                            }
                            .to_owned(),
                            11.0,
                        ),
                    ] {
                        height += fonts
                            .layout(
                                text,
                                egui::FontId::proportional(size),
                                TEXT(),
                                content_width,
                            )
                            .size()
                            .y
                            + ui.spacing().item_spacing.y;
                    }
                    if let Some(text) = airing_countdown(item, now) {
                        height += fonts
                            .layout(
                                text,
                                egui::FontId::proportional(12.0),
                                TEXT(),
                                content_width,
                            )
                            .size()
                            .y
                            + ui.spacing().item_spacing.y;
                    }
                    (height + 24.0).max(94.0)
                })
                .fold(94.0_f32, f32::max)
        })
    }

    fn watching_card(
        &mut self,
        ui: &mut egui::Ui,
        images: &mut Images,
        entry: &Entry,
        width: f32,
        header_height: f32,
        now: u64,
    ) -> Option<AnimePage> {
        let title = self.title_language.select(
            &entry.title,
            entry.title_english.as_deref(),
            entry.title_romaji.as_deref(),
            entry.title_native.as_deref(),
        );
        let manga = entry.is_manga();
        let action_labels = if manga {
            [tr!(watch_chapter_minus), tr!(watch_chapter_plus)]
        } else {
            [tr!(watch_episode_minus), tr!(watch_episode_plus)]
        };
        let total = entry.progress_total().filter(|total| *total > 0);
        let caught_up = total.is_some_and(|total| entry.progress >= total);
        let next = entry.progress.saturating_add(1);
        let countdown = airing_countdown(entry, now);
        let mut open = false;
        let mut watched = false;
        let mut decrement = false;
        contextual_panel(ui).inner_margin(16).show(ui, |ui| {
            ui.set_width((width - 34.0).max(1.0));
            ui.style_mut().interaction.selectable_labels = false;
            let header_top = ui.cursor().top();
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                let poster = images.paint_with_radius_zoomed(
                    ui,
                    &entry_artwork(&entry.image),
                    vec2(66.0, 94.0),
                    title,
                    8,
                );
                let cover =
                    widgets::card_target(ui, poster.rect, ui.make_persistent_id("cover"), title, 8)
                        .on_hover_text(if manga {
                            tr!(watch_open_manga_hint)
                        } else {
                            tr!(watch_open_anime_hint)
                        });
                crate::frontend::card_menu::show_entry(&cover, entry);
                open |= cover.navigation_clicked();
                let content_width = ui.available_width().max(1.0);
                ui.allocate_ui_with_layout(
                    vec2(content_width, 94.0),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        ui.set_width(content_width);
                        let mut job = egui::text::LayoutJob::simple(
                            title.to_owned(),
                            egui::FontId::proportional(16.0),
                            TEXT(),
                            content_width,
                        );
                        job.wrap.max_rows = 2;
                        job.wrap.overflow_character = Some('…');
                        let label = ui
                            .add(egui::Label::new(job).wrap().sense(egui::Sense::click()))
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(title);
                        crate::frontend::card_menu::show_entry(&label, entry);
                        open |= label.navigation_clicked();
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(if caught_up {
                                tr!(watch_caught_up).into()
                            } else {
                                watch_next(manga, next)
                            })
                            .size(13.0)
                            .color(ACCENT()),
                        );
                        ui.label(
                            RichText::new(if !manga && entry.status == ListStatus::Repeating {
                                tr!(watch_rewatching)
                            } else {
                                library_status_label(entry.status, Some(entry.media_kind))
                            })
                            .size(11.0)
                            .color(MUTED()),
                        );
                        if let Some(text) = &countdown {
                            ui.add(
                                egui::Label::new(RichText::new(text).size(12.0).color(ACCENT()))
                                    .wrap(),
                            )
                            .on_hover_text(tr!(watch_airing_hint));
                            let remaining = (entry.next_airing.as_ref().unwrap().airing_at as u64)
                                .saturating_sub(now);
                            ui.ctx()
                                .request_repaint_after(Duration::from_secs(remaining.clamp(1, 60)));
                        }
                    },
                );
            });
            ui.add_space((header_top + header_height - ui.cursor().top()).max(0.0));
            ui.add_space(12.0);
            let fraction = total
                .map_or(0.0, |total| entry.progress as f32 / total as f32)
                .clamp(0.0, 1.0);
            let progress_id = ui.make_persistent_id(if manga {
                "chapter-progress"
            } else {
                "episode-progress"
            });
            let fraction = if ui.is_rect_visible(ui.min_rect()) {
                ui.ctx()
                    .animate_value_with_time(progress_id, fraction, 0.24)
            } else {
                fraction
            };
            ui.scope(|ui| {
                ui.visuals_mut().extreme_bg_color = if ui.visuals().dark_mode {
                    egui::Color32::from_white_alpha(42)
                } else {
                    egui::Color32::from_black_alpha(42)
                };
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .desired_width(ui.available_width())
                        .desired_height(5.0)
                        .fill(ACCENT()),
                );
            });
            ui.add_space(10.0);
            let progress = total.map_or_else(
                || {
                    if manga {
                        tr!(watch_chapters_read; entry.progress)
                    } else {
                        tr!(watch_episodes_watched; entry.progress)
                    }
                },
                |total| {
                    if manga {
                        tr!(watch_chapters_read_total; entry.progress, total = total)
                    } else {
                        tr!(watch_episodes_watched_total; entry.progress, total = total)
                    }
                },
            );
            let remaining = total.map_or_else(
                || tr!(watch_ongoing).to_owned(),
                |total| {
                    let remaining = total.saturating_sub(entry.progress);
                    match (manga, remaining == 1) {
                        (true, true) => tr!(watch_chapter_left; remaining = remaining),
                        (true, false) => tr!(watch_chapters_left; remaining = remaining),
                        (false, true) => tr!(watch_episode_left; remaining = remaining),
                        (false, false) => tr!(watch_episodes_left; remaining = remaining),
                    }
                },
            );
            let (metadata_size, action_widths) = ui.fonts_mut(|fonts| {
                let progress = fonts.layout_no_wrap(
                    progress.clone(),
                    egui::FontId::proportional(12.0),
                    TEXT(),
                );
                let remaining = fonts.layout_no_wrap(
                    remaining.clone(),
                    egui::FontId::proportional(11.0),
                    MUTED(),
                );
                (
                    vec2(
                        progress.size().x.max(remaining.size().x),
                        progress.size().y + ui.spacing().item_spacing.y + remaining.size().y,
                    ),
                    action_labels.map(|label| {
                        // Match action's 13px label plus icon/padding allowance.
                        fonts
                            .layout_no_wrap(
                                label.to_owned(),
                                egui::FontId::proportional(13.0),
                                TEXT(),
                            )
                            .size()
                            .x
                            + 52.0
                    }),
                )
            });
            let available = ui.available_width();
            let action_gap = 6.0;
            let footer_gap = 12.0;
            let actions_width = action_widths.iter().sum::<f32>() + action_gap;
            let separate_actions = available < actions_width;
            let stacked = available < metadata_size.x + footer_gap + actions_width;
            let actions_height = if separate_actions { 82.0 } else { 38.0 };
            let footer_height = if stacked {
                metadata_size.y + footer_gap + actions_height
            } else {
                metadata_size.y.max(actions_height)
            };
            // Allocate the envelope first: zero-height horizontal layouts center
            // against an expanding cursor, not against the final footer height.
            let (_, footer) = ui.allocate_space(vec2(available, footer_height));
            let metadata_top = if stacked {
                footer.top()
            } else {
                footer.center().y - metadata_size.y * 0.5
            };
            let mut metadata_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("footer-metadata")
                    .max_rect(egui::Rect::from_min_size(
                        egui::pos2(footer.left(), metadata_top),
                        vec2(available, metadata_size.y),
                    ))
                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
            );
            metadata_ui
                .add(egui::Label::new(RichText::new(progress).size(12.0).color(TEXT())).wrap());
            metadata_ui
                .add(egui::Label::new(RichText::new(remaining).size(11.0).color(MUTED())).wrap());

            let actions_top = if stacked {
                footer.bottom() - actions_height
            } else {
                footer.center().y - actions_height * 0.5
            };
            let mut action_left = footer.right() - actions_width;
            for (index, (step, label, tooltip)) in [
                (
                    Step::Decrement,
                    action_labels[0],
                    if manga {
                        tr!(watch_chapter_remove_hint)
                    } else {
                        tr!(watch_episode_remove_hint)
                    }
                    .to_owned(),
                ),
                (
                    Step::Increment,
                    action_labels[1],
                    if manga {
                        tr!(watch_chapter_add_hint; next = next)
                    } else {
                        tr!(watch_episode_add_hint; next = next)
                    },
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let left = if separate_actions {
                    footer.right() - action_widths[index]
                } else {
                    action_left
                };
                let top = actions_top
                    + if separate_actions {
                        index as f32 * 44.0
                    } else {
                        0.0
                    };
                let mut action_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt(("footer-action", index))
                        .max_rect(egui::Rect::from_min_size(
                            egui::pos2(left, top),
                            vec2(action_widths[index], 38.0),
                        ))
                        .layout(egui::Layout::top_down(egui::Align::LEFT)),
                );
                let clicked = step
                    .show(
                        &mut action_ui,
                        entry.progress,
                        total,
                        StepButton::Action(label),
                    )
                    .on_hover_text(tooltip)
                    .clicked();
                match step {
                    Step::Decrement => decrement = clicked,
                    Step::Increment => watched = clicked,
                }
                action_left += action_widths[index] + action_gap;
            }
        });
        if decrement
            && let Some(local) = self.library.entry_mut(entry.media_id)
            && local.progress > 0
        {
            local.progress = local.progress.saturating_sub(1);
            local.normalize();
            local.mark_dirty();
            self.changed();
        }
        if watched {
            if let Some(local) = self.library.entry_mut(entry.media_id) {
                local.progress = local.progress.saturating_add(1);
                local.normalize();
                local.last_watched_at = Some(zanui::backend::cache::storage::now());
                local.mark_dirty();
            }
            self.changed();
        }
        open.then(|| entry_page(entry))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn setup() -> (Workspace, Images) {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let mut workspace = Workspace::new(Arc::clone(&runtime));
        for id in 1..=3 {
            let entry = workspace.library.add(&AnimePage {
                id,
                title: format!("Continue watching anime {id}"),
                episodes: Some(12),
                ..Default::default()
            });
            entry.status = ListStatus::Watching;
            entry.progress = 3;
        }
        let mut images = Images::new(runtime);
        images.set_paused(true);
        (workspace, images)
    }

    #[test]
    fn shelf_renders_japanese_and_turkish_progress_controls() {
        use crate::frontend::i18n::with_language;
        use zanui::backend::settings::UiLanguage;

        for (language, expected) in [
            (
                UiLanguage::Japanese,
                [
                    "続きから見る",
                    "最近見た順",
                    "次は第4話",
                    "視聴中",
                    "視聴済み +1話",
                ],
            ),
            (
                UiLanguage::Turkish,
                [
                    "Kaldığın yerden devam et",
                    "Son izlenen",
                    "Sırada · 4. bölüm",
                    "İzleniyor",
                    "İzlendi +1",
                ],
            ),
        ] {
            let (mut workspace, mut images) = setup();
            let ctx = egui::Context::default();
            let (output, _) = with_language(language, || {
                render(&mut workspace, &mut images, &ctx, 1560.0, vec![])
            });
            let rendered = labels(&output);
            for text in expected {
                assert!(
                    rendered.iter().any(|label| label == text),
                    "missing {text}: {rendered:?}"
                );
            }
        }
    }

    fn render(
        workspace: &mut Workspace,
        images: &mut Images,
        ctx: &egui::Context,
        width: f32,
        events: Vec<egui::Event>,
    ) -> (egui::FullOutput, Option<AnimePage>) {
        render_media(workspace, images, ctx, width, events, false)
    }

    fn render_media(
        workspace: &mut Workspace,
        images: &mut Images,
        ctx: &egui::Context,
        width: f32,
        events: Vec<egui::Event>,
        manga: bool,
    ) -> (egui::FullOutput, Option<AnimePage>) {
        let mut open = None;
        let output = crate::frontend::tests::run_pass(
            ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(width, 1600.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        if workspace.glass_home_page {
                            widgets::match_background(ui);
                        }
                        let right = ui.max_rect().right();
                        open = if manga {
                            workspace.continue_reading(ui, images)
                        } else {
                            workspace.continue_watching(ui, images)
                        };
                        assert!(
                            ui.min_rect().right() <= right + 1.0,
                            "Continue Watching overflow at {width}px: {:?}, expected right {right}",
                            ui.min_rect()
                        );
                    });
                });
            },
        );
        (output, open)
    }

    fn add_manga(workspace: &mut Workspace, id: u32, status: ListStatus) {
        let entry = workspace.library.add(&AnimePage {
            id: id as usize,
            media_type: Some(zanui::backend::cache::MediaKind::Manga),
            title: format!("Reading manga {id}"),
            chapters: Some(20),
            volumes: Some(5),
            ..Default::default()
        });
        entry.status = status;
        entry.progress = 3;
        entry.volume_progress = 2;
        entry.last_watched_at = Some(42);
        entry.dirty = false;
    }

    fn labels(output: &egui::FullOutput) -> Vec<String> {
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    fn click_reading(
        workspace: &mut Workspace,
        images: &mut Images,
        ctx: &egui::Context,
        label: &str,
    ) -> Option<AnimePage> {
        let (output, _) = render_media(workspace, images, ctx, 520.0, vec![], true);
        let point = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    assert!(!text.galley.elided, "truncated action: {label}");
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing label: {label}"));
        let mut open = None;
        for pressed in [true, false] {
            let (_, result) = render_media(
                workspace,
                images,
                ctx,
                520.0,
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                true,
            );
            open = open.or(result);
        }
        open
    }

    #[test]
    fn reading_and_watching_shelves_are_separate_and_render_without_edits() {
        let (mut workspace, mut images) = setup();
        add_manga(&mut workspace, 100, ListStatus::Watching);
        add_manga(&mut workspace, 101, ListStatus::Repeating);
        add_manga(&mut workspace, 102, ListStatus::Planned);
        add_manga(&mut workspace, 103, ListStatus::Completed);
        add_manga(&mut workspace, 104, ListStatus::Paused);
        add_manga(&mut workspace, 105, ListStatus::Dropped);
        workspace.library.entry_mut(101).unwrap().last_watched_at = Some(43);
        // Defensive: even a malformed cached broadcast must never appear for manga.
        workspace.library.entry_mut(100).unwrap().next_airing =
            Some(zanui::backend::cache::NextAiring {
                episode: 99,
                airing_at: i64::MAX,
            });
        let before = workspace.library.to_json().unwrap();
        for sort in ContinueWatchingSort::ALL {
            workspace.continue_watching_sort = sort;
            for glass in [false, true] {
                workspace.glass_home_page = glass;
                for width in [260.0, 320.0, 640.0, 1100.0, 1560.0] {
                    let ctx = egui::Context::default();
                    crate::frontend::configure_style(&ctx);
                    let (output, open) =
                        render_media(&mut workspace, &mut images, &ctx, width, vec![], true);
                    assert!(open.is_none());
                    let text = labels(&output);
                    assert!(text.iter().any(|text| text == "CONTINUE READING"));
                    assert!(text.iter().any(|text| text == "Rereading"));
                    assert!(text.iter().any(|text| text == "Up next · Chapter 4"));
                    assert!(text.iter().any(|text| text == "3 / 20 chapters read"));
                    assert!(
                        !text.iter().any(|text| text.contains("volumes read")
                            || text == "Edit chapters & volumes")
                    );
                    assert!(text.iter().any(|text| text == "17 chapters left"));
                    assert!(!text.iter().any(|text| text.contains("Episode")
                        || text.contains("Next episode")
                        || text.contains("Watching")));
                    let titles: Vec<_> = text
                        .iter()
                        .filter(|text| text.starts_with("Reading manga"))
                        .collect();
                    assert_eq!(titles[0].as_str(), "Reading manga 101");
                    assert!(titles.iter().all(|text| matches!(
                        text.as_str(),
                        "Reading manga 100" | "Reading manga 101"
                    )));
                    assert_eq!(workspace.continue_watching_sort, sort);
                    assert!(workspace.watching_metadata.task.is_none());
                }
            }
        }
        let ctx = egui::Context::default();
        let (output, _) = render(&mut workspace, &mut images, &ctx, 1560.0, vec![]);
        assert!(
            !labels(&output)
                .iter()
                .any(|text| text.contains("manga") || text.contains("Chapter"))
        );
        assert_eq!(workspace.library.to_json().unwrap(), before);
    }

    #[test]
    fn reading_progress_is_chapter_bounded_preserves_volumes_and_updates_read_time_only_on_increase()
     {
        for (progress, total, label, expected) in [
            (3, Some(20), "Read +1", 4),
            (20, Some(20), "Read +1", 20),
            (0, Some(20), "Chapter -1", 0),
            (3, Some(20), "Chapter -1", 2),
            (3, None, "Read +1", 4),
            (u32::MAX, None, "Read +1", u32::MAX),
        ] {
            let (mut workspace, mut images) = setup();
            add_manga(&mut workspace, 100, ListStatus::Watching);
            let entry = workspace.library.entry_mut(100).unwrap();
            entry.progress = progress;
            entry.chapters = total;
            // Anime totals must not cap chapter progress.
            entry.episodes = Some(1);
            let before = workspace.library.clone();
            let ctx = egui::Context::default();
            crate::frontend::configure_style(&ctx);
            assert!(click_reading(&mut workspace, &mut images, &ctx, label).is_none());
            let entry = workspace.library.entry(100).unwrap();
            let old = before.entry(100).unwrap();
            assert_eq!(entry.progress, expected);
            assert_eq!(entry.volume_progress, 2);
            assert_eq!(entry.status, ListStatus::Watching);
            assert_eq!(
                entry.revision,
                old.revision + u64::from(expected != progress)
            );
            assert_eq!(entry.dirty, expected != progress);
            if expected > progress {
                assert!(entry.last_watched_at.unwrap() > 42);
            } else {
                assert_eq!(entry.last_watched_at, Some(42));
            }
            for id in 1..=3 {
                assert_eq!(
                    serde_json::to_value(workspace.library.entry(id)).unwrap(),
                    serde_json::to_value(before.entry(id)).unwrap()
                );
            }
        }
    }

    #[test]
    fn reading_card_opens_media_aware_details_without_changing_progress() {
        let (mut workspace, mut images) = setup();
        add_manga(&mut workspace, 100, ListStatus::Watching);
        let before = workspace.library.to_json().unwrap();
        let ctx = egui::Context::default();
        crate::frontend::configure_style(&ctx);
        let page = click_reading(&mut workspace, &mut images, &ctx, "Reading manga 100").unwrap();
        assert_eq!(
            page.media_type,
            Some(zanui::backend::cache::MediaKind::Manga)
        );
        assert_eq!(page.chapters, Some(20));
        assert_eq!(page.volumes, Some(5));
        assert_eq!(page.id, 100);
        assert!(!workspace.collection.is_editing());
        assert_eq!(workspace.library.to_json().unwrap(), before);
    }

    #[test]
    fn manga_never_enters_airing_metadata_and_empty_shelves_are_hidden() {
        let (mut workspace, mut images) = setup();
        workspace.library.entries.clear();
        add_manga(&mut workspace, 100, ListStatus::Watching);
        workspace.ready = true;
        workspace.continue_watching_sort = ContinueWatchingSort::LatestEpisode;
        workspace.refresh_watching_metadata(&egui::Context::default());
        assert!(workspace.watching_metadata.ids.is_empty());
        assert!(workspace.watching_metadata.task.is_none());
        assert_eq!(
            airing_countdown(workspace.library.entry(100).unwrap(), 0),
            None
        );
        let ctx = egui::Context::default();
        let (output, open) = render(&mut workspace, &mut images, &ctx, 520.0, vec![]);
        assert!(open.is_none());
        assert!(
            !labels(&output)
                .iter()
                .any(|text| text == "CONTINUE WATCHING")
        );
        let anime = workspace.library.add(&AnimePage {
            id: 1,
            ..Default::default()
        });
        anime.status = ListStatus::Watching;
        workspace.refresh_watching_metadata(&ctx);
        assert_eq!(workspace.watching_metadata.ids, vec![1]);
        workspace.invalidate_watching_metadata();
        workspace.library.entries.retain(|entry| !entry.is_manga());
        let (output, _) = render_media(&mut workspace, &mut images, &ctx, 520.0, vec![], true);
        assert!(
            !labels(&output)
                .iter()
                .any(|text| text == "CONTINUE READING")
        );
    }

    #[test]
    fn continue_watching_countdown_only_shows_known_future_broadcasts() {
        let (workspace, _) = setup();
        let mut entry = workspace.library.entries[0].clone();
        assert_eq!(airing_countdown(&entry, 1000), None);
        for (airing_at, expected) in [
            (999, None),
            (1000, None),
            (1120, Some("Next episode in 2m")),
        ] {
            entry.next_airing = Some(zanui::backend::cache::NextAiring {
                episode: 9,
                airing_at,
            });
            assert_eq!(airing_countdown(&entry, 1000).as_deref(), expected);
        }
        let json = serde_json::to_string(&entry).unwrap();
        let restored: Entry = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.next_airing, entry.next_airing);
    }

    #[test]
    fn continue_watching_footer_alignment_with_variable_headers() {
        for width in [180.0, 260.0, 320.0, 400.0, 480.0, 500.0] {
            let (mut workspace, mut images) = setup();
            workspace.library.entries[0].title = "Short".into();
            workspace.library.entries[1].title = "A much longer anime title that wraps onto multiple lines in a Continue Watching card".into();
            workspace.library.entries[1].next_airing = Some(zanui::backend::cache::NextAiring {
                episode: 9,
                airing_at: zanui::backend::cache::storage::now() as i64 + 7200,
            });
            let ctx = egui::Context::default();
            crate::frontend::configure_style(&ctx);
            let mut bottoms = Vec::new();
            for entry in workspace.library.entries.clone() {
                let output = crate::frontend::tests::run_pass(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(width + 16.0, 900.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                let now = zanui::backend::cache::storage::now();
                                let entries: Vec<_> = workspace.library.entries.iter().collect();
                                let header_height = workspace
                                    .watching_header_height(ui, &entries, width, false, now);
                                workspace.watching_card(
                                    ui,
                                    &mut images,
                                    &entry,
                                    width,
                                    header_height,
                                    now,
                                );
                                assert!(ui.min_rect().right() <= width + 9.0);
                            });
                        });
                    },
                );
                assert_footer_geometry(&output, width);
                for shape in &output.shapes {
                    if let egui::Shape::Text(text) = &shape.shape {
                        if ["Episode -1", "Watched +1"].contains(&text.galley.text()) {
                            assert!(!text.galley.elided);
                            assert!(text.pos.x + text.galley.size().x <= width + 8.0);
                            if text.galley.text() == "Watched +1" {
                                bottoms.push(text.pos.y + text.galley.size().y);
                            }
                        }
                    }
                }
            }
            assert_eq!(bottoms.len(), 3);
            assert!(
                bottoms
                    .iter()
                    .all(|bottom| (bottom - bottoms[0]).abs() < 1.0),
                "unaligned at {width}: {bottoms:?}"
            );
        }
    }

    #[test]
    fn scrollable_continue_watching_stays_bounded_with_multiple_batches() {
        let (mut workspace, mut images) = setup();
        for id in 4..=25 {
            let entry = workspace.library.add(&AnimePage {
                id,
                title: format!("Continue watching anime {id}"),
                episodes: Some(12),
                ..Default::default()
            });
            entry.status = ListStatus::Watching;
        }
        let ctx = egui::Context::default();
        for width in [280.0, 640.0, 1600.0] {
            for _ in 0..2 {
                let (_, open) = render(&mut workspace, &mut images, &ctx, width, vec![]);
                assert!(open.is_none());
            }
        }
        assert!(workspace.watching_metadata.task.is_none());
    }

    #[test]
    fn continue_watching_sorts_use_release_watch_and_trending_data_with_stable_fallbacks() {
        let (mut workspace, _) = setup();
        for (index, entry) in workspace.library.entries.iter_mut().enumerate() {
            entry.updated_at = 1000 + index as u64;
            entry.last_watched_at = Some(10 + index as u64);
        }
        // A score/notes edit must not displace genuinely more recently watched titles.
        workspace.library.entries[0].updated_at = 9999;
        let metadata = BTreeMap::from([
            (
                1,
                WatchingMetadata {
                    media_id: 1,
                    trending: 300,
                    latest_episode_at: Some(100),
                    ..Default::default()
                },
            ),
            (
                2,
                WatchingMetadata {
                    media_id: 2,
                    trending: 100,
                    latest_episode_at: Some(200),
                    ..Default::default()
                },
            ),
        ]);
        for (sort, expected) in [
            (ContinueWatchingSort::LatestWatched, vec![3, 2, 1]),
            (ContinueWatchingSort::LatestEpisode, vec![2, 1, 3]),
            (ContinueWatchingSort::Trending, vec![1, 2, 3]),
        ] {
            let mut entries: Vec<_> = workspace.library.entries.iter().collect();
            sort_entries(&mut entries, sort, &metadata);
            assert_eq!(
                entries
                    .iter()
                    .map(|entry| entry.media_id)
                    .collect::<Vec<_>>(),
                expected
            );
        }
        workspace.library.entries[2].last_watched_at = None;
        let mut entries: Vec<_> = workspace.library.entries.iter().collect();
        sort_entries(
            &mut entries,
            ContinueWatchingSort::LatestWatched,
            &BTreeMap::new(),
        );
        assert_eq!(
            entries[0].media_id, 3,
            "entries without a watch timestamp use their saved list timestamp"
        );
    }

    #[test]
    fn invalidated_or_obsolete_metadata_cannot_reorder_continue_watching() {
        let (mut workspace, _) = setup();
        workspace.watching_metadata.loading = true;
        workspace.watching_metadata.generation = 2;
        let item = WatchingMetadata {
            media_id: 1,
            trending: 99,
            latest_episode_at: Some(100),
            ..Default::default()
        };
        workspace.accept_watching_metadata(1, true, Ok(vec![item.clone()]));
        assert!(workspace.watching_metadata.items.is_empty());
        workspace.accept_watching_metadata(2, false, Ok(vec![item.clone()]));
        assert_eq!(workspace.watching_metadata.items[&1], item);
        workspace.accept_watching_metadata(2, true, Err("Offline".into()));
        assert!(!workspace.watching_metadata.loading);
        assert_eq!(
            workspace.watching_metadata.items[&1], item,
            "keep cached rankings on failure"
        );
        workspace.invalidate_watching_metadata();
        workspace.accept_watching_metadata(2, true, Ok(vec![item]));
        assert!(workspace.watching_metadata.items.is_empty());
    }

    #[test]
    fn background_metadata_error_preference_preserves_state_and_retry() {
        let (mut workspace, _) = setup();
        let item = WatchingMetadata {
            media_id: 1,
            trending: 42,
            ..Default::default()
        };
        workspace.watching_metadata.items.insert(1, item.clone());
        workspace.notifications.notify_background_metadata_errors = false;
        workspace.watching_metadata.loading = true;
        let before = Instant::now();
        workspace.accept_watching_metadata(0, true, Err("Offline".into()));
        assert_eq!(workspace.notification_unread_count(), 0);
        assert_eq!(
            workspace.watching_metadata.error.as_deref(),
            Some("Offline")
        );
        assert_eq!(workspace.watching_metadata.items[&1], item);
        assert!(workspace.watching_metadata.ready_at.unwrap() >= before + Duration::from_secs(60));

        workspace.watching_metadata.loading = true;
        workspace.accept_watching_metadata(
            0,
            true,
            Err(crate::frontend::request_timeout::TIMEOUT_MESSAGE.into()),
        );
        assert_eq!(workspace.notification_unread_count(), 0);
        assert_eq!(
            workspace.watching_metadata.error.as_deref(),
            Some(crate::frontend::request_timeout::TIMEOUT_MESSAGE)
        );

        workspace.notifications.notify_background_metadata_errors = true;
        workspace.watching_metadata.loading = true;
        workspace.accept_watching_metadata(0, true, Err("Offline".into()));
        assert_eq!(workspace.notification_unread_count(), 1);
        workspace.watching_metadata.loading = true;
        workspace.accept_watching_metadata(
            0,
            true,
            Err(crate::frontend::request_timeout::TIMEOUT_MESSAGE.into()),
        );
        assert_eq!(
            workspace.notification_unread_count(),
            1,
            "timeout uses the global notice instead of a duplicate metadata notice"
        );
    }

    #[test]
    fn notification_releases_use_accepted_metadata_and_reject_old_account_results() {
        let (mut workspace, _) = setup();
        let item = |at| WatchingMetadata {
            media_id: 1,
            latest_episode_at: Some(at),
            ..Default::default()
        };
        workspace.watching_metadata.generation = 7;
        workspace.watching_metadata.loading = true;
        workspace.accept_watching_metadata(7, false, Ok(vec![item(10)]));
        assert_eq!(workspace.notification_unread_count(), 0);
        workspace.accept_watching_metadata(6, true, Ok(vec![item(20)]));
        assert_eq!(workspace.notification_unread_count(), 0);
        workspace.accept_watching_metadata(7, true, Ok(vec![item(20)]));
        assert_eq!(workspace.notification_unread_count(), 1);
        workspace.accept_watching_metadata(7, true, Ok(vec![item(30)]));
        assert_eq!(workspace.notification_unread_count(), 1);
        workspace.disconnect();
        assert_eq!(workspace.notification_unread_count(), 1);
        workspace.accept_watching_metadata(7, true, Ok(vec![item(40)]));
        assert_eq!(workspace.notification_unread_count(), 1);

        workspace.library.entry_mut(1).unwrap().status = ListStatus::Completed;
        workspace.observe_notification_releases(&[item(50), item(60)], 100);
        assert_eq!(workspace.notification_unread_count(), 1);
        let manga = workspace.library.add(&AnimePage {
            id: 9,
            media_type: Some(zanui::backend::cache::MediaKind::Manga),
            ..Default::default()
        });
        manga.status = ListStatus::Watching;
        for at in [10, 20] {
            workspace.observe_notification_releases(
                &[WatchingMetadata {
                    media_id: 9,
                    latest_episode_at: Some(at),
                    ..Default::default()
                }],
                100,
            );
        }
        assert_eq!(workspace.notification_unread_count(), 1);
    }

    #[test]
    fn default_sort_refreshes_metadata_without_overlapping_or_bypassing_cadence() {
        let (mut workspace, _) = setup();
        let ctx = egui::Context::default();
        assert_eq!(
            workspace.continue_watching_sort,
            ContinueWatchingSort::LatestWatched
        );
        workspace.refresh_watching_metadata(&ctx);
        assert!(
            workspace.watching_metadata.task.is_none(),
            "wait for library load"
        );
        workspace.ready = true;
        workspace.refresh_watching_metadata(&ctx);
        assert_eq!(workspace.watching_metadata.ids, vec![1, 2, 3]);
        assert!(workspace.watching_metadata.task.is_some());
        let generation = workspace.watching_metadata.generation;
        for _ in 0..100 {
            workspace.refresh_watching_metadata(&ctx);
        }
        assert_eq!(workspace.watching_metadata.generation, generation);

        // The current-thread test runtime is not driven: no network requests run.
        workspace.watching_metadata.task.take().unwrap().abort();
        let baseline = WatchingMetadata {
            media_id: 1,
            latest_episode_at: Some(10),
            ..Default::default()
        };
        let completed = Instant::now();
        workspace.accept_watching_metadata(generation, true, Ok(vec![baseline]));
        let deadline = workspace.watching_metadata.ready_at.unwrap();
        assert!(deadline >= completed + zanui::backend::cache::storage::CACHE_TTL);
        assert_eq!(workspace.notification_unread_count(), 0);
        for sort in [
            ContinueWatchingSort::Trending,
            ContinueWatchingSort::LatestWatched,
        ] {
            workspace.continue_watching_sort = sort;
            for _ in 0..100 {
                workspace.refresh_watching_metadata(&ctx);
            }
        }
        assert_eq!(workspace.watching_metadata.generation, generation);
        assert!(workspace.watching_metadata.task.is_none());

        workspace.watching_metadata.ready_at = Some(Instant::now());
        workspace.refresh_watching_metadata(&ctx);
        assert_eq!(workspace.watching_metadata.generation, generation + 1);
        workspace.watching_metadata.task.take().unwrap().abort();
        workspace.accept_watching_metadata(
            generation + 1,
            true,
            Ok(vec![WatchingMetadata {
                media_id: 1,
                latest_episode_at: Some(20),
                ..Default::default()
            }]),
        );
        assert_eq!(workspace.notification_unread_count(), 1);

        workspace.watching_metadata.ready_at = Some(Instant::now());
        workspace.refresh_watching_metadata(&ctx);
        workspace.watching_metadata.task.take().unwrap().abort();
        let failed = Instant::now();
        workspace.accept_watching_metadata(generation + 2, true, Err("Offline".into()));
        assert!(workspace.watching_metadata.ready_at.unwrap() >= failed + Duration::from_secs(60));
        for _ in 0..100 {
            workspace.refresh_watching_metadata(&ctx);
        }
        assert_eq!(workspace.watching_metadata.generation, generation + 2);
        assert!(workspace.watching_metadata.task.is_none());
    }

    #[test]
    fn default_sort_skips_empty_and_manga_only_libraries() {
        let (mut workspace, _) = setup();
        workspace.ready = true;
        workspace.library.entries.clear();
        let ctx = egui::Context::default();
        workspace.refresh_watching_metadata(&ctx);
        assert!(workspace.watching_metadata.task.is_none());
        add_manga(&mut workspace, 100, ListStatus::Watching);
        workspace.refresh_watching_metadata(&ctx);
        assert!(workspace.watching_metadata.ids.is_empty());
        assert!(workspace.watching_metadata.task.is_none());
    }

    #[test]
    fn watching_cards_fit_compact_and_wide_layouts_without_mutating_entries() {
        let (mut workspace, mut images) = setup();
        let ctx = egui::Context::default();
        crate::frontend::configure_style(&ctx);
        let before = workspace.library.to_json().unwrap();
        for (glass, sort) in [false, true]
            .into_iter()
            .flat_map(|glass| ContinueWatchingSort::ALL.map(|sort| (glass, sort)))
        {
            workspace.glass_home_page = glass;
            workspace.continue_watching_sort = sort;
            for width in [260.0, 320.0, 640.0, 1100.0, 1560.0] {
                let (output, open) = render(&mut workspace, &mut images, &ctx, width, vec![]);
                assert!(open.is_none());
                let next_labels = output
                    .shapes
                    .iter()
                    .filter(|shape| {
                        matches!(&shape.shape,
                            egui::Shape::Text(text) if text.galley.text() == "Up next · Episode 4"
                        )
                    })
                    .count();
                assert!((1..=3).contains(&next_labels));
                if width >= 1560.0 {
                    assert_eq!(next_labels, 3);
                }
            }
        }
        assert_eq!(workspace.library.to_json().unwrap(), before);
    }

    fn assert_footer_geometry(output: &egui::FullOutput, width: f32) {
        let text_rect = |value: &str| {
            let text = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == value => Some(text),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {value} at {width}"));
            assert!(!text.galley.elided, "truncated {value} at {width}");
            egui::Rect::from_min_size(text.pos, text.galley.size())
        };
        let button_rect = |label| {
            let text = text_rect(label);
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if (rect.rect.height() - 38.0).abs() < 0.01
                            && rect.rect.contains_rect(text) =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing button frame for {label} at {width}"))
        };
        let card = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if (rect.rect.width() - width).abs() < 1.0 => {
                    Some(rect.rect)
                }
                _ => None,
            })
            .expect("missing card frame");
        let metadata = text_rect("3 / 12 watched").union(text_rect("9 episodes left"));
        let minus = button_rect("Episode -1");
        let plus = button_rect("Watched +1");
        for button in [minus, plus] {
            assert!(
                button.left() >= card.left() + 17.0 - 0.1,
                "left overflow at {width}: {button:?}"
            );
            assert!(
                button.right() <= card.right() - 17.0 + 0.1,
                "right overflow at {width}: {button:?}"
            );
            assert!(
                button.bottom() <= card.bottom() - 17.0 + 0.1,
                "bottom overflow at {width}: {button:?}"
            );
        }
        assert!(
            (card.right() - plus.right() - 17.0).abs() < 0.1,
            "incorrect right inset at {width}: card={card:?}, plus={plus:?}"
        );
        if width >= 480.0 {
            let envelope = egui::Rect::from_center_size(
                metadata.center(),
                vec2(metadata.width(), metadata.height().max(38.0)),
            );
            for button in [minus, plus] {
                assert!(
                    button.top() >= envelope.top() - 0.1
                        && button.bottom() <= envelope.bottom() + 0.1,
                    "button outside metadata footer at {width}: {button:?}, envelope={envelope:?}"
                );
                assert!((button.center().y - metadata.center().y).abs() < 0.1);
            }
            assert!((plus.left() - minus.right() - 6.0).abs() < 0.1);
            assert!(minus.left() >= metadata.right() + 12.0);
        } else if width <= 320.0 {
            assert!(minus.top() >= metadata.bottom() + 12.0 - 0.1);
            if width <= 260.0 {
                assert!(plus.top() >= minus.bottom() + 6.0 - 0.1);
            }
        }
        eprintln!(
            "footer {width}px: card={card:?}, metadata={metadata:?}, minus={minus:?}, plus={plus:?}, right inset={}",
            card.right() - plus.right()
        );
    }

    #[test]
    fn action_labels_are_complete_at_common_card_widths() {
        let (mut workspace, mut images) = setup();
        for width in [260.0, 320.0, 400.0, 480.0, 500.0, 520.0] {
            let ctx = egui::Context::default();
            crate::frontend::configure_style(&ctx);
            let output = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(width + 16.0, 600.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            let entry = workspace.library.entries[0].clone();
                            let left = ui.cursor().left();
                            let now = zanui::backend::cache::storage::now();
                            let header_height =
                                workspace.watching_header_height(ui, &[&entry], width, false, now);
                            workspace.watching_card(
                                ui,
                                &mut images,
                                &entry,
                                width,
                                header_height,
                                now,
                            );
                            assert!(
                                ui.min_rect().right() <= left + width + 1.0,
                                "overflow at {width}"
                            );
                        })
                    });
                },
            );
            let text = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "Watched +1" => Some(text),
                    _ => None,
                })
                .expect("missing increment label");
            assert!(!text.galley.elided, "truncated at {width}");
            assert!(text.pos.x + text.galley.size().x <= width + 8.0);
            assert_footer_geometry(&output, width);
        }
    }

    #[test]
    fn marking_an_episode_watched_does_not_open_details_or_update_other_shows() {
        let (mut workspace, mut images) = setup();
        let ctx = egui::Context::default();
        crate::frontend::configure_style(&ctx);
        let (output, _) = render(&mut workspace, &mut images, &ctx, 1100.0, vec![]);
        let point = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Watched +1" => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        for pressed in [true, false] {
            let (_, open) = render(
                &mut workspace,
                &mut images,
                &ctx,
                1100.0,
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            assert!(open.is_none());
        }
        assert_eq!(
            workspace
                .library
                .entries
                .iter()
                .filter(|entry| entry.progress == 4)
                .count(),
            1
        );
        assert!(
            workspace
                .library
                .entries
                .iter()
                .find(|entry| entry.progress == 4)
                .unwrap()
                .last_watched_at
                .is_some()
        );
        assert_eq!(
            workspace
                .library
                .entries
                .iter()
                .filter(|entry| entry.progress == 3)
                .count(),
            2
        );
        assert!(
            workspace
                .library
                .entries
                .iter()
                .find(|entry| entry.progress == 4)
                .unwrap()
                .dirty
        );
    }
    #[test]
    fn decrement_is_local_preserves_watch_time_and_zero_is_noop() {
        for progress in [1, 0] {
            let (mut workspace, mut images) = setup();
            for entry in &mut workspace.library.entries {
                entry.progress = progress;
                entry.last_watched_at = Some(42);
                entry.dirty = false;
            }
            let before = workspace.library.clone();
            let ctx = egui::Context::default();
            crate::frontend::configure_style(&ctx);
            let (output, _) = render(&mut workspace, &mut images, &ctx, 260.0, vec![]);
            let point = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "Episode -1" => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap();
            for pressed in [true, false] {
                let (_, open) = render(
                    &mut workspace,
                    &mut images,
                    &ctx,
                    260.0,
                    vec![
                        egui::Event::PointerMoved(point),
                        egui::Event::PointerButton {
                            pos: point,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
                assert!(open.is_none());
            }
            let mut changed = 0;
            for entry in &workspace.library.entries {
                let old = before.entry(entry.media_id).unwrap();
                assert_eq!(entry.status, old.status);
                assert_eq!(entry.last_watched_at, Some(42));
                if entry.progress != old.progress {
                    changed += 1;
                    assert_eq!(entry.progress, progress - 1);
                    assert_eq!(entry.revision, old.revision + 1);
                    assert!(entry.dirty);
                } else {
                    assert_eq!(
                        serde_json::to_value(entry).unwrap(),
                        serde_json::to_value(old).unwrap()
                    );
                }
            }
            assert_eq!(changed, usize::from(progress > 0));
        }
    }
}
