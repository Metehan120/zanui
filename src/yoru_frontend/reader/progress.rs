//! Library activity is separate from the chapter store's page/resume offsets.

use zanui::backend::{
    cache::storage::now,
    library::{Library, LibraryStore, ListStatus, SyncFields},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Activity {
    pub(super) chapter: u32,
    pub(super) finished: bool,
}

impl Activity {
    // Called from the workspace's library FIFO, not from the reader-store worker.
    pub(super) fn write(self, id: u32) -> Result<(), String> {
        let store = LibraryStore::open()?;
        let mut library = store.load()?;
        if self.apply(&mut library, id) {
            store.save(&library)?;
            super::super::workspace::sync::catalog_changed();
        }
        Ok(())
    }

    fn apply(self, library: &mut Library, id: u32) -> bool {
        let Some(entry) = library
            .entry_mut(id)
            .filter(|entry| entry.is_manga() && !entry.is_manual())
        else {
            return false;
        };

        let mut changed = SyncFields::NONE;
        if matches!(
            entry.status,
            ListStatus::Planned | ListStatus::Paused | ListStatus::Dropped
        ) {
            entry.status = ListStatus::Watching;
            changed |= SyncFields::STATUS;
        }
        let chapter = self
            .chapter
            .min(entry.progress_total().unwrap_or(i32::MAX as u32));
        if self.finished && chapter > entry.progress {
            entry.progress = chapter;
            entry.last_watched_at = Some(now());
            changed |= SyncFields::PROGRESS;
        }
        if changed.is_empty() {
            return false;
        }
        entry.mark_dirty(changed);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::{
        cache::{AnimePage, MediaKind},
        library::Entry,
    };

    fn manga() -> Library {
        let mut library = Library::default();
        let page = AnimePage {
            id: 42,
            title: "Manga".into(),
            media_type: Some(MediaKind::Manga),
            chapters: Some(12),
            ..AnimePage::default()
        };
        let entry = library.add(&page);
        entry.sync_disabled = true;
        entry.sync_fields = SyncFields::NONE;
        entry.progress = 2;
        library
    }

    fn read(library: &mut Library, chapter: u32, finished: bool) -> bool {
        Activity { chapter, finished }.apply(library, 42)
    }

    #[test]
    fn starts_and_advances_only_at_finish_and_respects_local_only_policy() {
        let mut library = manga();
        let initial_revision = library.entry(42).unwrap().revision;
        assert!(read(&mut library, 4, false));
        let entry = library.entry(42).unwrap();
        assert_eq!((entry.status, entry.progress), (ListStatus::Watching, 2));
        assert_eq!(entry.last_watched_at, None);
        assert_ne!(entry.revision, initial_revision);
        assert!(read(&mut library, 20, true));
        let entry = library.entry(42).unwrap();
        assert_eq!((entry.status, entry.progress), (ListStatus::Watching, 12));
        assert!(entry.last_watched_at.is_some());
        assert!(!entry.pending_sync());
        let revision = entry.revision;
        assert!(!read(&mut library, 1, true));
        assert_eq!(library.entry(42).unwrap().revision, revision);
    }

    #[test]
    fn preserves_pending_fields_and_unrelated_sync_intent() {
        let mut library = manga();
        library.entry_mut(42).unwrap().sync_fields = SyncFields::STATUS | SyncFields::NOTES;
        assert!(read(&mut library, 4, true));
        let entry = library.entry_mut(42).unwrap();
        assert_eq!((entry.status, entry.progress), (ListStatus::Watching, 4));
        assert_eq!(
            entry.sync_fields,
            SyncFields::STATUS | SyncFields::PROGRESS | SyncFields::NOTES
        );
    }

    #[test]
    fn sync_enabled_manga_marks_only_reading_fields_and_skips_other_titles() {
        let mut library = manga();
        library.entry_mut(42).unwrap().set_sync_disabled(false);
        assert!(read(&mut library, 8, true));
        let entry = library.entry_mut(42).unwrap();
        assert!(entry.pending_sync());
        assert_eq!(entry.sync_fields, SyncFields::STATUS | SyncFields::PROGRESS);
        entry.media_kind = MediaKind::Anime;
        assert!(!read(&mut library, 8, true));
        let mut empty = Library::default();
        assert!(!read(&mut empty, 8, true));
        assert!(empty.entries.is_empty());
    }

    #[test]
    fn pull_and_old_acknowledgement_leave_local_only_progress_alone() {
        let mut library = manga();
        let remote: Entry = library.entry(42).unwrap().clone();
        library.entry_mut(42).unwrap().sync_fields = SyncFields::NOTES;
        assert!(read(&mut library, 7, true));
        library.merge_remote(vec![remote.clone()]);
        library.acknowledge(42, remote.revision);
        let entry = library.entry(42).unwrap();
        assert_eq!(entry.progress, 7);
        assert_eq!(
            entry.sync_fields,
            SyncFields::STATUS | SyncFields::PROGRESS | SyncFields::NOTES
        );
    }
}
