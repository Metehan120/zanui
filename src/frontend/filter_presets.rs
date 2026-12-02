use super::{data::BrowseMedia, i18n::tr, widgets};
use eframe::egui;
use zanui::backend::settings::{MAX_FILTER_PRESET_NAME, MAX_FILTER_PRESETS};

pub(super) enum Action {
    Apply(usize),
    Delete(usize),
    Save(String),
}

pub(super) fn menu<T>(
    ui: &mut egui::Ui,
    presets: &[T],
    row: impl Fn(&T) -> (&str, bool),
    settings_ready: bool,
) -> Option<Action> {
    let trigger = widgets::button(ui, tr!(discover_saved_filters));
    egui::Popup::menu(&trigger)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            let width = (ui.ctx().content_rect().width() - 24.0).clamp(1.0, 250.0);
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 6.0;
            let mut action = None;
            if !presets.is_empty() {
                egui::ScrollArea::vertical()
                    .max_height(200.0)
                    .show(ui, |ui| {
                        for (index, preset) in presets.iter().enumerate() {
                            let (name, manga) = row(preset);
                            ui.push_id(name, |ui| {
                                ui.horizontal(|ui| {
                                    let media = if manga {
                                        BrowseMedia::Manga
                                    } else {
                                        BrowseMedia::Anime
                                    };
                                    let label = format!("{name} · {}", media.label());
                                    let width =
                                        (ui.available_width() - 36.0 - ui.spacing().item_spacing.x)
                                            .max(1.0);
                                    if ui
                                        .add_sized(
                                            [width, 36.0],
                                            egui::Button::new(&label).truncate(),
                                        )
                                        .on_hover_text(&label)
                                        .clicked()
                                    {
                                        action = Some(Action::Apply(index));
                                    }
                                    if widgets::icon_button(
                                        ui,
                                        widgets::Icon::Minus,
                                        tr!(discover_delete_preset),
                                    )
                                    .clicked()
                                    {
                                        action = Some(Action::Delete(index));
                                    }
                                });
                            });
                        }
                    });
                ui.separator();
            }

            let draft_id = ui.make_persistent_id("filter-preset-name");
            let mut draft = ui
                .data(|data| data.get_temp::<String>(draft_id))
                .unwrap_or_default();
            ui.add(
                widgets::catalog_controls::search_field(&mut draft, tr!(discover_preset_name))
                    .id(draft_id)
                    .margin(egui::vec2(10.0, 8.0))
                    .desired_width(f32::INFINITY)
                    .char_limit(MAX_FILTER_PRESET_NAME),
            );
            let name = draft.trim();
            let can_save = settings_ready
                && presets.len() < MAX_FILTER_PRESETS
                && !name.is_empty()
                && !presets.iter().any(|preset| row(preset).0 == name);
            if ui
                .add_enabled_ui(can_save, |ui| {
                    widgets::button(ui, tr!(discover_save_current_filters)).clicked()
                })
                .inner
            {
                action = Some(Action::Save(name.to_owned()));
                draft.clear();
            }
            ui.data_mut(|data| data.insert_temp(draft_id, draft));
            action
        })
        .and_then(|response| response.inner)
}
