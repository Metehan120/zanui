use super::{Message, Workspace, settings::settings_row, view::section};
use crate::frontend::{
    ACCENT, GOLD, MUTED,
    i18n::tr,
    widgets::{Icon, action, badge, confirmation, primary, secondary},
};
use eframe::egui::{self, RichText};
use zanui::backend::manga_plugins::{InstalledPlugin, PluginStore};

enum Action {
    Refresh,
    Install,
    Trust(String, [u8; 32]),
    Remove(String),
}

enum Confirmation {
    Trust(TrustReview),
    Remove(String),
}

struct TrustReview {
    id: String,
    name: String,
    catalog_host: Option<String>,
    fingerprint: [u8; 32],
}

impl TrustReview {
    fn from_row(plugin: &InstalledPlugin) -> Option<Self> {
        let manifest = plugin.manifest.as_ref().ok()?;
        Some(Self {
            id: plugin.id.clone(),
            name: manifest.name.clone(),
            catalog_host: manifest.catalog_host.clone(),
            fingerprint: plugin.fingerprint?,
        })
    }
}

#[derive(Clone, Copy)]
enum Pending {
    Loading,
    Picking,
    Installing,
    Trusting,
    Removing,
}

pub(super) enum Failure {
    List { after_change: bool, detail: String },
    Install(String),
    Trust(String),
    Remove(String),
}

impl Failure {
    fn label(&self) -> String {
        match self {
            Self::List { detail, .. } => tr!(manga_plugins_list_failed; detail = detail),
            Self::Install(detail) => tr!(manga_plugins_install_failed; detail = detail),
            Self::Trust(detail) => tr!(manga_plugins_trust_failed; detail = detail),
            Self::Remove(detail) => tr!(manga_plugins_remove_failed; detail = detail),
        }
    }
}

pub(super) enum Update {
    Installing,
    Cancelled,
    Installed(InstalledPlugin, Result<Vec<InstalledPlugin>, Failure>),
    Finished(Result<Vec<InstalledPlugin>, Failure>),
}

#[derive(Default)]
pub(super) struct State {
    rows: Option<Vec<InstalledPlugin>>,
    pending: Option<Pending>,
    error: Option<Failure>,
    confirmation: Option<Confirmation>,
}

impl State {
    pub(super) fn accept(&mut self, update: Update) {
        match update {
            Update::Installing => self.pending = Some(Pending::Installing),
            Update::Cancelled => self.pending = None,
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
    change: Option<
        impl FnOnce(&PluginStore) -> Result<Option<InstalledPlugin>, Failure> + Send + 'static,
    >,
) -> Update {
    tokio::task::spawn_blocking(move || {
        let store = PluginStore::open().map_err(|detail| Failure::List {
            after_change: false,
            detail,
        })?;
        let after_change = change.is_some();
        let installed = match change {
            Some(change) => change(&store)?,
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
    })
    .await
    .unwrap_or_else(|error| {
        Err(Failure::List {
            after_change: false,
            detail: error.to_string(),
        })
    })
    .unwrap_or_else(|error| Update::Finished(Err(error)))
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
        });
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
                Action::Refresh => run_store_job(None::<fn(&PluginStore) -> _>).await,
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
                    run_store_job(Some(move |store: &PluginStore| {
                        store.install(&path).map(Some).map_err(Failure::Install)
                    }))
                    .await
                }
                Action::Trust(id, fingerprint) => {
                    run_store_job(Some(move |store: &PluginStore| {
                        store
                            .trust(&id, fingerprint)
                            .map(|()| None)
                            .map_err(Failure::Trust)
                    }))
                    .await
                }
                Action::Remove(id) => {
                    run_store_job(Some(move |store: &PluginStore| {
                        store.remove(&id).map(|()| None).map_err(Failure::Remove)
                    }))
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
                    _ => {}
                }
            });
            if let Some(error @ (Failure::List { .. } | Failure::Trust(_) | Failure::Remove(_))) =
                &self.error
            {
                ui.label(RichText::new(error.label()).small().color(GOLD()));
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
        }
        selected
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
        }
    }
}
