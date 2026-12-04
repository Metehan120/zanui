use super::{Message, Workspace, settings::settings_row, view::section};
use crate::frontend::{
    ACCENT, GOLD, MUTED,
    i18n::tr,
    widgets::{Icon, action, badge, confirmation, primary, secondary},
};
use eframe::egui::{self, RichText};
use zanui::backend::{
    account::Token,
    manga_plugins::{InstalledPlugin, MAX_API_KEY_BYTES, PluginStore},
};

enum Action {
    Refresh,
    Install,
    Trust(String, [u8; 32]),
    Remove(String),
    ApiKey(TrustReview, ApiKeyChange),
}

enum Confirmation {
    Trust(TrustReview),
    Remove(String),
    ApiKey(TrustReview, Token),
}

enum ApiKeyChange {
    Save(Token),
    Clear,
}

#[derive(Clone, Copy)]
pub(super) enum ApiKeyOperation {
    Save,
    Clear,
}

struct TrustReview {
    id: String,
    name: String,
    catalog_host: Option<String>,
    fingerprint: [u8; 32],
    api_key: bool,
}

impl TrustReview {
    fn from_row(plugin: &InstalledPlugin) -> Option<Self> {
        let manifest = plugin.manifest.as_ref().ok()?;
        Some(Self {
            id: plugin.id.clone(),
            name: manifest.name.clone(),
            catalog_host: manifest.catalog_host.clone(),
            fingerprint: plugin.fingerprint?,
            api_key: manifest.api_key,
        })
    }

    fn for_api_key(plugin: &InstalledPlugin) -> Option<Self> {
        Self::from_row(plugin).filter(|review| plugin.trusted && review.api_key)
    }
}

#[derive(Clone, Copy)]
enum Pending {
    Loading,
    Picking,
    Installing,
    Trusting,
    Removing,
    ApiKey,
}

pub(super) enum Failure {
    List { after_change: bool, detail: String },
    Install(String),
    Trust(String),
    Remove(String),
    ApiKey(ApiKeyOperation, String),
}

impl Failure {
    fn label(&self) -> String {
        match self {
            Self::List { detail, .. } => tr!(manga_plugins_list_failed; detail = detail),
            Self::Install(detail) => tr!(manga_plugins_install_failed; detail = detail),
            Self::Trust(detail) => tr!(manga_plugins_trust_failed; detail = detail),
            Self::Remove(detail) => tr!(manga_plugins_remove_failed; detail = detail),
            Self::ApiKey(ApiKeyOperation::Save, detail) => {
                tr!(manga_plugins_api_key_save_failed; detail = detail)
            }
            Self::ApiKey(ApiKeyOperation::Clear, detail) => {
                tr!(manga_plugins_api_key_clear_failed; detail = detail)
            }
        }
    }
}

pub(super) enum Update {
    Installing,
    Cancelled,
    Installed(InstalledPlugin, Result<Vec<InstalledPlugin>, Failure>),
    Finished(Result<Vec<InstalledPlugin>, Failure>),
    ApiKeyChanged(ApiKeyOperation),
}

#[derive(Default)]
pub(super) struct State {
    rows: Option<Vec<InstalledPlugin>>,
    pending: Option<Pending>,
    error: Option<Failure>,
    confirmation: Option<Confirmation>,
    key_success: Option<ApiKeyOperation>,
}

impl State {
    pub(super) fn accept(&mut self, update: Update) {
        match update {
            Update::Installing => self.pending = Some(Pending::Installing),
            Update::Cancelled => self.pending = None,
            Update::ApiKeyChanged(operation) => {
                self.pending = None;
                self.error = None;
                self.key_success = Some(operation);
            }
            Update::Installed(plugin, rows) => {
                self.accept(Update::Finished(rows));
                self.confirmation = TrustReview::from_row(&plugin).map(Confirmation::Trust);
            }
            Update::Finished(result) => {
                self.pending = None;
                match result {
                    Ok(rows) => {
                        self.rows = Some(rows);
                        self.error = None;
                    }
                    Err(error) => {
                        if matches!(
                            error,
                            Failure::List {
                                after_change: true,
                                ..
                            }
                        ) {
                            self.rows = None;
                        }
                        self.error = Some(error);
                    }
                }
            }
        }
    }
}

// Open and use the store on a blocking worker; no store instance crosses threads.
async fn run_store_job(
    failure: impl Fn(String) -> Failure + Copy + Send + 'static,
    job: impl FnOnce(&PluginStore) -> Result<Update, Failure> + Send + 'static,
) -> Update {
    tokio::task::spawn_blocking(move || {
        let store = PluginStore::open().map_err(failure)?;
        job(&store)
    })
    .await
    .unwrap_or_else(|error| Err(failure(error.to_string())))
    .unwrap_or_else(|error| Update::Finished(Err(error)))
}

async fn run_list_job(
    change: Option<
        impl FnOnce(&PluginStore) -> Result<Option<InstalledPlugin>, Failure> + Send + 'static,
    >,
) -> Update {
    run_store_job(
        |detail| Failure::List {
            after_change: false,
            detail,
        },
        move |store| {
            let after_change = change.is_some();
            let installed = match change {
                Some(change) => change(store)?,
                None => None,
            };
            let rows = store.list().map_err(|detail| Failure::List {
                after_change,
                detail,
            });
            Ok(match installed {
                Some(plugin) => Update::Installed(plugin, rows),
                None => Update::Finished(rows),
            })
        },
    )
    .await
}

impl Workspace {
    fn start_manga_plugin_action(&mut self, ctx: &egui::Context, action: Action) {
        if self.manga_plugins.pending.is_some() {
            return;
        }
        self.manga_plugins.pending = Some(match action {
            Action::Refresh => Pending::Loading,
            Action::Install => Pending::Picking,
            Action::Trust(..) => Pending::Trusting,
            Action::Remove(_) => Pending::Removing,
            Action::ApiKey(..) => Pending::ApiKey,
        });
        self.manga_plugins.key_success = None;
        if matches!(self.manga_plugins.error, Some(Failure::ApiKey(..))) {
            self.manga_plugins.error = None;
        }
        let picker_title = tr!(manga_plugins_picker_title);
        let picker_filter = tr!(manga_plugins_picker_filter);
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        self.runtime.spawn(async move {
            let update = |update| {
                let _ = sender.send(Message::MangaPlugins(update));
                ctx.request_repaint();
            };
            let result = match action {
                Action::Refresh => run_list_job(None::<fn(&PluginStore) -> _>).await,
                Action::Install => {
                    let Some(file) = rfd::AsyncFileDialog::new()
                        .set_title(picker_title)
                        .add_filter(picker_filter, &["wasm"])
                        .pick_file()
                        .await
                    else {
                        update(Update::Cancelled);
                        return;
                    };
                    let path = file.path().to_path_buf();
                    update(Update::Installing);
                    run_list_job(Some(move |store: &PluginStore| {
                        store.install(&path).map(Some).map_err(Failure::Install)
                    }))
                    .await
                }
                Action::Trust(id, fingerprint) => {
                    run_list_job(Some(move |store: &PluginStore| {
                        store
                            .trust(&id, fingerprint)
                            .map(|()| None)
                            .map_err(Failure::Trust)
                    }))
                    .await
                }
                Action::Remove(id) => {
                    run_list_job(Some(move |store: &PluginStore| {
                        store.remove(&id).map(|()| None).map_err(Failure::Remove)
                    }))
                    .await
                }
                Action::ApiKey(review, change) => {
                    let operation = match &change {
                        ApiKeyChange::Save(_) => ApiKeyOperation::Save,
                        ApiKeyChange::Clear => ApiKeyOperation::Clear,
                    };
                    let failure = move |detail| Failure::ApiKey(operation, detail);
                    run_store_job(failure, move |store| {
                        match change {
                            ApiKeyChange::Save(key) => {
                                store.set_api_key(&review.id, review.fingerprint, key.as_str())
                            }
                            ApiKeyChange::Clear => {
                                store.clear_api_key(&review.id, review.fingerprint)
                            }
                        }
                        .map_err(failure)?;
                        Ok(Update::ApiKeyChanged(operation))
                    })
                    .await
                }
            };
            update(result);
        });
    }

    pub(super) fn manga_plugin_settings(&mut self, ui: &mut egui::Ui) {
        let state = &self.manga_plugins;
        if state.rows.is_none() && state.pending.is_none() && state.error.is_none() {
            self.start_manga_plugin_action(ui.ctx(), Action::Refresh);
        }
        if let Some(action) = self.manga_plugins.settings_ui(ui) {
            self.start_manga_plugin_action(ui.ctx(), action);
        }
    }
}

impl State {
    fn settings_ui(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let idle = self.pending.is_none() && self.confirmation.is_none();
        let mut selected = None;
        section(ui, tr!(manga_plugins_add), |ui| {
            settings_row(
                ui,
                tr!(manga_plugins_picker_filter),
                tr!(manga_plugins_install_hint),
                |ui| {
                    if ui
                        .add_enabled_ui(idle, |ui| {
                            action(ui, Icon::Plus, tr!(manga_plugins_install), true)
                        })
                        .inner
                        .clicked()
                    {
                        selected = Some(Action::Install);
                    }
                    match self.pending {
                        Some(Pending::Picking) => loading_status(ui, tr!(manga_plugins_picking)),
                        Some(Pending::Installing) => {
                            loading_status(ui, tr!(manga_plugins_installing))
                        }
                        _ => {}
                    }
                    if let Some(error @ Failure::Install(_)) = &self.error {
                        ui.label(RichText::new(error.label()).small().color(GOLD()));
                    }
                },
            );
        });
        section(ui, tr!(manga_plugins_catalog_filters), |ui| {
            crate::frontend::reader::all_ages_toggle(ui);
        });
        section(ui, tr!(online_reader_downloads), |ui| {
            crate::frontend::reader::download_ahead_toggle(ui);
        });
        section(ui, tr!(manga_plugins_installed), |ui| {
            ui.horizontal_wrapped(|ui| {
                let refresh = if matches!(self.error, Some(Failure::List { .. })) {
                    tr!(retry)
                } else {
                    tr!(refresh)
                };
                if ui
                    .add_enabled_ui(idle, |ui| action(ui, Icon::Refresh, refresh, false))
                    .inner
                    .clicked()
                {
                    selected = Some(Action::Refresh);
                }
                match self.pending {
                    Some(Pending::Loading) => loading_status(ui, tr!(manga_plugins_loading)),
                    Some(Pending::Removing) => loading_status(ui, tr!(manga_plugins_removing)),
                    Some(Pending::Trusting) => loading_status(ui, tr!(manga_plugins_trusting)),
                    Some(Pending::ApiKey) => {
                        loading_status(ui, tr!(manga_plugins_api_key_updating))
                    }
                    _ => {}
                }
            });
            if let Some(error) = &self.error
                && !matches!(error, Failure::Install(_))
            {
                ui.label(RichText::new(error.label()).small().color(GOLD()));
            }
            if let Some(operation) = self.key_success {
                let label = match operation {
                    ApiKeyOperation::Save => tr!(manga_plugins_api_key_saved),
                    ApiKeyOperation::Clear => tr!(manga_plugins_api_key_cleared),
                };
                ui.label(RichText::new(label).small().color(ACCENT()));
            }
            if let Some(rows) = &self.rows {
                if rows.is_empty() {
                    ui.label(RichText::new(tr!(manga_plugins_empty)).color(MUTED()));
                }
                for plugin in rows {
                    ui.separator();
                    if let Some(confirmation) = ui
                        .push_id(&plugin.id, |ui| provider_row(ui, plugin, idle))
                        .inner
                    {
                        self.confirmation = Some(confirmation);
                    }
                }
            }
        });
        if let Some(Confirmation::Trust(review)) = &self.confirmation {
            let modal =
                confirmation::show(ui.ctx(), egui::Id::unique("trust-manga-plugin"), |ui, _| {
                    ui.heading(tr!(manga_plugins_trust_title));
                    ui.strong(&review.name);
                    if let Some(host) = &review.catalog_host {
                        ui.label(tr!(manga_plugins_catalog_host; host = host));
                    }
                    ui.label(RichText::new(tr!(manga_plugins_trust_hint)).color(MUTED()));
                    if review.api_key {
                        ui.label(
                            RichText::new(tr!(manga_plugins_api_key_disclosure)).color(MUTED()),
                        );
                    }
                    confirmation::actions(ui, 6.0, |ui| {
                        let skip = primary(ui, tr!(manga_plugins_not_now)).clicked();
                        let trust = secondary(ui, tr!(manga_plugins_trust)).clicked();
                        (skip, trust)
                    })
                });
            let (skip, trust) = modal.inner;
            if trust {
                selected = Some(Action::Trust(review.id.clone(), review.fingerprint));
            }
            if trust || skip || modal.should_close() {
                self.confirmation = None;
            }
        } else if let Some(Confirmation::Remove(id)) = &self.confirmation {
            let name = self
                .rows
                .as_deref()
                .unwrap_or_default()
                .iter()
                .find(|row| row.id == *id)
                .and_then(|row| row.manifest.as_ref().ok())
                .map_or(id.as_str(), |manifest| manifest.name.as_str());
            let modal = confirmation::show(
                ui.ctx(),
                egui::Id::unique("remove-manga-plugin"),
                |ui, _| {
                    ui.heading(tr!(manga_plugins_remove_title));
                    ui.label(
                        RichText::new(tr!(manga_plugins_remove_confirm; id = name)).color(MUTED()),
                    );
                    confirmation::actions(ui, 6.0, |ui| {
                        let cancel = primary(ui, tr!(cancel)).clicked();
                        let remove = secondary(ui, tr!(manga_plugins_remove)).clicked();
                        (cancel, remove)
                    })
                },
            );
            let (cancel, remove) = modal.inner;
            if cancel || modal.should_close() {
                self.confirmation = None;
            } else if remove {
                selected = Some(Action::Remove(id.clone()));
                self.confirmation = None;
            }
        } else if let Some(Confirmation::ApiKey(review, draft)) = &mut self.confirmation {
            let (close, action) = api_key_dialog(ui.ctx(), review, draft);
            if close || action.is_some() {
                if let Some(Confirmation::ApiKey(review, _)) = self.confirmation.take() {
                    selected = action.map(|change| Action::ApiKey(review, change));
                }
            }
        }
        selected
    }
}

fn api_key_dialog(
    ctx: &egui::Context,
    review: &TrustReview,
    draft: &mut Token,
) -> (bool, Option<ApiKeyChange>) {
    let id = egui::Id::unique(("manga-provider-api-key", &review.id, review.fingerprint));
    let modal = confirmation::show(ctx, id, |ui, width| {
        ui.heading(tr!(manga_plugins_api_key));
        ui.strong(&review.name);
        if let Some(host) = &review.catalog_host {
            ui.label(tr!(manga_plugins_catalog_host; host = host));
        }
        ui.label(RichText::new(tr!(manga_plugins_api_key_hint)).color(MUTED()));
        let mut buffer = MaskedApiKey::new(draft);
        let mut editor = egui::TextEdit::singleline(&mut buffer)
            .id(id.with("input"))
            .desired_width(width)
            .password(true)
            .char_limit(MAX_API_KEY_BYTES)
            .hint_text(tr!(manga_plugins_api_key_input))
            .show(ui);
        editor.state.clear_undoer();
        confirmation::actions(ui, 6.0, |ui| {
            let cancel = primary(ui, tr!(cancel)).clicked();
            let save = ui
                .add_enabled_ui(!draft.trim().is_empty(), |ui| {
                    secondary(ui, tr!(manga_plugins_api_key_save))
                })
                .inner
                .clicked();
            let clear = secondary(ui, tr!(manga_plugins_api_key_clear)).clicked();
            (cancel, save, clear)
        })
    });
    let (cancel, save, clear) = modal.inner;
    if cancel || modal.should_close() {
        (true, None)
    } else if save {
        (true, Some(ApiKeyChange::Save(std::mem::take(draft))))
    } else if clear {
        (true, Some(ApiKeyChange::Clear))
    } else {
        (false, None)
    }
}

// egui keeps undo snapshots even in password mode. Expose only masked text to
// the widget and apply character-indexed edits directly to the zeroizing draft.
struct MaskedApiKey<'a> {
    draft: &'a mut Token,
    mask: String,
}

impl<'a> MaskedApiKey<'a> {
    fn new(draft: &'a mut Token) -> Self {
        let mask = "•".repeat(draft.chars().count());
        Self { draft, mask }
    }

    fn edit(&mut self, range: std::ops::Range<usize>, insertion: &str) {
        let secret = self.draft.as_str();
        let byte_at = |index| {
            secret
                .char_indices()
                .nth(index)
                .map_or(secret.len(), |(byte, _)| byte)
        };
        let (start, end) = (byte_at(range.start), byte_at(range.end));
        if start == end && insertion.is_empty() {
            return;
        }
        // Reserve before copying so no reallocation can free a plaintext draft.
        let mut next = Token::default();
        let text = next.as_mut_string();
        text.reserve_exact(secret.len() - (end - start) + insertion.len());
        text.push_str(&secret[..start]);
        text.push_str(insertion);
        text.push_str(&secret[end..]);
        self.mask = "•".repeat(text.chars().count());
        *self.draft = next;
    }
}

impl egui::TextBuffer for MaskedApiKey<'_> {
    fn is_mutable(&self) -> bool {
        true
    }

    fn as_str(&self) -> &str {
        &self.mask
    }

    fn insert_text(&mut self, text: &str, index: egui::text::CharIndex) -> usize {
        self.edit(index.0..index.0, text);
        text.chars().count()
    }

    fn delete_char_range(&mut self, range: std::ops::Range<egui::text::CharIndex>) {
        self.edit(range.start.0..range.end.0, "");
    }

    fn replace_with(&mut self, _: &str) {
        // Undo/redo cannot restore a key from a masked snapshot.
    }

    fn type_id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<MaskedApiKey<'static>>()
    }
}

fn loading_status(ui: &mut egui::Ui, text: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::Spinner::new().size(16.0));
        ui.label(RichText::new(text).small().color(MUTED()));
    });
}

fn provider_row(
    ui: &mut egui::Ui,
    plugin: &InstalledPlugin,
    enabled: bool,
) -> Option<Confirmation> {
    let title = plugin
        .manifest
        .as_ref()
        .map_or(plugin.id.as_str(), |manifest| manifest.name.as_str());
    let mut confirmation = None;
    settings_row(ui, title, &tr!(manga_plugins_id; id = &plugin.id), |ui| {
        match &plugin.manifest {
            Ok(manifest) => {
                ui.horizontal_wrapped(|ui| {
                    badge(
                        ui,
                        &tr!(manga_plugins_abi; version = manifest.api_version),
                        ACCENT(),
                    );
                    if plugin.trusted {
                        badge(ui, tr!(manga_plugins_trusted), ACCENT());
                    } else {
                        badge(ui, tr!(manga_plugins_unverified), GOLD());
                    }
                    ui.label(
                        RichText::new(tr!(manga_plugins_version; version = &manifest.version))
                            .small()
                            .color(MUTED()),
                    );
                });
                if let Some(host) = &manifest.catalog_host {
                    ui.label(
                        RichText::new(tr!(manga_plugins_catalog_host; host = host))
                            .small()
                            .color(MUTED()),
                    );
                }
            }
            Err(detail) => {
                ui.label(
                    RichText::new(tr!(manga_plugins_invalid; detail = detail))
                        .small()
                        .color(GOLD()),
                );
            }
        }
        ui.add_enabled_ui(enabled, |ui| {
            ui.horizontal_wrapped(|ui| {
                if !plugin.trusted
                    && plugin.fingerprint.is_some()
                    && action(ui, Icon::Lock, tr!(manga_plugins_verify), false).clicked()
                {
                    confirmation = TrustReview::from_row(plugin).map(Confirmation::Trust);
                }
                if let Some(review) = TrustReview::for_api_key(plugin)
                    && action(ui, Icon::Lock, tr!(manga_plugins_api_key), false).clicked()
                {
                    confirmation = Some(Confirmation::ApiKey(review, Token::default()));
                }
                if action(ui, Icon::Minus, tr!(manga_plugins_remove), false).clicked() {
                    confirmation = Some(Confirmation::Remove(plugin.id.clone()));
                }
            });
        });
    });
    confirmation
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::manga_plugins::PluginManifest;

    #[test]
    fn successful_install_prompts_to_review_the_installed_bytes() {
        let plugin = InstalledPlugin {
            id: "example".into(),
            trusted: false,
            fingerprint: Some([7; 32]),
            manifest: Ok(PluginManifest {
                id: "example".into(),
                name: "Example Provider".into(),
                version: "1.2.3".into(),
                api_version: 2,
                catalog_host: Some("api.provider.net".into()),
                api_key: true,
                title_ratings: false,
            }),
        };
        let mut state = State {
            pending: Some(Pending::Installing),
            ..State::default()
        };
        state.accept(Update::Installed(plugin.clone(), Ok(vec![plugin])));
        assert!(state.pending.is_none());
        assert!(!state.rows.as_ref().unwrap()[0].trusted);
        let Some(Confirmation::Trust(review)) = state.confirmation else {
            panic!("installation should ask for trust");
        };
        assert_eq!(review.fingerprint, [7; 32]);
        assert_eq!(review.catalog_host.as_deref(), Some("api.provider.net"));
        assert!(review.api_key);
    }

    #[test]
    fn api_key_access_requires_trust_declaration_and_fingerprint() {
        let mut plugin = InstalledPlugin {
            id: "example".into(),
            trusted: true,
            fingerprint: Some([3; 32]),
            manifest: Ok(PluginManifest {
                id: "example".into(),
                name: "Example Provider".into(),
                version: "1.0.0".into(),
                api_version: 2,
                catalog_host: None,
                api_key: true,
                title_ratings: false,
            }),
        };
        let review = TrustReview::for_api_key(&plugin).unwrap();
        assert_eq!(review.id, "example");
        assert_eq!(review.fingerprint, [3; 32]);
        plugin.trusted = false;
        assert!(TrustReview::for_api_key(&plugin).is_none());
        plugin.trusted = true;
        plugin.fingerprint = None;
        assert!(TrustReview::for_api_key(&plugin).is_none());
        plugin.fingerprint = Some([4; 32]);
        plugin.manifest.as_mut().unwrap().api_key = false;
        assert!(TrustReview::for_api_key(&plugin).is_none());
        assert_eq!(review.fingerprint, [3; 32]);
    }

    #[test]
    fn key_editor_exposes_only_masked_text_and_applies_unicode_edits() {
        use egui::{TextBuffer, text::CharIndex};

        let mut draft = Token::default();
        {
            let mut buffer = MaskedApiKey::new(&mut draft);
            assert!(buffer.as_str().is_empty());
            assert_eq!(buffer.insert_text("aé", CharIndex(0)), 2);
            assert_eq!(buffer.insert_text("中", CharIndex(1)), 1);
            assert_eq!(buffer.as_str(), "•••");
            buffer.delete_char_range(CharIndex(0)..CharIndex(1));
            buffer.replace_with("•");
            assert_eq!(buffer.as_str(), "••");
        }
        assert!(draft.as_str() == "中é");
    }

    #[test]
    fn key_feedback_does_not_replace_provider_rows() {
        let mut state = State {
            rows: Some(Vec::new()),
            pending: Some(Pending::ApiKey),
            ..State::default()
        };
        state.accept(Update::Finished(Err(Failure::ApiKey(
            ApiKeyOperation::Save,
            "keyring unavailable".into(),
        ))));
        assert!(state.pending.is_none());
        assert!(matches!(
            state.error,
            Some(Failure::ApiKey(ApiKeyOperation::Save, _))
        ));
        assert!(state.key_success.is_none());
        assert!(state.rows.is_some());
        state.pending = Some(Pending::ApiKey);
        state.accept(Update::ApiKeyChanged(ApiKeyOperation::Clear));
        assert!(state.pending.is_none());
        assert!(state.error.is_none());
        assert!(matches!(state.key_success, Some(ApiKeyOperation::Clear)));
        assert!(state.rows.is_some());
    }

    #[test]
    fn provider_settings_fit_narrow_and_wide_layouts() {
        let mut state = State {
            rows: Some(vec![
                InstalledPlugin {
                    id: "example".into(),
                    trusted: false,
                    fingerprint: Some([7; 32]),
                    manifest: Ok(PluginManifest {
                        id: "example".into(),
                        name: "Example Provider".into(),
                        version: "1.2.3".into(),
                        api_version: 2,
                        catalog_host: Some("api.provider.net".into()),
                        api_key: true,
                        title_ratings: false,
                    }),
                },
                InstalledPlugin {
                    id: "trusted".into(),
                    trusted: true,
                    fingerprint: Some([8; 32]),
                    manifest: Ok(PluginManifest {
                        id: "trusted".into(),
                        name: "Trusted Provider".into(),
                        version: "1.0.0".into(),
                        api_version: 2,
                        catalog_host: None,
                        api_key: true,
                        title_ratings: false,
                    }),
                },
                InstalledPlugin {
                    id: "broken".into(),
                    trusted: false,
                    fingerprint: None,
                    manifest: Err("broken".repeat(150)),
                },
            ]),
            ..State::default()
        };
        for width in [320.0, 640.0, 1280.0] {
            let ctx = egui::Context::default();
            crate::frontend::configure_style(&ctx);
            let output = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 1600.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            let right = ui.max_rect().right();
                            assert!(state.settings_ui(ui).is_none());
                            assert!(
                                ui.min_rect().right() <= right + 1.0,
                                "provider settings overflow at {width}"
                            );
                        });
                    });
                },
            );
            for label in [
                tr!(manga_plugins_add),
                tr!(manga_plugins_installed),
                "Example Provider",
                &tr!(manga_plugins_abi; version = 2),
                &tr!(manga_plugins_catalog_host; host = "api.provider.net"),
                tr!(manga_plugins_remove),
                tr!(manga_plugins_unverified),
                tr!(manga_plugins_verify),
            ] {
                assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label)), "missing {label} at {width}");
            }
            let key_label = tr!(manga_plugins_api_key);
            assert_eq!(output.shapes.iter().filter(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == key_label)).count(), 1);
        }
    }
}
