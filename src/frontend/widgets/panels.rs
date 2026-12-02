use eframe::egui::{self, Color32, FontId, RichText, Stroke, StrokeKind, pos2, vec2};

use crate::frontend::{ACCENT, BORDER, MUTED, SURFACE, TEXT, theme::SIDEBAR};

use super::icons::{Icon, icon};

pub fn panel() -> egui::Frame {
    egui::Frame::new()
        .fill(SURFACE())
        .stroke(Stroke::new(1.0_f32, BORDER()))
        .corner_radius(12)
        .inner_margin(20)
}

/// Compact control surface for browse and library toolbars, not content cards.
pub(in crate::frontend) fn toolbar_panel(ui: &egui::Ui) -> egui::Frame {
    contextual_panel(ui).inner_margin(16)
}

pub fn match_background(ui: &mut egui::Ui) {
    let visuals = ui.visuals_mut();
    let sidebar = crate::frontend::theme::SIDEBAR();
    visuals.widgets.inactive.bg_fill = crate::frontend::theme::alpha(sidebar, 85);
    visuals.widgets.inactive.weak_bg_fill = visuals.widgets.inactive.bg_fill;
    visuals.widgets.hovered.bg_fill = crate::frontend::theme::alpha(sidebar, 110);
    visuals.widgets.hovered.weak_bg_fill = visuals.widgets.hovered.bg_fill;
    visuals.widgets.active.bg_fill = crate::frontend::theme::alpha(sidebar, 135);
    visuals.widgets.active.weak_bg_fill = visuals.widgets.active.bg_fill;
    // ComboBox uses the separate open state while its menu is visible.
    visuals.widgets.open.bg_fill = visuals.widgets.active.bg_fill;
    visuals.widgets.open.weak_bg_fill = visuals.widgets.active.weak_bg_fill;
    // TextEdit prefers this explicit color over extreme_bg_color.
    visuals.text_edit_bg_color = Some(visuals.widgets.inactive.bg_fill);

    visuals.extreme_bg_color = crate::frontend::theme::alpha(sidebar, 100);
}

pub(super) fn surface(ui: &egui::Ui) -> Color32 {
    let fill = ui.visuals().widgets.inactive.bg_fill;
    if fill.a() < 255 { fill } else { SURFACE() }
}

pub fn contextual_panel(ui: &egui::Ui) -> egui::Frame {
    let fill = surface(ui);
    let frame = panel().fill(fill);
    if fill.a() < 255 {
        frame.stroke(Stroke::new(1.0, crate::frontend::theme::alpha(TEXT(), 24)))
    } else {
        frame
    }
}

/// Opt-in glass-style surface; `panel()` retains its opaque fill and geometry.
pub fn glass_panel() -> egui::Frame {
    egui::Frame::new()
        .fill(crate::frontend::theme::alpha(SURFACE(), 224))
        .stroke(Stroke::new(
            1.0_f32,
            crate::frontend::theme::alpha(TEXT(), 28),
        ))
        .shadow(egui::epaint::Shadow {
            offset: [0, 6],
            blur: 20,
            spread: 1,
            color: Color32::from_black_alpha(48),
        })
        .corner_radius(16)
        .inner_margin(20)
}

pub fn page_header(ui: &mut egui::Ui, kicker: Option<&str>, title: &str, subtitle: &str) {
    if let Some(kicker) = kicker {
        eyebrow(ui, kicker);
    }
    ui.add_space(8.0);
    ui.add(
        egui::Label::new(RichText::new(title).size(30.0).strong().color(TEXT())).selectable(false),
    );
    if !subtitle.is_empty() {
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(subtitle).color(MUTED())).selectable(false));
    }
    ui.add_space(24.0);
}

/// Measure header content without replaying actions or retaining geometry across frames.
pub(in crate::frontend) fn adaptive_cover_width(
    ui: &mut egui::Ui,
    id_salt: &str,
    bounds: std::ops::RangeInclusive<f32>,
    tolerance: f32,
    content_width: impl Fn(f32) -> f32,
    mut measure_content: impl FnMut(&mut egui::Ui),
) -> f32 {
    let (base, limit) = bounds.into_inner();
    let origin = ui.cursor().min;
    let mut cover_width = base;
    for pass in 0..8 {
        let width = content_width(cover_width);
        let mut measure = ui.new_child(
            egui::UiBuilder::new()
                .id_salt((id_salt, pass))
                .max_rect(egui::Rect::from_min_size(origin, vec2(width, 0.0)))
                .layout(egui::Layout::top_down(egui::Align::Min))
                .sizing_pass()
                .invisible(),
        );
        measure.disable();
        measure.set_width(width);
        measure_content(&mut measure);
        let next = (measure.min_rect().height() / 1.42).clamp(base, limit);
        // Grow only within this pass sequence so wrapping cannot cause oscillation.
        if next <= cover_width + tolerance {
            break;
        }
        cover_width = next;
    }
    cover_width
}

pub fn badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.1))
        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.25)))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(9, 5))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).color(color));
        });
}

pub(in crate::frontend) fn adult_badge(ui: &egui::Ui, poster: egui::Rect, is_adult: Option<bool>) {
    if is_adult != Some(true) || !ui.is_rect_visible(poster) {
        return;
    }
    let color = Color32::from_rgb(255, 153, 153);
    let galley = ui
        .painter()
        .layout_no_wrap("18+".into(), egui::FontId::proportional(12.0), color);
    let rect = egui::Rect::from_min_size(
        poster.left_top() + vec2(8.0, 8.0),
        galley.size() + vec2(14.0, 10.0),
    );
    let painter = ui
        .painter()
        .with_clip_rect(ui.clip_rect().intersect(poster));
    painter.rect_filled(rect, 5, Color32::from_black_alpha(220));
    painter.rect_stroke(
        rect,
        5,
        Stroke::new(1.0_f32, color.gamma_multiply(0.3)),
        egui::StrokeKind::Inside,
    );
    painter.galley(rect.min + vec2(7.0, 5.0), galley, color);
}

pub fn divider(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().line_segment(
        [rect.left_center(), rect.right_center()],
        Stroke::new(1.0_f32, BORDER()),
    );
}

pub fn quiet_label(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(10.0).color(MUTED()));
}

pub(in crate::frontend) fn eyebrow(ui: &mut egui::Ui, text: &str) {
    ui.add(
        egui::Label::new(
            RichText::new(text.to_uppercase())
                .size(10.0)
                .strong()
                .color(ACCENT()),
        )
        .selectable(false),
    );
}

pub(in crate::frontend) fn pill(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(SURFACE().lerp_to_gamma(ACCENT(), 0.09))
        .stroke(Stroke::new(1.0_f32, BORDER().lerp_to_gamma(ACCENT(), 0.08)))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(9, 5))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).color(ACCENT()));
        });
}

pub(in crate::frontend) fn picker_row(
    ui: &mut egui::Ui,
    label: &str,
    icon_kind: Icon,
    selected: bool,
) -> egui::Response {
    let row = ui.add_sized(
        [ui.available_width(), 34.0],
        egui::Button::new("").frame(false),
    );
    row.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, row.enabled(), selected, label)
    });
    if !ui.is_rect_visible(row.rect) {
        return row;
    }
    let rect = row.rect;
    let painter = ui.painter().with_clip_rect(rect);
    let active = selected || row.has_focus();
    if active || row.hovered() {
        painter.rect(
            rect,
            7,
            SURFACE().lerp_to_gamma(ACCENT(), if active { 0.13 } else { 0.06 }),
            if active {
                Stroke::new(1.0, ACCENT().gamma_multiply(0.58))
            } else {
                Stroke::NONE
            },
            StrokeKind::Inside,
        );
    }
    super::button_press_effect(ui, &row, TEXT());
    let icon_color = if active { ACCENT() } else { MUTED() };
    let center_y = rect.center().y;
    icon(
        &painter,
        egui::Rect::from_center_size(pos2(rect.left() + 18.0, center_y), vec2(15.0, 15.0)),
        icon_kind,
        icon_color,
    );
    if active {
        icon(
            &painter,
            egui::Rect::from_center_size(pos2(rect.right() - 15.0, center_y), vec2(12.0, 12.0)),
            Icon::Right,
            icon_color,
        );
    }
    let left = rect.left() + 34.0;
    let mut job = egui::text::LayoutJob::simple(
        label.to_owned(),
        FontId::proportional(13.0),
        TEXT(),
        (rect.right() - left - 27.0).max(1.0),
    );
    job.break_on_newline = false;
    job.wrap.max_rows = 1;
    let galley = painter.layout_job(job);
    painter.galley(pos2(left, center_y - galley.size().y * 0.5), galley, TEXT());
    row.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(in crate::frontend) fn key_hint(ui: &mut egui::Ui, key: &str, label: &str) {
    ui.horizontal(|ui| {
        egui::Frame::new()
            .fill(SIDEBAR())
            .stroke(Stroke::new(1.0, BORDER()))
            .corner_radius(4)
            .inner_margin(egui::Margin::symmetric(5, 2))
            .show(ui, |ui| {
                ui.label(RichText::new(key).size(11.0).strong().color(TEXT()))
            });
        ui.label(RichText::new(label).size(11.0).color(MUTED()));
    });
}
