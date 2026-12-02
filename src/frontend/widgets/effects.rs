use eframe::egui::{self, Color32, Stroke, StrokeKind, pos2};

use crate::frontend::{ACCENT, BACKGROUND};

/// Published by the workspace; absent means Full motion.
pub(in crate::frontend) fn reduced_motion(ctx: &egui::Context) -> bool {
    ctx.data(|data| {
        data.get_temp::<bool>(egui::Id::unique("zanui-reduced-motion"))
            .unwrap_or(false)
    })
}

pub(in crate::frontend) fn animate_bool(
    ctx: &egui::Context,
    id: egui::Id,
    target: bool,
    seconds: f32,
) -> f32 {
    ctx.animate_bool_with_time(id, target, if reduced_motion(ctx) { 0.0 } else { seconds })
}

pub(super) fn animate_value(ctx: &egui::Context, id: egui::Id, target: f32, seconds: f32) -> f32 {
    ctx.animate_value_with_time(id, target, if reduced_motion(ctx) { 0.0 } else { seconds })
}

/// Paint once before sidebar/topbar content so translucent panels reveal the gradient.
pub fn paint_backdrop(ctx: &egui::Context, accent_tint: bool) {
    let rect = ctx.content_rect();
    let mesh = egui::epaint::Mesh {
        vertices: vec![
            egui::epaint::Vertex {
                pos: rect.left_top(),
                uv: egui::epaint::WHITE_UV,
                color: BACKGROUND(),
            },
            egui::epaint::Vertex {
                pos: rect.right_top(),
                uv: egui::epaint::WHITE_UV,
                color: if accent_tint {
                    BACKGROUND().lerp_to_gamma(ACCENT(), 0.09)
                } else {
                    BACKGROUND()
                },
            },
            egui::epaint::Vertex {
                pos: rect.right_bottom(),
                uv: egui::epaint::WHITE_UV,
                color: BACKGROUND().lerp_to_gamma(crate::frontend::SURFACE(), 0.45),
            },
            egui::epaint::Vertex {
                pos: rect.left_bottom(),
                uv: egui::epaint::WHITE_UV,
                color: BACKGROUND(),
            },
        ],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Default::default()
    };
    ctx.layer_painter(egui::LayerId::background())
        .add(egui::Shape::mesh(mesh));
}

pub(in crate::frontend) fn gradient(
    ui: &egui::Ui,
    rect: egui::Rect,
    top: Color32,
    bottom: Color32,
) {
    if !rect.is_positive() || !ui.is_rect_visible(rect) {
        return;
    }
    let mut mesh = egui::epaint::Mesh::default();
    for (position, color) in [
        (rect.left_top(), top),
        (rect.right_top(), top),
        (rect.right_bottom(), bottom),
        (rect.left_bottom(), bottom),
    ] {
        mesh.colored_vertex(position, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter()
        .with_clip_rect(ui.clip_rect().intersect(rect))
        .add(mesh);
}

pub fn vertical_fades<R>(ui: &egui::Ui, scroll: &egui::scroll_area::ScrollAreaOutput<R>) {
    let rect = scroll.inner_rect.intersect(ui.clip_rect());
    let height = 24.0_f32.min(rect.height() * 0.15);
    if height <= 0.0 {
        return;
    }
    let clear = Color32::TRANSPARENT;
    let offset = scroll.state.clamped_offset().y;
    let top = animate_value(
        ui.ctx(),
        scroll.id.with("edge-top"),
        (offset / height).clamp(0.0, 1.0),
        0.16,
    );
    let remaining = scroll.content_size.y - rect.height() - offset;
    let bottom = animate_value(
        ui.ctx(),
        scroll.id.with("edge-bottom"),
        (remaining / height).clamp(0.0, 1.0),
        0.16,
    );
    let edge = crate::frontend::theme::alpha(BACKGROUND(), 235);
    if top > 0.001 {
        gradient(
            ui,
            egui::Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + height)),
            edge.gamma_multiply(top),
            clear,
        );
    }
    if bottom > 0.001 {
        gradient(
            ui,
            egui::Rect::from_min_max(pos2(rect.left(), rect.bottom() - height), rect.max),
            clear,
            edge.gamma_multiply(bottom),
        );
    }
}

pub fn finish_page_transition(ctx: &egui::Context, key: impl std::hash::Hash + std::fmt::Debug) {
    let id = egui::Id::unique("page-entrance");
    ctx.data_mut(|data| data.insert_temp(id, egui::Id::unique(key)));
    ctx.animate_bool_with_time(id.with("fade"), true, 0.0);
}

pub fn page_opacity(ctx: &egui::Context, key: impl std::hash::Hash + std::fmt::Debug) -> f32 {
    let id = egui::Id::unique("page-entrance");
    let key = egui::Id::unique(key);
    let changed = ctx.data_mut(|data| {
        if data.get_temp::<egui::Id>(id) == Some(key) {
            false
        } else {
            data.insert_temp(id, key);
            true
        }
    });
    if reduced_motion(ctx) {
        ctx.animate_bool_with_time(id.with("fade"), true, 0.0);
        return 1.0;
    }
    if changed {
        ctx.animate_bool_with_time(id.with("fade"), false, 0.0);
    }
    let progress = animate_bool(ctx, id.with("fade"), true, 0.22);
    0.4 + 0.6 * smoothstep(progress)
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn arrival_opacity(
    ui: &egui::Ui,
    reveal: Option<(std::time::Instant, usize)>,
    index: usize,
) -> f32 {
    let Some((started, first)) = reveal else {
        return 1.0;
    };
    if index < first || reduced_motion(ui.ctx()) {
        return 1.0;
    }
    let delay = (index - first).min(5) as f32 * 0.025;
    let progress = (started.elapsed().as_secs_f32() - delay) / 0.22;
    if progress < 1.0 {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(16));
    }
    0.35 + 0.65 * smoothstep(progress)
}

/// Indeterminate activity, not a fabricated download percentage.
pub fn loading_bar(ui: &egui::Ui, rect: egui::Rect) {
    if !rect.is_positive() || !ui.is_rect_visible(rect) {
        return;
    }
    let reduced = reduced_motion(ui.ctx());
    let phase = if reduced {
        0.5
    } else {
        ui.input(|input| (input.time * 0.7).fract()) as f32
    };
    let width = (rect.width() * 0.22).clamp(24.0, 240.0);
    let center = rect.left() - width + phase * (rect.width() + width * 2.0);
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.rect_filled(rect, 0, ACCENT().gamma_multiply(0.08));
    let mut mesh = egui::Mesh::default();
    for (x, color) in [
        (center - width, Color32::TRANSPARENT),
        (center, ACCENT().gamma_multiply(0.8)),
        (center + width, Color32::TRANSPARENT),
    ] {
        mesh.colored_vertex(pos2(x, rect.top()), color);
        mesh.colored_vertex(pos2(x, rect.bottom()), color);
    }
    mesh.indices
        .extend_from_slice(&[0, 1, 2, 1, 3, 2, 2, 3, 4, 3, 5, 4]);
    painter.add(egui::Shape::mesh(mesh));
    if !reduced {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(16));
    }
}

pub fn loading_shimmer(ui: &egui::Ui, rect: egui::Rect) {
    if reduced_motion(ui.ctx()) || !ui.is_rect_visible(rect) {
        return;
    }
    let phase = ui.input(|input| (input.time * 0.8).fract()) as f32;
    let center = rect.top() - 50.0 + phase * (rect.height() + 100.0);
    let glow = crate::frontend::theme::alpha(crate::frontend::TEXT(), 22);
    gradient(
        ui,
        egui::Rect::from_min_max(pos2(rect.left(), center - 45.0), pos2(rect.right(), center))
            .intersect(rect),
        Color32::TRANSPARENT,
        glow,
    );
    gradient(
        ui,
        egui::Rect::from_min_max(pos2(rect.left(), center), pos2(rect.right(), center + 45.0))
            .intersect(rect),
        glow,
        Color32::TRANSPARENT,
    );
    ui.ctx().request_repaint();
}

/// Paint after a card's contents using its existing interactive response.
/// Does not allocate space or interactions; only active transitions request repaints.
pub fn card_hover(ui: &egui::Ui, response: &egui::Response, radius: u8) {
    let rect = response.rect;
    if !ui.is_enabled() || !response.enabled() || !ui.is_rect_visible(rect) {
        return;
    }

    let amount = animate_bool(
        ui.ctx(),
        response.id.with("card_hover"),
        response.hovered(),
        0.16,
    );
    let pressed =
        response.is_pointer_button_down_on() && ui.input(|input| input.pointer.primary_down());
    let focused = response.has_focus();
    if amount <= 0.0 && !pressed && !focused {
        return;
    }

    let painter = ui.painter();
    let accent = ACCENT();
    // Keep all strokes inside the card so neighboring cards and scroll clips stay clean.
    if amount > 0.0 {
        for (width, opacity) in [(6.0, 0.035), (3.0, 0.065)] {
            painter.rect_stroke(
                rect,
                radius,
                Stroke::new(width, accent.gamma_multiply(amount * opacity)),
                StrokeKind::Inside,
            );
        }
    }
    if amount > 0.0 || pressed {
        let opacity = if pressed { 0.9 } else { amount * 0.55 };
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, accent.gamma_multiply(opacity)),
            StrokeKind::Inside,
        );
    }
    if focused && rect.width() > 6.0 && rect.height() > 6.0 {
        painter.rect_stroke(
            rect.shrink(3.0),
            radius.saturating_sub(3),
            Stroke::new(1.5, accent),
            StrokeKind::Inside,
        );
    }

    let inset = (f32::from(radius) + 2.0).max(8.0);
    if amount > 0.0 && rect.width() > inset * 2.0 && rect.height() > 4.0 {
        painter.line_segment(
            [
                pos2(rect.left() + inset, rect.top() + 1.0),
                pos2(rect.right() - inset, rect.top() + 1.0),
            ],
            Stroke::new(1.0, crate::frontend::TEXT().gamma_multiply(amount * 0.2)),
        );
    }
}
