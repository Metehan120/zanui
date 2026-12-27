//! Public AniList metadata for Continue Watching sorts; never stores library/user data.
//!
//! Callers should wrap the complete operation in the frontend `request_timeout::run`,
//! just like studios/community requests. Cancellation drops network/limiter waits.

use std::{collections::HashSet, future::Future, sync::Arc};

use anilist_moe::AniListClient;
use futures_util::{StreamExt, stream};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::task::spawn_blocking;

use super::{
    cache::{
        service::{CacheService, RequestPolicy, graphql_data},
        storage::{CACHE_TTL, Storage, now},
    },
    library::Entry,
    rate_limit,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WatchingMetadata {
    pub media_id: u32,
    pub trending: u32,
    /// Unix seconds of the latest confirmed airing among the returned schedule nodes.
    pub latest_episode_at: Option<u64>,
    /// Number from the same airing as `latest_episode_at`, if provided.
    pub latest_episode: Option<u32>,
}

const BATCH_SIZE: usize = 50;
const CONCURRENT_BATCHES: usize = 3;
const QUERY: &str = r#"
query WatchingMetadata($ids: [Int!]!) {
    Page(page: 1, perPage: 50) {
        media(id_in: $ids, type: ANIME, sort: ID) {
            id trending
            airingSchedule(notYetAired: false, perPage: 25) {
                nodes { airingAt episode }
            }
        }
    }
}"#;

fn normalize(ids: &[u32]) -> Result<Vec<u32>, String> {
    if ids.iter().any(|id| *id == 0 || *id > i32::MAX as u32) {
        return Err("Watching media IDs must be positive GraphQL Ints".into());
    }
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

fn cache_key(ids: &[u32]) -> String {
    format!("watching:v2:batch:{}", json!(ids))
}

fn anime_ids(entries: &[Entry]) -> Vec<u32> {
    entries
        .iter()
        .filter(|entry| !entry.is_manga())
        .map(|entry| entry.media_id)
        .collect()
}

/// Entry-aware variant: manga never reaches the airing metadata request/cache.
pub async fn watching_metadata_for_entries(
    entries: &[Entry],
) -> Result<Vec<WatchingMetadata>, String> {
    watching_metadata(&anime_ids(entries), |_| ()).await
}

/// Offline entry-aware preview, excluding manga just like the network variant.
pub async fn cached_watching_metadata_for_entries(
    entries: &[Entry],
) -> Option<Vec<WatchingMetadata>> {
    cached_watching_metadata(&anime_ids(entries)).await
}

/// Returns unique metadata ordered by media ID; missing/non-anime IDs are omitted.
/// Callers with entries should use `watching_metadata_for_entries` to skip manga.
/// Empty input does no I/O; invalid GraphQL IDs fail before any I/O.
/// Loads up to three chunks of <=50 normalized IDs concurrently. HTTP starts
/// still use the shared AniList limiter, and each chunk has an exact-key cache
/// using CACHE_TTL (450 seconds). Stale data is returned only
/// when that chunk's query/response validation fails, never renewed or rewritten.
/// If a failed chunk has no valid stale entry, returns Err rather than partial data.
/// The caller owns the overall request deadline (frontend `request_timeout::run`).
/// `on_part` gets the metadata so far after each chunk but the last.
pub async fn watching_metadata(
    ids: &[u32],
    on_part: impl Fn(&[WatchingMetadata]) + Send + Sync,
) -> Result<Vec<WatchingMetadata>, String> {
    let _activity = crate::backend::timing::span(crate::backend::timing::Category::Api);
    let ids = normalize(ids)?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let storage = CacheService::shared()
        .await
        .ok()
        .map(|service| Arc::clone(service.storage()));
    let client = rate_limit::client();
    load_batches(
        ids.len(),
        |start| {
            let end = (start + BATCH_SIZE).min(ids.len());
            load_batch(&client, storage.clone(), &ids[start..end])
        },
        on_part,
    )
    .await
}

async fn load_batches<F>(
    id_count: usize,
    load: impl FnMut(usize) -> F,
    on_part: impl Fn(&[WatchingMetadata]) + Send + Sync,
) -> Result<Vec<WatchingMetadata>, String>
where
    F: Future<Output = Result<Vec<WatchingMetadata>, String>>,
{
    let batches = stream::iter((0..id_count).step_by(BATCH_SIZE)).map(load);
    let completed = batches.buffered(CONCURRENT_BATCHES);
    futures_util::pin_mut!(completed);
    let mut items = Vec::new();
    let mut loaded = 0;
    while let Some(batch) = completed.next().await {
        items.extend(batch?);
        loaded += BATCH_SIZE;
        if loaded < id_count {
            on_part(&items);
        }
    }
    Ok(items)
}

/// Offline preview: fresh or stale exact-batch data, without network or writes.
/// Returns None for invalid input or if any batch is absent/malformed. An empty
/// list returns Some(empty). Disk work runs off the async executor; original
/// storage fetched_at timestamps are retained, including for stale entries.
pub async fn cached_watching_metadata(ids: &[u32]) -> Option<Vec<WatchingMetadata>> {
    let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
    let ids = normalize(ids).ok()?;
    if ids.is_empty() {
        return Some(Vec::new());
    }
    let service = CacheService::shared().await.ok()?;
    let storage = Arc::clone(service.storage());
    spawn_blocking(move || {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        let mut items = Vec::new();
        for batch in ids.chunks(BATCH_SIZE) {
            let (data, fetched_at) = CacheService::read_archived::<WatchingBatch>(
                &storage,
                &cache_key(batch),
                CACHE_TTL,
                true,
            )?;
            items.extend(data.into_metadata(fetched_at));
        }
        Some(items)
    })
    .await
    .ok()
    .flatten()
}

async fn load_batch(
    client: &AniListClient,
    storage: Option<Arc<Storage>>,
    ids: &[u32],
) -> Result<Vec<WatchingMetadata>, String> {
    let variables = json!({"ids": ids});
    if let Some(storage) = storage {
        let (batch, fetched_at) = CacheService::new(storage)
            .load_graphql(
                client,
                cache_key(ids),
                QUERY,
                variables,
                |data, _| WatchingBatch::parse(data, ids),
                RequestPolicy {
                    stale_on_error: true,
                    ..Default::default()
                },
            )
            .await?;
        return Ok(batch.into_metadata(fetched_at));
    }
    let response = client
        .query(QUERY, Some(&variables))
        .await
        .map_err(|error| format!("AniList request failed: {error}"))?;
    let data = graphql_data(response)?;
    let fetched_at = now();
    Ok(WatchingBatch::parse(&data, ids)?.into_metadata(fetched_at))
}

#[derive(Clone, Deserialize, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
struct WatchingBatch {
    media: Vec<RemoteMedia>,
}

#[derive(Clone, Deserialize, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
#[serde(rename_all = "camelCase")]
struct RemoteMedia {
    id: u32,
    trending: Option<u32>,
    airing_schedule: Option<Schedule>,
}

#[derive(Clone, Deserialize, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
struct Schedule {
    nodes: Vec<Episode>,
}

#[derive(Clone, Deserialize, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
#[serde(rename_all = "camelCase")]
struct Episode {
    airing_at: u64,
    episode: Option<u32>,
}

impl WatchingBatch {
    fn parse(data: &Value, ids: &[u32]) -> Result<Self, String> {
        let mut batch = Self::deserialize(&data["Page"])
            .map_err(|error| format!("Invalid AniList watching metadata: {error}"))?;
        let mut seen = HashSet::new();
        for media in &batch.media {
            if !ids.contains(&media.id) || !seen.insert(media.id) {
                return Err("AniList returned unexpected or duplicate watching media IDs".into());
            }
            for node in media
                .airing_schedule
                .iter()
                .flat_map(|schedule| &schedule.nodes)
            {
                if node
                    .episode
                    .is_some_and(|number| number == 0 || number > i32::MAX as u32)
                {
                    return Err("AniList episode numbers must be positive GraphQL Ints".into());
                }
            }
        }
        batch.media.sort_unstable_by_key(|media| media.id);
        Ok(batch)
    }

    fn into_metadata(self, fetched_at: u64) -> Vec<WatchingMetadata> {
        // Never reinterpret a future schedule in an old response as a confirmed airing.
        let aired_before = fetched_at.min(now());
        self.media
            .into_iter()
            .map(|media| {
                // Compare timestamps first; for simultaneous airings prefer the higher
                // known number. Never borrow a number from an earlier airing.
                let latest = media
                    .airing_schedule
                    .into_iter()
                    .flat_map(|schedule| schedule.nodes)
                    .filter(|node| node.airing_at > 0 && node.airing_at <= aired_before)
                    .map(|node| (node.airing_at, node.episode))
                    .max();
                WatchingMetadata {
                    media_id: media.id,
                    trending: media.trending.unwrap_or_default(),
                    latest_episode_at: latest.map(|(time, _)| time),
                    latest_episode: latest.and_then(|(_, number)| number),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::cache::service::CachePayload;

    #[tokio::test]
    async fn loads_a_bounded_window_and_preserves_batch_order() {
        use std::cell::{Cell, RefCell};
        use tokio::sync::oneshot;

        let ids: Vec<_> = (1..=BATCH_SIZE as u32 * (CONCURRENT_BATCHES as u32 + 1)).collect();
        let (signals, receivers): (Vec<_>, Vec<_>) = (0..=CONCURRENT_BATCHES)
            .map(|_| oneshot::channel::<()>())
            .unzip();
        let receivers = RefCell::new(receivers.into_iter().map(Some).collect::<Vec<_>>());
        let started = Cell::new(0);
        let parts = std::sync::Mutex::new(Vec::new());
        let task = load_batches(
            ids.len(),
            |start| {
                let media_id = ids[start];
                let index = started.get();
                started.set(index + 1);
                let ready = receivers.borrow_mut()[index].take().unwrap();
                async move {
                    ready.await.unwrap();
                    Ok(vec![WatchingMetadata {
                        media_id,
                        ..Default::default()
                    }])
                }
            },
            |items| parts.lock().unwrap().push(items.len()),
        );
        futures_util::pin_mut!(task);
        assert!(futures_util::poll!(&mut task).is_pending());
        assert_eq!(started.get(), CONCURRENT_BATCHES);

        let mut signals = signals.into_iter();
        let first = signals.next().unwrap();
        for signal in signals.rev() {
            signal.send(()).unwrap();
        }
        assert!(futures_util::poll!(&mut task).is_pending());
        assert_eq!(started.get(), CONCURRENT_BATCHES);
        first.send(()).unwrap();

        let items = task.await.unwrap();
        assert_eq!(started.get(), CONCURRENT_BATCHES + 1);
        // Every batch but the last is reported, with those before it.
        assert!(
            parts
                .lock()
                .unwrap()
                .iter()
                .copied()
                .eq(1..=CONCURRENT_BATCHES)
        );
        assert!(
            items
                .iter()
                .map(|item| item.media_id)
                .eq(ids.iter().step_by(BATCH_SIZE).copied())
        );
    }

    #[tokio::test]
    async fn a_failed_batch_does_not_return_partial_results() {
        let ids: Vec<_> = (1..=BATCH_SIZE as u32 + 1).collect();
        let result = load_batches(
            ids.len(),
            |start| async move {
                if start == 0 {
                    Ok(vec![WatchingMetadata {
                        media_id: 1,
                        ..Default::default()
                    }])
                } else {
                    Err("batch failed".to_owned())
                }
            },
            |_| (),
        )
        .await;
        assert_eq!(result.unwrap_err(), "batch failed");
    }

    #[test]
    fn archived_batch_never_confirms_episodes_after_fetch() {
        let data = json!({"Page": {"media": [{"id": 1, "airingSchedule": {"nodes": [
            {"airingAt": 100, "episode": 1},
            {"airingAt": 200, "episode": 2}
        ]}}]}});
        assert!(WatchingBatch::parse(&data, &[2]).is_err());
        let bytes = WatchingBatch::parse(&data, &[1]).unwrap().encode().unwrap();
        let items = WatchingBatch::decode(&bytes).unwrap().into_metadata(150);
        assert_eq!(items[0].latest_episode_at, Some(100));
        assert_eq!(items[0].latest_episode, Some(1));
    }
}
