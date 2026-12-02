use std::collections::BTreeMap;

use redb::TableHandle;

use super::{
    ANIME_PAGE_TABLE, AnimePage, MEDIA_QUERY_PREFIX, MediaKind,
    databse::{self},
    decode_search,
    storage::{APP_STORAGE, Storage, StorageError},
};

const MAX_DETAIL_RECORDS: usize = 512;
const MAX_QUERY_RECORDS: usize = 128;
const MAX_PAYLOAD_BYTES: u64 = 512 * 1024;
const BYTES_PER_PREFIX: u64 = 8 * 1024 * 1024;
const MAX_CANDIDATES: usize = 2048;

/// Collects unique, explicitly non-adult anime from a bounded sample of the
/// persistent browse/search and detail cache, including stale entries. This
/// never queries AniList or reads memory-only records. Results are not ranked.
/// An empty cache, in-memory storage fallback, or invalidated snapshot yields
/// an empty vector. Storage read failures are returned as errors.
pub async fn recommendation_candidates() -> Result<Vec<AnimePage>, String> {
    let (storage, snapshot) = tokio::task::spawn_blocking(|| {
        let storage = APP_STORAGE.as_ref();
        collect(storage).map(|snapshot| (storage, snapshot))
    })
    .await
    .map_err(|error| format!("cache recommendation task: {error}"))?
    .map_err(|error| format!("read cached recommendation candidates: {error}"))?;
    Ok(snapshot.into_current(storage))
}

struct Snapshot {
    generation: u64,
    pages: Vec<AnimePage>,
}

impl Snapshot {
    fn into_current(self, storage: &Storage) -> Vec<AnimePage> {
        if self.generation == storage.metadata_generation() {
            self.pages
        } else {
            Vec::new()
        }
    }
}

fn collect(storage: &Storage) -> Result<Snapshot, StorageError> {
    let generation = storage.metadata_generation();
    let mut snapshot = Snapshot {
        generation,
        pages: Vec::new(),
    };
    if generation & 1 != 0 {
        return Ok(snapshot);
    }

    let detail_prefix = format!("page:{}:", ANIME_PAGE_TABLE.name());
    let mut candidates = BTreeMap::new();
    storage.scan_disk_prefixes(
        &[
            (&detail_prefix, MAX_DETAIL_RECORDS),
            (MEDIA_QUERY_PREFIX, MAX_QUERY_RECORDS),
        ],
        MAX_PAYLOAD_BYTES,
        BYTES_PER_PREFIX,
        |key, fetched_at, bytes| {
            if let Some(suffix) = key.strip_prefix(&detail_prefix) {
                if let Ok(db_out) = databse::decode(bytes)
                    && suffix.parse::<u64>() == Ok(db_out.id)
                {
                    consider(&mut candidates, fetched_at, db_out.page);
                }
            } else if let Some(query) = decode_search(bytes) {
                for page in query.items {
                    consider(&mut candidates, fetched_at, page);
                }
            }
        },
    )?;
    // This is a size cap, not recommendation ranking. Prefer more recently
    // fetched cache entries, with media ID as a deterministic tie-breaker.
    let mut pages: Vec<_> = candidates.into_values().flatten().collect();
    pages.sort_unstable_by_key(|(time, page)| (std::cmp::Reverse(*time), page.id));
    snapshot.pages = pages
        .into_iter()
        .take(MAX_CANDIDATES)
        .map(|(_, page)| page)
        .collect();
    Ok(snapshot)
}

fn consider(
    candidates: &mut BTreeMap<usize, Option<(u64, AnimePage)>>,
    fetched_at: u64,
    page: AnimePage,
) {
    if page.id == 0 {
        return;
    }
    // AniList IDs are globally unique. A conflicting adult or manga record
    // vetoes this ID among the scanned entries, regardless of encounter order.
    if page.is_adult == Some(true) || page.media_type == Some(MediaKind::Manga) {
        candidates.insert(page.id, None);
        return;
    }
    if page.media_type != Some(MediaKind::Anime) || page.is_adult != Some(false) {
        return;
    }
    match candidates.entry(page.id) {
        std::collections::btree_map::Entry::Vacant(entry) => {
            entry.insert(Some((fetched_at, page)));
        }
        std::collections::btree_map::Entry::Occupied(mut entry) => {
            // Detail records are scanned first and win equal-time ties.
            if entry
                .get()
                .as_ref()
                .is_some_and(|(time, _)| fetched_at > *time)
            {
                entry.insert(Some((fetched_at, page)));
            }
        }
    }
}
