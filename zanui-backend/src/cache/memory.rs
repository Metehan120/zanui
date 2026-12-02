//! Bounded metadata memory storage. Reads use the concurrent map directly;
//! only admissions and clears share a short, synchronous gate.

use std::{
    borrow::Borrow,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use crossbeam_skiplist::SkipMap;

use super::storage::now;

/// Uses the same second-resolution timestamps and expiry boundary as Storage.
/// Future timestamps and a zero TTL are never fresh.
pub fn is_fresh_for(fetched_at: u64, ttl: Duration) -> bool {
    is_fresh_at(fetched_at, ttl, now())
}

fn is_fresh_at(fetched_at: u64, ttl: Duration, current_time: u64) -> bool {
    current_time
        .checked_sub(fetched_at)
        .is_some_and(|age| age < ttl.as_secs())
}

#[derive(Clone, Debug)]
pub struct MemoryRecord<V> {
    pub value: V,
    pub fetched_at: u64,
    /// Captured before the storage operation, never retagged on completion.
    pub metadata_generation: u64,
}

impl<V> MemoryRecord<V> {
    pub fn is_current(&self, metadata_generation: u64) -> bool {
        // Storage brackets full resets with odd (in-progress) and even tags.
        metadata_generation & 1 == 0 && self.metadata_generation == metadata_generation
    }
}

pub struct MemoryCache<K, V> {
    entries: SkipMap<K, MemoryRecord<V>>,
    capacity: usize,
    revision: AtomicU64,
}

impl<K, V> MemoryCache<K, V>
where
    K: Ord + Send + 'static,
    V: Send + 'static,
{
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: SkipMap::new(),
            capacity,
            revision: AtomicU64::new(0),
        }
    }

    /// Clones only a usable record; stale previews keep their original timestamp.
    pub fn get<Q>(
        &self,
        key: &Q,
        metadata_generation: u64,
        ttl: Duration,
        allow_stale: bool,
    ) -> Option<MemoryRecord<V>>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
        V: Clone,
    {
        let entry = self.entries.get(key)?;
        let record = entry.value();
        (record.is_current(metadata_generation)
            && (allow_stale || is_fresh_for(record.fetched_at, ttl)))
        .then(|| record.clone())
    }

    pub fn insert(&self, key: K, record: MemoryRecord<V>) {
        self.admit(key, record, None);
    }

    /// Capture before lookup/I/O; any intervening admission or clear invalidates it.
    pub(super) fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub(super) fn insert_if_revision(
        &self,
        key: K,
        record: MemoryRecord<V>,
        revision: u64,
    ) -> bool {
        self.admit(key, record, Some(revision))
    }

    fn admit(&self, key: K, record: MemoryRecord<V>, revision: Option<u64>) -> bool {
        if self.capacity == 0 {
            return false;
        }
        if revision.is_some_and(|revision| revision != self.revision.load(Ordering::Relaxed)) {
            return false;
        }

        // Remove an overwrite before insertion so even concurrent readers never
        // observe a temporary extra entry, and no unrelated key is evicted.
        self.entries.remove(&key);
        if self.entries.len() >= self.capacity {
            // Preserve the existing ordered-key eviction policy, not an LRU.
            self.entries.pop_front();
        }
        self.entries.insert(key, record);
        // Publish after the mutation, so a revision captured mid-admission is
        // invalidated before a waiting promotion can enter the gate.
        self.revision.fetch_add(1, Ordering::Release);
        true
    }

    pub fn clear(&self) {
        self.entries.clear();
        self.revision.fetch_add(1, Ordering::Release);
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
