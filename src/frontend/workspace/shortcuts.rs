use super::Workspace;
use crate::frontend::i18n::tr;
use crate::frontend::widgets::ripple_button;
use eframe::egui;
use zanui::backend::shortcuts::{Action, Binding, Shortcuts};

impl Workspace {
    /// Runs before global dispatch and before widgets see captured key/text events.
    pub fn capture_shortcut(&mut self, ctx: &egui::Context) -> bool {
        let Some(action) = self.shortcut_capture else {
            return false;
        };
        let events = ctx.input_mut(|input| {
            let mut captured = Vec::new();
            input.events.retain(|event| {
                if matches!(
                    event,
                    egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Paste(_)
                ) {
                    captured.push(event.clone());
                    false
                } else {
                    true
                }
            });
            captured
        });
        for event in events {
            match event {
                egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed: true,
                    ..
                } => {
                    self.shortcut_capture = None;
                    self.shortcut_error = None;
                    break;
                }
                egui::Event::Key {
                    key,
                    modifiers,
                    pressed: true,
                    repeat: false,
                    ..
                } => {
                    let binding = Binding {
                        key: key.name().into(),
                        command: modifiers.command,
                        alt: modifiers.alt,
                        shift: modifiers.shift,
                    };
                    match self.shortcuts.set(action, Some(binding)) {
                        Ok(()) => {
                            self.shortcut_capture = None;
                            self.shortcut_error = None;
                        }
                        Err(error) => {
                            self.notifications.push(tr!(shortcut_error), error.clone());
                            self.shortcut_error = Some(error);
                        }
                    }
                    break;
                }
                _ => {}
            }
        }
        true
    }

    pub(super) fn reset_shortcut(&mut self, action: Action) {
        self.shortcut_error = self
            .shortcuts
            .set(action, Some(action.default_binding()))
            .err();
        if let Some(error) = &self.shortcut_error {
            self.notifications.push(tr!(shortcut_error), error.clone());
        }
        self.shortcut_capture = None;
    }

    pub(super) fn shortcut_settings(&mut self, ui: &mut egui::Ui) {
        ui.label(tr!(click_a_binding_and_press_your_preferred));
        egui::CollapsingHeader::new(tr!(default_keyboard_shortcuts))
            .id_salt("shortcut-default-reference")
            .show(ui, |ui| {
                for action in Action::ALL {
                    ui.label(format!(
                        "{} — {}",
                        action.default_binding().label(),
                        shortcut_action_label(action)
                    ));
                }
                ui.label(tr!(command_means_ctrl_on_linux_windows_and));
                ui.label(tr!(page_cycling_wraps_through_home_discover_search));
            });
        egui::CollapsingHeader::new(tr!(mouse_and_card_shortcuts))
            .id_salt("shortcut-mouse-reference")
            .show(ui, |ui| {
                ui.label(tr!(left_click_an_anime_or_character_card));
                ui.label(tr!(right_click_an_anime_card_for_quick));
                ui.label(tr!(hold_left_click_and_drag_scrollable_shelves));
                ui.label(tr!(favorite_hearts_toggle_local_favorites_without_opening));
            });
        egui::CollapsingHeader::new(tr!(focus_escape_and_supported_keys))
            .id_salt("shortcut-focus-reference")
            .show(ui, |ui| {
                ui.label(tr!(navigation_shortcuts_pause_while_typing_the_quick));
                ui.label(tr!(escape_closes_previews_popups_first_then_goes));
                ui.label(tr!(bindings_support_command_ctrl_or_alt_with));
            });
        ui.add_space(8.0);
        if crate::frontend::widgets::secondary(ui, tr!(reset_all_shortcuts)).clicked() {
            self.shortcuts = Shortcuts::default();
            self.shortcut_capture = None;
            self.shortcut_error = None;
        }
        for action in Action::ALL {
            ui.push_id(action.id(), |ui| {
                ui.spacing_mut().interact_size.y = 32.0;
                let capturing = self.shortcut_capture == Some(action);
                let spacing = ui.spacing().item_spacing.x;
                let controls_width =
                    180.0 + 144.0 + spacing * 2.0 + if capturing { 80.0 + spacing } else { 0.0 };
                let wide = ui.available_width() >= controls_width + 200.0;
                let mut controls = |ui: &mut egui::Ui| {
                    let binding_width =
                        (ui.available_width() - 144.0 - spacing * 2.0).clamp(80.0, 180.0);
                    ui.horizontal_wrapped(|ui| {
                        let capturing = self.shortcut_capture == Some(action);
                        let label = if capturing {
                            tr!(press_keys).into()
                        } else {
                            self.shortcuts.label(action)
                        };
                        if shortcut_button(ui, &label, binding_width)
                            .on_hover_text(tr!(click_to_record_a_shortcut_escape_cancels))
                            .clicked()
                        {
                            self.shortcut_capture = Some(action);
                            self.shortcut_error = None;
                            if let Some(id) = ui.memory(|m| m.focused()) {
                                ui.memory_mut(|m| m.surrender_focus(id));
                            }
                        }
                        if shortcut_button(ui, tr!(shortcuts_clear), 72.0).clicked() {
                            let _ = self.shortcuts.set(action, None);
                            self.shortcut_capture = None;
                            self.shortcut_error = None;
                        }
                        if shortcut_button(ui, tr!(reset), 72.0).clicked() {
                            self.reset_shortcut(action);
                        }
                        if capturing && shortcut_button(ui, tr!(cancel), 80.0).clicked() {
                            self.shortcut_capture = None;
                            self.shortcut_error = None;
                        }
                    });
                };
                ui.add_space(4.0);
                if wide {
                    ui.horizontal(|ui| {
                        ui.set_min_height(32.0);
                        ui.label(egui::RichText::new(shortcut_action_label(action)).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.allocate_ui_with_layout(
                                egui::vec2(controls_width, 32.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                &mut controls,
                            );
                        });
                    });
                } else {
                    ui.label(egui::RichText::new(shortcut_action_label(action)).strong());
                    controls(ui);
                }
                if self.shortcut_capture == Some(action) {
                    if let Some(error) = &self.shortcut_error {
                        ui.colored_label(crate::frontend::GOLD(), error);
                    }
                }
            });
        }
        if self.shortcut_capture.is_none() {
            if let Some(error) = &self.shortcut_error {
                ui.colored_label(crate::frontend::GOLD(), error);
            }
        }
    }
}

fn shortcut_button(ui: &mut egui::Ui, label: &str, width: f32) -> egui::Response {
    ui.add_sized(
        [width, 32.0],
        ripple_button(
            egui::Button::new(label)
                .wrap_mode(egui::TextWrapMode::Truncate)
                .min_size(egui::vec2(width, 32.0)),
        ),
    )
}

fn shortcut_action_label(action: Action) -> &'static str {
    match action {
        Action::FocusSearch => tr!(focus_anime_search),
        Action::QuickSwitcher => tr!(shortcuts_quick_switcher),
        Action::Home => tr!(home),
        Action::Discover => tr!(shortcuts_discover),
        Action::Library => tr!(my_library),
        Action::Characters => tr!(characters),
        Action::Statistics => tr!(statistics),
        Action::Account => tr!(account),
        Action::Search => tr!(search),
        Action::Studios => tr!(studios),
        Action::Settings => tr!(settings),
        Action::Back => tr!(back),
        Action::Forward => tr!(forward),
        Action::Refresh => tr!(refresh),
        Action::NextPage => tr!(next_page),
        Action::PreviousPage => tr!(previous_page),
    }
}
