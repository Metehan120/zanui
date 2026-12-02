use crate::frontend::i18n::tr;
use crate::frontend::widgets::favorite::{FavoriteButton, favorite_toggle};
use std::sync::Arc;

use eframe::egui::{self, RichText, vec2};
use zanui::backend::cache::ImageType;

use super::super::{
    GOLD, MUTED, TEXT,
    images::Images,
    widgets::{card_hover, contextual_panel, listing_feedback, secondary},
};

pub(in crate::frontend) const CARD_GAP: f32 = 16.0;

pub(super) fn artwork(url: &str) -> ImageType {
    if url.trim().is_empty() {
        ImageType::Missing
    } else {
        ImageType::ImageUrl(url.to_owned())
    }
}

pub(in crate::frontend) fn card_layout(available_width: f32) -> (usize, f32) {
    let available_width = available_width.max(1.0);
    let columns = ((available_width + CARD_GAP) / (200.0 + CARD_GAP))
        .floor()
        .clamp(1.0, 6.0) as usize;
    let width = ((available_width - CARD_GAP * (columns - 1) as f32) / columns as f32)
        .floor()
        .max(1.0);
    (columns, width)
}

#[derive(Clone)]
pub(super) struct PortraitLayout {
    width: f32,
    title: String,
    secondary: String,
    footer: String,
    style: Arc<egui::Style>,
    pixels_per_point: f32,
    size: egui::Vec2,
}

#[allow(clippy::too_many_arguments)]
pub(in crate::frontend) fn portrait_card(
    ui: &mut egui::Ui,
    images: &mut Images,
    id: (&str, u32),
    width: f32,
    title: &str,
    image: &str,
    secondary: &str,
    footer: &str,
) -> egui::Response {
    let interaction_id = ui.scope_id().with(id);
    let layout_id = interaction_id.with("portrait-layout");
    let previous = ui.data(|data| data.get_temp::<Arc<PortraitLayout>>(layout_id));
    // Measure each card once, rather than borrowing a row height: empty text and
    // font/style changes can affect the secondary and footer label heights.
    if let Some(layout) = previous.as_ref().filter(|layout| {
        layout.width == width
            && layout.title == title
            && layout.secondary == secondary
            && layout.footer == footer
            && (Arc::ptr_eq(&layout.style, ui.style())
                || layout.style.as_ref() == ui.style().as_ref())
            && layout.pixels_per_point == ui.ctx().pixels_per_point()
    }) {
        let rect = egui::Rect::from_min_size(ui.next_widget_position(), layout.size);
        if !ui.is_rect_visible(rect) && !ui.memory(|memory| memory.has_focus(interaction_id)) {
            let (_, rect) = ui.allocate_space(layout.size);
            return ui.interact(rect, interaction_id, egui::Sense::click());
        }
    }
    let content = (width - 26.0).max(1.0);
    let card = contextual_panel(ui).inner_margin(12).show(ui, |ui| {
        ui.style_mut().interaction.selectable_labels = false;
        ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.set_width(content);
            images.paint_with_radius_zoomed(
                ui,
                &artwork(image),
                vec2(content, (content * 1.42).min(300.0)),
                title,
                10,
            );
            ui.add_space(10.0);
            ui.add_sized(
                vec2(content, 22.0),
                egui::Label::new(RichText::new(title).strong().size(14.0).color(TEXT()))
                    .truncate()
                    .halign(egui::Align::LEFT),
            );
            ui.add_sized(
                vec2(content, 18.0),
                egui::Label::new(RichText::new(secondary).small().color(MUTED()))
                    .truncate()
                    .halign(egui::Align::LEFT),
            );
            ui.add(egui::Label::new(RichText::new(footer).size(11.0).color(GOLD())).truncate());
        });
    });
    if previous.as_ref().is_none_or(|layout| {
        layout.width != width
            || layout.title != title
            || layout.secondary != secondary
            || layout.footer != footer
            || (!Arc::ptr_eq(&layout.style, ui.style())
                && layout.style.as_ref() != ui.style().as_ref())
            || layout.pixels_per_point != ui.ctx().pixels_per_point()
            || layout.size != card.response.rect.size()
    }) {
        let layout = Arc::new(PortraitLayout {
            width,
            title: title.to_owned(),
            secondary: secondary.to_owned(),
            footer: footer.to_owned(),
            style: Arc::clone(ui.style()),
            pixels_per_point: ui.ctx().pixels_per_point(),
            size: card.response.rect.size(),
        });
        ui.data_mut(|data| data.insert_temp(layout_id, layout));
    }
    let response = ui
        .interact(card.response.rect, interaction_id, egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tr!(title_alt_shift_click_or_middle_click; title = title));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), title));
    card_hover(ui, &response, 12);
    response
}

pub(in crate::frontend) fn favorite_in_rect(
    ui: &mut egui::Ui,
    favorites: &mut std::collections::BTreeSet<u32>,
    id: u32,
    rect: egui::Rect,
) -> egui::Response {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("character-heart-overlay", id))
            .max_rect(rect.shrink(12.0))
            .layout(egui::Layout::bottom_up(egui::Align::RIGHT)),
    );
    favorite_button(&mut child, favorites, id)
}

pub(in crate::frontend) fn favorite_button(
    ui: &mut egui::Ui,
    favorites: &mut std::collections::BTreeSet<u32>,
    id: u32,
) -> egui::Response {
    let saved = favorites.contains(&id);
    let label = if saved {
        tr!(remove_local_favorite)
    } else {
        tr!(save_local_favorite)
    };
    let response = ui
        .push_id(("favorite-character", id), |ui| {
            // The ID scope contains only the heart, so disabling it does not affect the card.
            if id == 0 {
                ui.disable();
            }
            favorite_toggle(ui, saved, FavoriteButton::Glyph, label, label)
        })
        .inner;
    if response.clicked() {
        if saved {
            favorites.remove(&id);
        } else {
            favorites.insert(id);
        }
    }
    response
}

pub(super) fn loading(ui: &mut egui::Ui, label: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).color(MUTED()));
    });
    ui.add_space(14.0);
}

pub(super) fn note(ui: &mut egui::Ui, heading: &str, message: &str) {
    contextual_panel(ui).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        listing_feedback::note(
            ui,
            RichText::new(heading).size(20.0).strong().color(TEXT()),
            RichText::new(message).color(MUTED()),
            4.0,
        );
    });
}

pub(super) fn retry_panel(ui: &mut egui::Ui, error: &str) -> bool {
    listing_feedback::retry_panel(
        contextual_panel(ui),
        ui,
        true,
        RichText::new(tr!(couldn_t_reach_anilist))
            .size(18.0)
            .strong()
            .color(TEXT()),
        error,
        |ui| {
            ui.add_space(12.0);
            secondary(ui, tr!(try_again))
        },
    )
}
