use crate::yoru_frontend::i18n::tr;
use std::{
    collections::BTreeSet,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use zanui::backend::{
    manga_pages::RemoteChapter,
    manga_plugins::{MangaPlugin, PluginStore, TitleFilter},
};

use super::store::{OnlineResume, blocking};

mod buffer;
pub(super) use buffer::Buffer;

pub(in crate::yoru_frontend) mod provider_preferences {
    use std::cell::Cell;

    use zanui::backend::{manga_plugins::TitleFilter, settings::Settings};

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

    pub(in crate::yoru_frontend) fn title_filter(settings: &Settings) -> TitleFilter {
        if all_ages_only() {
            TitleFilter::AllAges
        } else if settings.enable_hentai && settings.look.provider_adult_titles {
            TitleFilter::Adult
        } else {
            TitleFilter::Teen
        }
    }

    pub(in crate::yoru_frontend) fn download_ahead() -> bool {
        DOWNLOAD_AHEAD.get()
    }

    pub(in crate::yoru_frontend) fn set_download_ahead(enabled: bool) {
        DOWNLOAD_AHEAD.set(enabled);
    }

    #[test]
    fn adult_titles_need_both_settings_and_no_all_ages_filter() {
        let filter = |enable_hentai, provider_adult_titles| {
            let mut settings = Settings {
                enable_hentai,
                ..Settings::default()
            };
            settings.look.provider_adult_titles = provider_adult_titles;
            title_filter(&settings)
        };
        assert_eq!(title_filter(&Settings::default()), TitleFilter::Teen);
        assert_eq!(filter(true, false), TitleFilter::Teen);
        assert_eq!(filter(false, true), TitleFilter::Teen);
        assert_eq!(filter(true, true), TitleFilter::Adult);
        set_all_ages_only(true);
        assert_eq!(filter(true, true), TitleFilter::AllAges);
        set_all_ages_only(false);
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
    /// The chapter it counts as, if the label has a number.
    pub(super) number: Option<u32>,
    pub(super) key: String,
    pub(super) pages: Arc<RemoteChapter>,
    pub(super) browse_back: Option<Box<Browse>>,
}

#[derive(Clone)]
pub(super) enum Request {
    Providers,
    Search(Choice, String, TitleFilter),
    Releases(Choice, Choice),
    Resolve(Choice, Choice, Arc<[Choice]>, Choice),
    Resume(OnlineResume, TitleFilter),
}

impl Request {
    pub(super) fn caption(&self) -> &'static str {
        super::tr(match self {
            Self::Providers => "manga_plugins_loading",
            Self::Search(..) => "online_reader_searching",
            Self::Releases(..) => "online_reader_loading_chapters",
            Self::Resolve(..) => "online_reader_resolving_pages",
            Self::Resume(..) => "online_reader_resuming",
        })
    }

    pub(super) async fn run(self) -> Result<Browse, String> {
        match self {
            Self::Providers => providers().await,
            Self::Search(provider, query, filter) => search(provider, query, filter).await,
            Self::Releases(provider, title) => releases(provider, title).await,
            Self::Resolve(provider, title, chapters, chapter) => {
                resolve(provider, title, chapters, chapter).await
            }
            Self::Resume(saved, filter) => resume(saved, filter).await,
        }
    }
}

impl Release {
    pub(super) fn adjacent(&self, forward: bool) -> Option<Request> {
        let Some(Browse::Chapters {
            provider,
            title,
            chapters,
        }) = self.browse_back.as_deref()
        else {
            return None;
        };
        let index = chapters
            .iter()
            .position(|row| row.id == self.target.chapter_id)?;
        let index = if forward {
            index + 1
        } else {
            index.checked_sub(1)?
        };
        Some(Request::Resolve(
            provider.clone(),
            title.clone(),
            chapters.clone(),
            chapters.get(index)?.clone(),
        ))
    }
}

async fn providers() -> Result<Browse, String> {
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
    filter: TitleFilter,
) -> Result<Browse, String> {
    let plugin = verified(&provider.id).await?;
    let titles = titles(&plugin, &query, filter).await?;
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

pub(super) async fn resume(saved: OnlineResume, filter: TitleFilter) -> Result<Browse, String> {
    let plugin = verified(&saved.provider_id).await?;
    // A bookmark never bypasses current verification or the catalog filter.
    let titles = titles(&plugin, &saved.title, filter).await?;
    let title = saved_choice(
        &titles,
        &saved.title_id,
        "online_reader_saved_title_unavailable",
    )?;
    let chapters = chapters(&plugin, &title.id).await?;
    let chapter = saved_choice(
        &chapters,
        &saved.chapter_id,
        "online_reader_saved_chapter_missing",
    )?;
    let provider = Choice {
        id: saved.provider_id,
        label: plugin.manifest().name.clone(),
    };
    resolve_with(&plugin, provider, title, chapters, chapter).await
}

fn saved_choice(rows: &[Choice], id: &str, missing: &'static str) -> Result<Choice, String> {
    rows.iter()
        .find(|row| row.id == id)
        .cloned()
        .ok_or_else(|| super::tr(missing).to_owned())
}

async fn titles(
    plugin: &MangaPlugin,
    query: &str,
    filter: TitleFilter,
) -> Result<Arc<[Choice]>, String> {
    let titles = plugin
        .search_online_rated(query, plugin.manifest().catalog_host.as_deref(), filter)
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
        return Err(tr("rd_too_many_pages").into());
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
        number: super::progress::chapter_number(&chapter.label),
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
        return Err(tr("rd_bad_entries").into());
    }
    Ok(rows.into())
}
