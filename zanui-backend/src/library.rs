//! Persistent user data, deliberately independent of the expiring media cache.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ops::{BitOr, BitOrAssign},
    path::PathBuf,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use arc_swap::ArcSwapOption;
use serde::{Deserialize, Serialize};

use super::cache::{AnimePage, ImageType, MediaKind};

mod store;

/// The list each title of the library is in.
pub type Statuses = HashMap<u32, ListStatus>;

static STATUSES: ArcSwapOption<Statuses> = ArcSwapOption::const_empty();

/// The library as it was last saved, or loaded if it was not saved yet.
pub fn statuses() -> Option<Arc<Statuses>> {
    STATUSES.load_full()
}

const fn default_media_kind() -> MediaKind {
    MediaKind::Anime
}

// Keep backup JSON independent of the cache's archive-only derives.
#[derive(Serialize, Deserialize)]
#[serde(remote = "MediaKind")]
enum StoredMediaKind {
    Anime,
    Manga,
}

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
pub enum ListStatus {
    Watching,
    Planned,
    Completed,
    Paused,
    Dropped,
    Repeating,
}

impl ListStatus {
    pub const ALL: [Self; 6] = [
        Self::Watching,
        Self::Planned,
        Self::Completed,
        Self::Paused,
        Self::Dropped,
        Self::Repeating,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Watching => "Watching",
            Self::Planned => "Planned",
            Self::Completed => "Completed",
            Self::Paused => "Paused",
            Self::Dropped => "Dropped",
            Self::Repeating => "Repeating",
        }
    }

    pub const fn label_for(self, kind: MediaKind) -> &'static str {
        match (kind, self) {
            (MediaKind::Manga, Self::Watching) => "Reading",
            (MediaKind::Manga, Self::Repeating) => "Rereading",
            (MediaKind::Manga, Self::Planned) => "Plan to read",
            _ => self.label(),
        }
    }

    pub const fn api_value(self) -> &'static str {
        match self {
            Self::Watching => "CURRENT",
            Self::Planned => "PLANNING",
            Self::Completed => "COMPLETED",
            Self::Paused => "PAUSED",
            Self::Dropped => "DROPPED",
            Self::Repeating => "REPEATING",
        }
    }

    /// Unknown API statuses are treated as planned, not as active viewing.
    pub fn from_api(value: &str) -> Self {
        match value {
            "CURRENT" => Self::Watching,
            "COMPLETED" => Self::Completed,
            "PAUSED" => Self::Paused,
            "DROPPED" => Self::Dropped,
            "REPEATING" => Self::Repeating,
            _ => Self::Planned,
        }
    }
}

/// Local edits eligible to be sent to AniList. The archived value occupies the
/// same byte as the v2 `dirty` bool; bit zero is reserved for that format.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize,
)]
pub struct SyncFields(u8);

const _: () = {
    assert!(size_of::<ArchivedSyncFields>() == size_of::<bool>());
    assert!(align_of::<ArchivedSyncFields>() == align_of::<bool>());
};

impl SyncFields {
    pub const NONE: Self = Self(0);
    const LEGACY_DIRTY: Self = Self(1);
    pub const STATUS: Self = Self(1 << 1);
    pub const PROGRESS: Self = Self(1 << 2);
    pub const VOLUME_PROGRESS: Self = Self(1 << 3);
    pub const SCORE: Self = Self(1 << 4);
    pub const NOTES: Self = Self(1 << 5);

    const fn all_for(manga: bool) -> Self {
        let fields = Self::STATUS.0 | Self::PROGRESS.0 | Self::SCORE.0 | Self::NOTES.0;
        Self(if manga {
            fields | Self::VOLUME_PROGRESS.0
        } else {
            fields
        })
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, fields: Self) -> bool {
        self.0 & fields.0 == fields.0
    }
}

impl BitOr for SyncFields {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOrAssign for SyncFields {
    fn bitor_assign(&mut self, other: Self) {
        *self = *self | other;
    }
}

// Portable backups are whole snapshots and keep the original JSON format.
mod backup_dirty {
    use super::SyncFields;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(
        fields: &SyncFields,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_bool(!fields.is_empty())
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<SyncFields, D::Error> {
        Ok(if bool::deserialize(deserializer)? {
            SyncFields::all_for(true)
        } else {
            SyncFields::NONE
        })
    }
}

#[derive(
    Clone, Debug, Serialize, Deserialize, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize,
)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub media_id: u32,
    #[serde(with = "StoredMediaKind")]
    pub media_kind: MediaKind,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_english: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_romaji: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_native: Option<String>,
    /// The source URL, including when the corresponding cache image is evicted.
    pub image: String,
    pub episodes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chapters: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volumes: Option<u32>,
    pub volume_progress: u32,
    /// Cached broadcast schedule, independent of local episode progress.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_airing: Option<crate::backend::cache::NextAiring>,
    /// Zero denotes an unknown episode duration.
    pub duration_minutes: u32,
    pub genres: Vec<String>,
    pub status: ListStatus,
    /// Episodes for anime, chapters for manga.
    pub progress: u32,
    pub score: f32,
    pub notes: String,
    pub favorite: bool,
    /// Local-only policy; never included in AniList mutations.
    #[serde(default)]
    pub sync_disabled: bool,
    pub updated_at: u64,
    /// Last recorded episode, chapter, or volume increase; None for unknown history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_watched_at: Option<u64>,
    pub revision: u64,
    #[serde(rename = "dirty", with = "backup_dirty")]
    pub sync_fields: SyncFields,
}

impl Entry {
    pub fn from_page(page: &AnimePage) -> Self {
        let mut entry = Self {
            // An unrepresentable ID stays invalid rather than aliasing another title.
            // Persistence/import validation rejects zero IDs.
            media_id: u32::try_from(page.id).unwrap_or(0),
            media_kind: page.media_type.unwrap_or_else(default_media_kind),
            title: page.title.clone(),
            title_english: page.title_english.clone(),
            title_romaji: page.title_romaji.clone(),
            title_native: page.title_native.clone(),
            image: match &page.image {
                ImageType::CachedImage(url) | ImageType::ImageUrl(url) => url.clone(),
                ImageType::Missing => String::new(),
            },
            episodes: page
                .episodes
                .and_then(|episodes| u32::try_from(episodes).ok())
                .filter(|episodes| *episodes > 0),
            chapters: page
                .chapters
                .and_then(|total| u32::try_from(total).ok())
                .filter(|total| *total > 0),
            volumes: page
                .volumes
                .and_then(|total| u32::try_from(total).ok())
                .filter(|total| *total > 0),
            volume_progress: 0,
            next_airing: page.next_airing.clone().filter(|_| {
                page.media_type != Some(MediaKind::Manga)
                    && !matches!(
                        page.status,
                        Some(
                            crate::backend::cache::Status::Ended
                                | crate::backend::cache::Status::Cancelled
                        )
                    )
            }),
            duration_minutes: page
                .duration_minutes
                .and_then(|duration| u32::try_from(duration).ok())
                .unwrap_or(0),
            genres: page.genres.clone(),
            status: ListStatus::Planned,
            progress: 0,
            score: 0.0,
            notes: String::new(),
            favorite: false,
            sync_disabled: false,
            updated_at: 0,
            last_watched_at: None,
            revision: 0,
            sync_fields: SyncFields::NONE,
        };
        // Adding a title requests a list status, not a reset of remote list data.
        entry.mark_dirty(SyncFields::STATUS);
        entry
    }

    pub fn is_manual(&self) -> bool {
        self.media_id > i32::MAX as u32
    }

    pub fn is_manga(&self) -> bool {
        self.media_kind == MediaKind::Manga
    }

    pub fn progress_total(&self) -> Option<u32> {
        if self.is_manga() {
            self.chapters
        } else {
            self.episodes
        }
    }

    /// Call after a local edit, retaining the revision submitted to an in-flight sync.
    pub fn mark_dirty(&mut self, fields: SyncFields) {
        if fields.is_empty() {
            return;
        }
        // Even at exhaustion the token must change, so an old acknowledgement
        // cannot clear an edit made while its request was in flight.
        self.revision = self.revision.checked_add(1).unwrap_or(1);
        self.updated_at = now();
        if !self.is_manual() {
            self.sync_fields |= fields;
        }
    }

    pub fn is_dirty(&self) -> bool {
        !self.sync_fields.is_empty()
    }

    pub fn pending_sync(&self) -> bool {
        !self.is_manual() && self.is_dirty() && !self.sync_disabled
    }

    /// Changing local policy invalidates queued snapshots without creating a remote edit.
    pub fn set_sync_disabled(&mut self, disabled: bool) {
        if !self.is_manual() && self.sync_disabled != disabled {
            self.sync_disabled = disabled;
            self.revision = self.revision.checked_add(1).unwrap_or(1);
        }
    }

    /// Repairs editable numeric values without changing revision or sync state.
    pub fn normalize(&mut self) {
        self.score = if self.score.is_nan() {
            0.0
        } else {
            self.score.clamp(0.0, 10.0)
        };
        for total in [&mut self.episodes, &mut self.chapters, &mut self.volumes] {
            if *total == Some(0) {
                *total = None;
            }
        }
        if let Some(total) = self.progress_total() {
            self.progress = self.progress.min(total);
        }
        if self.is_manga() {
            if let Some(total) = self.volumes {
                self.volume_progress = self.volume_progress.min(total);
            }
            self.next_airing = None;
        }
    }
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[serde(deny_unknown_fields)]
pub struct RemovalStamp {
    pub removed_at: u64,
    pub revision: u64,
}

/// A local-only grouping of library titles, keyed by their shared anime/manga media IDs.
#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[serde(deny_unknown_fields)]
pub struct CustomList {
    pub id: u64,
    pub name: String,
    #[serde(default)]
    pub media_ids: Vec<u32>,
}

#[derive(
    Clone, Debug, Default, Serialize, Deserialize, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize,
)]
#[serde(deny_unknown_fields)]
pub struct Library {
    pub entries: Vec<Entry>,
    pub owner_id: Option<u32>,
    pub last_synced: Option<u64>,
    #[serde(default)]
    pub removed: BTreeMap<u32, RemovalStamp>,
    /// Never reset when a title is re-added: remove/add/remove must get a new token.
    #[serde(default)]
    pub removal_revision: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub custom_lists: Vec<CustomList>,
    /// High-water mark for list IDs, retained even after deleting all lists.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub last_custom_list_id: u64,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

fn custom_list_name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

impl Library {
    pub fn create_custom_list(&mut self, name: &str) -> Result<u64, String> {
        let name = self.check_custom_list_name(name, None)?;
        let id = self
            .custom_lists
            .iter()
            .map(|list| list.id)
            .fold(self.last_custom_list_id, u64::max)
            .checked_add(1)
            .ok_or_else(|| "Custom list IDs are exhausted".to_string())?;
        self.custom_lists.push(CustomList {
            id,
            name: name.to_owned(),
            media_ids: Vec::new(),
        });
        self.last_custom_list_id = id;
        Ok(id)
    }

    pub fn rename_custom_list(&mut self, id: u64, name: &str) -> Result<(), String> {
        let index = self
            .custom_lists
            .iter()
            .position(|list| list.id == id)
            .ok_or_else(|| "Custom list not found".to_string())?;
        let name = self.check_custom_list_name(name, Some(id))?;
        self.custom_lists[index].name = name.to_owned();
        Ok(())
    }

    fn check_custom_list_name<'a>(
        &self,
        name: &'a str,
        except_id: Option<u64>,
    ) -> Result<&'a str, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Custom list name cannot be blank".into());
        }
        let key = custom_list_name_key(name);
        if self
            .custom_lists
            .iter()
            .any(|list| Some(list.id) != except_id && custom_list_name_key(&list.name) == key)
        {
            return Err("A custom list with that name already exists".into());
        }
        Ok(name)
    }

    /// Removes only the grouping, not any of its titles.
    pub fn remove_custom_list(&mut self, id: u64) -> bool {
        let previous_len = self.custom_lists.len();
        self.custom_lists.retain(|list| list.id != id);
        if self.custom_lists.len() == previous_len {
            return false;
        }
        self.last_custom_list_id = self.last_custom_list_id.max(id);
        true
    }

    /// Changes local membership without editing the title or queuing sync.
    /// Adding membership requires the title to already be in the library.
    pub fn set_custom_list_membership(&mut self, id: u64, media_id: u32, member: bool) -> bool {
        if member && self.entry(media_id).is_none() {
            return false;
        }
        let Some(list) = self.custom_lists.iter_mut().find(|list| list.id == id) else {
            return false;
        };
        if member {
            if list.media_ids.contains(&media_id) {
                return false;
            }
            list.media_ids.push(media_id);
            true
        } else {
            let previous_len = list.media_ids.len();
            list.media_ids.retain(|&id| id != media_id);
            list.media_ids.len() != previous_len
        }
    }

    pub fn entry(&self, media_id: u32) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.media_id == media_id)
    }

    pub fn entry_mut(&mut self, media_id: u32) -> Option<&mut Entry> {
        self.entries
            .iter_mut()
            .find(|entry| entry.media_id == media_id)
    }

    /// Adding an existing title leaves its local edits and revision untouched.
    pub fn add(&mut self, page: &AnimePage) -> &mut Entry {
        let media_id = u32::try_from(page.id).unwrap_or(0);
        let removed = self.removed.remove(&media_id);
        let index = if let Some(index) = self
            .entries
            .iter()
            .position(|entry| entry.media_id == media_id)
        {
            index
        } else {
            let mut entry = Entry::from_page(page);
            if let Some(stamp) = removed {
                // Do not let an acknowledgement for the previous incarnation
                // mark this manually re-added entry as uploaded.
                entry.revision = stamp
                    .revision
                    .checked_add(1)
                    .expect("Entry revision exhausted");
            }
            self.entries.push(entry);
            self.entries.len() - 1
        };
        &mut self.entries[index]
    }

    /// Creates a title in a separate, unbound manual library.
    pub fn add_manual(
        &mut self,
        title: &str,
        kind: MediaKind,
        total: Option<i32>,
        volumes: Option<i32>,
    ) -> Result<u32, String> {
        let title = title.trim();
        let manga = kind == MediaKind::Manga;
        if title.is_empty() {
            return Err("A title is required".into());
        }
        if total.is_some_and(|n| n <= 0)
            || volumes.is_some_and(|n| n <= 0)
            || (!manga && volumes.is_some())
        {
            return Err("Invalid manual library totals".into());
        }
        if self.owner_id.is_some() || self.entries.iter().any(|entry| !entry.is_manual()) {
            return Err("Manual titles require a separate library".into());
        }
        let id = self
            .entries
            .iter()
            .map(|entry| entry.media_id)
            .chain(self.removed.last_key_value().map(|(&id, _)| id))
            .max()
            .unwrap_or_default()
            .max(i32::MAX as u32)
            .checked_add(1)
            .ok_or("Manual library IDs exhausted")?;
        let mut entry = Entry::from_page(&AnimePage {
            id: id as usize,
            title: title.to_owned(),
            media_type: Some(kind),
            episodes: if manga { None } else { total },
            chapters: if manga { total } else { None },
            volumes,
            ..Default::default()
        });
        entry.sync_disabled = true;
        self.entries.push(entry);
        Ok(id)
    }

    pub fn is_removed(&self, media_id: u32) -> bool {
        self.removed.contains_key(&media_id)
    }

    /// Local only; no remote deletion is queued.
    pub fn remove(&mut self, media_id: u32) -> bool {
        let Some(entry) = self.entry(media_id) else {
            return false;
        };
        self.removal_revision = self.removal_revision.max(entry.revision);
        self.entries.retain(|entry| entry.media_id != media_id);
        for list in &mut self.custom_lists {
            list.media_ids.retain(|&id| id != media_id);
        }
        self.stamp_removed(media_id);
        true
    }

    /// Also used for imported markers, with fresh local race-protection tokens.
    pub fn stamp_removed(&mut self, media_id: u32) {
        self.removal_revision = self
            .removal_revision
            .checked_add(1)
            .expect("Removal revision exhausted");
        self.removed.insert(
            media_id,
            RemovalStamp {
                removed_at: now(),
                revision: self.removal_revision,
            },
        );
    }

    /// Bind before any account-specific sync. Signing out must not clear this ID.
    pub fn bind_owner(&mut self, id: u32) -> Result<(), String> {
        if id == 0 || id > i32::MAX as u32 {
            return Err("Library owner ID must be a positive GraphQL Int".into());
        }
        match self.owner_id {
            Some(owner) if owner != id => Err(format!(
                "Library belongs to account {owner}; cannot bind it to account {id}"
            )),
            _ => {
                self.owner_id = Some(id);
                Ok(())
            }
        }
    }

    /// Merge a successful remote fetch after binding its owner. Missing remote
    /// entries are not deletions, and local favorites are never overwritten.
    pub fn merge_remote(&mut self, remote: Vec<Entry>) {
        self.merge_remote_with_removed(remote, &BTreeMap::new());
    }

    /// Only restore stamps explicitly captured for this request and still unchanged.
    pub fn merge_remote_with_removed(
        &mut self,
        remote: Vec<Entry>,
        restore: &BTreeMap<u32, RemovalStamp>,
    ) {
        for mut incoming in remote {
            if incoming.media_id == 0 || incoming.is_manual() {
                continue;
            }
            if let Some(stamp) = self.removed.get(&incoming.media_id) {
                if restore.get(&incoming.media_id) != Some(stamp) {
                    continue;
                }
                self.removed.remove(&incoming.media_id);
            }
            incoming.normalize();
            incoming.sync_fields = SyncFields::NONE;
            if let Some(local) = self.entry_mut(incoming.media_id) {
                // Global IDs cannot change kind: doing so reinterprets chapter/episode progress.
                if local.is_dirty()
                    || local.sync_disabled
                    || local.media_kind != incoming.media_kind
                {
                    continue;
                }
                incoming.favorite = local.favorite;
                // Remote updated_at also changes for notes/score edits, so only
                // use it as an approximate watch time when progress increases.
                incoming.last_watched_at = if incoming.progress > local.progress
                    || (incoming.is_manga() && incoming.volume_progress > local.volume_progress)
                {
                    incoming.last_watched_at.or(Some(incoming.updated_at))
                } else {
                    local.last_watched_at
                };
                // Revisions are local edit tokens, not remote list metadata.
                incoming.revision = local.revision;
                *local = incoming;
            } else {
                self.entries.push(incoming);
            }
        }
        self.last_synced = Some(now());
    }

    pub fn acknowledge(&mut self, id: u32, revision: u64) {
        if let Some(entry) = self.entry_mut(id)
            && entry.revision == revision
            && !entry.sync_disabled
        {
            entry.sync_fields = SyncFields::NONE;
        }
    }

    pub fn to_json(&self) -> Result<String, String> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Persistence);
        self.validate()?;
        serde_json::to_string_pretty(self)
            .map_err(|error| format!("Could not serialize library: {error}"))
    }

    /// Imports are pending local changes, even if their source was fully synced.
    /// Keep the original owner so importing cannot silently cross accounts.
    /// Custom lists round-trip in the decoded backup, but the workspace's merge
    /// import currently imports only titles and removal markers.
    pub fn from_json(json: &str) -> Result<Self, String> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Persistence);
        let mut library: Self =
            serde_json::from_str(json).map_err(|error| format!("Invalid library JSON: {error}"))?;
        library.validate()?;
        for entry in &mut library.entries {
            entry.sync_fields = SyncFields::NONE;
            entry.mark_dirty(SyncFields::all_for(entry.is_manga()));
        }
        library.last_synced = None;
        Ok(library)
    }

    fn validate(&self) -> Result<(), String> {
        self.validate_for_store(false)
    }

    fn validate_for_store(&self, manual: bool) -> Result<(), String> {
        if manual
            && (self.owner_id.is_some()
                || self.entries.iter().any(|entry| {
                    !entry.sync_disabled
                        || entry.is_dirty()
                        || !entry.image.is_empty()
                        || entry.title.trim().is_empty()
                }))
        {
            return Err("Invalid manual library entry or owner".into());
        }
        validate_library(
            manual,
            self.owner_id,
            self.removal_revision,
            self.entries.iter().map(|entry| EntryFields {
                media_id: entry.media_id,
                score: entry.score,
                manga: entry.is_manga(),
                episodes: entry.episodes,
                chapters: entry.chapters,
                volumes: entry.volumes,
                progress: entry.progress,
                volume_progress: entry.volume_progress,
            }),
            self.removed.iter().map(|(&id, stamp)| (id, stamp.revision)),
            self.custom_lists
                .iter()
                .map(|list| (list.id, list.name.as_str(), list.media_ids.iter().copied())),
        )
    }
}

impl ArchivedLibrary {
    fn validate(&self, manual: bool) -> Result<(), String> {
        if manual
            && (self.owner_id.is_some()
                || self.entries.iter().any(|entry| {
                    !entry.sync_disabled
                        || entry.sync_fields.0 != 0
                        || !entry.image.is_empty()
                        || entry.title.as_str().trim().is_empty()
                }))
        {
            return Err("Invalid manual library entry or owner".into());
        }
        validate_library(
            manual,
            self.owner_id.as_ref().map(|id| id.to_native()),
            self.removal_revision.to_native(),
            self.entries.iter().map(|entry| EntryFields {
                media_id: entry.media_id.to_native(),
                score: entry.score.to_native(),
                manga: matches!(entry.media_kind, super::cache::ArchivedMediaKind::Manga),
                episodes: entry.episodes.as_ref().map(|total| total.to_native()),
                chapters: entry.chapters.as_ref().map(|total| total.to_native()),
                volumes: entry.volumes.as_ref().map(|total| total.to_native()),
                progress: entry.progress.to_native(),
                volume_progress: entry.volume_progress.to_native(),
            }),
            self.removed
                .iter()
                .map(|(id, stamp)| (id.to_native(), stamp.revision.to_native())),
            self.custom_lists.iter().map(|list| {
                (
                    list.id.to_native(),
                    list.name.as_str(),
                    list.media_ids.iter().map(|id| id.to_native()),
                )
            }),
        )
    }
}

struct EntryFields {
    media_id: u32,
    score: f32,
    manga: bool,
    episodes: Option<u32>,
    chapters: Option<u32>,
    volumes: Option<u32>,
    progress: u32,
    volume_progress: u32,
}

fn validate_library<'a, Members: ExactSizeIterator<Item = u32>>(
    manual: bool,
    owner_id: Option<u32>,
    removal_revision: u64,
    entries: impl ExactSizeIterator<Item = EntryFields>,
    removed: impl Iterator<Item = (u32, u64)>,
    lists: impl ExactSizeIterator<Item = (u64, &'a str, Members)>,
) -> Result<(), String> {
    if owner_id.is_some_and(|id| id == 0 || id > i32::MAX as u32) {
        return Err("Library owner ID must be a positive GraphQL Int".into());
    }
    let mut ids = HashSet::with_capacity(entries.len());
    for entry in entries {
        if !valid_library_id(entry.media_id, manual) {
            return Err(if manual {
                "Invalid manual library media ID"
            } else {
                "Library media IDs must be positive GraphQL Ints"
            }
            .into());
        }
        if !ids.insert(entry.media_id) {
            return Err(format!("Duplicate library media ID {}", entry.media_id));
        }
        if !entry.score.is_finite() || !(0.0..=10.0).contains(&entry.score) {
            return Err(format!(
                "Score for media {} must be between 0 and 10",
                entry.media_id
            ));
        }
        for (label, total) in [
            ("Episode", entry.episodes),
            ("Chapter", entry.chapters),
            ("Volume", entry.volumes),
        ] {
            if total == Some(0) {
                return Err(format!(
                    "{label} total for media {} must be positive or null",
                    entry.media_id
                ));
            }
        }
        if entry.progress > i32::MAX as u32
            || (entry.manga && entry.volume_progress > i32::MAX as u32)
        {
            return Err(format!(
                "Progress for media {} exceeds the GraphQL Int range",
                entry.media_id
            ));
        }
        if let Some(total) = if entry.manga {
            entry.chapters
        } else {
            entry.episodes
        } && entry.progress > total
        {
            return Err(format!(
                "Progress for media {} exceeds its {} total",
                entry.media_id,
                if entry.manga { "chapter" } else { "episode" }
            ));
        }
        if entry.manga
            && entry
                .volumes
                .is_some_and(|total| entry.volume_progress > total)
        {
            return Err(format!(
                "Volume progress for media {} exceeds its volume total",
                entry.media_id
            ));
        }
    }
    for (id, revision) in removed {
        if !valid_library_id(id, manual) || revision == 0 || revision > removal_revision {
            return Err("Invalid library removal stamp".into());
        }
        if ids.contains(&id) {
            return Err(format!("Media {id} is both present and removed"));
        }
    }
    let mut list_ids = HashSet::with_capacity(lists.len());
    let mut list_names = HashSet::with_capacity(lists.len());
    for (list_id, name, members_iter) in lists {
        if list_id == 0 || !list_ids.insert(list_id) {
            return Err(format!("Invalid or duplicate custom list ID {}", list_id));
        }
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed != name {
            return Err(format!(
                "Custom list {} must have a trimmed, nonblank name",
                list_id
            ));
        }
        if !list_names.insert(custom_list_name_key(name)) {
            return Err(format!("Duplicate custom list name: {name}"));
        }
        let mut members = HashSet::with_capacity(members_iter.len());
        for id in members_iter {
            if !ids.contains(&id) || !members.insert(id) {
                return Err(format!(
                    "Invalid or duplicate media ID {id} in custom list {}",
                    list_id
                ));
            }
        }
    }
    Ok(())
}

fn valid_library_id(id: u32, manual: bool) -> bool {
    id != 0 && (id > i32::MAX as u32) == manual
}

#[derive(Clone, Debug)]
pub struct LibraryStore {
    path: PathBuf,
    manual: bool,
    /// Whether `statuses` follows this file.
    published: bool,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
