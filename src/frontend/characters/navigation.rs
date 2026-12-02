use super::{CharacterBrowser, Detail, DetailSnapshot, Listing, ListingSnapshot, NavigationState};
use eframe::egui;

impl CharacterBrowser {
    pub(in crate::frontend) fn snapshot(&self) -> NavigationState {
        NavigationState {
            source: self.source.clone(),
            query: self.query.clone(),
            listing: ListingSnapshot {
                items: self.listing.items.clone(),
                preview_base: self.listing.preview_base.clone(),
                started: self.listing.started,
                checked_at: self.listing.checked_at,
                page: self.listing.page,
                has_next_page: self.listing.has_next_page,
                loading: self.listing.loading,
                requested_page: self.listing.requested_page,
                failed_page: self.listing.failed_page,
                error: self.listing.error.clone(),
            },
            detail: self.detail.as_ref().map(|detail| DetailSnapshot {
                character: detail.character.clone(),
                show_spoilers: detail.show_spoilers,
                checked_at: detail.checked_at,
                loading: detail.loading,
                error: detail.error.clone(),
            }),
        }
    }

    pub(in crate::frontend) fn restore(
        &mut self,
        ctx: &egui::Context,
        state: NavigationState,
        allow_requests: bool,
    ) {
        // Reject queued responses too, including those for the same source or ID.
        self.invalidate();
        self.source = state.source;
        self.query = state.query;
        let listing = state.listing;
        let resume_page = listing.loading.then_some(listing.requested_page).flatten();
        self.listing = Listing {
            items: listing.items,
            preview_base: listing.preview_base,
            started: listing.started,
            checked_at: if listing.loading {
                None
            } else {
                listing.checked_at
            },
            page: listing.page,
            has_next_page: listing.has_next_page,
            failed_page: listing.failed_page,
            error: listing.error,
            ..Default::default()
        };
        let resume_detail = state.detail.as_ref().is_some_and(|detail| detail.loading);
        self.detail = state.detail.map(|detail| Detail {
            character: detail.character,
            show_spoilers: detail.show_spoilers,
            checked_at: if detail.loading {
                None
            } else {
                detail.checked_at
            },
            error: detail.error,
            ..Default::default()
        });
        if allow_requests {
            if let Some(page) = resume_page {
                self.load_list(ctx, page);
            }
            if resume_detail {
                self.load_detail(ctx);
            }
        }
    }
}
