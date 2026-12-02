use eframe::egui::{self, Color32, Rect, pos2};

/// Paint-only edge hints: never intercept card clicks or scrolling.
pub(in crate::frontend) fn horizontal_fades(
    ui: &egui::Ui,
    scroll: &egui::scroll_area::ScrollAreaOutput<()>,
) {
    // inner_rect is captured before ScrollArea's final layout. Its height can be
    // nearly zero for shelves below the initial viewport, even after scrolling
    // them into view. This horizontal-only area grows vertically to its content.
    let viewport = Rect::from_min_size(
        scroll.inner_rect.min,
        egui::vec2(scroll.inner_rect.width(), scroll.content_size.y),
    );
    let clipped = viewport.intersect(ui.clip_rect());
    if !clipped.is_positive() {
        return;
    }
    let left = (scroll.state.unclamped_offset().x + clipped.left() - viewport.left()).max(0.0);
    let right = (scroll.content_size.x - left - clipped.width()).max(0.0);
    let max_width = 80.0_f32.min(clipped.width() * 0.2);
    let painter = ui.painter().with_clip_rect(clipped);
    let background = ui.visuals().panel_fill;
    for (hidden, is_left) in [(left, true), (right, false)] {
        let amount = super::effects::animate_value(
            ui.ctx(),
            scroll.id.with(("shelf-edge", is_left)),
            (hidden / max_width.max(1.0)).clamp(0.0, 1.0),
            0.16,
        );
        if amount <= 0.001 {
            continue;
        }
        let width = max_width;
        let background = background.gamma_multiply(amount);
        let rect = if is_left {
            Rect::from_min_max(clipped.min, pos2(clipped.left() + width, clipped.bottom()))
        } else {
            Rect::from_min_max(pos2(clipped.right() - width, clipped.top()), clipped.max)
        };
        let (left_color, right_color) = if is_left {
            (background, Color32::TRANSPARENT)
        } else {
            (Color32::TRANSPARENT, background)
        };
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(rect.left_top(), left_color);
        mesh.colored_vertex(rect.right_top(), right_color);
        mesh.colored_vertex(rect.right_bottom(), right_color);
        mesh.colored_vertex(rect.left_bottom(), left_color);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(egui::Shape::mesh(mesh));
    }
}
