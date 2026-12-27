//! Unauthenticated catalog requests and their public metadata cache.

use std::{sync::Arc, time::Duration};

use anilist_moe::AniListClient;
use serde_json::{Value, json};

use crate::{
    cache::{
        service::{CachePayload, CacheService, RequestPolicy},
        storage::{CACHE_TTL, Storage},
    },
    rate_limit,
    timing::{self, Category},
};

use super::{
    Staff, StreamingService,
    graphql::{PaginationBudget, query, valid_id},
};

pub(super) mod characters;

const CHARACTER_BUDGET: PaginationBudget = PaginationBudget {
    pages: 200,
    entries: 10_000,
};

const MEDIA_STAFF_QUERY: &str = r#"
query CommunityMediaStaff($mediaId: Int!, $page: Int!) {
    Media(id: $mediaId) {
        staff(page: $page, perPage: 50, sort: [RELEVANCE, ID]) {
            pageInfo { hasNextPage }
            edges {
                role
                node {
                    name { full native } image { large medium }
                    description(asHtml: false) siteUrl
                }
            }
        }
    }
}"#;

/// Load credited staff using the shared public transport and metadata cache.
/// `on_part` gets the staff so far after each page but the last.
pub async fn media_staff(
    id: u32,
    on_part: impl Fn(&[Staff]) + Send + Sync,
) -> Result<Vec<Staff>, String> {
    let _activity = timing::span(Category::Api);
    valid_id(id, "media ID")?;
    let client = rate_limit::client();
    let storage = public_storage().await;
    let mut staff = Vec::new();
    for page in 1..=CHARACTER_BUDGET.pages {
        let (mut entries, has_next) = public_query_mode(
            &client,
            storage.clone(),
            "media-staff",
            MEDIA_STAFF_QUERY,
            json!({"mediaId": id, "page": page}),
            parse_media_staff,
            false,
        )
        .await?;
        if has_next && entries.is_empty() {
            return Err("AniList staff pagination made no progress".into());
        }
        staff.append(&mut entries);
        CHARACTER_BUDGET.check_entries(staff.len())?;
        if !has_next {
            return Ok(staff);
        }
        on_part(&staff);
    }
    Err("AniList staff pagination exceeded the page budget".into())
}

fn parse_media_staff(data: &Value) -> Result<(Vec<Staff>, bool), String> {
    let connection = &data["Media"]["staff"];
    let edges = connection["edges"]
        .as_array()
        .ok_or_else(|| "Invalid AniList staff connection".to_owned())?;
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let entries = edges
        .iter()
        .filter(|edge| edge["node"].is_object())
        .map(|edge| {
            let node = &edge["node"];
            Staff {
                name: text(&node["name"]["full"]),
                native_name: text(&node["name"]["native"]),
                image: node["image"]["large"]
                    .as_str()
                    .or_else(|| node["image"]["medium"].as_str())
                    .unwrap_or_default()
                    .to_owned(),
                role: text(&edge["role"]),
                description: text(&node["description"]),
                site_url: text(&node["siteUrl"]),
            }
        })
        .collect();
    let has_next = connection["pageInfo"]["hasNextPage"]
        .as_bool()
        .ok_or_else(|| "Invalid AniList staff pagination".to_owned())?;
    Ok((entries, has_next))
}

const MEDIA_STREAMING_QUERY: &str = r#"
query CommunityMediaStreaming($mediaId: Int!) {
    Media(id: $mediaId) {
        externalLinks { site url type language color notes isDisabled }
    }
}"#;

/// These links rarely change.
const STREAMING_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// The official services AniList lists for an anime.
pub async fn media_streaming(id: u32) -> Result<Vec<StreamingService>, String> {
    let _activity = timing::span(Category::Api);
    valid_id(id, "media ID")?;
    let client = rate_limit::client();
    let variables = json!({"mediaId": id});
    let Some(storage) = public_storage().await else {
        return parse_media_streaming(&query(&client, MEDIA_STREAMING_QUERY, variables).await?);
    };
    CacheService::new(storage)
        .load_graphql(
            &client,
            format!("community:v1:media-streaming:{variables}"),
            MEDIA_STREAMING_QUERY,
            variables,
            |data, _| parse_media_streaming(data),
            RequestPolicy {
                ttl: STREAMING_TTL,
                stale_on_error: true,
                ..Default::default()
            },
        )
        .await
        .map(|(services, _)| services)
}

fn parse_media_streaming(data: &Value) -> Result<Vec<StreamingService>, String> {
    if !data["Media"].is_object() {
        return Err("AniList returned no title".into());
    }
    let text = |value: &Value| value.as_str().unwrap_or_default().trim().to_owned();
    let mut services = Vec::new();
    for link in data["Media"]["externalLinks"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if link["type"] != "STREAMING" || link["isDisabled"] == true {
            continue;
        }
        // These are opened outside ZanUI, so nothing but a web page may pass.
        let Some(url) = reqwest::Url::parse(&text(&link["url"]))
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))
        else {
            continue;
        };
        let name = text(&link["site"]);
        let note = [text(&link["notes"]), text(&link["language"])]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let service = StreamingService {
            name: if name.is_empty() {
                url.host_str().unwrap_or_default().to_owned()
            } else {
                name
            },
            url: url.into(),
            color: text(&link["color"]),
            note,
        };
        if !services.contains(&service) {
            services.push(service);
        }
    }
    services.sort_by_key(|service| service.name.to_lowercase());
    Ok(services)
}

async fn cached_public_query<T: CachePayload + Send + 'static>(
    storage: Option<Arc<Storage>>,
    namespace: &str,
    variables: Value,
) -> Option<T> {
    let service = CacheService::new(storage?);
    let key = format!("community:v1:{namespace}:{variables}");
    service
        .cached_archived(key, CACHE_TTL)
        .await
        .map(|(value, _)| value)
}

async fn public_storage() -> Option<Arc<Storage>> {
    CacheService::shared()
        .await
        .ok()
        .map(|service| Arc::clone(service.storage()))
}

async fn public_query_mode<T: CachePayload + Clone + Send + 'static>(
    client: &AniListClient,
    storage: Option<Arc<Storage>>,
    namespace: &str,
    document: &'static str,
    variables: Value,
    parse: impl FnOnce(&Value) -> Result<T, String>,
    force: bool,
) -> Result<T, String> {
    if let Some(storage) = storage {
        let key = format!("community:v1:{namespace}:{variables}");
        return CacheService::new(storage)
            .load_graphql(
                client,
                key,
                document,
                variables,
                move |data, _| parse(data),
                RequestPolicy {
                    force,
                    ..Default::default()
                },
            )
            .await
            .map(|(value, _)| value);
    }
    parse(&query(client, document, variables).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_working_streaming_pages_are_listed() {
        let link = |site: &str, url: &str, kind: &str, notes: Value, disabled: bool| {
            json!({
                "site": site, "url": url, "type": kind, "language": null,
                "color": "#FF0000", "notes": notes, "isDisabled": disabled
            })
        };
        let data = json!({"Media": {"externalLinks": [
            link("YouTube", "https://www.youtube.com/@muse", "STREAMING", json!("Muse Asia"), false),
            link("Crunchyroll", "http://www.crunchyroll.com/one-piece", "STREAMING", Value::Null, false),
            link("Crunchyroll", "http://www.crunchyroll.com/one-piece", "STREAMING", Value::Null, false),
            link("Official Site", "https://one-piece.com/", "INFO", Value::Null, false),
            link("Gone", "https://gone.example/", "STREAMING", Value::Null, true),
            link("Local", "file:///etc/passwd", "STREAMING", Value::Null, false),
            link("Script", "javascript:alert(1)", "STREAMING", Value::Null, false),
        ]}});
        let services = parse_media_streaming(&data).unwrap();
        let shown: Vec<_> = services
            .iter()
            .map(|service| (service.name.as_str(), service.note.as_str()))
            .collect();
        assert_eq!(shown, [("Crunchyroll", ""), ("YouTube", "Muse Asia")]);
        let none = json!({"Media": {"externalLinks": null}});
        assert!(parse_media_streaming(&none).unwrap().is_empty());
        assert!(parse_media_streaming(&json!({"Media": null})).is_err());
    }

    #[tokio::test]
    #[ignore = "asks AniList"]
    async fn anilist_lists_streaming_services() {
        let data = query(
            &rate_limit::client(),
            MEDIA_STREAMING_QUERY,
            json!({"mediaId": 154587}),
        )
        .await
        .unwrap();
        let services = parse_media_streaming(&data).unwrap();
        assert!(services.iter().any(|service| service.name == "Crunchyroll"));
    }
}
