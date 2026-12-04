use std::{
    fs::{self, File},
    io::ErrorKind,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use rkyv::rancor::Error as ArchiveError;

use super::{LEGACY_HEADER, LIBRARY_HEADER, LIBRARY_SIZE_ERROR, LibraryStore, MAX_LIBRARY_BYTES};
use crate::{
    cache::{AnimePage, MediaKind},
    library::{Library, ListStatus, SyncFields},
};

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "zanui-library-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("Could not create test directory: {error}"),
            }
        }
    }

    fn store(&self) -> LibraryStore {
        LibraryStore::at(self.0.join("library.rkyv"))
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn manual_library_round_trips_without_becoming_catalog_data() {
    let directory = TestDirectory::new();
    let store = LibraryStore::manual_at(directory.0.join("library_manual.rkyv"));
    let mut library = store.load().unwrap();
    assert!(
        library
            .add_manual("  ", MediaKind::Anime, None, None)
            .is_err()
    );
    assert!(
        library
            .add_manual("Invalid", MediaKind::Anime, Some(0), None)
            .is_err()
    );
    assert!(
        library
            .add_manual("Invalid", MediaKind::Anime, None, Some(3))
            .is_err()
    );
    let anime = library
        .add_manual("  Anime ", MediaKind::Anime, Some(12), None)
        .unwrap();
    let manga = library
        .add_manual("Manga", MediaKind::Manga, Some(25), Some(4))
        .unwrap();
    let list = library.create_custom_list("Personal").unwrap();
    assert!(library.set_custom_list_membership(list, manga, true));
    let entry = library.entry_mut(manga).unwrap();
    let revision = entry.revision;
    entry.status = ListStatus::Watching;
    entry.progress = 3;
    entry.volume_progress = 1;
    entry.favorite = true;
    entry.score = 8.5;
    entry.notes = "Local notes".into();
    entry.mark_dirty(SyncFields::PROGRESS | SyncFields::NOTES);
    entry.set_sync_disabled(false);
    assert!(entry.revision > revision && entry.sync_disabled);
    assert!(!entry.is_dirty() && !entry.pending_sync());
    let mut catalog = Library::default();
    catalog.merge_remote(library.entries.clone());
    assert!(catalog.entries.is_empty());
    assert!(directory.store().save(&library).is_err());
    assert!(library.to_json().is_err());
    store.save(&library).unwrap();
    assert!(LibraryStore::at(store.path().to_owned()).load().is_err());
    assert!(directory.store().load().unwrap().entries.is_empty());

    let mut loaded = store.load().unwrap();
    let anime_entry = loaded.entry(anime).unwrap();
    assert!(anime_entry.is_manual());
    assert_eq!(anime_entry.title, "Anime");
    assert_eq!(anime_entry.episodes, Some(12));
    let entry = loaded.entry(manga).unwrap();
    assert_eq!((entry.chapters, entry.volumes), (Some(25), Some(4)));
    assert_eq!((entry.progress, entry.volume_progress), (3, 1));
    assert_eq!(
        (entry.status, entry.score, entry.notes.as_str()),
        (ListStatus::Watching, 8.5, "Local notes")
    );
    assert!(entry.favorite);
    assert_eq!(loaded.custom_lists[0].media_ids, [manga]);
    assert!(loaded.remove(manga));
    store.save(&loaded).unwrap();
    let mut loaded = store.load().unwrap();
    assert!(loaded.is_removed(manga));
    assert!(loaded.custom_lists[0].media_ids.is_empty());
    let next = loaded
        .add_manual("New", MediaKind::Manga, None, None)
        .unwrap();
    assert!(next > manga);
}

#[test]
fn v2_pending_edits_are_kept_local_when_the_edited_fields_are_unknown() {
    let directory = TestDirectory::new();
    let store = directory.store();
    // Written by the original v2 writer with one dirty and one clean entry.
    let bytes = include_bytes!("library-v2.rkyv");
    assert!(bytes.starts_with(LEGACY_HEADER));
    fs::write(store.path(), bytes).unwrap();

    let mut library = store.load().unwrap();
    assert_eq!(library.owner_id, Some(7));
    assert_eq!(library.custom_lists[0].media_ids, [11]);
    let dirty = library.entry(11).unwrap();
    assert!(dirty.sync_disabled && !dirty.pending_sync());
    assert_eq!(dirty.progress, 4);
    assert_eq!(dirty.score, 8.5);
    assert_eq!(dirty.notes, "Local notes from the old archive");
    let clean = library.entry(12).unwrap();
    assert!(!clean.sync_disabled && !clean.is_dirty());

    let entry = library.entry_mut(12).unwrap();
    entry.progress += 1;
    entry.mark_dirty(SyncFields::PROGRESS);
    store.save(&library).unwrap();
    assert!(fs::read(store.path()).unwrap().starts_with(LIBRARY_HEADER));
    let loaded = store.load().unwrap();
    assert_eq!(
        loaded.entry(11).unwrap().notes,
        "Local notes from the old archive"
    );
    assert!(loaded.entry(11).unwrap().sync_disabled);
    let entry = loaded.entry(12).unwrap();
    assert_eq!(entry.progress, 5);
    assert_eq!(entry.sync_fields, SyncFields::PROGRESS);
    assert!(entry.pending_sync());
}

#[test]
fn archive_round_trip_preserves_local_state_without_import_side_effects() {
    let directory = TestDirectory::new();
    let store = directory.store();
    assert!(store.load().unwrap().entries.is_empty());

    let mut library = Library::default();
    library.bind_owner(7).unwrap();
    library.last_synced = Some(321);
    let entry = library.add(&AnimePage {
        id: 11,
        title: "A title longer than an inline archived string".into(),
        media_type: Some(MediaKind::Manga),
        ..Default::default()
    });
    entry.status = ListStatus::Watching;
    entry.progress = 4;
    entry.last_watched_at = Some(123);
    entry.sync_fields = SyncFields::NONE;
    library.stamp_removed(22);
    let list_id = library.create_custom_list("Favorites").unwrap();
    assert!(library.set_custom_list_membership(list_id, 11, true));

    let backup = library.to_json().unwrap();
    store.save(&library).unwrap();
    assert!(fs::read(store.path()).unwrap().starts_with(LIBRARY_HEADER));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(store.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    let mut loaded = store.load().unwrap();
    assert_eq!(loaded.to_json().unwrap(), backup);
    assert!(loaded.bind_owner(8).is_err());

    let imported = Library::from_json(&backup).unwrap();
    assert_eq!(imported.owner_id, Some(7));
    assert_eq!(imported.last_synced, None);
    assert!(imported.entry(11).unwrap().pending_sync());
    assert_eq!(imported.custom_lists, library.custom_lists);

    loaded.last_synced = Some(456);
    store.save(&loaded).unwrap();
    assert_eq!(store.load().unwrap().last_synced, Some(456));
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn invalid_archives_and_legacy_json_are_not_overwritten() {
    let directory = TestDirectory::new();
    let store = directory.store();
    let library = Library::default();
    let legacy_json = library.to_json().unwrap();
    let mut unknown_version = LIBRARY_HEADER.to_vec();
    *unknown_version.last_mut().unwrap() = b'0';
    for (bytes, expected_error) in [
        (legacy_json.as_bytes(), "Unsupported library archive format"),
        (
            unknown_version.as_slice(),
            "Unsupported library archive format",
        ),
        (LIBRARY_HEADER.as_slice(), "Could not read library checksum"),
    ] {
        fs::write(store.path(), bytes).unwrap();
        assert!(store.load().unwrap_err().contains(expected_error));
        assert!(store.save(&library).is_err());
        assert_eq!(fs::read(store.path()).unwrap(), bytes);
    }
}

#[test]
fn structurally_valid_archive_still_requires_a_valid_owner() {
    let directory = TestDirectory::new();
    let store = directory.store();
    let invalid = Library {
        owner_id: Some(0),
        ..Default::default()
    };
    assert!(store.save(&invalid).unwrap_err().contains("owner ID"));
    assert!(!store.path().exists());

    let payload = rkyv::to_bytes::<ArchiveError>(&invalid).unwrap();
    let mut bytes = LIBRARY_HEADER.to_vec();
    bytes.extend_from_slice(&crate::persistence::digest(&payload));
    bytes.extend_from_slice(&payload);
    fs::write(store.path(), &bytes).unwrap();
    assert!(store.load().unwrap_err().contains("owner ID"));
    assert!(store.save(&Library::default()).is_err());
    assert_eq!(fs::read(store.path()).unwrap(), bytes);
}

#[test]
fn oversized_file_is_rejected_before_replacement() {
    let directory = TestDirectory::new();
    let store = directory.store();
    File::create(store.path())
        .unwrap()
        .set_len(MAX_LIBRARY_BYTES + 1)
        .unwrap();
    assert_eq!(store.load().unwrap_err(), LIBRARY_SIZE_ERROR);
    assert_eq!(
        store.save(&Library::default()).unwrap_err(),
        LIBRARY_SIZE_ERROR
    );
    assert_eq!(
        fs::metadata(store.path()).unwrap().len(),
        MAX_LIBRARY_BYTES + 1
    );
}

#[cfg(unix)]
#[test]
fn symlink_is_neither_followed_nor_replaced() {
    let directory = TestDirectory::new();
    let store = directory.store();
    let target = directory.0.join("target.rkyv");
    let library = Library::default();
    LibraryStore::at(target.clone()).save(&library).unwrap();
    let before = fs::read(&target).unwrap();
    std::os::unix::fs::symlink(&target, store.path()).unwrap();

    assert!(store.load().unwrap_err().contains("not a regular file"));
    assert!(store.save(&library).is_err());
    assert_eq!(fs::read_link(store.path()).unwrap(), target);
    assert_eq!(fs::read(&target).unwrap(), before);
}

#[test]
fn checksum_rejects_a_structurally_valid_library_edit() {
    let directory = TestDirectory::new();
    let store = directory.store();
    let library = Library {
        owner_id: Some(7),
        ..Default::default()
    };
    store.save(&library).unwrap();
    let mut bytes = fs::read(store.path()).unwrap();
    let other = Library {
        owner_id: Some(8),
        ..Default::default()
    };
    let other = rkyv::to_bytes::<ArchiveError>(&other).unwrap();
    bytes[LIBRARY_HEADER.len() + crate::persistence::DIGEST_LEN..].copy_from_slice(&other);
    fs::write(store.path(), &bytes).unwrap();
    assert!(store.load().unwrap_err().contains("checksum mismatch"));
    assert!(store.save(&library).is_err());
    assert_eq!(fs::read(store.path()).unwrap(), bytes);
}
