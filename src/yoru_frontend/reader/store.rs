//! ChapterStore owns local links and page offsets. The wire types below match
//! the archive written by the old egui reader, so saved links and positions still open.

use crate::yoru_frontend::i18n::tr;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::{self, File, Metadata, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use rkyv::{Archive, Deserialize, Serialize, rancor::Error, util::AlignedVec};
use sha2::{Digest, Sha256};
use tokio::{
    runtime::{Handle, Runtime},
    sync::oneshot,
};
use zanui::backend::{
    anilist::ANILIST_CLIENT,
    cache::MediaKind,
    chapters::{ChapterDiscovery, ChapterManga, ChapterStore},
    library::LibraryStore,
    local_manga::LocalManga,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Media {
    pub(super) key: i32,
    pub(super) manual: bool,
}

impl Media {
    pub(super) fn new(id: u32, manual: bool) -> Result<Self, String> {
        let offset = if manual { i32::MAX as u32 } else { 0 };
        let key = id
            .checked_sub(offset)
            .and_then(|id| i32::try_from(id).ok())
            .filter(|&id| id > 0)
            .ok_or(tr("rd_bad_media_id"))?;
        Ok(Self { key, manual })
    }

    pub(super) fn store(self) -> Result<ChapterStore, String> {
        if self.manual {
            ChapterStore::open_manual()
        } else {
            ChapterStore::open()
        }
    }

    pub(super) fn load(self) -> Result<Option<ChapterManga>, String> {
        Ok(self.store()?.load()?.entries.remove(&self.key))
    }
}

pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| tr("rd_worker_stopped_detail").replace("{error}", &e.to_string()))?
}

pub(super) async fn open(
    media: Media,
    id: u32,
) -> Result<(ChapterManga, Result<Preferences, String>), String> {
    let (mut manga, metadata, prefs) = ordered(move || {
        let store = media.store()?;
        let manga = store.load()?.entries.remove(&media.key);
        let prefs = read(&settings_path(&store));
        let library = if media.manual {
            Some(LibraryStore::open_manual()?.load()?)
        } else if manga.is_none() {
            LibraryStore::open().and_then(|store| store.load()).ok()
        } else {
            None
        };
        let entry = library.as_ref().and_then(|library| library.entry(id));
        if media.manual && entry.is_none() {
            return Err(tr("rd_not_in_manual").into());
        }
        let metadata = entry
            .map(|entry| {
                if entry.media_kind != MediaKind::Manga {
                    return Err(tr("rd_not_manga").to_owned());
                }
                Ok((entry.title.clone(), entry.chapters))
            })
            .transpose()?;
        Ok((manga, metadata, prefs))
    })
    .await?;

    if manga.is_none() {
        let (title, total) = match metadata {
            Some(metadata) => metadata,
            None => {
                // Detail routes normally already have this cached. Only request it if neither
                // the local reader nor the library has metadata for this AniList title.
                let page = match ANILIST_CLIENT.cached_media_by_id(id).await {
                    Some(page) => page,
                    None => ANILIST_CLIENT
                        .get_media_by_id(id)
                        .await
                        .map_err(|e| e.to_string())?,
                };
                if page.media_type != Some(MediaKind::Manga) {
                    return Err(tr("rd_anilist_not_manga").into());
                }
                (
                    page.title,
                    page.chapters.and_then(|n| u32::try_from(n).ok()),
                )
            }
        };
        manga = Some(ChapterManga {
            title,
            total,
            cover_url: None,
            chapters: BTreeMap::new(),
        });
    } else if let (Some(manga), Some((title, total))) = (&mut manga, metadata) {
        manga.title = title;
        manga.total = total;
    }
    Ok((manga.ok_or(tr("rd_no_metadata"))?, prefs))
}

const HEADER: &[u8; 16] = b"ZANUI-READER-V2\0";
const MAX_FILE: u64 = 256 * 1024;
static TEMP_ID: AtomicU64 = AtomicU64::new(0);

// Variant order and field types are part of the existing rkyv format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Archive, Serialize, Deserialize)]
pub(super) enum Fit {
    Width,
    Page,
    Zoom,
}

#[derive(Archive, Serialize, Deserialize)]
struct LegacyPreferences {
    version: u32,
    fit: Fit,
    zoom: f32,
    rtl: bool,
    last_chapters: BTreeMap<i32, u32>,
    webtoon_manga: BTreeSet<i32>,
    online_positions: BTreeMap<String, usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Archive, Serialize, Deserialize)]
pub(super) struct OnlineResume {
    pub(super) provider_id: String,
    pub(super) title_id: String,
    pub(super) title: String,
    pub(super) chapter_id: String,
    pub(super) opened_at: u64,
}

impl OnlineResume {
    fn valid(&self) -> bool {
        let mut id = self.provider_id.bytes();
        self.provider_id.len() <= 64
            && id.next().is_some_and(|b| b.is_ascii_lowercase())
            && id.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && [
                (&self.title_id, 256),
                (&self.chapter_id, 256),
                (&self.title, 512),
            ]
            .into_iter()
            .all(|(s, max)| {
                s.len() <= max && !s.trim().is_empty() && !s.chars().any(char::is_control)
            })
    }

    pub(super) fn key(&self) -> String {
        let mut hash = Sha256::new();
        for id in [&self.provider_id, &self.title_id, &self.chapter_id] {
            hash.update((id.len() as u64).to_be_bytes());
            hash.update(id.as_bytes());
        }
        hash.finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

#[derive(Archive, Serialize, Deserialize)]
pub(super) struct Preferences {
    version: u32,
    pub(super) fit: Fit,
    pub(super) zoom: f32,
    pub(super) rtl: bool,
    pub(super) last_chapters: BTreeMap<i32, u32>,
    pub(super) webtoon_manga: BTreeSet<i32>,
    pub(super) online_positions: BTreeMap<String, usize>,
    pub(super) online_resume: BTreeMap<i32, OnlineResume>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            version: 2,
            fit: Fit::Page,
            zoom: 1.0,
            rtl: true,
            last_chapters: BTreeMap::new(),
            webtoon_manga: BTreeSet::new(),
            online_positions: BTreeMap::new(),
            online_resume: BTreeMap::new(),
        }
    }
}

impl Preferences {
    /// The online chapter to go on with, unless this title was last read from local files that
    /// are still there.
    pub(super) fn last_read_online(&self, media: Media, linked: bool) -> Option<&OnlineResume> {
        self.online_resume
            .get(&media.key)
            .filter(|saved| !media.manual && (saved.opened_at > 0 || !linked))
    }

    /// Remembers a local chapter as the last one read. The online chapter is kept, but without its
    /// time, which marks it as the older of the two. Returns whether anything changed.
    pub(super) fn read_locally(&mut self, media: Media, chapter: u32) -> bool {
        let moved = self.last_chapters.insert(media.key, chapter) != Some(chapter);
        let online = self.online_resume.get_mut(&media.key);
        online.is_some_and(|saved| std::mem::take(&mut saved.opened_at) > 0) || moved
    }
}

#[derive(Clone, Copy)]
pub(super) enum Preference {
    Fit(Fit),
    Zoom(f32),
    Webtoon(bool),
    Rtl(bool),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum SaveTarget {
    Local(u32),
    Online(String),
    Fit,
    Zoom,
    Webtoon,
    Rtl,
}

impl SaveTarget {
    pub(super) fn is_progress(&self) -> bool {
        matches!(self, Self::Local(_) | Self::Online(_))
    }
}

#[derive(Clone)]
pub(super) enum Save {
    Local {
        chapter: u32,
        source: LocalManga,
        page: usize,
        remember: bool,
    },
    Online {
        key: String,
        target: OnlineResume,
        page: usize,
        remember: bool,
    },
    Preference(Preference),
}

impl Save {
    pub(super) fn target(&self) -> SaveTarget {
        match self {
            Self::Local { chapter, .. } => SaveTarget::Local(*chapter),
            Self::Online { key, .. } => SaveTarget::Online(key.clone()),
            Self::Preference(preference) => match preference {
                Preference::Fit(_) => SaveTarget::Fit,
                Preference::Zoom(_) => SaveTarget::Zoom,
                Preference::Webtoon(_) => SaveTarget::Webtoon,
                Preference::Rtl(_) => SaveTarget::Rtl,
            },
        }
    }

    pub(super) fn description(&self) -> String {
        match self {
            Self::Local { chapter, page, .. } => tr("rd_description_local")
                .replace("{chapter}", &chapter.to_string())
                .replace("{page}", &(page + 1).to_string()),
            Self::Online { target, page, .. } => tr("rd_description_online")
                .replace("{title}", &target.title)
                .replace("{page}", &(page + 1).to_string()),
            Self::Preference(_) => {
                tr("rd_description_pref").replace("{target}", &format!("{:?}", self.target()))
            }
        }
    }

    // Retrying an old position must not replace the currently remembered chapter.
    pub(super) fn keep_current_bookmark(&mut self, prefs: &Preferences, media: Media) {
        match self {
            Self::Local {
                chapter, remember, ..
            } => {
                *remember = prefs.last_chapters.get(&media.key) == Some(chapter);
            }
            Self::Online { key, remember, .. } => {
                *remember = prefs
                    .online_resume
                    .get(&media.key)
                    .is_some_and(|target| target.key() == *key);
            }
            Self::Preference(_) => {}
        }
    }
}

// Updated by the store worker before the next ordered operation starts.
#[derive(Clone, Default)]
pub(super) struct ProgressFailures(Arc<Mutex<BTreeSet<u32>>>);

impl ProgressFailures {
    pub(super) fn affected_by(&self, scan: &ChapterDiscovery) -> Option<u32> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .copied()
            .find(|chapter| scan.candidates.contains_key(chapter))
    }

    fn record(&self, chapter: u32, failed: bool) {
        let mut chapters = self.0.lock().unwrap();
        if failed {
            chapters.insert(chapter);
        } else {
            chapters.remove(&chapter);
        }
    }
}

enum Job {
    Save {
        media: Media,
        save: Save,
        failures: ProgressFailures,
        done: oneshot::Sender<Result<(), String>>,
    },
    Access(Box<dyn FnOnce() + Send>),
}

impl Job {
    fn run(self) {
        match self {
            Self::Access(work) => work(),
            Self::Save {
                media,
                save,
                failures,
                done,
            } => {
                let result = write(media, save, &failures);
                if let Err(error) = &result {
                    log::warn!("Reader progress/settings: {error}");
                }
                let _ = done.send(result);
            }
        }
    }
}

// Serialize progress, link changes, and resume reads even across route removal.
// Coalesce progress only after the newest access job, so an intervening read or
// edit still observes the correct preceding writes.
static JOBS: Mutex<Option<VecDeque<Job>>> = Mutex::new(None);

pub(super) fn queue(
    runtime: &Runtime,
    media: Media,
    save: Save,
    failures: ProgressFailures,
) -> oneshot::Receiver<Result<(), String>> {
    let (done, result) = oneshot::channel();
    enqueue(
        runtime.handle(),
        Job::Save {
            media,
            save,
            failures,
            done,
        },
    );
    result
}

pub(super) async fn ordered<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (send, receive) = oneshot::channel();
    enqueue(
        &Handle::current(),
        Job::Access(Box::new(move || {
            let _ = send.send(work());
        })),
    );
    receive
        .await
        .map_err(|_| tr("rd_worker_stopped").to_owned())?
}

fn enqueue(runtime: &Handle, job: Job) {
    let mut state = JOBS.lock().expect("reader store queue poisoned");
    let start = state.is_none();
    let queue = state.get_or_insert_with(VecDeque::new);
    if let Job::Save { media, save, .. } = &job {
        let start = queue
            .iter()
            .rposition(|job| matches!(job, Job::Access(_)))
            .map_or(0, |i| i + 1);
        let mut index = 0;
        queue.retain(|job| {
            let keep = index < start || !matches!(job, Job::Save { media: m, save: s, .. } if m == media && same_target(s, save));
            index += 1;
            keep
        });
    }
    queue.push_back(job);
    if start {
        runtime.spawn_blocking(|| {
            loop {
                let job = {
                    let mut state = JOBS.lock().expect("reader store queue poisoned");
                    match state.as_mut().and_then(VecDeque::pop_front) {
                        Some(job) => job,
                        None => {
                            *state = None;
                            break;
                        }
                    }
                };
                // A panic must not leave `JOBS` looking busy: nothing would be saved again.
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.run()));
            }
        });
    }
}

fn same_target(a: &Save, b: &Save) -> bool {
    match (a, b) {
        (Save::Local { chapter: a, .. }, Save::Local { chapter: b, .. }) => a == b,
        (Save::Online { key: a, .. }, Save::Online { key: b, .. }) => a == b,
        (Save::Preference(a), Save::Preference(b)) => {
            std::mem::discriminant(a) == std::mem::discriminant(b)
        }
        _ => false,
    }
}

fn write(media: Media, save: Save, failures: &ProgressFailures) -> Result<(), String> {
    let store = media.store();
    if let Save::Local {
        chapter,
        ref source,
        page,
        ..
    } = save
    {
        let progress = store.as_ref().map_err(Clone::clone).and_then(|store| {
            store
                .update(|collection| {
                    let current = collection
                        .entries
                        .get(&media.key)
                        .and_then(|m| m.chapters.get(&chapter))
                        .ok_or(tr("rd_unlinked_chapter"))?;
                    if !same_source(current, source) {
                        return Err(tr("rd_link_changed_progress").into());
                    }
                    collection.set_page(media.key, chapter, page)
                })
                .map_err(|e| e.to_string())
        });
        failures.record(chapter, progress.is_err());
        progress?;
    }
    if matches!(
        save,
        Save::Local {
            remember: false,
            ..
        }
    ) {
        return Ok(());
    }
    update(&settings_path(&store?), media, save)
}

pub(super) fn same_source(a: &LocalManga, b: &LocalManga) -> bool {
    a.path == b.path && a.source == b.source && a.page_count == b.page_count
}

fn settings_path(store: &ChapterStore) -> PathBuf {
    store.path().with_file_name("reader_settings_v1.rkyv")
}

fn stable_file(path: &Path, opened: &Metadata) -> Result<(), String> {
    let current = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !opened.is_file() || !current.is_file() || !same_file(opened, &current) {
        return Err(tr("rd_settings_path_changed").into());
    }
    Ok(())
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

fn no_follow(options: &mut OpenOptions) {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Reject symlinks and don't block on a FIFO swapped in before open.
        options.custom_flags(0x20000 | 0x800);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = options;
}

fn private(options: &mut OpenOptions) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = options;
}

fn read(path: &Path) -> Result<Preferences, String> {
    let before = match fs::symlink_metadata(path) {
        Ok(file) if file.is_file() => file,
        Ok(_) => return Err(tr("rd_settings_not_file").into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Preferences::default()),
        Err(e) => return Err(e.to_string()),
    };
    if before.len() > MAX_FILE {
        return Err(tr("rd_settings_too_large").into());
    }
    let mut opts = OpenOptions::new();
    opts.read(true);
    no_follow(&mut opts);
    let file = opts.open(path).map_err(|e| e.to_string())?;
    let opened = file.metadata().map_err(|e| e.to_string())?;
    stable_file(path, &opened)?;
    if !same_file(&before, &opened) {
        return Err(tr("reader_settings_changed_while_opening").into());
    }
    let mut bytes = AlignedVec::<16>::new();
    bytes
        .extend_from_reader(&mut file.take(MAX_FILE + 1))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(tr("rd_settings_too_large").into());
    }
    decode_settings(zanui::persistence::archive_payload(&bytes)?)
}

fn decode_settings(payload: &[u8]) -> Result<Preferences, String> {
    let mut settings = if let Some(payload) = payload.strip_prefix(HEADER) {
        rkyv::from_bytes::<Preferences, Error>(payload).map_err(|e| e.to_string())?
    } else {
        let old =
            rkyv::from_bytes::<LegacyPreferences, Error>(payload).map_err(|e| e.to_string())?;
        if old.version != 1 {
            return Err(tr("rd_settings_legacy").into());
        }
        Preferences {
            fit: old.fit,
            zoom: old.zoom,
            rtl: old.rtl,
            last_chapters: old.last_chapters,
            webtoon_manga: old.webtoon_manga,
            online_positions: old.online_positions,
            ..Preferences::default()
        }
    };
    if settings.version != 2
        || !(0.1..=4.0).contains(&settings.zoom)
        || settings.last_chapters.len() > 10_000
        || settings.last_chapters.keys().any(|&id| id <= 0)
        || settings.webtoon_manga.len() > 10_000
        || settings.webtoon_manga.iter().any(|&id| id <= 0)
    {
        return Err(tr("rd_settings_invalid").into());
    }
    settings
        .online_resume
        .retain(|&id, saved| id > 0 && saved.valid());
    settings.online_positions.retain(|key, _| {
        key.len() == 64
            && key
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    });
    Ok(settings)
}

fn update(path: &Path, media: Media, save: Save) -> Result<(), String> {
    let dir = path.parent().ok_or(tr("rd_settings_no_dir"))?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let lock_path = path.with_file_name("reader_settings_v1.rkyv.lock");
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create(true);
    no_follow(&mut opts);
    private(&mut opts);
    let lock = opts.open(&lock_path).map_err(|e| e.to_string())?;
    let opened = lock.metadata().map_err(|e| e.to_string())?;
    stable_file(&lock_path, &opened)?;
    lock.lock().map_err(|e| e.to_string())?;
    stable_file(&lock_path, &opened)?;

    let mut prefs = read(path)?;
    let mut keep_position = None;
    match save {
        Save::Local {
            chapter, remember, ..
        } => {
            if !remember || !prefs.read_locally(media, chapter) {
                return Ok(());
            }
        }
        Save::Online {
            key,
            page,
            target,
            remember,
        } => {
            prefs.online_positions.insert(key.clone(), page);
            if remember {
                prefs.online_resume.insert(media.key, target);
            }
            keep_position = Some(key);
        }
        Save::Preference(Preference::Fit(fit)) => prefs.fit = fit,
        Save::Preference(Preference::Zoom(zoom)) => prefs.zoom = zoom,
        Save::Preference(Preference::Rtl(rtl)) => prefs.rtl = rtl,
        Save::Preference(Preference::Webtoon(true)) => {
            prefs.webtoon_manga.insert(media.key);
        }
        Save::Preference(Preference::Webtoon(false)) => {
            prefs.webtoon_manga.remove(&media.key);
        }
    }
    if prefs.last_chapters.len() > 10_000 || prefs.webtoon_manga.len() > 10_000 {
        return Err(tr("rd_history_full").into());
    }
    let mut resumes = prefs
        .online_resume
        .iter()
        .filter(|&(&id, _)| id != media.key)
        .map(|(&id, target)| (target.opened_at, id))
        .collect::<Vec<_>>();
    resumes.sort_unstable_by(|a, b| b.cmp(a));
    while prefs.online_resume.len() > 128 {
        let Some((_, id)) = resumes.pop() else {
            break;
        };
        prefs.online_resume.remove(&id);
    }
    while prefs.online_positions.len() > 1024 {
        if !evict_position(&mut prefs, keep_position.as_deref()) {
            break;
        }
    }
    let bytes = loop {
        let bytes = rkyv::to_bytes::<Error>(&prefs).map_err(|e| e.to_string())?;
        if (HEADER.len() + bytes.len() + zanui::persistence::ARCHIVE_OVERHEAD) as u64 <= MAX_FILE {
            break bytes;
        }
        let before = prefs.online_resume.len() + prefs.online_positions.len();
        if let Some((_, id)) = resumes.pop() {
            prefs.online_resume.remove(&id);
        }
        for _ in 0..(prefs.online_positions.len() / 2).max(1) {
            if !evict_position(&mut prefs, keep_position.as_deref()) {
                break;
            }
        }
        if before == prefs.online_resume.len() + prefs.online_positions.len() {
            return Err(tr("rd_settings_too_large").into());
        }
    };
    let mut payload = Vec::with_capacity(HEADER.len() + bytes.len());
    payload.extend_from_slice(HEADER);
    payload.extend_from_slice(&bytes);
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    private(&mut opts);
    let (tmp, mut file) = loop {
        let serial = TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!(".yoru-reader.{}.{serial}.tmp", std::process::id()));
        match opts.open(&tmp) {
            Ok(file) => break (tmp, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    };
    let result = (|| -> Result<(), String> {
        zanui::persistence::write_archive(&mut file, &payload)
            .and_then(|_| file.sync_all())
            .map_err(|e| e.to_string())?;
        drop(file);
        read(path)?;
        fs::rename(&tmp, path).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        File::open(dir)
            .and_then(|dir| dir.sync_all())
            .map_err(|e| e.to_string())?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn evict_position(prefs: &mut Preferences, keep: Option<&str>) -> bool {
    let key = prefs
        .online_positions
        .keys()
        .find(|key| Some(key.as_str()) != keep)
        .cloned();
    key.is_some_and(|key| prefs.online_positions.remove(&key).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_panicking_job_does_not_stop_the_queue() {
        assert!(
            ordered::<()>(|| panic!("expected by this test"))
                .await
                .is_err()
        );
        let next = tokio::time::timeout(std::time::Duration::from_secs(20), ordered(|| Ok(7)));
        assert_eq!(next.await.expect("the queue stopped"), Ok(7));
    }

    #[test]
    fn legacy_reader_settings_keep_presentation_and_last_chapter() {
        let legacy = LegacyPreferences {
            version: 1,
            fit: Fit::Width,
            zoom: 1.25,
            rtl: false,
            last_chapters: BTreeMap::from([(21, 7)]),
            webtoon_manga: BTreeSet::from([21]),
            online_positions: BTreeMap::new(),
        };
        let archive = rkyv::to_bytes::<Error>(&legacy).unwrap();
        let preferences = decode_settings(&archive).unwrap();
        assert_eq!(preferences.version, 2);
        assert_eq!(preferences.fit, Fit::Width);
        assert_eq!(preferences.zoom, 1.25);
        assert!(!preferences.rtl);
        assert_eq!(preferences.last_chapters.get(&21), Some(&7));
        assert!(preferences.webtoon_manga.contains(&21));
    }

    #[test]
    fn a_title_opens_where_it_was_last_read() {
        let media = Media::new(21, false).unwrap();
        let mut prefs = Preferences::default();
        assert!(prefs.last_read_online(media, false).is_none());
        assert!(prefs.read_locally(media, 3));
        assert!(!prefs.read_locally(media, 3));
        assert!(prefs.last_read_online(media, true).is_none());

        let online = OnlineResume {
            provider_id: "provider".into(),
            title_id: "title".into(),
            title: "Title".into(),
            chapter_id: "4".into(),
            opened_at: 9,
        };
        prefs.online_resume.insert(media.key, online.clone());
        assert_eq!(prefs.last_read_online(media, true), Some(&online));

        // The same local chapter again still makes local the last one.
        assert!(prefs.read_locally(media, 3));
        assert!(prefs.last_read_online(media, true).is_none());
        // Without its files, the online chapter is all there is to go on with.
        assert!(prefs.last_read_online(media, false).is_some());
        assert_eq!(prefs.online_resume[&media.key].key(), online.key());
    }

    #[test]
    fn route_ids_use_separate_namespaces() {
        let offset = i32::MAX as u32;
        assert_eq!(Media::new(offset + 19, true).unwrap().key, 19);
        assert_eq!(Media::new(19, false).unwrap().key, 19);
        assert!(Media::new(19, true).is_err());
        assert!(Media::new(offset + 19, false).is_err());
        assert!(Media::new(offset, true).is_err());
        assert!(Media::new(0, false).is_err());
    }
}
