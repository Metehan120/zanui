use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use directories::ProjectDirs;
use rkyv::{rancor::Error as ArchiveError, util::AlignedVec};

use super::{ArchivedLibrary, Library, LibraryStore, STATUSES, Statuses, SyncFields};

const LIBRARY_HEADER: &[u8; 15] = b"ZANUI-LIBRARY-3";
const LEGACY_HEADER: &[u8; 15] = b"ZANUI-LIBRARY-2";
const MAX_LIBRARY_BYTES: u64 = 64 * 1024 * 1024;
const LIBRARY_SIZE_ERROR: &str = "Library file exceeds the 64 MiB size limit";

fn statuses_of(library: &Library) -> Arc<Statuses> {
    let entries = library.entries.iter();
    Arc::new(
        entries
            .map(|entry| (entry.media_id, entry.status))
            .collect(),
    )
}

impl LibraryStore {
    pub fn open() -> Result<Self, String> {
        Self::open_local(false)
    }

    pub fn open_manual() -> Result<Self, String> {
        Self::open_local(true)
    }

    fn open_local(manual: bool) -> Result<Self, String> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Persistence);
        let directories = ProjectDirs::from("dev", "zanui", "ZanUI")
            .ok_or_else(|| "Local application data directory is unavailable".to_string())?;
        let directory = directories.data_local_dir();
        let store = if manual {
            Self::manual_at(directory.join("library_manual.rkyv"))
        } else {
            Self {
                published: true,
                ..Self::at(directory.join("library.rkyv"))
            }
        };
        store.create_parent()?;
        Ok(store)
    }

    /// Use an explicit file path, without touching the filesystem until load/save.
    pub fn at(path: PathBuf) -> Self {
        Self {
            path,
            manual: false,
            published: false,
        }
    }

    pub fn manual_at(path: PathBuf) -> Self {
        Self {
            path,
            manual: true,
            published: false,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<Library, String> {
        self.with_archive(|archived| {
            let mut library = rkyv::deserialize::<Library, ArchiveError>(archived)
                .map_err(|error| format!("Could not deserialize library archive: {error}"))?;
            for entry in &mut library.entries {
                if entry.sync_fields == SyncFields::LEGACY_DIRTY {
                    // No way to recover edit intent from a v2 dirty bit. Retain
                    // the values locally without letting a push or pull replace them.
                    entry.sync_fields = SyncFields::NONE;
                    entry.sync_disabled = true;
                }
            }
            Ok(library)
        })
        .map(Option::unwrap_or_default)
        .inspect(|library| {
            // A save that finished since this file was read knows better.
            if self.published && STATUSES.load().is_none() {
                STATUSES.compare_and_swap(&None::<Arc<Statuses>>, Some(statuses_of(library)));
            }
        })
    }

    /// Borrow a validated library without allocating an owned library. The archive
    /// is backed by one aligned read buffer and lives only for the visit.
    pub fn with_archive<T>(
        &self,
        visit: impl FnOnce(&ArchivedLibrary) -> Result<T, String>,
    ) -> Result<Option<T>, String> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Persistence);
        let metadata = match fs::symlink_metadata(&self.path) {
            Ok(metadata) if !metadata.file_type().is_file() => {
                return Err(format!(
                    "Library path is not a regular file: {}",
                    self.path.display()
                ));
            }
            Ok(metadata) => metadata,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(format!(
                    "Could not inspect library {}: {error}",
                    self.path.display()
                ));
            }
        };
        self.load_verified(&metadata, visit).map(Some)
    }

    fn load_verified<T>(
        &self,
        expected: &fs::Metadata,
        visit: impl FnOnce(&ArchivedLibrary) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // Reject substituted symlinks and avoid blocking on substituted FIFOs.
            options.custom_flags(0x20000 | 0x800); // O_NOFOLLOW | O_NONBLOCK
        }
        let file = options
            .open(&self.path)
            .map_err(|error| format!("Could not open library {}: {error}", self.path.display()))?;
        let opened = file
            .metadata()
            .map_err(|error| format!("Could not inspect opened library: {error}"))?;
        let current = fs::symlink_metadata(&self.path)
            .map_err(|error| format!("Library path changed while opening: {error}"))?;
        if !opened.is_file()
            || !current.is_file()
            || !same_file(expected, &opened)
            || !same_file(&current, &opened)
        {
            return Err("Library file changed while opening".into());
        }
        if opened.len() > MAX_LIBRARY_BYTES {
            return Err(LIBRARY_SIZE_ERROR.into());
        }
        read_library(file, self.manual, visit)
            .map_err(|error| format!("Could not load library {}: {error}", self.path.display()))
    }

    /// Refuse to overwrite unreadable or corrupt user data, even when the caller
    /// has recovered to an empty in-memory library after a failed load.
    pub fn save(&self, library: &Library) -> Result<(), String> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Persistence);
        library.validate_for_store(self.manual)?;
        let bytes = rkyv::to_bytes::<ArchiveError>(library)
            .map_err(|error| format!("Could not serialize library archive: {error}"))?;
        if bytes.len() as u64
            > MAX_LIBRARY_BYTES - (LIBRARY_HEADER.len() + crate::persistence::DIGEST_LEN) as u64
        {
            return Err(LIBRARY_SIZE_ERROR.into());
        }

        self.with_archive(|_| Ok(()))?;
        self.create_parent()?;
        let (temporary_path, mut temporary) = self.temporary_file()?;
        let result = (|| -> std::io::Result<()> {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                temporary.set_permissions(fs::Permissions::from_mode(0o600))?;
            }
            temporary.write_all(LIBRARY_HEADER)?;
            temporary.write_all(&crate::persistence::digest(&bytes))?;
            temporary.write_all(&bytes)?;
            temporary.sync_all()?;
            drop(temporary);
            fs::rename(&temporary_path, &self.path)?;
            #[cfg(unix)]
            File::open(self.parent())?.sync_all()?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary_path);
        }
        result
            .map_err(|error| format!("Could not save library {}: {error}", self.path.display()))?;
        if self.published {
            STATUSES.store(Some(statuses_of(library)));
        }
        Ok(())
    }

    fn parent(&self) -> &Path {
        self.path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    }

    fn create_parent(&self) -> Result<(), String> {
        fs::create_dir_all(self.parent()).map_err(|error| {
            format!(
                "Could not create library directory {}: {error}",
                self.parent().display()
            )
        })
    }

    fn temporary_file(&self) -> Result<(PathBuf, File), String> {
        static NEXT_TEMPORARY: AtomicU64 = AtomicU64::new(0);
        let filename = self
            .path
            .file_name()
            .ok_or_else(|| "Library path must have a file name".to_string())?;
        for _ in 0..32 {
            let mut name = OsString::from(".");
            name.push(filename);
            name.push(format!(
                ".{}-{}.tmp",
                std::process::id(),
                NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed)
            ));
            let path = self.path.with_file_name(name);
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(&path) {
                Ok(file) => return Ok((path, file)),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(format!(
                        "Could not create temporary library file {}: {error}",
                        path.display()
                    ));
                }
            }
        }
        Err("Could not create a unique temporary library file".into())
    }
}

fn same_file(first: &fs::Metadata, second: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        first.dev() == second.dev() && first.ino() == second.ino()
    }
    #[cfg(not(unix))]
    {
        let _ = (first, second);
        true
    }
}

fn read_library<T>(
    mut reader: impl Read,
    manual: bool,
    visit: impl FnOnce(&ArchivedLibrary) -> Result<T, String>,
) -> Result<T, String> {
    let mut header = [0; LIBRARY_HEADER.len()];
    reader
        .read_exact(&mut header)
        .map_err(|error| format!("Could not read library archive header: {error}"))?;
    let legacy = &header == LEGACY_HEADER;
    if !legacy && &header != LIBRARY_HEADER {
        return Err("Unsupported library archive format".into());
    }

    let mut checksum = [0; crate::persistence::DIGEST_LEN];
    reader
        .read_exact(&mut checksum)
        .map_err(|error| format!("Could not read library checksum: {error}"))?;

    // Read the payload separately so its alignment does not depend on the header.
    let max_payload = MAX_LIBRARY_BYTES - (LIBRARY_HEADER.len() + checksum.len()) as u64;
    let mut bytes = AlignedVec::<16>::new();
    std::io::copy(&mut reader.take(max_payload + 1), &mut bytes)
        .map_err(|error| format!("Could not read library archive: {error}"))?;
    if bytes.len() as u64 > max_payload {
        return Err(LIBRARY_SIZE_ERROR.into());
    }
    if crate::persistence::digest(&bytes) != checksum {
        return Err("Library file checksum mismatch".into());
    }
    let archived = rkyv::access::<ArchivedLibrary, ArchiveError>(&bytes)
        .map_err(|error| format!("Invalid library archive: {error}"))?;
    let allowed = if legacy {
        SyncFields::LEGACY_DIRTY.0
    } else {
        SyncFields::all_for(true).0
    };
    if archived
        .entries
        .iter()
        .any(|entry| entry.sync_fields.0 & !allowed != 0)
    {
        return Err("Invalid library sync fields".into());
    }
    archived.validate(manual)?;
    visit(archived)
}

#[cfg(test)]
mod tests;
