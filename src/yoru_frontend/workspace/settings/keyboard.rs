use yoru::{
    states::SharedState,
    Ui,
    utils::{Size, Wrap},
    widgets::Text,
};
use zanui::backend::{
    settings::{Settings, SettingsStore},
    shortcuts::{Action, Shortcuts},
};

use super::{Context, action, field_heading, preference_panel, row, summary, theme, tr};
use crate::yoru_frontend::{
    action_button,
    shortcuts::{Capture, assign, capture_slot},
};

pub(super) fn mount(ui: &mut Ui, cx: &Context) {
    preference_panel(ui, tr("shortcuts"), tr("keyboard_shortcuts"), |ui| {
        summary(ui, tr("click_a_binding_and_press_your_preferred"));
        summary(ui, tr("command_means_ctrl_on_linux_windows_and"));
        summary(ui, tr("bindings_support_command_ctrl_or_alt_with"));
        let reset_all = action_button(tr("reset_all_shortcuts"), 210.0).build(ui);
        let mut labels = Vec::with_capacity(Action::ALL.len());
        for shortcut in Action::ALL {
            field_heading(ui, action_label(shortcut));
            row(ui, |ui| {
                let record =
                    action_button(&cx.settings.borrow().shortcuts.label(shortcut), 188.0).build(ui);
                labels.push((shortcut, record));
                let context = cx.clone();
                record.set_on_click(ui, move |ui| {
                    let dialog = context.modals.show(ui, None, action_label(shortcut), 240.0);
                    let mut status = dialog.body.root;
                    dialog.body.add(ui, |ui| {
                        status = theme::text(tr("press_keys"))
                            .width(Size::Fill)
                            .height(Size::Auto)
                            .wrap(Wrap::Word)
                            .build(ui);
                    });
                    let host = context.modals.clone();
                    ui.child_of(dialog.footer, |ui| {
                        action(ui, tr("cancel"), 110.0, move |ui| host.cancel(ui));
                    });
                    let host = context.modals.clone();
                    let settings = context.settings.clone();
                    *capture_slot(ui, context.shortcut_capture) =
                        Some(Capture::new(status, move |ui, binding| {
                            match update(&settings, |bindings| {
                                assign(bindings, shortcut, Some(binding))
                            }) {
                                Ok(()) => {
                                    record
                                        .set_text(ui, &settings.borrow().shortcuts.label(shortcut));
                                    host.close(ui);
                                    true
                                }
                                Err(error) => {
                                    Text::set_text(ui, status, &error);
                                    false
                                }
                            }
                        }));
                });
                for (caption, reset) in [(tr("shortcuts_clear"), false), (tr("reset"), true)] {
                    let context = cx.clone();
                    action(ui, caption, 104.0, move |ui| {
                        match update(&context.settings, |bindings| {
                            assign(
                                bindings,
                                shortcut,
                                reset.then(|| shortcut.default_binding()),
                            )
                        }) {
                            Ok(()) => record
                                .set_text(ui, &context.settings.borrow().shortcuts.label(shortcut)),
                            Err(error) => {
                                context.notifications.push(ui, tr("shortcut_error"), error)
                            }
                        }
                    });
                }
            });
        }
        let context = cx.clone();
        reset_all.set_on_click(ui, move |ui| {
            match update(&context.settings, |bindings| {
                *bindings = Shortcuts::default();
                Ok(())
            }) {
                Ok(()) => {
                    let settings = context.settings.borrow();
                    for &(shortcut, button) in &labels {
                        button.set_text(ui, &settings.shortcuts.label(shortcut));
                    }
                }
                Err(error) => context.notifications.push(ui, tr("shortcut_error"), error),
            }
        });
    });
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
        let store = SettingsStore::at(dir.join("settings.rkyv"));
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
