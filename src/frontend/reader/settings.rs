use crate::frontend::i18n::tr;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, Metadata, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

use rkyv::{Archive, Deserialize, Serialize, rancor::Error, util::AlignedVec};
use sha2::{Digest, Sha256};
use zanui::backend::chapters::ChapterStore;

use super::{Fit, Reader, SAVE_DELAY};

const MAX_SETTINGS_BYTES: u64 = 256 * 1024;
const MAX_REMEMBERED_MANGA: usize = 10_000;
const MAX_ONLINE_POSITIONS: usize = 1024;
const MAX_ONLINE_RESUMES: usize = 128;
// Keep the existing settings path; the checksummed payload identifies its layout.
const RESUME_HEADER: &[u8; 16] = b"ZANUI-READER-V2\0";
pub(super) static SETTINGS_TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Archive, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct OnlineResume {
    pub(super) provider_id: String,
    pub(super) title_id: String,
    pub(super) title: String,
    pub(super) chapter_id: String,
    pub(super) opened_at: u64,
}

impl OnlineResume {
    fn valid(&self) -> bool {
        let mut bytes = self.provider_id.bytes();
        self.provider_id.len() <= 64
            && bytes.next().is_some_and(|b| b.is_ascii_lowercase())
            && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && [
                (&self.title_id, 256),
                (&self.chapter_id, 256),
                (&self.title, 512),
            ]
            .into_iter()
            .all(|(value, limit)| {
                value.len() <= limit
                    && !value.trim().is_empty()
                    && !value.chars().any(char::is_control)
            })
    }
}

#[derive(Archive, Serialize, Deserialize)]
struct ReaderSettingsV1 {
    version: u32,
    fit: Fit,
    zoom: f32,
    rtl: bool,
    last_chapters: BTreeMap<i32, u32>,
    webtoon_manga: BTreeSet<i32>,
    online_positions: BTreeMap<String, usize>,
}

#[derive(Clone, Debug, Archive, Serialize, Deserialize)]
pub(super) struct ReaderSettings {
    version: u32,
    pub(super) fit: Fit,
    pub(super) zoom: f32,
    pub(super) rtl: bool,
    pub(super) last_chapters: BTreeMap<i32, u32>,
    webtoon_manga: BTreeSet<i32>,
    online_positions: BTreeMap<String, usize>,
    online_resume: BTreeMap<i32, OnlineResume>,
}
impl Default for ReaderSettings {
    fn default() -> Self {
        Self {
            version: 2,
            fit: Fit::default(),
            zoom: 1.0,
            rtl: true,
            last_chapters: BTreeMap::new(),
            webtoon_manga: BTreeSet::new(),
            online_positions: BTreeMap::new(),
            online_resume: BTreeMap::new(),
        }
    }
}
impl ReaderSettings {
    fn validate(&self) -> Result<(), String> {
        if self.version != 2 {
            return Err(tr!(unsupported_reader_settings_version).into());
        }
        if !self.zoom.is_finite() || !(0.1..=4.0).contains(&self.zoom) {
            return Err(tr!(invalid_reader_zoom).into());
        }
        if self.last_chapters.len() > MAX_REMEMBERED_MANGA
            || self.last_chapters.keys().any(|id| *id <= 0)
            || self.webtoon_manga.len() > MAX_REMEMBERED_MANGA
            || self.webtoon_manga.iter().any(|id| *id <= 0)
        {
            return Err(tr!(invalid_reader_chapter_history).into());
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct SettingsPatch {
    pub(super) fit: Option<Fit>,
    pub(super) zoom: Option<f32>,
    pub(super) rtl: Option<bool>,
    pub(super) last_chapters: BTreeMap<i32, u32>,
    pub(super) webtoon_modes: BTreeMap<i32, bool>,
    pub(super) online_positions: BTreeMap<String, usize>,
    pub(super) online_resume: BTreeMap<i32, OnlineResume>,
}
impl SettingsPatch {
    pub(super) fn is_empty(&self) -> bool {
        self.fit.is_none()
            && self.zoom.is_none()
            && self.rtl.is_none()
            && self.last_chapters.is_empty()
            && self.webtoon_modes.is_empty()
            && self.online_positions.is_empty()
            && self.online_resume.is_empty()
    }
    fn apply(&self, settings: &mut ReaderSettings) {
        if let Some(fit) = self.fit {
            settings.fit = fit;
        }
        if let Some(zoom) = self.zoom {
            settings.zoom = zoom;
        }
        if let Some(rtl) = self.rtl {
            settings.rtl = rtl;
        }
        settings.last_chapters.extend(
            self.last_chapters
                .iter()
                .map(|(&id, &chapter)| (id, chapter)),
        );
        for (&id, &enabled) in &self.webtoon_modes {
            if enabled {
                settings.webtoon_manga.insert(id);
            } else {
                settings.webtoon_manga.remove(&id);
            }
        }
        self.apply_online_positions(&mut settings.online_positions);
        self.apply_online_resume(&mut settings.online_resume);
    }

    fn apply_online_resume(&self, resume: &mut BTreeMap<i32, OnlineResume>) {
        resume.extend(self.online_resume.clone());
        trim_online_resume(resume, MAX_ONLINE_RESUMES);
    }

    fn apply_online_positions(&self, positions: &mut BTreeMap<String, usize>) {
        positions.extend(
            self.online_positions
                .iter()
                .map(|(key, &page)| (key.clone(), page)),
        );
        trim_online_positions(positions, &self.online_positions, MAX_ONLINE_POSITIONS);
    }
}

fn online_position_key(provider_id: &str, title_id: &str, chapter_id: &str) -> String {
    let mut hash = Sha256::new();
    for id in [provider_id, title_id, chapter_id] {
        hash.update((id.len() as u64).to_be_bytes());
        hash.update(id.as_bytes());
    }
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn trim_online_positions(
    positions: &mut BTreeMap<String, usize>,
    preferred: &BTreeMap<String, usize>,
    limit: usize,
) {
    let mut excess = positions.len().saturating_sub(limit);
    if excess == 0 {
        return;
    }
    // Without timestamps, shed in key order, keeping pending changes where possible.
    positions.retain(|key, _| {
        if excess > 0 && !preferred.contains_key(key) {
            excess -= 1;
            false
        } else {
            true
        }
    });
    for _ in 0..excess {
        positions.pop_first();
    }
}

fn trim_online_resume(resume: &mut BTreeMap<i32, OnlineResume>, limit: usize) {
    let excess = resume.len().saturating_sub(limit);
    if excess > 0 {
        let mut oldest: Vec<_> = resume
            .iter()
            .map(|(&id, item)| (item.opened_at, id))
            .collect();
        oldest.sort_unstable();
        for (_, id) in oldest.into_iter().take(excess) {
            resume.remove(&id);
        }
    }
}

pub(super) fn settings_path(store: &ChapterStore) -> PathBuf {
    store.path().with_file_name("reader_settings_v1.rkyv")
}

impl Reader {
    pub(super) fn load_settings(&mut self, id: i32) -> Option<u32> {
        let path = match super::chapter_store(self.manual) {
            Ok(store) => settings_path(&store),
            Err(e) => {
                self.settings_error = Some(format!("Reader settings unavailable: {e}"));
                return self.settings_load_fallback(id);
            }
        };
        self.load_settings_at(path, id)
    }
    pub(super) fn load_settings_at(&mut self, path: PathBuf, id: i32) -> Option<u32> {
        self.settings_path = Some(path.clone());
        match read_settings(&path) {
            Ok(mut settings) => {
                if self.settings_dirty.is_empty() {
                    self.settings_error = None;
                }
                self.settings_dirty.apply(&mut settings);
                self.fit = settings.fit;
                self.zoom = settings.zoom;
                self.rtl = settings.rtl;
                self.webtoon = settings.webtoon_manga.contains(&id);
                self.online_positions = settings.online_positions;
                self.online_resume = settings.online_resume;
                settings.last_chapters.get(&id).copied()
            }
            Err(e) => {
                self.settings_error = Some(format!(
                    "Could not load reader settings: {e}. The file was not overwritten."
                ));
                self.settings_load_fallback(id)
            }
        }
    }
    fn settings_load_fallback(&mut self, id: i32) -> Option<u32> {
        self.settings_dirty
            .apply_online_positions(&mut self.online_positions);
        self.settings_dirty
            .apply_online_resume(&mut self.online_resume);
        self.webtoon = self
            .settings_dirty
            .webtoon_modes
            .get(&id)
            .copied()
            .unwrap_or(false);
        self.settings_dirty.last_chapters.get(&id).copied()
    }
    pub(super) fn remember_online_resume(&mut self, id: i32, resume: OnlineResume) {
        if id <= 0 || !resume.valid() {
            return;
        }
        self.online_resume.insert(id, resume.clone());
        self.settings_dirty.online_resume.insert(id, resume);
        trim_online_resume(&mut self.online_resume, MAX_ONLINE_RESUMES);
        trim_online_resume(&mut self.settings_dirty.online_resume, MAX_ONLINE_RESUMES);
        self.schedule_settings();
    }

    pub(super) fn saved_online_page(
        &self,
        provider_id: &str,
        title_id: &str,
        chapter_id: &str,
    ) -> Option<usize> {
        self.online_positions
            .get(&online_position_key(provider_id, title_id, chapter_id))
            .copied()
    }
    pub(super) fn remember_online_page(
        &mut self,
        provider_id: &str,
        title_id: &str,
        chapter_id: &str,
        page: usize,
    ) {
        let key = online_position_key(provider_id, title_id, chapter_id);
        let pending = &mut self.settings_dirty.online_positions;
        if pending.len() >= MAX_ONLINE_POSITIONS && !pending.contains_key(&key) {
            pending.pop_first();
        }
        pending.insert(key.clone(), page);
        self.online_positions.insert(key, page);
        trim_online_positions(&mut self.online_positions, pending, MAX_ONLINE_POSITIONS);
        self.schedule_settings();
    }
    pub(super) fn schedule_settings(&mut self) {
        self.settings_save_at = Some(Instant::now() + SAVE_DELAY);
    }
    pub(super) fn remember_chapter(&mut self, chapter: u32) {
        if let Some(id) = self.id {
            self.settings_dirty.last_chapters.insert(id, chapter);
            self.resume_dirty = true;
            self.schedule_settings();
        }
    }
    pub(super) fn remember_webtoon_mode(&mut self) {
        if let Some(id) = self.id {
            self.settings_dirty.webtoon_modes.insert(id, self.webtoon);
            self.schedule_settings();
        }
    }
    pub(super) fn flush_settings(&mut self) {
        self.settings_save_at = None;
        if self.settings_dirty.is_empty() {
            return;
        }
        let result = self
            .settings_path
            .as_ref()
            .ok_or_else(|| tr!(settings_path_is_unavailable).to_owned())
            .and_then(|path| update_settings(path, &self.settings_dirty));
        match result {
            Ok(()) => {
                self.settings_dirty = SettingsPatch::default();
                self.settings_error = None;
            }
            Err(e) => {
                self.settings_error = Some(format!(
                    "Could not save reader settings: {e}. Your changes are still in memory; retry after resolving the problem."
                ))
            }
        }
    }
}

fn same_file(a: &Metadata, b: &Metadata) -> bool {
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

pub(super) fn read_settings(path: &Path) -> Result<ReaderSettings, String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => m,
        Ok(_) => {
            return Err(tr!(settings_path_is_not_a_regular_file).into());
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(ReaderSettings::default()),
        Err(e) => return Err(format!("Could not inspect settings: {e}")),
    };
    if metadata.len() > MAX_SETTINGS_BYTES {
        return Err(tr!(reader_settings_are_too_large).into());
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
        .map_err(|e| format!("Could not open settings: {e}"))?;
    let opened = file.metadata().map_err(|e| e.to_string())?;
    let current = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !opened.is_file()
        || !current.is_file()
        || !same_file(&metadata, &opened)
        || !same_file(&current, &opened)
    {
        return Err(tr!(reader_settings_changed_while_opening).into());
    }
    let mut bytes = AlignedVec::<16>::new();
    bytes
        .extend_from_reader(&mut file.take(MAX_SETTINGS_BYTES + 1))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_SETTINGS_BYTES {
        return Err(tr!(reader_settings_are_too_large).into());
    }
    let payload = zanui::persistence::archive_payload(&bytes)?;
    let mut settings = if let Some(payload) = payload.strip_prefix(RESUME_HEADER) {
        rkyv::from_bytes::<ReaderSettings, Error>(payload)
            .map_err(|e| format!("Invalid reader settings: {e}"))?
    } else {
        let legacy = rkyv::from_bytes::<ReaderSettingsV1, Error>(payload)
            .map_err(|e| format!("Invalid reader settings: {e}"))?;
        if legacy.version != 1 {
            return Err(tr!(unsupported_reader_settings_version).into());
        }
        ReaderSettings {
            fit: legacy.fit,
            zoom: legacy.zoom,
            rtl: legacy.rtl,
            last_chapters: legacy.last_chapters,
            webtoon_manga: legacy.webtoon_manga,
            online_positions: legacy.online_positions,
            ..Default::default()
        }
    };
    settings.validate()?;
    settings.online_positions.retain(|key, _| {
        key.len() == 64
            && key
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    });
    while settings.online_positions.len() > MAX_ONLINE_POSITIONS {
        settings.online_positions.pop_first();
    }
    settings
        .online_resume
        .retain(|id, target| *id > 0 && target.valid());
    trim_online_resume(&mut settings.online_resume, MAX_ONLINE_RESUMES);
    Ok(settings)
}

fn serialize_settings(
    settings: &mut ReaderSettings,
    patch: &SettingsPatch,
) -> Result<AlignedVec, String> {
    loop {
        let bytes = rkyv::to_bytes::<Error>(settings).map_err(|e| e.to_string())?;
        if (bytes.len() + RESUME_HEADER.len() + zanui::persistence::ARCHIVE_OVERHEAD) as u64
            <= MAX_SETTINGS_BYTES
        {
            return Ok(bytes);
        }
        if !settings.online_resume.is_empty() {
            let limit = settings.online_resume.len() / 2;
            trim_online_resume(&mut settings.online_resume, limit);
            continue;
        }
        if settings.online_positions.is_empty() {
            return Err(tr!(reader_settings_are_too_large).into());
        }
        // Leave room for local settings without serializing again for each eviction.
        let limit = settings.online_positions.len() / 2;
        trim_online_positions(
            &mut settings.online_positions,
            &patch.online_positions,
            limit,
        );
    }
}

pub(super) fn update_settings(path: &Path, patch: &SettingsPatch) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|e| format!("Could not create settings directory: {e}"))?;
    let filename = path
        .file_name()
        .ok_or(tr!(settings_path_must_have_a_file_name))?;
    let mut lock_name = filename.to_os_string();
    lock_name.push(".lock");
    let lock_path = parent.join(lock_name);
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
    let lock = options
        .open(&lock_path)
        .map_err(|e| format!("Could not open settings lock: {e}"))?;
    let opened = lock.metadata().map_err(|e| e.to_string())?;
    let current = fs::symlink_metadata(&lock_path).map_err(|e| e.to_string())?;
    if !opened.is_file() || !current.is_file() || !same_file(&opened, &current) {
        return Err(tr!(settings_lock_is_not_a_stable_regular).into());
    }
    lock.try_lock()
        .map_err(|e| format!("Could not acquire settings lock: {e}"))?;
    let current = fs::symlink_metadata(&lock_path).map_err(|e| e.to_string())?;
    if !current.is_file() || !same_file(&opened, &current) {
        return Err(tr!(settings_lock_changed_while_locking).into());
    }
    let mut settings = read_settings(path)?;
    patch.apply(&mut settings);
    settings.validate()?;
    let bytes = serialize_settings(&mut settings, patch)?;
    let mut payload = Vec::with_capacity(RESUME_HEADER.len() + bytes.len());
    payload.extend_from_slice(RESUME_HEADER);
    payload.extend_from_slice(&bytes);
    let mut temp = None;
    for _ in 0..128 {
        let mut name = std::ffi::OsString::from(".");
        name.push(filename);
        name.push(format!(
            ".{}.{}.tmp",
            std::process::id(),
            SETTINGS_TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let temp_path = parent.join(name);
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&temp_path) {
            Ok(file) => {
                temp = Some((temp_path, file));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Could not create temporary settings: {e}")),
        }
    }
    let (temp_path, mut file) = temp.ok_or(tr!(could_not_create_temporary_settings))?;
    let result = (|| -> Result<(), String> {
        zanui::persistence::write_archive(&mut file, &payload)
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        drop(file);
        read_settings(path)?;
        fs::rename(&temp_path, path)
            .map_err(|e| format!("Could not replace reader settings: {e}"))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result?;
    #[cfg(unix)]
    File::open(parent)
        .and_then(|f| f.sync_all())
        .map_err(|e| format!("Settings were replaced but directory sync failed: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{super::tests::TempSettings, *};

    #[test]
    fn invalid_settings_are_not_overwritten() {
        let temp = TempSettings::new();
        let path = temp.path();
        let defaults = ReaderSettings::default();
        let valid = rkyv::to_bytes::<Error>(&defaults).unwrap();
        let bad_version = rkyv::to_bytes::<Error>(&ReaderSettings {
            version: 3,
            ..defaults.clone()
        })
        .unwrap();
        let bad_zoom = rkyv::to_bytes::<Error>(&ReaderSettings {
            zoom: 99.0,
            ..defaults
        })
        .unwrap();
        let archive = |bytes: &[u8]| {
            let mut framed = Vec::new();
            let payload = [RESUME_HEADER.as_slice(), bytes].concat();
            zanui::persistence::write_archive(&mut framed, &payload).unwrap();
            framed
        };
        let checked = archive(&valid);
        let bad_version_archive = archive(&bad_version);
        let bad_zoom_archive = archive(&bad_zoom);
        let mut corrupted = checked.clone();
        corrupted[zanui::persistence::ARCHIVE_MAGIC.len()] ^= 1;
        let oversized = vec![0; MAX_SETTINGS_BYTES as usize + 1];
        for contents in [
            &checked[..checked.len() / 2],
            valid.as_slice(),
            bad_version_archive.as_slice(),
            bad_zoom_archive.as_slice(),
            corrupted.as_slice(),
            oversized.as_slice(),
        ] {
            fs::write(&path, contents).unwrap();
            assert!(read_settings(&path).is_err());
            assert!(
                update_settings(
                    &path,
                    &SettingsPatch {
                        rtl: Some(false),
                        ..Default::default()
                    }
                )
                .is_err()
            );
            assert_eq!(fs::read(&path).unwrap(), contents);
        }
    }

    #[test]
    fn loads_legacy_bookmarks_and_persists_the_last_online_release_per_manga() {
        let temp = TempSettings::new();
        let path = temp.path();
        let legacy = ReaderSettingsV1 {
            version: 1,
            fit: Fit::Width,
            zoom: 1.5,
            rtl: false,
            last_chapters: BTreeMap::from([(1, 7)]),
            webtoon_manga: BTreeSet::from([1]),
            online_positions: BTreeMap::from([(online_position_key("demo", "title", "later"), 18)]),
        };
        let bytes = rkyv::to_bytes::<Error>(&legacy).unwrap();
        zanui::persistence::write_archive(File::create(&path).unwrap(), &bytes).unwrap();
        let mut reader = Reader::default();
        assert_eq!(reader.load_settings_at(path.clone(), 1), Some(7));
        assert_eq!(reader.fit, Fit::Width);
        assert!(reader.webtoon);
        assert_eq!(reader.saved_online_page("demo", "title", "later"), Some(18));
        assert!(reader.online_resume.is_empty());
        let point = |chapter_id: &str| OnlineResume {
            provider_id: "demo".into(),
            title_id: "title".into(),
            title: "Title".into(),
            chapter_id: chapter_id.into(),
            opened_at: 1,
        };
        reader.remember_online_resume(1, point("earlier"));
        reader.remember_online_resume(2, point("unrelated"));
        reader.remember_online_resume(1, point("later"));
        reader.remember_online_resume(
            3,
            OnlineResume {
                provider_id: "../invalid".into(),
                ..point("later")
            },
        );
        reader.flush_settings();
        let mut reopened = Reader::default();
        assert_eq!(reopened.load_settings_at(path, 1), Some(7));
        assert_eq!(reopened.online_resume.len(), 2);
        assert_eq!(reopened.online_resume[&1], point("later"));
        assert_eq!(reopened.online_resume[&2], point("unrelated"));
        assert_eq!(
            reopened.saved_online_page("demo", "title", "later"),
            Some(18)
        );
    }

    #[test]
    fn online_position_keys_are_fixed_length_and_frame_each_id() {
        let key = online_position_key("ab", "c", "d");
        assert_eq!(key.len(), 64);
        assert_ne!(key, online_position_key("a", "bc", "d"));
        assert_ne!(key, online_position_key("ab", "cd", ""));
    }

    #[test]
    fn online_pages_round_trip_overlay_pending_changes_and_survive_load_errors() {
        let temp = TempSettings::new();
        let path = temp.path();
        let mut reader = Reader::default();
        reader.load_settings_at(path.clone(), 1);
        reader.remember_online_page("provider", "title", "chapter", 0);
        assert!(reader.settings_save_at.is_some());
        assert_eq!(
            reader.saved_online_page("provider", "title", "chapter"),
            Some(0)
        );
        reader.flush_settings();
        assert!(reader.settings_error.is_none());
        assert!(read_settings(&path).unwrap().last_chapters.is_empty());

        let mut reopened = Reader::default();
        reopened.load_settings_at(path.clone(), 1);
        assert_eq!(
            reopened.saved_online_page("provider", "title", "chapter"),
            Some(0)
        );
        reopened.remember_online_page("provider", "title", "next", 2);
        reopened.load_settings_at(path.clone(), 1);
        assert_eq!(
            reopened.saved_online_page("provider", "title", "next"),
            Some(2)
        );
        reopened.load_settings_at(path.parent().unwrap().to_path_buf(), 1);
        assert!(reopened.settings_error.is_some());
        assert_eq!(
            reopened.saved_online_page("provider", "title", "chapter"),
            Some(0)
        );
        assert_eq!(
            reopened.saved_online_page("provider", "title", "next"),
            Some(2)
        );
        reopened.load_settings_at(path.clone(), 1);
        reopened.flush_settings();
        assert!(reopened.settings_error.is_none());
        assert_eq!(read_settings(&path).unwrap().online_positions.len(), 2);
    }

    #[test]
    fn online_history_yields_to_count_and_file_size_limits() {
        let key = "0".repeat(64);
        let new_key = "f".repeat(64);
        let mut settings = ReaderSettings {
            last_chapters: (1_000_000_000..1_000_008_000)
                .map(|id| (id, u32::MAX))
                .collect(),
            // Use synthetic large keys to exercise eviction under the more compact encoding.
            online_positions: (1..MAX_ONLINE_POSITIONS)
                .map(|id| (format!("{id:0256x}"), id))
                .chain([(key.clone(), 0)])
                .collect(),
            ..Default::default()
        };
        let patch = SettingsPatch {
            online_positions: BTreeMap::from([(key.clone(), 42), (new_key.clone(), 3)]),
            ..Default::default()
        };
        patch.apply(&mut settings);
        assert_eq!(settings.online_positions.len(), MAX_ONLINE_POSITIONS);
        assert!(rkyv::to_bytes::<Error>(&settings).unwrap().len() as u64 > MAX_SETTINGS_BYTES);
        let bytes = serialize_settings(&mut settings, &patch).unwrap();
        assert!(bytes.len() as u64 <= MAX_SETTINGS_BYTES);
        let saved = rkyv::from_bytes::<ReaderSettings, Error>(&bytes).unwrap();
        assert!(saved.online_positions.len() < MAX_ONLINE_POSITIONS);
        assert_eq!(saved.online_positions.get(&key), Some(&42));
        assert_eq!(saved.online_positions.get(&new_key), Some(&3));
        assert_eq!(saved.last_chapters, settings.last_chapters);
        assert_eq!(saved.last_chapters.len(), 8000);
    }
}
