//! Authenticated viewer, list download, and list mutation operations.

use std::collections::HashMap;

use anilist_moe::AniListClient;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{
    cache::MediaKind,
    library::{Entry, ListStatus, SyncFields},
    rate_limit, timing,
};

use super::{
    AccountClient, Viewer,
    graphql::{Image, PaginationBudget, RemoteMedia, decode, next_page, query, valid_id},
};

const LIST_BUDGET: PaginationBudget = PaginationBudget {
    pages: 1_000,
    entries: 100_000,
};

const VIEWER_QUERY: &str = r#"
query CommunityViewer {
    Viewer {
        id name avatar { large medium } bannerImage siteUrl
        statistics { anime { count episodesWatched minutesWatched meanScore } }
    }
}"#;

const LIST_QUERY: &str = r#"
query CommunityList($userId: Int!, $chunk: Int!, $type: MediaType!) {
    MediaListCollection(userId: $userId, type: $type, chunk: $chunk, perChunk: 500) {
        hasNextChunk
        lists {
            entries {
                mediaId status score(format: POINT_10_DECIMAL) progress progressVolumes notes updatedAt
                media {
                    id type title { userPreferred romaji english native }
                    coverImage { extraLarge large medium }
                    episodes chapters volumes duration genres isFavourite
                }
            }
        }
    }
}"#;

// Optional variables have no defaults: a missing variable omits the argument,
// unlike an explicit null. This preserves unedited fields on AniList.
const SAVE_QUERY: &str = r#"
mutation CommunitySave($mediaId: Int!, $status: MediaListStatus, $progress: Int,
                       $scoreRaw: Int, $notes: String, $progressVolumes: Int) {
    SaveMediaListEntry(mediaId: $mediaId, status: $status, progress: $progress,
                       scoreRaw: $scoreRaw, notes: $notes,
                       progressVolumes: $progressVolumes) { id mediaId }
}"#;

impl AccountClient {
    /// Validates token syntax locally; `viewer` verifies the credentials with AniList.
    pub fn new(token: &str) -> Result<Self, String> {
        Self::with_client(rate_limit::client(), token)
    }

    fn with_client(mut client: AniListClient, token: &str) -> Result<Self, String> {
        let token = normalize_token(token)?;
        // set_token clones the configuration, retaining the exact shared transport.
        client.set_token(token);
        Ok(Self { client })
    }

    pub async fn viewer(&self) -> Result<Viewer, String> {
        timing::measure(async {
            let data = query(&self.client, VIEWER_QUERY, json!({})).await?;
            let remote: RemoteViewer = decode(&data["Viewer"], "viewer")?;
            valid_id(remote.id, "viewer ID")?;
            let stats = remote
                .statistics
                .and_then(|stats| stats.anime)
                .unwrap_or_default();
            Ok(Viewer {
                id: remote.id,
                name: remote.name,
                avatar: remote.avatar.unwrap_or_default().url(),
                banner: remote.banner_image.unwrap_or_default(),
                site_url: remote.site_url.unwrap_or_default(),
                anime_count: stats.count.unwrap_or_default(),
                episodes_watched: stats.episodes_watched.unwrap_or_default(),
                minutes_watched: stats.minutes_watched.unwrap_or_default(),
                mean_score: stats.mean_score.unwrap_or_default(),
            })
        })
        .await
    }

    /// Verify a restored session's owner with AniList before syncing its saved list.
    pub async fn verify_owner(&self, expected_id: u32) -> Result<(), String> {
        valid_id(expected_id, "owner ID")?;
        let viewer = self.viewer().await?;
        if viewer.id != expected_id {
            return Err(
                "Saved sign-in belongs to a different AniList account. Sign out and reconnect."
                    .into(),
            );
        }
        Ok(())
    }

    /// Downloads all anime and manga chunks atomically, coalescing custom lists.
    /// Account responses never enter the disposable public metadata cache.
    pub async fn list(&self, user_id: u32) -> Result<Vec<Entry>, String> {
        timing::measure(self.list_with_budget(user_id, LIST_BUDGET)).await
    }

    async fn list_with_budget(
        &self,
        user_id: u32,
        budget: PaginationBudget,
    ) -> Result<Vec<Entry>, String> {
        valid_id(user_id, "user ID")?;
        let mut entries = Vec::new();
        let mut seen = HashMap::new();
        for (kind, api_type) in [(MediaKind::Anime, "ANIME"), (MediaKind::Manga, "MANGA")] {
            let mut chunk = 1;
            let mut received = 0;
            loop {
                let data = query(
                    &self.client,
                    LIST_QUERY,
                    json!({"userId": user_id, "chunk": chunk, "type": api_type}),
                )
                .await?;
                let collection: RemoteCollection =
                    decode(&data["MediaListCollection"], "list collection")?;
                let previous_len = seen.len();
                for remote in collection
                    .lists
                    .into_iter()
                    .flatten()
                    .flat_map(|list| list.entries)
                    .flatten()
                {
                    received += 1;
                    budget.check_entries(received)?;
                    let entry = remote.into_entry(kind)?;
                    match seen.insert(entry.media_id, kind) {
                        None => entries.push(entry),
                        Some(previous_kind) if previous_kind != kind => {
                            return Err(
                                "AniList returned the same media ID in anime and manga lists"
                                    .into(),
                            );
                        }
                        Some(_) => {}
                    }
                }
                budget.check_page(
                    chunk,
                    received,
                    seen.len() - previous_len,
                    collection.has_next_chunk,
                )?;
                if !collection.has_next_chunk {
                    break;
                }
                chunk = next_page(chunk)?;
            }
        }
        Ok(entries)
    }

    /// Sends only pending list edits; omitted fields keep their remote values.
    pub async fn save_entry(&self, entry: &Entry) -> Result<(), String> {
        timing::measure(async {
            let data = query(&self.client, SAVE_QUERY, save_variables(entry)?).await?;
            let saved = &data["SaveMediaListEntry"];
            if saved["id"].as_u64().filter(|id| *id > 0).is_none()
                || saved["mediaId"].as_u64() != Some(u64::from(entry.media_id))
            {
                return Err("AniList did not confirm the saved list entry".into());
            }
            Ok(())
        })
        .await
    }
}

fn save_variables(entry: &Entry) -> Result<Value, String> {
    if entry.sync_disabled {
        return Err("This entry is excluded from sync".into());
    }
    valid_id(entry.media_id, "media ID")?;
    let fields = entry.sync_fields;
    let progress = fields.contains(SyncFields::PROGRESS);
    let volumes = entry.is_manga() && fields.contains(SyncFields::VOLUME_PROGRESS);
    let score = fields.contains(SyncFields::SCORE);
    if (progress && entry.progress > i32::MAX as u32)
        || (volumes && entry.volume_progress > i32::MAX as u32)
    {
        return Err("Progress exceeds the GraphQL Int range".into());
    }
    if score && !(0.0..=10.0).contains(&entry.score) {
        return Err("Score must be a finite number between 0 and 10".into());
    }

    let mut variables = Map::new();
    if fields.contains(SyncFields::STATUS) {
        variables.insert("status".into(), json!(entry.status.api_value()));
    }
    if progress {
        variables.insert("progress".into(), json!(entry.progress));
    }
    if volumes {
        variables.insert("progressVolumes".into(), json!(entry.volume_progress));
    }
    if score {
        variables.insert(
            "scoreRaw".into(),
            json!((entry.score * 10.0).round() as u32),
        );
    }
    if fields.contains(SyncFields::NOTES) {
        variables.insert("notes".into(), json!(entry.notes));
    }
    if variables.is_empty() {
        return Err("This entry has no pending sync fields".into());
    }
    variables.insert("mediaId".into(), json!(entry.media_id));
    Ok(Value::Object(variables))
}

fn normalize_token(token: &str) -> Result<&str, String> {
    let token = token.trim();
    let token = match token.split_once(char::is_whitespace) {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("Bearer") => rest.trim(),
        _ => token,
    };
    // RFC 6750 b64token: printable token characters followed only by optional '='.
    let body = token.trim_end_matches('=');
    if body.is_empty()
        || token.eq_ignore_ascii_case("Bearer")
        || !body
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._~+/".contains(&byte))
    {
        return Err("Enter a valid AniList access token (optionally prefixed with Bearer)".into());
    }
    Ok(token)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteViewer {
    id: u32,
    name: String,
    avatar: Option<Image>,
    banner_image: Option<String>,
    site_url: Option<String>,
    statistics: Option<Statistics>,
}

#[derive(Deserialize)]
struct Statistics {
    anime: Option<AnimeStatistics>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AnimeStatistics {
    count: Option<u32>,
    episodes_watched: Option<u32>,
    minutes_watched: Option<u64>,
    mean_score: Option<f32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteCollection {
    has_next_chunk: bool,
    lists: Vec<Option<RemoteList>>,
}

#[derive(Deserialize)]
struct RemoteList {
    entries: Vec<Option<RemoteEntry>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteEntry {
    media_id: u32,
    status: String,
    score: Option<f32>,
    progress: Option<u32>,
    progress_volumes: Option<u32>,
    notes: Option<String>,
    updated_at: Option<u64>,
    media: Option<RemoteMedia>,
}

impl RemoteEntry {
    fn into_entry(self, kind: MediaKind) -> Result<Entry, String> {
        valid_id(self.media_id, "media ID")?;
        let media = self.media.unwrap_or_default();
        if media.id != 0 && media.id != self.media_id {
            return Err("AniList returned mismatched list media IDs".into());
        }
        if let Some(remote_kind) = media.media_type {
            let expected = match kind {
                MediaKind::Anime => anilist_moe::enums::media::MediaType::Anime,
                MediaKind::Manga => anilist_moe::enums::media::MediaType::Manga,
            };
            if remote_kind != expected {
                return Err("AniList returned a mismatched list media type".into());
            }
        }
        if self
            .progress
            .is_some_and(|progress| progress > i32::MAX as u32)
            || (kind == MediaKind::Manga
                && self
                    .progress_volumes
                    .is_some_and(|progress| progress > i32::MAX as u32))
        {
            return Err("AniList returned progress outside the GraphQL Int range".into());
        }
        let score = self.score.unwrap_or_default();
        if !(0.0..=10.0).contains(&score) {
            return Err("AniList returned a score outside the 0..10 range".into());
        }
        let title = media.title.unwrap_or_default();
        let mut entry = Entry {
            media_id: self.media_id,
            media_kind: kind,
            title: title.text(),
            title_english: title.english,
            title_romaji: title.romaji,
            title_native: title.native,
            image: media.cover_image.unwrap_or_default().url(),
            episodes: media.episodes,
            chapters: media.chapters,
            volumes: media.volumes,
            volume_progress: self.progress_volumes.unwrap_or_default(),
            next_airing: None,
            duration_minutes: media.duration.unwrap_or_default(),
            genres: media.genres.unwrap_or_default(),
            status: ListStatus::from_api(&self.status),
            progress: self.progress.unwrap_or_default(),
            score,
            notes: self.notes.unwrap_or_default(),
            favorite: media.is_favourite.unwrap_or_default(),
            sync_disabled: false,
            updated_at: self.updated_at.unwrap_or_default(),
            last_watched_at: None,
            revision: 0,
            sync_fields: SyncFields::NONE,
        };
        entry.normalize();
        Ok(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::AnimePage;

    fn entry(kind: MediaKind) -> Entry {
        Entry::from_page(&AnimePage {
            id: 12,
            media_type: Some(kind),
            ..Default::default()
        })
    }

    #[test]
    fn progress_only_mutation_omits_stale_score_notes_status_and_volumes() {
        let mut entry = entry(MediaKind::Manga);
        entry.sync_fields = SyncFields::NONE;
        entry.notes = "Old local note".into();
        entry.score = 7.0;
        entry.volume_progress = 2;
        entry.progress = 8;
        entry.mark_dirty(SyncFields::PROGRESS);

        assert_eq!(
            save_variables(&entry).unwrap(),
            json!({"mediaId": 12, "progress": 8})
        );
    }

    #[test]
    fn mutation_sends_intentional_clears_and_accumulated_edits() {
        let mut entry = entry(MediaKind::Manga);
        assert_eq!(
            save_variables(&entry).unwrap(),
            json!({"mediaId": 12, "status": "PLANNING"})
        );
        entry.sync_fields = SyncFields::NONE;
        entry.mark_dirty(SyncFields::NOTES | SyncFields::SCORE);
        entry.mark_dirty(SyncFields::VOLUME_PROGRESS);
        assert_eq!(
            save_variables(&entry).unwrap(),
            json!({"mediaId": 12, "notes": "", "scoreRaw": 0, "progressVolumes": 0})
        );
        entry.set_sync_disabled(true);
        assert!(save_variables(&entry).is_err());
    }
}
