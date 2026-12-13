use std::{cell::Cell, path::PathBuf, rc::Rc};

use yoru::{NodeId, Ui, layout::StackLayout, utils::Size};
use zanui::backend::{
    account::Token,
    manga_plugins::{InstalledPlugin, PluginStore},
};

use super::{Context, FIELD_WIDTH, action, field_heading, preference_panel, row, summary};
use crate::yoru_frontend::{
    reader::provider_preferences,
    theme,
    workspace::{Queue, storage_task},
};

static PROVIDER_IO: Queue = Queue(std::sync::Mutex::new(None));

pub(super) fn mount(ui: &mut Ui, cx: &Context) {
    preference_panel(ui, "Manga providers", "Online reader preferences", |ui| {
        summary(
            ui,
            "These options apply immediately and reset when ZanUI quits.",
        );
        theme::checkbox("All-ages results only", FIELD_WIDTH)
            .checked(provider_preferences::all_ages_only())
            .on_change(|_, enabled| provider_preferences::set_all_ages_only(enabled))
            .build(ui);
        summary(
            ui,
            "Turning this off also includes teen-rated titles from supported providers. Restricted and unrated titles stay hidden.",
        );
        theme::checkbox("Download pages ahead", FIELD_WIDTH)
            .checked(provider_preferences::download_ahead())
            .on_change(|_, enabled| provider_preferences::set_download_ahead(enabled))
            .build(ui);
        summary(
            ui,
            "Fetch up to three upcoming pages in the current chapter. This uses extra data and keeps pages in memory, not in offline storage.",
        );
    });
    preference_panel(ui, "Manga providers", "Installed providers", |ui| {
        summary(
            ui,
            "Install a local WebAssembly (.wasm) provider. It won't be available in the reader until you review and trust it.",
        );
        let controls = ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto).gap(8.0),
            |_| {},
        );
        let notice = ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |_| {});
        let rows = ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
            |_| {},
        );
        let panel = Panel {
            cx: cx.clone(),
            notice,
            rows,
            busy: Rc::default(),
        };
        ui.child_of(controls, |ui| {
            let panel = panel.clone();
            action(ui, "Install provider…", 135.0, move |ui| panel.pick(ui));
        });
        ui.child_of(controls, |ui| {
            let panel = panel.clone();
            action(ui, "Refresh", 78.0, move |ui| {
                panel.run(ui, Operation::Refresh)
            });
        });
        panel.run(ui, Operation::Refresh);
    });
}

#[derive(Clone)]
struct Panel {
    cx: Context,
    notice: NodeId,
    rows: NodeId,
    busy: Rc<Cell<bool>>,
}

#[derive(Clone)]
struct Review {
    id: String,
    name: String,
    host: Option<String>,
    fingerprint: [u8; 32],
    api_key: bool,
}

impl Review {
    fn from_row(plugin: &InstalledPlugin) -> Option<Self> {
        let manifest = plugin.manifest.as_ref().ok()?;
        Some(Self {
            id: plugin.id.clone(),
            name: manifest.name.clone(),
            host: manifest.catalog_host.clone(),
            fingerprint: plugin.fingerprint?,
            api_key: manifest.api_key,
        })
    }

    fn for_key(plugin: &InstalledPlugin) -> Option<Self> {
        Self::from_row(plugin).filter(|review| plugin.trusted && review.api_key)
    }

    fn details(&self, ui: &mut Ui) {
        field_heading(ui, &self.name);
        summary(ui, &format!("Provider ID: {}", self.id));
        if let Some(host) = &self.host {
            summary(ui, &format!("Catalog host: {host}"));
        }
    }
}

enum Operation {
    Refresh,
    Install(PathBuf),
    Trust(Review),
    Remove(String),
    SaveKey(Review, Token),
    ClearKey(Review),
}

impl Operation {
    fn label(&self) -> &'static str {
        match self {
            Self::Refresh => "Loading providers…",
            Self::Install(_) => "Installing provider…",
            Self::Trust(_) => "Verifying provider…",
            Self::Remove(_) => "Removing provider…",
            Self::SaveKey(..) | Self::ClearKey(_) => "Updating API key…",
        }
    }

    fn apply(self, store: &PluginStore) -> Result<(&'static str, Option<Review>), String> {
        let message = match self {
            Self::Refresh => "",
            Self::Install(path) => {
                let plugin = store
                    .install(&path)
                    .map_err(|err| format!("Could not install provider: {err}"))?;
                return Ok((
                    "Provider installed. Review it before use.",
                    Review::from_row(&plugin),
                ));
            }
            Self::Trust(review) => {
                store
                    .trust(&review.id, review.fingerprint)
                    .map_err(|err| format!("Could not verify provider: {err}"))?;
                "Provider trusted."
            }
            Self::Remove(id) => {
                store
                    .remove(&id)
                    .map_err(|err| format!("Could not remove provider: {err}"))?;
                "Provider removed."
            }
            Self::SaveKey(review, key) => {
                store
                    .set_api_key(&review.id, review.fingerprint, key.as_str())
                    .map_err(|err| format!("Could not save API key: {err}"))?;
                "API key saved."
            }
            Self::ClearKey(review) => {
                store
                    .clear_api_key(&review.id, review.fingerprint)
                    .map_err(|err| format!("Could not clear API key: {err}"))?;
                "API key cleared."
            }
        };
        Ok((message, None))
    }
}

impl Panel {
    fn run(&self, ui: &mut Ui, operation: Operation) {
        if self.busy.replace(true) {
            return;
        }
        self.notice(ui, operation.label());
        let panel = self.clone();
        storage_task(
            &PROVIDER_IO,
            ui,
            &self.cx,
            self.rows,
            move || {
                let store = PluginStore::open()?;
                let change = operation.apply(&store);
                // Re-list even after a failed mutation: the file may have changed externally.
                Ok((change, store.list()))
            },
            move |ui, result| {
                panel.busy.set(false);
                match result {
                    Ok((change, rows)) => {
                        let (mut message, review) = match change {
                            Ok((message, review)) => (message.to_owned(), review),
                            Err(error) => (error, None),
                        };
                        if let Err(error) = &rows {
                            if !message.is_empty() {
                                message.push('\n');
                            }
                            message.push_str(&format!("Could not list providers: {error}"));
                        }
                        panel.notice(ui, &message);
                        panel.render_rows(ui, rows.ok().as_deref());
                        if let Some(review) = review
                            && !panel.cx.modals.is_open()
                        {
                            panel.review(ui, review);
                        }
                    }
                    Err(error) => {
                        panel.notice(ui, &error);
                        panel.render_rows(ui, None);
                    }
                }
            },
        );
    }

    fn pick(&self, ui: &mut Ui) {
        if self.busy.replace(true) {
            return;
        }
        self.notice(ui, "Choosing a provider file…");
        let panel = self.clone();
        self.cx.task(
            ui,
            self.rows,
            async {
                rfd::AsyncFileDialog::new()
                    .set_title("Install a manga provider")
                    .add_filter("WebAssembly provider", &["wasm"])
                    .pick_file()
                    .await
                    .map(|file| file.path().to_owned())
            },
            move |ui, path| {
                panel.busy.set(false);
                if let Some(path) = path {
                    panel.run(ui, Operation::Install(path));
                } else {
                    panel.notice(ui, "No provider file selected.");
                }
            },
        );
    }

    fn notice(&self, ui: &mut Ui, message: &str) {
        ui.clear_children(self.notice);
        if !message.is_empty() {
            ui.child_of(self.notice, |ui| summary(ui, message));
        }
    }

    fn render_rows(&self, ui: &mut Ui, rows: Option<&[InstalledPlugin]>) {
        ui.clear_children(self.rows);
        ui.child_of(self.rows, |ui| {
            if let Some(plugins) = rows {
                if plugins.is_empty() {
                    summary(ui, "No manga providers are installed.");
                }
                for plugin in plugins {
                    preference_panel(
                        ui,
                        "Provider",
                        plugin
                            .manifest
                            .as_ref()
                            .map_or(&plugin.id, |manifest| &manifest.name),
                        |ui| {
                            self.provider_row(ui, plugin);
                        },
                    );
                }
            }
        });
    }

    fn provider_row(&self, ui: &mut Ui, plugin: &InstalledPlugin) {
        summary(ui, &format!("Provider ID: {}", plugin.id));
        match &plugin.manifest {
            Ok(manifest) => {
                let state = if plugin.trusted {
                    "Trusted"
                } else {
                    "Unverified"
                };
                summary(
                    ui,
                    &format!(
                        "{state} · Version {} · ABI {}",
                        manifest.version, manifest.api_version
                    ),
                );
                if let Some(host) = &manifest.catalog_host {
                    summary(ui, &format!("Catalog host: {host}"));
                }
            }
            Err(error) => summary(ui, &format!("Invalid provider: {error}")),
        }
        row(ui, |ui| {
            if let Some(review) = Review::from_row(plugin).filter(|_| !plugin.trusted) {
                let panel = self.clone();
                action(ui, "Review…", 88.0, move |ui| {
                    panel.review(ui, review.clone())
                });
            }
            if let Some(review) = Review::for_key(plugin) {
                let panel = self.clone();
                action(ui, "API key…", 88.0, move |ui| {
                    panel.api_key(ui, review.clone())
                });
            }
            let panel = self.clone();
            let id = plugin.id.clone();
            let name = plugin
                .manifest
                .as_ref()
                .map_or(&id, |manifest| &manifest.name)
                .clone();
            action(ui, "Remove…", 88.0, move |ui| {
                panel.remove(ui, id.clone(), &name)
            });
        });
    }

    fn review(&self, ui: &mut Ui, review: Review) {
        if self.busy.get() {
            return;
        }
        let dialog = self.cx.modals.show(ui, None, "Trust this provider?", 350.0);
        dialog.body.add(ui, |ui| {
            review.details(ui);
            let fingerprint: String = review.fingerprint.iter().map(|byte| format!("{byte:02x}")).collect();
            summary(ui, &format!("SHA-256: {fingerprint}"));
            summary(ui, "Trust lets ZanUI send searches to the declared catalog host. The reader still asks before requesting images from hosts the provider supplies. Only trust providers from sources you know.");
            if review.api_key {
                summary(ui, "This provider requests an API key for its catalog. Only enter a key if you trust the catalog host.");
            }
        });
        self.confirm(ui, dialog.footer, "Not now", "Trust provider", move || {
            Operation::Trust(review.clone())
        });
    }

    fn remove(&self, ui: &mut Ui, id: String, name: &str) {
        if self.busy.get() {
            return;
        }
        let dialog = self.cx.modals.show(ui, None, "Remove provider?", 232.0);
        dialog.body.add(ui, |ui| {
            summary(ui, &format!("Remove {name} ({id})? This also removes its approval and any saved provider API key."));
        });
        self.confirm(ui, dialog.footer, "Cancel", "Remove provider", move || {
            Operation::Remove(id.clone())
        });
    }

    fn confirm(
        &self,
        ui: &mut Ui,
        footer: NodeId,
        cancel: &str,
        caption: &str,
        operation: impl Fn() -> Operation + 'static,
    ) {
        ui.child_of(footer, |ui| {
            row(ui, |ui| {
                let host = self.cx.modals.clone();
                action(ui, cancel, 83.0, move |ui| host.close(ui));
                let panel = self.clone();
                action(ui, caption, 134.0, move |ui| {
                    panel.cx.modals.close(ui);
                    panel.run(ui, operation());
                });
            })
        });
    }

    fn api_key(&self, ui: &mut Ui, review: Review) {
        if self.busy.get() {
            return;
        }
        let dialog = self.cx.modals.show(ui, None, "Provider API key", 310.0);
        let mut input = None;
        dialog.body.add(ui, |ui| {
            review.details(ui);
            summary(
                ui,
                "Keys are stored in your system keyring. This field never shows a saved key.",
            );
            input = Some(
                theme::input(dialog.field_width.min(FIELD_WIDTH))
                    .placeholder("Enter a new API key")
                    .secret(true)
                    .build(ui),
            );
        });
        let input = input.expect("provider API key field mounted");
        ui.child_of(dialog.footer, |ui| {
            row(ui, |ui| {
                let panel = self.clone();
                let selected = review.clone();
                action(ui, "Save API key", 107.0, move |ui| {
                    let token = Token::new(input.text());
                    input.set_text(ui, "");
                    panel.cx.modals.close(ui);
                    panel.run(ui, Operation::SaveKey(selected.clone(), token));
                });
                let panel = self.clone();
                action(ui, "Clear saved key", 119.0, move |ui| {
                    panel.cx.modals.close(ui);
                    panel.run(ui, Operation::ClearKey(review.clone()));
                });
            })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::manga_plugins::PluginManifest;

    #[test]
    fn review_captures_install_fingerprint_and_only_trusted_builds_can_manage_keys() {
        let mut plugin = InstalledPlugin {
            id: "provider".into(),
            manifest: Ok(PluginManifest {
                id: "provider".into(),
                name: "Provider".into(),
                version: "1.0".into(),
                api_version: 2,
                catalog_host: Some("example.org".into()),
                api_key: true,
                title_ratings: true,
            }),
            trusted: false,
            fingerprint: Some([1; 32]),
        };
        let review = Review::from_row(&plugin).unwrap();
        assert!(Review::for_key(&plugin).is_none());
        plugin.trusted = true;
        plugin.fingerprint = Some([2; 32]);
        assert_eq!(review.fingerprint, [1; 32]);
        assert_eq!(Review::for_key(&plugin).unwrap().fingerprint, [2; 32]);
        plugin.manifest.as_mut().unwrap().api_key = false;
        assert!(Review::for_key(&plugin).is_none());
        plugin.fingerprint = None;
        assert!(Review::from_row(&plugin).is_none());
    }
}
