use std::{
    collections::BTreeSet,
    sync::{Arc, mpsc},
    time::Instant,
};

use eframe::egui;
use tokio::{runtime::Runtime, task::JoinHandle};
use zanui::backend::{
    cache::AnimePage,
    community::{Character, CharacterPage},
};

use super::images::Images;

mod detail;
mod listing;
mod navigation;
mod requests;
pub(super) mod widgets;

pub(in crate::frontend) use detail::{anime_placeholder, media_label, media_title, spoiler_text};

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    Browse(String),
    Favorites { ids: Vec<u32>, search: String },
    Cast { media_id: u32, title: String },
}

#[derive(Default)]
struct Listing {
    items: Vec<Character>,
    // Confirmed prefix beneath an uncommitted appended cache preview.
    preview_base: Option<Vec<Character>>,
    started: bool,
    checked_at: Option<Instant>,
    page: u32,
    has_next_page: bool,
    loading: bool,
    requested_page: Option<u32>,
    failed_page: Option<u32>,
    error: Option<String>,
    task: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Detail {
    character: Character,
    show_spoilers: bool,
    checked_at: Option<Instant>,
    loading: bool,
    error: Option<String>,
    task: Option<JoinHandle<()>>,
}

#[derive(Clone)]
pub(super) struct NavigationState {
    source: Source,
    query: String,
    listing: ListingSnapshot,
    detail: Option<DetailSnapshot>,
}

#[derive(Clone)]
struct ListingSnapshot {
    items: Vec<Character>,
    preview_base: Option<Vec<Character>>,
    started: bool,
    checked_at: Option<Instant>,
    page: u32,
    has_next_page: bool,
    loading: bool,
    requested_page: Option<u32>,
    failed_page: Option<u32>,
    error: Option<String>,
}

#[derive(Clone)]
struct DetailSnapshot {
    character: Character,
    show_spoilers: bool,
    checked_at: Option<Instant>,
    loading: bool,
    error: Option<String>,
}

enum Message {
    CachedListing {
        generation: u64,
        page: u32,
        result: CharacterPage,
    },
    CachedDetail {
        generation: u64,
        id: u32,
        character: Character,
    },
    Listing {
        generation: u64,
        page: u32,
        result: Result<CharacterPage, String>,
    },
    Detail {
        generation: u64,
        id: u32,
        result: Result<Character, String>,
    },
}

pub struct CharacterBrowser {
    runtime: Arc<Runtime>,
    sender: mpsc::Sender<Message>,
    receiver: mpsc::Receiver<Message>,
    source: Source,
    query: String,
    listing: Listing,
    list_generation: u64,
    known_favorites: Option<Vec<u32>>,
    detail: Option<Detail>,
    detail_generation: u64,
    markdown: egui_commonmark::CommonMarkCache,
}

impl CharacterBrowser {
    /// Construction and passive rendering never start requests.
    pub fn new(runtime: Arc<Runtime>) -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            runtime,
            sender,
            receiver,
            source: Source::Browse(String::new()),
            query: String::new(),
            listing: Listing::default(),
            list_generation: 0,
            known_favorites: None,
            detail: None,
            detail_generation: 0,
            markdown: egui_commonmark::CommonMarkCache::default(),
        }
    }

    pub(super) fn detail_id(&self) -> Option<u32> {
        self.detail.as_ref().map(|detail| detail.character.id)
    }

    pub fn scroll_key(&self) -> String {
        match &self.detail {
            Some(detail) => format!("character-{}", detail.character.id),
            None => format!("cast-{:?}", self.source),
        }
    }

    /// Returns a media placeholder retaining its kind; the parent opens its full detail.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        images: &mut Images,
        favorites: &mut BTreeSet<u32>,
    ) -> Option<AnimePage> {
        self.known_favorites = Some(favorites.iter().copied().collect());
        let result = ui
            .push_id("character-browser", |ui| {
                if self.detail.is_some() {
                    self.show_detail(ui, images, favorites)
                } else {
                    self.show_listing(ui, images, favorites);
                    None
                }
            })
            .inner;
        self.known_favorites = Some(favorites.iter().copied().collect());
        result
    }
}
