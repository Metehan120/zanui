use std::time::Instant;

use eframe::egui::{self, Rect, Sense, Vec2, pos2};
use zanui::backend::cache::ImageType;

use super::super::{BORDER, MUTED, SURFACE, widgets};
use super::{Entry, Images, artwork_url, decode::upload_target};

const TEXTURE_FADE_SECONDS: f64 = 0.18;

impl Images {
    #[cfg(test)]
    pub fn paint(&mut self, ui: &mut egui::Ui, source: &ImageType, size: Vec2, label: &str) {
        self.paint_with_radius(ui, source, size, label, 10);
    }

    pub fn paint_with_radius(
        &mut self,
        ui: &mut egui::Ui,
        source: &ImageType,
        size: Vec2,
        label: &str,
        radius: u8,
    ) -> egui::Response {
        self.paint_inner(ui, source, size, label, radius, false)
    }

    pub fn request_ambient(&mut self, ctx: &egui::Context, source: &ImageType) {
        let Some(url) = artwork_url(source) else {
            return;
        };
        // Match foreground banner resolution so Home → details can reuse the
        // resident texture instead of immediately scheduling a larger decode.
        let target = upload_target(ctx.content_rect().size(), ctx.pixels_per_point());
        self.request_if_needed(ctx, url, target, Instant::now());
        if let Some(entry) = self.entries.get_mut(url) {
            self.visible_order += 1;
            entry.last_visible = Some(ctx.cumulative_frame_nr());
            entry.visible_order = self.visible_order;
        }
    }

    /// Reuse resident artwork as ambient glass backing without new requests or uploads.
    pub fn paint_ambient(
        &mut self,
        ui: &egui::Ui,
        source: &ImageType,
        rect: Rect,
        frosted: bool,
        opacity: u8,
    ) {
        if !rect.is_positive() || !ui.is_rect_visible(rect) {
            return;
        }
        let Some(entry) = artwork_url(source).and_then(|url| self.entries.get_mut(url)) else {
            return;
        };
        if entry.texture.is_none() {
            return;
        }
        let fade = entry.texture_opacity(ui.ctx());
        let texture = entry.texture.as_ref().unwrap();
        self.visible_order += 1;
        entry.last_visible = Some(ui.ctx().cumulative_frame_nr());
        entry.visible_order = self.visible_order;
        entry.unpainted_upload = false;
        let uv = crop_uv(texture.resolution_vec2(), rect.size());
        if frosted {
            // Fixed UV taps soften the resident artwork without CPU image processing
            // or additional texture uploads. The foreground artwork stays sharp.
            for y in [-1.0, 0.0, 1.0] {
                for x in [-1.0, 0.0, 1.0] {
                    egui::Image::from_texture((texture.id(), texture.resolution_vec2()))
                        .uv(uv
                            .translate(egui::vec2(x * uv.width() * 0.018, y * uv.height() * 0.018)))
                        .tint(egui::Color32::from_white_alpha((24.0 * fade).round() as u8))
                        .paint_at(ui, rect);
                }
            }
        } else {
            egui::Image::from_texture((texture.id(), texture.resolution_vec2()))
                .uv(uv)
                .tint(egui::Color32::from_white_alpha(
                    (opacity as f32 * fade).round() as u8,
                ))
                .paint_at(ui, rect);
        }
    }

    /// Opt-in poster hover zoom. Only the texture UV changes, not layout or upload size.
    pub fn paint_with_radius_zoomed(
        &mut self,
        ui: &mut egui::Ui,
        source: &ImageType,
        size: Vec2,
        label: &str,
        radius: u8,
    ) -> egui::Response {
        self.paint_inner(ui, source, size, label, radius, true)
    }

    fn paint_inner(
        &mut self,
        ui: &mut egui::Ui,
        source: &ImageType,
        size: Vec2,
        label: &str,
        radius: u8,
        zoom_on_hover: bool,
    ) -> egui::Response {
        let now = Instant::now();
        self.observe_viewport(ui.ctx().content_rect().size(), now);
        let (rect, mut response) = ui.allocate_exact_size(size, Sense::hover());
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let url = artwork_url(source);
        if let Some(url) = url {
            let ctx = ui.ctx();
            let target = upload_target(size, ctx.pixels_per_point());
            self.request_if_needed(ctx, url, target, now);
        }
        let mut entry = url.and_then(|url| self.entries.get_mut(url));
        let mut fade = 1.0;
        if let Some(entry) = entry.as_deref_mut() {
            if entry.texture.is_some() {
                fade = entry.texture_opacity(ui.ctx());
            }
            self.visible_order += 1;
            entry.last_visible = Some(ui.ctx().cumulative_frame_nr());
            entry.visible_order = self.visible_order;
            entry.unpainted_upload = false;
        }
        let entry = entry.as_deref();
        if let Some(error) = entry.and_then(|entry| entry.error.as_ref()) {
            response = response.on_hover_text(error);
        }
        ui.painter().rect_filled(rect, radius, SURFACE());
        if let Some(texture) = entry.and_then(|entry| entry.texture.as_ref()) {
            let mut uv = crop_uv(texture.resolution_vec2(), size);
            if zoom_on_hover && !widgets::reduced_motion(ui.ctx()) {
                let amount = ui.ctx().animate_bool_with_time(
                    response.id.with("poster_zoom"),
                    ui.is_enabled() && response.enabled() && response.hovered(),
                    0.16,
                );
                uv = Rect::from_center_size(uv.center(), uv.size() / (1.0 + 0.035 * amount));
            }
            egui::Image::from_texture((texture.id(), texture.resolution_vec2()))
                .uv(uv)
                .corner_radius(radius)
                .tint(egui::Color32::from_white_alpha((255.0 * fade).round() as u8))
                .paint_at(ui, rect);
        } else {
            if entry.is_some_and(|entry| entry.loading) {
                // Keep the rectangular shimmer inside even rounded placeholders.
                let inset = (radius as f32).min(rect.width().min(rect.height()) * 0.25);
                widgets::loading_shimmer(ui, rect.shrink(inset));
            }
            let font = egui::FontId::proportional((size.x.min(size.y) * 0.24).clamp(1.0, 32.0));
            let initials: String = ui.fonts_mut(|fonts| {
                label
                    .split_whitespace()
                    .take(2)
                    .filter_map(|word| word.chars().next())
                    .filter(|&ch| ch.is_alphanumeric() && fonts.has_glyph(&font, ch))
                    .collect()
            });
            if !initials.is_empty() {
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    initials,
                    font,
                    MUTED(),
                );
            }
        }
        ui.painter().rect_stroke(
            rect,
            radius,
            egui::Stroke::new(1.0_f32, BORDER()),
            egui::StrokeKind::Inside,
        );
        response
    }
}

impl Entry {
    // Called only while painting visible artwork. The egui clock also makes the
    // fade deterministic in tests, without a separate animation registry.
    pub(super) fn texture_opacity(&mut self, ctx: &egui::Context) -> f32 {
        let Some(started) = self.fade_started else {
            return 1.0;
        };
        if widgets::reduced_motion(ctx) {
            self.fade_started = None;
            return 1.0;
        }
        let progress = ((ctx.input(|input| input.time) - started) / TEXTURE_FADE_SECONDS)
            .clamp(0.0, 1.0) as f32;
        if progress < 1.0 {
            ctx.request_repaint();
        } else {
            self.fade_started = None;
        }
        progress * progress * (3.0 - 2.0 * progress)
    }
}

pub(super) fn crop_uv(source: Vec2, target: Vec2) -> Rect {
    let source_aspect = source.x / source.y;
    let target_aspect = target.x / target.y;
    if source_aspect > target_aspect {
        let width = target_aspect / source_aspect;
        Rect::from_min_max(
            pos2((1.0 - width) / 2.0, 0.0),
            pos2((1.0 + width) / 2.0, 1.0),
        )
    } else {
        let height = source_aspect / target_aspect;
        Rect::from_min_max(
            pos2(0.0, (1.0 - height) / 2.0),
            pos2(1.0, (1.0 + height) / 2.0),
        )
    }
}
