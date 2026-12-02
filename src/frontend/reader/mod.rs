//! Manga reader for local chapters and installed providers. The parent calls `show` each frame.

mod online;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use crate::frontend::i18n::tr;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Cursor,
    ops::Bound::{Excluded, Unbounded},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use eframe::egui;
use image::ImageDecoder as _;

use zanui::backend::{
    cache::AnimePage,
    chapters::{ChapterCollection, ChapterDiscovery, ChapterStore, DiscoveryReport, scan_chapters},
    local_manga::{LocalManga, SourceKind},
};

use self::{
    online::{Online, Selection},
    settings::{SettingsPatch, read_settings, settings_path},
    view::web_size_adjustment,
};

const MAX_TEXTURE_EDGE: u32 = 8192;
const MAX_TEXTURE_PIXELS: u64 = 16 * 1024 * 1024;
const WEB_TEXTURE_PIXELS: u64 = 4 * 1024 * 1024;
const MAX_IMAGE_WIDTH: u32 = 16_384;
const MAX_IMAGE_HEIGHT: u32 = 65_535;
// Keep source image bounds independent of the smaller GPU texture bounds.
const MAX_PIXELS: u64 = 32 * 1024 * 1024;
const MAX_DECODE_ALLOC: u64 = 256 * 1024 * 1024;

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

#[derive(Clone, Copy)]
enum Pick {
    Discovery,
    Chapter(u32, SourceKind),
}

struct PickResult {
    generation: u64,
    kind: Pick,
    path: Option<PathBuf>,
}
enum WorkResult {
    Discovery(Result<ChapterDiscovery, String>),
    Association(u32, Result<Result<ChapterCollection, String>, String>),
    Removal(u32, Result<Result<ChapterCollection, String>, String>),
    Apply(Result<(DiscoveryReport, Result<ChapterCollection, String>), String>),
}

struct ReaderWork {
    generation: u64,
    label: &'static str,
    receiver: mpsc::Receiver<WorkResult>,
}

struct Decoded {
    image: egui::ColorImage,
    native_size: egui::Vec2,
    name: String,
}
struct DecodeResult {
    generation: u64,
    result: Result<Decoded, String>,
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
    visible: bool,
    id: Option<i32>,
    title: String,
    collection: ChapterCollection,
    online: Option<Online>,
    remote_chapter: Option<Selection>,
    remote_decode: Option<tokio::task::JoinHandle<()>>,
    online_positions: BTreeMap<String, usize>,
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
            visible: false,
            id: None,
            title: String::new(),
            collection: ChapterCollection::default(),
            online: None,
            remote_chapter: None,
            remote_decode: None,
            online_positions: BTreeMap::new(),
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
        let id = match i32::try_from(page.id) {
            Ok(id) if id > 0 => id,
            _ => {
                self.error = Some(tr!(invalid_manga_id_local_chapters_require_a).into());
                return;
            }
        };
        self.id = Some(id);
        let remembered = self.load_settings(id);
        let total = page.chapters.and_then(|n| u32::try_from(n).ok());
        let result = ChapterStore::open().and_then(|store| {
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
        self.online = Some(Online::new(page.title.clone(), runtime, ctx));
    }

    fn poll_online(&mut self) {
        let Some(online) = &mut self.online else {
            return;
        };
        let selection = online.poll();
        if online.take_reset() {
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
        let page = entry.page;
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
        if self.online.is_some() {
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
        let result =
            ChapterStore::open().and_then(|store| save_page(&store, id, chapter, &expected, next));
        match result {
            Ok(()) => {
                self.resume_dirty = true;
                self.failed_progress.remove(&(id, chapter));
                if let Some(entry) = self
                    .collection
                    .entries
                    .get_mut(&id)
                    .and_then(|m| m.chapters.get_mut(&chapter))
                {
                    entry.page = next;
                }
                if self.chapter != Some(chapter) {
                    self.remember_chapter(chapter);
                }
                self.invalidate();
                self.chapter = Some(chapter);
                self.chapter_input = chapter.to_string();
                self.page = next;
                self.pending = true;
                self.error = None;
            }
            Err(e) => {
                self.error = Some(format!(
                    "Could not save page: {e}. Reload chapters before retrying."
                ));
            }
        }
    }
    fn reload(&mut self) -> bool {
        self.flush_progress();
        match ChapterStore::open().and_then(|s| s.load()) {
            Ok(collection) => {
                self.resume_dirty = true;
                let selected = self.chapter;
                self.collection = collection;
                if let Some(chapter) =
                    selected.filter(|c| self.manga().is_some_and(|m| m.chapters.contains_key(c)))
                {
                    self.select_chapter(chapter);
                } else {
                    self.invalidate();
                    self.chapter = None;
                }
                true
            }
            Err(e) => {
                self.error = Some(format!("Could not reload chapters: {e}"));
                false
            }
        }
    }
    fn start_picker(&mut self, ctx: &egui::Context, kind: Pick) {
        if self.picker.is_some() || self.work.is_some() {
            return;
        }
        let Some(runtime) = &self.picker_runtime else {
            self.error = Some(tr!(file_picker_runtime_is_unavailable).into());
            return;
        };
        self.message = None;
        self.error = None;
        let (tx, rx) = mpsc::channel();
        let generation = self.generation;
        let ctx = ctx.clone();
        runtime.spawn(async move {
            let selected = match kind {
                Pick::Discovery => {
                    rfd::AsyncFileDialog::new()
                        .set_title(tr!(select_the_manga_title_directory))
                        .pick_folder()
                        .await
                }
                Pick::Chapter(_, SourceKind::Folder) => {
                    rfd::AsyncFileDialog::new()
                        .set_title(tr!(select_a_chapter_image_folder))
                        .pick_folder()
                        .await
                }
                Pick::Chapter(_, SourceKind::Cbz) => {
                    rfd::AsyncFileDialog::new()
                        .set_title(tr!(select_a_chapter_cbz_or_zip_file))
                        .add_filter(tr!(cbz_and_zip_archives), &["cbz", "zip"])
                        .pick_file()
                        .await
                }
                Pick::Chapter(_, SourceKind::Pdf) => {
                    rfd::AsyncFileDialog::new()
                        .set_title(tr!(select_a_chapter_pdf_file))
                        .add_filter(tr!(pdf_files), &["pdf"])
                        .pick_file()
                        .await
                }
            };
            let path = selected.map(|file| file.path().to_path_buf());
            let _ = tx.send(PickResult {
                generation,
                kind,
                path,
            });
            ctx.request_repaint();
        });
        self.picker = Some(rx);
    }
    fn poll_picker(&mut self, ctx: &egui::Context) {
        let result = self.picker.as_ref().map(|rx| rx.try_recv());
        match result {
            Some(Ok(result)) => {
                self.picker = None;
                if !self.visible || result.generation != self.generation {
                    return;
                }
                let Some(path) = result.path else { return };
                match result.kind {
                    Pick::Discovery => {
                        self.discovery = None;
                        self.start_work(ctx, tr!(scanning_chapters), move || {
                            WorkResult::Discovery(discovery_from_title(&path))
                        });
                    }
                    Pick::Chapter(chapter, kind) => {
                        if let Some(existing) =
                            self.manga().and_then(|m| m.chapters.get(&chapter)).cloned()
                        {
                            self.confirm_replace = Some((chapter, kind, path, existing));
                        } else {
                            self.associate(ctx, chapter, kind, path, None);
                        }
                    }
                }
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.picker = None;
                self.error = Some(tr!(file_picker_stopped_unexpectedly).into());
            }
            _ => {}
        }
    }
    fn start_work(
        &mut self,
        ctx: &egui::Context,
        label: &'static str,
        task: impl FnOnce() -> WorkResult + Send + 'static,
    ) {
        if self.work.is_some() {
            return;
        }
        self.message = None;
        self.error = None;
        let (tx, receiver) = mpsc::channel();
        let repaint = ctx.clone();
        match thread::Builder::new()
            .name("reader-chapters".into())
            .spawn(move || {
                let result = task();
                let _ = tx.send(result);
                repaint.request_repaint();
            }) {
            Ok(_) => {
                self.work = Some(ReaderWork {
                    generation: self.generation,
                    label,
                    receiver,
                })
            }
            Err(e) => self.error = Some(format!("Could not start chapter operation: {e}")),
        }
    }
    fn associate(
        &mut self,
        ctx: &egui::Context,
        chapter: u32,
        kind: SourceKind,
        path: PathBuf,
        expected: Option<LocalManga>,
    ) {
        let Some(id) = self.id else { return };
        self.start_work(ctx, tr!(associating_chapter), move || {
            let result = ChapterStore::open().and_then(|s| {
                s.update(|c| {
                    let current = c.entries.get(&id).and_then(|m| m.chapters.get(&chapter));
                    if current != expected.as_ref() {
                        return Err(
                            tr!(chapter_association_or_progress_changed_reload_before).into()
                        );
                    }
                    c.associate_chapter(id, chapter, kind, &path)
                })
                .map_err(|e| e.to_string())?;
                Ok(s.load())
            });
            WorkResult::Association(chapter, result)
        });
    }
    fn remove_chapter(&mut self, ctx: &egui::Context, chapter: u32) {
        if self.work.is_some() || self.picker.is_some() {
            return;
        }
        self.flush_progress();
        let Some((id, expected)) = self.removal_snapshot(chapter) else {
            return;
        };
        self.start_work(ctx, tr!(removing_chapter_association), move || {
            let result = ChapterStore::open().and_then(|store| {
                remove_association(&store, id, chapter, &expected)?;
                Ok(store.load())
            });
            WorkResult::Removal(chapter, result)
        });
    }
    fn removal_snapshot(&mut self, chapter: u32) -> Option<(i32, LocalManga)> {
        let id = self.id?;
        if self.failed_progress.contains_key(&(id, chapter)) {
            self.error = Some(tr!(resolve_or_discard_unsaved_progress_for_this).into());
            return None;
        }
        let Some(expected) = self.manga().and_then(|m| m.chapters.get(&chapter)).cloned() else {
            self.error = Some(tr!(chapter_is_no_longer_available_reload_chapters).into());
            return None;
        };
        Some((id, expected))
    }
    fn apply_discovery(&mut self, ctx: &egui::Context) {
        let (Some(id), Some(scan)) = (self.id, self.discovery.clone()) else {
            return;
        };
        self.flush_progress();
        if self
            .failed_progress
            .keys()
            .any(|&(manga, chapter)| manga == id && scan.candidates.contains_key(&chapter))
        {
            self.error = Some(tr!(resolve_or_discard_unsaved_progress_for_this).into());
            return;
        }
        self.start_work(ctx, tr!(applying_discovery), move || {
            let result = ChapterStore::open().and_then(|s| {
                let report = s
                    .update(|c| c.apply_discovery(id, &scan))
                    .map_err(|e| e.to_string())?;
                Ok((report, s.load()))
            });
            WorkResult::Apply(result)
        });
    }
    fn install_collection(&mut self, result: Result<ChapterCollection, String>) -> bool {
        self.flush_progress();
        match result {
            Ok(collection) => {
                let selected = self.chapter;
                self.collection = collection;
                if let Some(chapter) =
                    selected.filter(|c| self.manga().is_some_and(|m| m.chapters.contains_key(c)))
                {
                    self.select_chapter(chapter);
                } else {
                    self.invalidate();
                    self.chapter = None;
                }
                true
            }
            Err(e) => {
                self.error = Some(format!("Could not reload chapters: {e}"));
                false
            }
        }
    }
    fn poll_work(&mut self) {
        let Some(work) = self.work.as_ref() else {
            return;
        };
        let result = work.receiver.try_recv();
        let generation = work.generation;
        if matches!(result, Err(mpsc::TryRecvError::Empty)) {
            return;
        }
        self.work = None;
        // Store mutations can finish even if the reader closed or moved on.
        if matches!(
            &result,
            Ok(WorkResult::Association(..) | WorkResult::Removal(..) | WorkResult::Apply(..))
        ) {
            self.resume_dirty = true;
        }
        if self.visible && generation == self.generation {
            match result {
                Ok(WorkResult::Discovery(Ok(scan))) => self.discovery = Some(scan),
                Ok(WorkResult::Discovery(Err(e))) => {
                    self.error = Some(format!("Discovery failed: {e}"))
                }
                Ok(WorkResult::Association(chapter, Ok(collection))) => {
                    if self.install_collection(collection) {
                        self.select_chapter(chapter);
                    }
                    self.message = Some(format!("Associated chapter {chapter}."));
                }
                Ok(WorkResult::Association(_, Err(e))) => {
                    self.error = Some(format!(
                        "Could not associate chapter: {e}. Reload chapters before retrying."
                    ))
                }
                Ok(WorkResult::Removal(chapter, Ok(collection))) => {
                    if let Some(manga) = self.id.and_then(|id| self.collection.entries.get_mut(&id))
                    {
                        manga.chapters.remove(&chapter);
                    }
                    if self.chapter == Some(chapter) {
                        self.invalidate();
                        self.chapter = None;
                        self.page = 0;
                        self.chapter_input.clear();
                    }
                    if self.install_collection(collection) {
                        if self.chapter.is_none() {
                            self.page = 0;
                            self.chapter_input.clear();
                        }
                        self.message = Some(format!(
                            "Removed chapter {chapter} association and saved progress. Source files were not deleted."
                        ));
                    } else {
                        self.error =
                            Some(tr!(chapter_association_was_removed_but_chapters_could).into());
                    }
                }
                Ok(WorkResult::Removal(_, Err(e))) => {
                    self.error = Some(format!(
                        "Could not remove chapter association: {e}. Reload chapters before retrying."
                    ));
                }
                Ok(WorkResult::Apply(Ok((report, collection)))) => {
                    self.discovery = None;
                    if self.install_collection(collection) {
                        self.select_first_added(&report.added);
                    }
                    let mut message = tr!(applied_chapter_discovery;
                        added = report.added.len(), updated = report.reassociated.len());
                    if !report.conflicts.is_empty() {
                        message.push(' ');
                        message.push_str(&report.conflicts.join("; "));
                    }
                    self.message = Some(message);
                }
                Ok(WorkResult::Apply(Err(e))) => {
                    self.error = Some(format!(
                        "Could not apply discovery: {e}. Reload chapters before retrying."
                    ))
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.error =
                        Some(tr!(chapter_operation_stopped_unexpectedly_reload_chapters).into())
                }
                Err(mpsc::TryRecvError::Empty) => unreachable!(),
            }
        }
        if self.visible {
            if let Some(page) = self.deferred_open.take() {
                self.open(&page);
            }
        }
    }
    fn select_first_added(&mut self, added: &[u32]) {
        if self.chapter.is_none() {
            if let Some(chapter) = first_added_chapter(self.manga(), added) {
                self.select_chapter(chapter);
            }
        }
    }
    fn poll_decode(&mut self, ctx: &egui::Context) {
        let result = self.decode.as_ref().map(|rx| rx.try_recv());
        match result {
            Some(Ok(result)) => {
                self.decode = None;
                self.remote_decode = None;
                if self.visible && result.generation == self.generation {
                    match result.result {
                        Ok(decoded) => {
                            self.page_name = decoded.name;
                            self.texture = Some(ctx.load_texture(
                                "local-manga-page",
                                decoded.image,
                                egui::TextureOptions::LINEAR,
                            ));
                        }
                        Err(e) => self.error = Some(format!("Could not load page: {e}")),
                    }
                }
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.decode = None;
                self.remote_decode = None;
                if self.visible && !self.pending {
                    self.error = Some(tr!(page_decoder_stopped_unexpectedly).into());
                }
            }
            _ => {}
        }
        if self.visible
            && !self.webtoon
            && self.pending
            && self.decode.is_none()
            && self.web_decode.is_none()
        {
            self.pending = false;
            self.decode = self.spawn_page_decode(ctx, self.page);
        }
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
        self.flush_progress_with(|id, chapter, expected, page| {
            ChapterStore::open().and_then(|store| save_page(&store, id, chapter, expected, page))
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
            Ok(()) => {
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

    fn retry_progress(&mut self) {
        // Save a newer position before retrying older failures for the same chapter.
        self.flush_progress();
        let keys: Vec<_> = self.failed_progress.keys().copied().collect();
        for (id, chapter) in keys {
            let failed = &self.failed_progress[&(id, chapter)];
            let result = ChapterStore::open()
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

    fn poll_web_decode(&mut self, ctx: &egui::Context) {
        if let Some((page, generation, rx)) = &self.web_decode {
            let page = *page;
            let generation = *generation;
            match rx.try_recv() {
                Ok(result) => {
                    self.web_decode = None;
                    self.remote_decode = None;
                    if self.visible && self.webtoon && result.generation == self.generation {
                        match result.result {
                            Ok(decoded) => {
                                let size = decoded.native_size;
                                if let Some(layout) = self.web_layout {
                                    let old = self
                                        .web_sizes
                                        .get(&page)
                                        .copied()
                                        .unwrap_or(egui::vec2(800.0, 1200.0));
                                    self.web_adjust += web_size_adjustment(layout, page, old, size);
                                }
                                self.web_sizes.insert(page, size);
                                let texture = ctx.load_texture(
                                    format!("webtoon-{page}"),
                                    decoded.image,
                                    egui::TextureOptions::LINEAR,
                                );
                                self.web_cache.insert(page, (texture, decoded.name));
                            }
                            Err(e) => {
                                self.web_failed.insert(page);
                                self.error = Some(format!("Could not load page {}: {e}", page + 1));
                            }
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.web_decode = None;
                    self.remote_decode = None;
                    if self.visible && self.webtoon && generation == self.generation {
                        self.web_failed.insert(page);
                        self.error = Some(tr!(page_decoder_stopped_unexpectedly).into());
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if !self.visible || !self.webtoon || self.web_decode.is_some() || self.decode.is_some() {
            return;
        }
        let Some(page) = self
            .web_wanted
            .filter(|p| !self.web_cache.contains_key(p) && !self.web_failed.contains(p))
        else {
            return;
        };
        if let Some(rx) = self.spawn_page_decode(ctx, page) {
            self.web_decode = Some((page, self.generation, rx));
        }
    }

    fn spawn_page_decode(
        &mut self,
        ctx: &egui::Context,
        page: usize,
    ) -> Option<mpsc::Receiver<DecodeResult>> {
        let generation = self.generation;
        let max_side = ctx
            .input(|i| i.max_texture_side)
            .clamp(1, MAX_TEXTURE_EDGE as usize) as u32;
        let max_texture_pixels = if self.webtoon {
            WEB_TEXTURE_PIXELS
        } else {
            MAX_TEXTURE_PIXELS
        };
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        if let Some(remote) = &self.remote_chapter {
            let pages = remote.pages.clone();
            let runtime = self.picker_runtime.as_ref()?;
            self.remote_decode = Some(runtime.spawn(async move {
                let result = match pages.fetch(page).await {
                    Ok(bytes) => {
                        super::decode_pool::run(move || {
                            decode_page_bytes(&bytes, String::new(), max_side, max_texture_pixels)
                        })
                        .await
                    }
                    Err(error) => Err(error),
                };
                let _ = tx.send(DecodeResult { generation, result });
                ctx.request_repaint();
            }));
        } else {
            let (id, chapter) = (self.id?, self.chapter?);
            let collection = self.collection.clone();
            thread::spawn(move || {
                let complete = move |result| {
                    let _ = tx.send(DecodeResult { generation, result });
                    ctx.request_repaint();
                };
                match read_local_page(&collection, id, chapter, page) {
                    Ok((bytes, name)) => super::decode_pool::submit(
                        move || decode_page_bytes(&bytes, name, max_side, max_texture_pixels),
                        complete,
                    ),
                    Err(error) => complete(Err(error)),
                }
            });
        }
        Some(rx)
    }

    fn close(&mut self) {
        self.flush_progress();
        if self.online.is_none() && !self.failed_progress.is_empty() {
            return;
        }
        self.flush_settings();
        self.resume_dirty = true;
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

fn first_added_chapter(
    manga: Option<&zanui::backend::chapters::ChapterManga>,
    added: &[u32],
) -> Option<u32> {
    let manga = manga?;
    added
        .iter()
        .copied()
        .find(|n| manga.chapters.contains_key(n))
}
fn remove_association(
    store: &ChapterStore,
    id: i32,
    chapter: u32,
    expected: &LocalManga,
) -> Result<(), String> {
    store
        .update(|collection| {
            let chapters = &mut collection
                .entries
                .get_mut(&id)
                .ok_or(tr!(manga_is_no_longer_registered))?
                .chapters;
            if chapters.get(&chapter) != Some(expected) {
                return Err(
                    tr!(reader_chapter_association_or_progress_changed_reload_before).into(),
                );
            }
            chapters.remove(&chapter);
            Ok(())
        })
        .map_err(|e| e.to_string())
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
fn discovery_from_title(path: &Path) -> Result<ChapterDiscovery, String> {
    let parent = path
        .parent()
        .ok_or(tr!(select_a_title_directory_with_a_parent))?;
    let name = path
        .file_name()
        .ok_or(tr!(select_a_title_directory_with_a_name))?;
    scan_chapters(parent, Path::new(name))
}
fn read_local_page(
    collection: &ChapterCollection,
    id: i32,
    chapter: u32,
    page: usize,
) -> Result<(Vec<u8>, String), String> {
    let mut source = collection.open_chapter(id, chapter)?;
    let name = source
        .page_name(page)
        .ok_or(tr!(page_index_out_of_range))?
        .to_owned();
    Ok((source.read_page(page)?, name))
}

#[cfg(test)]
fn decode_page(
    collection: &ChapterCollection,
    id: i32,
    chapter: u32,
    page: usize,
    max_side: u32,
    max_texture_pixels: u64,
) -> Result<Decoded, String> {
    let (bytes, name) = read_local_page(collection, id, chapter, page)?;
    decode_page_bytes(&bytes, name, max_side, max_texture_pixels)
}

fn decode_page_bytes(
    bytes: &[u8],
    name: String,
    max_side: u32,
    max_texture_pixels: u64,
) -> Result<Decoded, String> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_WIDTH);
    limits.max_image_height = Some(MAX_IMAGE_HEIGHT);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    reader.limits(limits.clone());

    // Decoder construction can buffer the entire compressed file (e.g. JPEG).
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let (width, height) = decoder.dimensions();

    if width == 0
        || height == 0
        || width > MAX_IMAGE_WIDTH
        || height > MAX_IMAGE_HEIGHT
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(format!(
            "Image dimensions {width}×{height} exceed reader limits ({MAX_IMAGE_WIDTH} wide, {MAX_IMAGE_HEIGHT} tall, {MAX_PIXELS} pixels)"
        ));
    }

    // Match ImageReader::decode: reserve the output before giving the codec
    // the remaining allocation budget for its own work.
    limits
        .reserve(decoder.total_bytes())
        .map_err(|e| e.to_string())?;
    decoder.set_limits(limits).map_err(|e| e.to_string())?;
    let image = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    let (texture_width, texture_height) =
        texture_dimensions(width, height, max_side, max_texture_pixels);
    let image = if (texture_width, texture_height) != (width, height) {
        image.thumbnail_exact(texture_width, texture_height)
    } else {
        image
    };
    Ok(Decoded {
        image: super::images::into_color_image(image),
        native_size: egui::vec2(width as f32, height as f32),
        name,
    })
}

fn texture_dimensions(width: u32, height: u32, max_side: u32, max_pixels: u64) -> (u32, u32) {
    let pixels = f64::from(width) * f64::from(height);
    let scale = 1.0_f64
        .min(f64::from(max_side) / f64::from(width.max(height)))
        .min((max_pixels as f64 / pixels).sqrt());
    let scale_dimension = |value| ((f64::from(value) * scale) as u32).max(1);
    (scale_dimension(width), scale_dimension(height))
}
