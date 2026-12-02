//! Shared request policy and validated archives for disposable public data.
//! GraphQL JSON is parsed before admission and is not written to storage.

use std::{sync::Arc, time::Duration};

use anilist_moe::AniListClient;
use rkyv::{
    Archive, Deserialize, Serialize,
    api::high::{HighDeserializer, HighSerializer, HighValidator},
    bytecheck::CheckBytes,
    rancor::Error,
    ser::allocator::ArenaHandle,
    util::AlignedVec,
};
use serde_json::Value;
use tokio::{
    sync::OwnedMutexGuard,
    task::{JoinError, spawn_blocking},
};

use super::{
    databse::CacheResult,
    storage::{APP_STORAGE, CACHE_TTL, CacheEpoch, Storage, now},
};
use crate::backend::timing::{self, Category};

// Keep the archive aligned after the format marker. Incompatible payload layout
// changes must also bump the affected caller's key namespace.
const ARCHIVE_HEADER: &[u8; 16] = b"ZANUI-CACHE-RK01";

pub(crate) trait CachePayload: Sized {
    fn encode(&self) -> Result<AlignedVec, Error>;
    fn decode(bytes: &[u8]) -> Option<Self>;
}

impl<T> CachePayload for T
where
    T: Archive + for<'a> Serialize<HighSerializer<AlignedVec, ArenaHandle<'a>, Error>>,
    T::Archived:
        for<'a> CheckBytes<HighValidator<'a, Error>> + Deserialize<T, HighDeserializer<Error>>,
{
    fn encode(&self) -> Result<AlignedVec, Error> {
        let mut bytes = AlignedVec::new();
        bytes.extend_from_slice(ARCHIVE_HEADER);
        rkyv::api::high::to_bytes_in::<_, Error>(self, bytes)
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let bytes = bytes.strip_prefix(ARCHIVE_HEADER)?;
        if bytes.as_ptr().align_offset(16) == 0 {
            return rkyv::from_bytes::<T, Error>(bytes).ok();
        }
        let mut aligned = AlignedVec::<16>::with_capacity(bytes.len());
        aligned.extend_from_slice(bytes);
        rkyv::from_bytes::<T, Error>(&aligned).ok()
    }
}

#[derive(Clone)]
pub struct CacheService {
    storage: Arc<Storage>,
}

/// Owns the same-key exclusion until request completion, including a detached
/// blocking commit if the async caller is cancelled.
pub struct RequestLease {
    epoch: CacheEpoch,
    _request: OwnedMutexGuard<()>,
}

#[derive(Clone, Copy, Debug)]
pub struct RequestPolicy {
    pub ttl: Duration,
    pub force: bool,
    pub stale_on_error: bool,
}

impl Default for RequestPolicy {
    fn default() -> Self {
        Self {
            ttl: CACHE_TTL,
            force: false,
            stale_on_error: false,
        }
    }
}

impl CacheService {
    pub fn new(storage: Arc<Storage>) -> Self {
        Self { storage }
    }

    /// APP_STORAGE may open a database or load settings on first access.
    pub async fn shared() -> Result<Self, JoinError> {
        spawn_blocking(|| {
            let _activity = timing::span(Category::Cache);
            Self::new(Arc::clone(&APP_STORAGE))
        })
        .await
    }

    pub fn storage(&self) -> &Arc<Storage> {
        &self.storage
    }

    pub async fn request(&self, key: &str) -> RequestLease {
        // A waiter queued before clear must not later repopulate the cache.
        let epoch = self.storage.cache_epoch();
        self.request_with_epoch(key, epoch).await
    }

    /// Use an epoch captured from this same storage before a parent request began.
    pub(crate) async fn request_with_epoch(&self, key: &str, epoch: CacheEpoch) -> RequestLease {
        let request = self.storage.request_lock(key).await;
        RequestLease {
            epoch,
            _request: request,
        }
    }

    pub async fn commit<R: Send + 'static>(
        &self,
        lease: RequestLease,
        write: impl FnOnce(&Storage) -> R + Send + 'static,
    ) -> Result<Option<R>, JoinError> {
        let storage = Arc::clone(&self.storage);
        spawn_blocking(move || {
            let _activity = timing::span(Category::Cache);
            // Keep the entire lease in this worker, not the awaiting future.
            let lease = lease;
            let result = storage.with_cache_epoch(lease.epoch, || write(&storage));
            drop(lease);
            result
        })
        .await
    }

    /// Validates an archive without renewing its original fetch timestamp.
    /// Only a successfully decoded, fresh value contributes a cache-hit sample.
    pub(crate) fn read_archived<T: CachePayload>(
        storage: &Storage,
        key: &str,
        ttl: Duration,
        allow_stale: bool,
    ) -> Option<(T, u64)> {
        let _activity = timing::span(Category::Cache);
        let hit = timing::cache_lookup();
        let entry = match storage.get(key) {
            Ok(entry) => entry?,
            Err(error) => {
                eprintln!("Could not read archived cache: {error}");
                return None;
            }
        };
        let fresh = now()
            .checked_sub(entry.fetched_at)
            .is_some_and(|age| Duration::from_secs(age) < ttl);
        if !fresh && !allow_stale {
            return None;
        }
        let value = T::decode(&entry.bytes)?;
        if fresh {
            hit.hit();
        }
        Some((value, entry.fetched_at))
    }

    /// Cache-only preview: no request lock, no network, and stale data is allowed.
    pub(crate) async fn cached_archived<T: CachePayload + Send + 'static>(
        &self,
        key: String,
        ttl: Duration,
    ) -> Option<(T, u64)> {
        let storage = Arc::clone(&self.storage);
        spawn_blocking(move || Self::read_archived(&storage, &key, ttl, true))
            .await
            .ok()?
    }

    pub(crate) fn put_archived<T: CachePayload>(
        storage: &Storage,
        key: &str,
        value: &T,
        fetched_at: u64,
    ) -> CacheResult<bool> {
        let bytes = value.encode()?;
        Ok(storage.put(key, &bytes, fetched_at)?)
    }

    /// Typed-cache adapter: the read future offloads its own disk fallback;
    /// the fetch future holds only its exact-key lease, never a global gate.
    pub async fn load<T, E, R, F, W>(
        &self,
        key: &str,
        force: bool,
        read: R,
        fetch: F,
        write: W,
    ) -> Result<T, E>
    where
        T: Clone + Send + 'static,
        R: std::future::Future<Output = Option<T>>,
        F: std::future::Future<Output = Result<T, E>>,
        W: FnOnce(T) -> CacheResult<bool> + Send + 'static,
    {
        let lease = self.request(key).await;
        if !force && let Some(value) = read.await {
            return Ok(value);
        }
        let value = fetch.await?;
        let stored = value.clone();
        match self.commit(lease, move |_| write(stored)).await {
            Ok(Some(Ok(true))) | Ok(None) => {}
            Ok(Some(Ok(false))) => {
                eprintln!("Typed cache admission rejected; using fetched result")
            }
            Ok(Some(Err(error))) => eprintln!("Could not store typed cache: {error}"),
            Err(error) => eprintln!("Could not finish storing typed cache: {error}"),
        }
        Ok(value)
    }

    pub(crate) async fn load_graphql<T: CachePayload + Clone + Send + 'static>(
        &self,
        client: &AniListClient,
        key: String,
        document: &'static str,
        variables: Value,
        parse: impl FnOnce(&Value, u64) -> Result<T, String>,
        policy: RequestPolicy,
    ) -> Result<(T, u64), String> {
        let lease = self.request(&key).await;
        if !policy.force {
            let storage = Arc::clone(&self.storage);
            let read_key = key.clone();
            if let Ok(Some(value)) =
                spawn_blocking(move || Self::read_archived(&storage, &read_key, policy.ttl, false))
                    .await
            {
                return Ok(value);
            }
        }

        // No registry or invalidation gate is held during HTTP. Only this key's
        // lease spans the request, parsing and eventual cache admission.
        let response = client
            .query(document, Some(&variables))
            .await
            .map_err(|error| error.to_string())
            .and_then(graphql_data);
        let fetched_at = now();
        let value = match response.and_then(|data| parse(&data, fetched_at)) {
            Ok(result) => result,
            Err(error) => {
                if policy.stale_on_error
                    && let Some(value) = self.cached_archived(key, policy.ttl).await
                {
                    return Ok(value);
                }
                return Err(error);
            }
        };

        // Keep the usable result outside the admission closure: an invalidated
        // epoch, serialization error, full cache or failed worker cannot lose it.
        let stored = value.clone();
        match self
            .commit(lease, move |storage| {
                Self::put_archived(storage, &key, &stored, fetched_at)
            })
            .await
        {
            Ok(Some(Ok(true))) => {}
            Ok(Some(Ok(false))) => {
                eprintln!("GraphQL cache admission rejected; using fetched result")
            }
            Ok(Some(Err(error))) => eprintln!("Could not store GraphQL cache: {error}"),
            Ok(None) => {}
            Err(error) => eprintln!("Could not finish storing GraphQL cache: {error}"),
        }
        Ok((value, fetched_at))
    }
}

/// Rejects errors (including partial data) and malformed GraphQL envelopes.
pub fn graphql_data(response: Value) -> Result<Value, String> {
    let Value::Object(mut envelope) = response else {
        return Err("GraphQL response must be an object".into());
    };
    if let Some(errors) = envelope.remove("errors") {
        match errors {
            Value::Null => {}
            Value::Array(errors) if errors.is_empty() => {}
            Value::Array(errors) => {
                let messages: Vec<_> = errors
                    .iter()
                    .filter_map(|error| error.get("message").and_then(Value::as_str))
                    .collect();
                return Err(if messages.is_empty() {
                    "GraphQL response contains errors".into()
                } else {
                    format!("GraphQL errors: {}", messages.join("; "))
                });
            }
            _ => return Err("GraphQL response has malformed errors".into()),
        }
    }
    match envelope.remove("data") {
        Some(data @ Value::Object(_)) => Ok(data),
        _ => Err("GraphQL response is missing a data object".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use redb::{Database, backends::InMemoryBackend};

    #[test]
    fn archived_cache_preserves_timestamps_and_rejects_invalid_payloads() {
        let database = Database::builder()
            .create_with_backend(InMemoryBackend::new())
            .unwrap();
        let storage = Storage::with_database(Arc::new(database), 1024 * 1024).unwrap();
        let fetched_at = now();
        let items = vec![String::from("An airing with a title stored out of line")];
        assert!(CacheService::put_archived(&storage, "valid", &items, fetched_at).unwrap());
        assert_eq!(
            CacheService::read_archived::<Vec<String>>(&storage, "valid", CACHE_TTL, false),
            Some((items.clone(), fetched_at))
        );
        assert!(
            CacheService::read_archived::<Vec<String>>(&storage, "valid", Duration::ZERO, false)
                .is_none()
        );
        assert_eq!(
            CacheService::read_archived::<Vec<String>>(&storage, "valid", Duration::ZERO, true),
            Some((items, fetched_at))
        );

        let mut corrupt = true.encode().unwrap();
        *corrupt.last_mut().unwrap() = 2; // Invalid archived bool, with an intact format marker.
        for (key, bytes) in [("legacy", b"true".as_slice()), ("corrupt", &corrupt)] {
            assert!(storage.put(key, bytes, fetched_at).unwrap());
            assert!(CacheService::read_archived::<bool>(&storage, key, CACHE_TTL, true).is_none());
        }
    }

    #[test]
    fn reads_archives_from_unaligned_storage() {
        let value = vec![String::from("This string is too long to inline")];
        let archive = value.encode().unwrap();
        let mut unaligned = AlignedVec::<16>::new();
        unaligned.push(0);
        unaligned.extend_from_slice(&archive);
        assert_eq!(Vec::<String>::decode(&unaligned[1..]), Some(value));
    }
}
