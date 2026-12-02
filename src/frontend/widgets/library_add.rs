use eframe::egui;

use crate::frontend::i18n::tr;

pub(in crate::frontend) enum ChoiceLayout {
    Menu,
    FullWidth,
}

/// Returns whether the selected add action skips sync. The caller owns dismissal and saving.
pub(in crate::frontend) fn choices(ui: &mut egui::Ui, layout: ChoiceLayout) -> Option<bool> {
    let mut selected = None;
    for (label, without_sync) in [(tr!(add_with_sync), false), (tr!(add_without_sync), true)] {
        let response = match layout {
            ChoiceLayout::Menu => ui.button(label),
            ChoiceLayout::FullWidth => {
                ui.add_sized([ui.available_width(), 36.0], egui::Button::new(label))
            }
        };
        if response.clicked() {
            selected = Some(without_sync);
        }
    }
    selected
}
