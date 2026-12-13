use std::{
    collections::BTreeSet,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use zanui::backend::{
    manga_pages::RemoteChapter,
    manga_plugins::{MangaPlugin, PluginStore},
};

use super::store::{OnlineResume, blocking};

#[derive(Clone)]
pub(super) struct Choice {
    pub(super) id: String,
    pub(super) label: String,
}

#[derive(Clone)]
pub(super) enum Browse {
    Providers(Arc<[Choice]>),
    Search(Choice),
    Titles {
        provider: Choice,
        titles: Arc<[Choice]>,
    },
    Chapters {
        provider: Choice,
        title: Choice,
        chapters: Arc<[Choice]>,
    },
    Approve(Release),
}

#[derive(Clone)]
pub(super) struct Release {
    pub(super) target: OnlineResume,
    pub(super) label: String,
    pub(super) key: String,
    pub(super) pages: Arc<RemoteChapter>,
    pub(super) browse_back: Option<Box<Browse>>,
}

pub(super) async fn providers() -> Result<Browse, String> {
    blocking(|| {
        let choices = PluginStore::open()?
            .list()
            .map_err(|error| error.to_string())?
            .into_iter()
            .filter_map(|plugin| {
                if !plugin.trusted {
                    return None;
                }
                Some(Choice {
                    id: plugin.id,
                    label: plugin.manifest.ok()?.name,
                })
            })
            .take(32)
            .collect::<Vec<_>>();
        Ok(Browse::Providers(choices.into()))
    })
    .await
}

async fn verified(id: &str) -> Result<MangaPlugin, String> {
    let id = id.to_owned();
    blocking(move || {
        PluginStore::open()?
            .load_verified(&id)
            .map_err(|e| e.to_string())
    })
    .await
}

pub(super) async fn search(provider: Choice, query: String) -> Result<Browse, String> {
    let plugin = verified(&provider.id).await?;
    let titles = titles(&plugin, &query).await?;
    Ok(Browse::Titles { provider, titles })
}

pub(super) async fn releases(provider: Choice, title: Choice) -> Result<Browse, String> {
    let plugin = verified(&provider.id).await?;
    let chapters = chapters(&plugin, &title.id).await?;
    Ok(Browse::Chapters {
        provider,
        title,
        chapters,
    })
}

pub(super) async fn resolve(
    provider: Choice,
    title: Choice,
    chapters: Arc<[Choice]>,
    chapter: Choice,
) -> Result<Browse, String> {
    let plugin = verified(&provider.id).await?;
    resolve_with(&plugin, provider, title, chapters, chapter).await
}

pub(super) async fn resume(saved: OnlineResume) -> Result<Browse, String> {
    let plugin = verified(&saved.provider_id).await?;
    // A bookmark never bypasses current verification or the all-ages filter.
    let title = titles(&plugin, &saved.title)
        .await?
        .iter()
        .find(|row| row.id == saved.title_id)
        .cloned()
        .ok_or("The saved title is no longer available in all-ages results")?;
    let chapters = chapters(&plugin, &title.id).await?;
    let chapter = chapters
        .iter()
        .find(|row| row.id == saved.chapter_id)
        .cloned()
        .ok_or("The saved release is no longer available")?;
    let provider = Choice {
        id: saved.provider_id,
        label: plugin.manifest().name.clone(),
    };
    resolve_with(&plugin, provider, title, chapters, chapter).await
}

async fn titles(plugin: &MangaPlugin, query: &str) -> Result<Arc<[Choice]>, String> {
    let titles = plugin
        .search_online_filtered(query, plugin.manifest().catalog_host.as_deref(), true)
        .await?;
    choices(
        titles.into_iter().map(|row| Choice {
            id: row.id,
            label: row.title,
        }),
        256,
    )
}

async fn chapters(plugin: &MangaPlugin, id: &str) -> Result<Arc<[Choice]>, String> {
    let chapters = plugin
        .chapters_online(id, plugin.manifest().catalog_host.as_deref())
        .await?;
    choices(
        chapters.into_iter().map(|row| Choice {
            id: row.id,
            label: row.label,
        }),
        1024,
    )
}

async fn resolve_with(
    plugin: &MangaPlugin,
    provider: Choice,
    title: Choice,
    chapters: Arc<[Choice]>,
    chapter: Choice,
) -> Result<Browse, String> {
    let pages = plugin
        .pages_online(&chapter.id, plugin.manifest().catalog_host.as_deref())
        .await?;
    if pages.len() > 512 {
        return Err("Provider returned too many pages".into());
    }
    // Construction checks URL descriptors only; reader.rs still needs user approval
    // of the actual image hosts before calling fetch.
    let pages = Arc::new(RemoteChapter::new(pages)?);
    let target = OnlineResume {
        provider_id: provider.id.clone(),
        title_id: title.id.clone(),
        title: title.label.clone(),
        chapter_id: chapter.id,
        opened_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    };
    Ok(Browse::Approve(Release {
        key: target.key(),
        target,
        label: chapter.label,
        pages,
        browse_back: Some(Box::new(Browse::Chapters {
            provider,
            title,
            chapters,
        })),
    }))
}

fn choices(rows: impl Iterator<Item = Choice>, limit: usize) -> Result<Arc<[Choice]>, String> {
    let rows = rows.take(limit + 1).collect::<Vec<_>>();
    let mut ids = BTreeSet::new();
    let valid = |text: &str, max| {
        text.len() <= max && !text.trim().is_empty() && !text.chars().any(char::is_control)
    };
    if rows.len() > limit
        || rows
            .iter()
            .any(|row| !valid(&row.id, 256) || !valid(&row.label, 512) || !ids.insert(&row.id))
    {
        return Err("Provider returned invalid or duplicate entries".into());
    }
    Ok(rows.into())
}
