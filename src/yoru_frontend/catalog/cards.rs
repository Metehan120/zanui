use yoru::{
    NodeId, Ui,
    layout::StackLayout,
    raw_elements::frame::Frame,
    utils::{Color, Size, Vec2},
};
use zanui::backend::cache::AnimePage;

use super::{
    Context, format_name,
    home::{open_on_click, panel, panel_fill, space},
    kind_name, media_id, poster, title,
};
use crate::yoru_frontend::{chrome::page_inset, motion, rail_width, theme};

pub(super) const MIN_WIDTH: f32 = 162.0;
pub(super) const GAP: f32 = 16.0;
const INSET: f32 = 11.0;

pub(super) const fn height(width: f32) -> f32 {
    (width - INSET * 2.0) * 1.42 + 89.0
}

pub(super) fn initial_grid_width(window: f32) -> f32 {
    let available = (window - rail_width(window) - 2.0 * page_inset(window)).max(MIN_WIDTH);
    let columns = ((available + GAP) / (MIN_WIDTH + GAP)).floor().max(1.0);
    (available - GAP * (columns - 1.0)) / columns
}

pub(super) fn mount(
    ui: &mut Ui,
    cx: &Context,
    page: &AnimePage,
    width: Size,
    pixels: f32,
) -> NodeId {
    let cover_width = pixels - INSET * 2.0;
    let card = ui.frame(panel(width, Size::Px(height(pixels)), panel_fill(cx)).clip(true));
    if let Some(id) = media_id(page.id) {
        open_on_click(ui, card, cx, id);
    }
    let name = title(page, cx.settings.borrow().title_language);
    let mut layout = None;
    ui.child_of(card, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Fill).padding(INSET),
            |ui| {
                let art = poster(ui, cx, &page.image, cover_width, cover_width * 1.42);
                if let Some(mut art) = ui.frame_mut(art) {
                    art.geometry.width = Size::Fill;
                }
                motion::poster_hover(ui, art, &cx.settings);
                let mut score = None;
                ui.child_of(art, |ui| {
                    if page.is_adult == Some(true) {
                        badge(ui, "18+", 8.0, Color::rgb(245, 115, 115));
                    }
                    if let Some(average) = page.average_score {
                        score = Some(badge(
                            ui,
                            &format!("{:.1}", average as f32 / 10.0),
                            cover_width - 38.0,
                            theme::gold(),
                        ));
                    }
                });
                space(ui, 9.0);
                theme::text(name)
                    .max_lines(2)
                    .height(Size::Px(38.0))
                    .selectable(false)
                    .build(ui);
                let format = page.format.map_or_else(|| kind_name(page), format_name);
                let metadata = page
                    .season_year
                    .map_or_else(|| format.to_owned(), |year| format!("{format} · {year}"));
                theme::text(&metadata)
                    .font_size(11.0)
                    .color(theme::muted())
                    .selectable(false)
                    .build(ui);
                layout = Some((art, score));
            },
        );
    });
    if width == Size::Fill
        && let Some((art, score)) = layout
    {
        let mut last = pixels;
        ui.on_update(card, move |ui, id| {
            let Some(mut frame) = ui.frame_mut(id) else {
                return;
            };
            let width = frame.geometry.size.x();
            if width <= 2.0 * INSET || (last - width).abs() < 0.5 {
                return;
            }
            last = width;
            frame.geometry.height = Size::Px(height(width));
            drop(frame);
            let cover = width - 2.0 * INSET;
            if let Some(mut art) = ui.frame_mut(art) {
                art.geometry.height = Size::Px(cover * 1.42);
            }
            if let Some(score) = score
                && let Some(mut score) = ui.frame_mut(score)
            {
                score.geometry.offset = Vec2::new(cover - 38.0, 8.0);
            }
        });
    }
    card
}

fn badge(ui: &mut Ui, text: &str, x: f32, color: Color) -> NodeId {
    let mut frame = Frame::new(Size::Px(30.0), Size::Px(23.0), theme::surface())
        .at(Vec2::new(x, 8.0))
        .radius(5)
        .border(1.0, theme::border());
    frame.geometry.layer = 1;
    let node = ui.frame(frame);
    ui.child_of(node, |ui| {
        theme::text(text)
            .font_size(12.0)
            .color(color)
            .centered(true)
            .at(Vec2::new(0.0, 4.0))
            .selectable(false)
            .build(ui);
    });
    node
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_cards_keep_a_consistent_cover_ratio_at_multiple_widths() {
        for window in [960.0, 1099.0, 1100.0, 1280.0, 1920.0] {
            let width = initial_grid_width(window);
            assert!(width >= MIN_WIDTH);
            assert!(((height(width) - 89.0) / (width - 2.0 * INSET) - 1.42).abs() < 0.001);
        }
    }
}
