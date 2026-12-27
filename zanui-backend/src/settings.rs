//! Persistent settings stored independently of credentials and the expiring cache.

use std::path::PathBuf;

use anilist_moe::enums::media::{MediaFormat, MediaSeason, MediaSort, MediaStatus};
use rkyv::{
    Place,
    rancor::{Fallible, Source},
    with::{ArchiveWith, DeserializeWith, Map, SerializeWith, Skip},
};
use serde::{Deserialize, Serialize};

mod home_layout;
mod look;
mod store;
pub use home_layout::{HomeLayout, HomeSection};
pub use look::{Accent, Backdrop, CornerStyle, Look, Page, PosterSize, SidebarMode, Spoilers};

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

/// The versions of the ToS and Privacy Policy that were last shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SeenPolicies {
    pub terms: u32,
    pub privacy: u32,
}

impl Default for SeenPolicies {
    /// ZanUI did not record these before their second versions.
    fn default() -> Self {
        Self {
            terms: 1,
            privacy: 1,
        }
    }
}

/// The daily checks for a newer ZanUI and for newer policies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Updates {
    pub check: bool,
    /// When GitHub last answered, in Unix seconds.
    pub checked_at: i64,
    /// The latest version it answered with, which was then mentioned.
    pub announced: super::updates::Version,
    pub check_policies: bool,
    /// When the website last answered with the policies.
    pub policies_checked_at: i64,
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            check: true,
            checked_at: 0,
            announced: [0; 3],
            check_policies: true,
            policies_checked_at: 0,
        }
    }
}

// The rkyv layout is retained only to read legacy settings.rkyv files.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, rkyv::Archive, rkyv::Deserialize)]
#[cfg_attr(test, derive(rkyv::Serialize))]
#[serde(default)]
pub struct Settings {
    #[serde(with = "store::shortcut_table")]
    pub shortcuts: super::shortcuts::Shortcuts,
    pub onboarding_complete: bool,
    #[rkyv(with = Skip)]
    pub seen_policies: SeenPolicies,
    #[rkyv(with = Skip)]
    pub updates: Updates,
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
    #[serde(skip_serializing)] // Read old TOML until favorites.rkyv has been written.
    pub favorite_studios: std::collections::BTreeSet<u32>,
    #[serde(skip_serializing)]
    pub favorite_characters: std::collections::BTreeSet<u32>,
    #[rkyv(with = Skip)]
    pub home_layout: HomeLayout,
    #[rkyv(with = Skip)]
    pub look: Look,
    #[serde(skip)]
    #[rkyv(with = Skip)]
    pub discover_presets: Vec<DiscoverPreset>,
    #[serde(skip)]
    #[rkyv(with = Skip)]
    pub search_presets: Vec<SearchPreset>,
    pub continue_watching_sort: ContinueWatchingSort,
    pub title_language: TitleLanguage,
    pub request_interval_ms: u64,
    pub cache_size_gib: f64,
    pub enable_hentai: bool,
    /// The user said they are an adult. Forgotten once every adult setting is off.
    #[rkyv(with = Skip)]
    pub over_18: bool,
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
            seen_policies: SeenPolicies::default(),
            updates: Updates::default(),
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
            home_layout: HomeLayout::default(),
            look: Look::default(),
            discover_presets: Vec::new(),
            search_presets: Vec::new(),
            continue_watching_sort: ContinueWatchingSort::default(),
            title_language: TitleLanguage::Preferred,
            request_interval_ms: super::rate_limit::DEFAULT_REQUEST_INTERVAL.as_millis() as u64,
            cache_size_gib: DEFAULT_CACHE_SIZE_GIB as f64,
            enable_hentai: false,
            over_18: false,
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
    /// Call after changing an adult setting. They can only be turned on by saying so, so one that
    /// is on also counts for settings from before this was asked.
    pub fn update_over_18(&mut self) {
        self.over_18 = self.enable_hentai || self.look.provider_adult_titles;
    }

    pub fn normalized(mut self) -> Self {
        self.update_over_18();
        self.shortcuts.normalize();
        self.look.normalize();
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
