//! Reuse measured item layouts while skipping unfocused offscreen widgets.

use eframe::egui;
use std::sync::Arc;
use zanui::backend::library::Entry;

use super::{
    ItemAction,
    metadata::{title, valid_score},
};

#[derive(Clone)]
struct ItemLayout {
    key: egui::Id,
    style: Arc<egui::Style>,
    pixels_per_point: f32,
    size: egui::Vec2,
    focused: Option<egui::Id>,
}

pub(super) fn cached_item(
    ui: &mut egui::Ui,
    entry: &mut Entry,
    width: f32,
    mode: u8,
    draw: impl FnOnce(&mut egui::Ui, &mut Entry) -> ItemAction,
) -> ItemAction {
    let key = egui::Id::unique((
        width.to_bits(),
        mode,
        title(entry, super::super::data::title_language(ui.ctx())),
        entry.status.label_for(entry.media_kind),
        entry.progress,
        (
            entry.is_manga(),
            entry.episodes,
            entry.chapters,
            entry.volumes,
            entry.volume_progress,
        ),
        valid_score(entry.score).to_bits(),
        entry.favorite,
        entry.pending_sync(),
        entry.sync_disabled,
    ));
    let layout_id = ui.scope_id().with(("collection-item-layout", mode));
    let previous = ui.data(|data| data.get_temp::<ItemLayout>(layout_id));
    if let Some(layout) = previous.as_ref().filter(|layout| {
        layout.key == key
            && (Arc::ptr_eq(&layout.style, ui.style())
                || layout.style.as_ref() == ui.style().as_ref())
            && layout.pixels_per_point == ui.ctx().pixels_per_point()
    }) {
        let rect = egui::Rect::from_min_size(ui.next_widget_position(), layout.size);
        let focused = layout
            .focused
            .is_some_and(|id| ui.memory(|memory| memory.has_focus(id)));
        if !ui.is_rect_visible(rect) && !focused {
            ui.allocate_space(layout.size);
            return ItemAction::default();
        }
    }
    let rendered = ui.scope(|ui| draw(ui, entry));
    let focused = ui.memory(|memory| memory.focused()).filter(|id| {
        ui.ctx()
            .read_response(*id)
            .is_some_and(|response| rendered.response.rect.contains_rect(response.rect))
    });
    let layout = ItemLayout {
        key,
        style: Arc::clone(ui.style()),
        pixels_per_point: ui.ctx().pixels_per_point(),
        size: rendered.response.rect.size(),
        focused,
    };
    ui.data_mut(|data| data.insert_temp(layout_id, layout));
    rendered.inner
}
