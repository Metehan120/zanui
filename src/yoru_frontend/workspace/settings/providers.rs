use std::{cell::Cell, path::PathBuf, rc::Rc};

use yoru::{
    NodeId, Ui,
    layout::StackLayout,
    utils::Size,
    widgets::{Text, ToggleHandle},
};
use zanui::backend::{
    account::Token,
    manga_plugins::{InstalledPlugin, MAX_API_KEY_BYTES, PluginStore},
    settings::Look,
};

use super::{
    Context, FIELD_WIDTH, action, button, divider, field_heading, preference_panel, row, summary,
    switch_row,
};
use crate::yoru_frontend::{
    i18n::tr,
    reader::provider_preferences,
    theme,
    workspace::{Queue, storage_task},
};

static PROVIDER_IO: Queue = Queue::new();

pub(super) fn mount(ui: &mut Ui, cx: &Context) {
    preference_panel(ui, "", "", |ui| {
        switch_row(
            ui,
            tr("manga_plugins_all_ages_only"),
            tr("manga_plugins_all_ages_hint"),
            provider_preferences::all_ages_only(),
        )
        .set_on_change(|_, enabled| provider_preferences::set_all_ages_only(enabled));
        divider(ui);
        adult_titles(ui, cx);
        divider(ui);
        online_progress(ui, cx);
        divider(ui);
        switch_row(
            ui,
            tr("online_reader_download_ahead"),
            tr("online_reader_download_ahead_hint"),
            provider_preferences::download_ahead(),
        )
        .set_on_change(|_, enabled| provider_preferences::set_download_ahead(enabled));
    });
    preference_panel(ui, "", tr("manga_plugins_installed"), |ui| {
        summary(ui, tr("manga_plugins_install_hint"));
        let controls = ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto).gap(8.0),
            |_| {},
        );
        let notice = ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).visible(false),
            |_| {},
        );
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
            button(ui, tr("manga_plugins_install"), move |ui| panel.pick(ui));
        });
        ui.child_of(controls, |ui| {
            let panel = panel.clone();
            button(ui, tr("refresh"), move |ui| {
                panel.run(ui, Operation::Refresh)
            });
        });
        panel.run(ui, Operation::Refresh);
    });
}

fn adult_titles(ui: &mut Ui, cx: &Context) {
    let shown = cx.settings.borrow().look.provider_adult_titles;
    let toggle = switch_row(
        ui,
        tr("manga_plugins_adult"),
        tr("manga_plugins_adult_hint"),
        shown,
    );
    let (handle, cx) = (toggle.clone(), cx.clone());
    toggle.set_on_change(move |ui, on| {
        let over_18 = cx.settings.borrow().over_18;
        if !on || over_18 {
            return save_adult_titles(ui, &cx, &handle, on);
        }
        // It stays off until that is confirmed.
        handle.set_on(ui, false);
        let (context, handle) = (cx.clone(), handle.clone());
        super::confirm_adult(ui, &cx, move |ui| {
            save_adult_titles(ui, &context, &handle, true)
        });
    });
}

fn online_progress(ui: &mut Ui, cx: &Context) {
    let toggle = switch_row(
        ui,
        tr("online_reader_progress"),
        tr("online_reader_progress_hint"),
        !cx.settings.borrow().look.online_progress_off,
    );
    let (handle, cx) = (toggle.clone(), cx.clone());
    toggle.set_on_change(move |ui, on| {
        save(ui, &cx, &handle, on, |look| look.online_progress_off = !on)
    });
}

fn save_adult_titles(ui: &mut Ui, cx: &Context, toggle: &ToggleHandle, on: bool) {
    save(ui, cx, toggle, on, |look| look.provider_adult_titles = on);
}

/// Puts the switch back if the change could not be saved.
fn save(
    ui: &mut Ui,
    cx: &Context,
    toggle: &ToggleHandle,
    on: bool,
    change: impl FnOnce(&mut Look),
) {
    let before = cx.settings.borrow().clone();
    let mut after = before.clone();
    change(&mut after.look);
    let result = super::commit(cx, &before, &after);
    toggle.set_on(ui, on == result.is_ok());
    if let Err(error) = result {
        cx.notifications.push_as(
            ui,
            crate::yoru_frontend::notifications::Kind::Problem,
            tr("settings"),
            error,
        );
    }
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
        summary(ui, &tr("manga_plugins_id").replace("{id}", &self.id));
        if let Some(host) = &self.host {
            summary(
                ui,
                &tr("manga_plugins_catalog_host").replace("{host}", host),
            );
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
            Self::Refresh => tr("manga_plugins_loading"),
            Self::Install(_) => tr("manga_plugins_installing"),
            Self::Trust(_) => tr("manga_plugins_trusting"),
            Self::Remove(_) => tr("manga_plugins_removing"),
            Self::SaveKey(..) | Self::ClearKey(_) => tr("manga_plugins_api_key_updating"),
        }
    }

    fn apply(self, store: &PluginStore) -> Result<(&'static str, Option<Review>), String> {
        let message = match self {
            Self::Refresh => "",
            Self::Install(path) => {
                let plugin = store.install(&path).map_err(|err| {
                    tr("prov_install_failed").replace("{error}", &err.to_string())
                })?;
                return Ok(("prov_installed", Review::from_row(&plugin)));
            }
            Self::Trust(review) => {
                store
                    .trust(&review.id, review.fingerprint)
                    .map_err(|err| tr("prov_verify_failed").replace("{error}", &err.to_string()))?;
                "prov_trusted"
            }
            Self::Remove(id) => {
                store
                    .remove(&id)
                    .map_err(|err| tr("prov_remove_failed").replace("{error}", &err.to_string()))?;
                "prov_removed"
            }
            Self::SaveKey(review, key) => {
                store
                    .set_api_key(&review.id, review.fingerprint, key.as_str())
                    .map_err(|err| {
                        tr("prov_key_save_failed").replace("{error}", &err.to_string())
                    })?;
                "manga_plugins_api_key_saved"
            }
            Self::ClearKey(review) => {
                store
                    .clear_api_key(&review.id, review.fingerprint)
                    .map_err(|err| {
                        tr("prov_key_clear_failed").replace("{error}", &err.to_string())
                    })?;
                "manga_plugins_api_key_cleared"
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
                            Ok((message, review)) => (tr(message).to_owned(), review),
                            Err(error) => (error, None),
                        };
                        if let Err(error) = &rows {
                            if !message.is_empty() {
                                message.push('\n');
                            }
                            message.push_str(
                                &tr("prov_list_failed").replace("{error}", &error.to_string()),
                            );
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
        self.notice(ui, tr("manga_plugins_picking"));
        let title = tr("manga_plugins_picker_title");
        let filter = tr("manga_plugins_picker_filter");
        let panel = self.clone();
        self.cx.task(
            ui,
            self.rows,
            async move {
                rfd::AsyncFileDialog::new()
                    .set_title(title)
                    .add_filter(filter, &["wasm"])
                    .pick_file()
                    .await
                    .map(|file| file.path().to_owned())
            },
            move |ui, path| {
                panel.busy.set(false);
                if let Some(path) = path {
                    panel.run(ui, Operation::Install(path));
                } else {
                    panel.notice(ui, "");
                }
            },
        );
    }

    fn notice(&self, ui: &mut Ui, message: &str) {
        if let Some(mut notice) = ui.stack_mut(self.notice) {
            notice.visible = !message.is_empty();
        }
        if !message.is_empty() {
            ui.clear_children(self.notice);
            ui.child_of(self.notice, |ui| summary(ui, message));
        }
    }

    fn render_rows(&self, ui: &mut Ui, rows: Option<&[InstalledPlugin]>) {
        ui.clear_children(self.rows);
        ui.child_of(self.rows, |ui| {
            if let Some(plugins) = rows {
                if plugins.is_empty() {
                    summary(ui, tr("manga_plugins_empty"));
                }
                for plugin in plugins {
                    preference_panel(
                        ui,
                        tr("prov_eyebrow"),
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
        summary(ui, &tr("manga_plugins_id").replace("{id}", &plugin.id));
        match &plugin.manifest {
            Ok(manifest) => {
                let state = if plugin.trusted {
                    tr("manga_plugins_trusted")
                } else {
                    tr("manga_plugins_unverified")
                };
                summary(
                    ui,
                    &format!(
                        "{state} · {} · {}",
                        tr("manga_plugins_version").replace("{version}", &manifest.version),
                        tr("manga_plugins_abi")
                            .replace("{version}", &manifest.api_version.to_string())
                    ),
                );
                if let Some(host) = &manifest.catalog_host {
                    summary(
                        ui,
                        &tr("manga_plugins_catalog_host").replace("{host}", host),
                    );
                }
            }
            Err(error) => summary(ui, &tr("manga_plugins_invalid").replace("{detail}", error)),
        }
        row(ui, |ui| {
            if let Some(review) = Review::from_row(plugin).filter(|_| !plugin.trusted) {
                let panel = self.clone();
                action(ui, tr("manga_plugins_verify"), 154.0, move |ui| {
                    panel.review(ui, review.clone())
                });
            }
            if let Some(review) = Review::for_key(plugin) {
                let panel = self.clone();
                action(ui, tr("manga_plugins_api_key"), 100.0, move |ui| {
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
            action(ui, tr("manga_plugins_remove"), 132.0, move |ui| {
                panel.remove(ui, id.clone(), &name)
            });
        });
    }

    fn review(&self, ui: &mut Ui, review: Review) {
        if self.busy.get() {
            return;
        }
        let dialog = self
            .cx
            .modals
            .show(ui, None, tr("manga_plugins_trust_title"), 350.0);
        dialog.body.add(ui, |ui| {
            review.details(ui);
            let fingerprint: String = review
                .fingerprint
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            summary(ui, &format!("SHA-256: {fingerprint}"));
            summary(ui, tr("prov_trust_body"));
            if review.api_key {
                summary(ui, tr("manga_plugins_api_key_disclosure"));
            }
        });
        self.confirm(
            ui,
            dialog.footer,
            tr("manga_plugins_not_now"),
            tr("manga_plugins_trust"),
            move || Operation::Trust(review.clone()),
        );
    }

    fn remove(&self, ui: &mut Ui, id: String, name: &str) {
        if self.busy.get() {
            return;
        }
        let dialog = self
            .cx
            .modals
            .show(ui, None, tr("manga_plugins_remove_title"), 232.0);
        dialog.body.add(ui, |ui| {
            summary(
                ui,
                &tr("prov_remove_body")
                    .replace("{name}", name)
                    .replace("{id}", &id),
            );
        });
        self.confirm(
            ui,
            dialog.footer,
            tr("cancel"),
            tr("manga_plugins_remove"),
            move || Operation::Remove(id.clone()),
        );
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
        let dialog = self
            .cx
            .modals
            .show(ui, None, tr("manga_plugins_api_key"), 340.0);
        let mut fields = None;
        dialog.body.add(ui, |ui| {
            review.details(ui);
            summary(ui, tr("manga_plugins_api_key_hint"));
            let input = theme::password_input(dialog.field_width.min(FIELD_WIDTH))
                .placeholder(tr("manga_plugins_api_key_input"))
                .build(ui);
            let notice = theme::text("")
                .color(theme::muted())
                .width(Size::Fill)
                .wrap(yoru::utils::Wrap::Word)
                .build(ui);
            input.set_on_change(move |ui, _| Text::set_text(ui, notice, ""));
            fields = Some((input, notice));
        });
        let (input, notice) = fields.expect("provider API key field mounted");
        ui.child_of(dialog.footer, |ui| {
            row(ui, |ui| {
                let panel = self.clone();
                let selected = review.clone();
                action(ui, tr("manga_plugins_api_key_save"), 150.0, move |ui| {
                    let token = Token::new(input.text());
                    if !valid_api_key(token.as_str()) {
                        let detail =
                            tr("prov_key_format").replace("{max}", &MAX_API_KEY_BYTES.to_string());
                        Text::set_text(
                            ui,
                            notice,
                            &tr("manga_plugins_api_key_save_failed").replace("{detail}", &detail),
                        );
                        return;
                    }
                    input.set_text(ui, "");
                    panel.cx.modals.close(ui);
                    panel.run(ui, Operation::SaveKey(selected.clone(), token));
                });
                let panel = self.clone();
                action(ui, tr("manga_plugins_api_key_clear"), 158.0, move |ui| {
                    panel.cx.modals.close(ui);
                    panel.run(ui, Operation::ClearKey(review.clone()));
                });
            })
        });
    }
}

fn valid_api_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_API_KEY_BYTES
        && key.bytes().all(|byte| byte.is_ascii_graphic())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::manga_plugins::PluginManifest;

    #[test]
    fn api_key_validation_matches_the_store_format() {
        assert!(valid_api_key("token.-_+/="));
        assert!(valid_api_key(&"a".repeat(MAX_API_KEY_BYTES)));
        assert!(!valid_api_key(&"a".repeat(MAX_API_KEY_BYTES + 1)));
        for invalid in ["", "a b", "a\n", "é"] {
            assert!(!valid_api_key(invalid));
        }
    }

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
