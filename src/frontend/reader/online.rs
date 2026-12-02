//! Browse verified providers and resolve remote chapters for the reader.

use crate::frontend::widgets::ComboBoxRipple;
use crate::frontend::widgets::{button as feedback_button, ripple_button};
use std::{collections::HashSet, sync::Arc};

use eframe::egui;
use tokio::{runtime::Handle, sync::oneshot};
use zanui::backend::{
    manga_pages::RemoteChapter,
    manga_plugins::{
        InstalledPlugin, MangaPlugin, PluginStore, ProviderChapter, ProviderTitle,
        VerifiedLoadError,
    },
};

use crate::frontend::i18n::tr;

const MAX_PROVIDERS: usize = 32;
const MAX_TITLES: usize = 256;
const MAX_CHAPTERS: usize = 1024;
const MAX_PAGES: usize = 512;
const MAX_ID_BYTES: usize = 256;
const MAX_LABEL_BYTES: usize = 512;
const MAX_QUERY_CHARS: usize = 256;

pub(super) struct Selection {
    pub(super) index: u32,
    pub(super) pages: Arc<RemoteChapter>,
    pub(super) provider_id: String,
    pub(super) title_id: String,
    pub(super) chapter_id: String,
}

pub(super) struct Online {
    runtime: Handle,
    query: String,
    providers: Vec<InstalledPlugin>,
    provider: Option<String>,
    titles: Option<Vec<ProviderTitle>>,
    title: Option<ProviderTitle>,
    chapters: Option<Vec<ProviderChapter>>,
    active: Option<u32>,

    task: Option<tokio::task::JoinHandle<()>>,
    state: State,
    reset: bool,
}

#[derive(Clone)]
enum Request {
    List,
    VerifyProvider(String),
    Search {
        provider_id: String,
        query: String,
    },
    Chapters {
        provider_id: String,
        title_id: String,
    },
    Pages {
        provider_id: String,
        title_id: String,
        chapter_id: String,
        index: u32,
    },
}

enum Output {
    Providers(Vec<InstalledPlugin>),
    Verified,
    Titles(Vec<ProviderTitle>),
    Chapters(Vec<ProviderChapter>),
    Pages(Selection),
}

enum WorkError {
    Unverified,
    Backend(String),
    InvalidResults,
    NoPages,
    WorkerStopped,
}

type Work = Result<Output, WorkError>;

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Working(Request, oneshot::Receiver<Work>),
    Failed(Request, WorkError),
}

impl Online {
    pub(super) fn new(query: String, runtime: Handle, ctx: &egui::Context) -> Self {
        let mut online = Self::idle(query, runtime);
        online.start(Request::List, ctx);
        online
    }

    pub(super) fn idle(query: String, runtime: Handle) -> Self {
        Self {
            runtime,
            query: query
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(MAX_QUERY_CHARS)
                .collect(),
            providers: Vec::new(),
            provider: None,
            titles: None,
            title: None,
            chapters: None,
            active: None,

            task: None,
            state: State::Idle,
            reset: false,
        }
    }

    pub(super) fn ui(&mut self, ui: &mut egui::Ui) {
        let enabled = !self.busy();
        ui.add_enabled_ui(enabled, |ui| self.browse_ui(ui));
        self.status_ui(ui);
    }

    pub(super) fn status_ui(&mut self, ui: &mut egui::Ui) {
        match &self.state {
            State::Idle => {}
            State::Working(request, _) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(match request {
                        Request::List | Request::VerifyProvider(_) => tr!(manga_plugins_loading),
                        Request::Search { .. } => tr!(online_reader_searching),
                        Request::Chapters { .. } => tr!(online_reader_loading_chapters),
                        Request::Pages { .. } => tr!(online_reader_resolving_pages),
                    });
                });
            }
            State::Failed(request, error) => {
                ui.colored_label(ui.visuals().error_fg_color, error.message());
                if feedback_button(ui, tr!(retry)).clicked() {
                    self.start(request.clone(), ui.ctx());
                }
            }
        }
    }

    fn browse_ui(&mut self, ui: &mut egui::Ui) {
        if self.providers.is_empty() {
            if matches!(self.state, State::Idle) {
                ui.label(tr!(online_reader_no_providers));
                if feedback_button(ui, tr!(refresh)).clicked() {
                    self.start(Request::List, ui.ctx());
                }
            }
            return;
        }

        let mut picked = None;
        let selected = self
            .providers
            .iter()
            .find(|entry| Some(&entry.id) == self.provider.as_ref())
            .and_then(|entry| entry.manifest.as_ref().ok())
            .map(|manifest| format!("{} ({})", manifest.name, manifest.id));
        egui::ComboBox::from_id_salt("online-reader-provider")
            .wrap_mode(egui::TextWrapMode::Truncate)
            .selected_text(
                selected
                    .as_deref()
                    .unwrap_or(tr!(online_reader_pick_provider)),
            )
            .show_ui_with_ripple(ui, |ui| {
                for entry in &self.providers {
                    match &entry.manifest {
                        Ok(manifest) => {
                            if ui
                                .selectable_label(
                                    self.provider.as_ref() == Some(&entry.id),
                                    format!("{} ({})", manifest.name, entry.id),
                                )
                                .clicked()
                            {
                                picked = Some(entry.id.clone());
                            }
                        }
                        Err(error) => {
                            ui.add_enabled(false, egui::Button::new(&entry.id))
                                .on_disabled_hover_text(
                                    tr!(online_reader_unavailable; detail = diagnostic(error)),
                                );
                        }
                    }
                }
            });
        if let Some(provider) = picked.filter(|id| Some(id) != self.provider.as_ref()) {
            self.provider = Some(provider.clone());
            self.titles = None;
            self.title = None;
            self.reset_chapter();
            if valid_text(self.query.trim(), MAX_QUERY_CHARS * 4) {
                self.search(ui.ctx());
            } else {
                // Surface verification errors without sending an empty search.
                self.start(Request::VerifyProvider(provider), ui.ctx());
            }
        }
        if self.provider.is_none() {
            if feedback_button(ui, tr!(refresh)).clicked() {
                self.start(Request::List, ui.ctx());
            }
            return;
        }

        // A provider can be picked above in the same pass that starts its default search.
        ui.add_enabled_ui(!self.busy(), |ui| {
            let search = ui
                .horizontal_wrapped(|ui| {
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .hint_text(tr!(online_reader_search_hint))
                            .char_limit(MAX_QUERY_CHARS),
                    );
                    let valid = valid_text(self.query.trim(), MAX_QUERY_CHARS * 4);
                    let enter = ui.is_enabled()
                        && field.lost_focus()
                        && ui.input(|input| input.key_pressed(egui::Key::Enter));
                    ui.add_enabled(valid, ripple_button(egui::Button::new(tr!(search))))
                        .clicked()
                        || (valid && enter)
                })
                .inner;
            if search {
                self.search(ui.ctx());
                return;
            }
            self.titles_ui(ui);
            self.chapters_ui(ui);
        });
    }

    fn titles_ui(&mut self, ui: &mut egui::Ui) {
        let titles = self.titles.as_deref().unwrap_or_default();
        if titles.is_empty() {
            if self.titles.is_some() {
                ui.weak(tr!(online_reader_no_titles));
            }
            if let Some(title) = &self.title {
                ui.label(&title.title);
            }
            return;
        }
        let mut picked = None;
        egui::ComboBox::from_id_salt("online-reader-title")
            .wrap_mode(egui::TextWrapMode::Truncate)
            .selected_text(
                self.title
                    .as_ref()
                    .map_or(tr!(online_reader_pick_title), |title| &title.title),
            )
            .show_ui_with_ripple(ui, |ui| {
                for title in titles {
                    let current = self
                        .title
                        .as_ref()
                        .is_some_and(|current| current.id == title.id);
                    if ui
                        .selectable_label(current, &title.title)
                        .on_hover_text(&title.id)
                        .clicked()
                        && !current
                    {
                        picked = Some(ProviderTitle {
                            id: title.id.clone(),
                            title: title.title.clone(),
                        });
                    }
                }
            });
        if let Some(title) = picked {
            self.title = Some(title);
            self.load_chapters(ui.ctx());
        }
    }

    fn load_chapters(&mut self, ctx: &egui::Context) {
        if let (Some(provider), Some(title)) = (&self.provider, &self.title) {
            let request = Request::Chapters {
                provider_id: provider.clone(),
                title_id: title.id.clone(),
            };
            self.reset_chapter();
            self.start(request, ctx);
        }
    }

    pub(super) fn chapters_ui(&mut self, ui: &mut egui::Ui) {
        ui.add_enabled_ui(!self.busy(), |ui| self.chapter_picker(ui));
    }

    fn chapter_picker(&mut self, ui: &mut egui::Ui) {
        let Some(chapters) = &self.chapters else {
            return;
        };
        if chapters.is_empty() {
            ui.weak(tr!(online_reader_no_chapters));
            if feedback_button(ui, tr!(retry)).clicked() {
                self.load_chapters(ui.ctx());
            }
            return;
        }
        let mut picked = None;
        let selected = self.active.and_then(|index| {
            chapters
                .get(index as usize)
                .map(|chapter| chapter_label(index as usize, chapter))
        });
        egui::ComboBox::from_id_salt("online-reader-chapter")
            .wrap_mode(egui::TextWrapMode::Truncate)
            .selected_text(
                selected
                    .as_deref()
                    .unwrap_or(tr!(online_reader_pick_chapter)),
            )
            .show_ui_with_ripple(ui, |ui| {
                for (index, chapter) in chapters.iter().enumerate() {
                    let index_u32 = index as u32; // Bounded by MAX_CHAPTERS.
                    if ui
                        .selectable_label(
                            self.active == Some(index_u32),
                            chapter_label(index, chapter),
                        )
                        .clicked()
                    {
                        picked = Some(index_u32);
                    }
                }
            });
        if let Some(index) = picked {
            self.select(index, ui.ctx());
        }
    }

    pub(super) fn poll(&mut self) -> Option<Selection> {
        if let State::Working(request, receiver) = &mut self.state {
            let result = match receiver.try_recv() {
                Ok(result) => result,
                Err(oneshot::error::TryRecvError::Empty) => return None,
                Err(oneshot::error::TryRecvError::Closed) => Err(WorkError::WorkerStopped),
            };
            self.task = None;
            self.state = match result {
                Ok(Output::Providers(providers)) => {
                    self.providers = providers;
                    State::Idle
                }
                Ok(Output::Verified) => State::Idle,
                Ok(Output::Titles(titles)) => {
                    self.titles = Some(titles);
                    State::Idle
                }
                Ok(Output::Chapters(chapters)) => {
                    self.chapters = Some(chapters);
                    State::Idle
                }
                Ok(Output::Pages(selection)) => {
                    self.state = State::Idle;
                    self.active = Some(selection.index);
                    return Some(selection);
                }
                Err(error) => State::Failed(request.clone(), error),
            };
        }

        None
    }

    pub(super) fn select(&mut self, index: u32, ctx: &egui::Context) {
        if self.busy() {
            return;
        }
        let (Some(provider), Some(title), Some(chapter)) = (
            &self.provider,
            &self.title,
            self.chapters().get(index as usize),
        ) else {
            return;
        };
        self.start(
            Request::Pages {
                provider_id: provider.clone(),
                title_id: title.id.clone(),
                chapter_id: chapter.id.clone(),
                index,
            },
            ctx,
        );
    }

    pub(super) fn chapters(&self) -> &[ProviderChapter] {
        self.chapters.as_deref().unwrap_or_default()
    }

    pub(super) fn busy(&self) -> bool {
        matches!(self.state, State::Working(..))
    }

    /// The reader takes this immediately after polling, before applying a new selection.
    pub(super) fn take_reset(&mut self) -> bool {
        std::mem::take(&mut self.reset)
    }

    fn reset_chapter(&mut self) {
        self.chapters = None;
        self.active = None;
        self.reset = true;
    }

    fn search(&mut self, ctx: &egui::Context) {
        let query = self.query.trim();
        if let Some(provider_id) = &self.provider
            && valid_text(query, MAX_QUERY_CHARS * 4)
        {
            self.titles = None;
            self.start(
                Request::Search {
                    provider_id: provider_id.clone(),
                    query: query.to_owned(),
                },
                ctx,
            );
        }
    }

    fn start(&mut self, request: Request, ctx: &egui::Context) {
        let (sender, receiver) = oneshot::channel();
        let work = request.clone();

        let repaint = ctx.clone();
        self.task = Some(self.runtime.spawn(async move {
            let result = work.run().await;
            let _ = sender.send(result);
            repaint.request_repaint();
        }));
        self.state = State::Working(request, receiver);
        ctx.request_repaint();
    }
}

impl Drop for Online {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

impl Request {
    async fn run(self) -> Work {
        async fn open_verified_plugin(id: String) -> Result<MangaPlugin, WorkError> {
            tokio::task::spawn_blocking(move || {
                PluginStore::open()
                    .map_err(WorkError::Backend)?
                    .load_verified(&id)
                    .map_err(WorkError::from)
            })
            .await
            .map_err(|_| WorkError::WorkerStopped)?
        }

        match self {
            Self::List => {
                let providers = tokio::task::spawn_blocking(|| PluginStore::open()?.list())
                    .await
                    .map_err(|_| WorkError::WorkerStopped)?
                    .map_err(WorkError::Backend)?;
                // The store validates manifest names and IDs when loading each plugin.
                validate_rows(&providers, MAX_PROVIDERS, |entry| (&entry.id, &entry.id))?;
                Ok(Output::Providers(providers))
            }
            Self::VerifyProvider(provider_id) => {
                open_verified_plugin(provider_id).await?;
                Ok(Output::Verified)
            }
            Self::Search { provider_id, query } => {
                let plugin = open_verified_plugin(provider_id).await?;
                let titles = plugin
                    .search_online(&query, plugin.manifest().catalog_host.as_deref())
                    .await
                    .map_err(WorkError::Backend)?;
                validate_rows(&titles, MAX_TITLES, |title| (&title.id, &title.title))?;
                Ok(Output::Titles(titles))
            }
            Self::Chapters {
                provider_id,
                title_id,
            } => {
                let plugin = open_verified_plugin(provider_id).await?;
                let chapters = plugin
                    .chapters_online(&title_id, plugin.manifest().catalog_host.as_deref())
                    .await
                    .map_err(WorkError::Backend)?;
                validate_rows(&chapters, MAX_CHAPTERS, |chapter| {
                    (&chapter.id, &chapter.label)
                })?;
                Ok(Output::Chapters(chapters))
            }
            Self::Pages {
                provider_id,
                title_id,
                chapter_id,
                index,
            } => {
                let plugin = open_verified_plugin(provider_id.clone()).await?;
                let pages = plugin
                    .pages_online(&chapter_id, plugin.manifest().catalog_host.as_deref())
                    .await
                    .map_err(WorkError::Backend)?;
                if pages.is_empty() {
                    return Err(WorkError::NoPages);
                }
                if pages.len() > MAX_PAGES {
                    return Err(WorkError::InvalidResults);
                }
                let pages = RemoteChapter::new(pages).map_err(WorkError::Backend)?;
                Ok(Output::Pages(Selection {
                    index,
                    pages: Arc::new(pages),
                    provider_id,
                    title_id,
                    chapter_id,
                }))
            }
        }
    }
}

impl From<VerifiedLoadError> for WorkError {
    fn from(error: VerifiedLoadError) -> Self {
        match error {
            VerifiedLoadError::Unverified => Self::Unverified,
            VerifiedLoadError::Other(detail) => Self::Backend(detail),
        }
    }
}

impl WorkError {
    fn message(&self) -> String {
        match self {
            Self::Unverified => tr!(online_reader_verify_provider).into(),
            Self::Backend(detail) => tr!(online_reader_unavailable; detail = diagnostic(detail)),
            Self::InvalidResults => tr!(online_reader_invalid_results).into(),
            Self::NoPages => tr!(online_reader_no_pages).into(),
            Self::WorkerStopped => tr!(online_reader_worker_stopped).into(),
        }
    }
}

fn valid_text(text: &str, max_bytes: usize) -> bool {
    text.len() <= max_bytes && !text.trim().is_empty() && !text.chars().any(char::is_control)
}

fn validate_rows<T>(
    rows: &[T],
    limit: usize,
    fields: impl Fn(&T) -> (&str, &str),
) -> Result<(), WorkError> {
    if rows.len() > limit {
        return Err(WorkError::InvalidResults);
    }
    let mut ids = HashSet::with_capacity(rows.len());
    for row in rows {
        let (id, label) = fields(row);
        if !valid_text(id, MAX_ID_BYTES) || !valid_text(label, MAX_LABEL_BYTES) || !ids.insert(id) {
            return Err(WorkError::InvalidResults);
        }
    }
    Ok(())
}

fn chapter_label(index: usize, chapter: &ProviderChapter) -> String {
    format!("{}. {}", index + 1, chapter.label)
}

fn diagnostic(detail: &str) -> String {
    detail
        .chars()
        .filter(|c| !c.is_control())
        .take(240)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::manga_plugins::ProviderPage;

    fn deliver(online: &mut Online, request: Request, result: Work) {
        let (tx, rx) = oneshot::channel();
        assert!(tx.send(result).is_ok());
        online.state = State::Working(request, rx);
    }

    #[tokio::test]
    async fn verification_failure_keeps_provider_request_for_retry() {
        let mut online = Online::idle(String::new(), Handle::current());
        let request = Request::VerifyProvider("demo".into());
        deliver(
            &mut online,
            request.clone(),
            Err(VerifiedLoadError::Unverified.into()),
        );
        assert!(online.poll().is_none());
        assert!(!online.busy());
        let State::Failed(Request::VerifyProvider(id), error @ WorkError::Unverified) =
            &online.state
        else {
            panic!("expected a retryable provider verification error");
        };
        assert_eq!(id, "demo");
        assert_eq!(error.message(), tr!(online_reader_verify_provider));

        deliver(&mut online, request, Ok(Output::Verified));
        assert!(online.poll().is_none());
        assert!(matches!(online.state, State::Idle));
        assert!(online.titles.is_none());
    }

    #[tokio::test]
    async fn resolved_pages_are_ready_immediately_and_yielded_once() {
        let mut online = Online::idle("Demo".into(), Handle::current());
        let pages = RemoteChapter::new(vec![
            ProviderPage {
                url: "https://img.pages.com/page.png".into(),
            },
            ProviderPage {
                url: "https://other.pages.com/page.png".into(),
            },
        ])
        .unwrap();
        deliver(
            &mut online,
            Request::Pages {
                provider_id: "demo".into(),
                title_id: "title".into(),
                chapter_id: "chapter".into(),
                index: 1,
            },
            Ok(Output::Pages(Selection {
                index: 1,
                pages: Arc::new(pages),
                provider_id: "demo".into(),
                title_id: "title".into(),
                chapter_id: "chapter".into(),
            })),
        );
        assert!(online.busy());
        let selection = online.poll().unwrap();
        assert_eq!(selection.chapter_id, "chapter");
        assert_eq!(selection.pages.len(), 2);
        assert_eq!(online.active, Some(1));
        assert!(!online.busy());
        assert!(online.poll().is_none());
    }

    #[test]
    fn stable_ids_distinguish_releases_with_the_same_label() {
        let chapters = [("release-a", "12.5"), ("release-b", "12.5")];
        assert!(validate_rows(&chapters, 2, |&(id, label)| (id, label)).is_ok());
        let duplicates = [chapters[0], chapters[0]];
        assert!(validate_rows(&duplicates, 2, |&(id, label)| (id, label)).is_err());
    }
}
