use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use directories::ProjectDirs;
use rkyv::{
    Archive, Deserialize, Serialize,
    rancor::Error,
    util::AlignedVec,
    with::{AsString, Identity, MapKV},
};

use crate::local_manga::{LocalManga, SourceKind, same_file};

use super::{ChapterCollection, ChapterManga};

const VERSION: u32 = 1;
const MAX_STORE: u64 = 8 * 1024 * 1024;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

// Keep the archive schema private to the store, including adapters for shared local manga types.
#[derive(Archive, Serialize, Deserialize)]
#[rkyv(remote = SourceKind)]
enum SourceKindDef {
    Folder,
    Cbz,
}

impl From<SourceKindDef> for SourceKind {
    fn from(value: SourceKindDef) -> Self {
        match value {
            SourceKindDef::Folder => Self::Folder,
            SourceKindDef::Cbz => Self::Cbz,
        }
    }
}

#[derive(Archive, Serialize, Deserialize)]
#[rkyv(remote = LocalManga)]
struct LocalMangaDef {
    #[rkyv(with = AsString)]
    path: PathBuf,
    #[rkyv(with = SourceKindDef)]
    source: SourceKind,
    page: usize,
    page_count: usize,
}

impl From<LocalMangaDef> for LocalManga {
    fn from(value: LocalMangaDef) -> Self {
        Self {
            path: value.path,
            source: value.source,
            page: value.page,
            page_count: value.page_count,
        }
    }
}

#[derive(Archive, Serialize, Deserialize)]
#[rkyv(remote = ChapterManga)]
struct ChapterMangaDef {
    title: String,
    total: Option<u32>,
    cover_url: Option<String>,
    #[rkyv(with = MapKV<Identity, LocalMangaDef>)]
    chapters: BTreeMap<u32, LocalManga>,
}

impl From<ChapterMangaDef> for ChapterManga {
    fn from(value: ChapterMangaDef) -> Self {
        Self {
            title: value.title,
            total: value.total,
            cover_url: value.cover_url,
            chapters: value.chapters,
        }
    }
}

#[derive(Archive, Serialize, Deserialize)]
struct Versioned {
    version: u32,
    #[rkyv(with = MapKV<Identity, ChapterMangaDef>)]
    entries: BTreeMap<i32, ChapterManga>,
}
impl Default for Versioned {
    fn default() -> Self {
        Self {
            version: VERSION,
            entries: BTreeMap::new(),
        }
    }
}

/// Failure before commit, or a successful replacement whose directory sync failed.
#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("Chapter store update was not committed: {0}")]
    NotCommitted(String),
    #[error("Chapter store update was committed, but durability is uncertain: {0}")]
    CommittedButNotDurable(String),
}

pub struct ChapterStore {
    path: PathBuf,
}
impl ChapterStore {
    pub fn open() -> Result<Self, String> {
        Self::open_namespace(false)
    }
    pub fn open_manual() -> Result<Self, String> {
        Self::open_namespace(true)
    }
    fn open_namespace(manual: bool) -> Result<Self, String> {
        let dirs = ProjectDirs::from("dev", "zanui", "ZanUI")
            .ok_or("Local application data directory is unavailable")?;
        let root = dirs.data_local_dir();
        Ok(Self::at(if manual {
            root.join("manual_reader").join("chapters_v1.rkyv")
        } else {
            root.join("chapters_v1.rkyv")
        }))
    }
    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn load(&self) -> Result<ChapterCollection, String> {
        let data = self.load_data()?;
        if data.version != VERSION {
            return Err("Unsupported chapter store version".into());
        }
        let collection = ChapterCollection {
            entries: data.entries,
        };
        collection.validate()?;
        Ok(collection)
    }
    /// Runs under a permanent sibling lock. On CommittedButNotDurable, reload before retrying.
    pub fn update<T>(
        &self,
        edit: impl FnOnce(&mut ChapterCollection) -> Result<T, String>,
    ) -> Result<T, UpdateError> {
        let _lock = self.lock().map_err(UpdateError::NotCommitted)?;
        let mut collection = self.load().map_err(UpdateError::NotCommitted)?;
        let result = edit(&mut collection).map_err(UpdateError::NotCommitted)?;
        collection.validate().map_err(UpdateError::NotCommitted)?;
        self.write_replacement(&Versioned {
            version: VERSION,
            entries: collection.entries,
        })
        .map_err(UpdateError::NotCommitted)?;
        #[cfg(unix)]
        File::open(
            self.path()
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )
        .and_then(|f| f.sync_all())
        .map_err(|e| UpdateError::CommittedButNotDurable(e.to_string()))?;
        Ok(result)
    }

    fn load_data(&self) -> Result<Versioned, String> {
        let metadata = match fs::symlink_metadata(&self.path) {
            Ok(m) if m.is_file() => m,
            Ok(_) => return Err("Chapter store is not a regular file".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Versioned::default());
            }
            Err(e) => return Err(format!("Could not inspect chapter store: {e}")),
        };
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(0x20000 | 0x800);
        }
        let file = options
            .open(&self.path)
            .map_err(|e| format!("Could not open chapter store: {e}"))?;
        let opened = file.metadata().map_err(|e| e.to_string())?;
        let current = fs::symlink_metadata(&self.path).map_err(|e| e.to_string())?;
        if !opened.is_file()
            || !current.is_file()
            || !same_file(&metadata, &opened)
            || !same_file(&current, &opened)
        {
            return Err("Chapter store changed while opening".into());
        }
        let mut bytes = AlignedVec::<16>::new();
        bytes
            .extend_from_reader(&mut file.take(MAX_STORE + 1))
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_STORE {
            return Err("Chapter store is too large".into());
        }
        let payload = crate::persistence::archive_payload(&bytes)?;
        rkyv::from_bytes::<Versioned, Error>(payload)
            .map_err(|e| format!("Invalid chapter store: {e}"))
    }

    fn lock(&self) -> Result<File, String> {
        let parent = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent).map_err(|e| format!("Could not create store directory: {e}"))?;
        let mut name = OsString::from(
            self.path
                .file_name()
                .ok_or("Store path must have a file name")?,
        );
        name.push(".lock");
        let path = parent.join(name);
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(0x20000 | 0x800);
        }
        let file = options
            .open(&path)
            .map_err(|e| format!("Could not open chapter store lock: {e}"))?;
        let opened = file.metadata().map_err(|e| e.to_string())?;
        let current = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if !opened.is_file() || !current.is_file() || !same_file(&opened, &current) {
            return Err("Chapter store lock is not a stable regular file".into());
        }
        file.lock()
            .map_err(|e| format!("Could not lock chapter store: {e}"))?;
        let current = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if !current.is_file() || !same_file(&opened, &current) {
            return Err("Chapter store lock changed while locking".into());
        }
        Ok(file)
    }

    fn write_replacement(&self, data: &Versioned) -> Result<(), String> {
        let bytes = rkyv::to_bytes::<Error>(data).map_err(|e| e.to_string())?;
        if (bytes.len() + crate::persistence::ARCHIVE_OVERHEAD) as u64 > MAX_STORE {
            return Err("Chapter store is too large".into());
        }
        self.load()?;
        let parent = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let filename = self
            .path
            .file_name()
            .ok_or("Store path must have a file name")?;
        let mut temp = None;
        for _ in 0..128 {
            let mut name = OsString::from(".");
            name.push(filename);
            name.push(format!(
                ".{}.{}.tmp",
                std::process::id(),
                TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
            let path = parent.join(name);
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(&path) {
                Ok(file) => {
                    temp = Some((path, file));
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("Could not create temporary store: {e}")),
            }
        }
        let (path, mut file) = temp.ok_or("Could not create temporary store")?;
        let result = (|| -> Result<(), String> {
            crate::persistence::write_archive(&mut file, &bytes)
                .and_then(|_| file.sync_all())
                .map_err(|e| e.to_string())?;
            drop(file);
            self.load()?;
            fs::rename(&path, &self.path).map_err(|e| e.to_string())?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(path);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn chapter_archive_round_trips_and_invalid_files_are_not_replaced() {
        let dir = std::env::temp_dir().join(format!(
            "zanui-chapter-archive-{}-{}",
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let temp = TempDir(dir);
        let store = ChapterStore::at(temp.0.join("chapters.rkyv"));
        let expected = store
            .update(|collection| {
                collection.register(1, "Manga", Some(3))?;
                let manga = collection.entries.get_mut(&1).unwrap();
                manga.cover_url = Some("https://example.com/cover.png".into());
                for (index, source) in [SourceKind::Folder, SourceKind::Cbz]
                    .into_iter()
                    .enumerate()
                {
                    manga.chapters.insert(
                        index as u32 + 1,
                        LocalManga {
                            path: temp.0.join(format!("chapter-{index}")),
                            source,
                            page: index,
                            page_count: 3,
                        },
                    );
                }
                Ok(collection.clone())
            })
            .unwrap();
        assert_eq!(store.load().unwrap(), expected);

        let valid = fs::read(store.path()).unwrap();
        let bad_version = rkyv::to_bytes::<Error>(&Versioned {
            version: VERSION + 1,
            entries: expected.entries,
        })
        .unwrap();
        let mut bad_version_archive = Vec::new();
        crate::persistence::write_archive(&mut bad_version_archive, &bad_version).unwrap();
        let mut corrupt = valid.clone();
        corrupt[crate::persistence::ARCHIVE_MAGIC.len()] ^= 1;
        for contents in [b"bad".as_slice(), bad_version_archive.as_slice(), &corrupt] {
            fs::write(store.path(), contents).unwrap();
            assert!(store.load().is_err());
            assert!(matches!(
                store.update::<()>(|_| panic!("invalid store must not be edited")),
                Err(UpdateError::NotCommitted(_))
            ));
            assert_eq!(fs::read(store.path()).unwrap(), contents);
        }
        fs::write(store.path(), valid).unwrap();
        assert!(matches!(
            store.update(|collection| collection.register(0, "Invalid", None)),
            Err(UpdateError::NotCommitted(_))
        ));
        assert!(store.load().is_ok());
    }
}
