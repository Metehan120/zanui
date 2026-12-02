use eframe::egui;

use super::panel;

pub(in crate::frontend) fn show<R>(
    ctx: &egui::Context,
    id: egui::Id,
    contents: impl FnOnce(&mut egui::Ui, f32) -> R,
) -> egui::ModalResponse<R> {
    let width = (ctx.content_rect().width() - 64.0).clamp(1.0, 390.0);
    egui::Modal::new(id).frame(panel()).show(ctx, |ui| {
        ui.set_width(width);
        contents(ui, width)
    })
}

pub(in crate::frontend) fn actions<R>(
    ui: &mut egui::Ui,
    spacing: f32,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    ui.add_space(spacing);
    ui.horizontal_wrapped(contents).inner
}
