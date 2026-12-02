//! Opt-in API/cache wall-time measurements, not per-frame CPU or GPU time.
//! Overlapping operations are measured individually, never summed as frame work.
//!
//! In-flight counts are live instrumented spans, NOT unique requests or threads.
//! Nested spans count independently (e.g. API -> transport -> cache), including
//! nesting within a category. Total is the sum of the displayed category snapshot.
//! No URLs, tokens, user data or dynamic labels are retained. Work started while
//! disabled is not retroactively counted. Blocking work keeps its own guard even
//! if its async caller is cancelled; executor queue time is not counted by it.
//!
//! Coverage: metadata API/cache entry points; community staff, characters,
//! authenticated viewer/list/save and refreshes; studio and watching requests;
//! shared transport (including limiter/retry waits); artwork byte loads and the
//! frontend request/decode pipeline; memory/disk cache reads, writes, clears,
//! initialization, limits and disk statistics; settings/library/account stores
//! (including keyring work), library JSON import/export and backup file I/O.
//! Blocking cache scopes include JSON serialization/deserialization.
//!
//! Not a universal function-call tracer: trivial constructors/accessors, in-memory
//! library edits, UI painting/texture reuse/uploads, GPU work, file-dialog waits,
//! and unrelated frontend file operations are not individually instrumented.
//! Fast synchronous spans can start and finish between render-loop snapshots.
//! Span counts do not add latency samples: the legacy API/cache latency and
//! confirmed-fresh-hit series retain their original meaning.

use std::{
    future::Future,
    sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Metrics {
    // Odd generations enable profiling. Transitions invalidate in-flight samples.
    generation: AtomicU64,
    // Zero means no completed operation; other values encode nanoseconds + 1.
    last_nanos: AtomicU64,
    completed: AtomicU64,
    active: [AtomicUsize; 4],
}

impl Metrics {
    const fn new() -> Self {
        Self {
            generation: AtomicU64::new(0),
            last_nanos: AtomicU64::new(0),
            completed: AtomicU64::new(0),
            active: [const { AtomicUsize::new(0) }; 4],
        }
    }

    fn set_enabled(&self, enabled: bool) {
        let _ = self.generation.try_update(Relaxed, Relaxed, |generation| {
            ((generation & 1 != 0) != enabled).then(|| generation.wrapping_add(1))
        });
    }

    fn start(&self) -> Option<Running<'_>> {
        let generation = self.generation.load(Relaxed);
        (generation & 1 != 0).then(|| Running {
            metrics: self,
            generation,
            started: Instant::now(),
        })
    }

    fn hit_timer(&self) -> HitTimer<'_> {
        HitTimer(self.start())
    }

    fn span(&self, category: Category) -> Span<'_> {
        let counter = (self.generation.load(Relaxed) & 1 != 0).then(|| {
            let counter = &self.active[category as usize];
            counter.fetch_add(1, Relaxed);
            counter
        });
        Span(counter)
    }

    async fn measure<F: Future>(&self, future: F) -> F::Output {
        self.measure_in(Category::Api, future).await
    }

    async fn measure_in<F: Future>(&self, category: Category, future: F) -> F::Output {
        let Some(running) = self.start() else {
            return future.await;
        };
        let _active = self.span(category);
        let result = future.await;
        running.finish();
        result
    }

    fn record(&self, elapsed: Duration) {
        let nanos = elapsed.as_nanos().min(u128::from(u64::MAX - 1)) as u64;
        self.last_nanos.store(nanos + 1, Relaxed);
        self.completed.fetch_add(1, Relaxed);
    }

    fn snapshot(&self) -> Snapshot {
        let categories = self.active.each_ref().map(|counter| counter.load(Relaxed));
        Snapshot {
            completed: self.completed.load(Relaxed),
            last: self
                .last_nanos
                .load(Relaxed)
                .checked_sub(1)
                .map(Duration::from_nanos),
            active: categories.iter().sum(),
            categories,
        }
    }
}

struct Running<'a> {
    metrics: &'a Metrics,
    generation: u64,
    started: Instant,
}

impl Running<'_> {
    fn finish(self) {
        if self.metrics.generation.load(Relaxed) == self.generation {
            self.metrics.record(self.started.elapsed());
        }
    }
}

static METRICS: Metrics = Metrics::new();
static CACHE_HITS: Metrics = Metrics::new();

/// Fixed, privacy-safe categories shared by synchronous and asynchronous work.
#[derive(Clone, Copy, Debug)]
#[repr(usize)]
pub enum Category {
    Image,
    Api,
    Cache,
    Persistence,
}

impl Category {
    pub const ALL: [Self; 4] = [Self::Image, Self::Api, Self::Cache, Self::Persistence];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Image => "Images (fetch/decode)",
            Self::Api => "API / staff / auth",
            Self::Cache => "Cache (read/write/clear/stats)",
            Self::Persistence => "Persistence (settings/library/account)",
        }
    }
}

/// Drop balances success, error, unwinding and async cancellation. No clock reads.
#[must_use]
pub struct Span<'a>(Option<&'a AtomicUsize>);

impl Drop for Span<'_> {
    fn drop(&mut self) {
        if let Some(counter) = self.0 {
            counter.fetch_sub(1, Relaxed);
        }
    }
}

pub fn span(category: Category) -> Span<'static> {
    METRICS.span(category)
}

pub struct Snapshot {
    pub last: Option<Duration>,
    pub completed: u64,
    /// Sum of live category spans, including spans started before disabling.
    /// Nested spans are counted independently, not deduplicated into requests.
    pub active: usize,
    /// Indexed by Category. Independent relaxed atomic observations, not a
    /// transactionally consistent view of simultaneously changing workers.
    pub categories: [usize; 4],
}

/// Enables both profilers. Disabled calls only check the flag: no clock reads or
/// counter writes. Already-profiled operations still release their active guard.
/// Completed samples are retained across toggles; no averages are accumulated.
pub fn set_enabled(enabled: bool) {
    METRICS.set_enabled(enabled);
    CACHE_HITS.set_enabled(enabled);
}

/// Measures successful and failed API operations while enabled. Cancellation releases
/// the active count without publishing a sample. Includes all await time.
pub(crate) async fn measure<F: Future>(future: F) -> F::Output {
    METRICS.measure(future).await
}

/// Cache-only API previews retain the legacy latency series, but are categorized
/// as cache work rather than network/API activity.
pub(crate) async fn measure_cache<F: Future>(future: F) -> F::Output {
    METRICS.measure_in(Category::Cache, future).await
}

/// Only explicitly confirmed fresh hits publish a sample. Dropping the timer on
/// a miss/error excludes network fetches and stale fallbacks. Activity is tracked
/// by the surrounding cache operation/worker spans, independently of hit status.
pub(crate) struct HitTimer<'a>(Option<Running<'a>>);

impl HitTimer<'_> {
    pub(crate) fn hit(self) {
        if let Some(running) = self.0 {
            running.finish();
        }
    }
}

pub(crate) fn cache_lookup() -> HitTimer<'static> {
    CACHE_HITS.hit_timer()
}

/// Fresh metadata, character JSON and artwork-byte cache hits. Includes copying
/// and deserialization, but not image decoding, GPU texture reuse or network I/O.
pub fn cache_snapshot() -> Snapshot {
    CACHE_HITS.snapshot()
}

/// Independent atomic observations; no synchronization with the render loop.
pub fn snapshot() -> Snapshot {
    METRICS.snapshot()
}
