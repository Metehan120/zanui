//! Studio discovery and safe-by-default main-studio anime catalogs.

use crate::frontend::i18n::tr;
#[cfg(test)]
mod tests;
mod view;

use std::{
    collections::BTreeSet,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use eframe::egui;
use tokio::{runtime::Runtime, task::JoinHandle};
use zanui::backend::{
    cache::{
        AnimePage,
        storage::{CACHE_TTL, now},
    },
    studios::{self, Studio, StudioAnimeSort, StudioCatalog, StudioPage},
};

use super::page_merge::append_unique_by;
use super::request_timeout::run;

const RETRY_DELAY: Duration = Duration::from_secs(60);

#[derive(Clone, Default)]
struct Listing<T> {
    items: Vec<T>,
    started: bool,
    page: u32,
    has_next_page: bool,
    fetched_at: u64,
    loading: bool,
    requested_page: Option<u32>,
    failed_page: Option<u32>,
    error: Option<String>,
    retry_after: Option<Instant>,
}

#[derive(Clone, Default)]
pub(super) struct NavigationState {
    cache_generation: u64,
    query: String,
    search: String,
    favorites_only: bool,
    favorite_ids: Vec<u32>,
    selected: Option<Studio>,
    sort: StudioAnimeSort,
    listing: Listing<Studio>,
    catalog: Listing<AnimePage>,
}

#[derive(Clone)]
enum Source {
    Search(String),
    Favorites(Vec<u32>),
    Catalog(u32, StudioAnimeSort),
}

enum Page {
    Studios(StudioPage),
    Anime(StudioCatalog),
}

struct Message {
    generation: u64,
    page: u32,
    preview: bool,
    result: Result<Page, String>,
}

pub struct StudioBrowser {
    runtime: Arc<Runtime>,
    sender: mpsc::Sender<Message>,
    receiver: mpsc::Receiver<Message>,
    state: NavigationState,
    generation: u64,
    task: Option<JoinHandle<()>>,
}

impl StudioBrowser {
    /// Construction and passive rendering do not initiate requests.
    pub fn new(runtime: Arc<Runtime>) -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            runtime,
            sender,
            receiver,
            state: NavigationState::default(),
            generation: 0,
            task: None,
        }
    }

    pub fn browse(&mut self, ctx: &egui::Context) {
        if self.state.selected.is_some() {
            self.cancel();
            self.state.selected = None;
        }
        if !self.state.listing.started {
            self.load(ctx, 1);
        } else {
            self.refresh_if_due(ctx);
        }
    }

    pub fn search_name(&mut self, ctx: &egui::Context, name: &str) {
        self.cancel();
        let search = name.trim().to_owned();
        if self.state.search != search {
            self.state.listing = Listing::default();
        }
        self.state.query.clone_from(&search);
        self.state.search = search;
        self.state.selected = None;
        self.load(ctx, 1);
    }

    pub fn refresh(&mut self, ctx: &egui::Context) {
        self.load(ctx, 1);
    }

    pub fn is_loading(&self) -> bool {
        if self.state.selected.is_some() {
            self.state.catalog.loading
        } else {
            self.state.listing.loading
        }
    }

    pub fn refresh_cache(&mut self, ctx: &egui::Context) {
        if !self.is_loading() {
            self.load_mode(ctx, 1, true);
        }
    }

    /// Cancel in-flight work and reject queued responses without hiding old data.
    pub fn invalidate(&mut self) {
        self.cancel();
        self.state.cache_generation = self.state.cache_generation.wrapping_add(1);
        self.state.listing.fetched_at = 0;
        self.state.catalog.fetched_at = 0;
        self.state.listing.retry_after = None;
        self.state.catalog.retry_after = None;
        self.state.listing.requested_page = None;
        self.state.catalog.requested_page = None;
    }

    /// Called only for the visible Studios view, outside a cache clear.
    pub fn refresh_if_due(&mut self, ctx: &egui::Context) {
        // Favorites are fetched only by explicit user actions, never frame/TTL work.
        if self.state.favorites_only && self.state.selected.is_none() {
            return;
        }
        let (loading, requested, started, fetched_at, retry_after) =
            if self.state.selected.is_some() {
                let list = &self.state.catalog;
                (
                    list.loading,
                    list.requested_page,
                    list.started,
                    list.fetched_at,
                    list.retry_after,
                )
            } else {
                let list = &self.state.listing;
                (
                    list.loading,
                    list.requested_page,
                    list.started,
                    list.fetched_at,
                    list.retry_after,
                )
            };
        if loading || !started {
            return;
        }
        if let Some(page) = requested {
            self.load(ctx, page);
            return;
        }
        if let Some(retry_after) = retry_after {
            let delay = retry_after.saturating_duration_since(Instant::now());
            if !delay.is_zero() {
                ctx.request_repaint_after(delay);
                return;
            }
        }
        // Preserve the cache's timestamp, including for previews and disk hits.
        let age = now().checked_sub(fetched_at).map(Duration::from_secs);
        if started && fetched_at != 0 {
            if let Some(age) = age.filter(|age| *age < CACHE_TTL) {
                ctx.request_repaint_after(CACHE_TTL - age);
                return;
            }
        }
        self.refresh(ctx);
    }

    /// Drain completions even while hidden; this never paints or starts requests.
    pub fn poll(&mut self, ctx: &egui::Context) -> Vec<(&'static str, String)> {
        let mut changed = false;
        let mut errors = Vec::new();
        while let Ok(message) = self.receiver.try_recv() {
            if message.generation != self.generation {
                continue;
            }
            let accepted = if self.state.selected.is_some() {
                accept(&mut self.state.catalog, &message, |page| match page {
                    Page::Anime(catalog) => Some((
                        catalog.page.items.clone(),
                        catalog.page.has_next_page,
                        catalog.page.fetched_at,
                    )),
                    _ => None,
                })
            } else {
                accept(&mut self.state.listing, &message, |page| match page {
                    Page::Studios(page) => {
                        Some((page.items.clone(), page.has_next_page, page.fetched_at))
                    }
                    _ => None,
                })
            };
            if accepted {
                if let Err(error) = &message.result {
                    let title = if self.state.selected.is_some() {
                        tr!(studio_catalog_failed)
                    } else {
                        tr!(studios_failed)
                    };
                    errors.push((title, error.clone()));
                }
                if let Ok(Page::Anime(catalog)) = &message.result {
                    self.state.selected = Some(catalog.studio.clone());
                }
                if !message.preview {
                    self.task = None;
                }
                changed = true;
            }
        }
        if changed {
            ctx.request_repaint();
        }
        errors
    }

    pub(super) fn detail_id(&self) -> Option<u32> {
        self.state.selected.as_ref().map(|studio| studio.id)
    }

    pub fn scroll_key(&self) -> String {
        match &self.state.selected {
            Some(studio) => format!("studio-catalog-{}-{}", studio.id, self.state.sort.graphql()),
            None => format!(
                "studio-search-{}-{:?}",
                self.state.favorites_only, self.state.search
            ),
        }
    }

    pub(super) fn snapshot(&self) -> NavigationState {
        self.state.clone()
    }

    pub(super) fn restore(
        &mut self,
        ctx: &egui::Context,
        mut state: NavigationState,
        allow_requests: bool,
    ) {
        self.cancel();
        if state.cache_generation != self.state.cache_generation {
            state.cache_generation = self.state.cache_generation;
            state.listing.fetched_at = 0;
            state.catalog.fetched_at = 0;
            state.listing.retry_after = None;
            state.catalog.retry_after = None;
            state.listing.requested_page = None;
            state.catalog.requested_page = None;
        }
        self.state = state;
        self.state.listing.loading = false;
        self.state.catalog.loading = false;
        let requested = if self.state.selected.is_some() {
            self.state.catalog.requested_page
        } else {
            self.state.listing.requested_page
        };
        // With requests disabled, retain the interrupted page for the next active
        // refresh_if_due call rather than silently advancing or losing pagination.
        if allow_requests {
            if let Some(page) = requested {
                self.load(ctx, page);
            }
        }
    }

    fn cancel(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.generation = self.generation.wrapping_add(1);
        self.state.listing.loading = false;
        self.state.catalog.loading = false;
    }

    pub fn open_studio(&mut self, ctx: &egui::Context, studio: Studio) {
        self.cancel();
        self.state.selected = Some(studio);
        self.state.catalog = Listing::default();
        self.load(ctx, 1);
    }

    fn load(&mut self, ctx: &egui::Context, page: u32) {
        self.load_mode(ctx, page, false);
    }

    fn load_mode(&mut self, ctx: &egui::Context, page: u32, force: bool) {
        if page == 0 || page > i32::MAX as u32 {
            return;
        }
        self.cancel();
        let source = if let Some(studio) = &self.state.selected {
            prepare(&mut self.state.catalog, page);
            Source::Catalog(studio.id, self.state.sort)
        } else {
            if self.state.favorites_only && self.state.favorite_ids.is_empty() {
                self.state.listing = Listing {
                    started: true,
                    ..Default::default()
                };
                return;
            }
            prepare(&mut self.state.listing, page);
            if self.state.favorites_only {
                Source::Favorites(self.state.favorite_ids.clone())
            } else {
                Source::Search(self.state.search.clone())
            }
        };
        let generation = self.generation;
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        self.task = Some(self.runtime.spawn(async move {
            let result = run(async {
                // Only page one is previewed. Appended pages are committed solely
                // from the final result, so stale cache cannot pollute the prefix.
                if page == 1 {
                    let cached_source = source.clone();
                    let cached = tokio::task::spawn_blocking(move || match cached_source {
                        Source::Search(query) => {
                            studios::cached_studios(&query, page).map(Page::Studios)
                        }
                        Source::Favorites(ids) => {
                            studios::cached_favorite_studios(&ids, page).map(Page::Studios)
                        }
                        Source::Catalog(id, sort) => {
                            studios::cached_studio_catalog(id, page as i32, false, sort)
                                .map(Page::Anime)
                        }
                    })
                    .await
                    .ok()
                    .flatten();
                    if let Some(cached) = cached {
                        let _ = sender.send(Message {
                            generation,
                            page,
                            preview: true,
                            result: Ok(cached),
                        });
                        ctx.request_repaint();
                    }
                }
                if force {
                    return match source {
                        Source::Favorites(ids) => studios::favorite_studios(&ids, page, true)
                            .await
                            .map(Page::Studios),
                        Source::Search(query) => studios::refresh_studios(&query, page)
                            .await
                            .map(Page::Studios),
                        Source::Catalog(id, sort) => {
                            studios::refresh_studio_catalog(id, page as i32, false, sort)
                                .await
                                .map(Page::Anime)
                        }
                    };
                }
                match source {
                    Source::Favorites(ids) => studios::favorite_studios(&ids, page, false)
                        .await
                        .map(Page::Studios),
                    Source::Search(query) => studios::search_studios(&query, page)
                        .await
                        .map(Page::Studios),
                    Source::Catalog(id, sort) => {
                        studios::studio_catalog(id, page as i32, false, sort)
                            .await
                            .map(Page::Anime)
                    }
                }
            })
            .await;
            let _ = sender.send(Message {
                generation,
                page,
                preview: false,
                result,
            });
            ctx.request_repaint();
        }));
    }

    fn sync_favorites(&mut self, favorites: &BTreeSet<u32>) {
        if self.state.favorite_ids.len() != favorites.len()
            || self.state.favorite_ids.iter().ne(favorites.iter())
        {
            self.state.favorite_ids.clear();
            self.state.favorite_ids.extend(favorites.iter().copied());
            if self.state.favorites_only {
                if self.state.selected.is_none() {
                    self.cancel();
                }
                // Keep surviving cards as a display-only preview, not a valid ID
                // page prefix. The next explicit fetch replaces it with page one.
                let mut items = std::mem::take(&mut self.state.listing.items);
                items.retain(|studio| favorites.contains(&studio.id));
                self.state.listing = Listing {
                    items,
                    started: true,
                    has_next_page: !favorites.is_empty(),
                    ..Default::default()
                };
            }
        }
    }

    fn set_favorites_only(&mut self, ctx: &egui::Context, enabled: bool) {
        self.cancel();
        self.state.favorites_only = enabled;
        self.state.listing = Listing::default();
        self.load(ctx, 1);
    }

    fn visible_studios(&self) -> Vec<&Studio> {
        let query = self
            .state
            .favorites_only
            .then(|| self.state.search.to_lowercase());
        self.state
            .listing
            .items
            .iter()
            .filter(|studio| {
                query.as_ref().is_none_or(|query| {
                    self.state.favorite_ids.binary_search(&studio.id).is_ok()
                        && (query.is_empty() || studio.name.to_lowercase().contains(query))
                })
            })
            .collect()
    }
}

impl Drop for StudioBrowser {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

fn prepare<T>(listing: &mut Listing<T>, page: u32) {
    listing.started = true;
    listing.loading = true;
    listing.requested_page = Some(page);
    listing.failed_page = None;
    listing.error = None;
    listing.retry_after = None;
}

trait Identified {
    fn id(&self) -> usize;
}

impl Identified for Studio {
    fn id(&self) -> usize {
        self.id as usize
    }
}

impl Identified for AnimePage {
    fn id(&self) -> usize {
        self.id
    }
}

fn accept<T: Identified>(
    listing: &mut Listing<T>,
    message: &Message,
    unpack: impl FnOnce(&Page) -> Option<(Vec<T>, bool, u64)>,
) -> bool {
    if !listing.loading || listing.requested_page != Some(message.page) {
        return false;
    }
    match &message.result {
        Ok(page) => {
            let Some((items, has_next_page, fetched_at)) = unpack(page) else {
                return false;
            };
            if message.preview {
                if message.page == 1 && listing.items.is_empty() {
                    listing.items = items;
                    listing.fetched_at = fetched_at;
                }
                return true;
            }
            if message.page == 1 {
                listing.items.clear();
                listing.fetched_at = fetched_at;
            } else {
                listing.fetched_at = listing.fetched_at.min(fetched_at);
            }
            append_unique_by(
                &mut listing.items,
                items,
                Identified::id,
                Identified::id,
                std::convert::identity,
            );
            listing.page = message.page;
            listing.has_next_page = has_next_page;
            listing.error = None;
            listing.failed_page = None;
            // Even an unexpectedly stale final response must not trigger a loop.
            if now()
                .checked_sub(fetched_at)
                .is_none_or(|age| age >= CACHE_TTL.as_secs())
            {
                listing.retry_after = Some(Instant::now() + RETRY_DELAY);
            }
        }
        Err(error) => {
            listing.error = Some(error.clone());
            listing.failed_page = Some(message.page);
            listing.retry_after = Some(Instant::now() + RETRY_DELAY);
        }
    }
    listing.loading = false;
    listing.requested_page = None;
    true
}
