use eframe::egui::{self, RichText};

use crate::frontend::{BORDER, MUTED};

use super::loading_shimmer;

pub(in crate::frontend) fn note(
    ui: &mut egui::Ui,
    heading: RichText,
    message: impl Into<egui::WidgetText>,
    gap: f32,
) {
    ui.label(heading);
    if gap > 0.0 {
        ui.add_space(gap);
    }
    ui.label(message);
}

pub(in crate::frontend) fn retry_panel(
    frame: egui::Frame,
    ui: &mut egui::Ui,
    full_width: bool,
    heading: RichText,
    error: &str,
    action: impl FnOnce(&mut egui::Ui) -> egui::Response,
) -> bool {
    frame
        .show(ui, |ui| {
            if full_width {
                ui.set_min_width(ui.available_width());
            }
            note(
                ui,
                heading,
                RichText::new(error).small().color(MUTED()),
                0.0,
            );
            action(ui).clicked()
        })
        .inner
}

pub(in crate::frontend) fn skeleton_block(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    radius: u8,
    fill: egui::Color32,
    shimmer_inset: f32,
) {
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect_filled(rect, radius, fill);
    loading_shimmer(ui, rect.shrink(shimmer_inset));
}

pub(in crate::frontend) fn skeleton_line(ui: &mut egui::Ui, size: egui::Vec2) {
    skeleton_block(ui, size, 3, BORDER(), 0.0);
}
