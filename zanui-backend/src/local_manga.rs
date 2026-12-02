//! Local manga sources and page-level progress, independent of AniList progress.
use super::pdf_manga::PdfManga;
use rayon::prelude::ParallelSliceMut;
use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    fs::{self, File, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
};

const MAX_ENTRIES: usize = 10_000;
const PARALLEL_SORT_MIN_PAGES: usize = 2048;
const MAX_PAGE: u64 = 64 * 1024 * 1024;
const MAX_TOTAL: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LocalManga {
    /// Absolute path to the original source; it is never copied or modified.
    pub path: PathBuf,
    pub source: SourceKind,
    /// Zero-based page index.
    pub page: usize,
    pub page_count: usize,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Folder,
    Cbz,
    Pdf,
}

impl LocalManga {
    pub(super) fn validate(&self) -> Result<(), String> {
        if !self.path.is_absolute()
            || self.path.to_str().is_none()
            || self.page_count == 0
            || self.page_count > MAX_ENTRIES
            || self.page >= self.page_count
        {
            return Err("Invalid local manga metadata".into());
        }
        Ok(())
    }

    pub(super) fn associate(kind: SourceKind, path: &Path) -> Result<Self, String> {
        match kind {
            SourceKind::Folder => Self::from_folder(path),
            SourceKind::Cbz => Self::from_cbz(path),
            SourceKind::Pdf => Self::from_pdf(path),
        }
    }

    fn from_folder(path: &Path) -> Result<Self, String> {
        let path = fs::canonicalize(path).map_err(|e| format!("Could not resolve folder: {e}"))?;
        if path.to_str().is_none() {
            return Err("Folder path is not UTF-8".into());
        }
        let folder = ImageFolder::open(&path)?;
        Ok(Self {
            path,
            source: SourceKind::Folder,
            page: 0,
            page_count: folder.page_count(),
        })
    }

    fn from_cbz(path: &Path) -> Result<Self, String> {
        let original = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if !original.is_file() {
            return Err("Archive is not a regular file or is a symlink".into());
        }
        let canonical =
            fs::canonicalize(path).map_err(|e| format!("Could not resolve archive: {e}"))?;
        if canonical.to_str().is_none() {
            return Err("Archive path is not UTF-8".into());
        }
        let archive = ImageArchive::open(&canonical)?;
        let current = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if !unchanged_file(&original, &archive.metadata) || !unchanged_file(&original, &current) {
            return Err("Archive changed while associating".into());
        }
        let path = canonical;
        Ok(Self {
            path,
            source: SourceKind::Cbz,
            page: 0,
            page_count: archive.page_count(),
        })
    }

    fn from_pdf(path: &Path) -> Result<Self, String> {
        let original = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if !original.is_file() {
            return Err("PDF is not a regular file or is a symlink".into());
        }
        let canonical =
            fs::canonicalize(path).map_err(|e| format!("Could not resolve PDF: {e}"))?;
        if canonical.to_str().is_none() {
            return Err("PDF path is not UTF-8".into());
        }
        let before = fs::symlink_metadata(&canonical).map_err(|e| e.to_string())?;
        if !unchanged_file(&original, &before) {
            return Err("PDF changed while associating".into());
        }
        let pdf = PdfManga::open(&canonical)?;
        let current = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        let resolved = fs::symlink_metadata(&canonical).map_err(|e| e.to_string())?;
        if !unchanged_file(&original, &current) || !unchanged_file(&original, &resolved) {
            return Err("PDF changed while associating".into());
        }
        Ok(Self {
            path: canonical,
            source: SourceKind::Pdf,
            page: 0,
            page_count: pdf.page_count(),
        })
    }

    pub(super) fn open_source(&self) -> Result<LocalMangaSource, String> {
        let source = match self.source {
            SourceKind::Folder => LocalMangaSource::Folder(ImageFolder::open(&self.path)?),
            SourceKind::Cbz => LocalMangaSource::Cbz(ImageArchive::open(&self.path)?),
            SourceKind::Pdf => LocalMangaSource::Pdf(PdfManga::open(&self.path)?),
        };
        if source.page_count() != self.page_count {
            return Err("Local manga page count changed; re-associate the source".into());
        }
        Ok(source)
    }
}

pub(crate) fn is_image(path: &Path) -> bool {
    path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
        ["jpg", "jpeg", "png", "webp", "gif"]
            .iter()
            .any(|ext| s.eq_ignore_ascii_case(ext))
    })
}

/// Page reader for a directory, ZIP archive, or PDF.
pub enum LocalMangaSource {
    Folder(ImageFolder),
    Cbz(ImageArchive),
    Pdf(PdfManga),
}

impl LocalMangaSource {
    pub fn page_count(&self) -> usize {
        match self {
            Self::Folder(f) => f.page_count(),
            Self::Cbz(f) => f.page_count(),
            Self::Pdf(f) => f.page_count(),
        }
    }
    pub fn page_name(&self, page: usize) -> Option<&str> {
        match self {
            Self::Folder(f) => f.page_name(page),
            Self::Cbz(f) => f.page_name(page),
            Self::Pdf(f) => f.page_name(page),
        }
    }
    pub fn read_page(&mut self, page: usize) -> Result<Vec<u8>, String> {
        match self {
            Self::Folder(f) => f.read_page(page),
            Self::Cbz(f) => f.read_page(page),
            Self::Pdf(f) => f.read_page(page),
        }
    }
}

/// A ZIP archive whose image entries are read without extracting them.
pub struct ImageArchive {
    path: PathBuf,
    file: File,
    metadata: fs::Metadata,
    archive: zip::ZipArchive<File>,
    pages: Vec<(String, usize, u64)>,
}

fn unchanged_file(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    if !a.is_file()
        || !b.is_file()
        || !same_file(a, b)
        || a.len() != b.len()
        || a.modified().ok() != b.modified().ok()
    {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if a.ctime() != b.ctime() || a.ctime_nsec() != b.ctime_nsec() {
            return false;
        }
    }
    true
}

impl ImageArchive {
    pub fn open(path: &Path) -> Result<Self, String> {
        let before =
            fs::symlink_metadata(path).map_err(|e| format!("Could not inspect archive: {e}"))?;
        if !before.is_file() || before.len() > MAX_TOTAL {
            return Err("Archive is not a regular file or exceeds the size limit".into());
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(0x20000 | 0x800);
        }
        let file = options
            .open(path)
            .map_err(|e| format!("Could not open archive: {e}"))?;
        let opened = file.metadata().map_err(|e| e.to_string())?;
        let current = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if !unchanged_file(&before, &opened) || !unchanged_file(&opened, &current) {
            return Err("Archive changed while opening".into());
        }
        let reader = file.try_clone().map_err(|e| e.to_string())?;
        let mut archive =
            zip::ZipArchive::new(reader).map_err(|e| format!("Invalid ZIP archive: {e}"))?;
        if archive.len() > MAX_ENTRIES {
            return Err("Archive has too many entries".into());
        }
        let mut names = std::collections::BTreeSet::new();
        let mut pages = Vec::new();
        let mut total = 0u64;
        for index in 0..archive.len() {
            let entry = archive
                .by_index(index)
                .map_err(|e| format!("Invalid ZIP entry: {e}"))?;
            let name = std::str::from_utf8(entry.name_raw())
                .map_err(|_| "Archive entry name is not UTF-8")?;
            let name_without_slash = name.strip_suffix('/').unwrap_or(name);
            if name_without_slash.is_empty()
                || name.contains('\\')
                || name.contains(':')
                || name_without_slash
                    .split('/')
                    .any(|part| part.is_empty() || part == "." || part == "..")
                || entry.enclosed_name().is_none()
            {
                return Err("Unsafe archive entry name".into());
            }
            if !names.insert(name_without_slash.to_owned()) {
                return Err("Duplicate archive entry name".into());
            }
            if entry
                .unix_mode()
                .is_some_and(|mode| mode & 0o170000 == 0o120000)
            {
                return Err("Archive symlinks are not supported".into());
            }
            if entry.encrypted() {
                return Err("Encrypted archive entries are not supported".into());
            }
            if !entry.is_dir() {
                total = total
                    .checked_add(entry.size())
                    .ok_or("Archive size overflow")?;
                if total > MAX_TOTAL {
                    return Err("Archive size limit exceeded".into());
                }
                if is_image(Path::new(name)) {
                    if entry.size() > MAX_PAGE {
                        return Err("Archive page size limit exceeded".into());
                    }
                    pages.push((name.to_owned(), index, entry.size()));
                }
            }
        }
        if pages.is_empty() {
            return Err("Archive contains no supported image pages".into());
        }
        sort_pages(&mut pages, |page| &page.0);
        let result = Self {
            path: path.to_owned(),
            file,
            metadata: opened,
            archive,
            pages,
        };
        result.check_unchanged()?;
        Ok(result)
    }

    fn check_unchanged(&self) -> Result<(), String> {
        let current = fs::symlink_metadata(&self.path)
            .map_err(|e| format!("Could not inspect archive: {e}"))?;
        let opened = self.file.metadata().map_err(|e| e.to_string())?;
        if !unchanged_file(&self.metadata, &opened) || !unchanged_file(&opened, &current) {
            return Err("Archive changed while reading".into());
        }
        Ok(())
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }
    pub fn page_name(&self, page: usize) -> Option<&str> {
        self.pages.get(page).map(|p| p.0.as_str())
    }
    pub fn read_page(&mut self, page: usize) -> Result<Vec<u8>, String> {
        let (_, index, size) = self.pages.get(page).ok_or("Page index out of range")?;
        let (index, size) = (*index, *size);
        self.check_unchanged()?;
        let mut bytes = Vec::new();
        self.archive
            .by_index(index)
            .map_err(|e| format!("Could not open archive page: {e}"))?
            .take(MAX_PAGE + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Could not read archive page: {e}"))?;
        if bytes.len() as u64 > MAX_PAGE || bytes.len() as u64 != size {
            return Err("Archive page size mismatch or limit exceeded".into());
        }
        self.check_unchanged()?;
        Ok(bytes)
    }
}

/// A non-recursive directory of naturally sorted image files.
pub struct ImageFolder {
    path: PathBuf,
    directory: File,
    pages: Vec<(String, fs::Metadata)>,
}

impl ImageFolder {
    pub fn open(path: &Path) -> Result<Self, String> {
        let metadata =
            fs::symlink_metadata(path).map_err(|e| format!("Could not inspect folder: {e}"))?;
        if !metadata.is_dir() {
            return Err("Folder is not a directory or is a symlink".into());
        }
        let directory = File::open(path).map_err(|e| format!("Could not open folder: {e}"))?;
        let opened = directory.metadata().map_err(|e| e.to_string())?;
        let current = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if !opened.is_dir()
            || !current.is_dir()
            || !same_file(&metadata, &opened)
            || !same_file(&current, &opened)
        {
            return Err("Folder changed while opening".into());
        }
        let mut folder = Self {
            path: path.to_owned(),
            directory,
            pages: Vec::new(),
        };
        let mut total = 0u64;
        let mut count = 0usize;
        for entry in fs::read_dir(folder.directory_path())
            .map_err(|e| format!("Could not read folder: {e}"))?
        {
            count += 1;
            if count > MAX_ENTRIES {
                return Err("Folder has too many entries".into());
            }
            let entry = entry.map_err(|e| format!("Could not read folder entry: {e}"))?;
            let metadata = fs::symlink_metadata(entry.path()).map_err(|e| e.to_string())?;
            if metadata.file_type().is_symlink() {
                return Err("Folder symlinks are not supported".into());
            }
            if !metadata.is_file() {
                continue;
            }
            total = total
                .checked_add(metadata.len())
                .ok_or("Folder size overflow")?;
            if total > MAX_TOTAL {
                return Err("Folder size limit exceeded".into());
            }
            if is_image(&entry.path()) {
                if metadata.len() > MAX_PAGE {
                    return Err("Folder page size limit exceeded".into());
                }
                let name = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| "Image filename is not UTF-8")?;
                folder.pages.push((name, metadata));
            }
        }
        if folder.pages.is_empty() {
            return Err("Folder contains no supported image pages".into());
        }
        sort_pages(&mut folder.pages, |page| &page.0);
        Ok(folder)
    }

    fn directory_path(&self) -> PathBuf {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            PathBuf::from(format!("/proc/self/fd/{}", self.directory.as_raw_fd()))
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.path.clone()
        }
    }
    pub fn page_count(&self) -> usize {
        self.pages.len()
    }
    pub fn page_name(&self, page: usize) -> Option<&str> {
        self.pages.get(page).map(|p| p.0.as_str())
    }
    /// Read encoded bytes, rejecting replaced files and enforcing the size limit again.
    pub fn read_page(&mut self, page: usize) -> Result<Vec<u8>, String> {
        let (name, expected) = self.pages.get(page).ok_or("Page index out of range")?;
        let directory = fs::symlink_metadata(&self.path)
            .map_err(|e| format!("Could not inspect folder: {e}"))?;
        if !directory.is_dir()
            || !same_file(
                &directory,
                &self.directory.metadata().map_err(|e| e.to_string())?,
            )
        {
            return Err("Folder changed while reading".into());
        }
        let path = self.directory_path().join(name);
        let before = fs::symlink_metadata(&path)
            .map_err(|e| format!("Could not inspect folder page: {e}"))?;
        if !before.is_file() || !same_file(expected, &before) {
            return Err("Folder page changed".into());
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(0x20000 | 0x800);
        }
        let file = options
            .open(&path)
            .map_err(|e| format!("Could not open folder page: {e}"))?;
        let opened = file.metadata().map_err(|e| e.to_string())?;
        let current = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if !opened.is_file()
            || !current.is_file()
            || !same_file(&before, &opened)
            || !same_file(&current, &opened)
        {
            return Err("Folder page changed while opening".into());
        }
        let mut bytes = Vec::new();
        file.take(MAX_PAGE + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Could not read folder page: {e}"))?;
        if bytes.len() as u64 > MAX_PAGE {
            return Err("Folder page size limit exceeded".into());
        }
        Ok(bytes)
    }
}

fn sort_pages<T: Send>(pages: &mut [T], name: impl Fn(&T) -> &str + Sync) {
    let compare = |a: &T, b: &T| natural_cmp(name(a), name(b));
    if pages.len() >= PARALLEL_SORT_MIN_PAGES {
        pages.par_sort_by(compare);
    } else {
        pages.sort_by(compare);
    }
}

fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (a_bytes, b_bytes) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a_bytes.len() && j < b_bytes.len() {
        if a_bytes[i].is_ascii_digit() && b_bytes[j].is_ascii_digit() {
            let (start_i, start_j) = (i, j);
            while i < a_bytes.len() && a_bytes[i].is_ascii_digit() {
                i += 1;
            }
            while j < b_bytes.len() && b_bytes[j].is_ascii_digit() {
                j += 1;
            }
            let x = a[start_i..i].trim_start_matches('0');
            let y = b[start_j..j].trim_start_matches('0');
            let ord = x.len().cmp(&y.len()).then_with(|| x.cmp(y));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            let ord = a_bytes[i]
                .to_ascii_lowercase()
                .cmp(&b_bytes[j].to_ascii_lowercase());
            if ord != Ordering::Equal {
                return ord;
            }
            i += 1;
            j += 1;
        }
    }
    (a_bytes.len() - i)
        .cmp(&(b_bytes.len() - j))
        .then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_page_sort_preserves_natural_order() {
        let mut pages: Vec<_> = (0..PARALLEL_SORT_MIN_PAGES)
            .rev()
            .map(|index| format!("Page {index}.jpg"))
            .collect();
        sort_pages(&mut pages, String::as_str);
        assert!(pages.iter().enumerate().all(|(index, name)| {
            name.strip_prefix("Page ")
                .and_then(|name| name.strip_suffix(".jpg"))
                .and_then(|index| index.parse::<usize>().ok())
                == Some(index)
        }));
    }
}

pub(super) fn same_file(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        a.dev() == b.dev() && a.ino() == b.ino()
    }
    #[cfg(not(unix))]
    {
        let _ = (a, b);
        true
    }
}
