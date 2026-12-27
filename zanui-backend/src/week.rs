//! Public airing schedules. Library data never leaves the device.

use std::{collections::HashSet, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{
    cache::{
        AnimePage, ImageType, MediaKind,
        service::{CacheService, graphql_data},
        storage::now,
    },
    rate_limit,
};

pub const TTL: Duration = Duration::from_secs(86_400);
const MAX_PAGES: i32 = 48;
const QUERY: &str = r#"
query AiringMonth($page: Int!, $start: Int!, $end: Int!) {
    Page(page: $page, perPage: 50) {
        pageInfo { hasNextPage }
        airingSchedules(airingAt_greater: $start, airingAt_lesser: $end, sort: [TIME, ID]) {
            airingAt episode
            media { id type isAdult title { userPreferred english romaji native } bannerImage coverImage { large } }
        }
    }
}"#;

#[derive(
    Clone, Debug, Deserialize, Serialize, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize,
)]
#[serde(rename_all = "camelCase")]
pub struct Airing {
    pub airing_at: i64,
    pub episode: u32,
    media: Option<Media>,
}

#[derive(
    Clone, Debug, Deserialize, Serialize, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize,
)]
#[serde(rename_all = "camelCase")]
struct Media {
    id: usize,
    #[serde(rename = "type")]
    kind: Option<String>,
    is_adult: Option<bool>,
    title: Option<Title>,
    cover_image: Option<Cover>,
    banner_image: Option<String>,
}

#[derive(
    Clone, Debug, Deserialize, Serialize, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize,
)]
#[serde(rename_all = "camelCase")]
struct Title {
    user_preferred: Option<String>,
    english: Option<String>,
    romaji: Option<String>,
    native: Option<String>,
}

#[derive(
    Clone, Debug, Deserialize, Serialize, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize,
)]
struct Cover {
    large: Option<String>,
}

impl Airing {
    pub fn media_id(&self) -> Option<usize> {
        self.media.as_ref().map(|media| media.id)
    }

    pub fn page(&self) -> Option<AnimePage> {
        let media = self.media.as_ref()?;
        if media.id == 0 || media.is_adult != Some(false) || media.kind.as_deref() != Some("ANIME")
        {
            return None;
        }
        let title = media.title.as_ref()?;
        let name = [
            &title.user_preferred,
            &title.english,
            &title.romaji,
            &title.native,
        ]
        .into_iter()
        .flatten()
        .find(|name| !name.trim().is_empty())?;
        Some(AnimePage {
            id: media.id,
            title: name.clone(),
            title_english: title.english.clone(),
            title_romaji: title.romaji.clone(),
            title_native: title.native.clone(),
            image: media
                .cover_image
                .as_ref()
                .and_then(|cover| cover.large.clone())
                .map_or(ImageType::Missing, ImageType::ImageUrl),
            banner: media
                .banner_image
                .as_ref()
                .filter(|url| !url.is_empty())
                .map(|url| ImageType::ImageUrl(url.clone())),
            url: format!("https://anilist.co/anime/{}", media.id),
            media_type: Some(MediaKind::Anime),
            is_adult: Some(false),
            ..Default::default()
        })
    }
}

#[derive(Clone)]
pub struct Schedule {
    pub fetched_at: u64,
    pub airings: Vec<Airing>,
}

fn cache_key(start: i64, end: i64) -> String {
    format!("airing-calendar:v1:{start}:{end}")
}

pub async fn cached(start: i64, end: i64) -> Option<Schedule> {
    CacheService::shared()
        .await
        .ok()?
        .cached_archived(cache_key(start, end), TTL)
        .await
        .map(|(airings, fetched_at)| Schedule {
            fetched_at,
            airings,
        })
}

/// `on_part` gets the airings so far after each page but the last.
pub async fn load(
    start: i64,
    end: i64,
    force: bool,
    on_part: impl Fn(&Schedule) + Send + Sync,
) -> Result<Schedule, String> {
    let _activity = super::timing::span(super::timing::Category::Api);
    let service = CacheService::shared()
        .await
        .map_err(|err| err.to_string())?;
    let storage = Arc::clone(service.storage());
    let target = Arc::clone(&storage);
    let key = cache_key(start, end);
    let read_key = key.clone();
    let write_key = key.clone();
    service
        .load(
            &key,
            force,
            async move {
                tokio::task::spawn_blocking(move || {
                    CacheService::read_archived(&storage, &read_key, TTL, false).map(
                        |(airings, fetched_at)| Schedule {
                            fetched_at,
                            airings,
                        },
                    )
                })
                .await
                .ok()?
            },
            fetch(start, end, on_part),
            move |value| {
                // Store only a complete snapshot, never a partial set of pages.
                CacheService::put_archived(&target, &write_key, &value.airings, value.fetched_at)
            },
        )
        .await
}

async fn fetch(
    start: i64,
    end: i64,
    on_part: impl Fn(&Schedule) + Send + Sync,
) -> Result<Schedule, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Page {
        page_info: PageInfo,
        airing_schedules: Vec<Option<Airing>>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct PageInfo {
        has_next_page: bool,
    }

    let client = rate_limit::client();
    let mut schedule = Schedule {
        fetched_at: now(),
        airings: Vec::new(),
    };
    let mut seen = HashSet::new();
    for page in 1..=MAX_PAGES {
        let response = client
            .query(
                QUERY,
                Some(&json!({"page": page, "start": start - 1, "end": end})),
            )
            .await
            .map_err(|err| err.to_string())?;
        let data = graphql_data(response)?;
        let page: Page =
            serde_json::from_value(data["Page"].clone()).map_err(|err| err.to_string())?;
        schedule.airings.extend(
            page.airing_schedules
                .into_iter()
                .flatten()
                .filter(|airing| {
                    let Some(media) = airing.media.as_ref() else {
                        return false;
                    };
                    media.is_adult == Some(false)
                        && media.kind.as_deref() == Some("ANIME")
                        && airing.episode > 0
                        && (start..end).contains(&airing.airing_at)
                        && seen.insert((media.id, airing.episode, airing.airing_at))
                }),
        );
        if !page.page_info.has_next_page {
            return Ok(schedule);
        }
        on_part(&schedule);
    }
    Err("AniList airing schedule exceeded the pagination limit".into())
}
