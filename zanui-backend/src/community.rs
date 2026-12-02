//! Authenticated list operations and separately cached, unauthenticated character queries.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use anilist_moe::AniListClient;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::{
    cache::{
        MediaKind,
        service::{CachePayload, CacheService, RequestPolicy},
        storage::{CACHE_TTL, Storage},
    },
    library::{Entry, ListStatus},
    rate_limit,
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
    pub media: Vec<CharacterMedia>,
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

const MEDIA_STAFF_QUERY: &str = r#"
query CommunityMediaStaff($mediaId: Int!, $page: Int!) {
    Media(id: $mediaId) {
        staff(page: $page, perPage: 50, sort: [RELEVANCE, ID]) {
            pageInfo { hasNextPage }
            edges {
                role
                node {
                    name { full native } image { large medium }
                    description(asHtml: false) siteUrl
                }
            }
        }
    }
}"#;

/// Load credited staff using the shared public transport and metadata cache.
pub async fn media_staff(id: u32) -> Result<Vec<Staff>, String> {
    let _activity = crate::backend::timing::span(crate::backend::timing::Category::Api);
    valid_id(id, "media ID")?;
    let client = rate_limit::client();
    let storage = public_storage().await;
    let mut staff = Vec::new();
    for page in 1..=CHARACTER_BUDGET.pages {
        let (mut entries, has_next) = public_query_mode(
            &client,
            storage.clone(),
            "media-staff",
            MEDIA_STAFF_QUERY,
            json!({"mediaId": id, "page": page}),
            parse_media_staff,
            false,
        )
        .await?;
        if has_next && entries.is_empty() {
            return Err("AniList staff pagination made no progress".into());
        }
        staff.append(&mut entries);
        CHARACTER_BUDGET.check_entries(staff.len())?;
        if !has_next {
            return Ok(staff);
        }
    }
    Err("AniList staff pagination exceeded the page budget".into())
}

fn parse_media_staff(data: &Value) -> Result<(Vec<Staff>, bool), String> {
    let connection = &data["Media"]["staff"];
    let edges = connection["edges"]
        .as_array()
        .ok_or_else(|| "Invalid AniList staff connection".to_owned())?;
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let entries = edges
        .iter()
        .filter(|edge| edge["node"].is_object())
        .map(|edge| {
            let node = &edge["node"];
            Staff {
                name: text(&node["name"]["full"]),
                native_name: text(&node["name"]["native"]),
                image: node["image"]["large"]
                    .as_str()
                    .or_else(|| node["image"]["medium"].as_str())
                    .unwrap_or_default()
                    .to_owned(),
                role: text(&edge["role"]),
                description: text(&node["description"]),
                site_url: text(&node["siteUrl"]),
            }
        })
        .collect();
    let has_next = connection["pageInfo"]["hasNextPage"]
        .as_bool()
        .ok_or_else(|| "Invalid AniList staff pagination".to_owned())?;
    Ok((entries, has_next))
}

#[derive(Clone, Debug, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct CharacterMedia {
    pub id: u32,
    pub media_type: Option<MediaKind>,
    pub episodes: Option<u32>,
    pub chapters: Option<u32>,
    pub volumes: Option<u32>,
    pub title: String,
    pub title_english: Option<String>,
    pub title_romaji: Option<String>,
    pub title_native: Option<String>,
    pub image: String,
}

#[derive(Clone, Debug, Default, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct CharacterPage {
    pub items: Vec<Character>,
    pub has_next_page: bool,
}

// Generous bounds for automatic downloads, not the individual-page public APIs.
// Entry budgets count received non-null entries, including custom-list duplicates
// and overlapping pages, so even responses making slow progress remain bounded.
const LIST_BUDGET: PaginationBudget = PaginationBudget {
    pages: 1_000,
    entries: 100_000,
};
const CHARACTER_BUDGET: PaginationBudget = PaginationBudget {
    pages: 200,
    entries: 10_000,
};

#[derive(Clone, Copy)]
struct PaginationBudget {
    pages: u32,
    entries: usize,
}

impl PaginationBudget {
    fn check_entries(self, received: usize) -> Result<(), String> {
        if received > self.entries {
            return Err(format!(
                "AniList pagination exceeded the {} entry budget",
                self.entries
            ));
        }
        Ok(())
    }

    fn check_page(
        self,
        page: u32,
        received: usize,
        added: usize,
        has_next: bool,
    ) -> Result<(), String> {
        self.check_entries(received)?;
        if has_next && added == 0 {
            return Err("AniList pagination hasNext=true but added no new unique IDs".into());
        }
        if page > self.pages || (has_next && page >= self.pages) {
            return Err(format!(
                "AniList pagination exceeded the {} page budget",
                self.pages
            ));
        }
        if has_next && received >= self.entries {
            return Err(format!(
                "AniList pagination exhausted the {} entry budget",
                self.entries
            ));
        }
        Ok(())
    }
}

const VIEWER_QUERY: &str = r#"
query CommunityViewer {
    Viewer {
        id name avatar { large medium } bannerImage siteUrl
        statistics { anime { count episodesWatched minutesWatched meanScore } }
    }
}"#;

const LIST_QUERY: &str = r#"
query CommunityList($userId: Int!, $chunk: Int!, $type: MediaType!) {
    MediaListCollection(userId: $userId, type: $type, chunk: $chunk, perChunk: 500) {
        hasNextChunk
        lists {
            entries {
                mediaId status score(format: POINT_10_DECIMAL) progress progressVolumes notes updatedAt
                media {
                    id type title { userPreferred romaji english native }
                    coverImage { extraLarge large medium }
                    episodes chapters volumes duration genres isFavourite
                }
            }
        }
    }
}"#;

// Omitting private (rather than sending false or null) preserves private entries
// and their notes. Other unrepresented fields, such as repeat and dates, stay intact.
const SAVE_QUERY: &str = r#"
mutation CommunitySave($mediaId: Int!, $status: MediaListStatus!, $progress: Int!,
                       $scoreRaw: Int!, $notes: String!, $progressVolumes: Int) {
    SaveMediaListEntry(mediaId: $mediaId, status: $status, progress: $progress,
                       scoreRaw: $scoreRaw, notes: $notes,
                       progressVolumes: $progressVolumes) { id mediaId }
}"#;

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
                id type episodes chapters volumes
                title { userPreferred romaji english native }
                coverImage { extraLarge large medium }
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

impl AccountClient {
    /// Validates token syntax locally; `viewer` verifies the credentials with AniList.
    pub fn new(token: &str) -> Result<Self, String> {
        Self::with_client(rate_limit::client(), token)
    }

    fn with_client(mut client: AniListClient, token: &str) -> Result<Self, String> {
        let token = normalize_token(token)?;
        // set_token clones the configuration, retaining the exact shared transport.
        client.set_token(token);
        Ok(Self { client })
    }

    pub async fn viewer(&self) -> Result<Viewer, String> {
        super::timing::measure(async {
            let data = query(&self.client, VIEWER_QUERY, json!({})).await?;
            let remote: RemoteViewer = decode(&data["Viewer"], "viewer")?;
            valid_id(remote.id, "viewer ID")?;
            let stats = remote
                .statistics
                .and_then(|stats| stats.anime)
                .unwrap_or_default();
            Ok(Viewer {
                id: remote.id,
                name: remote.name,
                avatar: remote.avatar.unwrap_or_default().url(),
                banner: remote.banner_image.unwrap_or_default(),
                site_url: remote.site_url.unwrap_or_default(),
                anime_count: stats.count.unwrap_or_default(),
                episodes_watched: stats.episodes_watched.unwrap_or_default(),
                minutes_watched: stats.minutes_watched.unwrap_or_default(),
                mean_score: stats.mean_score.unwrap_or_default(),
            })
        })
        .await
    }

    /// Verify a restored session's owner with AniList before syncing its saved list.
    pub async fn verify_owner(&self, expected_id: u32) -> Result<(), String> {
        valid_id(expected_id, "owner ID")?;
        let viewer = self.viewer().await?;
        if viewer.id != expected_id {
            return Err(
                "Saved sign-in belongs to a different AniList account. Sign out and reconnect."
                    .into(),
            );
        }
        Ok(())
    }

    /// Downloads all anime and manga chunks atomically, coalescing custom lists.
    /// Account responses never enter the disposable public metadata cache.
    pub async fn list(&self, user_id: u32) -> Result<Vec<Entry>, String> {
        super::timing::measure(self.list_with_budget(user_id, LIST_BUDGET)).await
    }

    async fn list_with_budget(
        &self,
        user_id: u32,
        budget: PaginationBudget,
    ) -> Result<Vec<Entry>, String> {
        valid_id(user_id, "user ID")?;
        let mut entries = Vec::new();
        let mut seen = HashMap::new();
        for (kind, api_type) in [(MediaKind::Anime, "ANIME"), (MediaKind::Manga, "MANGA")] {
            let mut chunk = 1;
            let mut received = 0;
            loop {
                let data = query(
                    &self.client,
                    LIST_QUERY,
                    json!({"userId": user_id, "chunk": chunk, "type": api_type}),
                )
                .await?;
                let collection: RemoteCollection =
                    decode(&data["MediaListCollection"], "list collection")?;
                let previous_len = seen.len();
                for remote in collection
                    .lists
                    .into_iter()
                    .flatten()
                    .flat_map(|list| list.entries)
                    .flatten()
                {
                    received += 1;
                    budget.check_entries(received)?;
                    let entry = remote.into_entry(kind)?;
                    match seen.insert(entry.media_id, kind) {
                        None => entries.push(entry),
                        Some(previous_kind) if previous_kind != kind => {
                            return Err(
                                "AniList returned the same media ID in anime and manga lists"
                                    .into(),
                            );
                        }
                        Some(_) => {}
                    }
                }
                budget.check_page(
                    chunk,
                    received,
                    seen.len() - previous_len,
                    collection.has_next_chunk,
                )?;
                if !collection.has_next_chunk {
                    break;
                }
                chunk = next_page(chunk)?;
            }
        }
        Ok(entries)
    }

    /// Saves list fields only; `favorite` is a separate AniList media preference.
    pub async fn save_entry(&self, entry: &Entry) -> Result<(), String> {
        super::timing::measure(async {
            if entry.sync_disabled {
                return Err("This entry is excluded from sync".into());
            }
            valid_id(entry.media_id, "media ID")?;
            if entry.progress > i32::MAX as u32
                || (entry.is_manga() && entry.volume_progress > i32::MAX as u32)
            {
                return Err("Progress exceeds the GraphQL Int range".into());
            }
            if !entry.score.is_finite() || !(0.0..=10.0).contains(&entry.score) {
                return Err("Score must be a finite number between 0 and 10".into());
            }
            let mut variables = json!({
                "mediaId": entry.media_id,
                "status": entry.status.api_value(),
                "progress": entry.progress,
                "scoreRaw": (entry.score * 10.0).round() as u32,
                "notes": entry.notes,
            });
            // An absent nullable variable omits this argument for anime instead of
            // overwriting a field the anime editor does not represent.
            if entry.is_manga() {
                variables["progressVolumes"] = json!(entry.volume_progress);
            }
            let data = query(&self.client, SAVE_QUERY, variables).await?;
            let saved = &data["SaveMediaListEntry"];
            if saved["id"].as_u64().filter(|id| *id > 0).is_none()
                || saved["mediaId"].as_u64() != Some(u64::from(entry.media_id))
            {
                return Err("AniList did not confirm the saved list entry".into());
            }
            Ok(())
        })
        .await
    }
}

fn normalize_token(token: &str) -> Result<&str, String> {
    let token = token.trim();
    let token = match token.split_once(char::is_whitespace) {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("Bearer") => rest.trim(),
        _ => token,
    };
    // RFC 6750 b64token: printable token characters followed only by optional '='.
    let body = token.trim_end_matches('=');
    if body.is_empty()
        || token.eq_ignore_ascii_case("Bearer")
        || !body
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._~+/".contains(&byte))
    {
        return Err("Enter a valid AniList access token (optionally prefixed with Bearer)".into());
    }
    Ok(token)
}

fn valid_id(id: u32, label: &str) -> Result<(), String> {
    if id == 0 || id > i32::MAX as u32 {
        return Err(format!("{label} must be a positive GraphQL Int"));
    }
    Ok(())
}

fn next_page(page: u32) -> Result<u32, String> {
    page.checked_add(1)
        .filter(|page| *page <= i32::MAX as u32)
        .ok_or_else(|| "AniList pagination exceeds the GraphQL Int range".into())
}

fn decode<T: DeserializeOwned>(value: &Value, label: &str) -> Result<T, String> {
    serde_json::from_value(value.clone())
        .map_err(|error| format!("Invalid AniList {label}: {error}"))
}

async fn query(
    client: &AniListClient,
    document: &'static str,
    variables: Value,
) -> Result<Value, String> {
    let response = client
        .query(document, Some(&variables))
        .await
        .map_err(|error| format!("AniList request failed: {error}"))?;
    graphql_data(response)
}

fn graphql_data(mut response: Value) -> Result<Value, String> {
    // Never treat a partial GraphQL result as success, even with HTTP 200.
    if let Some(errors) = response.get("errors").filter(|errors| !errors.is_null())
        && errors.as_array().is_none_or(|errors| !errors.is_empty())
    {
        let message = match errors.as_array() {
            Some(errors) => errors
                .iter()
                .map(|error| error["message"].as_str().unwrap_or("Unknown GraphQL error"))
                .collect::<Vec<_>>()
                .join("; "),
            None => errors.to_string(),
        };
        return Err(format!("AniList GraphQL error: {message}"));
    }
    if !response["data"].is_object() {
        return Err("AniList returned no GraphQL data".into());
    }
    Ok(response["data"].take())
}

/// Browse favourites or search by name. Media associations are loaded by `character`.
pub async fn characters(search: &str, page: u32) -> Result<CharacterPage, String> {
    super::timing::measure(async {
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
    let _activity = crate::backend::timing::span(crate::backend::timing::Category::Api);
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
pub async fn character(id: u32) -> Result<Character, String> {
    super::timing::measure(async {
        let client = rate_limit::client();
        character_with(&client, public_storage().await, id).await
    })
    .await
}

async fn character_with(
    client: &AniListClient,
    storage: Option<Arc<Storage>>,
    id: u32,
) -> Result<Character, String> {
    character_with_budget(client, storage, id, CHARACTER_BUDGET).await
}

async fn character_with_budget(
    client: &AniListClient,
    storage: Option<Arc<Storage>>,
    id: u32,
    budget: PaginationBudget,
) -> Result<Character, String> {
    character_with_mode(client, storage, id, budget, false).await
}

pub async fn refresh_character(id: u32) -> Result<Character, String> {
    let _activity = crate::backend::timing::span(crate::backend::timing::Category::Api);
    character_with_mode(
        &rate_limit::client(),
        public_storage().await,
        id,
        CHARACTER_BUDGET,
        true,
    )
    .await
}

async fn character_with_mode(
    client: &AniListClient,
    storage: Option<Arc<Storage>>,
    id: u32,
    budget: PaginationBudget,
    force: bool,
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
            "character-media:v2",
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
        page = next_page(page)?;
    }
    result.ok_or_else(|| "AniList returned no character".into())
}

/// Returns one cast page; callers can continue while `has_next_page` is true.
pub async fn media_characters(media_id: u32, page: u32) -> Result<CharacterPage, String> {
    super::timing::measure(async {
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
    let _activity = crate::backend::timing::span(crate::backend::timing::Category::Api);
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
    super::timing::measure(async {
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
    let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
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
    let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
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
    let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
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
    let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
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
            "character-media:v2",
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

async fn cached_public_query<T: CachePayload + Send + 'static>(
    storage: Option<Arc<Storage>>,
    namespace: &str,
    variables: Value,
) -> Option<T> {
    let service = CacheService::new(storage?);
    let key = format!("community:v1:{namespace}:{variables}");
    service
        .cached_archived(key, CACHE_TTL)
        .await
        .map(|(value, _)| value)
}

async fn public_storage() -> Option<Arc<Storage>> {
    CacheService::shared()
        .await
        .ok()
        .map(|service| Arc::clone(service.storage()))
}

async fn public_query_mode<T: CachePayload + Clone + Send + 'static>(
    client: &AniListClient,
    storage: Option<Arc<Storage>>,
    namespace: &str,
    document: &'static str,
    variables: Value,
    parse: impl FnOnce(&Value) -> Result<T, String>,
    force: bool,
) -> Result<T, String> {
    if let Some(storage) = storage {
        let key = format!("community:v1:{namespace}:{variables}");
        return CacheService::new(storage)
            .load_graphql(
                client,
                key,
                document,
                variables,
                move |data, _| parse(data),
                RequestPolicy {
                    force,
                    ..Default::default()
                },
            )
            .await
            .map(|(value, _)| value);
    }
    parse(&query(client, document, variables).await?)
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
    for node in media.nodes.into_iter().flatten() {
        valid_id(node.id, "media ID")?;
        let title = node.title.unwrap_or_default();
        character.media.push(CharacterMedia {
            id: node.id,
            media_type: node.media_type.and_then(|kind| match kind {
                anilist_moe::enums::media::MediaType::Anime => Some(MediaKind::Anime),
                anilist_moe::enums::media::MediaType::Manga => Some(MediaKind::Manga),
                _ => None,
            }),
            episodes: node.episodes.filter(|total| *total > 0),
            chapters: node.chapters.filter(|total| *total > 0),
            volumes: node.volumes.filter(|total| *total > 0),
            title: title.text(),
            title_english: title.english,
            title_romaji: title.romaji,
            title_native: title.native,
            image: node.cover_image.unwrap_or_default().url(),
        });
    }
    Ok((character, media.page_info.has_next_page))
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Image {
    extra_large: Option<String>,
    large: Option<String>,
    medium: Option<String>,
}

impl Image {
    fn url(self) -> String {
        [self.extra_large, self.large, self.medium]
            .into_iter()
            .flatten()
            .find(|url| !url.is_empty())
            .unwrap_or_default()
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Title {
    user_preferred: Option<String>,
    romaji: Option<String>,
    english: Option<String>,
    native: Option<String>,
}

impl Title {
    fn text(&self) -> String {
        [
            &self.user_preferred,
            &self.romaji,
            &self.english,
            &self.native,
        ]
        .into_iter()
        .flatten()
        .find(|title| !title.is_empty())
        .cloned()
        .unwrap_or_default()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteViewer {
    id: u32,
    name: String,
    avatar: Option<Image>,
    banner_image: Option<String>,
    site_url: Option<String>,
    statistics: Option<Statistics>,
}

#[derive(Deserialize)]
struct Statistics {
    anime: Option<AnimeStatistics>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AnimeStatistics {
    count: Option<u32>,
    episodes_watched: Option<u32>,
    minutes_watched: Option<u64>,
    mean_score: Option<f32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteCollection {
    has_next_chunk: bool,
    lists: Vec<Option<RemoteList>>,
}

#[derive(Deserialize)]
struct RemoteList {
    entries: Vec<Option<RemoteEntry>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteEntry {
    media_id: u32,
    status: String,
    score: Option<f32>,
    progress: Option<u32>,
    progress_volumes: Option<u32>,
    notes: Option<String>,
    updated_at: Option<u64>,
    media: Option<RemoteMedia>,
}

impl RemoteEntry {
    fn into_entry(self, kind: MediaKind) -> Result<Entry, String> {
        valid_id(self.media_id, "media ID")?;
        let media = self.media.unwrap_or_default();
        if media.id != 0 && media.id != self.media_id {
            return Err("AniList returned mismatched list media IDs".into());
        }
        if let Some(remote_kind) = media.media_type {
            let expected = match kind {
                MediaKind::Anime => anilist_moe::enums::media::MediaType::Anime,
                MediaKind::Manga => anilist_moe::enums::media::MediaType::Manga,
            };
            if remote_kind != expected {
                return Err("AniList returned a mismatched list media type".into());
            }
        }
        if self
            .progress
            .is_some_and(|progress| progress > i32::MAX as u32)
            || (kind == MediaKind::Manga
                && self
                    .progress_volumes
                    .is_some_and(|progress| progress > i32::MAX as u32))
        {
            return Err("AniList returned progress outside the GraphQL Int range".into());
        }
        let score = self.score.unwrap_or_default();
        if !(0.0..=10.0).contains(&score) {
            return Err("AniList returned a score outside the 0..10 range".into());
        }
        let title = media.title.unwrap_or_default();
        let mut entry = Entry {
            media_id: self.media_id,
            media_kind: kind,
            title: title.text(),
            title_english: title.english,
            title_romaji: title.romaji,
            title_native: title.native,
            image: media.cover_image.unwrap_or_default().url(),
            episodes: media.episodes,
            chapters: media.chapters,
            volumes: media.volumes,
            volume_progress: self.progress_volumes.unwrap_or_default(),
            next_airing: None,
            duration_minutes: media.duration.unwrap_or_default(),
            genres: media.genres.unwrap_or_default(),
            status: ListStatus::from_api(&self.status),
            progress: self.progress.unwrap_or_default(),
            score,
            notes: self.notes.unwrap_or_default(),
            favorite: media.is_favourite.unwrap_or_default(),
            sync_disabled: false,
            updated_at: self.updated_at.unwrap_or_default(),
            last_watched_at: None,
            revision: 0,
            dirty: false,
        };
        entry.normalize();
        Ok(entry)
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteMedia {
    #[serde(default)]
    id: u32,
    #[serde(rename = "type")]
    media_type: Option<anilist_moe::enums::media::MediaType>,
    title: Option<Title>,
    cover_image: Option<Image>,
    episodes: Option<u32>,
    chapters: Option<u32>,
    volumes: Option<u32>,
    duration: Option<u32>,
    genres: Option<Vec<String>>,
    is_favourite: Option<bool>,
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
    media: Option<Connection<RemoteMedia>>,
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
