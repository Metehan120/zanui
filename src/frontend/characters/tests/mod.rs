use super::super::data::{entry_artwork, plain_text};
use super::detail::{anime_placeholder, spoiler_text};
use super::widgets::{CARD_GAP, PortraitLayout, card_layout, portrait_card};
use super::*;
use eframe::egui::vec2;
use zanui::backend::{
    cache::{ImageType, storage::CACHE_TTL},
    community::CharacterMedia,
};

mod favorites;
mod navigation;
mod preview;
mod rendering;
mod requests;

pub(super) fn character(id: u32) -> Character {
    Character {
        id,
        name: format!("Character {id}"),
        ..Default::default()
    }
}

pub(super) fn page(ids: &[u32], has_next_page: bool) -> CharacterPage {
    CharacterPage {
        items: ids.iter().copied().map(character).collect(),
        has_next_page,
    }
}

pub(super) fn send_page(
    browser: &CharacterBrowser,
    generation: u64,
    page: u32,
    result: Result<CharacterPage, String>,
) {
    browser
        .sender
        .send(Message::Listing {
            generation,
            page,
            result,
        })
        .unwrap();
}

pub(super) fn navigation_browser() -> CharacterBrowser {
    // Keep spawned requests unpolled so these tests never use the network.
    CharacterBrowser::new(Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    ))
}
