//! GraphQL transport, validation, and wire types shared by community requests.

use anilist_moe::AniListClient;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

pub(super) async fn query(
    client: &AniListClient,
    document: &'static str,
    variables: Value,
) -> Result<Value, String> {
    let response = client
        .query(document, Some(&variables))
        .await
        .map_err(|error| format!("AniList request failed: {error}"))?;
    graphql_data(response)
}

fn graphql_data(mut response: Value) -> Result<Value, String> {
    // Never treat a partial GraphQL result as success, even with HTTP 200.
    if let Some(errors) = response.get("errors").filter(|errors| !errors.is_null())
        && errors.as_array().is_none_or(|errors| !errors.is_empty())
    {
        let message = match errors.as_array() {
            Some(errors) => errors
                .iter()
                .map(|error| error["message"].as_str().unwrap_or("Unknown GraphQL error"))
                .collect::<Vec<_>>()
                .join("; "),
            None => errors.to_string(),
        };
        return Err(format!("AniList GraphQL error: {message}"));
    }
    if !response["data"].is_object() {
        return Err("AniList returned no GraphQL data".into());
    }
    Ok(response["data"].take())
}

pub(super) fn decode<T: DeserializeOwned>(value: &Value, label: &str) -> Result<T, String> {
    serde_json::from_value(value.clone())
        .map_err(|error| format!("Invalid AniList {label}: {error}"))
}

pub(super) fn valid_id(id: u32, label: &str) -> Result<(), String> {
    if id == 0 || id > i32::MAX as u32 {
        return Err(format!("{label} must be a positive GraphQL Int"));
    }
    Ok(())
}

pub(super) fn next_page(page: u32) -> Result<u32, String> {
    page.checked_add(1)
        .filter(|page| *page <= i32::MAX as u32)
        .ok_or_else(|| "AniList pagination exceeds the GraphQL Int range".into())
}

// Generous bounds for automatic downloads, not the individual-page public APIs.
// Entry budgets count received non-null entries, including custom-list duplicates
// and overlapping pages, so even responses making slow progress remain bounded.
#[derive(Clone, Copy)]
pub(super) struct PaginationBudget {
    pub(super) pages: u32,
    pub(super) entries: usize,
}

impl PaginationBudget {
    pub(super) fn check_entries(self, received: usize) -> Result<(), String> {
        if received > self.entries {
            return Err(format!(
                "AniList pagination exceeded the {} entry budget",
                self.entries
            ));
        }
        Ok(())
    }

    pub(super) fn check_page(
        self,
        page: u32,
        received: usize,
        added: usize,
        has_next: bool,
    ) -> Result<(), String> {
        self.check_entries(received)?;
        if has_next && added == 0 {
            return Err("AniList pagination hasNext=true but added no new unique IDs".into());
        }
        if page > self.pages || (has_next && page >= self.pages) {
            return Err(format!(
                "AniList pagination exceeded the {} page budget",
                self.pages
            ));
        }
        if has_next && received >= self.entries {
            return Err(format!(
                "AniList pagination exhausted the {} entry budget",
                self.entries
            ));
        }
        Ok(())
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Image {
    extra_large: Option<String>,
    large: Option<String>,
    medium: Option<String>,
}

impl Image {
    pub(super) fn url(self) -> String {
        [self.extra_large, self.large, self.medium]
            .into_iter()
            .flatten()
            .find(|url| !url.is_empty())
            .unwrap_or_default()
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Title {
    user_preferred: Option<String>,
    pub(super) romaji: Option<String>,
    pub(super) english: Option<String>,
    pub(super) native: Option<String>,
}

impl Title {
    pub(super) fn text(&self) -> String {
        [
            &self.user_preferred,
            &self.romaji,
            &self.english,
            &self.native,
        ]
        .into_iter()
        .flatten()
        .find(|title| !title.is_empty())
        .cloned()
        .unwrap_or_default()
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RemoteMedia {
    #[serde(default)]
    pub(super) id: u32,
    #[serde(rename = "type")]
    pub(super) media_type: Option<anilist_moe::enums::media::MediaType>,
    pub(super) title: Option<Title>,
    pub(super) cover_image: Option<Image>,
    pub(super) episodes: Option<u32>,
    pub(super) chapters: Option<u32>,
    pub(super) volumes: Option<u32>,
    pub(super) duration: Option<u32>,
    pub(super) genres: Option<Vec<String>>,
    pub(super) is_favourite: Option<bool>,
}
