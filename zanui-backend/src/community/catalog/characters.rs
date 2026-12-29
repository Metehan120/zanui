//! Character browse, cast, detail, and saved-ID queries.

use std::{collections::HashSet, sync::Arc};

use anilist_moe::{AniListClient, objects::media::Media};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    cache::{
        AnimePage,
        storage::{Storage, now},
    },
    community::{
        Character, CharacterPage,
        graphql::{Image, PaginationBudget, decode, next_page, valid_id},
    },
    rate_limit,
    timing::{self, Category},
};

use super::{CHARACTER_BUDGET, cached_public_query, public_query_mode, public_storage};

const CHARACTERS_QUERY: &str = r#"
query CommunityCharacters($search: String, $page: Int!, $sort: [CharacterSort]) {
    Page(page: $page, perPage: 30) {
        pageInfo { hasNextPage }
        characters(search: $search, sort: $sort) {
            id name { full native } image { large medium }
            description(asHtml: false) gender age bloodType favourites siteUrl
        }
    }
}"#;

const CHARACTER_QUERY: &str = r#"
query CommunityCharacter($id: Int!, $page: Int!) {
    Character(id: $id) {
        id name { full native } image { large medium }
        description(asHtml: false) gender age bloodType favourites siteUrl
        media(page: $page, perPage: 50, sort: [POPULARITY_DESC, ID]) {
            pageInfo { hasNextPage }
            nodes {
                id idMal type siteUrl
                title { userPreferred romaji english native }
                coverImage { extraLarge large medium }
                bannerImage description genres synonyms
                format status season seasonYear episodes duration chapters volumes
                averageScore meanScore popularity favourites isAdult updatedAt source
                startDate { year month day }
                endDate { year month day }
                nextAiringEpisode { episode airingAt }
                studios {
                    edges { isMain node { id name isAnimationStudio } }
                }
            }
        }
    }
}"#;

const MEDIA_CHARACTERS_QUERY: &str = r#"
query CommunityMediaCharacters($mediaId: Int!, $page: Int!) {
    Media(id: $mediaId) {
        characters(page: $page, perPage: 30, sort: [ROLE, RELEVANCE, ID]) {
            pageInfo { hasNextPage }
            nodes {
                id name { full native } image { large medium }
                description(asHtml: false) gender age bloodType favourites siteUrl
            }
        }
    }
}"#;

/// Browse favourites or search by name. Media associations are loaded by `character`.
pub async fn characters(search: &str, page: u32) -> Result<CharacterPage, String> {
    timing::measure(async {
        let client = rate_limit::client();
        characters_with(&client, public_storage().await, search, page).await
    })
    .await
}

async fn characters_with(
    client: &AniListClient,
    storage: Option<Arc<Storage>>,
    search: &str,
    page: u32,
) -> Result<CharacterPage, String> {
    characters_with_mode(client, storage, search, page, false).await
}

pub async fn refresh_characters(search: &str, page: u32) -> Result<CharacterPage, String> {
    let _activity = timing::span(Category::Api);
    characters_with_mode(
        &rate_limit::client(),
        public_storage().await,
        search,
        page,
        true,
    )
    .await
}

async fn characters_with_mode(
    client: &AniListClient,
    storage: Option<Arc<Storage>>,
    search: &str,
    page: u32,
    force: bool,
) -> Result<CharacterPage, String> {
    let page = page.max(1);
    valid_id(page, "page")?;
    let variables = character_variables(search, page);
    public_query_mode(
        client,
        storage,
        "characters",
        CHARACTERS_QUERY,
        variables,
        parse_characters,
        force,
    )
    .await
}

/// Loads the character and every page of its associated media, including manga.
/// `on_part` gets the character with the media so far after each page but the last.
pub async fn character(
    id: u32,
    on_part: impl Fn(&Character) + Send + Sync,
) -> Result<Character, String> {
    timing::measure(async {
        character_with_mode(
            &rate_limit::client(),
            public_storage().await,
            id,
            CHARACTER_BUDGET,
            false,
            on_part,
        )
        .await
    })
    .await
}

pub async fn refresh_character(id: u32) -> Result<Character, String> {
    let _activity = timing::span(Category::Api);
    character_with_mode(
        &rate_limit::client(),
        public_storage().await,
        id,
        CHARACTER_BUDGET,
        true,
        |_| (),
    )
    .await
}

async fn character_with_mode(
    client: &AniListClient,
    storage: Option<Arc<Storage>>,
    id: u32,
    budget: PaginationBudget,
    force: bool,
    on_part: impl Fn(&Character) + Send + Sync,
) -> Result<Character, String> {
    valid_id(id, "character ID")?;
    let mut page = 1;
    let mut result: Option<Character> = None;
    let mut seen = HashSet::new();
    let mut received = 0;
    loop {
        let (mut character, has_next) = public_query_mode(
            client,
            storage.clone(),
            "character-media:v3",
            CHARACTER_QUERY,
            json!({"id": id, "page": page}),
            move |data| parse_character(data, id),
            force,
        )
        .await?;
        received += character.media.len();
        budget.check_entries(received)?;
        let previous_len = seen.len();
        let media = std::mem::take(&mut character.media);
        let result = result.get_or_insert(character);
        result
            .media
            .extend(media.into_iter().filter(|media| seen.insert(media.id)));
        budget.check_page(page, received, seen.len() - previous_len, has_next)?;
        if !has_next {
            break;
        }
        on_part(result);
        page = next_page(page)?;
    }
    result.ok_or_else(|| "AniList returned no character".into())
}

/// Returns one cast page; callers can continue while `has_next_page` is true.
pub async fn media_characters(media_id: u32, page: u32) -> Result<CharacterPage, String> {
    timing::measure(async {
        let client = rate_limit::client();
        media_characters_with(&client, public_storage().await, media_id, page).await
    })
    .await
}

async fn media_characters_with(
    client: &AniListClient,
    storage: Option<Arc<Storage>>,
    media_id: u32,
    page: u32,
) -> Result<CharacterPage, String> {
    media_characters_with_mode(client, storage, media_id, page, false).await
}

pub async fn refresh_media_characters(media_id: u32, page: u32) -> Result<CharacterPage, String> {
    let _activity = timing::span(Category::Api);
    media_characters_with_mode(
        &rate_limit::client(),
        public_storage().await,
        media_id,
        page,
        true,
    )
    .await
}

async fn media_characters_with_mode(
    client: &AniListClient,
    storage: Option<Arc<Storage>>,
    media_id: u32,
    page: u32,
    force: bool,
) -> Result<CharacterPage, String> {
    valid_id(media_id, "media ID")?;
    let page = page.max(1);
    valid_id(page, "page")?;
    public_query_mode(
        client,
        storage,
        "media-characters",
        MEDIA_CHARACTERS_QUERY,
        json!({"mediaId": media_id, "page": page}),
        parse_cast,
        force,
    )
    .await
}

fn character_variables(search: &str, page: u32) -> Value {
    let search = search.trim();
    json!({
        "search": if search.is_empty() { None } else { Some(search) },
        "page": page,
        "sort": if search.is_empty() { vec!["FAVOURITES_DESC", "ID"] } else { vec!["SEARCH_MATCH", "ID"] },
    })
}

/// Keep each explicit favorite-page request within one bounded GraphQL batch.
const FAVORITE_BATCH_SIZE: usize = 20;

fn favorite_batch(ids: &[u32], page: u32) -> Result<(Vec<u32>, bool), String> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    for &id in &ids {
        valid_id(id, "character ID")?;
    }
    let page = page.max(1);
    valid_id(page, "page")?;
    let start = (page as usize - 1)
        .saturating_mul(FAVORITE_BATCH_SIZE)
        .min(ids.len());
    let end = start.saturating_add(FAVORITE_BATCH_SIZE).min(ids.len());
    Ok((ids[start..end].to_vec(), end < ids.len()))
}

// The client requires static documents. Intern only the 20 possible batch
// shapes, never saved IDs or user text, so this allocation is strictly bounded.
static FAVORITE_QUERIES: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
    (1..=FAVORITE_BATCH_SIZE).map(|size| {
        let declarations = (0..size).map(|index| format!("$id{index}: Int!")).collect::<Vec<_>>();
        // Character(id:) is the supported root field also used by CHARACTER_QUERY.
        let fields = (0..size).map(|index| format!("c{index}: Character(id: $id{index}) {{ id name {{ full native }} image {{ large }} favourites siteUrl }}")).collect::<Vec<_>>();
        format!("query FavoriteCharacters({}) {{ {} }}", declarations.join(", "), fields.join(" "))
    }).collect()
});

fn favorite_query(ids: &[u32]) -> (&'static str, Value) {
    assert!(!ids.is_empty() && ids.len() <= FAVORITE_BATCH_SIZE);
    let variables = ids
        .iter()
        .enumerate()
        .map(|(index, id)| (format!("id{index}"), json!(id)))
        .collect::<serde_json::Map<_, _>>();
    (
        FAVORITE_QUERIES[ids.len() - 1].as_str(),
        Value::Object(variables),
    )
}

fn favorite_parser(
    ids: &[u32],
) -> impl Fn(&Value) -> Result<Vec<Character>, String> + Copy + Send + 'static {
    // Own the bounded batch so the same Copy parser validates reads and admission.
    let mut expected = [0; FAVORITE_BATCH_SIZE];
    expected[..ids.len()].copy_from_slice(ids);
    let len = ids.len();
    move |data| parse_favorite_batch(data, &expected[..len])
}

fn parse_favorite_batch(data: &Value, expected: &[u32]) -> Result<Vec<Character>, String> {
    let object = data.as_object().ok_or("Invalid favorite character batch")?;
    if object.len() != expected.len() {
        return Err("AniList returned an incomplete or unexpected favorite character batch".into());
    }
    let mut items = Vec::new();
    for (index, &id) in expected.iter().enumerate() {
        let value = object
            .get(&format!("c{index}"))
            .ok_or("Missing favorite character alias")?;
        // Deleted characters are nullable; do not discard the other saved IDs.
        if !value.is_null() {
            let character: RemoteCharacter = decode(value, "favorite character")?;
            valid_id(character.id, "character ID")?;
            if character.id != id {
                return Err("AniList returned the wrong favorite character for an alias".into());
            }
            items.push(character.into_character()?);
        }
    }
    Ok(items)
}

async fn favorite_characters_with(
    client: &AniListClient,
    storage: Option<Arc<Storage>>,
    ids: &[u32],
    page: u32,
    force: bool,
) -> Result<CharacterPage, String> {
    let (ids, has_next_page) = favorite_batch(ids, page)?;
    if ids.is_empty() {
        return Ok(CharacterPage {
            items: Vec::new(),
            has_next_page,
        });
    }
    let (document, variables) = favorite_query(&ids);
    let items = public_query_mode(
        client,
        storage,
        "favorite-characters",
        document,
        variables,
        favorite_parser(&ids),
        force,
    )
    .await?;
    Ok(CharacterPage {
        items,
        has_next_page,
    })
}

/// Fetch one sorted, deduplicated page of saved IDs using public cache/rate limits.
/// `force` bypasses fresh cache entries, like the other explicit refresh APIs.
pub async fn favorite_characters(
    ids: &[u32],
    page: u32,
    force: bool,
) -> Result<CharacterPage, String> {
    timing::measure(async {
        favorite_characters_with(
            &rate_limit::client(),
            public_storage().await,
            ids,
            page,
            force,
        )
        .await
    })
    .await
}

pub async fn cached_favorite_characters(ids: &[u32], page: u32) -> Option<CharacterPage> {
    let _activity = timing::span(Category::Cache);
    let (ids, has_next_page) = favorite_batch(ids, page).ok()?;
    if ids.is_empty() {
        return Some(CharacterPage {
            items: Vec::new(),
            has_next_page,
        });
    }
    let (_, variables) = favorite_query(&ids);
    let items =
        cached_public_query(public_storage().await, "favorite-characters", variables).await?;
    Some(CharacterPage {
        items,
        has_next_page,
    })
}

/// Reads a public character page, fresh or stale, without network access or writes.
pub async fn cached_characters(search: &str, page: u32) -> Option<CharacterPage> {
    let _activity = timing::span(Category::Cache);
    let page = page.max(1);
    valid_id(page, "page").ok()?;
    cached_public_query(
        public_storage().await,
        "characters",
        character_variables(search, page),
    )
    .await
}

/// Reads a public cast page, fresh or stale, without network access or writes.
pub async fn cached_media_characters(media_id: u32, page: u32) -> Option<CharacterPage> {
    let _activity = timing::span(Category::Cache);
    valid_id(media_id, "media ID").ok()?;
    let page = page.max(1);
    valid_id(page, "page").ok()?;
    cached_public_query(
        public_storage().await,
        "media-characters",
        json!({"mediaId": media_id, "page": page}),
    )
    .await
}

/// Returns only a complete cached detail aggregate; missing or invalid pages are a miss.
pub async fn cached_character(id: u32) -> Option<Character> {
    let _activity = timing::span(Category::Cache);
    cached_character_with(public_storage().await, id, CHARACTER_BUDGET).await
}

async fn cached_character_with(
    storage: Option<Arc<Storage>>,
    id: u32,
    budget: PaginationBudget,
) -> Option<Character> {
    valid_id(id, "character ID").ok()?;
    let mut page = 1;
    let mut result: Option<Character> = None;
    let mut seen = HashSet::new();
    let mut received = 0;
    loop {
        let (mut character, has_next) = cached_public_query::<(Character, bool)>(
            storage.clone(),
            "character-media:v3",
            json!({"id": id, "page": page}),
        )
        .await?;
        received += character.media.len();
        budget.check_entries(received).ok()?;
        let previous_len = seen.len();
        let media = std::mem::take(&mut character.media);
        let result = result.get_or_insert(character);
        result
            .media
            .extend(media.into_iter().filter(|media| seen.insert(media.id)));
        budget
            .check_page(page, received, seen.len() - previous_len, has_next)
            .ok()?;
        if !has_next {
            break;
        }
        page = next_page(page).ok()?;
    }
    result
}

fn parse_characters(data: &Value) -> Result<CharacterPage, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Page {
        page_info: PageInfo,
        characters: Vec<Option<RemoteCharacter>>,
    }
    let page: Page = decode(&data["Page"], "character page")?;
    character_page(page.characters, page.page_info.has_next_page)
}

fn parse_cast(data: &Value) -> Result<CharacterPage, String> {
    let connection: Connection<RemoteCharacter> =
        decode(&data["Media"]["characters"], "media cast")?;
    character_page(connection.nodes, connection.page_info.has_next_page)
}

fn character_page(
    nodes: Vec<Option<RemoteCharacter>>,
    has_next_page: bool,
) -> Result<CharacterPage, String> {
    Ok(CharacterPage {
        items: nodes
            .into_iter()
            .flatten()
            .map(RemoteCharacter::into_character)
            .collect::<Result<_, _>>()?,
        has_next_page,
    })
}

fn parse_character(data: &Value, expected_id: u32) -> Result<(Character, bool), String> {
    let mut remote: RemoteCharacter = decode(&data["Character"], "character")?;
    if remote.id != expected_id {
        return Err("AniList returned the wrong character".into());
    }
    let media = remote
        .media
        .take()
        .ok_or("AniList returned no character media connection")?;
    let mut character = remote.into_character()?;
    let fetched_at = now();
    for node in media.nodes.into_iter().flatten() {
        valid_id(node.id, "media ID")?;
        let mut page = AnimePage::from(node);
        page.fetched_at = fetched_at;
        character.media.push(page);
    }
    Ok((character, media.page_info.has_next_page))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Connection<T> {
    page_info: PageInfo,
    nodes: Vec<Option<T>>,
}

#[derive(Default, Deserialize)]
struct CharacterName {
    full: Option<String>,
    native: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteCharacter {
    id: u32,
    name: Option<CharacterName>,
    image: Option<Image>,
    description: Option<String>,
    gender: Option<String>,
    age: Option<String>,
    blood_type: Option<String>,
    favourites: Option<u32>,
    site_url: Option<String>,
    media: Option<Connection<Media>>,
}

impl RemoteCharacter {
    fn into_character(self) -> Result<Character, String> {
        valid_id(self.id, "character ID")?;
        let name = self.name.unwrap_or_default();
        Ok(Character {
            id: self.id,
            name: name
                .full
                .or_else(|| name.native.clone())
                .unwrap_or_default(),
            native_name: name.native.unwrap_or_default(),
            image: self.image.unwrap_or_default().url(),
            description: self.description.unwrap_or_default(),
            gender: self.gender.unwrap_or_default(),
            age: self.age.unwrap_or_default(),
            blood_type: self.blood_type.unwrap_or_default(),
            favourites: self.favourites.unwrap_or_default(),
            site_url: self.site_url.unwrap_or_default(),
            media: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_of_a_character_come_with_what_a_card_shows() {
        let data = json!({"Character": {
            "id": 40, "name": {"full": "Luffy", "native": null}, "image": null,
            "description": null, "gender": null, "age": null, "bloodType": null,
            "favourites": 1, "siteUrl": null,
            "media": {"pageInfo": {"hasNextPage": true}, "nodes": [null, {
                "id": 21, "type": "ANIME", "title": {"userPreferred": "ONE PIECE"},
                "format": "TV", "seasonYear": 1999, "averageScore": 87, "isAdult": false
            }]}
        }});
        let (character, more) = parse_character(&data, 40).unwrap();
        assert!(more);
        let [page] = &character.media[..] else {
            panic!("one title expected");
        };
        assert_eq!((page.id, page.title.as_str()), (21, "ONE PIECE"));
        assert_eq!(
            (page.average_score, page.season_year),
            (Some(87), Some(1999))
        );
        assert_eq!(page.is_adult, Some(false));
        assert!(page.fetched_at > 0);
        assert!(parse_character(&data, 41).is_err());
    }
}
