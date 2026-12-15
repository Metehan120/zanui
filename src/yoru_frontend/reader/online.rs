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

mod buffer;
pub(super) use buffer::Buffer;

pub(in crate::yoru_frontend) mod provider_preferences {
    use std::cell::Cell;

    // The single Yoru UI thread owns these session-only preferences.
    thread_local! {
        static ALL_AGES_ONLY: Cell<bool> = const { Cell::new(false) };
        static DOWNLOAD_AHEAD: Cell<bool> = const { Cell::new(true) };
    }

    pub(in crate::yoru_frontend) fn all_ages_only() -> bool {
        ALL_AGES_ONLY.get()
    }

    pub(in crate::yoru_frontend) fn set_all_ages_only(enabled: bool) {
        ALL_AGES_ONLY.set(enabled);
    }

    pub(in crate::yoru_frontend) fn download_ahead() -> bool {
        DOWNLOAD_AHEAD.get()
    }

    pub(in crate::yoru_frontend) fn set_download_ahead(enabled: bool) {
        DOWNLOAD_AHEAD.set(enabled);
    }

    #[test]
    fn provider_preferences_have_defaults_and_respect_session_changes() {
        assert!(!all_ages_only());
        assert!(download_ahead());
        set_all_ages_only(true);
        set_download_ahead(false);
        assert!(all_ages_only());
        assert!(!download_ahead());
        set_all_ages_only(false);
        set_download_ahead(true);
    }
}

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

pub(super) async fn search(
    provider: Choice,
    query: String,
    all_ages_only: bool,
) -> Result<Browse, String> {
    let plugin = verified(&provider.id).await?;
    let titles = titles(&plugin, &query, all_ages_only).await?;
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

pub(super) async fn resume(saved: OnlineResume, all_ages_only: bool) -> Result<Browse, String> {
    let plugin = verified(&saved.provider_id).await?;
    // A bookmark never bypasses current verification or the catalog filter.
    let title = titles(&plugin, &saved.title, all_ages_only)
        .await?
        .iter()
        .find(|row| row.id == saved.title_id)
        .cloned()
        .ok_or("The saved title is no longer available with the current catalog filter")?;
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

async fn titles(
    plugin: &MangaPlugin,
    query: &str,
    all_ages_only: bool,
) -> Result<Arc<[Choice]>, String> {
    let titles = plugin
        .search_online_filtered(
            query,
            plugin.manifest().catalog_host.as_deref(),
            all_ages_only,
        )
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
