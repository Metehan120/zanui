use super::data::Request;
use super::page_merge::{append_unique_by, prepare_final_merge, stage_cached_append};
use super::request_timeout::{TIMEOUT_MESSAGE, run};
use super::{CACHE_REFRESH_COOLDOWN, Detail, List, Listing, Message, View, Zanui};
use crate::frontend::i18n::tr;
use eframe::egui::{self};

use std::sync::Arc;
use std::time::{Duration, Instant};
use zanui::backend::anilist;
use zanui::backend::cache::storage::CACHE_TTL;
use zanui::backend::cache::{AnimePage, SearchPage};

impl Zanui {
    pub(super) fn load(&mut self, ctx: &egui::Context, list: List, request: Request, append: bool) {
        let request = request.adult_allowed(self.workspace.enable_hentai);
        if self.refreshing_cache {
            return;
        }
        let state = self.listings.get_mut(&list).unwrap();
        if let Some(task) = state.task.take() {
            task.abort();
        }
        state.generation += 1;
        let generation = state.generation;
        let page = if append { state.page + 1 } else { 1 };
        if !append && state.request.as_ref() != Some(&request) {
            state.items.clear();
            state.page = 0;
            state.has_next_page = false;
            state.refreshed_at = None;
            state.preview_base = None;
        }
        state.failed_page = None;
        state.replace_pending = !append;
        state.request = Some(request.clone());
        state.loading = true;
        state.error = None;
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        state.task = Some(self.runtime.spawn(async move {
            let result = run(async {
                if let Some(cached) = request.clone().cached(page).await {
                    if cache_is_fresh(cached.fetched_at, request.cache_ttl()) {
                        return Ok(cached);
                    }
                    let _ = sender.send(Message::CachedListing {
                        list,
                        generation,
                        page,
                        result: cached,
                    });
                    ctx.request_repaint();
                }
                request.load(page).await
            })
            .await;
            let _ = sender.send(Message::Listing {
                list,
                generation,
                page,
                result,
            });
            ctx.request_repaint();
        }));
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        self.this_week.poll();
        self.images.poll(ctx);
        if let Some((title, detail)) = self.images.take_error_notice() {
            self.workspace.notify_error(title, detail);
        }

        let adult_was_enabled = self.workspace.enable_hentai;
        self.workspace.poll(ctx);
        if adult_was_enabled && !self.workspace.enable_hentai {
            self.disable_adult_content(ctx);
        }
        for (title, detail) in self
            .characters
            .poll(ctx)
            .into_iter()
            .chain(self.studios.poll(ctx))
            .chain(self.preview.poll(ctx))
        {
            if detail != TIMEOUT_MESSAGE {
                self.workspace.notify_error(title, detail);
            }
        }
        while let Ok(message) = self.receiver.try_recv() {
            self.accept(message);
        }
        if !self.refreshing_cache {
            self.disk_titles.poll(ctx, &self.runtime);
        }
        if self.cache_reload_pending {
            self.cache_reload_pending = false;
            self.reload_current_view(ctx);
        }
    }

    pub(super) fn accept(&mut self, message: Message) {
        match message {
            Message::ArtworkSaved(result) => {
                self.saving_detail_artwork = false;
                if let Err(error) = result {
                    self.workspace.notify_error(tr!(artwork_save_failed), error);
                }
            }
            Message::Spotlight { generation, result } => {
                if let Some(detail) = &mut self.spotlight
                    && detail.generation == generation
                {
                    detail.loading = false;
                    detail.task = None;
                    detail.refreshed_at = Some(Instant::now());
                    match result {
                        Ok(page) => detail.page = Arc::new(page),
                        Err(error) => detail.error = Some(error),
                    }
                }
            }
            Message::CacheCleared(result) => {
                self.refreshing_cache = false;
                self.cache_refresh_ready_at = Some(Instant::now() + CACHE_REFRESH_COOLDOWN);
                self.cache_refresh_task = None;
                self.images.set_paused(false);
                match result {
                    Ok(())
                        if self.cache_clear_scope == zanui::backend::cache::ClearScope::Images =>
                    {
                        if self.view == View::Settings {
                            self.cache_reload_pending = true;
                        }
                    }
                    Ok(()) => {
                        let now = Instant::now();
                        let expired = now - CACHE_TTL;
                        for state in self.listings.values_mut() {
                            let ttl = state.request.as_ref().map_or(CACHE_TTL, Request::cache_ttl);
                            state.refreshed_at = Some(now - ttl);
                        }
                        if let Some(detail) = &mut self.detail {
                            detail.refreshed_at = Some(expired);
                        }
                        self.cache_reload_pending = true;
                    }
                    Err(error) => {
                        self.workspace
                            .notify_error("Cache refresh failed", error.clone());
                        self.cache_refresh_error = Some(error);
                        if self.cache_clear_scope != zanui::backend::cache::ClearScope::Images {
                            for state in self.listings.values_mut() {
                                state.refreshed_at = Some(Instant::now());
                            }
                            if let Some(detail) = &mut self.detail {
                                detail.refreshed_at = Some(Instant::now());
                            }
                        }
                    }
                }
            }
            Message::CachedListing {
                list,
                generation,
                page,
                result,
            } => {
                let state = self.listings.get_mut(&list).unwrap();
                if generation != state.generation || !state.loading {
                    return;
                }
                let previous = state.items.clone();
                if page == 1 || state.replace_pending {
                    state.items.clear();
                } else {
                    stage_cached_append(&mut state.items, &mut state.preview_base);
                }
                merge_listing_items(&mut state.items, result.items);
                reveal_new_items(state, &previous);
                state.has_next_page = result.has_next_page;
                // Do not commit page progress or freshness before revalidation.
            }
            Message::CachedDetail { generation, page } => {
                if let Some(detail) = &mut self.detail
                    && detail.generation == generation
                    && detail.loading
                    && detail.page.id == page.id
                {
                    detail.page = Arc::new(page);
                    self.recently_viewed.update(&detail.page);
                }
            }
            Message::Listing {
                list,
                generation,
                page,
                result,
            } => {
                let state = self.listings.get_mut(&list).unwrap();
                if generation != state.generation {
                    return;
                }
                state.loading = false;
                state.task = None;
                match result {
                    Ok(result) => {
                        let previous = state.items.clone();
                        let replace = page == 1 || state.replace_pending;
                        prepare_final_merge(&mut state.items, &mut state.preview_base, replace);
                        if replace {
                            let ttl = state.request.as_ref().map_or(CACHE_TTL, Request::cache_ttl);
                            state.refreshed_at = Some(refresh_origin(result.fetched_at, ttl));
                        }
                        merge_listing_items(&mut state.items, result.items);
                        reveal_new_items(state, &previous);
                        state.page = page;
                        state.has_next_page = result.has_next_page;
                    }
                    Err(error) => {
                        if error != TIMEOUT_MESSAGE {
                            self.workspace
                                .notify_error("Anime listing failed", error.clone());
                        }
                        state.error = Some(error);
                        state.failed_page = Some(page);
                        state.refreshed_at = Some(Instant::now());
                    }
                }
            }
            Message::AnimeRefreshed { generation, result } => {
                let Some(detail) = &self.detail else {
                    return;
                };
                if detail.generation != generation {
                    return;
                }
                if let Ok(page) = &result {
                    self.images.invalidate(&detail.page.image);
                    if let Some(banner) = &detail.page.banner {
                        self.images.invalidate(banner);
                    }
                    self.images.invalidate(&page.image);
                    if let Some(banner) = &page.banner {
                        self.images.invalidate(banner);
                    }
                }
                self.accept(Message::Detail { generation, result });
            }
            Message::Detail { generation, result } => {
                let Some(detail) = &mut self.detail else {
                    return;
                };
                if detail.generation != generation {
                    return;
                }
                detail.loading = false;
                self.detail_loading_since = None;
                detail.task = None;
                detail.refreshed_at = Some(Instant::now());
                match result {
                    Ok(page) => {
                        detail.refreshed_at = Some(refresh_origin(page.fetched_at, CACHE_TTL));
                        detail.page = Arc::new(page);
                        self.recently_viewed.update(&detail.page);
                    }
                    Err(error) => {
                        if error != TIMEOUT_MESSAGE {
                            self.workspace
                                .notify_error("Anime details failed", error.clone());
                        }
                        detail.error = Some(error);
                    }
                }
            }
        }
    }

    pub(super) fn disable_adult_content(&mut self, ctx: &egui::Context) {
        self.include_adult = false;
        if self.genre == "Hentai" {
            self.genre.clear();
        }
        self.search_filters.disable_adult();
        self.recent_searches
            .retain(|spec| !spec.include_adult && spec.genre != "Hentai");
        let requests: Vec<_> = self
            .listings
            .iter()
            .filter_map(|(&list, state)| {
                let request = state.request.clone()?;
                let safe = request.clone().adult_allowed(false);
                (safe != request).then_some((list, safe))
            })
            .collect();
        for (list, request) in requests {
            let state = self.listings.get_mut(&list).unwrap();
            if let Some(task) = state.task.take() {
                task.abort();
            }
            *state = Listing {
                generation: state.generation + 1,
                ..Default::default()
            };
            self.load(ctx, list, request, false);
        }
    }

    pub(super) fn load_detail(&mut self, ctx: &egui::Context, page: Arc<AnimePage>) {
        if self.refreshing_cache {
            return;
        }

        if let Some(detail) = &mut self.detail
            && let Some(task) = detail.task.take()
        {
            task.abort();
        }

        self.detail_generation += 1;
        let generation = self.detail_generation;
        let spotlight = self
            .spotlight
            .as_ref()
            .filter(|spotlight| spotlight.page.id == page.id);
        let page = spotlight.map_or(page, |spotlight| Arc::clone(&spotlight.page));
        let reuse_spotlight = spotlight.is_some_and(|spotlight| {
            !spotlight.loading
                && spotlight.refreshed_at.is_some()
                && spotlight.error.is_none()
                && cache_is_fresh(spotlight.page.fetched_at, CACHE_TTL)
        });

        let id = page.id;
        if reuse_spotlight {
            let refreshed_at = Some(refresh_origin(page.fetched_at, CACHE_TTL));
            self.detail_loading_since = None;
            self.detail = Some(Detail {
                page,
                refreshed_at,
                generation,
                loading: false,
                error: None,
                task: None,
            });
            self.view = View::Detail;
            return;
        }
        self.detail_loading_since = Some(Instant::now());
        self.detail = Some(Detail {
            page,
            refreshed_at: None,
            generation,
            loading: true,
            error: None,
            task: None,
        });

        self.view = View::Detail;
        let sender = self.sender.clone();
        let ctx = ctx.clone();

        let task = self.runtime.spawn(async move {
            let result = run(async {
                match u32::try_from(id) {
                    Ok(id) => {
                        if let Some(cached) = anilist::ANILIST_CLIENT.cached_media_by_id(id).await {
                            if cache_is_fresh(cached.fetched_at, CACHE_TTL) {
                                return Ok(cached);
                            }
                            let _ = sender.send(Message::CachedDetail {
                                generation,
                                page: cached,
                            });
                            ctx.request_repaint();
                        }
                        anilist::ANILIST_CLIENT
                            .get_media_by_id(id)
                            .await
                            .map_err(|error| error.to_string())
                    }
                    Err(_) => Err("Invalid AniList ID".into()),
                }
            })
            .await;
            let _ = sender.send(Message::Detail { generation, result });
            ctx.request_repaint();
        });
        self.detail.as_mut().unwrap().task = Some(task);
    }

    pub(super) fn refresh_anime_cache(&mut self, ctx: &egui::Context) {
        if self.refreshing_cache {
            return;
        }
        let Some(detail) = &mut self.detail else {
            return;
        };
        if detail.loading {
            return;
        }
        let Ok(id) = u32::try_from(detail.page.id) else {
            return;
        };
        if id == 0 {
            return;
        }
        if let Some(task) = detail.task.take() {
            task.abort();
        }
        self.detail_generation += 1;
        let generation = self.detail_generation;
        detail.generation = generation;
        detail.loading = true;
        detail.error = None;
        self.detail_loading_since = Some(Instant::now());
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        detail.task = Some(self.runtime.spawn(async move {
            let result = run(anilist::ANILIST_CLIENT.refresh_media_by_id(id)).await;
            let _ = sender.send(Message::AnimeRefreshed { generation, result });
            ctx.request_repaint();
        }));
    }

    pub(super) fn refresh_list(&mut self, ctx: &egui::Context, list: List, request: Request) {
        self.revalidate_list(ctx, list, request, false);
    }

    pub(super) fn force_refresh_list(&mut self, ctx: &egui::Context, list: List, request: Request) {
        self.revalidate_list(ctx, list, request, true);
    }

    fn revalidate_list(&mut self, ctx: &egui::Context, list: List, request: Request, force: bool) {
        let request = request.adult_allowed(self.workspace.enable_hentai);
        if self.refreshing_cache {
            return;
        }
        if !force && self.listings[&list].request.as_ref() != Some(&request) {
            self.load(ctx, list, request, false);
            return;
        }
        let state = self.listings.get_mut(&list).unwrap();
        let pages = if state.request.as_ref() == Some(&request) {
            state.page.max(1)
        } else {
            1
        };
        if let Some(task) = state.task.take() {
            task.abort();
        }
        state.request = Some(request.clone());
        state.generation += 1;
        let generation = state.generation;
        state.loading = true;
        state.error = None;
        state.failed_page = None;
        state.replace_pending = true;
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        state.task = Some(self.runtime.spawn(async move {
            let refreshed = run(async {
                let mut combined = SearchPage {
                    fetched_at: u64::MAX,
                    ..Default::default()
                };
                let mut loaded = 0;
                for page in 1..=pages {
                    let result = if force {
                        request.clone().refresh(page).await?
                    } else {
                        request.clone().load(page).await?
                    };
                    combined.fetched_at = combined.fetched_at.min(result.fetched_at);
                    combined.items.extend(result.items);
                    combined.has_next_page = result.has_next_page;
                    loaded = page;
                    if !combined.has_next_page {
                        break;
                    }
                }
                Ok::<_, String>((combined, loaded))
            })
            .await;
            let (result, page) = match refreshed {
                Ok((result, page)) => (Ok(result), page),
                Err(error) => (Err(error), 1),
            };
            let _ = sender.send(Message::Listing {
                list,
                generation,
                page,
                result,
            });
            ctx.request_repaint();
        }));
    }

    pub(super) fn refresh_visible(&mut self, ctx: &egui::Context) {
        if self.refreshing_cache {
            return;
        }
        let visible: &[List] = match self.view {
            View::Home => &[List::Trending, List::Popular, List::Upcoming],
            View::Discover => &[List::Discover],
            View::Search => &[List::Search],
            View::Detail => &[List::Recommendations, List::Prequels, List::Sequels],
            View::Library
            | View::Characters
            | View::Studios
            | View::Statistics
            | View::Account
            | View::Settings => &[],
        };
        for &list in visible {
            let state = &self.listings[&list];
            if state.loading {
                continue;
            }
            if let (Some(refreshed_at), Some(request)) = (state.refreshed_at, state.request.clone())
            {
                let ttl = request.cache_ttl();
                if refreshed_at.elapsed() >= ttl {
                    self.refresh_list(ctx, list, request);
                } else {
                    ctx.request_repaint_after(ttl - refreshed_at.elapsed().min(ttl));
                }
            }
        }
        if self.view == View::Detail
            && let Some(detail) = &self.detail
            && !detail.loading
            && let Some(refreshed_at) = detail.refreshed_at
        {
            if refreshed_at.elapsed() >= CACHE_TTL {
                self.load_detail(ctx, Arc::clone(&detail.page));
            } else {
                ctx.request_repaint_after(CACHE_TTL - refreshed_at.elapsed().min(CACHE_TTL));
            }
        }
    }
}

fn merge_listing_items(items: &mut Vec<Arc<AnimePage>>, incoming: Vec<AnimePage>) {
    append_unique_by(items, incoming, |item| item.id, |item| item.id, Arc::new);
}

fn reveal_new_items(state: &mut Listing, previous: &[Arc<AnimePage>]) {
    let unchanged = state
        .items
        .iter()
        .zip(previous)
        .take_while(|(a, b)| a.id == b.id)
        .count();
    if unchanged < state.items.len() {
        state.reveal = Some((Instant::now(), unchanged));
    }
}

fn cache_is_fresh(fetched_at: u64, ttl: Duration) -> bool {
    zanui::backend::cache::storage::now()
        .checked_sub(fetched_at)
        .is_some_and(|age| age < ttl.as_secs())
}

fn refresh_origin(fetched_at: u64, ttl: Duration) -> Instant {
    let age = zanui::backend::cache::storage::now()
        .checked_sub(fetched_at)
        .unwrap_or(ttl.as_secs());
    Instant::now() - Duration::from_secs(age.min(ttl.as_secs()))
}
