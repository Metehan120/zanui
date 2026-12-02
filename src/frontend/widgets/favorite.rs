use eframe::egui::{self, vec2};

use super::{Icon, action, button_press_effect, card_hover, icon, ripple_button};
use crate::frontend::{ACCENT, MUTED, TEXT};

pub(in crate::frontend) enum FavoriteButton {
    Glyph,
    Icon,
    Labeled { emphasize_saved: bool },
}

/// Draws a favorite control without changing the caller's saved state.
pub(in crate::frontend) fn favorite_toggle(
    ui: &mut egui::Ui,
    saved: bool,
    variant: FavoriteButton,
    label: &str,
    tooltip: &str,
) -> egui::Response {
    let response = match variant {
        FavoriteButton::Glyph => ui.add(ripple_button(egui::Button::new(if saved {
            "♥"
        } else {
            "♡"
        }))),
        FavoriteButton::Icon => {
            let response = ui.add_sized(
                vec2(36.0, 36.0),
                egui::Button::new("").selected(saved).corner_radius(8),
            );
            button_press_effect(ui, &response, TEXT());
            icon(
                ui.painter(),
                response.rect.shrink(10.0),
                Icon::Heart,
                if saved { ACCENT() } else { MUTED() },
            );
            card_hover(ui, &response, 8);
            response
        }
        FavoriteButton::Labeled { emphasize_saved } => {
            action(ui, Icon::Heart, label, emphasize_saved && saved)
        }
    };
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, response.enabled(), saved, label)
    });
    response.on_hover_text(tooltip)
}
