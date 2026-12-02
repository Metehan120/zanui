//! Storage-scoped singleflight locks. Registry locks cover bookkeeping only,
//! never the work performed by a request owner.

use std::sync::{Arc, Weak};

use tokio::sync::{Mutex, OwnedMutexGuard};
use whirlwind::ShardMap;

pub struct RequestCoordinator {
    requests: ShardMap<String, Weak<Mutex<()>>>,
    insertions: Mutex<Vec<(String, Weak<Mutex<()>>)>>,
}

impl Default for RequestCoordinator {
    fn default() -> Self {
        Self {
            requests: ShardMap::new(),
            insertions: Mutex::new(Vec::new()),
        }
    }
}

impl RequestCoordinator {
    /// Serializes work for this exact key without blocking unrelated requests.
    /// The returned guard also keeps its registry lock alive while waiting or
    /// after being transferred to a blocking cache write.
    pub async fn lock(&self, key: &str) -> OwnedMutexGuard<()> {
        self.request(key).await.lock_owned().await
    }

    async fn request(&self, key: &str) -> Arc<Mutex<()>> {
        let key = key.to_owned();
        if let Some(request) = self
            .requests
            .get(&key)
            .await
            .and_then(|entry| entry.value().upgrade())
        {
            return request;
        }

        // ShardMap has no atomic entry API. Recheck under the insertion gate
        // so simultaneous misses (including expired entries) share one mutex.
        let mut tracked = self.insertions.lock().await;
        if let Some(request) = self
            .requests
            .get(&key)
            .await
            .and_then(|entry| entry.value().upgrade())
        {
            return request;
        }

        if tracked.len() >= 64 {
            let mut index = 0;
            while index < tracked.len() {
                if tracked[index].1.strong_count() == 0 {
                    self.requests.remove(&tracked[index].0).await;
                    // Only stop tracking after removal completes. Cancellation
                    // at either map await must not leave an untracked entry.
                    tracked.swap_remove(index);
                } else {
                    index += 1;
                }
            }
        }

        let request = Arc::new(Mutex::new(()));
        let weak = Arc::downgrade(&request);
        if let Some((_, tracked_request)) = tracked.iter_mut().find(|(name, _)| name == &key) {
            *tracked_request = weak.clone();
        } else {
            tracked.push((key.clone(), weak.clone()));
        }
        self.requests.insert(key, weak).await;
        request
    }
}
