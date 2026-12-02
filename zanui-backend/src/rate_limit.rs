//! HTTP-attempt pacing for AniList. Cache lookups belong before client calls.
//!
//! [`client`] shares one production transport and limiter across all callers.
//! Explicitly constructed transports only share limits when given the same
//! [`Arc<RateLimiter>`]. The client's default retry policy is left unchanged.

use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anilist_moe::{
    AniListClient, AniListError,
    transport::{HttpRequest, HttpResponse, ReqwestTransport, Transport},
};
use tokio::{
    sync::{Mutex, Notify},
    time::{Instant, sleep_until},
};

pub const DEFAULT_REQUEST_INTERVAL: Duration = Duration::from_millis(667);
pub const MIN_REQUEST_INTERVAL: Duration = Duration::ZERO;
pub const MAX_REQUEST_INTERVAL: Duration = Duration::from_secs(10);
const FALLBACK_COOLDOWN: Duration = Duration::from_secs(60);

static DEFAULT_TRANSPORT: LazyLock<RateLimitedTransport> = LazyLock::new(|| {
    RateLimitedTransport::new(
        Arc::new(ReqwestTransport::new()),
        Arc::new(RateLimiter::new(DEFAULT_REQUEST_INTERVAL)),
    )
});

/// Builds a production client sharing the global, configurable request limiter.
///
/// Every HTTP attempt, including any retries enabled by the caller, is paced.
/// The first attempt can start immediately; 667 ms spacing targets 90 requests/minute.
/// Existing clients observe changes from [`set_request_interval`].
/// The crate's default [`anilist_moe::utils::RetryConfig`] is retained.
#[must_use]
pub fn client() -> AniListClient {
    AniListClient::builder()
        .transport(DEFAULT_TRANSPORT.clone())
        .build()
        .expect("building with an existing transport cannot fail")
}

/// Current pacing shared by public queries, authenticated requests and retries.
#[must_use]
pub fn request_interval() -> Duration {
    DEFAULT_TRANSPORT.limiter.interval()
}

/// Changes live pacing for this process, clamped to the Settings range.
/// Server-specified cooldowns are independent and cannot be shortened here.
pub fn set_request_interval(interval: Duration) -> Duration {
    let interval = interval.clamp(MIN_REQUEST_INTERVAL, MAX_REQUEST_INTERVAL);
    DEFAULT_TRANSPORT.limiter.set_interval(interval);
    interval
}

/// A shared, cancellation-safe gate enforcing a minimum interval between starts.
///
/// Waiting callers do not reserve future slots. Each caller rechecks the shared
/// deadline after waking, so cooldown extensions also apply to existing waiters.
/// There is no accumulated burst allowance after an idle period.
#[derive(Debug)]
pub struct RateLimiter {
    // Keep synchronous settings and cooldown updates independent of admission waits.
    interval_nanos: AtomicU64,
    epoch: Instant,
    last_started: Mutex<Option<u64>>,
    cooldown_until: AtomicU64,
    changed: Notify,
}

impl RateLimiter {
    /// Creates an independent limiter whose first acquisition is immediate.
    #[must_use]
    pub fn new(interval: Duration) -> Self {
        Self {
            interval_nanos: AtomicU64::new(interval.as_nanos().min(u128::from(u64::MAX)) as u64),
            epoch: Instant::now(),
            last_started: Mutex::new(None),
            cooldown_until: AtomicU64::new(0),
            changed: Notify::new(),
        }
    }

    #[must_use]
    pub fn interval(&self) -> Duration {
        Duration::from_nanos(self.interval_nanos.load(Ordering::Relaxed))
    }

    /// Update queued attempts too, without resetting the server cooldown.
    pub fn set_interval(&self, interval: Duration) {
        self.interval_nanos.store(
            interval.as_nanos().min(u128::from(u64::MAX)) as u64,
            Ordering::Relaxed,
        );
        self.changed.notify_waiters();
    }

    /// Waits for permission to start one HTTP attempt.
    pub async fn acquire(&self) {
        // Only the admission holder sleeps; queued callers do not form a wakeup herd.
        // Dropping this future releases the lock without reserving a future start.
        let mut last_started = self.last_started.lock().await;
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            let now = self.timestamp(Instant::now());
            let interval = self.interval_nanos.load(Ordering::Relaxed);
            let deadline = last_started
                .map_or(0, |last| last.saturating_add(interval))
                .max(self.cooldown_until.load(Ordering::Relaxed));
            if now >= deadline {
                // Cooldowns can extend independently of the admission lock.
                // Commit only after rechecking, and release the lock before HTTP.
                if now >= self.cooldown_until.load(Ordering::Relaxed) {
                    *last_started = Some(now);
                    return;
                }
                continue;
            }
            let deadline = self.epoch + Duration::from_nanos(deadline);
            tokio::select! {
                _ = sleep_until(deadline) => {},
                _ = changed => {},
            }
        }
    }

    /// Extends the shared cooldown to a Tokio monotonic deadline.
    ///
    /// Earlier deadlines never shorten an existing pause. Attempts that have
    /// already acquired permission are not cancelled or delayed retroactively.
    pub fn pause_until(&self, deadline: Instant) {
        self.cooldown_until
            .fetch_max(self.timestamp(deadline), Ordering::Relaxed);
        self.changed.notify_waiters();
    }

    fn timestamp(&self, instant: Instant) -> u64 {
        instant
            .saturating_duration_since(self.epoch)
            .as_nanos()
            .min(u128::from(u64::MAX - 1)) as u64
    }
}

/// Paces the actual HTTP attempts made through an arbitrary inner transport.
#[derive(Clone, Debug)]
pub struct RateLimitedTransport {
    inner: Arc<dyn Transport>,
    limiter: Arc<RateLimiter>,
}

impl RateLimitedTransport {
    #[must_use]
    pub fn new(inner: Arc<dyn Transport>, limiter: Arc<RateLimiter>) -> Self {
        Self { inner, limiter }
    }
}

impl Transport for RateLimitedTransport {
    fn execute(
        &self,
        request: HttpRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HttpResponse, AniListError>> + Send + '_>> {
        Box::pin(async move {
            let _activity = super::timing::span(super::timing::Category::Api);
            self.limiter.acquire().await;
            let response = self.inner.execute(request).await?;
            if let Some(deadline) = cooldown_deadline(&response, Instant::now(), SystemTime::now())
            {
                self.limiter.pause_until(deadline);
            }
            Ok(response)
        })
    }
}

// Convert wall-clock reset times once, then schedule entirely on the monotonic clock.
// Retry-After supports delta-seconds; HTTP-date values are not parsed.
fn cooldown_deadline(
    response: &HttpResponse,
    now: Instant,
    wall_now: SystemTime,
) -> Option<Instant> {
    let seconds = |name| {
        response
            .header_value(name)
            .and_then(|value| value.trim().parse::<u64>().ok())
    };
    if response.status != 429 && seconds("X-RateLimit-Remaining") != Some(0) {
        return None;
    }

    let retry_after = seconds("Retry-After").map(Duration::from_secs);
    let reset_after = seconds("X-RateLimit-Reset")
        .and_then(|seconds| UNIX_EPOCH.checked_add(Duration::from_secs(seconds)))
        .map(|reset| reset.duration_since(wall_now).unwrap_or_default());

    // Honor both hints, never shorten another request's cooldown, and ignore
    // unrepresentable header values rather than overflowing the clock.
    Some(
        [retry_after, reset_after]
            .into_iter()
            .flatten()
            .filter_map(|delay| now.checked_add(delay))
            .max()
            .unwrap_or(now + FALLBACK_COOLDOWN),
    )
}
