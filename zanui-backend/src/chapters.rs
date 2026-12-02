//! Local chapter discovery, associations, and persistent page progress.

use std::{collections::BTreeMap, path::Path};

use super::local_manga::{LocalManga, LocalMangaSource, SourceKind};

mod discovery;
mod store;

pub use discovery::{ChapterCandidate, ChapterDiscovery, scan_chapters};
pub use store::{ChapterStore, UpdateError};

const LIMIT: usize = 10_000;
const MAX_COVER_URL_BYTES: usize = 4096;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChapterCollection {
    pub entries: BTreeMap<i32, ChapterManga>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChapterManga {
    pub title: String,
    pub total: Option<u32>,
    pub cover_url: Option<String>,
    pub chapters: BTreeMap<u32, LocalManga>,
}

#[derive(Clone, Debug, Default)]
pub struct DiscoveryReport {
    pub added: Vec<u32>,
    pub reassociated: Vec<u32>,
    pub conflicts: Vec<String>,
}

impl ChapterCollection {
    fn validate(&self) -> Result<(), String> {
        if self.entries.len() > LIMIT {
            return Err("Too many manga".into());
        }
        let mut count = 0usize;
        for (&id, manga) in &self.entries {
            if id <= 0 || manga.title.trim().is_empty() || manga.title.len() > 4096 {
                return Err("Invalid chapter manga metadata".into());
            }
            if manga
                .cover_url
                .as_ref()
                .is_some_and(|url| url.len() > MAX_COVER_URL_BYTES)
            {
                return Err("Cover URL is too long".into());
            }
            count = count
                .checked_add(manga.chapters.len())
                .ok_or("Too many chapters")?;
            if count > LIMIT {
                return Err("Too many chapters".into());
            }
            for entry in manga.chapters.values() {
                entry.validate()?;
            }
        }
        Ok(())
    }

    /// Register or update metadata without removing chapter associations or progress.
    pub fn register(
        &mut self,
        id: i32,
        title: impl Into<String>,
        total: Option<u32>,
    ) -> Result<(), String> {
        self.register_cover(id, title, total, None)
    }

    /// Register metadata with an optional cover URL. None preserves an existing URL.
    /// Cover URLs are limited to 4096 bytes; their syntax is not validated.
    pub fn register_cover(
        &mut self,
        id: i32,
        title: impl Into<String>,
        total: Option<u32>,
        cover_url: Option<String>,
    ) -> Result<(), String> {
        let title = title.into();
        if cover_url
            .as_ref()
            .is_some_and(|url| url.len() > MAX_COVER_URL_BYTES)
        {
            return Err("Cover URL is too long".into());
        }
        if id <= 0 || title.trim().is_empty() || title.len() > 4096 {
            return Err("Invalid manga ID or title".into());
        }
        if let Some(manga) = self.entries.get_mut(&id) {
            manga.title = title;
            manga.total = total;
            if cover_url.is_some() {
                manga.cover_url = cover_url;
            }
        } else {
            if self.entries.len() >= LIMIT {
                return Err("Too many manga".into());
            }
            self.entries.insert(
                id,
                ChapterManga {
                    title,
                    total,
                    cover_url,
                    chapters: BTreeMap::new(),
                },
            );
        }
        Ok(())
    }

    /// Explicit reassociation resets chapter progress.
    pub fn associate_chapter(
        &mut self,
        id: i32,
        chapter: u32,
        kind: SourceKind,
        path: &Path,
    ) -> Result<(), String> {
        if !self.entries.contains_key(&id) {
            return Err("Manga is not registered".into());
        }
        if !self.entries[&id].chapters.contains_key(&chapter)
            && self
                .entries
                .values()
                .map(|m| m.chapters.len())
                .sum::<usize>()
                >= LIMIT
        {
            return Err("Too many chapters".into());
        }
        let entry = LocalManga::associate(kind, path)?;
        self.entries
            .get_mut(&id)
            .unwrap()
            .chapters
            .insert(chapter, entry);
        Ok(())
    }

    pub fn open_chapter(&self, id: i32, chapter: u32) -> Result<LocalMangaSource, String> {
        let entry = self
            .entries
            .get(&id)
            .and_then(|m| m.chapters.get(&chapter))
            .ok_or("Chapter is not associated")?;
        entry.open_source()
    }

    pub fn set_page(&mut self, id: i32, chapter: u32, page: usize) -> Result<(), String> {
        let entry = self
            .entries
            .get_mut(&id)
            .and_then(|m| m.chapters.get_mut(&chapter))
            .ok_or("Chapter is not associated")?;
        if page >= entry.page_count {
            return Err("Page index out of range".into());
        }
        entry.page = page;
        Ok(())
    }

    /// Apply scanned chapters, retaining the saved page when replacing a source.
    /// Rescans at apply time and compares source and page metadata. This detects
    /// ordinary replacement and page changes, not adversarial concurrent edits or
    /// changes that leave all recorded metadata unchanged.
    pub fn apply_discovery(
        &mut self,
        id: i32,
        scan: &ChapterDiscovery,
    ) -> Result<DiscoveryReport, String> {
        if !self.entries.contains_key(&id) {
            return Err("Manga is not registered".into());
        }
        let fresh = scan_chapters(&scan.root, &scan.title_directory)?;
        let mut report = DiscoveryReport {
            added: Vec::new(),
            reassociated: Vec::new(),
            conflicts: scan.conflicts.clone(),
        };
        report.conflicts.extend(fresh.conflicts);
        for (&chapter, candidate) in &scan.candidates {
            if fresh.candidates.get(&chapter) != Some(candidate) {
                report
                    .conflicts
                    .push(format!("Chapter {chapter} changed since scan"));
                continue;
            }
            let previous = self.entries[&id].chapters.get(&chapter).cloned();
            match self.associate_chapter(id, chapter, candidate.kind, &candidate.path) {
                Ok(()) => {
                    // Check again after opening the source; do not retain an association
                    // if it changed during validation.
                    if candidate.matches_rescan(scan) {
                        if let Some(previous) = previous {
                            let entry = self
                                .entries
                                .get_mut(&id)
                                .unwrap()
                                .chapters
                                .get_mut(&chapter)
                                .unwrap();
                            entry.page = previous.page.min(entry.page_count - 1);
                            report.reassociated.push(chapter);
                        } else {
                            report.added.push(chapter);
                        }
                    } else {
                        let chapters = &mut self.entries.get_mut(&id).unwrap().chapters;
                        if let Some(previous) = previous {
                            chapters.insert(chapter, previous);
                        } else {
                            chapters.remove(&chapter);
                        }
                        report
                            .conflicts
                            .push(format!("Chapter {chapter} changed while applying"));
                    }
                }
                Err(e) => report.conflicts.push(format!("Chapter {chapter}: {e}")),
            }
        }
        Ok(report)
    }
}
