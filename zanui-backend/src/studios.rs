//! Public studio discovery and main-studio anime pages backed by shared disk storage.

use std::{collections::HashSet, sync::LazyLock};

use anilist_moe::{enums::media::MediaType, objects::media::Media};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    cache::{
        AnimePage, SearchPage,
        service::{CachePayload, CacheService, RequestPolicy, graphql_data},
        storage::{APP_STORAGE, CACHE_TTL, now},
    },
    rate_limit,
};

#[derive(Clone, Debug, Default, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct Studio {
    pub id: u32,
    pub name: String,
    pub is_animation_studio: bool,
    pub site_url: String,
    pub favourites: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StudioAnimeSort {
    #[default]
    Popular,
    Trending,
    TopRated,
    Newest,
    Oldest,
    Favourites,
}

impl StudioAnimeSort {
    pub const ALL: [Self; 6] = [
        Self::Popular,
        Self::Trending,
        Self::TopRated,
        Self::Newest,
        Self::Oldest,
        Self::Favourites,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Popular => "Popular",
            Self::Trending => "Trending",
            Self::TopRated => "Top rated",
            Self::Newest => "Newest",
            Self::Oldest => "Oldest",
            Self::Favourites => "Most favourited",
        }
    }

    pub fn graphql(self) -> &'static str {
        match self {
            Self::Popular => "POPULARITY_DESC",
            Self::Trending => "TRENDING_DESC",
            Self::TopRated => "SCORE_DESC",
            Self::Newest => "START_DATE_DESC",
            Self::Oldest => "START_DATE",
            Self::Favourites => "FAVOURITES_DESC",
        }
    }
}

#[derive(Clone, Debug, Default, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct StudioCatalog {
    pub studio: Studio,
    pub page: SearchPage,
}

#[derive(Clone, Debug, Default, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct StudioPage {
    pub items: Vec<Studio>,
    pub has_next_page: bool,
    pub fetched_at: u64,
}

const STUDIOS_QUERY: &str = r#"
query Studios($search: String, $page: Int!, $sort: [StudioSort]) {
    Page(page: $page, perPage: 24) {
        pageInfo { hasNextPage }
        studios(search: $search, sort: $sort) {
            id name isAnimationStudio siteUrl favourites
        }
    }
}"#;

// Studio.media does not offer the same filters as Page.media. Filter its nodes
// locally without changing the connection's pagination information.
const STUDIO_ANIME_QUERY: &str = r#"
query StudioAnime($id: Int!, $page: Int!, $sort: [MediaSort]) {
    Studio(id: $id) {
        id name isAnimationStudio siteUrl favourites
        media(sort: $sort, page: $page, perPage: 24, isMain: true) {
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

fn valid_int(value: u32, label: &str) -> Result<(), String> {
    if value == 0 || value > i32::MAX as u32 {
        return Err(format!("{label} must be a positive GraphQL Int"));
    }
    Ok(())
}

fn search_variables(search: &str, page: u32) -> Result<Value, String> {
    valid_int(page, "Studio page")?;
    let search = search.trim();
    Ok(json!({
        "search": if search.is_empty() { None } else { Some(search) },
        "page": page,
        "sort": if search.is_empty() {
            vec!["FAVOURITES_DESC", "ID"]
        } else {
            vec!["SEARCH_MATCH", "ID"]
        },
    }))
}

fn anime_variables(id: u32, page: i32, sort: StudioAnimeSort) -> Result<Value, String> {
    valid_int(id, "Studio ID")?;
    if page <= 0 {
        return Err("Studio anime page must be a positive GraphQL Int".into());
    }
    Ok(json!({"id": id, "page": page, "sort": [sort.graphql(), "ID"]}))
}

/// Browse popular studios for blank input, or search by a trimmed name.
/// Invalid pages and AniList/GraphQL/response errors are returned as strings.
pub async fn search_studios(search: &str, page: u32) -> Result<StudioPage, String> {
    let _activity = crate::backend::timing::span(crate::backend::timing::Category::Api);
    let variables = search_variables(search, page)?;
    let key = format!("studio:v1:search:{variables}");
    load(key, STUDIOS_QUERY, variables, parse_studios).await
}

/// Force only the requested studio search page, retaining cached data on error.
pub async fn refresh_studios(search: &str, page: u32) -> Result<StudioPage, String> {
    let _activity = crate::backend::timing::span(crate::backend::timing::Category::Api);
    let variables = search_variables(search, page)?;
    let key = format!("studio:v1:search:{variables}");
    load_mode(key, STUDIOS_QUERY, variables, parse_studios, true)
        .await
        .map(|(page, _)| page)
}

/// Reads fresh or stale disk data without network access, writes, or a request lock.
/// This synchronous lookup can perform filesystem I/O; timestamps are not renewed.
pub fn cached_studios(search: &str, page: u32) -> Option<StudioPage> {
    let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
    let variables = search_variables(search, page).ok()?;
    let key = format!("studio:v1:search:{variables}");
    CacheService::read_archived(&APP_STORAGE, &key, CACHE_TTL, true).map(|(page, _)| page)
}

const FAVORITES_PAGE_SIZE: usize = 24;

// The client accepts only static documents. Own the bounded set of batch shapes
// for the process lifetime; IDs remain variables and no strings are leaked.
static FAVORITE_QUERIES: LazyLock<Vec<String>> = LazyLock::new(|| {
    (1..=FAVORITES_PAGE_SIZE)
        .map(|size| {
            let declarations = (0..size)
                .map(|index| format!("$id{index}: Int!"))
                .collect::<Vec<_>>();
            let fields = (0..size)
                .map(|index| format!("s{index}: Studio(id: $id{index}) {{ id name isAnimationStudio siteUrl favourites }}"))
                .collect::<Vec<_>>();
            format!("query FavoriteStudios({}) {{ {} }}", declarations.join(", "), fields.join(" "))
        })
        .collect()
});

// Deterministic ID pages work independently of popular/search result pages. IDs
// are variables, not interpolated GraphQL; only bounded alias names are generated.
fn favorite_request(
    ids: &[u32],
    page: u32,
) -> Result<(&'static str, Value, [u32; 24], bool), String> {
    valid_int(page, "Studio page")?;
    let ids: std::collections::BTreeSet<_> = ids.iter().copied().collect();
    let start = (page as usize - 1).saturating_mul(FAVORITES_PAGE_SIZE);
    let has_next = ids.len().saturating_sub(start) > FAVORITES_PAGE_SIZE;
    let mut expected = [0; FAVORITES_PAGE_SIZE];
    let mut variables = json!({});
    for (index, id) in ids
        .into_iter()
        .skip(start)
        .take(FAVORITES_PAGE_SIZE)
        .enumerate()
    {
        valid_int(id, "Studio ID")?;
        expected[index] = id;

        variables[format!("id{index}")] = json!(id);
    }
    let count = variables
        .as_object()
        .expect("variables are an object")
        .len();
    // Empty pages short-circuit before submitting a query.
    let document = if count == 0 {
        ""
    } else {
        FAVORITE_QUERIES[count - 1].as_str()
    };
    Ok((document, variables, expected, has_next))
}

fn parse_favorites(data: &Value, expected: [u32; 24]) -> Result<Vec<Studio>, String> {
    let mut items = Vec::new();
    for (index, id) in expected.into_iter().take_while(|id| *id != 0).enumerate() {
        let value = data
            .get(format!("s{index}"))
            .ok_or("AniList omitted a studio alias")?;
        // Deleted studios may legitimately resolve to null.
        if value.is_null() {
            continue;
        }
        let studio: RemoteStudio = decode(value, "favorite studio")?;
        if studio.id != id {
            return Err("AniList returned a different studio ID".into());
        }
        items.push(studio.into());
    }
    Ok(items)
}

/// Fetch at most 24 saved IDs using the shared rate limiter, disk cache and
/// singleflight. Empty/out-of-range pages never perform I/O.
pub async fn favorite_studios(ids: &[u32], page: u32, force: bool) -> Result<StudioPage, String> {
    let _activity = crate::backend::timing::span(crate::backend::timing::Category::Api);
    let (document, variables, expected, has_next) = favorite_request(ids, page)?;
    if expected[0] == 0 {
        return Ok(StudioPage {
            fetched_at: now(),
            ..Default::default()
        });
    }
    let key = format!("studio:v1:ids:{variables}");
    let (items, fetched_at) = load_mode(
        key,
        document,
        variables,
        move |data, _| parse_favorites(data, expected),
        force,
    )
    .await?;
    Ok(StudioPage {
        items,
        has_next_page: has_next,
        fetched_at,
    })
}

pub fn cached_favorite_studios(ids: &[u32], page: u32) -> Option<StudioPage> {
    let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
    let (_, variables, expected, has_next) = favorite_request(ids, page).ok()?;
    if expected[0] == 0 {
        return Some(StudioPage::default());
    }
    let key = format!("studio:v1:ids:{variables}");
    let (items, fetched_at) = CacheService::read_archived(&APP_STORAGE, &key, CACHE_TTL, true)?;
    Some(StudioPage {
        items,
        has_next_page: has_next,
        fetched_at,
    })
}

/// Returns one main-studio connection page, retaining its real pagination flag.
/// Only anime is included; adult or unknown adult status requires opting in.
pub async fn studio_anime(id: u32, page: i32, include_adult: bool) -> Result<SearchPage, String> {
    Ok(
        studio_catalog(id, page, include_adult, StudioAnimeSort::default())
            .await?
            .page,
    )
}

/// Returns the actual studio header and one filtered main-studio anime page.
pub async fn studio_catalog(
    id: u32,
    page: i32,
    include_adult: bool,
    sort: StudioAnimeSort,
) -> Result<StudioCatalog, String> {
    let _activity = crate::backend::timing::span(crate::backend::timing::Category::Api);
    let variables = anime_variables(id, page, sort)?;
    let key = format!(
        "studio:v3:anime:{id}:{page}:{include_adult}:{}",
        sort.graphql()
    );
    load(
        key,
        STUDIO_ANIME_QUERY,
        variables,
        move |data, fetched_at| parse_catalog(data, fetched_at, id, include_adult),
    )
    .await
}

/// Force only this studio catalog page, sort, and adult policy.
pub async fn refresh_studio_catalog(
    id: u32,
    page: i32,
    include_adult: bool,
    sort: StudioAnimeSort,
) -> Result<StudioCatalog, String> {
    let _activity = crate::backend::timing::span(crate::backend::timing::Category::Api);
    let variables = anime_variables(id, page, sort)?;
    let key = format!(
        "studio:v3:anime:{id}:{page}:{include_adult}:{}",
        sort.graphql()
    );
    load_mode(
        key,
        STUDIO_ANIME_QUERY,
        variables,
        move |data, fetched_at| parse_catalog(data, fetched_at, id, include_adult),
        true,
    )
    .await
    .map(|(catalog, _)| catalog)
}

/// Reads a fresh or stale page with the exact studio, page, and adult policy.
/// Like `cached_studios`, this performs synchronous disk I/O, never network I/O.
pub fn cached_studio_anime(id: u32, page: i32, include_adult: bool) -> Option<SearchPage> {
    Some(cached_studio_catalog(id, page, include_adult, StudioAnimeSort::default())?.page)
}

/// Reads a fresh or stale catalog without network I/O, writes, or a request lock.
/// Performs synchronous disk I/O and preserves the original page timestamp.
pub fn cached_studio_catalog(
    id: u32,
    page: i32,
    include_adult: bool,
    sort: StudioAnimeSort,
) -> Option<StudioCatalog> {
    let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
    anime_variables(id, page, sort).ok()?;
    let key = format!(
        "studio:v3:anime:{id}:{page}:{include_adult}:{}",
        sort.graphql()
    );
    CacheService::read_archived(&APP_STORAGE, &key, CACHE_TTL, true).map(|(catalog, _)| catalog)
}

async fn load<T, F>(
    key: String,
    document: &'static str,
    variables: Value,
    parse: F,
) -> Result<T, String>
where
    T: CachePayload + Clone + Send + 'static,
    F: FnOnce(&Value, u64) -> Result<T, String>,
{
    load_mode(key, document, variables, parse, false)
        .await
        .map(|(value, _)| value)
}

async fn load_mode<T, F>(
    key: String,
    document: &'static str,
    variables: Value,
    parse: F,
    force: bool,
) -> Result<(T, u64), String>
where
    T: CachePayload + Clone + Send + 'static,
    F: FnOnce(&Value, u64) -> Result<T, String>,
{
    let client = rate_limit::client();
    if let Ok(service) = CacheService::shared().await {
        return service
            .load_graphql(
                &client,
                key,
                document,
                variables,
                parse,
                RequestPolicy {
                    force,
                    ..Default::default()
                },
            )
            .await;
    }
    let response = client
        .query(document, Some(&variables))
        .await
        .map_err(|error| format!("AniList request failed: {error}"))?;
    let data = graphql_data(response)?;
    let fetched_at = now();
    Ok((parse(&data, fetched_at)?, fetched_at))
}

fn decode<T: serde::de::DeserializeOwned>(value: &Value, label: &str) -> Result<T, String> {
    serde_json::from_value(value.clone())
        .map_err(|error| format!("Invalid AniList {label}: {error}"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteStudio {
    id: u32,
    name: String,
    is_animation_studio: Option<bool>,
    site_url: Option<String>,
    favourites: Option<u32>,
}

impl From<RemoteStudio> for Studio {
    fn from(studio: RemoteStudio) -> Self {
        Self {
            id: studio.id,
            name: studio.name,
            is_animation_studio: studio.is_animation_studio.unwrap_or(false),
            site_url: studio.site_url.unwrap_or_default(),
            favourites: studio.favourites.unwrap_or_default(),
        }
    }
}

fn parse_studios(data: &Value, fetched_at: u64) -> Result<StudioPage, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Page {
        page_info: PageInfo,
        studios: Vec<Option<RemoteStudio>>,
    }
    let page: Page = decode(&data["Page"], "studio page")?;
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for studio in page.studios.into_iter().flatten() {
        valid_int(studio.id, "Studio ID")?;
        if seen.insert(studio.id) {
            items.push(Studio::from(studio));
        }
    }
    Ok(StudioPage {
        items,
        has_next_page: page.page_info.has_next_page,
        fetched_at,
    })
}

fn parse_catalog(
    data: &Value,
    fetched_at: u64,
    id: u32,
    include_adult: bool,
) -> Result<StudioCatalog, String> {
    #[derive(Deserialize)]
    struct Source {
        #[serde(flatten)]
        studio: RemoteStudio,
        media: Connection,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Connection {
        page_info: PageInfo,
        nodes: Vec<Option<Media>>,
    }
    if data["Studio"].is_null() {
        return Err("AniList studio not found".into());
    }
    let source: Source = decode(&data["Studio"], "studio anime page")?;
    valid_int(source.studio.id, "Studio ID")?;
    if source.studio.id != id {
        return Err("AniList returned a different studio ID".into());
    }
    let mut seen = HashSet::new();
    let items = source
        .media
        .nodes
        .into_iter()
        .flatten()
        .filter(|media| {
            media.id > 0
                && media.id <= i32::MAX as u32
                && matches!(media.media_type, Some(MediaType::Anime))
                && (include_adult || media.is_adult == Some(false))
                && seen.insert(media.id)
        })
        .map(|media| {
            let mut anime = AnimePage::from(media);
            anime.fetched_at = fetched_at;
            anime
        })
        .collect();
    Ok(StudioCatalog {
        studio: Studio::from(source.studio),
        page: SearchPage {
            items,
            has_next_page: source.media.page_info.has_next_page,
            fetched_at,
        },
    })
}
