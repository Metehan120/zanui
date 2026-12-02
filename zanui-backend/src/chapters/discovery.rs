use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
};

use crate::local_manga::{LocalManga, SourceKind, is_image};

use super::LIMIT;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChapterCandidate {
    pub kind: SourceKind,
    pub path: PathBuf,
    chapter_entry: std::ffi::OsString,
    fingerprint: SourceFingerprint,
}

impl ChapterCandidate {
    pub(super) fn matches_rescan(&self, scan: &ChapterDiscovery) -> bool {
        scan_chapter_entry(
            &scan
                .root
                .join(&scan.title_directory)
                .join(&self.chapter_entry),
        )
        .as_ref()
            == Ok(self)
    }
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
        if is_image(&p) {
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
            if metadata.is_file() && is_image(&entry.path()) {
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

    #[test]
    fn chapter_file_kind_accepts_only_cbz_and_zip() {
        assert_eq!(chapter_file_kind(Path::new("1.CBZ")), Some(SourceKind::Cbz));
        assert_eq!(chapter_file_kind(Path::new("2.zip")), Some(SourceKind::Cbz));
        assert_eq!(chapter_file_kind(Path::new("3.pdf")), None);
    }
}
