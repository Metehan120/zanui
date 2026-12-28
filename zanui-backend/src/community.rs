//! AniList account operations and separately cached, unauthenticated catalog queries.

use anilist_moe::AniListClient;
use serde::{Deserialize, Serialize};

use super::cache::AnimePage;

mod account;
mod catalog;
mod graphql;

pub use catalog::{
    characters::{
        cached_character, cached_characters, cached_favorite_characters, cached_media_characters,
        character, characters, favorite_characters, media_characters, refresh_character,
        refresh_characters, refresh_media_characters,
    },
    media_staff, media_streaming,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Viewer {
    pub id: u32,
    pub name: String,
    pub avatar: String,
    pub banner: String,
    pub site_url: String,
    pub anime_count: u32,
    pub episodes_watched: u32,
    pub minutes_watched: u64,
    pub mean_score: f32,
}

// Deliberately no Debug implementation: this client holds an access token.
#[derive(Clone)]
pub struct AccountClient {
    client: AniListClient,
}

#[derive(Clone, Debug, Default, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct Character {
    pub id: u32,
    pub name: String,
    pub native_name: String,
    pub image: String,
    pub description: String,
    pub gender: String,
    pub age: String,
    pub blood_type: String,
    pub favourites: u32,
    pub site_url: String,
    pub media: Vec<AnimePage>,
}

#[derive(Clone, Debug, Default, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct Staff {
    pub name: String,
    pub native_name: String,
    pub image: String,
    pub role: String,
    pub description: String,
    pub site_url: String,
}

/// An official service that has an anime.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct StreamingService {
    pub name: String,
    /// Always `http` or `https`.
    pub url: String,
    /// Such as `#F88B24`, or empty.
    pub color: String,
    /// What sets it apart from another link to the same service, such as a language.
    pub note: String,
}

#[derive(Clone, Debug, Default, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct CharacterPage {
    pub items: Vec<Character>,
    pub has_next_page: bool,
}
