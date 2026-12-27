//! Library activity is separate from the chapter store's page/resume offsets.

use zanui::backend::{
    cache::storage::now,
    library::{Library, LibraryStore, ListStatus, SyncFields},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Activity {
    pub(super) chapter: u32,
    pub(super) finished: bool,
    pub(super) online: bool,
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
        let total = entry.progress_total().unwrap_or(i32::MAX as u32);
        let chapter = self.chapter.min(total);
        // A provider that counts past the total numbers its chapters differently.
        let counts = !self.online || self.chapter <= total;
        if self.finished && counts && chapter > entry.progress {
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

/// The whole chapter a provider's label names, so 12 for "Vol. 2 Ch. 12.5".
pub(super) fn chapter_number(label: &str) -> Option<u32> {
    const BEFORE: [&str; 9] = [
        "chapter", "chapters", "chap", "ch", "c", "episode", "ep", "bölüm", "bolum",
    ];
    const AFTER: [&str; 7] = ["話", "话", "章", "回", "화", "장", "bölüm"];

    let label = label.trim().to_lowercase();
    let mut leading = None;
    let mut from = 0;
    while let Some(start) = label[from..].find(|c: char| c.is_ascii_digit()) {
        let start = from + start;
        // The number with its decimals, which do not count.
        let rest = &label[start..];
        let length = rest
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(rest.len());
        from = start + length;
        let whole = rest[..length].split('.').next().unwrap_or_default();
        let Ok(number) = whole.parse() else {
            continue;
        };
        let before = &label[..start];
        let word = before.trim_end_matches([' ', '.', ':', '-', '_']);
        let word = word
            .rsplit(|c: char| !c.is_alphabetic())
            .next()
            .unwrap_or_default();
        let after = &label[from..];
        if before.ends_with('#')
            || BEFORE.contains(&word)
            || AFTER
                .iter()
                .any(|unit| after.trim_start().starts_with(unit))
        {
            return Some(number);
        }
        let volume = after.trim_start_matches(['.', ' ']).starts_with("cilt");
        // In "2023 Special" or "3 Years Later", the number belongs to the title.
        let titled =
            !rest[..length].ends_with('.') && after.trim_start().starts_with(char::is_alphabetic);
        if start == 0 && !volume && !titled {
            leading = Some(number);
        }
    }
    leading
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
        Activity {
            chapter,
            finished,
            online: false,
        }
        .apply(library, 42)
    }

    #[test]
    fn online_chapters_past_the_total_do_not_complete_a_title() {
        let mut library = manga();
        let mut read = |chapter| {
            Activity {
                chapter,
                finished: true,
                online: true,
            }
            .apply(&mut library, 42);
            library.entry(42).unwrap().progress
        };
        assert_eq!(read(130), 2);
        assert_eq!(read(5), 5);
    }

    #[test]
    fn chapter_numbers_come_from_the_label() {
        for (label, number) in [
            ("12.5", Some(12)),
            ("Chapter 7", Some(7)),
            ("Vol. 3 Ch. 12.5 - The 100 Girls", Some(12)),
            ("Volume 2 Chapter 5: Part 1", Some(5)),
            ("#18", Some(18)),
            ("c012", Some(12)),
            ("014 - Return", Some(14)),
            ("5. The Return", Some(5)),
            ("12 [END]", Some(12)),
            ("2023 Christmas Special", None),
            ("3 Years Later", None),
            ("第3巻 第12話", Some(12)),
            ("2. Cilt 5. Bölüm", Some(5)),
            ("Bölüm 9", Some(9)),
            ("Volume 3", None),
            ("3巻", None),
            ("2. Cilt", None),
            ("2nd Anniversary Extra", None),
            ("Oneshot", None),
            ("Chapter 99999999999999", None),
        ] {
            assert_eq!(chapter_number(label), number, "{label}");
        }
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
