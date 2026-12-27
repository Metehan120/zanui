//! Shared byte storage for metadata and images. Callers namespace keys, and decide
//! whether to use stale entries; reads do not refresh timestamps or delete records.

use std::{
    fs::OpenOptions,
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

mod admission;
use super::{
    AnimePage,
    requests::RequestCoordinator,
    title_index::{self, CachedTitle, TITLES, TitleKey},
};
use crate::backend::settings::{
    DEFAULT_CACHE_SIZE_GIB, INFINITE_CACHE_BYTES, SettingsStore, cache_size_bytes,
};
use admission::Admission;
use arc_swap::ArcSwapOption;
use directories::ProjectDirs;
use redb::{
    CompactionMode, Database, Durability, ReadableDatabase, ReadableTable, ReadableTableMetadata,
    Table, TableDefinition, WriteTransaction,
    backends::{FileBackend, InMemoryBackend},
};

pub const CACHE_TTL: Duration = Duration::from_secs(450);
pub const SEARCH_CACHE_TTL: Duration = Duration::from_secs(900);
pub const MAX_CACHE_BYTES: u64 = DEFAULT_CACHE_SIZE_GIB * 1024 * 1024 * 1024;

// The fallback retains its fixed 256 MiB logical payload budget.
const MEMORY_PAYLOAD_BUDGET: u64 = 256 * 1024 * 1024;

/// Artwork that a crash may lose. It also stays in memory until it is flushed.
const MAX_UNFLUSHED_BYTES: u64 = 8 * 1024 * 1024;

const PAYLOADS: TableDefinition<&str, &[u8]> = TableDefinition::new("cache_v3_payloads");
// Separate fixed-size metadata avoids decoding/copying images for accounting.
const METADATA: TableDefinition<&str, (u64, u64)> = TableDefinition::new("cache_v3_metadata");
const OLDEST: TableDefinition<(u64, &str), ()> = TableDefinition::new("cache_v3_oldest");
const ACCOUNTING: TableDefinition<&str, u64> = TableDefinition::new("cache_v3_accounting");
const PAYLOAD_BYTES: &str = "payload_bytes";
const IMAGE_BYTES: &str = "image_bytes";
const METADATA_BYTES: &str = "metadata_bytes";

fn is_image(key: &str) -> bool {
    key.starts_with("image:")
}

fn metadata_full(bytes: u64, cap: u64) -> bool {
    u128::from(bytes) * 4 >= u128::from(cap)
}

// Bracket publication: captures during a reset receive a transient tag,
// invalidated even if they finish after the reset. On ambiguous commit errors,
// invalidating conservatively is safer than retaining pending writes or memory.
struct EpochReset<'a>(&'a AtomicU64);

impl<'a> EpochReset<'a> {
    fn new(generation: &'a AtomicU64) -> Self {
        generation.fetch_add(1, Ordering::AcqRel);
        Self(generation)
    }
}

impl Drop for EpochReset<'_> {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Release);
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("cache I/O failed: {0}")]
    Io(#[from] io::Error),
    #[error("opening cache database failed: {0}")]
    Database(#[from] redb::DatabaseError),
    #[error("cache transaction failed: {0}")]
    Transaction(#[from] redb::TransactionError),
    #[error("opening cache table failed: {0}")]
    Table(#[from] redb::TableError),
    #[error("cache storage failed: {0}")]
    Storage(#[from] redb::StorageError),
    #[error("committing cache transaction failed: {0}")]
    Commit(#[from] redb::CommitError),
    #[error("cache durability is unsupported: {0}")]
    Durability(#[from] redb::SetDurabilityError),
    #[error("compacting the cache failed: {0}")]
    Compaction(#[from] redb::CompactionError),
    #[error("the platform has no application cache directory")]
    CacheDirectoryUnavailable,
    #[error("encoding cached titles failed: {0}")]
    TitleEncoding(#[from] rkyv::rancor::Error),
    #[error("cache accounting or indexes are inconsistent")]
    InconsistentAccounting,
    #[error("cache limit updates are unsupported for in-memory or caller-supplied databases")]
    PhysicalLimitUnsupported,
}

impl StorageError {
    fn backend_error(&self) -> Option<&redb::StorageError> {
        match self {
            Self::Storage(error)
            | Self::Database(redb::DatabaseError::Storage(error))
            | Self::Transaction(redb::TransactionError::Storage(error))
            | Self::Table(redb::TableError::Storage(error))
            | Self::Commit(redb::CommitError::Storage(error))
            | Self::Compaction(redb::CompactionError::Storage(error)) => Some(error),
            _ => None,
        }
    }

    fn is_recoverable(&self) -> bool {
        matches!(self, Self::Io(_))
            || matches!(
                self.backend_error(),
                Some(redb::StorageError::Io(_) | redb::StorageError::PreviousIo)
            )
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredEntry {
    pub fetched_at: u64,
    pub bytes: Vec<u8>,
}

impl StoredEntry {
    /// Entries expire at exactly CACHE_TTL; future timestamps are not fresh.
    pub fn is_fresh(&self) -> bool {
        self.is_fresh_at(now())
    }

    fn is_fresh_at(&self, current_time: u64) -> bool {
        current_time
            .checked_sub(self.fetched_at)
            .is_some_and(|age| age < CACHE_TTL.as_secs())
    }
}

/// Opaque, handle-local admission token captured before a request waits or runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheEpoch {
    manual: u64,
    metadata_generation: u64,
}

pub struct Storage {
    database: ArcSwapOption<Database>,
    requests: RequestCoordinator,
    manual_epoch: AtomicU64,
    // Only manual clear needs exclusive access. Epoch captures, reads and
    // network requests never take this gate; guarded writes share it.
    cache_epoch_gate: RwLock<()>,
    admission: Admission,
    max_bytes: AtomicU64,
    generation: AtomicU64,
    metadata_generation: AtomicU64,
    title_revision: AtomicU64,
    // None preserves exact-budget, oldest-first caller-supplied databases.
    policy_cap: Option<AtomicU64>,
    // Serialize recovery and reconfiguration while admission is closed.
    recovery: Mutex<()>,
    /// Artwork bytes committed since the last commit that reached the disk.
    unflushed: AtomicU64,
    file: Option<FileStorage>,
}

#[derive(Clone, Copy)]
enum Retry {
    Never,
    Read,
}

struct FileStorage {
    path: PathBuf,
}

impl FileStorage {
    fn open_database(&self, create: bool) -> Result<Database, StorageError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(create)
            .truncate(false)
            .open(&self.path)?;
        Ok(Database::builder().create_with_backend(FileBackend::new(file))?)
    }
}

impl Storage {
    /// Opens or creates a cache with a logical payload limit. At 25% metadata
    /// payload usage all cache namespaces are cleared. Obsolete cache tables
    /// without split accounting are discarded on open.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        Self::open_with_max_bytes(path, MAX_CACHE_BYTES)
    }

    /// The limit counts cached payload bytes, not redb file allocation.
    pub fn open_with_max_bytes(path: impl AsRef<Path>, max: u64) -> Result<Self, StorageError> {
        let path = path.as_ref();
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        let path = std::path::absolute(path)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = FileStorage { path };
        let database = file.open_database(true)?;
        let metadata_generation = AtomicU64::new(0);
        let titles_changed =
            Self::initialize_database(&database, max, Some(max), &metadata_generation, true)?;
        Ok(Self {
            database: ArcSwapOption::from(Some(Arc::new(database))),
            requests: RequestCoordinator::default(),
            manual_epoch: AtomicU64::new(0),
            cache_epoch_gate: RwLock::new(()),
            admission: Admission::default(),
            max_bytes: AtomicU64::new(max),
            generation: AtomicU64::new(0),
            metadata_generation,
            title_revision: AtomicU64::new(u64::from(titles_changed)),
            policy_cap: Some(AtomicU64::new(max)),
            recovery: Mutex::new(()),
            unflushed: AtomicU64::new(0),
            file: Some(file),
        })
    }

    /// Uses a supplied database with an exact logical payload-byte budget.
    /// Existing entries are evicted oldest-first if they exceed the new budget.
    /// The caller owns backend limits and I/O recovery; this constructor cannot
    /// retrofit either onto the database. Share the same budget between handles.
    /// Invalidation generations are handle-local: share one Storage via Arc when
    /// attaching a memory cache, rather than creating independent handles.
    pub fn with_database(database: Arc<Database>, max_bytes: u64) -> Result<Self, StorageError> {
        Self::with_database_policy(database, max_bytes, None)
    }

    /// Opts a caller-supplied database into grouped capacity policy. `cap` is
    /// the logical payload limit; this cannot cap backend growth.
    pub fn with_database_grouped(database: Arc<Database>, cap: u64) -> Result<Self, StorageError> {
        Self::with_database_policy(database, cap, Some(cap))
    }

    fn with_database_policy(
        database: Arc<Database>,
        max_bytes: u64,
        cap: Option<u64>,
    ) -> Result<Self, StorageError> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        let metadata_generation = AtomicU64::new(0);
        let titles_changed =
            Self::initialize_database(&database, max_bytes, cap, &metadata_generation, false)?;
        Ok(Self {
            database: ArcSwapOption::from(Some(database)),
            requests: RequestCoordinator::default(),
            manual_epoch: AtomicU64::new(0),
            cache_epoch_gate: RwLock::new(()),
            admission: Admission::default(),
            max_bytes: AtomicU64::new(max_bytes),
            generation: AtomicU64::new(0),
            metadata_generation,
            title_revision: AtomicU64::new(u64::from(titles_changed)),
            policy_cap: cap.map(AtomicU64::new),
            recovery: Mutex::new(()),
            unflushed: AtomicU64::new(0),
            file: None,
        })
    }

    fn initialize_database(
        database: &Database,
        max_bytes: u64,
        cap: Option<u64>,
        metadata_generation: &AtomicU64,
        discard_obsolete: bool,
    ) -> Result<bool, StorageError> {
        let transaction = database.begin_write()?;
        let mut reset = None;
        let mut changed = false;
        let (initialized, titles_changed) = {
            let (mut tables, initialized) =
                Tables::open_for_initialization(&transaction, discard_obsolete)?;
            if let Some(cap) = cap.filter(|&cap| cap != INFINITE_CACHE_BYTES) {
                if metadata_full(tables.metadata_bytes, cap) {
                    reset = Some(EpochReset::new(metadata_generation));
                    changed = tables.clear_group(true)?;
                } else if tables.total_bytes >= max_bytes {
                    changed = tables.clear_group(false)?;
                }
            } else {
                while tables.total_bytes > max_bytes {
                    let (_, key) = tables
                        .oldest()?
                        .ok_or(StorageError::InconsistentAccounting)?;
                    if !tables.remove(&key)? {
                        return Err(StorageError::InconsistentAccounting);
                    }
                    changed = true;
                }
            }
            if changed {
                tables.persist_total()?;
            }
            (initialized, tables.titles_changed || reset.is_some())
        };
        // Avoid committing an unchanged cache.
        if changed || initialized {
            transaction.commit()?;
        }
        drop(reset);
        Ok(titles_changed)
    }

    // Admission covers every database reference and transaction. Its atomic
    // fast path allows normal operations to overlap; recovery closes admission
    // and drains old operations before releasing the database's file lock.
    fn execute<T>(
        &self,
        retry: Retry,
        operation: impl Fn(&Database, u64) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut reopened = false;
        let (generation, result) = loop {
            let admitted = self.admission.enter()?;
            let generation = self.generation.load(Ordering::Relaxed);
            let database = self.database.load();
            if database.is_none() {
                drop(database);
                drop(admitted);
                if reopened {
                    return Err(redb::StorageError::PreviousIo.into());
                }
                self.recover(generation)?;
                reopened = true;
                continue;
            }
            let result = operation(
                database.as_ref().expect("admitted database"),
                self.max_bytes.load(Ordering::Acquire),
            );
            drop(database);
            drop(admitted);
            break (generation, result);
        };
        if let Err(error) = &result
            && self.file.is_some()
            && error.is_recoverable()
        {
            self.recover(generation)?;
            if matches!(retry, Retry::Read) {
                return self.execute(Retry::Never, operation);
            }
        }
        result
    }

    fn recover(&self, generation: u64) -> Result<(), StorageError> {
        let Some(file) = &self.file else {
            return Err(redb::StorageError::PreviousIo.into());
        };
        let _recovery = self
            .recovery
            .lock()
            .map_err(|_| io::Error::other("cache recovery lock poisoned"))?;
        if self.generation.load(Ordering::Relaxed) != generation && self.database.load().is_some() {
            return Ok(());
        }
        let _closed = self.admission.close()?;
        self.database.store(None);
        self.generation.fetch_add(1, Ordering::Relaxed);
        eprintln!(
            "Reopening cache {} after I/O failure (payload budget: {} bytes)",
            file.path.display(),
            self.max_bytes.load(Ordering::Acquire)
        );
        // Never recreate a missing file during recovery: committed cache data
        // must not silently disappear because its path temporarily went away.
        let database = file.open_database(false)?;
        Self::initialize_database(
            &database,
            self.max_bytes.load(Ordering::Acquire),
            self.policy_cap
                .as_ref()
                .map(|cap| cap.load(Ordering::Acquire)),
            &self.metadata_generation,
            false,
        )?;
        self.database.store(Some(Arc::new(database)));
        // An earlier failed commit may have become visible during reopen.
        self.bump_title_revision();
        Ok(())
    }

    /// Reads a stored entry without refreshing its timestamp.
    pub fn get(&self, key: &str) -> Result<Option<StoredEntry>, StorageError> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        self.execute(Retry::Read, |database, _| {
            let transaction = database.begin_read()?;
            let metadata = transaction.open_table(METADATA)?;
            let Some(metadata) = metadata.get(key)? else {
                return Ok(None);
            };
            let (fetched_at, _) = metadata.value();
            let payloads = transaction.open_table(PAYLOADS)?;
            let bytes = payloads
                .get(key)?
                .ok_or(StorageError::InconsistentAccounting)?;
            Ok(Some(StoredEntry {
                fetched_at,
                bytes: bytes.value().to_vec(),
            }))
        })
    }

    /// Visits bounded key ranges from one persistent redb snapshot. Check sizes
    /// in the metadata index first so oversized payloads are never loaded. This
    /// is a best-effort preview, so don't reopen or reconcile storage on errors.
    pub(super) fn scan_disk_prefixes(
        &self,
        prefixes: &[(&str, usize)],
        max_payload_bytes: u64,
        bytes_per_prefix: u64,
        mut visit: impl FnMut(&str, u64, &[u8]),
    ) -> Result<(), StorageError> {
        if self.file.is_none() {
            return Ok(());
        }
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        let _admitted = self.admission.enter()?;
        let database = self.database.load();
        let database = database.as_ref().ok_or(redb::StorageError::PreviousIo)?;
        let transaction = database.begin_read()?;
        let metadata = transaction.open_table(METADATA)?;
        let payloads = transaction.open_table(PAYLOADS)?;
        for &(prefix, max_records) in prefixes {
            let mut remaining_bytes = bytes_per_prefix;
            for entry in metadata.range(prefix..)?.take(max_records) {
                let (key, record) = entry?;
                let key = key.value();
                if !key.starts_with(prefix) || remaining_bytes == 0 {
                    break;
                }
                let (fetched_at, size) = record.value();
                if size > max_payload_bytes || size > remaining_bytes {
                    continue;
                }
                remaining_bytes -= size;
                let payload = payloads
                    .get(key)?
                    .ok_or(StorageError::InconsistentAccounting)?;
                let bytes = payload.value();
                if bytes.len() as u64 != size {
                    return Err(StorageError::InconsistentAccounting);
                }
                visit(key, fetched_at, bytes);
            }
        }
        Ok(())
    }

    pub(super) fn title_revision(&self) -> u64 {
        self.title_revision.load(Ordering::Acquire)
    }

    fn bump_title_revision(&self) {
        self.title_revision.fetch_add(1, Ordering::Release);
    }

    pub(super) fn load_titles(&self) -> Result<Vec<CachedTitle>, StorageError> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        self.execute(Retry::Read, |database, _| {
            let transaction = database.begin_read()?;
            title_index::read(transaction.open_table(TITLES)?)
        })
    }

    /// Replaces a record atomically. Grouped policy clears all images at the
    /// projected logical ceiling, or all entries at 25% metadata payload usage.
    /// The triggering record is inserted after the clear. Impossible records
    /// return false without clearing anything. Ambiguous I/O writes are never retried.
    pub fn put(&self, key: &str, bytes: &[u8], fetched_at: u64) -> Result<bool, StorageError> {
        self.put_media(key, bytes, fetched_at, &[])
    }

    pub(super) fn put_media(
        &self,
        key: &str,
        bytes: &[u8],
        fetched_at: u64,
        pages: &[AnimePage],
    ) -> Result<bool, StorageError> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        self.execute(Retry::Never, |database, max_bytes| {
            let incoming_bytes = bytes.len() as u64;
            let cap = self
                .policy_cap
                .as_ref()
                .map(|cap| cap.load(Ordering::Acquire))
                .filter(|&cap| cap != INFINITE_CACHE_BYTES);
            if incoming_bytes > max_bytes
                || cap.is_some_and(|cap| {
                    incoming_bytes >= max_bytes
                        || (!is_image(key) && metadata_full(incoming_bytes, cap))
                })
            {
                return Ok(false);
            }
            let chunks = title_index::encode(pages)?;
            let mut transaction = database.begin_write()?;
            let mut reset = None;
            let titles_changed;
            {
                let mut tables = Tables::open(&transaction)?;
                if let Some(cap) = cap {
                    if !tables.can_admit(key, incoming_bytes, max_bytes, cap)? {
                        return Ok(false);
                    }
                    if tables.projected_metadata(key, incoming_bytes)? * 4 >= u128::from(cap) {
                        reset = Some(EpochReset::new(&self.metadata_generation));
                        tables.clear_group(true)?;
                    } else {
                        let replaced = tables.metadata.get(key)?.map_or(0, |entry| entry.value().1);
                        if u128::from(tables.total_bytes - replaced) + u128::from(incoming_bytes)
                            >= u128::from(max_bytes)
                        {
                            tables.clear_group(false)?;
                        }
                    }
                    tables.remove(key)?;
                } else {
                    tables.remove(key)?;
                    while tables.total_bytes > max_bytes - incoming_bytes {
                        let (old_timestamp, old_key) = tables
                            .oldest()?
                            .ok_or(StorageError::InconsistentAccounting)?;
                        if (fetched_at, key) < (old_timestamp, old_key.as_str()) {
                            return Ok(false);
                        }
                        if !tables.remove(&old_key)? {
                            return Err(StorageError::InconsistentAccounting);
                        }
                    }
                }
                tables.payloads.insert(key, bytes)?;
                tables.metadata.insert(key, (fetched_at, incoming_bytes))?;
                tables.oldest.insert((fetched_at, key), ())?;
                for (index, bytes) in chunks.iter().enumerate() {
                    tables
                        .titles
                        .insert((u64::MAX - fetched_at, key, index as u64), bytes.as_slice())?;
                    tables.titles_changed = true;
                }
                titles_changed = tables.titles_changed || reset.is_some();
                tables.total_bytes += incoming_bytes;
                if is_image(key) {
                    tables.image_bytes += incoming_bytes;
                } else {
                    tables.metadata_bytes += incoming_bytes;
                }
                tables.persist_total()?;
            }
            // Waiting for the disk after each poster holds up the ones behind it, and a lost
            // one is downloaded again. Any later flushed commit saves these too.
            let unflushed = self.unflushed.load(Ordering::Relaxed) + incoming_bytes;
            let unflushed = if is_image(key) && unflushed < MAX_UNFLUSHED_BYTES {
                transaction.set_durability(Durability::None)?;
                unflushed
            } else {
                0
            };
            transaction.commit()?;
            self.unflushed.store(unflushed, Ordering::Relaxed);
            if titles_changed {
                self.bump_title_revision();
            }
            drop(reset);
            Ok(true)
        })
    }

    /// Removes a record, returning whether it existed. Failed writes are not retried.
    pub fn remove(&self, key: &str) -> Result<bool, StorageError> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        self.execute(Retry::Never, |database, _| {
            let transaction = database.begin_write()?;
            let (removed, titles_changed) = {
                let mut tables = Tables::open(&transaction)?;
                let removed = tables.remove(key)?;
                if removed {
                    tables.persist_total()?;
                }
                (removed, tables.titles_changed)
            };
            if removed {
                transaction.commit()?;
                if titles_changed {
                    self.bump_title_revision();
                }
            }
            Ok(removed)
        })
    }

    /// Captures invalidation state without locking or waiting for cache I/O.
    /// Capture before waiting for a per-key request lock. Full capacity resets
    /// invalidate this token too; image-only resets do not. A capture overlapping
    /// any reset may be rejected conservatively at admission.
    pub fn cache_epoch(&self) -> CacheEpoch {
        CacheEpoch {
            manual: self.manual_epoch.load(Ordering::Acquire),
            metadata_generation: self.metadata_generation(),
        }
    }

    /// Runs a synchronous admission closure only if its request predates no
    /// invalidation. The shared gate excludes manual clear through the write.
    /// The closure must not call `clear` or wait for a task that calls `clear`.
    /// Metadata resets also conservatively reject pending image writes.
    /// Capacity resets are checked at admission only: unlike manual clear, they
    /// can occur during the closure, including in its own `put`. This gate does
    /// not provide snapshot isolation against concurrent capacity resets.
    pub fn with_cache_epoch<R>(&self, epoch: CacheEpoch, write: impl FnOnce() -> R) -> Option<R> {
        let _gate = self
            .cache_epoch_gate
            .read()
            .unwrap_or_else(|error| error.into_inner());
        if self.manual_epoch.load(Ordering::Acquire) != epoch.manual
            || epoch.manual & 1 != 0
            || self.metadata_generation() != epoch.metadata_generation
            || epoch.metadata_generation & 1 != 0
        {
            return None;
        }
        Some(write())
    }

    /// Shared by every facade attached to this Storage, not by facade instance.
    pub(crate) async fn request_lock(&self, key: &str) -> tokio::sync::OwnedMutexGuard<()> {
        self.requests.lock(key).await
    }

    /// Clears this logical store, not unrelated tables or old user cache files.
    /// redb reuses freed pages; only `compact` promises to shrink the disk file.
    /// Pending request admissions are invalidated even if clearing fails.
    pub fn clear(&self) -> Result<(), StorageError> {
        self.clear_scope(super::ClearScope::All)
    }

    /// Clears only cache records in the selected category, never unrelated tables.
    pub fn clear_scope(&self, scope: super::ClearScope) -> Result<(), StorageError> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        let _gate = self
            .cache_epoch_gate
            .write()
            .unwrap_or_else(|error| error.into_inner());
        // Bracket the entire attempt, even failures before the transaction's
        // metadata reset starts. Atomic captures must never wait on this gate.
        let _epoch = EpochReset::new(&self.manual_epoch);
        self.execute(Retry::Never, |database, _| {
            let transaction = database.begin_write()?;
            let _reset = (scope != super::ClearScope::Images)
                .then(|| EpochReset::new(&self.metadata_generation));
            if scope == super::ClearScope::All {
                Tables::reset(&transaction)?;
            } else {
                let mut tables = Tables::open(&transaction)?;
                let keys = tables
                    .metadata
                    .iter()?
                    .filter_map(|entry| match entry {
                        Ok((key, _))
                            if is_image(key.value()) == (scope == super::ClearScope::Images) =>
                        {
                            Some(Ok(key.value().to_owned()))
                        }
                        Ok(_) => None,
                        Err(error) => Some(Err(error)),
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                for key in keys {
                    tables.remove(&key)?;
                }
                tables.persist_total()?;
            }
            transaction.commit()?;
            if scope != super::ClearScope::Images {
                self.bump_title_revision();
            }
            Ok(())
        })
    }

    /// Changes the logical limit after draining active operations. Existing
    /// entries are reconciled atomically before the new limit is published.
    pub fn set_max_cache_bytes(&self, max: u64) -> Result<(), StorageError> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        self.file
            .as_ref()
            .ok_or(StorageError::PhysicalLimitUnsupported)?;
        let _recovery = self
            .recovery
            .lock()
            .map_err(|_| io::Error::other("cache recovery lock poisoned"))?;
        let _closed = self.admission.close()?;
        let database = self.database.load();
        let database = database.as_ref().ok_or(redb::StorageError::PreviousIo)?;
        if Self::initialize_database(database, max, Some(max), &self.metadata_generation, false)? {
            self.bump_title_revision();
        }
        self.max_bytes.store(max, Ordering::Release);
        self.policy_cap
            .as_ref()
            .expect("file policy")
            .store(max, Ordering::Release);
        Ok(())
    }

    /// Saves artwork that was not flushed yet and closes the file, which redb would
    /// otherwise have to repair at the next launch. A later operation opens it again.
    pub fn close(&self) -> Result<(), StorageError> {
        let _recovery = self
            .recovery
            .lock()
            .map_err(|_| io::Error::other("cache recovery lock poisoned"))?;
        // Without a file, there is nothing to open again.
        if self.file.is_none() {
            return Ok(());
        }
        let _closed = self.admission.close()?;
        self.unflushed.store(0, Ordering::Relaxed);
        match self.database.swap(None).and_then(Arc::into_inner) {
            Some(database) => Ok(database.close()?),
            None => Ok(()),
        }
    }

    /// Shrinks the file without removing any entry, and returns by how many bytes.
    /// Every other cache operation waits until it is done.
    pub fn compact(&self) -> Result<u64, StorageError> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        let file = self
            .file
            .as_ref()
            .ok_or(StorageError::PhysicalLimitUnsupported)?;
        let _recovery = self
            .recovery
            .lock()
            .map_err(|_| io::Error::other("cache recovery lock poisoned"))?;
        let _closed = self.admission.close()?;
        let before = std::fs::metadata(&file.path)?.len();
        let mut database = self
            .database
            .swap(None)
            .ok_or(redb::StorageError::PreviousIo)?;
        // Operations let go of the database before they leave admission.
        let result = Arc::get_mut(&mut database)
            .ok_or(redb::CompactionError::TransactionInProgress)
            .and_then(|database| database.compact(CompactionMode::Balanced));
        // After an I/O error, the next operation reopens the file.
        self.database.store(Some(database));
        result?;
        Ok(before.saturating_sub(std::fs::metadata(&file.path)?.len()))
    }

    /// Invalidation tag for metadata memory caches. Capture BEFORE starting a
    /// storage read/write and retain that tag on its result, never retag afterward.
    /// Full resets (including manual clear) advance it before and after commit;
    /// image-only clears do not. Treat it as an opaque equality tag, not a count.
    /// It is handle-local and may also advance on an ambiguous/failed reset.
    pub fn metadata_generation(&self) -> u64 {
        self.metadata_generation.load(Ordering::Acquire)
    }

    /// Logical payload limit, or None for caller-supplied databases.
    pub fn max_cache_bytes(&self) -> Option<u64> {
        self.file
            .as_ref()
            .map(|_| self.max_bytes.load(Ordering::Acquire))
    }

    /// Current physical file length, not the sum of cached payload lengths.
    pub fn file_size_bytes(&self) -> Result<Option<u64>, StorageError> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        let Some(file) = &self.file else {
            return Ok(None);
        };
        let _admitted = self.admission.enter()?;
        Ok(Some(std::fs::metadata(&file.path)?.len()))
    }

    /// Sum of stored payload lengths, excluding keys, indexes and redb overhead.
    pub fn size_bytes(&self) -> Result<u64, StorageError> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        self.execute(Retry::Read, |database, _| {
            let transaction = database.begin_read()?;
            let accounting = transaction.open_table(ACCOUNTING)?;
            Ok(accounting
                .get(PAYLOAD_BYTES)?
                .ok_or(StorageError::InconsistentAccounting)?
                .value())
        })
    }
}

fn initialize_storage(path: Result<PathBuf, StorageError>) -> Arc<Storage> {
    let max = match SettingsStore::open().and_then(|store| store.load()) {
        Ok(settings) => cache_size_bytes(settings.cache_size_gib),
        Err(error) => {
            eprintln!("Could not load cache size settings; using default 5 GiB: {error}");
            MAX_CACHE_BYTES
        }
    };
    match path.and_then(|path| Storage::open_with_max_bytes(path, max)) {
        Ok(storage) => Arc::new(storage),
        Err(error) => {
            eprintln!("Could not open application cache; using bounded in-memory cache: {error}");
            // This private backend performs no filesystem I/O or locking. A bad
            // user cache directory must never poison APP_STORAGE's LazyLock.
            let database = Database::builder()
                .set_cache_size(16 * 1024 * 1024)
                .create_with_backend(InMemoryBackend::new())
                .expect("initialize private in-memory cache database");
            Arc::new(
                Storage::with_database_policy(
                    Arc::new(database),
                    MEMORY_PAYLOAD_BUDGET,
                    Some(MEMORY_PAYLOAD_BUDGET),
                )
                .expect("initialize private in-memory cache schema"),
            )
        }
    }
}

pub static APP_STORAGE: LazyLock<Arc<Storage>> = LazyLock::new(|| {
    initialize_storage(
        ProjectDirs::from("dev", "zanui", "ZanUI")
            .map(|directories| directories.cache_dir().join("cache-v3.redb"))
            .ok_or(StorageError::CacheDirectoryUnavailable),
    )
});

// A redb write transaction serializes all mutations, including accounting and
// eviction, even when multiple Storage handles share the same Database.
struct Tables<'transaction> {
    payloads: Table<'transaction, &'static str, &'static [u8]>,
    metadata: Table<'transaction, &'static str, (u64, u64)>,
    oldest: Table<'transaction, (u64, &'static str), ()>,
    accounting: Table<'transaction, &'static str, u64>,
    titles: Table<'transaction, TitleKey, &'static [u8]>,
    titles_changed: bool,
    total_bytes: u64,
    image_bytes: u64,
    metadata_bytes: u64,
}

impl<'transaction> Tables<'transaction> {
    fn open_for_initialization(
        transaction: &'transaction WriteTransaction,
        discard_obsolete: bool,
    ) -> Result<(Self, bool), StorageError> {
        let counters = {
            let accounting = transaction.open_table(ACCOUNTING)?;
            (
                accounting.get(PAYLOAD_BYTES)?.is_some(),
                accounting.get(IMAGE_BYTES)?.is_some(),
                accounting.get(METADATA_BYTES)?.is_some(),
            )
        };
        match counters {
            (true, true, true) => Ok((Self::open(transaction)?, false)),
            (true, false, _) | (true, _, false) if discard_obsolete => {
                // Reset only the cache tables, atomically under redb's file lock.
                // Keeping the file and table names preserves current caches.
                Ok((Self::reset(transaction)?, true))
            }
            (false, false, false)
                if transaction.open_table(ACCOUNTING)?.is_empty()?
                    && transaction.open_table(PAYLOADS)?.is_empty()?
                    && transaction.open_table(METADATA)?.is_empty()?
                    && transaction.open_table(OLDEST)?.is_empty()?
                    && transaction.open_table(TITLES)?.is_empty()? =>
            {
                Ok((Self::initialize_empty(transaction)?, true))
            }
            _ => Err(StorageError::InconsistentAccounting),
        }
    }

    fn initialize_empty(transaction: &'transaction WriteTransaction) -> Result<Self, StorageError> {
        {
            let mut accounting = transaction.open_table(ACCOUNTING)?;
            for key in [PAYLOAD_BYTES, IMAGE_BYTES, METADATA_BYTES] {
                accounting.insert(key, 0)?;
            }
        }
        Self::open(transaction)
    }

    fn reset(transaction: &'transaction WriteTransaction) -> Result<Self, StorageError> {
        transaction.delete_table(PAYLOADS)?;
        transaction.delete_table(METADATA)?;
        transaction.delete_table(OLDEST)?;
        transaction.delete_table(ACCOUNTING)?;
        transaction.delete_table(TITLES)?;
        Self::initialize_empty(transaction)
    }

    fn open(transaction: &'transaction WriteTransaction) -> Result<Self, StorageError> {
        let payloads = transaction.open_table(PAYLOADS)?;
        let metadata = transaction.open_table(METADATA)?;
        let oldest = transaction.open_table(OLDEST)?;
        let accounting = transaction.open_table(ACCOUNTING)?;
        let counter = |key| -> Result<u64, StorageError> {
            Ok(accounting
                .get(key)?
                .ok_or(StorageError::InconsistentAccounting)?
                .value())
        };
        let total_bytes = counter(PAYLOAD_BYTES)?;
        let image_bytes = counter(IMAGE_BYTES)?;
        let metadata_bytes = counter(METADATA_BYTES)?;
        if image_bytes.checked_add(metadata_bytes) != Some(total_bytes) {
            return Err(StorageError::InconsistentAccounting);
        }
        Ok(Self {
            payloads,
            metadata,
            oldest,
            accounting,
            titles: transaction.open_table(TITLES)?,
            titles_changed: false,
            total_bytes,
            image_bytes,
            metadata_bytes,
        })
    }

    fn oldest(&self) -> Result<Option<(u64, String)>, StorageError> {
        Ok(self.oldest.first()?.map(|(key, _)| {
            let (timestamp, key) = key.value();
            (timestamp, key.to_owned())
        }))
    }

    fn projected_metadata(&self, key: &str, incoming: u64) -> Result<u128, StorageError> {
        if is_image(key) {
            return Ok(u128::from(self.metadata_bytes));
        }
        let replaced = self.metadata.get(key)?.map_or(0, |entry| entry.value().1);
        Ok(u128::from(self.metadata_bytes - replaced) + u128::from(incoming))
    }

    fn can_admit(
        &self,
        key: &str,
        incoming: u64,
        max: u64,
        cap: u64,
    ) -> Result<bool, StorageError> {
        if incoming >= max || (!is_image(key) && metadata_full(incoming, cap)) {
            return Ok(false);
        }
        let metadata = self.projected_metadata(key, incoming)?;
        // A metadata reset makes room for any individually admissible record.
        // Otherwise an image must fit alongside ALL retained metadata.
        Ok(metadata * 4 >= u128::from(cap)
            || !is_image(key)
            || metadata + u128::from(incoming) < u128::from(max))
    }

    fn clear_group(&mut self, all: bool) -> Result<bool, StorageError> {
        // Only bulk clears scan; ordinary accounting is O(log N).
        let entries = if all {
            self.metadata.iter()?
        } else {
            self.metadata.range("image:".."image;")?
        };
        let keys = entries
            .map(|entry| entry.map(|(key, _)| key.value().to_owned()))
            .collect::<Result<Vec<_>, _>>()?;
        let changed = !keys.is_empty();
        for key in keys {
            self.remove(&key)?;
        }
        Ok(changed)
    }

    fn remove(&mut self, key: &str) -> Result<bool, StorageError> {
        let metadata = self.metadata.remove(key)?.map(|value| value.value());
        let Some((timestamp, length)) = metadata else {
            return Ok(false);
        };
        if self.oldest.remove((timestamp, key))?.is_none() || self.payloads.remove(key)?.is_none() {
            return Err(StorageError::InconsistentAccounting);
        }
        let category = if is_image(key) {
            &mut self.image_bytes
        } else {
            let stamp = u64::MAX - timestamp;
            self.titles
                .retain_in((stamp, key, 0)..=(stamp, key, u64::MAX), |_, _| {
                    self.titles_changed = true;
                    false
                })?;
            &mut self.metadata_bytes
        };
        *category = category
            .checked_sub(length)
            .ok_or(StorageError::InconsistentAccounting)?;
        self.total_bytes = self
            .total_bytes
            .checked_sub(length)
            .ok_or(StorageError::InconsistentAccounting)?;
        Ok(true)
    }

    fn persist_total(&mut self) -> Result<(), StorageError> {
        self.accounting.insert(PAYLOAD_BYTES, self.total_bytes)?;
        self.accounting.insert(IMAGE_BYTES, self.image_bytes)?;
        self.accounting
            .insert(METADATA_BYTES, self.metadata_bytes)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_saves_artwork_and_a_later_use_opens_the_file_again() {
        let mut random = [0; 8];
        getrandom::fill(&mut random).unwrap();
        let name = format!("zanui-close-{:x}", u64::from_ne_bytes(random));
        let dir = std::env::temp_dir().join(name);
        let storage = Storage::open(dir.join("cache.redb")).unwrap();
        assert!(storage.put("image:1", b"poster", 1).unwrap());
        assert_eq!(storage.unflushed.load(Ordering::Relaxed), 6);
        storage.close().unwrap();
        let other = Storage::open(dir.join("cache.redb")).unwrap();
        assert_eq!(other.get("image:1").unwrap().unwrap().bytes, b"poster");
        drop(other);

        assert!(storage.get("image:1").unwrap().is_some());
        // Large artwork is flushed on its own.
        let large = vec![0; MAX_UNFLUSHED_BYTES as usize];
        assert!(storage.put("image:2", &large, 1).unwrap());
        assert_eq!(storage.unflushed.load(Ordering::Relaxed), 0);
        drop(storage);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn compacting_shrinks_the_file_and_keeps_every_entry() {
        const SIZE: usize = 256 * 1024;
        let mut random = [0; 8];
        getrandom::fill(&mut random).unwrap();
        let name = format!("zanui-compact-{:x}", u64::from_ne_bytes(random));
        let dir = std::env::temp_dir().join(name);
        let storage = Storage::open(dir.join("cache.redb")).unwrap();
        for i in 0..40 {
            let key = format!("image:{i}");
            assert!(storage.put(&key, &vec![i; SIZE], 1).unwrap());
        }
        storage
            .clear_scope(super::super::ClearScope::Images)
            .unwrap();
        for i in 0..4 {
            let key = format!("kept:{i}");
            assert!(storage.put(&key, &vec![i; SIZE], 7).unwrap());
        }
        let payload = storage.size_bytes().unwrap();
        let before = storage.file_size_bytes().unwrap().unwrap();

        let freed = std::thread::scope(|scope| {
            // Reads that come in meanwhile wait, and then find their entry.
            for i in 0..4 {
                let storage = &storage;
                scope.spawn(move || {
                    for _ in 0..200 {
                        let entry = storage.get(&format!("kept:{i}")).unwrap().unwrap();
                        assert_eq!((entry.fetched_at, entry.bytes.len()), (7, SIZE));
                        assert!(entry.bytes.iter().all(|byte| *byte == i));
                    }
                });
            }
            storage.compact().unwrap()
        });

        let after = storage.file_size_bytes().unwrap().unwrap();
        assert_eq!(before - after, freed);
        assert!(after < before / 2, "{before} to {after}");
        assert_eq!(storage.size_bytes().unwrap(), payload);
        assert!(storage.put("image:new", b"new", 1).unwrap());
        drop(storage);
        let storage = Storage::open(dir.join("cache.redb")).unwrap();
        assert!(storage.get("kept:3").unwrap().is_some());
        drop(storage);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
