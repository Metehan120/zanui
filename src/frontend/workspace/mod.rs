mod account;
mod account_view;
mod backups;
mod continue_watching;
mod file_dialog;
mod manga_plugins;
mod notifications;
mod persistence;

mod settings;
mod shortcuts;
mod theme_editor;
mod theme_files;
mod view;

#[cfg(test)]
mod tests;

use super::{collection::CollectionUi, jumps::SettingsCategory};
use eframe::egui;
use persistence::Write;
use std::{
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};
use tokio::{runtime::Runtime, task::JoinHandle};
use zanui::backend::{
    account::{ArcToken, SavedAccount, Token},
    cache::AnimePage,
    community::{AccountClient, Viewer},
    library::{Entry, Library, ListStatus, SyncFields},
    rate_limit,
    settings::{
        ContinueWatchingSort, PeriodicAction, Settings, ThemeMode, ThemePalette, TitleLanguage,
        UiLanguage,
    },
};

const PERIODIC_SYNC_INTERVAL: Duration = Duration::from_secs(450);
const SYNC_COOLDOWN: Duration = Duration::from_secs(3);

enum Message {
    WatchingMetadata {
        generation: u64,
        finished: bool,
        result: Result<Vec<zanui::backend::watching::WatchingMetadata>, String>,
    },
    Loaded(Result<Library, String>),
    SettingsLoaded(Result<Option<Settings>, String>),
    MangaPlugins(manga_plugins::Update),
    ThemeImported(Result<ThemePalette, String>),
    ThemeExported(Result<(), String>),
    ThemePathSelected(String),
    ThemeDialogCancelled,

    BackupPathSelected(String),
    BackupDialogCancelled,
    SettingsStored {
        revision: u64,
        result: Result<(), String>,
    },
    AccountLoaded {
        epoch: u64,
        result: Result<Option<SavedAccount>, String>,
    },
    AccountStored {
        epoch: u64,
        forget: bool,
        result: Result<(), String>,
    },
    Saved {
        revision: u64,
        result: Result<(), String>,
    },
    Connected {
        epoch: u64,
        result: Result<(AccountClient, Viewer, ArcToken), String>,
    },
    ProfileRefreshed {
        epoch: u64,
        owner: u32,
        result: Result<Viewer, String>,
    },
    UploadRequested {
        epoch: u64,
        id: u32,
        revision: u64,
        reply: tokio::sync::oneshot::Sender<bool>,
    },
    Uploaded {
        epoch: u64,
        id: u32,
        revision: u64,
    },
    Synced {
        epoch: u64,
        result: Result<Vec<Entry>, String>,
    },
    Imported(Result<Library, String>),
    Exported(Result<(), String>),
    CacheSize(Result<CacheUsage, String>),
    CacheLimitChanged {
        gib: f64,
        result: Result<(), String>,
    },
}

struct CacheUsage {
    payload_bytes: u64,
    file_bytes: Option<u64>,
    limit_bytes: Option<u64>,
}

pub struct Workspace {
    pub shortcuts: zanui::backend::shortcuts::Shortcuts,
    pub shortcut_capture: Option<zanui::backend::shortcuts::Action>,
    shortcut_error: Option<String>,
    runtime: Arc<Runtime>,
    sender: mpsc::Sender<Message>,
    receiver: mpsc::Receiver<Message>,
    pub library: Library,
    pub collection: CollectionUi,
    pub ready: bool,
    initialized: bool,
    onboarding_complete: bool,
    writes: Option<mpsc::Sender<Write>>,
    writer: Option<thread::JoinHandle<()>>,
    revision: u64,
    saved_revision: u64,
    save_error: Option<String>,
    load_error: Option<String>,
    client: Option<AccountClient>,
    viewer: Option<Viewer>,
    epoch: u64,
    account_task: Option<JoinHandle<()>>,
    profile_task: Option<JoinHandle<()>>,
    profile_busy: bool,
    profile_refresh_pending: bool,
    account_busy: bool,
    account_error: Option<String>,
    account_storage_error: Option<String>,
    account_storage_pending: bool,
    account_remembered: bool,
    account_needs_verification: bool,
    account_notice: String,
    token: Token,
    client_id: String,
    show_token: bool,
    auto_sync: bool,
    periodic_action: PeriodicAction,
    periodic_action_edited: bool,
    sync_due: Option<Instant>,
    sync_not_before: Option<Instant>,
    sync_requested: Option<bool>,
    restore_requested:
        Option<std::collections::BTreeMap<u32, zanui::backend::library::RemovalStamp>>,
    restore_in_flight: std::collections::BTreeMap<u32, zanui::backend::library::RemovalStamp>,
    periodic_sync_due: Option<Instant>,
    sync_progress: (usize, usize),
    backup_path: String,
    backup_busy: bool,
    backup_notice: Option<String>,
    cache_bytes: Option<u64>,
    cache_file_bytes: Option<u64>,
    cache_limit_bytes: Option<u64>,
    cache_loading: bool,
    cache_size_gib: f64,
    cache_size_draft_gib: f64,
    cache_limit_busy: bool,
    cache_limit_error: Option<String>,
    scale: f32,
    pub(super) ui_language: UiLanguage,
    pub enable_hentai: bool,
    pub title_language: TitleLanguage,
    pub motion: zanui::backend::settings::MotionPreference,
    pub default_add_mode: zanui::backend::settings::DefaultAddMode,
    pub show_frame_times: bool,

    pub glass_home_page: bool,
    pub use_spotlight_banner_for_home_background: bool,
    pub show_glass_background_accent_tint: bool,

    custom_theme: bool,
    theme_mode: ThemeMode,
    theme_palette: ThemePalette,
    applied_theme: Option<ThemePalette>,
    theme_files: theme_files::ThemeFiles,

    pub favorite_studios: std::collections::BTreeSet<u32>,
    pub favorite_characters: std::collections::BTreeSet<u32>,
    /// Only the Yoru frontend uses this; it is kept so that saving here does not reset it.
    home_layout: zanui::backend::settings::HomeLayout,
    look: zanui::backend::settings::Look,
    pub(super) discover_presets: Vec<zanui::backend::settings::DiscoverPreset>,
    pub(super) search_presets: Vec<zanui::backend::settings::SearchPreset>,
    pub continue_watching_sort: ContinueWatchingSort,
    watching_metadata: continue_watching::SortMetadata,
    notifications: notifications::Notifications,
    manga_plugins: manga_plugins::State,
    settings_category_request: Option<SettingsCategory>,
    pub(super) settings_ready: bool,
    settings_observed: Settings,
    settings_initial: Settings,
    settings_revision: u64,
    settings_pending: bool,
    settings_error: Option<String>,
    apply_saved_scale: bool,
}

impl Workspace {
    pub fn new(runtime: Arc<Runtime>) -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            shortcuts: Default::default(),
            shortcut_capture: None,
            shortcut_error: None,
            runtime,
            sender,
            receiver,
            library: Library::default(),
            collection: CollectionUi::default(),
            ready: false,
            initialized: false,
            onboarding_complete: false,
            writes: None,
            writer: None,
            revision: 0,
            saved_revision: 0,
            save_error: None,
            load_error: None,
            client: None,
            viewer: None,
            epoch: 0,
            account_task: None,
            profile_task: None,
            profile_busy: false,
            profile_refresh_pending: false,
            account_busy: false,
            account_error: None,
            account_storage_error: None,
            account_storage_pending: false,
            account_remembered: false,
            account_needs_verification: false,
            account_notice: String::new(),
            token: Token::default(),
            client_id: String::new(),
            show_token: false,
            auto_sync: true,
            periodic_action: PeriodicAction::default(),
            periodic_action_edited: false,
            sync_due: None,
            sync_not_before: None,
            sync_requested: None,
            restore_requested: None,
            restore_in_flight: Default::default(),
            periodic_sync_due: None,
            sync_progress: (0, 0),
            backup_path: String::new(),
            backup_busy: false,
            backup_notice: None,
            cache_bytes: None,
            cache_file_bytes: None,
            cache_limit_bytes: None,
            cache_loading: false,
            cache_size_gib: zanui::backend::settings::DEFAULT_CACHE_SIZE_GIB as f64,
            cache_size_draft_gib: zanui::backend::settings::DEFAULT_CACHE_SIZE_GIB as f64,
            cache_limit_busy: false,
            cache_limit_error: None,
            scale: 1.0,
            ui_language: UiLanguage::default(),
            enable_hentai: false,
            title_language: TitleLanguage::default(),
            motion: Default::default(),
            default_add_mode: Default::default(),
            show_frame_times: false,

            glass_home_page: true,
            use_spotlight_banner_for_home_background: false,
            show_glass_background_accent_tint: true,

            custom_theme: false,
            theme_mode: ThemeMode::default(),
            theme_palette: ThemePalette::default(),
            applied_theme: None,
            theme_files: Default::default(),

            favorite_studios: Default::default(),
            favorite_characters: Default::default(),
            home_layout: Default::default(),
            look: Default::default(),
            discover_presets: Vec::new(),
            search_presets: Vec::new(),
            continue_watching_sort: ContinueWatchingSort::default(),
            watching_metadata: Default::default(),
            notifications: Default::default(),
            manga_plugins: Default::default(),
            settings_category_request: None,
            settings_ready: false,
            settings_observed: Settings {
                request_interval_ms: rate_limit::request_interval().as_millis() as u64,
                ..Default::default()
            },
            settings_initial: Settings {
                request_interval_ms: rate_limit::request_interval().as_millis() as u64,
                ..Default::default()
            },
            settings_revision: 0,
            settings_pending: false,
            settings_error: None,
            apply_saved_scale: false,
        }
    }

    pub fn startup_loading(&self) -> bool {
        self.initialized && !self.settings_ready && self.settings_error.is_none()
    }

    pub fn needs_welcome(&self) -> bool {
        self.initialized && self.settings_ready && !self.onboarding_complete
    }

    pub fn finish_welcome(&mut self) {
        self.onboarding_complete = true;
        self.persist_settings_if_changed();
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(message) = self.receiver.try_recv() {
            self.accept(message);
        }
        if self.profile_refresh_pending && self.profile_refresh_available() {
            self.refresh_profile(ctx);
        }
        super::data::set_title_language(ctx, self.title_language);
        ctx.data_mut(|data| {
            data.insert_temp(
                egui::Id::unique("preview-include-adult"),
                self.enable_hentai,
            );
        });
        if self.apply_saved_scale {
            self.apply_saved_scale = false;
            ctx.set_zoom_factor(self.scale);
        }
        if self.applied_theme != Some(self.effective_palette(ctx)) {
            self.apply_theme(ctx);
        }
        if let Some(due) = self.periodic_sync_due
            && self.ready
            && self.client.is_some()
        {
            let now = Instant::now();
            if now >= due {
                if !self.account_busy {
                    if let Some(next) = self.sync_not_before.filter(|next| *next > now) {
                        self.periodic_sync_due = Some(next);
                        ctx.request_repaint_after(next - now);
                    } else if self.periodic_action != PeriodicAction::Nothing {
                        self.periodic_sync_due = Some(now + PERIODIC_SYNC_INTERVAL);
                        self.sync(ctx, self.periodic_action == PeriodicAction::Sync);
                    } else {
                        self.periodic_sync_due = None;
                    }
                }
            } else {
                ctx.request_repaint_after(due - now);
            }
        }
        if let Some(due) = self.sync_due {
            if Instant::now() >= due && !self.account_busy {
                self.sync_due = None;
                if let Some(push) = self.sync_requested.take() {
                    self.sync(ctx, push);
                } else if self.auto_sync && self.client.is_some() && self.pending() > 0 {
                    self.sync(ctx, true);
                }
            } else {
                ctx.request_repaint_after(
                    due.saturating_duration_since(Instant::now())
                        .max(Duration::from_millis(100)),
                );
            }
        }
    }

    fn accept(&mut self, message: Message) {
        match message {
            Message::WatchingMetadata {
                generation,
                finished,
                result,
            } => {
                self.accept_watching_metadata(generation, finished, result);
            }
            Message::MangaPlugins(update) => self.manga_plugins.accept(update),
            Message::SettingsLoaded(result) => match result {
                Ok(saved) => {
                    let missing = saved.is_none();
                    if let Some(settings) = saved {
                        let settings = settings.normalized();
                        let current = self.current_settings();
                        if current.shortcuts == self.settings_initial.shortcuts {
                            self.shortcuts = settings.shortcuts.clone();
                        }
                        // Startup loading must not undo controls edited while disk I/O was pending.
                        if current.onboarding_complete == self.settings_initial.onboarding_complete
                        {
                            self.onboarding_complete = settings.onboarding_complete;
                        }
                        if current.motion == self.settings_initial.motion {
                            self.motion = settings.motion;
                        }
                        if current.default_add_mode == self.settings_initial.default_add_mode {
                            self.default_add_mode = settings.default_add_mode;
                        }

                        if current.show_frame_times == self.settings_initial.show_frame_times {
                            self.show_frame_times = settings.show_frame_times;
                        }
                        if current.glass_home_page == self.settings_initial.glass_home_page {
                            self.glass_home_page = settings.glass_home_page;
                        }
                        if current.use_spotlight_banner_for_home_background
                            == self
                                .settings_initial
                                .use_spotlight_banner_for_home_background
                        {
                            self.use_spotlight_banner_for_home_background =
                                settings.use_spotlight_banner_for_home_background;
                        }
                        if current.show_glass_background_accent_tint
                            == self.settings_initial.show_glass_background_accent_tint
                        {
                            self.show_glass_background_accent_tint =
                                settings.show_glass_background_accent_tint;
                        }

                        if current.custom_theme == self.settings_initial.custom_theme {
                            self.custom_theme = settings.custom_theme;
                        }
                        if current.theme_mode == self.settings_initial.theme_mode {
                            self.theme_mode = settings.theme_mode;
                        }
                        if current.theme_palette == self.settings_initial.theme_palette {
                            self.theme_palette = settings.theme_palette;
                        }
                        if current.favorite_characters == self.settings_initial.favorite_characters
                        {
                            self.favorite_characters = settings.favorite_characters.clone();
                        }
                        self.home_layout = settings.home_layout;
                        self.look = settings.look.clone();
                        if current.discover_presets == self.settings_initial.discover_presets {
                            self.discover_presets = settings.discover_presets.clone();
                        }
                        if current.search_presets == self.settings_initial.search_presets {
                            self.search_presets = settings.search_presets.clone();
                        }
                        if current.favorite_studios == self.settings_initial.favorite_studios {
                            self.favorite_studios = settings.favorite_studios.clone();
                        }
                        if current.continue_watching_sort
                            == self.settings_initial.continue_watching_sort
                        {
                            self.continue_watching_sort = settings.continue_watching_sort;
                        }
                        if current.title_language == self.settings_initial.title_language {
                            self.title_language = settings.title_language;
                        }
                        if current.ui_language == self.settings_initial.ui_language {
                            self.ui_language = settings.ui_language;
                        }
                        if current.interface_scale == self.settings_initial.interface_scale {
                            self.scale = settings.interface_scale;
                        }
                        if current.cache_size_gib == self.settings_initial.cache_size_gib {
                            self.cache_size_gib = settings.cache_size_gib;
                            self.cache_size_draft_gib = settings.cache_size_gib;
                        }
                        if current.enable_hentai == self.settings_initial.enable_hentai {
                            self.enable_hentai = settings.enable_hentai;
                        }
                        if current.sync_after_edits == self.settings_initial.sync_after_edits {
                            self.auto_sync = settings.sync_after_edits;
                        }
                        if !self.periodic_action_edited {
                            self.periodic_action = settings.periodic_action;
                            self.reset_periodic_schedule(Instant::now());
                        }
                        if current.notify_sync_started == self.settings_initial.notify_sync_started
                        {
                            self.notifications.notify_sync_started = settings.notify_sync_started;
                        }
                        if current.notify_sync_complete
                            == self.settings_initial.notify_sync_complete
                        {
                            self.notifications.notify_sync_complete = settings.notify_sync_complete;
                        }
                        if current.notify_episode_aired
                            == self.settings_initial.notify_episode_aired
                        {
                            self.notifications.notify_episode_aired = settings.notify_episode_aired;
                        }
                        if current.notify_background_metadata_errors
                            == self.settings_initial.notify_background_metadata_errors
                        {
                            self.notifications.notify_background_metadata_errors =
                                settings.notify_background_metadata_errors;
                        }
                        if current.show_notification_popups
                            == self.settings_initial.show_notification_popups
                        {
                            self.notifications
                                .set_popups_enabled(settings.show_notification_popups);
                        }
                        if current.notification_popup_seconds
                            == self.settings_initial.notification_popup_seconds
                        {
                            self.notifications.popup_seconds = settings.notification_popup_seconds;
                        }
                        if current.backup_path == self.settings_initial.backup_path {
                            self.backup_path = settings.backup_path;
                        }
                        if current.anilist_client_id == self.settings_initial.anilist_client_id
                            && !settings.anilist_client_id.is_empty()
                        {
                            self.client_id = settings.anilist_client_id;
                        }
                        if current.request_interval_ms == self.settings_initial.request_interval_ms
                        {
                            rate_limit::set_request_interval(Duration::from_millis(
                                settings.request_interval_ms,
                            ));
                        }
                        self.apply_saved_scale = true;
                    }
                    self.settings_ready = true;
                    self.settings_error = None;
                    self.settings_observed = self.current_settings();
                    if missing || self.settings_revision > 0 {
                        self.queue_settings();
                    }
                }
                Err(error) => {
                    let error = format!(
                        "Could not load settings: {error}. Existing settings.toml was not overwritten."
                    );
                    self.notifications.push("Settings error", error.clone());
                    self.settings_error = Some(error);
                }
            },
            Message::SettingsStored { revision, result } if revision == self.settings_revision => {
                self.settings_pending = false;
                if let Err(error) = &result {
                    self.notifications.push("Settings error", error.clone());
                }
                self.settings_error = result.err();
            }
            Message::ThemePathSelected(path) => self.theme_files.path = path,
            Message::ThemeDialogCancelled => {
                self.theme_files.busy = false;
                self.theme_files.notice = None;
            }
            Message::BackupPathSelected(path) => self.backup_path = path,
            Message::BackupDialogCancelled => {
                self.backup_busy = false;
                self.backup_notice = None;
            }
            Message::ThemeImported(result) => {
                self.theme_files.busy = false;
                match result {
                    Ok(palette) => {
                        self.theme_palette = palette;
                        self.custom_theme = true;
                        self.theme_files.notice =
                            Some("Theme loaded. Colors are saved automatically.".into());
                    }
                    Err(error) => {
                        self.notifications.push("Theme error", error.clone());
                        self.theme_files.notice =
                            Some(format!("{error} Current theme was not changed."))
                    }
                }
            }
            Message::ThemeExported(result) => {
                self.theme_files.busy = false;
                self.theme_files.notice = Some(match result {
                    Ok(()) => "Theme exported successfully.".into(),
                    Err(error) => {
                        self.notifications.push("Operation failed", error.clone());
                        error
                    }
                });
            }
            Message::Loaded(result) => match result {
                Ok(library) => {
                    self.library = library;
                    self.revision += 1;
                    self.collection.invalidate_index_cache();
                    self.ready = true;
                    self.load_error = None;
                }
                Err(error) => {
                    self.ready = false;
                    self.notifications.push("Library error", error.clone());
                    self.load_error = Some(error);
                }
            },
            Message::AccountLoaded { epoch, result } if epoch == self.epoch && self.ready => {
                match result {
                    Ok(Some(profile)) => {
                        if let Err(error) = self.restore_account(profile) {
                            self.notifications
                                .push("Account storage error", error.clone());
                            self.account_storage_error = Some(error);
                        }
                    }
                    Ok(None) => self.account_storage_error = None,
                    Err(error) => {
                        self.notifications
                            .push("Account storage error", error.clone());
                        self.account_storage_error = Some(error);
                    }
                }
            }
            Message::AccountStored {
                epoch,
                forget,
                result,
            } if epoch == self.epoch => {
                self.account_storage_pending = false;
                match result {
                    Ok(()) => {
                        self.account_remembered = !forget;
                        self.account_storage_error = None;
                        if forget {
                            self.account_notice = "Signed out. Saved sign-in removed; your local library is unchanged.".into();
                        }
                    }
                    Err(error) => {
                        self.notifications
                            .push("Account storage error", error.clone());
                        self.account_storage_error = Some(if forget {
                            format!(
                                "Could not remove saved sign-in: {error}. It may be restored after restarting."
                            )
                        } else {
                            format!(
                                "Could not save sign-in: {error}. A saved sign-in may still exist in secure storage and return after restarting."
                            )
                        });
                    }
                }
            }
            Message::Saved { revision, result } => match result {
                Ok(()) => {
                    self.saved_revision = self.saved_revision.max(revision);
                    self.save_error = None;
                }
                Err(error) => {
                    self.notifications.push("Library error", error.clone());
                    self.save_error = Some(error);
                }
            },
            Message::Connected { epoch, result } if epoch == self.epoch => {
                self.account_busy = false;
                self.account_task = None;
                match result {
                    Ok((client, viewer, access_token)) => {
                        if let Err(error) = self.library.bind_owner(viewer.id) {
                            self.notifications.push("Account error", error.clone());
                            self.account_error = Some(error);
                            return;
                        }
                        if self.viewer.as_ref().map(|current| current.id) != Some(viewer.id) {
                            self.reset_private_notifications();
                        }
                        let profile = SavedAccount {
                            access_token,
                            viewer: viewer.clone(),
                            client_id: self.client_id.clone(),
                        };
                        self.client = Some(client);
                        self.viewer = Some(viewer);
                        self.account_needs_verification = false;
                        self.account_error = None;
                        self.account_notice =
                            "Connected. Your first sync will start automatically.".into();
                        self.sync_requested = Some(true);
                        let now = Instant::now();
                        self.schedule_sync(self.sync_not_before.map_or(now, |next| next.max(now)));
                        self.reset_periodic_schedule(now);
                        self.persist();
                        self.persist_account(Some(profile));
                    }
                    Err(error) => {
                        self.notifications.push("Account error", error.clone());
                        self.account_error = Some(error);
                    }
                }
            }
            Message::ProfileRefreshed {
                epoch,
                owner,
                result,
            } if epoch == self.epoch
                && self.profile_busy
                && self.viewer.as_ref().map(|viewer| viewer.id) == Some(owner) =>
            {
                self.profile_busy = false;
                self.profile_task = None;
                match result {
                    Ok(viewer) if viewer.id == owner => {
                        self.viewer = Some(viewer);
                        self.account_needs_verification = false;
                        self.account_error = None;
                        self.account_notice = "AniList profile refreshed.".into();
                    }
                    result => {
                        let error = match result {
                            Err(error) => error,
                            Ok(_) => "Saved sign-in belongs to a different AniList account. Sign out and reconnect.".into(),
                        };
                        self.notifications
                            .push("Profile refresh error", error.clone());
                        self.account_error = Some(error);
                        self.account_notice =
                            "Profile refresh failed; showing the saved profile.".into();
                    }
                }
            }
            Message::UploadRequested {
                epoch,
                id,
                revision,
                reply,
            } => {
                let allowed = epoch == self.epoch
                    && self
                        .library
                        .entry(id)
                        .is_some_and(|entry| entry.pending_sync() && entry.revision == revision);
                if !allowed && epoch == self.epoch {
                    self.sync_progress.1 = self.sync_progress.1.saturating_sub(1);
                }
                let _ = reply.send(allowed);
            }
            Message::Uploaded {
                epoch,
                id,
                revision,
            } if epoch == self.epoch => {
                self.library.acknowledge(id, revision);
                self.sync_progress.0 += 1;
                self.persist();
            }
            Message::Synced { epoch, result } if epoch == self.epoch => {
                self.account_busy = false;
                self.account_task = None;
                let now = Instant::now();
                self.reset_periodic_schedule(now);
                let next = now + SYNC_COOLDOWN;
                self.sync_not_before = Some(next);
                if let Some(due) = self.sync_due {
                    self.schedule_sync(due.max(next));
                }
                let restore = std::mem::take(&mut self.restore_in_flight);
                match result {
                    Ok(entries) => {
                        let count = entries.len();
                        self.notifications.sync_finished(Ok(count));
                        self.library.merge_remote_with_removed(entries, &restore);
                        self.account_needs_verification = false;
                        self.account_error = None;
                        self.account_notice =
                            format!("Up to date · {count} AniList entries received.");
                        self.persist();
                    }
                    Err(error) => {
                        self.notifications.sync_finished(Err(&error));
                        self.account_error = Some(error);
                        self.account_notice =
                            "Unsent edits remain pending. Retry when you’re ready.".into();
                        if self.sync_requested.is_none() {
                            self.sync_due = None;
                        }
                    }
                }
            }
            Message::Imported(result) => {
                self.backup_busy = false;
                self.backup_notice =
                    Some(match result.and_then(|backup| self.merge_import(backup)) {
                        Ok(count) => {
                            self.changed();
                            format!("Imported {count} new titles. Existing entries were kept.")
                        }
                        Err(error) => {
                            self.notifications.push("Operation failed", error.clone());
                            error
                        }
                    });
            }
            Message::Exported(result) => {
                self.backup_busy = false;
                self.backup_notice = Some(match result {
                    Ok(()) => {
                        "Backup exported. Notes and account ID are included; tokens are not.".into()
                    }
                    Err(error) => {
                        self.notifications.push("Operation failed", error.clone());
                        error
                    }
                });
            }
            Message::CacheLimitChanged { gib, result } => {
                self.cache_limit_busy = false;
                match result {
                    Ok(()) => {
                        self.cache_size_gib = gib;
                        self.cache_bytes = None;
                        self.cache_file_bytes = None;
                        self.cache_limit_bytes =
                            Some(zanui::backend::settings::cache_size_bytes(gib));
                        self.cache_limit_error = None;
                        self.persist_settings_if_changed();
                    }
                    Err(error) => {
                        self.notifications.push("Cache error", error.clone());
                        self.cache_limit_error = Some(error);
                    }
                }
            }
            Message::CacheSize(result) => {
                self.cache_loading = false;
                match result {
                    Ok(usage) => {
                        self.cache_bytes = Some(usage.payload_bytes);
                        self.cache_file_bytes = usage.file_bytes;
                        self.cache_limit_bytes = usage.limit_bytes;
                    }
                    Err(error) => {
                        self.notifications.push("Cache error", error.clone());
                        self.cache_limit_error = Some(error);
                    }
                }
            }
            _ => {}
        }
    }

    pub fn pending(&self) -> usize {
        self.library
            .entries
            .iter()
            .filter(|entry| entry.pending_sync())
            .count()
    }

    pub fn periodic_action(&self) -> PeriodicAction {
        self.periodic_action
    }

    pub fn set_periodic_action(&mut self, action: PeriodicAction) {
        self.periodic_action_edited = true;
        if self.periodic_action != action {
            self.periodic_action = action;
            self.reset_periodic_schedule(Instant::now());
        }
    }

    fn reset_periodic_schedule(&mut self, now: Instant) {
        self.periodic_sync_due = (self.client.is_some()
            && self.viewer.is_some()
            && self.periodic_action != PeriodicAction::Nothing)
            .then_some(now + PERIODIC_SYNC_INTERVAL);
    }

    fn schedule_sync(&mut self, due: Instant) {
        self.notifications
            .sync_scheduled(due, self.sync_due.is_none());
        self.sync_due = Some(due);
    }

    pub(super) fn library_revision(&self) -> u64 {
        self.revision
    }

    pub fn changed(&mut self) {
        self.persist();
        if self.auto_sync && self.client.is_some() && self.pending() > 0 {
            let due = Instant::now() + Duration::from_secs(3);
            self.schedule_sync(self.sync_not_before.map_or(due, |next| due.max(next)));
        } else if self.pending() == 0 && self.sync_requested.is_none() {
            self.sync_due = None;
        }
    }

    pub(super) fn record_local_reading(&mut self, id: u32, finished_chapter: Option<u32>) -> bool {
        if !self.ready {
            return false;
        }
        let Some(entry) = self.library.entry_mut(id).filter(|entry| entry.is_manga()) else {
            return false;
        };
        let started = matches!(
            entry.status,
            ListStatus::Planned | ListStatus::Paused | ListStatus::Dropped
        );
        let next = finished_chapter.map_or(entry.progress, |chapter| {
            let chapter = entry
                .progress_total()
                .map_or(chapter, |total| chapter.min(total));
            chapter.max(entry.progress)
        });
        let mut fields = SyncFields::NONE;
        if started {
            entry.status = ListStatus::Watching;
            fields |= SyncFields::STATUS;
        }
        if next > entry.progress {
            entry.progress = next;
            entry.last_watched_at = Some(zanui::backend::cache::storage::now());
            fields |= SyncFields::PROGRESS;
        }
        if fields.is_empty() {
            return false;
        }
        entry.mark_dirty(fields);
        self.changed();
        true
    }

    /// Remove only the local copy; this is not an AniList deletion request.
    pub fn remove_local(&mut self, media_id: u32) {
        if !self.ready {
            return;
        }
        if self.library.remove(media_id) {
            self.persist();
        }
    }

    /// Direct card addition: apply local-only policy before scheduling persistence/sync.
    pub fn add_direct(&mut self, page: &AnimePage, without_sync: bool) {
        if !self.ready
            || !super::card_menu::valid_id(page.id)
            || self.library.entry(page.id as u32).is_some()
        {
            return;
        }
        self.library.add(page).set_sync_disabled(without_sync);
        self.changed();
    }
}
