//! Storage-scoped singleflight locks. Requests for different keys never wait for
//! each other, not even while they are being registered.

use std::sync::{Arc, Weak};

use crossbeam_skiplist::SkipMap;
use tokio::sync::{Mutex, OwnedMutexGuard};

/// Finished requests are swept once this many keys are registered.
const SWEEP_AT: usize = 64;

/// Only entries whose request has finished are ever replaced or removed. A dead
/// `Weak` can't come back, so that needs no lock.
#[derive(Default)]
pub struct RequestCoordinator {
    requests: SkipMap<String, Weak<Mutex<()>>>,
}

impl RequestCoordinator {
    /// Serializes work for this exact key without blocking unrelated requests.
    /// The returned guard also keeps its registry entry alive while waiting or
    /// after being transferred to a blocking cache write.
    pub async fn lock(&self, key: &str) -> OwnedMutexGuard<()> {
        self.request(key).lock_owned().await
    }

    fn request(&self, key: &str) -> Arc<Mutex<()>> {
        if let Some(request) = self
            .requests
            .get(key)
            .and_then(|entry| entry.value().upgrade())
        {
            return request;
        }
        if self.requests.len() >= SWEEP_AT {
            self.sweep();
        }

        let request = Arc::new(Mutex::new(()));
        loop {
            // Simultaneous misses all get the entry that was registered first.
            let entry =
                self.requests
                    .compare_insert(key.to_owned(), Arc::downgrade(&request), |old| {
                        old.strong_count() == 0
                    });
            // It can still finish before the upgrade; then the next try replaces it.
            if let Some(request) = entry.value().upgrade() {
                return request;
            }
        }
    }

    fn sweep(&self) {
        for entry in self.requests.iter() {
            if entry.value().strong_count() == 0 {
                entry.remove();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[test]
    fn one_owner_per_key_while_entries_expire_and_are_swept() {
        const KEYS: usize = 4;
        let coordinator = RequestCoordinator::default();
        let busy: [AtomicBool; KEYS] = Default::default();
        std::thread::scope(|scope| {
            for thread in 0..8 {
                let (coordinator, busy) = (&coordinator, &busy);
                scope.spawn(move || {
                    for round in 0..5_000 {
                        let key = round % KEYS;
                        let guard = coordinator.request(&key.to_string()).blocking_lock_owned();
                        assert!(!busy[key].swap(true, Ordering::SeqCst));
                        busy[key].store(false, Ordering::SeqCst);
                        drop(guard);
                        // Unique keys keep the registry over the sweep limit.
                        coordinator.request(&format!("{thread}-{round}"));
                    }
                });
            }
        });
        coordinator.sweep();
        assert!(coordinator.requests.is_empty());
    }
}
