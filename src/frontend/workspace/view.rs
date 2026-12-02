use crate::frontend::widgets::contextual_panel;
use eframe::egui::{self, RichText};
use zanui::backend::cache::ImageType;

pub(super) fn source(url: &str) -> ImageType {
    if url.is_empty() {
        ImageType::Missing
    } else {
        ImageType::ImageUrl(url.into())
    }
}

pub(super) fn section(ui: &mut egui::Ui, title: &str, content: impl FnOnce(&mut egui::Ui)) {
    ui.push_id(title, |ui| {
        contextual_panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.label(RichText::new(title).size(18.0).strong());
            ui.add_space(4.0);
            content(ui);
        });
    });
    ui.add_space(16.0);
}
