use std::{
    collections::HashSet,
    sync::{Arc, LazyLock},
    time::Duration,
};

use anilist_moe::{
    AniListClient, AniListError,
    endpoints::media::{FetchMediaOneOptions, FetchMediaOptions},
    enums::media::{MediaFormat, MediaSeason, MediaSort, MediaSource, MediaStatus, MediaType},
    objects::{
        media::{Media, MediaTitle},
        responses::Page,
    },
};

use serde::Deserialize;
use serde_json::json;

use crate::backend::cache::{
    ANIME_PAGE_CACHE, AnimePage, Cache, Format, ID, ImageType, MediaKind, NextAiring, SearchPage,
    Season, Status, StudioLink,
    image::{IMAGE_CACHE, ImageCache},
    service::CacheService,
    storage::{CACHE_TTL, CacheEpoch, SEARCH_CACHE_TTL},
    title_index::CachedTitle,
};

const TITLE_SUGGESTIONS_TIMEOUT: Duration = Duration::from_secs(4);
const TITLE_SUGGESTIONS_QUERY: &str = r#"
query TitleSuggestions($search: String!, $type: MediaType!) {
    Page(page: 1, perPage: 5) {
        media(search: $search, type: $type, isAdult: false, sort: SEARCH_MATCH) {
            id type isAdult title { userPreferred english romaji native }
        }
    }
}"#;

#[derive(Deserialize)]
struct TitleSuggestionsPage {
    media: Vec<Option<TitleSuggestion>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TitleSuggestion {
    id: Option<i32>,
    #[serde(rename = "type")]
    media_type: Option<String>,
    is_adult: Option<bool>,
    title: Option<MediaTitle>,
}

impl TitleSuggestion {
    fn into_cached_title(self, kind: MediaKind, expected_type: &str) -> Option<CachedTitle> {
        if self.media_type.as_deref() != Some(expected_type) || self.is_adult != Some(false) {
            return None;
        }
        let id = self.id.filter(|&id| id > 0)? as usize;
        let title = self.title?;
        let title_english = nonempty(title.english);
        let title_romaji = nonempty(title.romaji);
        let title_native = nonempty(title.native);
        let title = nonempty(title.user_preferred).or_else(|| {
            title_english
                .as_ref()
                .or(title_romaji.as_ref())
                .or(title_native.as_ref())
                .cloned()
        })?;
        Some(CachedTitle {
            id,
            title,
            title_english,
            title_romaji,
            title_native,
            synonyms: Vec::new(),
            media_type: kind,
            is_adult: false,
        })
    }
}

const RECOMMENDATIONS_QUERY: &str = r#"
query MediaRecommendations($id: Int!, $page: Int!) {
    Media(id: $id) {
        recommendations(page: $page, perPage: 12, sort: [RATING_DESC, ID]) {
            pageInfo { hasNextPage }
            nodes {
                mediaRecommendation {
                    id type title { userPreferred romaji english native }
                    coverImage { large } format seasonYear averageScore isAdult chapters volumes
                }
            }
        }
    }
}"#;

#[derive(Deserialize)]
struct RecommendationsResponse {
    data: RecommendationsData,
}

#[derive(Deserialize)]
struct RecommendationsData {
    #[serde(rename = "Media")]
    media: Option<RecommendationSource>,
}

#[derive(Deserialize)]
struct RecommendationSource {
    recommendations: Option<RecommendationConnection>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecommendationConnection {
    page_info: Option<anilist_moe::objects::common::PageInfo>,
    nodes: Option<Vec<Option<RecommendationNode>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecommendationNode {
    media_recommendation: Option<Media>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelationKind {
    Prequel,
    Sequel,
}

const RELATED_ANIME_QUERY: &str = r#"
query RelatedMedia($id: Int!) {
    Media(id: $id) {
        relations {
            edges {
                relationType
                node {
                    id type title { userPreferred romaji english native }
                    coverImage { large } format seasonYear averageScore isAdult chapters volumes episodes status
                }
            }
        }
    }
}"#;

#[derive(Deserialize)]
struct RelatedAnimeResponse {
    data: RelatedAnimeData,
}

#[derive(Deserialize)]
struct RelatedAnimeData {
    #[serde(rename = "Media")]
    media: Option<RelatedAnimeSource>,
}

#[derive(Deserialize)]
struct RelatedAnimeSource {
    relations: Option<RelatedAnimeConnection>,
}

#[derive(Deserialize)]
struct RelatedAnimeConnection {
    edges: Option<Vec<Option<RelatedAnimeEdge>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelatedAnimeEdge {
    relation_type: Option<String>,
    // Decode nodes separately so invalid or missing IDs do not discard valid siblings.
    node: Option<serde_json::Value>,
}

pub struct Client {
    pub client: AniListClient,
    cache: Option<Arc<Cache<'static>>>,
    images: Option<Arc<ImageCache>>,
}

impl Client {
    pub fn new() -> Self {
        Client {
            client: crate::backend::rate_limit::client(),
            cache: None,
            images: None,
        }
    }

    pub fn with_cache(client: AniListClient, cache: Arc<Cache<'static>>) -> Self {
        Self {
            client: client,
            images: Some(Arc::new(ImageCache::new(cache.storage()))),
            cache: Some(cache),
        }
    }

    fn cache(&self) -> Arc<Cache<'static>> {
        let cache = self.cache.clone();
        let _activity = super::timing::span(super::timing::Category::Cache);
        cache.unwrap_or_else(|| Arc::clone(&ANIME_PAGE_CACHE))
    }

    pub async fn search(
        &self,
        query: &str,
        media_type: MediaType,
        page: i32,
        per_page: i32,
    ) -> Result<SearchPage, AniListError> {
        let options = FetchMediaOptions {
            search: Some(query.into()),
            media_type: Some(media_type),
            sort: Some((&[MediaSort::SearchMatch][..]).into()),
            page: Some(page),
            per_page: Some(per_page),
            ..Default::default()
        };
        self.fetch_media(&options).await
    }

    /// Reads a cached preview without network access or a singleflight lock.
    pub async fn cached_media(&self, options: &FetchMediaOptions<'_>) -> Option<SearchPage> {
        super::timing::measure_cache(async {
            let key = format!(
                "{}{}",
                super::cache::MEDIA_QUERY_PREFIX,
                serde_json::to_string(options).ok()?
            );
            let ttl = if options.search.is_some() {
                SEARCH_CACHE_TTL
            } else {
                CACHE_TTL
            };
            self.cached_search(key, ttl).await
        })
        .await
    }

    pub async fn cached_recommendations(
        &self,
        id: u32,
        page: i32,
        include_adult: bool,
    ) -> Option<SearchPage> {
        super::timing::measure_cache(async {
            if id == 0 || page <= 0 {
                return None;
            }
            self.cached_search(
                format!("recommendations:v2:{id}:{page}:{include_adult}"),
                CACHE_TTL,
            )
            .await
        })
        .await
    }

    pub async fn cached_related_anime(
        &self,
        id: u32,
        kind: RelationKind,
        include_adult: bool,
    ) -> Option<SearchPage> {
        super::timing::measure_cache(async {
            if id == 0 {
                return None;
            }
            let kind = match kind {
                RelationKind::Prequel => "prequel",
                RelationKind::Sequel => "sequel",
            };
            self.cached_search(
                format!("related_anime:v2:{id}:{include_adult}:{kind}"),
                CACHE_TTL,
            )
            .await
        })
        .await
    }

    /// Reads cached detail for either anime or manga.
    pub async fn cached_media_by_id(&self, id: u32) -> Option<AnimePage> {
        super::timing::measure_cache(async {
            if id == 0 || id > i32::MAX as u32 {
                return None;
            }
            let key = ID::new(&format!("anilist:anime:{id}"));
            self.cache().get_cached(key).await
        })
        .await
    }

    async fn cached_search(&self, key: String, ttl: std::time::Duration) -> Option<SearchPage> {
        self.cache().get_search_cached_with_ttl(&key, ttl).await
    }

    pub async fn fetch_media(
        &self,
        options: &FetchMediaOptions<'_>,
    ) -> Result<SearchPage, AniListError> {
        self.load_media(options, false).await
    }

    /// Revalidate only this query page, retaining its stored value on failure.
    pub async fn refresh_media(
        &self,
        options: &FetchMediaOptions<'_>,
    ) -> Result<SearchPage, AniListError> {
        self.load_media(options, true).await
    }

    async fn load_media(
        &self,
        options: &FetchMediaOptions<'_>,
        force: bool,
    ) -> Result<SearchPage, AniListError> {
        super::timing::measure(async {
            let key = format!(
                "{}{}",
                super::cache::MEDIA_QUERY_PREFIX,
                serde_json::to_string(options)?
            );
            let cache = self.cache();
            let service = CacheService::new(cache.storage());
            let reader = Arc::clone(&cache);
            let read_key = key.clone();
            let write_key = key.clone();
            let ttl = if options.search.is_some() {
                SEARCH_CACHE_TTL
            } else {
                CACHE_TTL
            };
            service
                .load(
                    &key,
                    force,
                    reader.get_search_with_ttl(&read_key, ttl),
                    async {
                        // Visible artwork is loaded and persisted independently by the UI.
                        // A slow poster or unused banner must not hold up an entire result page.
                        // The dependency defaults includeVolumes to false, even for manga.
                        let mut variables = serde_json::to_value(options)?;
                        variables["includeVolumes"] = json!(true);
                        let page: Page<Vec<Media>> = self
                            .client
                            .fetch(anilist_moe::queries::media::FETCH, Some(&variables))
                            .await?;
                        Ok(SearchPage::from(page))
                    },
                    move |page| cache.insert_search(&write_key, page),
                )
                .await
        })
        .await
    }

    pub async fn recommendations(
        &self,
        id: u32,
        page: i32,
        include_adult: bool,
    ) -> Result<SearchPage, AniListError> {
        super::timing::measure(async {
            if id == 0 || page <= 0 {
                return Err(AniListError::BadRequest {
                    message: "Recommendations require id > 0 and page > 0".into(),
                });
            }
            let key = format!("recommendations:v2:{id}:{page}:{include_adult}");
            let cache = self.cache();
            let service = CacheService::new(cache.storage());
            let reader = Arc::clone(&cache);
            let read_key = key.clone();
            let write_key = key.clone();
            service
                .load(
                    &key,
                    false,
                    reader.get_search(&read_key),
                    async {
                        let client = &self.client;
                        // query preserves the envelope and rejects GraphQL errors, including partial data.
                        let response = client
                            .query(
                                RECOMMENDATIONS_QUERY,
                                Some(&json!({"id": id, "page": page})),
                            )
                            .await?;

                        let response: RecommendationsResponse = serde_json::from_value(response)?;
                        let connection =
                            response.data.media.and_then(|media| media.recommendations);
                        let mut result = SearchPage {
                            fetched_at: crate::backend::cache::storage::now(),
                            ..Default::default()
                        };
                        if let Some(connection) = connection {
                            result.has_next_page = connection
                                .page_info
                                .and_then(|info| info.has_next_page)
                                .unwrap_or(false);
                            let mut seen = HashSet::new();
                            result.items = connection
                                .nodes
                                .into_iter()
                                .flatten()
                                .flatten()
                                .filter_map(|node| node.media_recommendation)
                                .filter(|media| {
                                    media.id > 0
                                        && media.id != id
                                        && matches!(
                                            media.media_type,
                                            Some(MediaType::Anime | MediaType::Manga)
                                        )
                                        && (include_adult || media.is_adult == Some(false))
                                        && seen.insert(media.id)
                                })
                                .map(AnimePage::from)
                                .collect();
                        }
                        Ok(result)
                    },
                    move |result| cache.insert_search(&write_key, result),
                )
                .await
        })
        .await
    }

    pub async fn related_anime(
        &self,
        id: u32,
        kind: RelationKind,
        include_adult: bool,
    ) -> Result<SearchPage, AniListError> {
        super::timing::measure(async {
            if id == 0 {
                return Err(AniListError::BadRequest {
                    message: "Related anime require id > 0".into(),
                });
            }
            let shared_key = format!("related_anime:v2:{id}:{include_adult}");
            let prequel_key = format!("{shared_key}:prequel");
            let sequel_key = format!("{shared_key}:sequel");
            let key = match kind {
                RelationKind::Prequel => prequel_key.clone(),
                RelationKind::Sequel => sequel_key.clone(),
            };
            let cache = self.cache();
            let service = CacheService::new(cache.storage());
            // Both kinds come from one response and share a lease through both writes.
            let lease = service.request(&shared_key).await;
            if let Some(page) = cache.get_search(&key).await {
                return Ok(page);
            }
            let client = &self.client;
            let response = client
                .query(RELATED_ANIME_QUERY, Some(&json!({"id": id})))
                .await?;
            let response: RelatedAnimeResponse = serde_json::from_value(response)?;
            let mut prequels = SearchPage {
                fetched_at: crate::backend::cache::storage::now(),
                ..Default::default()
            };
            let mut sequels = prequels.clone();
            let mut seen_prequels = HashSet::new();
            let mut seen_sequels = HashSet::new();
            if let Some(connection) = response.data.media.and_then(|media| media.relations) {
                for edge in connection.edges.into_iter().flatten().flatten() {
                    let (result, seen) = match edge.relation_type.as_deref() {
                        Some("PREQUEL") => (&mut prequels, &mut seen_prequels),
                        Some("SEQUEL") => (&mut sequels, &mut seen_sequels),
                        _ => continue,
                    };
                    let Some(media) = edge
                        .node
                        .and_then(|node| serde_json::from_value::<Media>(node).ok())
                    else {
                        continue;
                    };
                    if media.id > 0
                        && media.id != id
                        && matches!(media.media_type, Some(MediaType::Anime | MediaType::Manga))
                        && (include_adult || media.is_adult == Some(false))
                        && seen.insert(media.id)
                    {
                        result.items.push(AnimePage::from(media));
                    }
                }
            }
            let result = match kind {
                RelationKind::Prequel => prequels.clone(),
                RelationKind::Sequel => sequels.clone(),
            };
            match service
                .commit(lease, move |_| {
                    [
                        cache.insert_search(&prequel_key, prequels),
                        cache.insert_search(&sequel_key, sequels),
                    ]
                })
                .await
            {
                Ok(Some(results)) => {
                    for result in results {
                        match result {
                            Ok(true) => {}
                            Ok(false) => eprintln!("Related anime cache admission rejected"),
                            Err(error) => eprintln!("Could not cache related anime: {error}"),
                        }
                    }
                }
                Ok(None) => {}
                Err(error) => eprintln!("Could not finish caching related anime: {error}"),
            }
            Ok(result)
        })
        .await
    }

    /// Fetches full anime or manga detail.
    pub async fn get_media_by_id(&self, id: u32) -> Result<AnimePage, AniListError> {
        self.load_media_by_id(id, false).await
    }

    /// Forces detail and artwork revalidation without evicting data on failure.
    pub async fn refresh_media_by_id(&self, id: u32) -> Result<AnimePage, AniListError> {
        self.load_media_by_id(id, true).await
    }

    async fn load_media_by_id(&self, id: u32, force: bool) -> Result<AnimePage, AniListError> {
        super::timing::measure(async {
            if id == 0 || id > i32::MAX as u32 {
                return Err(AniListError::BadRequest {
                    message: "Media IDs must be positive GraphQL Ints".into(),
                });
            }
            // Keep the existing full-detail namespace: AniList IDs are globally unique.
            let name = format!("anilist:anime:{id}");
            let key = ID::new(&name);
            let cache = self.cache();
            let service = CacheService::new(cache.storage());
            // Capture before the detail lease can wait, so artwork started by this
            // request cannot outlive a clear that invalidates its parent.
            let artwork_epoch = service.storage().cache_epoch();
            let reader = Arc::clone(&cache);
            service
                .load(
                    &name,
                    force,
                    async { reader.get(key).await.ok() },
                    async {
                        // Only full detail responses are admitted to this namespace.
                        let media = self
                            .client
                            .media()
                            .fetch_one(&FetchMediaOneOptions {
                                id: Some(id),
                                ..Default::default()
                            })
                            .await?;
                        if media.id != id {
                            return Err(AniListError::BadRequest {
                                message: "AniList returned a mismatched media ID".into(),
                            });
                        }
                        let mut page = AnimePage::from(media);
                        cache_page_images(&mut page, self.images.as_deref(), force, artwork_epoch)
                            .await;
                        Ok(page)
                    },
                    move |page| cache.insert(key, page),
                )
                .await
        })
        .await
    }
}

async fn cache_page_images(
    page: &mut AnimePage,
    images: Option<&ImageCache>,
    force: bool,
    epoch: CacheEpoch,
) {
    let images = images.unwrap_or_else(|| &IMAGE_CACHE);
    for image in std::iter::once(&mut page.image).chain(page.banner.iter_mut()) {
        if !matches!(image, ImageType::ImageUrl(_)) {
            continue;
        }
        let ImageType::ImageUrl(url) = image else {
            unreachable!();
        };
        let url = url.clone();
        let result = images
            .load_for_parent(&url, force, epoch)
            .await
            .map(|(_, _, admitted)| {
                if admitted {
                    *image = ImageType::CachedImage(url);
                }
            });
        if let Err(error) = result {
            eprintln!("Could not cache image for media {}: {error}", page.id);
        }
    }
}

pub static ANILIST_CLIENT: LazyLock<Client> = LazyLock::new(Client::new);

pub async fn recommendations(
    id: u32,
    page: i32,
    include_adult: bool,
) -> Result<SearchPage, AniListError> {
    ANILIST_CLIENT
        .recommendations(id, page, include_adult)
        .await
}

pub async fn related_anime(
    id: u32,
    kind: RelationKind,
    include_adult: bool,
) -> Result<SearchPage, AniListError> {
    ANILIST_CLIENT.related_anime(id, kind, include_adult).await
}

pub async fn search(
    query: &str,
    media_type: MediaType,
    page: i32,
    per_page: i32,
) -> Result<SearchPage, AniListError> {
    ANILIST_CLIENT
        .search(query, media_type, page, per_page)
        .await
}

/// Fetches up to five non-adult anime or manga titles without reading or writing the cache.
/// Inputs outside 3–80 characters after trimming return an empty list without a request.
pub async fn title_suggestions(
    query: &str,
    kind: MediaKind,
) -> Result<Vec<CachedTitle>, AniListError> {
    let query = query.trim();
    if !(3..=80).contains(&query.chars().take(81).count()) {
        return Ok(Vec::new());
    }

    let media_type = match kind {
        MediaKind::Anime => "ANIME",
        MediaKind::Manga => "MANGA",
    };
    let variables = json!({ "search": query, "type": media_type });
    // AniListClient::fetch unwraps both `data` and its single `Page` field.
    let response: TitleSuggestionsPage = tokio::time::timeout(
        TITLE_SUGGESTIONS_TIMEOUT,
        ANILIST_CLIENT
            .client
            .fetch(TITLE_SUGGESTIONS_QUERY, Some(&variables)),
    )
    .await
    .map_err(|_| AniListError::Transport {
        message: "AniList title suggestions timed out".into(),
    })??;

    let mut seen = HashSet::new();
    Ok(response
        .media
        .into_iter()
        .flatten()
        .filter_map(|row| row.into_cached_title(kind, media_type))
        .filter(|title| seen.insert(title.id))
        .take(5)
        .collect())
}

pub async fn fetch_or_search(
    season: Option<MediaSeason>,
    year: Option<i32>,
    media_type: MediaType,
    sort_type: &[MediaSort],
    page: i32,
    per_page: i32,
) -> Result<SearchPage, AniListError> {
    let options = FetchMediaOptions {
        media_type: Some(media_type),
        season,
        season_year: year,
        sort: Some(sort_type.into()),
        page: Some(page),
        per_page: Some(per_page),
        ..Default::default()
    };
    ANILIST_CLIENT.fetch_media(&options).await
}

fn fuzzy_date(date: Option<anilist_moe::objects::common::FuzzyDate>) -> Option<String> {
    let date = date?;
    let year = i32::try_from(date.year?).ok().filter(|year| *year > 0)?;
    let Some(month) = date.month else {
        return Some(year.to_string());
    };
    let day = date.day.unwrap_or(1);
    let value = chrono::NaiveDate::from_ymd_opt(year, month, day)?;
    Some(
        value
            .format(if date.day.is_some() {
                "%b %-d, %Y"
            } else {
                "%b %Y"
            })
            .to_string(),
    )
}

fn source_label(source: MediaSource) -> Option<String> {
    Some(
        match source {
            MediaSource::Original => "Original",
            MediaSource::Manga => "Manga",
            MediaSource::LightNovel => "Light novel",
            MediaSource::VisualNovel => "Visual novel",
            MediaSource::VideoGame => "Video game",
            MediaSource::Other => "Other",
            MediaSource::Novel => "Novel",
            MediaSource::Doujinshi => "Doujinshi",
            MediaSource::Anime => "Anime",
            MediaSource::WebNovel => "Web novel",
            MediaSource::LiveAction => "Live action",
            MediaSource::Game => "Game",
            MediaSource::Comic => "Comic",
            MediaSource::MultimediaProject => "Multimedia project",
            MediaSource::PictureBook => "Picture book",
            _ => return None,
        }
        .to_owned(),
    )
}

fn nonempty(value: Option<String>) -> Option<String> {
    value.filter(|text| !text.trim().is_empty())
}

impl From<Media> for AnimePage {
    fn from(media: Media) -> Self {
        let (preferred, title_romaji, title_english, title_native) = match media.title {
            Some(title) => (
                nonempty(title.user_preferred),
                nonempty(title.romaji),
                nonempty(title.english),
                nonempty(title.native),
            ),
            None => (None, None, None, None),
        };
        let title = preferred
            .or_else(|| title_english.clone())
            .or_else(|| title_romaji.clone())
            .or_else(|| title_native.clone())
            .unwrap_or_else(|| format!("Media {}", media.id));
        let image = media
            .cover_image
            .and_then(|image| {
                nonempty(image.extra_large)
                    .or_else(|| nonempty(image.large))
                    .or_else(|| nonempty(image.medium))
            })
            .map(ImageType::ImageUrl)
            .unwrap_or(ImageType::Missing);
        let media_type = match media.media_type {
            Some(MediaType::Anime) => Some(MediaKind::Anime),
            Some(MediaType::Manga) => Some(MediaKind::Manga),
            _ => None,
        };
        let url = nonempty(media.site_url).unwrap_or_else(|| match media_type {
            Some(MediaKind::Anime) => format!("https://anilist.co/anime/{}", media.id),
            Some(MediaKind::Manga) => format!("https://anilist.co/manga/{}", media.id),
            None => String::new(),
        });

        let mut studios = Vec::new();
        let mut studio_links = Vec::<StudioLink>::new();
        if let Some(connection) = media.studios {
            let candidates = connection
                .edges
                .unwrap_or_default()
                .into_iter()
                .filter(|edge| edge.is_main == Some(true))
                .filter_map(|edge| edge.node)
                .chain(
                    connection
                        .nodes
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|studio| studio.is_animation_studio == Some(true)),
                );
            for studio in candidates {
                let Some(name) = nonempty(studio.name) else {
                    continue;
                };
                if !studios.contains(&name) {
                    studios.push(name.clone());
                }
                if let Some(id) = studio.id.filter(|id| *id > 0 && *id <= i32::MAX as u32)
                    && !studio_links.iter().any(|link| link.name == name)
                {
                    studio_links.push(StudioLink {
                        id,
                        name,
                        is_animation_studio: studio.is_animation_studio.unwrap_or(false),
                    });
                }
            }
        }

        Self {
            title,
            id: media.id as usize,
            url,
            image,
            // AniList descriptions may contain HTML; keep it for the presentation layer.
            description: media.description.unwrap_or_default(),
            genres: media.genres.unwrap_or_default(),
            title_romaji,
            title_english,
            title_native,
            synonyms: media.synonyms.unwrap_or_default(),
            id_mal: media.id_mal,
            media_type,
            format: match media.format {
                Some(MediaFormat::Tv) => Some(Format::Tv),
                Some(MediaFormat::TvShort) => Some(Format::TvShort),
                Some(MediaFormat::Movie) => Some(Format::Movie),
                Some(MediaFormat::Special) => Some(Format::Special),
                Some(MediaFormat::Ova) => Some(Format::Ova),
                Some(MediaFormat::Ona) => Some(Format::Ona),
                Some(MediaFormat::Music) => Some(Format::Music),
                Some(MediaFormat::Manga) => Some(Format::Manga),
                Some(MediaFormat::Novel) => Some(Format::Novel),
                Some(MediaFormat::OneShot) => Some(Format::OneShot),
                _ => None,
            },
            status: match media.status {
                Some(MediaStatus::Finished) => Some(Status::Ended),
                Some(MediaStatus::Releasing) => Some(Status::Airing),
                Some(MediaStatus::Hiatus) => Some(Status::Suspended),
                Some(MediaStatus::NotYetReleased) => Some(Status::Upcoming),
                Some(MediaStatus::Cancelled) => Some(Status::Cancelled),
                _ => None,
            },
            banner: nonempty(media.banner_image).map(ImageType::ImageUrl),
            season: match media.season {
                Some(MediaSeason::Winter) => Some(Season::Winter),
                Some(MediaSeason::Spring) => Some(Season::Spring),
                Some(MediaSeason::Summer) => Some(Season::Summer),
                Some(MediaSeason::Fall) => Some(Season::Fall),
                _ => None,
            },
            season_year: media.season_year,
            episodes: media.episodes,
            duration_minutes: media.duration,
            chapters: media.chapters,
            volumes: media.volumes,
            average_score: media.average_score,
            mean_score: media.mean_score,
            popularity: media.popularity,
            favourites: media.favourites,
            is_adult: media.is_adult,
            updated_at: media.updated_at,
            next_airing: media.next_airing_episode.and_then(|next| {
                Some(NextAiring {
                    episode: u32::try_from(next.episode?)
                        .ok()
                        .filter(|episode| *episode > 0)?,
                    airing_at: i64::from(next.airing_at.filter(|time| *time > 0)?),
                })
            }),
            start_date: fuzzy_date(media.start_date),
            end_date: fuzzy_date(media.end_date),
            source: media.source.and_then(source_label),
            studios,
            studio_links,
            fetched_at: crate::backend::cache::storage::now(),
        }
    }
}

impl From<Page<Vec<Media>>> for SearchPage {
    fn from(page: Page<Vec<Media>>) -> Self {
        Self {
            fetched_at: crate::backend::cache::storage::now(),
            items: page.data.into_iter().map(AnimePage::from).collect(),
            has_next_page: page
                .page_info
                .and_then(|info| info.has_next_page)
                .unwrap_or(false),
        }
    }
}
