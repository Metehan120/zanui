//! Unauthenticated catalog requests and their public metadata cache.

use std::sync::Arc;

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
    Staff,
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
pub async fn media_staff(id: u32) -> Result<Vec<Staff>, String> {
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
