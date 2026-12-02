use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use eframe::egui::{self, Vec2};
use tokio::sync::Semaphore;
use zanui::backend::cache::{
    image::IMAGE_CACHE,
    storage::{CACHE_TTL, now},
};

use super::super::request_timeout;
use super::{Entry, Images, LoadedImage, STALE_RETRY_DELAY, decode::decode_with_permit};

const RESIZE_SETTLE_DELAY: Duration = Duration::from_millis(150);

impl Images {
    pub(super) fn observe_viewport(&mut self, size: Vec2, now: Instant) {
        if self.viewport_size.is_some_and(|previous| previous != size) {
            self.resize_settle_at = Some(now + RESIZE_SETTLE_DELAY);
        }
        self.viewport_size = Some(size);
    }

    pub(super) fn request_if_needed(
        &mut self,
        ctx: &egui::Context,
        url: &str,
        target: u32,
        now: Instant,
    ) {
        if self.paused {
            return;
        }
        if let Some(entry) = self.entries.get(url)
            && !entry.needs_refresh(now)
        {
            if !entry.needs_upgrade(target) {
                return;
            }
            // Keep painting the resident texture until viewport resizing settles.
            if let Some(deadline) = self.resize_settle_at.filter(|deadline| now < *deadline) {
                ctx.request_repaint_after(deadline - now);
                return;
            }
        }
        self.request(ctx.clone(), url.to_owned(), target);
    }

    fn request(&mut self, ctx: egui::Context, key: String, target: u32) {
        self.next_request += 1;
        let request_id = self.next_request;
        let entry = self.entries.entry(key.clone()).or_default();
        let target = target.max(entry.attempted_target);
        let preview = entry.texture.is_none() || entry.needs_upgrade(target);
        entry.loading = true;
        entry.request_id = request_id;
        entry.attempted_target = target;
        let sender = self.sender.clone();
        let request_slots = Arc::clone(&self.request_slots);
        let decode_slots = Arc::clone(&self.decode_slots);
        let url = key.clone();
        let task = self.runtime.spawn(async move {
            run_image_request(
                async {
                    IMAGE_CACHE
                        .cached_with_timestamp(&url)
                        .await
                        .map_err(|e| e.to_string())
                },
                async {
                    IMAGE_CACHE
                        .load_with_timestamp(&url)
                        .await
                        .map_err(|e| e.to_string())
                },
                sender,
                request_slots,
                decode_slots,
                ctx,
                preview,
                LoadedImage {
                    key: url.clone(),
                    result: Err("No image".into()),
                    finished: false,
                    completed_at: Instant::now(),
                    request_id,
                    target,
                    source_edge: 0,
                },
            )
            .await;
        });
        self.tasks.insert(key, task.abort_handle());
    }
}

impl Entry {
    pub(super) fn needs_refresh(&self, now: Instant) -> bool {
        !self.loading && self.refresh_at.is_none_or(|deadline| now >= deadline)
    }

    pub(super) fn needs_upgrade(&self, target: u32) -> bool {
        !self.loading
            && self.texture.is_some()
            && target > self.attempted_target
            && self.source_edge > self.attempted_target
    }
}

type ImageBytes = (Vec<u8>, u64);

pub(super) async fn run_image_request(
    cached: impl std::future::Future<Output = Result<Option<ImageBytes>, String>>,
    fresh: impl std::future::Future<Output = Result<ImageBytes, String>>,
    sender: tokio::sync::mpsc::Sender<LoadedImage>,
    request_slots: Arc<Semaphore>,
    decode_slots: Arc<Semaphore>,
    ctx: egui::Context,
    preview: bool,
    message: LoadedImage,
) {
    let _activity = zanui::backend::timing::span(zanui::backend::timing::Category::Image);
    let completion = sender.clone();
    let repaint = ctx.clone();
    let failure = LoadedImage {
        key: message.key.clone(),
        result: Err(String::new()),
        finished: true,
        completed_at: Instant::now(),
        request_id: message.request_id,
        target: message.target,
        source_edge: message.source_edge,
    };
    let result = request_timeout::run(async move {
        run_image_request_inner(
            cached,
            fresh,
            sender,
            request_slots,
            decode_slots,
            ctx,
            preview,
            message,
        )
        .await;
        Ok::<(), String>(())
    })
    .await;
    if let Err(error) = result {
        let mut failure = failure;
        failure.result = Err(error);
        failure.completed_at = Instant::now();
        repaint.request_repaint();
        let _ = completion.send(failure).await;
        repaint.request_repaint();
    }
}

async fn run_image_request_inner(
    cached: impl std::future::Future<Output = Result<Option<ImageBytes>, String>>,
    fresh: impl std::future::Future<Output = Result<ImageBytes, String>>,
    sender: tokio::sync::mpsc::Sender<LoadedImage>,
    request_slots: Arc<Semaphore>,
    decode_slots: Arc<Semaphore>,
    ctx: egui::Context,
    preview: bool,
    mut message: LoadedImage,
) {
    // Bound fetched buffers and decoded results waiting on completion sends,
    // without occupying CPU decode slots during cache/network waits.
    let Ok(_request_permit) = request_slots.acquire_owned().await else {
        return;
    };
    let mut delivered = None;
    if preview && let Ok(Some((bytes, fetched_at))) = cached.await {
        let fresh = artwork_is_fresh(fetched_at, now());
        let refresh_at = refresh_deadline(fetched_at, now(), Instant::now());
        // Share the Vec itself so decoding and byte-equality deduplication keep
        // the original allocation, without copying it into an Arc slice.
        let bytes = Arc::new(bytes);
        if let Ok((pixels, edge)) = decode_with_permit(
            Arc::clone(&bytes),
            message.target,
            Arc::clone(&decode_slots),
        )
        .await
        {
            delivered = Some(bytes);
            message.source_edge = edge;
            let preview = LoadedImage {
                key: message.key.clone(),
                result: Ok((Some(pixels), refresh_at)),
                finished: fresh,
                completed_at: Instant::now(),
                request_id: message.request_id,
                target: message.target,
                source_edge: edge,
            };
            if sender.send(preview).await.is_err() {
                return;
            }
            ctx.request_repaint();
            if fresh {
                return;
            }
        }
    }
    message.result = async {
        let (bytes, fetched_at) = fresh.await?;
        // Backend stale fallback means revalidation failed. Do not decode the
        // same preview again or give those bytes a new fetch timestamp.
        if !artwork_is_fresh(fetched_at, now()) {
            return Err("Artwork refresh failed; retaining cached image".into());
        }
        let refresh_at = refresh_deadline(fetched_at, now(), Instant::now());
        if delivered
            .as_ref()
            .is_some_and(|preview| preview.as_slice() == bytes.as_slice())
        {
            return Ok((None, refresh_at));
        }
        let (pixels, edge) =
            decode_with_permit(Arc::new(bytes), message.target, decode_slots).await?;
        message.source_edge = edge;
        Ok((Some(pixels), refresh_at))
    }
    .await;
    message.finished = true;
    message.completed_at = Instant::now();
    let _ = sender.send(message).await;
    ctx.request_repaint();
}

fn artwork_is_fresh(fetched_at: u64, unix_now: u64) -> bool {
    unix_now
        .checked_sub(fetched_at)
        .is_some_and(|age| age < CACHE_TTL.as_secs())
}

pub(super) fn refresh_deadline(fetched_at: u64, unix_now: u64, now: Instant) -> Instant {
    let delay = match unix_now.checked_sub(fetched_at) {
        Some(age) if age < CACHE_TTL.as_secs() => CACHE_TTL - Duration::from_secs(age),
        // Failed refreshes may return stale bytes. Back off instead of retrying
        // every frame; future timestamps are also stale according to storage.
        _ => STALE_RETRY_DELAY,
    };
    now + delay
}
