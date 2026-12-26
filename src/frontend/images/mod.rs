use std::{
    collections::HashMap,
    num::NonZero,
    sync::{Arc, LazyLock},
    thread,
    time::{Duration, Instant},
};

use eframe::egui::{self, TextureHandle, Vec2};
use linked_hash_map::LinkedHashMap;
use tokio::{runtime::Runtime, sync::Semaphore, task::AbortHandle};
use zanui::backend::cache::ImageType;

use super::decode_pool::CAPACITY as DECODE_CAPACITY;

mod decode;
mod paint;
mod request;
mod residency;

pub(super) use decode::{decode as decode_local_art, into_color_image};

const STALE_RETRY_DELAY: Duration = Duration::from_secs(60);
static REQUEST_CAPACITY: LazyLock<usize> = LazyLock::new(|| {
    thread::available_parallelism()
        .unwrap_or(NonZero::new(8).unwrap())
        .get()
});

static COMPLETION_CAPACITY: LazyLock<usize> = LazyLock::new(|| {
    thread::available_parallelism()
        .unwrap_or(NonZero::new(8).unwrap())
        .get()
});

fn artwork_url(source: &ImageType) -> Option<&str> {
    match source {
        ImageType::CachedImage(url) | ImageType::ImageUrl(url) => Some(url),
        ImageType::Missing => None,
    }
}

struct LoadedImage {
    key: String,
    result: Result<(Option<egui::ColorImage>, Instant), String>,
    finished: bool,
    completed_at: Instant,
    request_id: u64,
    target: u32,
    source_edge: u32,
}

#[derive(Default)]
struct Entry {
    texture: Option<TextureHandle>,
    error: Option<String>,
    refresh_at: Option<Instant>,
    loading: bool,
    request_id: u64,
    attempted_target: u32,
    source_edge: u32,
    last_visible: Option<u64>,
    visible_order: u64,
    unpainted_upload: bool,
    fade_started: Option<f64>,
}

pub struct Images {
    runtime: Arc<Runtime>,
    request_slots: Arc<Semaphore>,
    decode_slots: Arc<Semaphore>,
    entries: LinkedHashMap<String, Entry>,
    tasks: HashMap<String, AbortHandle>,
    paused: bool,
    sender: tokio::sync::mpsc::Sender<LoadedImage>,
    receiver: tokio::sync::mpsc::Receiver<LoadedImage>,
    next_request: u64,
    visible_order: u64,
    viewport_size: Option<Vec2>,
    resize_settle_at: Option<Instant>,
    error_notice_pending: bool,
    last_error_notice: Option<Instant>,
    // Replacements/clear can happen after painting. Keep those handles alive
    // until a later egui frame, not merely until finish_frame.
    retired: Vec<(u64, TextureHandle)>,
}

impl Images {
    pub fn new(runtime: Arc<Runtime>) -> Self {
        let (sender, receiver) = tokio::sync::mpsc::channel(*COMPLETION_CAPACITY);
        Self {
            runtime,
            request_slots: Arc::new(Semaphore::new(*REQUEST_CAPACITY)),
            decode_slots: Arc::new(Semaphore::new(*DECODE_CAPACITY)),
            entries: LinkedHashMap::new(),
            tasks: HashMap::new(),
            paused: false,
            sender,
            receiver,
            next_request: 0,
            visible_order: 0,
            viewport_size: None,
            resize_settle_at: None,
            error_notice_pending: false,
            last_error_notice: None,
            retired: Vec::new(),
        }
    }

    #[cfg(test)]
    pub fn clear(&mut self) {
        for (_, task) in self.tasks.drain() {
            task.abort();
        }
        for (_, entry) in self.entries.drain() {
            if let (Some(frame), Some(texture)) = (entry.last_visible, entry.texture) {
                self.retired.push((frame, texture));
            }
        }
        // Old tasks may finish decoding after cancellation. Their old receiver
        // is discarded so those results cannot restore cleared textures.
        let (sender, receiver) = tokio::sync::mpsc::channel(*COMPLETION_CAPACITY);
        self.sender = sender;
        self.receiver = receiver;
    }

    /// Cancel pending artwork work without discarding already displayed textures.
    pub fn cancel_pending(&mut self) {
        for (_, task) in self.tasks.drain() {
            task.abort();
        }
        for (_, entry) in self.entries.iter_mut() {
            entry.loading = false;
        }
        let (sender, receiver) = tokio::sync::mpsc::channel(*COMPLETION_CAPACITY);
        self.sender = sender;
        self.receiver = receiver;
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }
}

impl Drop for Images {
    fn drop(&mut self) {
        for task in self.tasks.values() {
            task.abort();
        }
    }
}

#[cfg(test)]
mod tests;
