use crate::frontend::i18n::tr;
use std::time::Instant;

use eframe::egui;
use tokio::task::JoinHandle;
use zanui::backend::{
    cache::storage::CACHE_TTL,
    community::{self, Character},
};

use super::{CharacterBrowser, Detail, Listing, Message, Source};
use crate::frontend::{
    page_merge::{append_unique_by, prepare_final_merge, stage_cached_append},
    request_timeout::run,
};

impl CharacterBrowser {
    /// Enter global browsing, loading popular characters on the first visit.
    pub fn browse(&mut self, ctx: &egui::Context) {
        self.close_detail();
        if matches!(self.source, Source::Cast { .. }) {
            self.set_source(Source::Browse(String::new()));
            self.query.clear();
        }
        if !self.listing.started {
            self.load_list(ctx, 1);
        }
    }

    pub fn cast(&mut self, ctx: &egui::Context, media_id: u32, title: &str) {
        self.close_detail();
        // Updating a title does not invalidate an otherwise identical cast.
        let same_cast = matches!(self.source, Source::Cast { media_id: id, .. } if id == media_id);
        if same_cast {
            self.source = Source::Cast {
                media_id,
                title: title.into(),
            };
        } else {
            self.set_source(Source::Cast {
                media_id,
                title: title.into(),
            });
        }
        self.query.clear();
        if !self.listing.started {
            self.load_list(ctx, 1);
        }
    }

    /// Refresh the visible detail or restart the current listing at page one.
    pub fn refresh(&mut self, ctx: &egui::Context) {
        if self.detail.is_some() {
            self.load_detail(ctx);
        } else {
            self.load_list(ctx, 1);
        }
    }

    pub fn is_loading(&self) -> bool {
        self.detail
            .as_ref()
            .map_or(self.listing.loading, |detail| detail.loading)
    }

    pub fn refresh_cache(&mut self, ctx: &egui::Context) {
        if self.is_loading() {
            return;
        }
        if self.detail.is_some() {
            self.load_detail_mode(ctx, true);
        } else {
            self.load_list_mode(ctx, 1, true);
        }
    }

    /// Cancel work before clearing the cache without discarding the current view.
    pub fn invalidate(&mut self) {
        abort(&mut self.listing.task);
        self.list_generation += 1;
        self.listing.loading = false;
        self.listing.requested_page = None;
        self.listing.checked_at = None;
        self.detail_generation += 1;
        if let Some(detail) = &mut self.detail {
            abort(&mut detail.task);
            detail.loading = false;
            detail.checked_at = None;
        }
    }

    /// Call for the visible view only, outside an in-progress cache clear.
    pub fn refresh_if_due(&mut self, ctx: &egui::Context) {
        let checked_at = if let Some(detail) = &self.detail {
            if detail.loading {
                return;
            }
            detail.checked_at
        } else {
            if !self.listing.started || self.listing.loading {
                return;
            }
            self.listing.checked_at
        };
        // Character DTOs have no fetched_at, so this measures time since the
        // response was observed, not the age of a backend cache entry.
        if let Some(checked_at) = checked_at {
            let age = checked_at.elapsed();
            if age < CACHE_TTL {
                ctx.request_repaint_after(CACHE_TTL - age);
                return;
            }
        }
        self.refresh(ctx);
    }

    pub fn poll(&mut self, ctx: &egui::Context) -> Vec<(&'static str, String)> {
        let mut received = false;
        let mut errors = Vec::new();
        while let Ok(message) = self.receiver.try_recv() {
            let error = match &message {
                Message::Listing {
                    generation,
                    page,
                    result: Err(error),
                } if *generation == self.list_generation
                    && self.listing.loading
                    && self.listing.requested_page == Some(*page) =>
                {
                    Some((tr!(characters_failed), error.clone()))
                }
                Message::Detail {
                    generation,
                    id,
                    result: Err(error),
                } if *generation == self.detail_generation
                    && self
                        .detail
                        .as_ref()
                        .is_some_and(|detail| detail.loading && detail.character.id == *id) =>
                {
                    Some((tr!(character_details_failed), error.clone()))
                }
                _ => None,
            };
            self.accept(message);
            if let Some(error) = error {
                errors.push(error);
            }
            received = true;
        }
        if received {
            ctx.request_repaint();
        }
        errors
    }

    pub(super) fn set_source(&mut self, source: Source) {
        if self.source == source {
            return;
        }
        abort(&mut self.listing.task);
        self.list_generation += 1;
        self.listing = Listing::default();
        self.source = source;
        self.close_detail();
    }

    pub(super) fn prepare_list(&mut self, page: u32) -> u64 {
        abort(&mut self.listing.task);
        self.list_generation += 1;
        if page == 1 {
            self.listing.preview_base = None;
        }
        self.listing.started = true;
        self.listing.loading = true;
        self.listing.requested_page = Some(page);
        self.listing.failed_page = None;
        self.listing.error = None;
        self.list_generation
    }

    pub(super) fn load_list(&mut self, ctx: &egui::Context, page: u32) {
        self.load_list_mode(ctx, page, false);
    }

    fn load_list_mode(&mut self, ctx: &egui::Context, mut page: u32, force: bool) {
        // Observe membership during rendering, but only change request identity on
        // an explicit load/refresh. A heart click itself never starts a request.
        if let (Source::Favorites { ids, search }, Some(current)) =
            (&self.source, &self.known_favorites)
        {
            if ids != current {
                self.set_source(Source::Favorites {
                    ids: current.clone(),
                    search: search.clone(),
                });
                page = 1;
            }
        }
        let generation = self.prepare_list(page);
        let source = self.source.clone();
        if matches!(&source, Source::Favorites { ids, .. } if ids.is_empty()) {
            self.accept(Message::Listing {
                generation,
                page,
                result: Ok(community::CharacterPage {
                    items: Vec::new(),
                    has_next_page: false,
                }),
            });
            return;
        }
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        self.listing.task = Some(self.runtime.spawn(async move {
            let result = run(async {
                let cached = match &source {
                    Source::Browse(search) => community::cached_characters(search, page).await,
                    Source::Favorites { ids, .. } => {
                        community::cached_favorite_characters(ids, page).await
                    }
                    Source::Cast { media_id, .. } => {
                        community::cached_media_characters(*media_id, page).await
                    }
                };
                if let Some(result) = cached {
                    let _ = sender.send(Message::CachedListing {
                        generation,
                        page,
                        result,
                    });
                    ctx.request_repaint();
                }
                if force {
                    return match source {
                        Source::Browse(search) => {
                            community::refresh_characters(&search, page).await
                        }
                        Source::Favorites { ids, .. } => {
                            community::favorite_characters(&ids, page, true).await
                        }
                        Source::Cast { media_id, .. } => {
                            community::refresh_media_characters(media_id, page).await
                        }
                    };
                }
                match source {
                    Source::Browse(search) => community::characters(&search, page).await,
                    Source::Favorites { ids, .. } => {
                        community::favorite_characters(&ids, page, false).await
                    }
                    Source::Cast { media_id, .. } => {
                        community::media_characters(media_id, page).await
                    }
                }
            })
            .await;
            let _ = sender.send(Message::Listing {
                generation,
                page,
                result,
            });
            ctx.request_repaint();
        }));
    }

    pub(in crate::frontend) fn open_id(&mut self, ctx: &egui::Context, id: u32) {
        if self
            .detail
            .as_ref()
            .is_some_and(|detail| detail.character.id == id)
        {
            return;
        }
        let character = self
            .listing
            .items
            .iter()
            .find(|character| character.id == id)
            .cloned()
            .unwrap_or_else(|| Character {
                id,
                name: format!("Character {id}"),
                site_url: format!("https://anilist.co/character/{id}"),
                ..Default::default()
            });
        self.open(ctx, character);
    }

    pub(super) fn open(&mut self, ctx: &egui::Context, character: Character) {
        if super::super::preview::click(ctx) {
            super::super::preview::queue(
                ctx,
                super::super::preview::Target::Character(std::sync::Arc::new(character)),
            );
            return;
        }
        self.open_full(ctx, character);
    }

    pub(in crate::frontend) fn open_full(&mut self, ctx: &egui::Context, character: Character) {
        self.close_detail();
        self.detail = Some(Detail {
            character,
            ..Default::default()
        });
        self.load_detail(ctx);
    }

    pub(super) fn prepare_detail(&mut self) -> Option<(u64, u32)> {
        let detail = self.detail.as_mut()?;
        abort(&mut detail.task);
        self.detail_generation += 1;
        detail.loading = true;
        detail.error = None;
        Some((self.detail_generation, detail.character.id))
    }

    pub(super) fn load_detail(&mut self, ctx: &egui::Context) {
        self.load_detail_mode(ctx, false);
    }

    fn load_detail_mode(&mut self, ctx: &egui::Context, force: bool) {
        let Some((generation, id)) = self.prepare_detail() else {
            return;
        };
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        let task = self.runtime.spawn(async move {
            let result = run(async {
                if let Some(character) = community::cached_character(id).await {
                    let _ = sender.send(Message::CachedDetail {
                        generation,
                        id,
                        character,
                    });
                    ctx.request_repaint();
                }
                if force {
                    community::refresh_character(id).await
                } else {
                    community::character(id).await
                }
            })
            .await;
            let _ = sender.send(Message::Detail {
                generation,
                id,
                result,
            });
            ctx.request_repaint();
        });
        self.detail.as_mut().unwrap().task = Some(task);
    }

    pub(super) fn close_detail(&mut self) {
        if let Some(mut detail) = self.detail.take() {
            abort(&mut detail.task);
            self.detail_generation += 1;
        }
    }

    pub(super) fn accept(&mut self, message: Message) {
        match message {
            Message::CachedListing {
                generation,
                page,
                result,
            } => {
                if generation != self.list_generation
                    || !self.listing.loading
                    || self.listing.requested_page != Some(page)
                {
                    return;
                }
                let listing = &mut self.listing;
                // Never replace an already visible first-page view with an older cache.
                if page == 1 && !listing.items.is_empty() {
                    return;
                }
                if page > 1 {
                    stage_cached_append(&mut listing.items, &mut listing.preview_base);
                }
                append_unique(&mut listing.items, result.items);
                // A preview neither commits pagination nor renews checked_at/backoff.
            }
            Message::CachedDetail {
                generation,
                id,
                character,
            } => {
                let Some(detail) = &mut self.detail else {
                    return;
                };
                if generation != self.detail_generation
                    || !detail.loading
                    || id != detail.character.id
                    || character.id != id
                {
                    return;
                }
                if detail.checked_at.is_none() {
                    detail.character = character;
                }
            }
            Message::Listing {
                generation,
                page,
                result,
            } => {
                if generation != self.list_generation
                    || !self.listing.loading
                    || self.listing.requested_page != Some(page)
                {
                    return;
                }
                let listing = &mut self.listing;
                listing.loading = false;
                listing.task = None;
                listing.requested_page = None;
                // Back off after failures too, rather than retrying every frame.
                listing.checked_at = Some(Instant::now());
                match result {
                    Ok(result) => {
                        prepare_final_merge(
                            &mut listing.items,
                            &mut listing.preview_base,
                            page == 1,
                        );
                        append_unique(&mut listing.items, result.items);
                        listing.page = page;
                        listing.has_next_page = result.has_next_page;
                        listing.failed_page = None;
                        listing.error = None;
                    }
                    Err(error) => {
                        listing.failed_page = Some(page);
                        listing.error = Some(error);
                    }
                }
            }
            Message::Detail {
                generation,
                id,
                result,
            } => {
                let Some(detail) = &mut self.detail else {
                    return;
                };
                if generation != self.detail_generation
                    || id != detail.character.id
                    || !detail.loading
                {
                    return;
                }
                detail.loading = false;
                detail.task = None;
                detail.checked_at = Some(Instant::now());
                match result {
                    Ok(character) => {
                        detail.character = character;
                        detail.error = None;
                    }
                    Err(error) => detail.error = Some(error),
                }
            }
        }
    }
}

impl Drop for CharacterBrowser {
    fn drop(&mut self) {
        abort(&mut self.listing.task);
        if let Some(detail) = &mut self.detail {
            abort(&mut detail.task);
        }
    }
}

fn append_unique(items: &mut Vec<Character>, incoming: Vec<Character>) {
    append_unique_by(
        items,
        incoming,
        |item| item.id,
        |item| item.id,
        std::convert::identity,
    );
}

fn abort(task: &mut Option<JoinHandle<()>>) {
    if let Some(task) = task.take() {
        task.abort();
    }
}
