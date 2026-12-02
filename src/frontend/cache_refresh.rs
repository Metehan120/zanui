use super::data::{Feed, Request};
use super::{List, Message, View, Zanui};
use eframe::egui::{self};
use std::sync::Arc;
use std::time::{Duration, Instant};
use zanui::backend::cache::{ANIME_PAGE_CACHE, ClearScope};

pub(super) const CACHE_REFRESH_COOLDOWN: Duration = Duration::from_secs(5);

impl Zanui {
    pub(super) fn cache_refresh_remaining(&self) -> Duration {
        self.cache_refresh_ready_at
            .map_or(Duration::ZERO, |deadline| {
                deadline.saturating_duration_since(Instant::now())
            })
    }

    pub(super) fn cache_refresh_status(&self, ctx: &egui::Context) -> Option<String> {
        if self.refreshing_cache {
            return Some("Refreshing…".into());
        }
        let wait = self.cache_refresh_remaining();
        if wait.is_zero() {
            return None;
        }
        ctx.request_repaint_after(wait.min(Duration::from_secs(1)));
        Some(format!("Refresh in {} s", wait.as_secs_f64().ceil() as u64))
    }

    #[cfg(test)]
    pub(super) fn prepare_cache_refresh(&mut self) -> bool {
        self.prepare_cache_clear(ClearScope::All)
    }

    pub(super) fn prepare_cache_clear(&mut self, scope: ClearScope) -> bool {
        if self.refreshing_cache || !self.cache_refresh_remaining().is_zero() {
            return false;
        }
        self.refreshing_cache = true;
        self.cache_clear_scope = scope;
        self.cache_reload_pending = false;
        self.cache_refresh_error = None;
        if scope != ClearScope::Images {
            self.disk_titles.invalidate();
            self.online_titles.invalidate();
            self.recommendations = Default::default();
            self.this_week.clear_metadata();
            for state in self.listings.values_mut() {
                if let Some(task) = state.task.take() {
                    task.abort();
                }
                state.generation += 1;
                state.loading = false;
                state.error = None;
            }
            self.detail_generation += 1;
            if let Some(detail) = &mut self.detail {
                if let Some(task) = detail.task.take() {
                    task.abort();
                }
                detail.generation = self.detail_generation;
                detail.loading = false;
            }
            if let Some(detail) = &mut self.spotlight {
                if let Some(task) = detail.task.take() {
                    task.abort();
                }
                detail.generation += 1;
                detail.loading = false;
                detail.refreshed_at = None;
            }
            self.characters.invalidate();
            self.studios.invalidate();
            self.workspace.invalidate_watching_metadata();
        }
        if scope != ClearScope::Metadata {
            self.images.cancel_pending();
            self.images.set_paused(true);
        }
        true
    }

    /// Start a scoped clear; returns false if another clear or cooldown is active.
    pub(super) fn clear_cache(&mut self, ctx: &egui::Context, scope: ClearScope) -> bool {
        if !self.prepare_cache_clear(scope) {
            return false;
        }
        if scope != ClearScope::Images {
            self.preview.close(ctx);
        }
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        self.cache_refresh_task = Some(self.runtime.spawn(async move {
            let result = tokio::task::spawn_blocking(move || {
                ANIME_PAGE_CACHE
                    .clear_scope(scope)
                    .map_err(|error| error.to_string())
            })
            .await
            .unwrap_or_else(|error| Err(error.to_string()));
            let _ = sender.send(Message::CacheCleared(result));
            ctx.request_repaint();
        }));
        true
    }

    pub(super) fn area_refresh_loading(&self) -> bool {
        let lists: &[List] = match self.view {
            View::Home => &[List::Trending, List::Popular, List::Upcoming],
            View::Discover => &[List::Discover],
            View::Search => &[List::Search],
            View::Characters => return self.characters.is_loading(),
            View::Studios => return self.studios.is_loading(),
            _ => &[],
        };
        lists.iter().any(|list| self.listings[list].loading)
    }

    pub(super) fn refresh_visible_view(&mut self, ctx: &egui::Context) {
        match self.view {
            View::Detail => self.refresh_anime_cache(ctx),
            View::Account => self.workspace.refresh_profile(ctx),
            View::Home | View::Discover | View::Search | View::Characters | View::Studios => {
                self.refresh_current_area(ctx);
            }
            _ => {}
        }
    }

    /// Manual refresh bypasses fresh cache entries only for the active area.
    pub(super) fn refresh_current_area(&mut self, ctx: &egui::Context) {
        if self.refreshing_cache
            || self.area_refresh_loading()
            || !self.cache_refresh_remaining().is_zero()
        {
            return;
        }
        self.cache_refresh_ready_at = Some(Instant::now() + CACHE_REFRESH_COOLDOWN);
        if self.view == View::Home {
            self.refresh_spotlight(ctx, true);
        }
        self.refresh_area(ctx, true);
    }

    pub(super) fn reload_current_view(&mut self, ctx: &egui::Context) {
        self.refresh_area(ctx, false);
    }

    fn refresh_area(&mut self, ctx: &egui::Context, force: bool) {
        let refresh_list = if force {
            Self::force_refresh_list
        } else {
            Self::refresh_list
        };
        match self.view {
            View::Home => {
                for (list, feed) in [
                    (List::Trending, Feed::Trending),
                    (List::Popular, Feed::Popular),
                    (List::Upcoming, Feed::Upcoming),
                ] {
                    let request = self.listings[&list]
                        .request
                        .clone()
                        .unwrap_or_else(|| Request::feed(feed));
                    refresh_list(self, ctx, list, request);
                }
            }
            View::Discover => {
                let request = self.discover_request();
                refresh_list(self, ctx, List::Discover, request);
            }
            View::Search => {
                if let Some(request) = self.listings[&List::Search].request.clone() {
                    refresh_list(self, ctx, List::Search, request);
                }
            }
            View::Detail if !force => {
                if let Some(detail) = &self.detail {
                    self.load_detail(ctx, Arc::clone(&detail.page));
                }
            }
            View::Characters if force => self.characters.refresh_cache(ctx),
            View::Characters => self.characters.refresh(ctx),
            View::Studios if force => self.studios.refresh_cache(ctx),
            View::Studios => self.studios.refresh(ctx),
            View::Settings if !force => self.workspace.inspect_cache(ctx),
            View::Detail | View::Settings | View::Library | View::Statistics | View::Account => {}
        }
    }
}
