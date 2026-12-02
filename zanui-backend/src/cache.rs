use std::{
    borrow::Borrow,
    sync::{Arc, LazyLock},
    time::Duration,
};

use redb::TableDefinition;
use rkyv::util::AlignedVec;
use tokio::task::spawn_blocking;
use xxhash_rust::const_xxh64::xxh64;

use crate::{
    backend::cache::databse::{DBOperation, DatabaseCache},
    errors::CacheError,
};

pub mod databse;
pub mod image;
pub mod memory;
mod recommendations;
pub mod requests;
pub mod service;
pub mod storage;
pub mod title_index;

use memory::{MemoryCache, MemoryRecord, is_fresh_for};
pub use recommendations::recommendation_candidates;
use storage::{CACHE_TTL, Storage, now};

pub(super) const MEDIA_QUERY_PREFIX: &str = "query:v2:";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ID(u64);

impl ID {
    pub fn new(name: &str) -> Self {
        Self(xxh64(name.as_bytes(), 1024))
    }

    fn get(&self) -> u64 {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        self.0
    }
}

#[derive(Debug, Clone, Default, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub enum ImageType {
    #[default]
    Missing,
    CachedImage(String),
    ImageUrl(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub enum Status {
    Ended,
    Airing,
    Suspended,
    Upcoming,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub enum MediaKind {
    Anime,
    Manga,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub enum Format {
    Tv,
    TvShort,
    Movie,
    Special,
    Ova,
    Ona,
    Music,
    Manga,
    Novel,
    OneShot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub enum Season {
    Winter,
    Spring,
    Summer,
    Fall,
}

#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    rkyv::Archive,
    rkyv::Deserialize,
    rkyv::Serialize,
)]
pub struct NextAiring {
    pub episode: u32,
    pub airing_at: i64,
}

#[derive(Debug, Clone, Default, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct StudioLink {
    pub id: u32,
    pub name: String,
    pub is_animation_studio: bool,
}

#[derive(Debug, Clone, Default, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct AnimePage {
    pub title: String,
    pub id: usize,
    pub url: String,
    pub image: ImageType,
    pub description: String,
    pub genres: Vec<String>,
    pub title_romaji: Option<String>,
    pub title_english: Option<String>,
    pub title_native: Option<String>,
    pub synonyms: Vec<String>,
    pub id_mal: Option<u32>,
    pub media_type: Option<MediaKind>,
    pub format: Option<Format>,
    pub status: Option<Status>,
    pub banner: Option<ImageType>,
    pub season: Option<Season>,
    pub season_year: Option<i32>,
    pub episodes: Option<i32>,
    pub duration_minutes: Option<i32>,
    pub chapters: Option<i32>,
    pub volumes: Option<i32>,
    pub average_score: Option<i32>,
    pub mean_score: Option<i32>,
    pub popularity: Option<i32>,
    pub favourites: Option<i32>,
    pub is_adult: Option<bool>,
    pub updated_at: Option<i32>,
    pub next_airing: Option<NextAiring>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub source: Option<String>,
    pub studios: Vec<String>,
    pub studio_links: Vec<StudioLink>,
    /// Local Unix timestamp; distinct from AniList's updated_at.
    pub fetched_at: u64,
}

#[derive(Debug, Clone, Default, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct SearchPage {
    pub items: Vec<AnimePage>,
    pub has_next_page: bool,
    pub fetched_at: u64,
}

/// Cache categories available for manual clearing. Library data is not included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClearScope {
    Metadata,
    Images,
    All,
}

pub struct Cache<'a> {
    fast_cache: MemoryCache<u64, AnimePage>,
    queries: MemoryCache<String, SearchPage>,
    database: DatabaseCache<'a>,
}

impl<'a> Cache<'a> {
    pub fn new(
        fast_cache_capacity: usize,
        disk_cache: TableDefinition<'a, u64, DBOperation>,
    ) -> Self {
        Self::with_database(fast_cache_capacity, DatabaseCache::new(disk_cache))
    }

    pub fn with_database(fast_cache_capacity: usize, database: DatabaseCache<'a>) -> Self {
        Self {
            fast_cache: MemoryCache::new(fast_cache_capacity),
            queries: MemoryCache::new(64),
            database,
        }
    }

    pub fn storage(&self) -> Arc<Storage> {
        Arc::clone(&self.database.storage)
    }

    /// Returns whether disk storage admitted the record; rejected records can
    /// still be served from the bounded memory tier.
    pub fn insert(&self, key: ID, mut value: AnimePage) -> databse::CacheResult<bool> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        let fetched_at = if value.fetched_at == 0 {
            now()
        } else {
            value.fetched_at
        };

        value.fetched_at = fetched_at;
        let metadata_generation = self.database.storage.metadata_generation();
        let admitted = self
            .database
            .write_at(key.get(), value.clone(), fetched_at)?;
        self.insert_fast(key.get(), value, fetched_at, metadata_generation);
        Ok(admitted)
    }

    fn insert_fast(&self, key: u64, value: AnimePage, fetched_at: u64, metadata_generation: u64) {
        self.fast_cache.insert(
            key,
            MemoryRecord {
                value,
                fetched_at,
                metadata_generation,
            },
        );
    }

    pub fn clear(&self) -> databse::CacheResult<()> {
        self.clear_scope(ClearScope::All)
    }

    pub fn clear_scope(&self, scope: ClearScope) -> databse::CacheResult<()> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        let result = self.database.storage.clear_scope(scope);
        if scope != ClearScope::Images {
            self.fast_cache.clear();
            self.queries.clear();
        }
        result?;
        Ok(())
    }

    pub async fn get(&self, key: ID) -> Result<AnimePage, CacheError> {
        self.read_detail(key, false)
            .await
            .ok_or(CacheError::DoesNotExist)
    }

    /// Reads validated metadata regardless of age, without refreshing its timestamp.
    /// Only fresh entries count toward cache-hit timing metrics.
    pub async fn get_cached(&self, key: ID) -> Option<AnimePage> {
        self.read_detail(key, true).await
    }

    async fn read_detail(&self, key: ID, allow_stale: bool) -> Option<AnimePage> {
        let key = key.get();
        self.read_metadata(&self.fast_cache, &key, CACHE_TTL, allow_stale, async {
            let (db_out, fetched_at) = self.database.read_entry_async(key).await?;
            Some((db_out.page, fetched_at))
        })
        .await
    }

    pub async fn get_search(&self, key: &str) -> Option<SearchPage> {
        self.get_search_with_ttl(key, CACHE_TTL).await
    }

    pub async fn get_search_with_ttl(&self, key: &str, ttl: Duration) -> Option<SearchPage> {
        self.read_search(key, ttl, false).await
    }

    /// Reads fresh or stale validated results. The TTL only controls fresh-hit metrics.
    pub async fn get_search_cached_with_ttl(&self, key: &str, ttl: Duration) -> Option<SearchPage> {
        self.read_search(key, ttl, true).await
    }

    async fn read_search(&self, key: &str, ttl: Duration, allow_stale: bool) -> Option<SearchPage> {
        self.read_metadata(&self.queries, key, ttl, allow_stale, async {
            let storage = self.storage();
            let key = key.to_owned();
            spawn_blocking(move || {
                let entry = storage.get(&key).ok()??;
                Some((decode_search(&entry.bytes)?, entry.fetched_at))
            })
            .await
            .ok()?
        })
        .await
    }

    pub fn read_fast(&self, key: ID) -> Option<AnimePage> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        let timing = super::timing::cache_lookup();
        let storage = &self.database.storage;
        let record =
            self.fast_cache
                .get(&key.get(), storage.metadata_generation(), CACHE_TTL, true)?;
        if !record.is_current(storage.metadata_generation()) {
            return None;
        }
        if is_fresh_for(record.fetched_at, CACHE_TTL) {
            timing.hit();
        }
        Some(record.value)
    }

    async fn read_metadata<K, Q, V>(
        &self,
        memory: &MemoryCache<K, V>,
        key: &Q,
        ttl: Duration,
        allow_stale: bool,
        read_disk: impl Future<Output = Option<(V, u64)>>,
    ) -> Option<V>
    where
        K: Borrow<Q> + Ord + Send + 'static,
        Q: Ord + ToOwned<Owned = K> + ?Sized,
        V: Clone + Send + 'static,
    {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        let timing = super::timing::cache_lookup();
        // Retain the pre-read tag across disk I/O and promotion. A reset must
        // never make an earlier result appear to belong to the new generation.
        let metadata_generation = self.database.storage.metadata_generation();
        if metadata_generation & 1 != 0 {
            return None;
        }
        // A blocking read may outlive its request lease. Do not promote over
        // any admission or clear since lookup began, even in the same generation.
        let revision = memory.revision();

        let record = match memory.get(key, metadata_generation, ttl, allow_stale) {
            Some(record) => record,
            None => {
                let (value, fetched_at) = read_disk.await?;
                let record = MemoryRecord {
                    value,
                    fetched_at,
                    metadata_generation,
                };
                if !record.is_current(self.database.storage.metadata_generation())
                    || (!allow_stale && !is_fresh_for(fetched_at, ttl))
                {
                    return None;
                }
                memory.insert_if_revision(key.to_owned(), record.clone(), revision);
                record
            }
        };

        if !record.is_current(self.database.storage.metadata_generation()) {
            return None;
        }
        let fresh = is_fresh_for(record.fetched_at, ttl);
        if !fresh && !allow_stale {
            return None;
        }
        if fresh {
            timing.hit();
        }
        Some(record.value)
    }

    /// The returned boolean reports persistent admission, as with insert().
    pub fn insert_search(&self, key: &str, mut value: SearchPage) -> databse::CacheResult<bool> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        let fetched_at = if value.fetched_at == 0 {
            now()
        } else {
            value.fetched_at
        };
        value.fetched_at = fetched_at;
        let bytes = rkyv::to_bytes::<rkyv::rancor::Error>(&value)?;
        let metadata_generation = self.database.storage.metadata_generation();
        let admitted = self.database.storage.put_media(
            key,
            &databse::versioned_payload(&bytes),
            fetched_at,
            &value.items,
        )?;
        self.insert_query_fast(key, value, fetched_at, metadata_generation);
        Ok(admitted)
    }

    fn insert_query_fast(
        &self,
        key: &str,
        value: SearchPage,
        fetched_at: u64,
        metadata_generation: u64,
    ) {
        self.queries.insert(
            key.to_owned(),
            MemoryRecord {
                value,
                fetched_at,
                metadata_generation,
            },
        );
    }
}

fn decode_search(bytes: &[u8]) -> Option<SearchPage> {
    let payload = bytes.strip_prefix(databse::METADATA_HEADER)?;
    if payload.as_ptr().addr().is_multiple_of(16) {
        return rkyv::from_bytes::<SearchPage, rkyv::rancor::Error>(payload).ok();
    }
    let mut aligned = AlignedVec::<16>::with_capacity(payload.len());
    aligned.extend_from_slice(payload);
    rkyv::from_bytes::<SearchPage, rkyv::rancor::Error>(&aligned).ok()
}

const ANIME_PAGE_TABLE: TableDefinition<'static, u64, DBOperation> =
    TableDefinition::new("anime_v3");

pub static ANIME_PAGE_CACHE: LazyLock<Arc<Cache<'static>>> =
    LazyLock::new(|| Arc::new(Cache::new(256, ANIME_PAGE_TABLE)));
