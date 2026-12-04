//! Manga reader for local chapters and installed providers. The parent calls `show` each frame.

mod chapters;
mod decode;
mod online;
mod prefetch;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use crate::frontend::i18n::tr;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Bound::{Excluded, Unbounded},
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use eframe::egui;

use zanui::backend::{
    cache::AnimePage,
    chapters::{ChapterCollection, ChapterDiscovery, ChapterStore},
    local_manga::{LocalManga, SourceKind},
};

pub(super) use online::all_ages_toggle;
pub(super) use prefetch::download_ahead_toggle;

use self::{
    chapters::{PickResult, ReaderWork},
    decode::DecodeResult,
    online::{Online, Selection},
    settings::{OnlineResume, SettingsPatch, read_settings, settings_path},
};

const SAVE_DELAY: Duration = Duration::from_millis(500);

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize,
)]
enum Fit {
    Width,
    Page,
    #[default]
    Zoom,
}

struct FailedProgress {
    expected: LocalManga,
    page: usize,
    error: String,
}

#[derive(Clone, Copy)]
struct WebLayout {
    viewport: egui::Vec2,
    pixels_per_point: f32,
    fit: Fit,
    zoom: f32,
    top_page: usize,
    top_inset: f32,
    offset: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ResumePoint {
    pub(super) media_id: u32,
    pub(super) chapter: u32,
    /// Zero-based saved page index.
    pub(super) page: usize,
}

pub(super) struct Reader {
    manual: bool,
    visible: bool,
    id: Option<i32>,
    title: String,
    collection: ChapterCollection,
    online: Option<Online>,
    remote_chapter: Option<Selection>,
    remote_decode: Option<tokio::task::JoinHandle<()>>,
    prefetch: prefetch::Prefetch,
    online_positions: BTreeMap<String, usize>,
    online_resume: BTreeMap<i32, OnlineResume>,
    chapter: Option<u32>,
    page: usize,
    jump_page: Option<usize>,
    fit: Fit,
    zoom: f32,
    rtl: bool,
    chapter_input: String,
    chapter_jump_input: String,
    discovery: Option<ChapterDiscovery>,
    confirm_replace: Option<(u32, SourceKind, PathBuf, LocalManga)>,
    confirm_remove: Option<u32>,
    message: Option<String>,
    error: Option<String>,
    settings_path: Option<PathBuf>,
    settings_dirty: SettingsPatch,
    settings_error: Option<String>,
    settings_save_at: Option<Instant>,
    generation: u64,
    pending: bool,
    decode: Option<mpsc::Receiver<DecodeResult>>,
    picker: Option<mpsc::Receiver<PickResult>>,
    work: Option<ReaderWork>,
    deferred_open: Option<AnimePage>,
    picker_runtime: Option<tokio::runtime::Handle>,
    texture: Option<egui::TextureHandle>,
    page_name: String,
    webtoon: bool,
    fullscreen: bool,
    fullscreen_restore: Option<bool>,
    fullscreen_controls: bool,
    fullscreen_warning: Option<String>,
    failed_progress: BTreeMap<(i32, u32), FailedProgress>,
    web_layout: Option<WebLayout>,
    web_adjust: f32,
    web_cache: BTreeMap<usize, (egui::TextureHandle, String)>,
    web_sizes: BTreeMap<usize, egui::Vec2>,
    web_decode: Option<(usize, u64, mpsc::Receiver<DecodeResult>)>,
    web_wanted: Option<usize>,
    web_failed: BTreeSet<usize>,
    web_jump: bool,
    progress_at: Option<Instant>,
    last_reading_activity: Option<(u32, u32, bool)>,
    reading_activity_pending: bool,
    resume_points: Vec<ResumePoint>,
    resume_dirty: bool,
    resume_worker: Option<mpsc::Receiver<Result<Vec<ResumePoint>, String>>>,
}

impl Default for Reader {
    fn default() -> Self {
        Self {
            manual: false,
            visible: false,
            id: None,
            title: String::new(),
            collection: ChapterCollection::default(),
            online: None,
            remote_chapter: None,
            remote_decode: None,
            prefetch: prefetch::Prefetch::default(),
            online_positions: BTreeMap::new(),
            online_resume: BTreeMap::new(),
            chapter: None,
            page: 0,
            jump_page: None,
            fit: Fit::default(),
            zoom: 1.0,
            rtl: true,
            chapter_input: String::new(),
            chapter_jump_input: String::new(),
            discovery: None,
            confirm_replace: None,
            confirm_remove: None,
            message: None,
            error: None,
            settings_path: None,
            settings_dirty: SettingsPatch::default(),
            settings_error: None,
            settings_save_at: None,
            generation: 0,
            pending: false,
            decode: None,
            picker: None,
            work: None,
            deferred_open: None,
            picker_runtime: None,
            texture: None,
            page_name: String::new(),
            webtoon: false,
            fullscreen: false,
            fullscreen_restore: None,
            fullscreen_controls: true,
            fullscreen_warning: None,
            failed_progress: BTreeMap::new(),
            web_layout: None,
            web_adjust: 0.0,
            web_cache: BTreeMap::new(),
            web_sizes: BTreeMap::new(),
            web_decode: None,
            web_wanted: None,
            web_failed: BTreeSet::new(),
            web_jump: false,
            progress_at: None,
            last_reading_activity: None,
            reading_activity_pending: false,
            resume_points: Vec::new(),
            resume_dirty: true,
            resume_worker: None,
        }
    }
}

impl Reader {
    pub(super) fn new(runtime: tokio::runtime::Handle) -> Self {
        let mut reader = Self::default();
        reader.picker_runtime = Some(runtime);
        reader
    }

    pub(super) fn new_manual(runtime: tokio::runtime::Handle) -> Self {
        let mut reader = Self::new(runtime);
        reader.manual = true;
        reader
    }

    /// Allows the parent to suppress global shortcuts while the reader is visible.
    pub(super) fn is_open(&self) -> bool {
        self.visible
    }

    /// One saved position per manga with local chapter associations, in media ID order.
    /// Returns the last available snapshot (initially empty) while a refresh is in flight.
    pub(super) fn resume_points(&mut self, ctx: &egui::Context) -> &[ResumePoint] {
        if let Some(worker) = &self.resume_worker {
            match worker.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return &self.resume_points,
                Ok(Ok(points)) if !self.resume_dirty => self.resume_points = points,
                _ => {}
            }
            self.resume_worker = None;
        }
        if self.resume_dirty {
            self.resume_dirty = false;
            let pending = self.settings_dirty.last_chapters.clone();
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            if thread::Builder::new()
                .name("reader-resume".into())
                .spawn(move || {
                    let points =
                        ChapterStore::open().and_then(|store| load_resume_points(&store, &pending));
                    let _ = tx.send(points);
                    ctx.request_repaint();
                })
                .is_ok()
            {
                self.resume_worker = Some(rx);
            }
        }
        &self.resume_points
    }

    fn start_session(&mut self, page: &AnimePage) {
        self.prefetch.reset();
        self.invalidate();
        self.flush_settings();
        self.visible = true;
        self.online = None;
        self.remote_chapter = None;
        self.id = None;
        self.title = page.title.clone();
        self.collection = ChapterCollection::default();
        self.chapter = None;
        self.page = 0;
        self.discovery = None;
        self.confirm_replace = None;
        self.confirm_remove = None;
        self.chapter_input.clear();
        self.chapter_jump_input.clear();
        self.last_reading_activity = None;
        self.reading_activity_pending = false;
        self.message = None;
        self.error = None;
        self.deferred_open = None;
    }

    pub(super) fn open(&mut self, page: &AnimePage) {
        self.start_session(page);
        if self.work.is_some() {
            self.deferred_open = Some(page.clone());
            return;
        }
        let id = match chapter_key(page.id, self.manual) {
            Ok(id) if id > 0 => id,
            _ => {
                self.error = Some(tr!(invalid_manga_id_local_chapters_require_a).into());
                return;
            }
        };
        self.id = Some(id);
        let remembered = self.load_settings(id);
        let total = page.chapters.and_then(|n| u32::try_from(n).ok());
        let result = chapter_store(self.manual).and_then(|store| {
            store
                .update(|collection| collection.register(id, &page.title, total))
                .map_err(|e| e.to_string())?;
            store.load()
        });
        match result {
            Ok(collection) => {
                self.collection = collection;
                if let Some(chapter) = choose_chapter(self.manga(), remembered) {
                    self.select_chapter(chapter);
                }
            }
            Err(e) => self.error = Some(format!("Could not open chapter store: {e}")),
        }
    }

    pub(super) fn open_online(&mut self, page: &AnimePage, ctx: &egui::Context) {
        self.start_session(page);
        let Some(runtime) = self.picker_runtime.clone() else {
            return;
        };
        if let Ok(id) = i32::try_from(page.id)
            && id > 0
        {
            self.id = Some(id);
            self.load_settings(id);
        }
        let resume = self.id.and_then(|id| self.online_resume.get(&id)).cloned();
        self.online = Some(Online::new(page.title.clone(), runtime, ctx, resume));
    }

    fn poll_online(&mut self, ctx: &egui::Context) {
        let Some(online) = &mut self.online else {
            return;
        };
        let selection = online.poll(ctx);
        if online.take_reset() {
            self.prefetch.reset();
            self.invalidate();
            self.remote_chapter = None;
            self.chapter = None;
            self.page = 0;
            self.error = None;
        }
        if let Some(selection) = selection {
            self.show_remote_chapter(selection);
        }
    }

    fn show_remote_chapter(&mut self, selection: Selection) {
        self.prefetch.reset();
        self.invalidate();
        self.chapter = Some(selection.index);
        self.page = self
            .saved_online_page(
                &selection.provider_id,
                &selection.title_id,
                &selection.chapter_id,
            )
            .unwrap_or_default()
            .min(selection.pages.len() - 1);
        if let Some(id) = self.id
            && let Some(resume) = self
                .online
                .as_ref()
                .and_then(|online| online.resume_target(&selection))
        {
            self.remember_online_resume(id, resume);
        }
        self.remote_chapter = Some(selection);
        self.pending = true;
        self.error = None;
    }

    fn page_count(&self) -> Option<usize> {
        self.remote_chapter
            .as_ref()
            .map(|entry| entry.pages.len())
            .or_else(|| self.current().map(|entry| entry.page_count))
    }

    fn chapter_label(&self) -> Option<String> {
        let chapter = self.chapter?;
        if let Some(online) = &self.online {
            return online
                .chapters()
                .get(chapter as usize)
                .map(|entry| entry.label.clone());
        }
        Some(format!("Chapter {chapter}"))
    }

    fn chapter_target(&self, forward: bool) -> Option<u32> {
        let chapter = self.chapter?;
        if let Some(online) = &self.online {
            if online.busy() {
                return None;
            }
            let target = if forward {
                chapter.checked_add(1)?
            } else {
                chapter.checked_sub(1)?
            };
            return (target < online.chapters().len() as u32).then_some(target);
        }
        adjacent_chapter(&self.manga()?.chapters, chapter, forward)
    }

    fn open_chapter(&mut self, chapter: u32, ctx: &egui::Context) {
        if let Some(online) = &mut self.online {
            online.select(chapter, ctx);
            self.fullscreen_controls = true;
        } else {
            self.select_chapter(chapter);
        }
    }

    fn manga(&self) -> Option<&zanui::backend::chapters::ChapterManga> {
        self.collection.entries.get(&self.id?)
    }
    fn current(&self) -> Option<&LocalManga> {
        self.manga()?.chapters.get(&self.chapter?)
    }
    fn invalidate(&mut self) {
        self.flush_progress();
        if let Some(task) = self.remote_decode.take() {
            task.abort();
            self.decode = None;
            self.web_decode = None;
        }
        self.web_cache.clear();
        self.web_sizes.clear();
        self.web_layout = None;
        self.web_adjust = 0.0;
        self.web_wanted = None;
        self.web_failed.clear();
        self.web_jump = true;
        self.generation = self.generation.wrapping_add(1);
        self.pending = false;
        self.texture = None;
        self.page_name.clear();
        self.jump_page = None;
    }
    fn select_chapter(&mut self, chapter: u32) {
        let Some(entry) = self.manga().and_then(|m| m.chapters.get(&chapter)) else {
            return;
        };
        self.select_local_page(chapter, entry.page);
    }
    fn select_local_page(&mut self, chapter: u32, page: usize) {
        if self.chapter != Some(chapter) {
            self.remember_chapter(chapter);
        }
        self.invalidate();
        self.chapter = Some(chapter);
        self.page = page;
        self.chapter_input = chapter.to_string();
        self.pending = true;
        self.error = None;
    }
    fn note_reading(&mut self, finished: bool) {
        if self.manual || self.online.is_some() {
            return;
        }
        let (Some(id), Some(chapter)) = (self.id, self.chapter) else {
            return;
        };
        let id = id as u32;
        let finished = finished || self.last_reading_activity == Some((id, chapter, true));
        let activity = (id, chapter, finished);
        if self.last_reading_activity != Some(activity) {
            self.last_reading_activity = Some(activity);
            self.reading_activity_pending = true;
        }
    }

    pub(super) fn take_reading_activity(&mut self) -> Option<(u32, Option<u32>)> {
        if !std::mem::take(&mut self.reading_activity_pending) {
            return None;
        }
        self.last_reading_activity
            .map(|(id, chapter, finished)| (id, finished.then_some(chapter)))
    }

    fn can_navigate(&self, forward: bool) -> bool {
        self.navigation_target(forward).is_some()
    }
    fn navigation_target(&self, forward: bool) -> Option<(u32, usize)> {
        if self.online.is_some() {
            let chapter = self.chapter?;
            let page = if forward {
                self.page.checked_add(1)?
            } else {
                self.page.checked_sub(1)?
            };
            return (page < self.page_count()?).then_some((chapter, page));
        }
        page_step(&self.manga()?.chapters, self.chapter?, self.page, forward)
    }
    fn navigate(&mut self, forward: bool) {
        if self.work.is_none()
            && let Some((chapter, page)) = self.navigation_target(forward)
        {
            self.go_to_page(chapter, page);
        }
    }
    fn go_to_page(&mut self, chapter: u32, next: usize) {
        self.flush_progress();
        if self.online.is_some() {
            if self.chapter == Some(chapter)
                && self.page != next
                && self.page_count().is_some_and(|count| next < count)
            {
                self.invalidate();
                self.page = next;
                self.save_remote_position();
                self.pending = true;
                self.error = None;
            }
            return;
        }
        let Some(expected) = self.manga().and_then(|m| m.chapters.get(&chapter)).cloned() else {
            return;
        };
        if next >= expected.page_count || (self.chapter == Some(chapter) && self.page == next) {
            return;
        }
        let Some(id) = self.id else { return };
        if let Err(e) = chapter_store(self.manual)
            .and_then(|store| save_page(&store, id, chapter, &expected, next))
        {
            self.error = Some(format!(
                "Could not save page: {e}. Reload chapters before retrying."
            ));
            return;
        }
        self.record_saved_page(id, chapter, next);
        self.select_local_page(chapter, next);
    }

    fn toggle_webtoon(&mut self) {
        if self.work.is_some() {
            return;
        }
        self.invalidate();
        self.webtoon = !self.webtoon;
        self.remember_webtoon_mode();
        self.pending = true;
        self.error = None;
    }

    // Progress follows the page with the largest visible area, and is saved only
    // after scrolling settles. The association check remains in save_page.
    fn save_remote_position(&mut self) {
        if let Some(chapter) = &self.remote_chapter {
            let (provider, title, chapter) = (
                chapter.provider_id.clone(),
                chapter.title_id.clone(),
                chapter.chapter_id.clone(),
            );
            self.remember_online_page(&provider, &title, &chapter, self.page);
        }
    }

    fn flush_progress(&mut self) {
        if self.online.is_some() {
            if self.progress_at.take().is_some() {
                self.save_remote_position();
            }
            return;
        }
        let manual = self.manual;
        self.flush_progress_with(|id, chapter, expected, page| {
            chapter_store(manual).and_then(|store| save_page(&store, id, chapter, expected, page))
        });
    }

    fn flush_progress_with(
        &mut self,
        save: impl FnOnce(i32, u32, &LocalManga, usize) -> Result<(), String>,
    ) {
        if self.progress_at.take().is_none() {
            return;
        }
        let (Some(id), Some(chapter), Some(expected)) =
            (self.id, self.chapter, self.current().cloned())
        else {
            self.error = Some(tr!(could_not_save_page_chapter_is_no).into());
            return;
        };
        let result = save(id, chapter, &expected, self.page);
        self.finish_progress(id, chapter, expected, self.page, result);
    }

    fn finish_progress(
        &mut self,
        id: i32,
        chapter: u32,
        expected: LocalManga,
        page: usize,
        result: Result<(), String>,
    ) {
        match result {
            Ok(()) => self.record_saved_page(id, chapter, page),
            Err(error) => {
                self.failed_progress.insert(
                    (id, chapter),
                    FailedProgress {
                        expected,
                        page,
                        error,
                    },
                );
            }
        }
    }

    fn record_saved_page(&mut self, id: i32, chapter: u32, page: usize) {
        self.resume_dirty = true;
        self.failed_progress.remove(&(id, chapter));
        if let Some(entry) = self
            .collection
            .entries
            .get_mut(&id)
            .and_then(|m| m.chapters.get_mut(&chapter))
        {
            entry.page = page;
        }
    }

    fn retry_progress(&mut self) {
        // Save a newer position before retrying older failures for the same chapter.
        self.flush_progress();
        let keys: Vec<_> = self.failed_progress.keys().copied().collect();
        for (id, chapter) in keys {
            let failed = &self.failed_progress[&(id, chapter)];
            let result = chapter_store(self.manual)
                .and_then(|store| save_page(&store, id, chapter, &failed.expected, failed.page));
            match result {
                Ok(()) => {
                    self.resume_dirty = true;
                    let failed = self.failed_progress.remove(&(id, chapter)).unwrap();
                    if let Some(entry) = self
                        .collection
                        .entries
                        .get_mut(&id)
                        .and_then(|m| m.chapters.get_mut(&chapter))
                    {
                        if same_source(entry, &failed.expected) {
                            entry.page = failed.page;
                        }
                    }
                }
                Err(error) => self.failed_progress.get_mut(&(id, chapter)).unwrap().error = error,
            }
        }
    }

    fn close(&mut self) {
        self.flush_progress();
        if self.online.is_none() && !self.failed_progress.is_empty() {
            return;
        }
        self.flush_settings();
        self.resume_dirty = true;
        self.prefetch.reset();
        self.visible = false;
        self.fullscreen = false;
        self.invalidate();
        if self.online.take().is_some() {
            self.remote_chapter = None;
            self.chapter = None;
        }
        self.deferred_open = None;
        self.confirm_replace = None;
        self.confirm_remove = None;
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if let Some(task) = self.remote_decode.take() {
            task.abort();
        }
        self.retry_progress();
        self.flush_settings();
    }
}

fn chapter_store(manual: bool) -> Result<ChapterStore, String> {
    if manual {
        ChapterStore::open_manual()
    } else {
        ChapterStore::open()
    }
}

fn chapter_key(id: usize, manual: bool) -> Result<i32, ()> {
    let offset = if manual { i32::MAX as usize } else { 0 };
    let key = i32::try_from(id.checked_sub(offset).ok_or(())?).map_err(|_| ())?;
    (key > 0).then_some(key).ok_or(())
}

fn load_resume_points(
    store: &ChapterStore,
    pending: &BTreeMap<i32, u32>,
) -> Result<Vec<ResumePoint>, String> {
    let collection = store.load()?;
    let settings = read_settings(&settings_path(store)).unwrap_or_default();
    Ok(collection
        .entries
        .iter()
        .filter_map(|(&id, manga)| {
            let remembered = pending.get(&id).or_else(|| settings.last_chapters.get(&id));
            let chapter = choose_chapter(Some(manga), remembered.copied())?;
            Some(ResumePoint {
                media_id: id as u32, // ChapterStore::load validates positive IDs.
                chapter,
                page: manga.chapters[&chapter].page,
            })
        })
        .collect())
}

fn choose_chapter(
    manga: Option<&zanui::backend::chapters::ChapterManga>,
    remembered: Option<u32>,
) -> Option<u32> {
    let chapters = &manga?.chapters;
    remembered
        .filter(|chapter| chapters.contains_key(chapter))
        .or_else(|| chapters.keys().next().copied())
}

fn adjacent_chapter(
    chapters: &std::collections::BTreeMap<u32, LocalManga>,
    chapter: u32,
    forward: bool,
) -> Option<u32> {
    if forward {
        chapters
            .range((Excluded(chapter), Unbounded))
            .next()
            .map(|(&n, _)| n)
    } else {
        chapters
            .range((Unbounded, Excluded(chapter)))
            .next_back()
            .map(|(&n, _)| n)
    }
}

fn page_step(
    chapters: &std::collections::BTreeMap<u32, LocalManga>,
    chapter: u32,
    page: usize,
    forward: bool,
) -> Option<(u32, usize)> {
    let count = chapters.get(&chapter)?.page_count;
    if page >= count {
        return None;
    }
    if forward && page + 1 < count {
        return Some((chapter, page + 1));
    }
    if !forward && page > 0 {
        return Some((chapter, page - 1));
    }
    let next = adjacent_chapter(chapters, chapter, forward)?;
    let count = chapters.get(&next)?.page_count;
    if count == 0 {
        return None;
    }
    Some((next, if forward { 0 } else { count - 1 }))
}

fn save_page(
    store: &ChapterStore,
    id: i32,
    chapter: u32,
    expected: &LocalManga,
    page: usize,
) -> Result<(), String> {
    store
        .update(|collection| {
            let current = collection
                .entries
                .get(&id)
                .and_then(|m| m.chapters.get(&chapter))
                .ok_or(tr!(chapter_is_no_longer_associated))?;
            if !same_source(current, expected) {
                return Err(tr!(chapter_association_changed_reload_it_before_navigating).into());
            }
            collection.set_page(id, chapter, page)
        })
        .map_err(|e| e.to_string())
}

fn same_source(a: &LocalManga, b: &LocalManga) -> bool {
    a.path == b.path && a.source == b.source && a.page_count == b.page_count
}
