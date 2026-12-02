//! Persistent settings stored independently of credentials and the expiring cache.

use std::{
    ffi::OsString,
    fs::{self, File, Metadata, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use anilist_moe::enums::media::{MediaFormat, MediaSeason, MediaSort, MediaStatus};
use rkyv::{
    Archive, Place,
    api::high::{HighDeserializer, HighSerializer, HighValidator},
    bytecheck::CheckBytes,
    rancor::{Error as ArchiveError, Fallible, Source},
    ser::allocator::ArenaHandle,
    util::AlignedVec,
    with::{ArchiveWith, DeserializeWith, Map, SerializeWith, Skip},
};
use serde::{Deserialize, Serialize};

pub const DEFAULT_CACHE_SIZE_GIB: u64 = 5;
pub const MIN_CACHE_SIZE_GIB: f64 = 0.25;
pub const MAX_CACHE_SIZE_GIB: u64 = 100;
// One finite slider step above the maximum, so the preference round-trips in JSON.
pub const INFINITE_CACHE_SIZE_GIB: f64 = MAX_CACHE_SIZE_GIB as f64 + 0.25;
pub const INFINITE_CACHE_BYTES: u64 = u64::MAX;

pub fn normalize_cache_size_gib(gib: f64) -> f64 {
    if !gib.is_finite() {
        DEFAULT_CACHE_SIZE_GIB as f64
    } else if gib > MAX_CACHE_SIZE_GIB as f64 {
        INFINITE_CACHE_SIZE_GIB
    } else {
        gib.max(MIN_CACHE_SIZE_GIB)
    }
}

pub fn cache_size_bytes(gib: f64) -> u64 {
    let gib = normalize_cache_size_gib(gib);
    if gib == INFINITE_CACHE_SIZE_GIB {
        INFINITE_CACHE_BYTES
    } else {
        (gib * (1024.0 * 1024.0 * 1024.0)).round() as u64
    }
}

const SETTINGS_HEADER: &[u8; 16] = b"ZANUI-SETTINGS02";
const DISCOVER_PRESETS_HEADER: &[u8; 16] = b"ZANUI-DISCOVER02";
const SEARCH_PRESETS_HEADER: &[u8; 16] = b"ZANUI-SEARCH--02";
const MAX_SETTINGS_BYTES: u64 = 64 * 1024;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum TitleLanguage {
    #[default]
    Preferred,
    English,
    Romaji,
    Native,
}

impl TitleLanguage {
    pub const ALL: [Self; 4] = [Self::Preferred, Self::English, Self::Romaji, Self::Native];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Preferred => "AniList default",
            Self::English => "English",
            Self::Romaji => "Japanese (romaji)",
            Self::Native => "Japanese (native)",
        }
    }

    pub fn select<'a>(
        self,
        preferred: &'a str,
        english: Option<&'a str>,
        romaji: Option<&'a str>,
        native: Option<&'a str>,
    ) -> &'a str {
        let requested = match self {
            Self::Preferred => Some(preferred),
            Self::English => english,
            Self::Romaji => romaji,
            Self::Native => native,
        };
        [requested, Some(preferred), english, romaji, native]
            .into_iter()
            .flatten()
            .find(|title| !title.trim().is_empty())
            .unwrap_or("Untitled anime")
    }
}

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ContinueWatchingSort {
    LatestEpisode,
    #[default]
    LatestWatched,
    Trending,
}

impl ContinueWatchingSort {
    pub const ALL: [Self; 3] = [Self::LatestEpisode, Self::LatestWatched, Self::Trending];

    pub fn label(self) -> &'static str {
        match self {
            Self::LatestEpisode => "Latest episode release",
            Self::LatestWatched => "Latest watched",
            Self::Trending => "Trending",
        }
    }
}

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    pub const fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }
}

/// Straight-alpha RGBA colors.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[serde(default)]
pub struct ThemePalette {
    pub background: [u8; 4],
    pub sidebar: [u8; 4],
    pub surface: [u8; 4],
    pub text: [u8; 4],
    pub muted: [u8; 4],
    pub accent: [u8; 4],
    pub logo: [u8; 4],
    pub border: [u8; 4],
    pub gold: [u8; 4],
}

impl Default for ThemePalette {
    fn default() -> Self {
        Self {
            background: [15, 19, 24, 255],
            sidebar: [18, 23, 29, 255],
            surface: [24, 31, 38, 255],
            text: [233, 238, 235, 255],
            muted: [152, 168, 176, 255],
            accent: [128, 227, 196, 255],
            logo: [128, 227, 196, 255],
            border: [38, 51, 59, 255],
            gold: [241, 194, 125, 255],
        }
    }
}

impl ThemePalette {
    pub const fn light() -> Self {
        Self {
            background: [243, 247, 246, 255],
            sidebar: [232, 239, 237, 255],
            surface: [255, 255, 255, 255],
            text: [26, 43, 39, 255],
            muted: [82, 104, 97, 255],
            accent: [20, 112, 86, 255],
            logo: [128, 227, 196, 255],
            border: [192, 208, 202, 255],
            gold: [137, 88, 17, 255],
        }
    }
}

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
pub enum MotionPreference {
    #[default]
    Full,
    Reduced,
}

impl MotionPreference {
    pub const ALL: [Self; 2] = [Self::Full, Self::Reduced];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Full => "Full",
            Self::Reduced => "Reduced",
        }
    }
}

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
pub enum DefaultAddMode {
    #[default]
    Ask,
    Sync,
    WithoutSync,
}

impl DefaultAddMode {
    pub const ALL: [Self; 3] = [Self::Ask, Self::Sync, Self::WithoutSync];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask",
            Self::Sync => "Sync",
            Self::WithoutSync => "Without Sync",
        }
    }

    pub const fn without_sync(self) -> Option<bool> {
        match self {
            Self::Ask => None,
            Self::Sync => Some(false),
            Self::WithoutSync => Some(true),
        }
    }
}

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
pub enum PeriodicAction {
    Nothing,
    #[default]
    Sync,
    Pull,
}

impl PeriodicAction {
    pub const ALL: [Self; 3] = [Self::Nothing, Self::Sync, Self::Pull];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Nothing => "Nothing",
            Self::Sync => "Sync",
            Self::Pull => "Pull",
        }
    }
}

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum UiLanguage {
    #[default]
    English,
    Turkish,
    Japanese,
}

impl UiLanguage {
    pub const ALL: [Self; 3] = [Self::English, Self::Turkish, Self::Japanese];
}

pub const DEFAULT_SHOW_NOTIFICATION_POPUPS: bool = false;
pub const DEFAULT_NOTIFICATION_POPUP_SECONDS: u64 = 10;
pub const NOTIFICATION_POPUP_SECONDS: std::ops::RangeInclusive<u64> = 1..=15;

pub const MAX_FILTER_PRESETS: usize = 20;
pub const MAX_FILTER_PRESET_NAME: usize = 48;

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum DiscoverFeed {
    #[default]
    Trending,
    Popular,
    TopRated,
    Upcoming,
}

// AniList enums do not implement Archive. Pin the numeric representation here
// instead of depending on the dependency's enum layout.
macro_rules! archive_media_enum {
    ($adapter:ident, $value:ident, [$($variant:ident),+ $(,)?]) => {
        struct $adapter;

        impl $adapter {
            const VALUES: &'static [$value] = &[$($value::$variant),+];
        }

        impl ArchiveWith<$value> for $adapter {
            type Archived = u8;
            type Resolver = u8;

            fn resolve_with(_: &$value, index: u8, out: Place<u8>) {
                out.write(index);
            }
        }

        impl<S: Fallible + ?Sized> SerializeWith<$value, S> for $adapter
        where S::Error: Source {
            fn serialize_with(value: &$value, _: &mut S) -> Result<u8, S::Error> {
                Self::VALUES.iter().position(|candidate| candidate == value).map(|index| index as u8)
                    .ok_or_else(|| S::Error::new(std::io::Error::other("Unsupported media filter")))
            }
        }

        impl<D: Fallible + ?Sized> DeserializeWith<u8, $value, D> for $adapter
        where D::Error: Source {
            fn deserialize_with(index: &u8, _: &mut D) -> Result<$value, D::Error> {
                Self::VALUES.get(*index as usize).copied()
                    .ok_or_else(|| D::Error::new(std::io::Error::other("Invalid archived media filter")))
            }
        }
    };
}

archive_media_enum!(
    ArchiveMediaFormat,
    MediaFormat,
    [
        Tv, TvShort, Movie, Special, Ova, Ona, Music, Manga, Novel, OneShot, Unknown
    ]
);
archive_media_enum!(
    ArchiveMediaStatus,
    MediaStatus,
    [
        Finished,
        Releasing,
        NotYetReleased,
        Cancelled,
        Hiatus,
        Unknown
    ]
);
archive_media_enum!(
    ArchiveMediaSeason,
    MediaSeason,
    [Winter, Spring, Summer, Fall, Unknown]
);
archive_media_enum!(
    ArchiveMediaSort,
    MediaSort,
    [
        Id,
        IdDesc,
        TitleRomaji,
        TitleRomajiDesc,
        TitleEnglish,
        TitleEnglishDesc,
        TitleNative,
        TitleNativeDesc,
        Type,
        TypeDesc,
        Format,
        FormatDesc,
        StartDate,
        StartDateDesc,
        EndDate,
        EndDateDesc,
        Score,
        ScoreDesc,
        Popularity,
        PopularityDesc,
        Trending,
        TrendingDesc,
        Episodes,
        EpisodesDesc,
        Duration,
        DurationDesc,
        Status,
        StatusDesc,
        Chapters,
        ChaptersDesc,
        Volumes,
        VolumesDesc,
        UpdatedAt,
        UpdatedAtDesc,
        SearchMatch,
        Favourites,
        FavouritesDesc
    ]
);

#[derive(
    Clone, Debug, Default, PartialEq, Eq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize,
)]
pub struct DiscoverPreset {
    pub name: String,
    pub manga: bool,
    pub feed: DiscoverFeed,
    pub genre: String,
    #[rkyv(with = Map<ArchiveMediaFormat>)]
    pub format: Option<MediaFormat>,
    #[rkyv(with = Map<ArchiveMediaStatus>)]
    pub status: Option<MediaStatus>,
    #[rkyv(with = Map<ArchiveMediaSort>)]
    pub sort: Option<MediaSort>,
    #[rkyv(with = Map<ArchiveMediaSeason>)]
    pub season: Option<MediaSeason>,
    pub year: Option<i32>,
    pub minimum_score: i32,
}

#[derive(
    Clone, Debug, Default, PartialEq, Eq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize,
)]
pub struct SearchPreset {
    pub name: String,
    pub manga: bool,
    pub genre: String,
    pub tag: String,
    #[rkyv(with = Map<ArchiveMediaFormat>)]
    pub format: Option<MediaFormat>,
    #[rkyv(with = Map<ArchiveMediaStatus>)]
    pub status: Option<MediaStatus>,
    #[rkyv(with = Map<ArchiveMediaSort>)]
    pub sort: Option<MediaSort>,
    #[rkyv(with = Map<ArchiveMediaSeason>)]
    pub season: Option<MediaSeason>,
    pub year: Option<i32>,
    pub minimum_score: i32,
}

pub const MAX_SEARCH_PRESET_TAG: usize = 128;

fn normalize_filter_presets<T>(
    presets: &mut Vec<T>,
    fields: impl Fn(&mut T) -> (&mut String, &mut String, &mut Option<i32>, &mut i32),
) {
    presets.truncate(MAX_FILTER_PRESETS);
    let mut names = std::collections::HashSet::new();
    presets.retain_mut(|preset| {
        let (name, genre, year, score) = fields(preset);
        *name = name.trim().chars().take(MAX_FILTER_PRESET_NAME).collect();
        if genre == "Hentai" || genre.len() > 32 {
            genre.clear();
        }
        *year = year.filter(|year| (1900..=2100).contains(year));
        *score = (*score).clamp(0, 100);
        !name.is_empty() && names.insert(name.clone())
    });
}

#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct Settings {
    pub shortcuts: super::shortcuts::Shortcuts,
    pub onboarding_complete: bool,
    pub interface_scale: f32,
    pub ui_language: UiLanguage,
    pub motion: MotionPreference,
    pub default_add_mode: DefaultAddMode,
    pub show_frame_times: bool,

    pub glass_home_page: bool,
    pub use_spotlight_banner_for_home_background: bool,
    pub show_glass_background_accent_tint: bool,

    pub custom_theme: bool,
    pub theme_mode: ThemeMode,
    pub theme_palette: ThemePalette,
    pub favorite_studios: std::collections::BTreeSet<u32>,
    pub favorite_characters: std::collections::BTreeSet<u32>,
    #[rkyv(with = Skip)]
    pub discover_presets: Vec<DiscoverPreset>,
    #[rkyv(with = Skip)]
    pub search_presets: Vec<SearchPreset>,
    pub continue_watching_sort: ContinueWatchingSort,
    pub title_language: TitleLanguage,
    pub request_interval_ms: u64,
    pub cache_size_gib: f64,
    pub enable_hentai: bool,
    pub sync_after_edits: bool,
    pub periodic_action: PeriodicAction,
    pub notify_sync_started: bool,
    pub notify_sync_complete: bool,

    pub notify_episode_aired: bool,
    pub notify_background_metadata_errors: bool,
    pub show_notification_popups: bool,
    pub notification_popup_seconds: u64,
    pub anilist_client_id: String,
    pub backup_path: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            shortcuts: Default::default(),
            onboarding_complete: false,
            interface_scale: 1.0,
            ui_language: UiLanguage::default(),
            motion: MotionPreference::default(),
            default_add_mode: DefaultAddMode::default(),
            show_frame_times: false,

            glass_home_page: true,
            use_spotlight_banner_for_home_background: false,
            show_glass_background_accent_tint: true,

            custom_theme: false,
            theme_mode: ThemeMode::System,
            theme_palette: ThemePalette::default(),
            favorite_studios: Default::default(),
            favorite_characters: Default::default(),
            discover_presets: Vec::new(),
            search_presets: Vec::new(),
            continue_watching_sort: ContinueWatchingSort::default(),
            title_language: TitleLanguage::Preferred,
            request_interval_ms: super::rate_limit::DEFAULT_REQUEST_INTERVAL.as_millis() as u64,
            cache_size_gib: DEFAULT_CACHE_SIZE_GIB as f64,
            enable_hentai: false,
            sync_after_edits: true,
            periodic_action: PeriodicAction::default(),
            notify_sync_started: true,
            notify_sync_complete: true,

            notify_episode_aired: true,
            notify_background_metadata_errors: true,
            show_notification_popups: DEFAULT_SHOW_NOTIFICATION_POPUPS,
            notification_popup_seconds: DEFAULT_NOTIFICATION_POPUP_SECONDS,
            anilist_client_id: String::new(),
            backup_path: String::new(),
        }
    }
}

impl Settings {
    pub fn normalized(mut self) -> Self {
        self.shortcuts.normalize();
        self.notification_popup_seconds = self.notification_popup_seconds.clamp(
            *NOTIFICATION_POPUP_SECONDS.start(),
            *NOTIFICATION_POPUP_SECONDS.end(),
        );
        self.interface_scale = if self.interface_scale.is_finite() {
            self.interface_scale.clamp(0.8, 1.5)
        } else {
            1.0
        };
        self.request_interval_ms = self.request_interval_ms.clamp(
            super::rate_limit::MIN_REQUEST_INTERVAL.as_millis() as u64,
            super::rate_limit::MAX_REQUEST_INTERVAL.as_millis() as u64,
        );
        self.cache_size_gib = normalize_cache_size_gib(self.cache_size_gib);
        for (value, limit) in [
            (&mut self.anilist_client_id, 128),
            (&mut self.backup_path, 4096),
        ] {
            if let Some((boundary, _)) = value.char_indices().nth(limit) {
                value.truncate(boundary);
            }
        }
        self.favorite_studios
            .retain(|id| *id > 0 && *id <= i32::MAX as u32);
        self.favorite_characters
            .retain(|id| *id > 0 && *id <= i32::MAX as u32);
        normalize_filter_presets(&mut self.discover_presets, |p| {
            (&mut p.name, &mut p.genre, &mut p.year, &mut p.minimum_score)
        });
        normalize_filter_presets(&mut self.search_presets, |p| {
            (&mut p.name, &mut p.genre, &mut p.year, &mut p.minimum_score)
        });
        for preset in &mut self.search_presets {
            preset.tag = preset
                .tag
                .trim()
                .chars()
                .take(MAX_SEARCH_PRESET_TAG)
                .collect();
        }
        self
    }
}

#[derive(Clone, Debug)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn open() -> Result<Self, String> {
        let directories = directories::ProjectDirs::from("dev", "zanui", "ZanUI")
            .ok_or_else(|| "Local application data directory is unavailable".to_string())?;
        Ok(Self::at(directories.data_local_dir().join("settings.rkyv")))
    }

    /// Choose a path without touching the filesystem until load/save.
    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<Settings, String> {
        self.load_existing().map(Option::unwrap_or_default)
    }

    fn preset_stores(&self) -> (Self, Self) {
        (
            Self::at(self.path.with_file_name("discover-presets.rkyv")),
            Self::at(self.path.with_file_name("search-presets.rkyv")),
        )
    }

    pub fn load_existing(&self) -> Result<Option<Settings>, String> {
        let (discover, search) = self.preset_stores();
        let settings = self.read_archive::<Settings>(SETTINGS_HEADER)?;
        let discover = discover.read_archive::<Vec<DiscoverPreset>>(DISCOVER_PRESETS_HEADER)?;
        let search = search.read_archive::<Vec<SearchPreset>>(SEARCH_PRESETS_HEADER)?;
        if settings.is_none() && discover.is_none() && search.is_none() {
            return Ok(None);
        }
        let mut settings = settings.unwrap_or_default();
        settings.discover_presets = discover.unwrap_or_default();
        settings.search_presets = search.unwrap_or_default();
        Ok(Some(settings.normalized()))
    }

    /// Preserve unreadable files rather than overwriting a failed load.
    pub fn save(&self, settings: &Settings) -> Result<(), String> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Persistence);
        let (discover_store, search_store) = self.preset_stores();
        let previous: Option<Settings> = self.read_archive(SETTINGS_HEADER)?;
        let old_discover: Option<Vec<DiscoverPreset>> =
            discover_store.read_archive(DISCOVER_PRESETS_HEADER)?;
        let old_search: Option<Vec<SearchPreset>> =
            search_store.read_archive(SEARCH_PRESETS_HEADER)?;
        let mut settings = settings.clone().normalized();
        let discover = std::mem::take(&mut settings.discover_presets);
        let search = std::mem::take(&mut settings.search_presets);
        let discover_changed = old_discover
            .as_ref()
            .map_or(!discover.is_empty(), |old| old != &discover);
        let search_changed = old_search
            .as_ref()
            .map_or(!search.is_empty(), |old| old != &search);
        let preset_only =
            (discover_changed || search_changed) && previous.as_ref() == Some(&settings);
        let clean_settings = (!preset_only)
            .then(|| self.encode(SETTINGS_HEADER, &settings))
            .transpose()?;
        if discover_changed {
            discover_store
                .write_bytes(&discover_store.encode(DISCOVER_PRESETS_HEADER, &discover)?)?;
        }
        if search_changed {
            search_store.write_bytes(&search_store.encode(SEARCH_PRESETS_HEADER, &search)?)?;
        }
        if let Some(bytes) = clean_settings {
            self.write_bytes(&bytes)?;
        }
        Ok(())
    }

    fn describe(&self, error: impl std::fmt::Display) -> String {
        format!("{}: {error}", self.path.display())
    }

    fn read_archive<T: Archive>(&self, header: &[u8; 16]) -> Result<Option<T>, String>
    where
        T::Archived: for<'a> CheckBytes<HighValidator<'a, ArchiveError>>
            + rkyv::Deserialize<T, HighDeserializer<ArchiveError>>,
    {
        self.read_archive_inner(header)
            .map_err(|error| self.describe(error))
    }

    fn read_archive_inner<T: Archive>(&self, header: &[u8; 16]) -> Result<Option<T>, String>
    where
        T::Archived: for<'a> CheckBytes<HighValidator<'a, ArchiveError>>
            + rkyv::Deserialize<T, HighDeserializer<ArchiveError>>,
    {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Persistence);
        let Some(metadata) = regular_metadata(&self.path)? else {
            return Ok(None);
        };
        let mut options = OpenOptions::new();
        options.read(true);
        // Prevent a substituted symlink or FIFO from being followed or blocking.
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(0x20000 | 0x800); // O_NOFOLLOW | O_NONBLOCK
        }
        let file = options
            .open(&self.path)
            .map_err(|_| "Could not open settings file".to_string())?;
        let opened = file
            .metadata()
            .map_err(|_| "Could not inspect settings file".to_string())?;
        let current = regular_metadata(&self.path)?
            .ok_or_else(|| "Settings file changed while opening".to_string())?;
        if !opened.is_file() || !same_file(&metadata, &opened) || !same_file(&current, &opened) {
            return Err("Settings file changed while opening".into());
        }
        if opened.len() > MAX_SETTINGS_BYTES {
            return Err("Settings file exceeds the 64 KiB size limit".into());
        }
        let mut bytes = AlignedVec::<16>::new();
        std::io::copy(&mut file.take(MAX_SETTINGS_BYTES + 1), &mut bytes)
            .map_err(|_| "Could not read settings file".to_string())?;
        if bytes.len() as u64 > MAX_SETTINGS_BYTES {
            return Err("Settings file exceeds the 64 KiB size limit".into());
        }
        let payload = bytes
            .strip_prefix(header)
            .ok_or("Unsupported settings archive")?;
        let payload = crate::persistence::verified_payload(payload)?;
        let archived = rkyv::access::<T::Archived, ArchiveError>(payload)
            .map_err(|_| "Invalid settings archive")?;
        rkyv::deserialize::<T, ArchiveError>(archived)
            .map(Some)
            .map_err(|_| "Invalid archived settings data".into())
    }

    fn encode(
        &self,
        header: &[u8; 16],
        value: &impl for<'a> rkyv::Serialize<HighSerializer<AlignedVec, ArenaHandle<'a>, ArchiveError>>,
    ) -> Result<AlignedVec, String> {
        let mut bytes = AlignedVec::<16>::new();
        bytes.extend_from_slice(header);
        bytes.extend_from_slice(&[0; crate::persistence::DIGEST_LEN]);
        let mut bytes = rkyv::api::high::to_bytes_in::<_, ArchiveError>(value, bytes)
            .map_err(|_| self.describe("Could not encode settings archive"))?;
        if bytes.len() as u64 > MAX_SETTINGS_BYTES {
            return Err(self.describe("File exceeds the 64 KiB size limit"));
        }
        let payload_start = header.len() + crate::persistence::DIGEST_LEN;
        let digest = crate::persistence::digest(&bytes[payload_start..]);
        bytes[header.len()..payload_start].copy_from_slice(&digest);
        Ok(bytes)
    }

    fn write_bytes(&self, bytes: &[u8]) -> Result<(), String> {
        self.write_bytes_inner(bytes)
            .map_err(|error| self.describe(error))
    }

    fn write_bytes_inner(&self, bytes: &[u8]) -> Result<(), String> {
        fs::create_dir_all(self.parent())
            .map_err(|_| "Could not create settings directory".to_string())?;
        let (temp_path, mut temp_file) = self.create_temp()?;
        let result = (|| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                temp_file
                    .set_permissions(fs::Permissions::from_mode(0o600))
                    .map_err(|_| "Could not secure settings file permissions".to_string())?;
            }
            temp_file
                .write_all(bytes)
                .and_then(|()| temp_file.sync_all())
                .map_err(|_| "Could not write settings file".to_string())?;
            drop(temp_file);
            regular_metadata(&self.path)?;
            fs::rename(&temp_path, &self.path)
                .map_err(|_| "Could not replace settings file".to_string())?;
            #[cfg(unix)]
            File::open(self.parent())
                .and_then(|directory| directory.sync_all())
                .map_err(|_| "Could not sync settings directory".to_string())?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp_path);
        }
        result
    }

    fn parent(&self) -> &Path {
        self.path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    }

    fn create_temp(&self) -> Result<(PathBuf, File), String> {
        let filename = self
            .path
            .file_name()
            .ok_or_else(|| "Settings path must name a file".to_string())?;
        for _ in 0..128 {
            let mut name = OsString::from(".");
            name.push(filename);
            name.push(format!(
                ".{}.{}.tmp",
                std::process::id(),
                TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
            let path = self.parent().join(name);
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
                Err(_) => return Err("Could not create temporary settings file".into()),
            }
        }
        Err("Could not create a unique temporary settings file".into())
    }
}

fn regular_metadata(path: &Path) -> Result<Option<Metadata>, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(Some(metadata)),
        Ok(_) => Err("Settings path must be a regular file, not a symlink or directory".into()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(_) => Err("Could not inspect settings path".into()),
    }
}

fn same_file(first: &Metadata, second: &Metadata) -> bool {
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

#[cfg(test)]
mod integrity_tests {
    use super::*;

    #[test]
    fn settings_and_both_preset_files_reject_checksum_damage() {
        let directory = tempfile::tempdir().unwrap();
        let store = SettingsStore::at(directory.path().join("settings.rkyv"));
        let settings = Settings {
            discover_presets: vec![DiscoverPreset {
                name: "Discover".into(),
                ..Default::default()
            }],
            search_presets: vec![SearchPreset {
                name: "Search".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        store.save(&settings).unwrap();
        let (discover, search) = store.preset_stores();
        for file in [&store, &discover, &search] {
            let valid = fs::read(file.path()).unwrap();
            let mut corrupted = valid.clone();
            corrupted[SETTINGS_HEADER.len()] ^= 1;
            fs::write(file.path(), &corrupted).unwrap();
            assert!(store.load().unwrap_err().contains("checksum mismatch"));
            assert!(store.save(&settings).is_err());
            assert_eq!(fs::read(file.path()).unwrap(), corrupted);
            fs::write(file.path(), valid).unwrap();
        }
    }
}
