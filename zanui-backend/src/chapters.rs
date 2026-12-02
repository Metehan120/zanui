//! Local chapter discovery, associations, and persistent page progress.
use super::local_manga::{LocalManga, LocalMangaSource, SourceKind, same_file};
use directories::ProjectDirs;
use rkyv::{
    Archive, Deserialize, Serialize,
    rancor::Error,
    util::AlignedVec,
    with::{AsString, Identity, MapKV},
};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::Read,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const LIMIT: usize = 10_000;
const MAX_COVER_URL_BYTES: usize = 4096;
const VERSION: u32 = 1;
const MAX_STORE: u64 = 8 * 1024 * 1024;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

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
                    if scan_chapter_entry(
                        &scan
                            .root
                            .join(&scan.title_directory)
                            .join(&candidate.chapter_entry),
                    )
                    .as_ref()
                        == Ok(candidate)
                    {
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
        let dirs = ProjectDirs::from("dev", "zanui", "ZanUI")
            .ok_or("Local application data directory is unavailable")?;
        Ok(Self::at(dirs.data_local_dir().join("chapters_v1.rkyv")))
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChapterCandidate {
    pub kind: SourceKind,
    pub path: PathBuf,
    chapter_entry: std::ffi::OsString,
    fingerprint: SourceFingerprint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileFingerprint {
    len: u64,
    modified: Option<std::time::SystemTime>,
    created: Option<std::time::SystemTime>,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

impl FileFingerprint {
    fn from_metadata(metadata: &fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            created: metadata.created().ok(),
            #[cfg(unix)]
            identity: (
                metadata.dev(),
                metadata.ino(),
                metadata.ctime(),
                metadata.ctime_nsec(),
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SourceFingerprint {
    chapter: FileFingerprint,
    source: FileFingerprint,
    pages: BTreeMap<std::ffi::OsString, FileFingerprint>,
}
#[derive(Clone, Debug)]
pub struct ChapterDiscovery {
    /// Canonical selected root; discovery never searches outside its selected title directory.
    pub root: PathBuf,
    /// A single directory name relative to root.
    pub title_directory: PathBuf,
    pub candidates: BTreeMap<u32, ChapterCandidate>,
    pub conflicts: Vec<String>,
}
#[derive(Clone, Debug, Default)]
pub struct DiscoveryReport {
    pub added: Vec<u32>,
    pub reassociated: Vec<u32>,
    pub conflicts: Vec<String>,
}

fn no_symlinks(path: &Path) -> Result<(), String> {
    let mut current = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => return Err("Parent path components are not allowed".into()),
            Component::CurDir => continue,
            _ => current.push(component.as_os_str()),
        }
        if fs::symlink_metadata(&current)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_symlink()
        {
            return Err("Symlinks are not allowed in discovery paths".into());
        }
    }
    Ok(())
}

/// Scan exactly one named title directory under root. Numeric child directories may
/// contain direct images, a `raw` image directory, or one CBZ/ZIP file. Nothing is written.
pub fn scan_chapters(root: &Path, title_directory: &Path) -> Result<ChapterDiscovery, String> {
    if title_directory.components().count() != 1
        || !matches!(
            title_directory.components().next(),
            Some(Component::Normal(_))
        )
    {
        return Err("Title directory must be one directory name".into());
    }
    no_symlinks(root)?;
    let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    let title = root.join(title_directory);
    no_symlinks(&title)?;
    if !fs::symlink_metadata(&title)
        .map_err(|e| e.to_string())?
        .is_dir()
    {
        return Err("Title is not a directory".into());
    }
    let mut result = ChapterDiscovery {
        root,
        title_directory: title_directory.to_owned(),
        candidates: BTreeMap::new(),
        conflicts: Vec::new(),
    };
    let mut seen = std::collections::BTreeSet::new();
    for (index, item) in fs::read_dir(&title).map_err(|e| e.to_string())?.enumerate() {
        if index >= LIMIT {
            return Err("Too many title directory entries".into());
        }
        let item = item.map_err(|e| e.to_string())?;
        let entry_name = item.file_name();
        let path = item.path();
        let name = if chapter_file_kind(&path).is_some() {
            path.file_stem()
        } else {
            Some(entry_name.as_os_str())
        };
        let Some(name) = name.and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(digits) = chapter_digits(name) else {
            continue;
        };
        let Ok(number) = digits.parse::<u32>() else {
            result
                .conflicts
                .push(format!("Invalid chapter number: {name}"));
            continue;
        };
        if !seen.insert(number) {
            result.candidates.remove(&number);
            result
                .conflicts
                .push(format!("Duplicate chapter number: {number}"));
            continue;
        }
        match scan_chapter_entry(&path) {
            Ok(candidate) => {
                result.candidates.insert(number, candidate);
            }
            Err(e) => result.conflicts.push(format!("Chapter {number}: {e}")),
        }
    }
    Ok(result)
}

fn chapter_digits(name: &str) -> Option<&str> {
    let is_digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    if is_digits(name) {
        return Some(name);
    }
    // Prefer the explicit chapter suffix, not a number in the series title.
    let mut words = name.split_whitespace().rev();
    let digits = words.next()?;
    (is_digits(digits) && words.next()?.eq_ignore_ascii_case("chapter")).then_some(digits)
}

fn chapter_file_kind(path: &Path) -> Option<SourceKind> {
    let ext = path.extension()?.to_str()?;
    if ext.eq_ignore_ascii_case("cbz") || ext.eq_ignore_ascii_case("zip") {
        Some(SourceKind::Cbz)
    } else {
        None
    }
}

fn scan_chapter_entry(path: &Path) -> Result<ChapterCandidate, String> {
    no_symlinks(path)?;
    let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    let (kind, source) = if metadata.is_dir() {
        scan_directory(path)?
    } else if metadata.is_file()
        && let Some(kind) = chapter_file_kind(path)
    {
        (kind, path.to_owned())
    } else {
        return Err("Expected a chapter directory or CBZ/ZIP file".into());
    };
    let local = LocalManga::associate(kind, &source)?;
    let fingerprint = fingerprint_source(path, &source, kind)?;
    Ok(ChapterCandidate {
        kind,
        path: local.path,
        chapter_entry: path.file_name().ok_or("Invalid chapter entry")?.to_owned(),
        fingerprint,
    })
}

fn scan_directory(path: &Path) -> Result<(SourceKind, PathBuf), String> {
    let mut images = false;
    let mut raw = None;
    let mut files = Vec::new();
    for (index, entry) in fs::read_dir(path).map_err(|e| e.to_string())?.enumerate() {
        if index >= LIMIT {
            return Err("Too many directory entries".into());
        }
        let entry = entry.map_err(|e| e.to_string())?;
        let metadata = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
        if metadata.file_type().is_symlink() {
            return Err("Symlinks are not allowed".into());
        }
        if metadata.is_dir() && entry.file_name() == "raw" {
            raw = Some(entry.path());
        }
        if !metadata.is_file() {
            continue;
        }
        let p = entry.path();
        if super::local_manga::is_image(&p) {
            images = true;
        }
        if let Some(kind) = chapter_file_kind(&p) {
            files.push((kind, p));
        }
    }
    match (images, raw, files.len()) {
        (true, None, 0) => Ok((SourceKind::Folder, path.to_owned())),
        (false, Some(raw), 0) => Ok((SourceKind::Folder, raw)),
        (false, None, 1) => Ok(files.pop().unwrap()),
        _ => Err("Expected exactly one source: direct images, raw folder, or CBZ/ZIP file".into()),
    }
}

fn fingerprint_source(
    chapter: &Path,
    source: &Path,
    kind: SourceKind,
) -> Result<SourceFingerprint, String> {
    no_symlinks(source)?;
    let chapter_metadata = fs::symlink_metadata(chapter).map_err(|e| e.to_string())?;
    let metadata = fs::symlink_metadata(source).map_err(|e| e.to_string())?;
    if (!chapter_metadata.is_dir() && !(chapter == source && chapter_metadata.is_file()))
        || match kind {
            SourceKind::Folder => !metadata.is_dir(),
            SourceKind::Cbz => !metadata.is_file(),
        }
    {
        return Err("Source changed while scanning".into());
    }
    let mut pages = BTreeMap::new();
    if kind == SourceKind::Folder {
        for (index, entry) in fs::read_dir(source).map_err(|e| e.to_string())?.enumerate() {
            if index >= LIMIT {
                return Err("Too many directory entries".into());
            }
            let entry = entry.map_err(|e| e.to_string())?;
            let metadata = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
            if metadata.file_type().is_symlink() {
                return Err("Symlinks are not allowed".into());
            }
            if metadata.is_file() && super::local_manga::is_image(&entry.path()) {
                pages.insert(entry.file_name(), FileFingerprint::from_metadata(&metadata));
            }
        }
    }
    Ok(SourceFingerprint {
        chapter: FileFingerprint::from_metadata(&chapter_metadata),
        source: FileFingerprint::from_metadata(&metadata),
        pages,
    })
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
    fn chapter_file_kind_accepts_only_cbz_and_zip() {
        assert_eq!(chapter_file_kind(Path::new("1.CBZ")), Some(SourceKind::Cbz));
        assert_eq!(chapter_file_kind(Path::new("2.zip")), Some(SourceKind::Cbz));
        assert_eq!(chapter_file_kind(Path::new("3.pdf")), None);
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
