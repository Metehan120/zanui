use super::Workspace;
use crate::frontend::widgets::ripple_button;
use crate::frontend::{i18n::tr, jumps::SettingsCategory};
use eframe::egui::{self, RichText};
use std::{
    collections::{BTreeMap, VecDeque},
    time::{Duration, Instant},
};
use zanui::backend::{
    library::ListStatus,
    settings::{DEFAULT_NOTIFICATION_POPUP_SECONDS, DEFAULT_SHOW_NOTIFICATION_POPUPS},
    watching::WatchingMetadata,
};

const HISTORY_LIMIT: usize = 100;

struct Notification {
    title: String,
    detail: String,
    read: bool,
    scheduled_sync: bool,
    received_at: Instant,
    popup_dismissed: bool,
}

pub(super) struct Notifications {
    pub(super) notify_sync_started: bool,
    pub(super) notify_sync_complete: bool,
    pub(super) notify_episode_aired: bool,
    pub(super) notify_background_metadata_errors: bool,
    pub(super) popup_seconds: u64,
    popups_enabled: bool,
    history: VecDeque<Notification>,
    // Independent of visible history: clearing/evicting a row must not replay a release.
    latest_release: BTreeMap<u32, Option<u64>>,
    syncing: bool,
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            notify_sync_started: true,
            notify_sync_complete: true,
            notify_episode_aired: true,
            notify_background_metadata_errors: true,
            popup_seconds: DEFAULT_NOTIFICATION_POPUP_SECONDS,
            popups_enabled: DEFAULT_SHOW_NOTIFICATION_POPUPS,
            history: VecDeque::new(),
            latest_release: BTreeMap::new(),
            syncing: false,
        }
    }
}

impl Notifications {
    pub(super) fn push(&mut self, title: &str, detail: String) {
        self.push_notification(title, detail, false);
    }

    fn push_notification(&mut self, title: &str, detail: String, scheduled_sync: bool) {
        self.history.push_front(Notification {
            title: title.into(),
            detail,
            read: false,
            scheduled_sync,
            received_at: Instant::now(),
            popup_dismissed: !self.popups_enabled,
        });
        self.history.truncate(HISTORY_LIMIT);
    }

    pub(super) fn sync_scheduled(&mut self, due: Instant, new: bool) {
        let delay = due.saturating_duration_since(Instant::now());
        let due_time = chrono::Local::now().checked_add_signed(
            chrono::TimeDelta::from_std(delay).unwrap_or(chrono::TimeDelta::MAX),
        );
        let detail = due_time.map_or_else(
            || tr!(your_anilist_sync_is_queued_and_will).to_owned(),
            |time| {
                tr!(scheduled_for_time_local_time_an_active;
                    time = time.format(tr!(b_d_h_m_s))
                )
            },
        );
        if new {
            self.push_notification(tr!(sync_scheduled), detail, true);
        } else if let Some(item) = self.history.iter_mut().find(|item| item.scheduled_sync) {
            item.detail = detail;
        }
    }

    pub(super) fn sync_started(&mut self, push: bool) {
        self.syncing = true;
        if !self.notify_sync_started {
            return;
        }
        self.push(
            tr!(sync_started),
            if push {
                tr!(uploading_local_edits_and_pulling_your_anilist)
            } else {
                tr!(pulling_your_anilist_lists_local_edits_are)
            }
            .into(),
        );
    }

    pub(super) fn sync_finished(&mut self, result: Result<usize, &str>) {
        if !std::mem::take(&mut self.syncing) {
            return;
        }
        match result {
            Ok(count) if self.notify_sync_complete => self.push(
                tr!(sync_complete),
                tr!(count_anilist_entries_received; count = count),
            ),
            Err(_) => self.push(
                tr!(sync_failed),
                tr!(unsent_edits_remain_pending_see_account_for).into(),
            ),
            _ => {}
        }
    }

    fn observe_release(&mut self, item: &WatchingMetadata, title: &str, now: u64) {
        let aired = item.latest_episode_at;
        if aired.is_some_and(|time| time == 0 || time > now) {
            return;
        }
        let previous = match self.latest_release.entry(item.media_id) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(aired);
                return;
            }
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
        };
        if aired <= *previous {
            return;
        }
        *previous = aired;
        if !self.notify_episode_aired {
            return;
        }
        // The existing metadata proves an airing, but provides no episode number.
        self.push(
            tr!(episode_aired),
            tr!(a_new_episode_of_title_has_aired; title = title),
        );
    }

    pub(super) fn popups_enabled(&self) -> bool {
        self.popups_enabled
    }

    pub(super) fn set_popups_enabled(&mut self, enabled: bool) {
        self.popups_enabled = enabled;
        if !enabled {
            self.dismiss_popup();
        }
    }

    fn dismiss_popup(&mut self) {
        if let Some(item) = self.history.front_mut() {
            item.popup_dismissed = true;
        }
    }

    fn active_popup(&self, now: Instant) -> Option<(&Notification, Duration)> {
        let item = self
            .history
            .front()
            .filter(|item| self.popups_enabled && !item.read && !item.popup_dismissed)?;
        let elapsed = now.saturating_duration_since(item.received_at);
        let duration = Duration::from_secs(self.popup_seconds);
        (elapsed < duration).then(|| (item, duration - elapsed))
    }

    fn unread_count(&self) -> usize {
        self.history.iter().filter(|item| !item.read).count()
    }

    fn mark_all_read(&mut self) {
        for item in &mut self.history {
            item.read = true;
        }
    }
}

impl Workspace {
    pub(in crate::frontend) fn notify_error(&mut self, title: &str, detail: String) {
        self.notifications.push(title, detail);
    }

    /// Popup contents only; the caller owns the anchor/button and popup lifetime.
    /// Opening does not mark rows read. Use the row or “Mark all read” controls.
    pub fn show_notifications(&mut self, ui: &mut egui::Ui) -> bool {
        let mut open_settings = false;
        let width = (ui.ctx().content_rect().width() - 32.0).clamp(1.0, 300.0);
        ui.set_width(width);
        ui.vertical(|ui| {
            ui.label(RichText::new(tr!(notifications)).size(14.0).strong());
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        self.notification_unread_count() > 0,
                        ripple_button(egui::Button::new(
                            RichText::new(tr!(mark_all_read)).size(11.0),
                        )),
                    )
                    .clicked()
                {
                    self.notifications.mark_all_read();
                }
                if ui
                    .add_enabled(
                        !self.notifications.history.is_empty(),
                        ripple_button(egui::Button::new(
                            RichText::new(tr!(notifications_clear_all)).size(11.0),
                        )),
                    )
                    .clicked()
                {
                    self.notifications.history.clear();
                }
                if ui
                    .add(ripple_button(egui::Button::new(
                        RichText::new(tr!(notification_settings)).size(11.0),
                    )))
                    .on_hover_text(tr!(notification_settings))
                    .clicked()
                {
                    open_settings = true;
                    ui.close();
                }
            });
            ui.separator();
            if self.notifications.history.is_empty() {
                ui.label(RichText::new(tr!(no_notifications_yet)).size(12.0));
            } else {
                let row_height = 88.0;
                let three_rows = row_height * 3.0 + ui.spacing().item_spacing.y * 2.0;
                let max_height =
                    three_rows.min((ui.ctx().content_rect().height() - 120.0).max(1.0));
                egui::ScrollArea::vertical()
                    .id_salt("workspace-notifications")
                    .max_height(max_height)
                    .show_rows(
                        ui,
                        row_height,
                        self.notifications.history.len(),
                        |ui, range| {
                            for index in range {
                                let item = &mut self.notifications.history[index];
                                ui.allocate_ui_with_layout(
                                    egui::vec2(ui.available_width(), row_height),
                                    egui::Layout::top_down(egui::Align::LEFT),
                                    |ui| {
                                        ui.set_min_height(row_height);
                                        ui.horizontal(|ui| {
                                            let title = RichText::new(&item.title).size(12.0);
                                            ui.label(if item.read {
                                                title
                                            } else {
                                                title.strong()
                                            });
                                            if !item.read
                                                && ui
                                                    .small_button(
                                                        RichText::new(tr!(mark_read)).size(11.0),
                                                    )
                                                    .clicked()
                                            {
                                                item.read = true;
                                            }
                                        });
                                        crate::frontend::widgets::clamped_text(
                                            ui,
                                            &item.detail,
                                            12.0,
                                            crate::frontend::TEXT(),
                                            3,
                                        );
                                        ui.with_layout(
                                            egui::Layout::bottom_up(egui::Align::LEFT),
                                            |ui| {
                                                ui.separator();
                                            },
                                        );
                                    },
                                );
                            }
                        },
                    );
            }
        });
        open_settings
    }

    pub(in crate::frontend) fn open_notification_settings(&mut self) {
        self.settings_category_request = Some(SettingsCategory::Notifications);
    }

    pub(in crate::frontend) fn show_notification_popup(
        &mut self,
        ctx: &egui::Context,
        origin: egui::Pos2,
    ) {
        let Some((item, remaining)) = self.notifications.active_popup(Instant::now()) else {
            return;
        };
        ctx.request_repaint_after(remaining);
        let bounds = ctx.content_rect().shrink(8.0);
        let width = (bounds.right() - origin.x - 28.0).clamp(1.0, 300.0);
        let frame = crate::frontend::widgets::panel()
            .fill(crate::frontend::SURFACE().to_opaque())
            .inner_margin(egui::Margin::symmetric(12, 8));
        let popup = egui::Area::new(egui::Id::unique("sidebar-notification-popup"))
            .order(egui::Order::Foreground)
            .sense(egui::Sense::drag())
            .fade_in(false)
            .fixed_pos(origin)
            .constrain_to(bounds)
            .show(ctx, |ui| {
                frame
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.style_mut().interaction.selectable_labels = false;
                        let close_size = 24.0;
                        ui.spacing_mut().interact_size.y = close_size;
                        let closed = ui
                            .horizontal_top(|ui| {
                                let title_width = (ui.available_width()
                                    - close_size
                                    - ui.spacing().item_spacing.x)
                                    .max(1.0);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(title_width, 0.0),
                                    egui::Layout::top_down(egui::Align::LEFT),
                                    |ui| {
                                        ui.set_width(title_width);
                                        crate::frontend::widgets::clamped_text(
                                            ui,
                                            &item.title,
                                            14.0,
                                            crate::frontend::ACCENT(),
                                            2,
                                        );
                                    },
                                );
                                let close = ui
                                    .add_sized(
                                        [close_size; 2],
                                        ripple_button(egui::Button::new("×").frame(false)),
                                    )
                                    .on_hover_text(tr!(dismiss_notification));
                                close.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::Role::Button,
                                        true,
                                        tr!(dismiss_notification),
                                    )
                                });
                                close.clicked()
                            })
                            .inner;
                        crate::frontend::widgets::clamped_text(
                            ui,
                            &item.detail,
                            12.0,
                            crate::frontend::TEXT(),
                            3,
                        );
                        closed
                    })
                    .inner
            });
        let dragged_left = popup
            .response
            .total_drag_delta()
            .is_some_and(|delta| delta.x <= -48.0 && -delta.x > delta.y.abs());
        if popup.inner || dragged_left {
            self.notifications.dismiss_popup();
            ctx.request_repaint();
        }
    }

    pub fn notification_unread_count(&self) -> usize {
        self.notifications.unread_count()
    }

    /// Viewer display name and optional nonempty avatar URL; never exposes tokens.
    pub fn account_profile(&self) -> Option<(String, Option<String>)> {
        self.viewer.as_ref().map(|viewer| {
            let avatar = viewer.avatar.trim();
            (
                viewer.name.clone(),
                (!avatar.is_empty()).then(|| avatar.to_owned()),
            )
        })
    }

    pub(super) fn reset_private_notifications(&mut self) {
        self.notifications.history.clear();
        self.notifications.latest_release.clear();
        self.notifications.syncing = false;
        // Generation checking also rejects already queued results from the old account.
        self.invalidate_watching_metadata();
    }

    pub(super) fn observe_notification_releases(&mut self, items: &[WatchingMetadata], now: u64) {
        for item in items {
            if let Some(entry) = self.library.entry(item.media_id)
                && !entry.is_manga()
                && matches!(entry.status, ListStatus::Watching | ListStatus::Repeating)
            {
                self.notifications.observe_release(item, &entry.title, now);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifications_are_kept_without_popups_by_default() {
        let mut state = Notifications::default();
        state.push("New notification", String::new());
        assert!(state.active_popup(Instant::now()).is_none());
        assert_eq!(state.unread_count(), 1);
    }

    #[test]
    fn popup_shows_newest_and_expires_without_changing_history() {
        let mut state = Notifications::default();
        state.set_popups_enabled(true);
        state.push("First", String::new());
        state.push("Newest", "Detail".into());
        let start = state.history[0].received_at;
        let (item, remaining) = state.active_popup(start + Duration::from_secs(9)).unwrap();
        assert_eq!(item.title, "Newest");
        assert_eq!(remaining, Duration::from_secs(1));
        assert!(
            state
                .active_popup(start + Duration::from_secs(10))
                .is_none()
        );
        assert_eq!(state.unread_count(), 2);
        state.popup_seconds = 1;
        assert!(state.active_popup(start).is_some());
        assert!(state.active_popup(start + Duration::from_secs(1)).is_none());
        state.mark_all_read();
        assert!(state.active_popup(start).is_none());
    }

    #[test]
    fn popup_can_be_closed_or_dragged_left_without_marking_read() {
        let runtime = std::sync::Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap(),
        );
        let mut workspace = Workspace::new(runtime);
        workspace.notifications.set_popups_enabled(true);
        let ctx = egui::Context::default();
        crate::frontend::theme::configure_style(&ctx);
        for (label, drag) in [("×", false), ("Popup detail", true)] {
            workspace.notify_error("Popup test", "Popup detail".into());
            let mut draw = |events| {
                crate::frontend::tests::run_pass(
                    &ctx,
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        workspace.show_notification_popup(ctx, egui::pos2(160.0, 80.0));
                    },
                )
            };
            draw(vec![]);
            let output = draw(vec![]);
            let header_top = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "Popup test" => {
                        Some(text.pos.y)
                    }
                    _ => None,
                })
                .expect("popup title is visible");
            assert!(
                (80.0..=98.0).contains(&header_top),
                "popup title starts at {header_top}"
            );
            let point = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .expect("popup control or detail is visible");
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            };
            draw(vec![egui::Event::PointerMoved(point), button(point, true)]);
            let end = if drag {
                point - egui::vec2(64.0, 0.0)
            } else {
                point
            };
            if drag {
                draw(vec![egui::Event::PointerMoved(end)]);
            }
            draw(vec![button(end, false)]);
            assert!(
                workspace
                    .notifications
                    .active_popup(Instant::now())
                    .is_none(),
                "failed to dismiss from {label}"
            );
        }
        assert_eq!(workspace.notification_unread_count(), 2);
        workspace.notifications.set_popups_enabled(false);
        workspace.notify_error("While disabled", String::new());
        assert!(
            workspace
                .notifications
                .active_popup(Instant::now())
                .is_none()
        );
        workspace.notifications.set_popups_enabled(true);
        assert!(
            workspace
                .notifications
                .active_popup(Instant::now())
                .is_none()
        );
        assert_eq!(workspace.notification_unread_count(), 3);
    }

    fn release(id: u32, at: u64) -> WatchingMetadata {
        WatchingMetadata {
            media_id: id,
            latest_episode_at: Some(at),
            ..Default::default()
        }
    }

    #[test]
    fn releases_require_baseline_and_actual_airing_and_deduplicate_after_clear() {
        let mut state = Notifications::default();
        state.observe_release(&release(1, 0), "Anime", 100);
        state.observe_release(&release(1, 101), "Anime", 100);
        assert!(state.latest_release.is_empty());
        state.observe_release(&release(1, 10), "Anime", 100);
        assert_eq!(state.unread_count(), 0);
        state.observe_release(&release(1, 20), "Anime", 100);
        state.observe_release(&release(1, 20), "Anime", 100);
        state.observe_release(&release(1, 15), "Anime", 100);
        assert_eq!(state.unread_count(), 1);
        state.mark_all_read();
        assert_eq!(state.unread_count(), 0);
        state.history.clear();
        state.observe_release(&release(1, 20), "Anime", 100);
        assert!(state.history.is_empty());
        state.observe_release(&release(2, 10), "Other", 100);
        state.observe_release(&release(2, 20), "Other", 100);
        assert_eq!(state.unread_count(), 1);
    }

    #[test]
    fn first_episode_notifies_after_observed_empty_schedule() {
        let mut state = Notifications::default();
        state.observe_release(
            &WatchingMetadata {
                media_id: 1,
                ..Default::default()
            },
            "Anime",
            100,
        );
        state.observe_release(&release(1, 20), "Anime", 100);
        assert_eq!(state.unread_count(), 1);
        state.observe_release(
            &WatchingMetadata {
                media_id: 1,
                ..Default::default()
            },
            "Anime",
            100,
        );
        state.observe_release(&release(1, 20), "Anime", 100);
        assert_eq!(state.unread_count(), 1);
    }

    #[test]
    fn notification_popup_grows_to_three_rows_then_scrolls() {
        let runtime = std::sync::Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap(),
        );
        let mut workspace = Workspace::new(runtime);
        let ctx = egui::Context::default();
        crate::frontend::theme::configure_style(&ctx);
        let mut heights = Vec::new();
        for count in [1, 3, 6] {
            workspace.notifications.history.clear();
            for _ in 0..count {
                workspace
                    .notifications
                    .push("Sync complete", "Your AniList lists are up to date.".into());
            }
            let mut height = 0.0;
            for _ in 0..2 {
                crate::frontend::tests::run_pass(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(800.0, 900.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                height = ui
                                    .scope(|ui| workspace.show_notifications(ui))
                                    .response
                                    .rect
                                    .height();
                            });
                        });
                    },
                );
            }
            heights.push(height);
        }
        assert!(
            heights[1] > heights[0] + 170.0,
            "Three rows should grow the popup: {heights:?}"
        );
        assert!(
            (heights[2] - heights[1]).abs() < 1.0,
            "Extra rows should scroll instead of growing: {heights:?}"
        );
        assert!(heights[2] < 400.0);
    }

    #[test]
    fn scheduled_notification_shows_and_updates_local_due_time() {
        let mut state = Notifications::default();
        let now = Instant::now();
        state.sync_scheduled(now + std::time::Duration::from_secs(3600), true);
        assert_eq!(state.history.len(), 1);
        assert!(state.history[0].detail.contains("local time"));
        let first = state.history[0].detail.clone();
        state.sync_scheduled(now + std::time::Duration::from_secs(7200), false);
        assert_eq!(state.history.len(), 1);
        assert_ne!(state.history[0].detail, first);
        state.history.clear();
        state.sync_scheduled(now, false);
        assert!(
            state.history.is_empty(),
            "rescheduling must not recreate cleared notifications"
        );
    }

    #[test]
    fn optional_notifications_respect_preferences_but_scheduling_is_always_shown() {
        let mut state = Notifications::default();
        state.notify_sync_started = false;
        state.notify_sync_complete = false;
        state.notify_episode_aired = false;
        state.notify_background_metadata_errors = false;
        state.sync_scheduled(Instant::now(), true);
        state.sync_started(true);
        state.sync_finished(Ok(1));
        state.sync_started(false);
        state.sync_finished(Err("offline"));
        state.observe_release(&release(1, 10), "Anime", 100);
        state.observe_release(&release(1, 20), "Anime", 100);
        assert_eq!(state.history.len(), 2);
        assert_eq!(state.history[0].title, "Sync failed");
        state.notify_episode_aired = true;
        state.observe_release(&release(1, 20), "Anime", 100);
        assert_eq!(
            state.history.len(),
            2,
            "suppressed releases must not replay"
        );
        state.observe_release(&release(1, 30), "Anime", 100);
        assert_eq!(state.history[0].title, "Episode aired");
        state.notify_sync_complete = true;
        state.sync_started(true);
        state.sync_finished(Ok(1));
        assert_eq!(state.history[0].title, "Sync complete");
        state.sync_started(true);
        state.sync_finished(Err("offline"));
        assert_eq!(state.history[0].title, "Sync failed");
    }

    #[test]
    fn sync_lifecycle_and_history_are_bounded() {
        let mut state = Notifications::default();
        state.sync_finished(Ok(0));
        assert!(state.history.is_empty());
        state.sync_started(true);
        state.sync_finished(Ok(42));
        state.sync_finished(Ok(42));
        assert_eq!(state.history.len(), 2);
        assert_eq!(state.history[0].title, "Sync complete");
        state.sync_started(false);
        state.sync_finished(Err("private server detail"));
        assert_eq!(state.history[0].title, "Sync failed");
        assert!(!state.history[0].detail.contains("private server detail"));
        let count = state.history.len();
        state.sync_finished(Err("duplicate"));
        assert_eq!(state.history.len(), count);
        for _ in 0..HISTORY_LIMIT {
            state.sync_started(true);
            state.sync_finished(Ok(1));
        }
        assert_eq!(state.history.len(), HISTORY_LIMIT);
        assert_eq!(state.unread_count(), HISTORY_LIMIT);
        state.mark_all_read();
        assert_eq!(state.unread_count(), 0);
    }
}
