use yoru::{
    NodeId, Ui,
    layout::{Align, StackLayout},
    states::SharedState,
    utils::{Size, Wrap},
    widgets::Text,
};
use zanui::backend::{
    settings::{Settings, SettingsStore},
    shortcuts::{Action, Shortcuts},
};

use super::{Context, action, button, divider, preference_panel, summary, theme, tr};
use crate::yoru_frontend::shortcuts::{Capture, assign, capture_slot};

/// The buttons of one shortcut. They are drawn again whenever its binding changes.
#[derive(Clone)]
struct Binding {
    cx: Context,
    action: Action,
    controls: NodeId,
}

pub(super) fn mount(ui: &mut Ui, cx: &Context) {
    preference_panel(ui, "", "", |ui| {
        summary(ui, tr("click_a_binding_and_press_your_preferred"));
        let mut bindings = Vec::with_capacity(Action::ALL.len());
        for action in Action::ALL {
            divider(ui);
            ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Auto)
                    .gap(12.0)
                    .align(Align::Center),
                |ui| {
                    theme::text(action_label(action)).build(ui);
                    let controls = ui.stack(
                        StackLayout::horizontal(Size::Auto, Size::Auto).gap(6.0),
                        |_| {},
                    );
                    let binding = Binding {
                        cx: cx.clone(),
                        action,
                        controls,
                    };
                    binding.draw(ui);
                    bindings.push(binding);
                },
            );
        }
        divider(ui);
        let cx = cx.clone();
        button(ui, tr("reset_all_shortcuts"), move |ui| {
            match update(&cx.settings, |bindings| {
                *bindings = Shortcuts::default();
                Ok(())
            }) {
                Ok(()) => {
                    for binding in &bindings {
                        binding.draw(ui);
                    }
                }
                Err(error) => cx.notifications.push_as(
                    ui,
                    crate::yoru_frontend::notifications::Kind::Problem,
                    tr("shortcut_error"),
                    error,
                ),
            }
        });
    });
    summary(ui, tr("command_means_ctrl_on_linux_windows_and"));
    summary(ui, tr("bindings_support_command_ctrl_or_alt_with"));
}

impl Binding {
    /// Clear and Reset only show where they would change something.
    fn draw(&self, ui: &mut Ui) {
        let (label, bound, changed) = {
            let settings = self.cx.settings.borrow();
            let current = settings.shortcuts.get(self.action);
            (
                settings.shortcuts.label(self.action),
                current.is_some(),
                current != Some(&self.action.default_binding()),
            )
        };
        ui.clear_children(self.controls);
        ui.child_of(self.controls, |ui| {
            if changed {
                let binding = self.clone();
                button(ui, tr("reset"), move |ui| {
                    binding.assign(ui, Some(binding.action.default_binding()))
                });
            }
            if bound {
                let binding = self.clone();
                button(ui, tr("shortcuts_clear"), move |ui| {
                    binding.assign(ui, None)
                });
            }
            let binding = self.clone();
            action(ui, &label, 160.0, move |ui| binding.record(ui));
        });
    }

    fn assign(&self, ui: &mut Ui, keys: Option<zanui::backend::shortcuts::Binding>) {
        match update(&self.cx.settings, |bindings| {
            assign(bindings, self.action, keys)
        }) {
            Ok(()) => self.draw(ui),
            Err(error) => self.cx.notifications.push_as(
                ui,
                crate::yoru_frontend::notifications::Kind::Problem,
                tr("shortcut_error"),
                error,
            ),
        }
    }

    fn record(&self, ui: &mut Ui) {
        let dialog = self
            .cx
            .modals
            .show(ui, None, action_label(self.action), 240.0);
        let mut status = dialog.body.root;
        dialog.body.add(ui, |ui| {
            status = theme::text(tr("press_keys"))
                .width(Size::Fill)
                .height(Size::Auto)
                .wrap(Wrap::Word)
                .build(ui);
        });
        let host = self.cx.modals.clone();
        ui.child_of(dialog.footer, |ui| {
            button(ui, tr("cancel"), move |ui| host.cancel(ui));
        });
        let binding = self.clone();
        *capture_slot(ui, self.cx.shortcut_capture) =
            Some(Capture::new(status, move |ui, keys| {
                match update(&binding.cx.settings, |bindings| {
                    assign(bindings, binding.action, Some(keys))
                }) {
                    Ok(()) => {
                        binding.cx.modals.close(ui);
                        binding.draw(ui);
                        true
                    }
                    Err(error) => {
                        Text::set_text(ui, status, &error);
                        false
                    }
                }
            }));
    }
}

fn update(
    settings: &SharedState<Settings>,
    edit: impl FnOnce(&mut Shortcuts) -> Result<(), String>,
) -> Result<(), String> {
    let shortcuts = save(&SettingsStore::open()?, edit)?;
    settings.borrow_mut().shortcuts = shortcuts;
    Ok(())
}

fn save(
    store: &SettingsStore,
    edit: impl FnOnce(&mut Shortcuts) -> Result<(), String>,
) -> Result<Shortcuts, String> {
    // Merge with disk, not the preference form's baseline: other panels and both
    // frontends use this same store. Leave the active bindings alone on failure.
    let mut disk = store.load()?;
    let before = disk.shortcuts.clone();
    edit(&mut disk.shortcuts)?;
    if disk.shortcuts != before {
        store.save(&disk)?;
    }
    Ok(disk.shortcuts)
}

fn action_label(action: Action) -> &'static str {
    tr(match action {
        Action::FocusSearch => "focus_anime_search",
        Action::QuickSwitcher => "shortcuts_quick_switcher",
        Action::Home => "home",
        Action::Discover => "shortcuts_discover",
        Action::Library => "my_library",
        Action::Characters => "characters",
        Action::Statistics => "statistics",
        Action::Account => "account",
        Action::Search => "search",
        Action::Studios => "studios",
        Action::Settings => "settings",
        Action::Back => "back",
        Action::Forward => "forward",
        Action::Refresh => "refresh",
        Action::NextPage => "next_page",
        Action::PreviousPage => "previous_page",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::{settings::ThemeMode, shortcuts::Binding};

    #[test]
    fn shortcut_edits_round_trip_without_overwriting_other_settings() {
        let mut nonce = [0; 8];
        getrandom::fill(&mut nonce).unwrap();
        let dir = std::env::temp_dir().join(format!(
            "zanui-yoru-shortcuts-{:x}",
            u64::from_le_bytes(nonce)
        ));
        let store = SettingsStore::at(dir.join("settings.toml"));
        let mut initial = Settings {
            theme_mode: ThemeMode::Dark,
            ..Settings::default()
        };
        initial.shortcuts.set(Action::Refresh, None).unwrap();
        store.save(&initial).unwrap();

        let edit = Binding {
            key: "F".into(),
            alt: true,
            ..Binding::default()
        };
        let changed = save(&store, |map| {
            assign(map, Action::Forward, Some(edit.clone()))
        })
        .unwrap();
        assert_eq!(changed.get(Action::Forward), Some(&edit));
        assert!(save(&store, |map| assign(map, Action::Back, Some(edit))).is_err());
        assert_eq!(
            store.load().unwrap(),
            Settings {
                shortcuts: changed,
                ..initial.clone()
            }
        );
        let restored = save(&store, |map| {
            assign(
                map,
                Action::Forward,
                Some(Action::Forward.default_binding()),
            )
        })
        .unwrap();
        assert_eq!(restored, initial.shortcuts);
        assert_eq!(store.load().unwrap(), initial);
        save(&store, |map| {
            *map = Shortcuts::default();
            Ok(())
        })
        .unwrap();
        assert_eq!(store.load().unwrap().shortcuts, Shortcuts::default());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
