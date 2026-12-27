//! Bounded metadata memory storage. Nothing here takes a lock.

use std::{borrow::Borrow, time::Duration};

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

    /// Keeps what is there if it is newer, such as a refresh that finished while an
    /// older copy was being read from disk.
    pub fn insert(&self, key: K, record: MemoryRecord<V>) {
        if self.capacity == 0 {
            return;
        }
        // Simultaneous inserts can exceed the capacity by one entry each, until the next one.
        if !self.entries.contains_key(&key) {
            while self.entries.len() >= self.capacity {
                // Preserve the existing ordered-key eviction policy, not an LRU.
                self.entries.pop_front();
            }
        }
        let (fetched_at, generation) = (record.fetched_at, record.metadata_generation);
        self.entries.compare_insert(key, record, |old| {
            // Generations only grow, and one from before a clear is never read again.
            (old.metadata_generation, old.fetched_at) <= (generation, fetched_at)
        });
    }

    pub fn clear(&self) {
        self.entries.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_record_wins_in_any_order() {
        let cache = MemoryCache::new(2);
        let insert = |metadata_generation, fetched_at| {
            cache.insert(
                1,
                MemoryRecord {
                    value: (),
                    fetched_at,
                    metadata_generation,
                },
            );
            cache.entries.get(&1).unwrap().value().fetched_at
        };
        assert_eq!(insert(0, 20), 20);
        assert_eq!(insert(0, 10), 20);
        assert_eq!(insert(0, 30), 30);
        // After a clear, even an older copy replaces one that can no longer be read.
        assert_eq!(insert(2, 5), 5);
        assert_eq!(insert(0, 40), 5);
        assert_eq!(cache.len(), 1);
    }
}
