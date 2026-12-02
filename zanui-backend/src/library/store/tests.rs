use std::{
    fs::{self, File},
    io::ErrorKind,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use rkyv::rancor::Error as ArchiveError;

use super::{LIBRARY_HEADER, LIBRARY_SIZE_ERROR, LibraryStore, MAX_LIBRARY_BYTES};
use crate::{
    cache::{AnimePage, MediaKind},
    library::{Library, ListStatus},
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
    entry.dirty = false;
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
