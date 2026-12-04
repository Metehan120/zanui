//! Local chapter picking, discovery, and association updates.

use crate::frontend::i18n::tr;
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};

use eframe::egui;
use zanui::backend::{
    chapters::{ChapterCollection, ChapterDiscovery, ChapterStore, DiscoveryReport, scan_chapters},
    local_manga::{LocalManga, SourceKind},
};

use super::Reader;

#[derive(Clone, Copy)]
pub(super) enum Pick {
    Discovery,
    Chapter(u32, SourceKind),
}

pub(super) struct PickResult {
    pub(super) generation: u64,
    pub(super) kind: Pick,
    pub(super) path: Option<PathBuf>,
}
pub(super) enum WorkResult {
    Discovery(Result<ChapterDiscovery, String>),
    Association(u32, Result<Result<ChapterCollection, String>, String>),
    Removal(u32, Result<Result<ChapterCollection, String>, String>),
    Apply(Result<(DiscoveryReport, Result<ChapterCollection, String>), String>),
}

pub(super) struct ReaderWork {
    pub(super) generation: u64,
    pub(super) label: &'static str,
    pub(super) receiver: mpsc::Receiver<WorkResult>,
}

impl Reader {
    pub(super) fn reload(&mut self) {
        let manual = self.manual;
        self.install_collection(|| super::chapter_store(manual).and_then(|store| store.load()));
    }
    pub(super) fn start_picker(&mut self, ctx: &egui::Context, kind: Pick) {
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
    pub(super) fn poll_picker(&mut self, ctx: &egui::Context) {
        let Some(receiver) = &self.picker else { return };
        let result = receiver.try_recv();
        if matches!(result, Err(mpsc::TryRecvError::Empty)) {
            return;
        }
        self.picker = None;
        let Ok(result) = result else {
            self.error = Some(tr!(file_picker_stopped_unexpectedly).into());
            return;
        };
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
                if let Some(existing) = self.manga().and_then(|m| m.chapters.get(&chapter)).cloned()
                {
                    self.confirm_replace = Some((chapter, kind, path, existing));
                } else {
                    self.associate(ctx, chapter, kind, path, None);
                }
            }
        }
    }
    pub(super) fn start_work(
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
    pub(super) fn associate(
        &mut self,
        ctx: &egui::Context,
        chapter: u32,
        kind: SourceKind,
        path: PathBuf,
        expected: Option<LocalManga>,
    ) {
        let Some(id) = self.id else { return };
        let manual = self.manual;
        self.start_work(ctx, tr!(associating_chapter), move || {
            let result = super::chapter_store(manual).and_then(|s| {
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
    pub(super) fn remove_chapter(&mut self, ctx: &egui::Context, chapter: u32) {
        if self.work.is_some() || self.picker.is_some() {
            return;
        }
        self.flush_progress();
        let Some((id, expected)) = self.removal_snapshot(chapter) else {
            return;
        };
        let manual = self.manual;
        self.start_work(ctx, tr!(removing_chapter_association), move || {
            let result = super::chapter_store(manual).and_then(|store| {
                remove_association(&store, id, chapter, &expected)?;
                Ok(store.load())
            });
            WorkResult::Removal(chapter, result)
        });
    }
    pub(super) fn removal_snapshot(&mut self, chapter: u32) -> Option<(i32, LocalManga)> {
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
    pub(super) fn apply_discovery(&mut self, ctx: &egui::Context) {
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
        let manual = self.manual;
        self.start_work(ctx, tr!(applying_discovery), move || {
            let result = super::chapter_store(manual).and_then(|s| {
                let report = s
                    .update(|c| c.apply_discovery(id, &scan))
                    .map_err(|e| e.to_string())?;
                Ok((report, s.load()))
            });
            WorkResult::Apply(result)
        });
    }
    fn install_collection(
        &mut self,
        load: impl FnOnce() -> Result<ChapterCollection, String>,
    ) -> bool {
        // A manual reload must read the store after pending progress is flushed.
        self.flush_progress();
        let collection = match load() {
            Ok(collection) => collection,
            Err(e) => {
                self.error = Some(format!("Could not reload chapters: {e}"));
                return false;
            }
        };
        self.resume_dirty = true;
        self.collection = collection;
        if let Some(chapter) = self.chapter
            && self.current().is_some()
        {
            self.select_chapter(chapter);
        } else {
            self.invalidate();
            self.chapter = None;
        }
        true
    }
    pub(super) fn poll_work(&mut self) {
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
                    if self.install_collection(|| collection) {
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
                    if self.install_collection(|| collection) {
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
                    if self.install_collection(|| collection) {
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
        if self.visible
            && let Some(page) = self.deferred_open.take()
        {
            self.open(&page);
        }
    }
    pub(super) fn select_first_added(&mut self, added: &[u32]) {
        if self.chapter.is_none() {
            if let Some(chapter) = first_added_chapter(self.manga(), added) {
                self.select_chapter(chapter);
            }
        }
    }
}

pub(super) fn first_added_chapter(
    manga: Option<&zanui::backend::chapters::ChapterManga>,
    added: &[u32],
) -> Option<u32> {
    let manga = manga?;
    added
        .iter()
        .copied()
        .find(|n| manga.chapters.contains_key(n))
}
pub(super) fn remove_association(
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

pub(super) fn discovery_from_title(path: &Path) -> Result<ChapterDiscovery, String> {
    let parent = path
        .parent()
        .ok_or(tr!(select_a_title_directory_with_a_parent))?;
    let name = path
        .file_name()
        .ok_or(tr!(select_a_title_directory_with_a_name))?;
    scan_chapters(parent, Path::new(name))
}
