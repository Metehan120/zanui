use eframe::egui::{self, Color32, FontId, RichText, Stroke, pos2, vec2};

use super::{Icon, icon};
use crate::frontend::theme::on_color;
use crate::frontend::{ACCENT, BORDER, MUTED, SURFACE, TEXT};

fn clamped_job(
    text: &str,
    size: f32,
    color: Color32,
    width: f32,
    rows: usize,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::simple(
        text.to_owned(),
        FontId::proportional(size),
        color,
        width.max(0.0),
    );
    job.wrap.max_rows = rows.max(1);
    job.wrap.break_anywhere = rows <= 1;
    job.wrap.overflow_character = Some('…');
    job
}

/// Wrap text to at most `rows` lines (at least one), eliding overflow on the last line.
pub fn clamped_text(
    ui: &mut egui::Ui,
    text: &str,
    size: f32,
    color: Color32,
    rows: usize,
) -> egui::Response {
    let job = clamped_job(text, size, color, ui.available_width(), rows);
    ui.add(egui::Label::new(job).wrap())
}

pub(in crate::frontend) fn clamped_heading(
    ui: &mut egui::Ui,
    text: &str,
    size: f32,
    rows: usize,
) -> egui::Response {
    let job = clamped_job(text, size, TEXT(), ui.available_width(), rows);
    ui.add(egui::Label::new(job).wrap().selectable(false))
}

pub(in crate::frontend) fn clamped_link(
    ui: &mut egui::Ui,
    text: &str,
    size: f32,
    rows: usize,
) -> egui::Response {
    let job = clamped_job(text, size, TEXT(), ui.available_width(), rows);
    ui.scope(|ui| {
        ui.style_mut().interaction.selectable_labels = false;
        ui.visuals_mut().hyperlink_color = TEXT();
        ui.add(egui::Link::new(job))
    })
    .inner
}

pub(super) fn slider_track() -> Color32 {
    BORDER().lerp_to_gamma(MUTED(), 0.15)
}

pub fn slider(ui: &mut egui::Ui, slider: egui::Slider<'_>) -> egui::Response {
    ui.scope(|ui| {
        ui.spacing_mut().slider_rail_height = 6.0;
        let visuals = ui.visuals_mut();
        visuals.selection.bg_fill = ACCENT();
        visuals.widgets.inactive.bg_fill = slider_track();
        visuals.widgets.inactive.fg_stroke = Stroke::new(2.0_f32, ACCENT());
        visuals.widgets.hovered.bg_fill = ACCENT();
        visuals.widgets.hovered.fg_stroke = Stroke::new(2.0_f32, on_color(ACCENT()));
        visuals.widgets.active.bg_fill = ACCENT();
        visuals.widgets.active.fg_stroke = Stroke::new(2.0_f32, on_color(ACCENT()));
        ui.add(
            slider
                .trailing_fill(true)
                .handle_shape(egui::style::HandleShape::Circle),
        )
    })
    .inner
}

pub fn icon_button(ui: &mut egui::Ui, symbol: Icon, label: &str) -> egui::Response {
    let response = ui.add_sized(
        [36.0, 36.0],
        egui::Button::new("").corner_radius(BUTTON_CORNER),
    );
    button_press_effect(ui, &response, TEXT());
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), label));
    icon(
        ui.painter(),
        egui::Rect::from_center_size(response.rect.center(), vec2(16.0, 16.0)),
        symbol,
        if response.enabled() { TEXT() } else { MUTED() },
    );
    response
        .on_hover_text(label)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn segmented(ui: &mut egui::Ui, text: &str, selected: bool) -> egui::Response {
    let selection = if ui.is_rect_visible(egui::Rect::from_min_size(
        ui.next_widget_position(),
        vec2(1.0, 34.0),
    )) {
        super::effects::animate_bool(
            ui.ctx(),
            ui.next_auto_id().with("segment-selection"),
            selected,
            0.16,
        )
    } else {
        f32::from(selected)
    };
    let response = ui.add(
        egui::Button::new(RichText::new(text).size(13.0).color(if selected {
            ACCENT()
        } else {
            MUTED()
        }))
        .selected(selected)
        .fill(
            SURFACE()
                .lerp_to_gamma(ACCENT(), 0.14)
                .gamma_multiply(selection),
        )
        .stroke(Stroke::new(
            1.0_f32,
            BORDER()
                .lerp_to_gamma(ACCENT(), 0.23)
                .gamma_multiply(selection),
        ))
        .corner_radius(BUTTON_CORNER)
        .min_size(vec2(0.0, 34.0)),
    );
    button_press_effect(ui, &response, if selected { ACCENT() } else { TEXT() });
    response
}

pub(in crate::frontend) fn card_target(
    ui: &egui::Ui,
    rect: egui::Rect,
    id: egui::Id,
    title: &str,
    radius: u8,
) -> egui::Response {
    let response = ui
        .interact(rect, id, egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), title));
    super::effects::card_hover(ui, &response, radius);
    response
}

pub fn navigation(ui: &mut egui::Ui, symbol: Icon, text: &str, selected: bool) -> egui::Response {
    let response = ui.add_sized(
        [ui.available_width().max(0.0), 39.0],
        egui::Button::new("").frame(false).selected(selected),
    );
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), text));
    let enabled = response.enabled();
    let highlighted = enabled
        && (response.hovered()
            || response.has_focus()
            || response.highlighted()
            || response.is_pointer_button_down_on());
    let visible = ui.is_rect_visible(response.rect);
    let selection = if visible && enabled {
        super::effects::animate_bool(
            ui.ctx(),
            response.id.with("navigation-selection"),
            selected,
            0.18,
        )
    } else {
        f32::from(selected)
    };
    let hover = if visible && enabled {
        super::effects::animate_bool(
            ui.ctx(),
            response.id.with("navigation-hover"),
            highlighted,
            0.12,
        )
    } else {
        0.0
    };
    let fill = if !enabled {
        if selected {
            SURFACE()
        } else {
            Color32::TRANSPARENT
        }
    } else {
        SURFACE()
            .lerp_to_gamma(ACCENT(), 0.10)
            .gamma_multiply(selection)
            .lerp_to_gamma(SURFACE().gamma_multiply(hover), (1.0 - selection) * hover)
    };
    let stroke = if enabled && response.has_focus() {
        Stroke::new(1.5_f32, ACCENT())
    } else {
        Stroke::NONE
    };
    let painter = ui.painter().with_clip_rect(response.rect);
    painter.rect(
        response.rect,
        BUTTON_CORNER,
        fill,
        stroke,
        egui::StrokeKind::Inside,
    );
    if selection > 0.0 {
        painter.rect_filled(
            egui::Rect::from_center_size(
                pos2(response.rect.left() + 1.0, response.rect.center().y),
                vec2(3.0, 18.0 * selection),
            ),
            2,
            if enabled {
                ACCENT().gamma_multiply(selection)
            } else {
                MUTED()
            },
        );
    }
    let color = if enabled && (selected || highlighted) {
        TEXT()
    } else {
        MUTED()
    };
    icon(
        &painter,
        egui::Rect::from_center_size(
            pos2(response.rect.left() + 23.0, response.rect.center().y),
            vec2(17.0, 17.0),
        ),
        symbol,
        if selected && enabled { ACCENT() } else { color },
    );
    let galley = painter.layout_job(clamped_job(
        text,
        13.0,
        color,
        response.rect.width() - 55.0,
        1,
    ));
    painter.galley(
        pos2(
            response.rect.left() + 43.0,
            response.rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        color,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

const ACTION_ICON_SIZE: f32 = 16.0;
const ACTION_ICON_GAP: f32 = 7.0;
const ACTION_SIDE_PADDING: f32 = 14.5;
const ACTION_CHROME_WIDTH: f32 = ACTION_ICON_SIZE + ACTION_ICON_GAP + 2.0 * ACTION_SIDE_PADDING;

fn action_label(
    ui: &egui::Ui,
    text: &str,
    color: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = clamped_job(text, 13.0, color, width, 1);
    job.break_on_newline = false;
    ui.painter().layout_job(job)
}

pub(in crate::frontend) fn action_width(ui: &egui::Ui, text: &str) -> f32 {
    action_label(ui, text, TEXT(), f32::INFINITY).size().x + ACTION_CHROME_WIDTH
}

pub fn action(ui: &mut egui::Ui, symbol: Icon, text: &str, emphasis: bool) -> egui::Response {
    action_animated(ui, symbol, text, emphasis, false)
}

pub fn action_animated(
    ui: &mut egui::Ui,
    symbol: Icon,
    text: &str,
    emphasis: bool,
    animated: bool,
) -> egui::Response {
    let style = if emphasis {
        ButtonStyle::primary()
    } else {
        ButtonStyle::secondary(ui)
    };
    let color = if ui.is_enabled() { style.text } else { MUTED() };
    let width = ui.available_width().max(0.0);
    let galley = action_label(ui, text, color, width - ACTION_CHROME_WIDTH);
    let size = vec2((galley.size().x + ACTION_CHROME_WIDTH).min(width), 38.0);
    // Keep native button interaction, then paint the frame using its resolved state.
    let response = ui.add_sized(size, egui::Button::new("").frame(false));
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), text));
    let enabled = response.enabled();
    let highlighted = enabled
        && (response.hovered()
            || response.has_focus()
            || response.highlighted()
            || response.is_pointer_button_down_on());
    let fill = if !enabled {
        super::panels::surface(ui)
    } else if highlighted {
        if emphasis {
            style.fill.lerp_to_gamma(TEXT(), 0.15)
        } else {
            ui.visuals().widgets.hovered.bg_fill
        }
    } else {
        style.fill
    };
    let stroke_color = if enabled && (emphasis || response.has_focus()) {
        ACCENT()
    } else if highlighted {
        ACCENT().gamma_multiply(0.55)
    } else if enabled {
        style.border
    } else {
        BORDER()
    };
    let stroke = Stroke::new(
        if enabled && response.has_focus() {
            1.5_f32
        } else {
            1.0_f32
        },
        stroke_color,
    );
    let painter = ui.painter().with_clip_rect(response.rect);
    painter.rect(
        response.rect,
        BUTTON_CORNER,
        fill,
        stroke,
        egui::StrokeKind::Inside,
    );
    style.paint_press(ui, &response);
    let center = response.rect.center();
    let content_width = ACTION_ICON_SIZE + ACTION_ICON_GAP + galley.size().x;
    let content_left = center.x - content_width * 0.5;
    let icon_rect = egui::Rect::from_min_size(
        pos2(content_left, center.y - ACTION_ICON_SIZE * 0.5),
        vec2(ACTION_ICON_SIZE, ACTION_ICON_SIZE),
    );
    if animated {
        egui::Spinner::new()
            .size(ACTION_ICON_SIZE)
            .color(color)
            .paint_at(ui, icon_rect);
    } else {
        icon(&painter, icon_rect, symbol, color);
    }
    painter.galley(
        pos2(
            icon_rect.right() + ACTION_ICON_GAP,
            center.y - galley.size().y * 0.5,
        ),
        galley,
        color,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

const BUTTON_CORNER: u8 = 8;
const BUTTON_RIPPLE_SECONDS: f64 = 0.20;

#[derive(Clone, Copy)]
struct ButtonRipple {
    button: egui::Id,
    layer: egui::LayerId,
    offset: egui::Vec2,
    started: f64,
}

pub(in crate::frontend) fn button_press_effect(
    ui: &egui::Ui,
    response: &egui::Response,
    color: Color32,
) {
    if !response.enabled() || !ui.is_visible() || !ui.is_rect_visible(response.rect) {
        return;
    }
    let rect = response.rect.shrink(1.5);
    if !rect.is_positive() {
        return;
    }
    let corner = (f32::from(BUTTON_CORNER) - 1.5).min(rect.width().min(rect.height()) * 0.5);
    let (now, primary_pressed, primary_down) = ui.input(|i| {
        (
            i.time,
            i.pointer.button_pressed(egui::PointerButton::Primary),
            i.pointer.primary_down(),
        )
    });
    let held = primary_down && response.is_pointer_button_down_on();
    let pointer_clicked = response.clicked_by(egui::PointerButton::Primary);
    let activation = if primary_pressed && (held || pointer_clicked) {
        Some(
            response
                .interact_pointer_pos()
                .unwrap_or_else(|| rect.center()),
        )
    } else if response.clicked() && !pointer_clicked {
        Some(rect.center())
    } else {
        None
    };
    let ctx = ui.ctx();
    let id = egui::Id::unique("button-press-ripple");
    if super::reduced_motion(ctx) {
        if held || activation.is_some() {
            ui.painter()
                .rect_filled(rect, corner, color.gamma_multiply(0.16));
            if !held {
                // Clear a keyboard activation or a tap completed in one frame.
                ctx.request_repaint();
            }
        }
        return;
    }

    if let Some(origin) = activation {
        // Only the latest press animates, even when users click several buttons quickly.
        ctx.data_mut(|data| {
            data.insert_temp(
                id,
                ButtonRipple {
                    button: response.id,
                    layer: response.layer_id,
                    offset: origin - response.rect.min,
                    started: now,
                },
            );
        });
    }
    let Some(ripple) = ctx.data(|data| data.get_temp::<ButtonRipple>(id)) else {
        return;
    };
    let progress = ((now - ripple.started) / BUTTON_RIPPLE_SECONDS) as f32;
    if ripple.button != response.id
        || ripple.layer != response.layer_id
        || !(0.0..1.0).contains(&progress)
    {
        return;
    }
    let inner = rect.shrink(corner);
    let origin = clamp_to_rounded_rect(response.rect.min + ripple.offset, inner, corner);
    let reach = origin
        .distance(rect.min)
        .max(origin.distance(rect.max))
        .max(origin.distance(rect.right_top()))
        .max(origin.distance(rect.left_bottom()));
    let radius = 3.0 + reach * (1.0 - (1.0 - progress).powi(2));
    let fill = color.gamma_multiply(0.27 * (1.0 - progress));
    // Project the disk's perimeter onto the rounded button so no ink spills into the corners.
    let points = (0..32)
        .map(|i| {
            let (sin, cos) = (std::f32::consts::TAU * i as f32 / 32.0).sin_cos();
            clamp_to_rounded_rect(origin + radius * vec2(cos, sin), inner, corner)
        })
        .collect();
    ui.painter()
        .add(egui::Shape::convex_polygon(points, fill, Stroke::NONE));
    ctx.request_repaint();
}

fn clamp_to_rounded_rect(pos: egui::Pos2, inner: egui::Rect, radius: f32) -> egui::Pos2 {
    let nearest = pos.clamp(inner.min, inner.max);
    let delta = pos - nearest;
    if delta.length_sq() > radius * radius {
        nearest + delta.normalized() * radius
    } else {
        pos
    }
}

pub(in crate::frontend) fn ripple_button(button: egui::Button<'_>) -> impl egui::Widget + '_ {
    move |ui: &mut egui::Ui| {
        let response = egui::Widget::ui(button, ui);
        button_press_effect(ui, &response, ui.style().interact(&response).text_color());
        response
    }
}

pub(in crate::frontend) fn button<'a>(
    ui: &mut egui::Ui,
    label: impl egui::IntoAtoms<'a>,
) -> egui::Response {
    ui.add(ripple_button(egui::Button::new(label)))
}

const CONTEXT_MENU_ID: &str = "active-right-click-menu";

fn discard_background_scroll(ctx: &egui::Context) {
    ctx.input_mut(|input| input.smooth_scroll_delta = egui::Vec2::ZERO);
}

pub(in crate::frontend) fn context_menu(
    response: &egui::Response,
    contents: impl FnOnce(&mut egui::Ui),
) {
    let popup = egui::Popup::context_menu(response);
    let id = popup.get_id();
    popup.show(|ui| {
        let ctx = ui.ctx();
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique(CONTEXT_MENU_ID), id));
        discard_background_scroll(ctx);
        contents(ui);
    });
}

pub(in crate::frontend) fn background_scroll_source(
    ctx: &egui::Context,
) -> egui::scroll_area::ScrollSource {
    use egui::scroll_area::ScrollSource;

    let id = ctx.data(|data| data.get_temp::<egui::Id>(egui::Id::unique(CONTEXT_MENU_ID)));
    if id.is_some_and(|id| egui::Popup::is_id_open(ctx, id)) {
        discard_background_scroll(ctx);
        ScrollSource::NONE
    } else {
        ScrollSource::ALL
    }
}

pub(in crate::frontend) fn menu_button<'a, R>(
    ui: &mut egui::Ui,
    label: impl egui::IntoAtoms<'a>,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let menu = ui.menu_button(label, contents);
    button_press_effect(
        ui,
        &menu.response,
        ui.style().interact(&menu.response).text_color(),
    );
    menu
}

pub(in crate::frontend) trait ComboBoxRipple {
    fn show_ui_with_ripple<R>(
        self,
        ui: &mut egui::Ui,
        contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<Option<R>>;
}

impl ComboBoxRipple for egui::ComboBox<'_> {
    fn show_ui_with_ripple<R>(
        self,
        ui: &mut egui::Ui,
        contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<Option<R>> {
        let menu = self.show_ui(ui, contents);
        button_press_effect(
            ui,
            &menu.response,
            ui.style().interact(&menu.response).text_color(),
        );
        menu
    }
}

struct ButtonStyle {
    fill: Color32,
    border: Color32,
    text: Color32,
    ripple: bool,
}

impl ButtonStyle {
    fn primary() -> Self {
        let accent = ACCENT();
        Self {
            fill: accent,
            border: accent,
            text: on_color(accent),
            ripple: false,
        }
    }

    fn secondary(ui: &egui::Ui) -> Self {
        Self {
            fill: super::panels::surface(ui),
            border: BORDER(),
            text: TEXT(),
            ripple: true,
        }
    }

    fn paint_press(&self, ui: &egui::Ui, response: &egui::Response) {
        if self.ripple {
            button_press_effect(ui, response, self.text);
        }
    }

    fn text_button(&self, ui: &mut egui::Ui, text: RichText, min_width: f32) -> egui::Response {
        let response = ui.add(
            egui::Button::new(text.color(self.text))
                .fill(self.fill)
                .stroke(Stroke::new(1.0_f32, self.border))
                .corner_radius(BUTTON_CORNER)
                .min_size(vec2(min_width, 38.0)),
        );
        self.paint_press(ui, &response);
        response
    }
}

pub(in crate::frontend) fn primary(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ButtonStyle::primary().text_button(ui, RichText::new(text).strong(), 120.0)
}

pub fn secondary(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ButtonStyle::secondary(ui).text_button(ui, RichText::new(text), 0.0)
}

pub fn tertiary(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let red = egui::Color32::from_rgb(245, 115, 115);
    let response = ui.add(
        egui::Button::new(RichText::new(text).color(red))
            .fill(super::panels::surface(ui))
            .stroke(Stroke::new(1.0_f32, red))
            .corner_radius(BUTTON_CORNER)
            .min_size(vec2(0.0, 38.0)),
    );
    button_press_effect(ui, &response, red);
    response
}
