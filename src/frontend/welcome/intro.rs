use crate::frontend::i18n::tr;
use std::time::Duration;

use eframe::egui::{self, Align2, FontId, Painter, Rect, RichText, Sense, Stroke, pos2, vec2};

use crate::frontend::theme::{ACCENT, BACKGROUND, BORDER, MUTED, SURFACE, TEXT};

const INTERVAL: f64 = 6.0;
const SLIDE_COUNT: usize = 5;

fn slides() -> [(&'static str, &'static str, &'static str); SLIDE_COUNT] {
    [
        (
            tr!(fast_by_design),
            tr!(less_waiting_more_watching),
            tr!(cached_pages_appear_quickly_while_fresh_data),
        ),
        (
            tr!(intro_your_library),
            tr!(keep_your_place),
            tr!(keep_your_anime_manga_and_progress_close),
        ),
        (
            tr!(flexible_by_design),
            tr!(your_space_your_rules),
            tr!(choose_your_theme_language_and_filters),
        ),
        (
            tr!(local_first),
            tr!(bring_your_list_or_start_fresh),
            tr!(connect_anilist_when_you_re_ready_or),
        ),
        (
            tr!(native_not_a_browser),
            tr!(an_app_not_a_bundled_browser),
            tr!(a_native_rust_app_without_a_bundled),
        ),
    ]
}

#[derive(Clone, Default)]
struct Playback {
    current: usize,
    previous: usize,
    direction: f32,
    changed_at: f64,
    elapsed: f64,
    paused: bool,
    held: bool,
    last_seen: Option<(u64, f64)>,
}

impl Playback {
    fn select(&mut self, index: usize, direction: f32, now: f64) {
        let index = index % SLIDE_COUNT;
        if index != self.current {
            self.previous = self.current;
            self.current = index;
            self.direction = direction;
            self.changed_at = now;
        }
        self.elapsed = 0.0;
    }

    fn tick(&mut self, frame: u64, now: f64, visible: bool, held: bool, reduced: bool) {
        let last = self.last_seen.take();
        if !visible {
            self.previous = self.current;
            return;
        }
        // Missing a UI frame means another welcome page (or a clipped parent) was
        // shown. Do not count that time or replay an old transition on returning.
        if let Some((last_frame, last_time)) = last {
            if frame == last_frame || frame == last_frame.saturating_add(1) {
                if !held && !self.held && !self.paused && !reduced {
                    self.elapsed += (now - last_time).max(0.0);
                }
            } else {
                self.previous = self.current;
            }
        }
        self.last_seen = Some((frame, now));
        self.held = held;
        if self.elapsed >= INTERVAL && !held && !self.paused && !reduced {
            self.select(self.current + 1, 1.0, now);
        }
    }

    fn progress(&self, now: f64, duration: f64) -> f32 {
        if duration <= 0.0 || self.current == self.previous {
            1.0
        } else {
            ((now - self.changed_at) / duration).clamp(0.0, 1.0) as f32
        }
    }

    fn next_tick(&self, now: f64, duration: f64, visible: bool) -> Option<Duration> {
        if !visible {
            None
        } else if self.progress(now, duration) < 1.0 {
            Some(Duration::from_millis(16))
        } else if !self.paused && !self.held && duration > 0.0 {
            Some(Duration::from_secs_f64(
                (INTERVAL - self.elapsed).clamp(0.01, 1.0 / 30.0),
            ))
        } else {
            None
        }
    }
}

/// A self-contained introduction. Call only on the introduction welcome step.
/// All moving content is painter-only; controls retain their normal UI hitboxes.
pub(super) fn show(ui: &mut egui::Ui, scale: f32) {
    let scale = if scale.is_finite() {
        scale.clamp(0.7, 1.3)
    } else {
        1.0
    };
    let id = ui.make_persistent_id("welcome-intro-slideshow");
    let mut playback = ui
        .data(|data| data.get_temp::<Playback>(id))
        .unwrap_or_default();
    let now = ui.input(|input| input.time);
    let duration = f64::from((ui.style().animation_time * 2.0).clamp(0.0, 0.45));
    let frame = ui.ctx().cumulative_frame_nr();

    ui.label(
        RichText::new(tr!(your_next_story_starts_here))
            .size(26.0 * scale)
            .strong()
            .color(TEXT()),
    );
    ui.add_space(4.0 * scale);
    ui.label(
        RichText::new(tr!(make_yourself_at_home_let_s_get))
            .size(14.0 * scale)
            .color(MUTED()),
    );
    ui.add_space(12.0 * scale);
    explanation(ui, scale, ui.available_width() < 580.0 * scale);
    ui.add_space(12.0 * scale);

    let width = ui.available_width().max(1.0);
    let compact = width < 580.0 * scale;
    let inset = 18.0 * scale;
    let copy_width = (width - inset * 2.0 - 44.0 * scale).max(1.0);
    let copy_height = copy_height(ui.painter(), copy_width, compact, scale);
    let height = (100.0 * scale).max(copy_height + 36.0 * scale + inset * 2.0);
    let (stage, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let mut command = None;
    let mut focused = false;
    let mut segments = Vec::with_capacity(SLIDE_COUNT);
    let control_y = stage.bottom() - 21.0 * scale;
    let segment_spacing = ((stage.width() - 104.0 * scale) / (SLIDE_COUNT - 1) as f32)
        .clamp(8.0 * scale, 38.0 * scale);
    for (index, (category, _, _)) in slides().iter().enumerate() {
        let hitbox = Rect::from_center_size(
            pos2(
                stage.left() + 32.0 * scale + index as f32 * segment_spacing,
                control_y,
            ),
            vec2(segment_spacing.min(36.0 * scale), 28.0 * scale),
        );
        let response = ui.interact(hitbox, id.with(("segment", index)), Sense::click());
        focused |= response.has_focus();
        let selected = index == playback.current;
        let label = tr!(show_slide_index_of_total_category; index = index + 1, total = SLIDE_COUNT, category = category);
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, &label)
        });
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(label)
            .clicked()
        {
            command = Some((index, if index < playback.current { -1.0 } else { 1.0 }));
        }
        segments.push((hitbox, index));
    }
    let pause_rect = Rect::from_center_size(
        pos2(stage.right() - 26.0 * scale, control_y),
        vec2(28.0, 28.0) * scale,
    );
    let pause = ui.interact(pause_rect, id.with("pause"), Sense::click());
    focused |= pause.has_focus();
    let pause_label = if playback.paused {
        tr!(play_slideshow)
    } else {
        tr!(pause_slideshow)
    };
    pause.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), pause_label)
    });
    let toggle = pause
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(pause_label)
        .clicked();
    let visible = ui.is_rect_visible(stage);
    playback.tick(
        frame,
        now,
        visible,
        ui.rect_contains_pointer(stage) || focused || !ui.input(|input| input.focused),
        duration == 0.0,
    );
    if toggle {
        playback.paused = !playback.paused;
    }
    if let Some((index, direction)) = command {
        playback.select(index, direction, now);
    }
    if toggle || command.is_some() {
        ui.ctx().request_repaint();
    }

    if ui.is_rect_visible(stage) {
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(stage));
        let base = BACKGROUND().lerp_to_gamma(SURFACE(), 0.25);
        painter.rect_filled(stage, 16, base);
        rounded_wash(
            &painter,
            stage.shrink(1.0),
            15.0,
            base,
            base.lerp_to_gamma(ACCENT(), 0.08),
        );
        painter.rect_stroke(
            stage.shrink(0.5),
            16,
            Stroke::new(1.0, BORDER()),
            egui::StrokeKind::Inside,
        );
        let content = Rect::from_min_max(stage.min, stage.max - vec2(0.0, 36.0 * scale));
        let content_painter = painter.with_clip_rect(painter.clip_rect().intersect(content));
        let progress = playback.progress(now, duration);
        // Smoothstep translates *only* noninteractive painted content.
        let eased = progress * progress * (3.0 - 2.0 * progress);
        if progress < 1.0 {
            paint_slide(
                &content_painter,
                content.translate(vec2(-playback.direction * eased * width, 0.0)),
                playback.previous,
                compact,
                scale,
            );
        }
        paint_slide(
            &content_painter,
            content.translate(vec2(playback.direction * (1.0 - eased) * width, 0.0)),
            playback.current,
            compact,
            scale,
        );
    }
    if visible {
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(stage));
        for (hitbox, index) in segments {
            let selected = index == playback.current;
            let emphasis = ui.ctx().animate_bool_with_time(
                id.with(("segment-emphasis", index)),
                selected,
                duration as f32,
            );
            let track = Rect::from_center_size(
                hitbox.center(),
                vec2(
                    ((14.0 + 18.0 * emphasis) * scale)
                        .min((hitbox.width() - 4.0 * scale).max(4.0 * scale)),
                    4.0 * scale,
                ),
            );
            painter.rect_filled(track, 2, TEXT().gamma_multiply(0.12));
            let amount = if selected {
                (playback.elapsed / INTERVAL).clamp(0.0, 1.0) as f32
            } else if index < playback.current {
                1.0
            } else {
                0.0
            };
            if amount > 0.0 || selected {
                let fill = Rect::from_min_size(
                    track.min,
                    vec2(
                        (track.width() * amount).max(2.0 * scale).min(track.width()),
                        track.height(),
                    ),
                );
                painter.rect_filled(
                    fill,
                    2,
                    TEXT().gamma_multiply(if selected { 0.85 } else { 0.35 }),
                );
            }
            if ui.memory(|memory| memory.has_focus(id.with(("segment", index)))) {
                painter.rect_stroke(
                    hitbox.shrink(2.0),
                    5,
                    Stroke::new(1.0, ACCENT()),
                    egui::StrokeKind::Inside,
                );
            }
        }
        let center = pause_rect.center();
        let color = MUTED();
        if playback.paused {
            painter.add(egui::Shape::convex_polygon(
                vec![
                    center + vec2(-3.0, -5.0) * scale,
                    center + vec2(5.0, 0.0) * scale,
                    center + vec2(-3.0, 5.0) * scale,
                ],
                color,
                Stroke::NONE,
            ));
        } else {
            for x in [-2.5, 2.5] {
                painter.rect_filled(
                    Rect::from_center_size(center + vec2(x, 0.0) * scale, vec2(2.0, 10.0) * scale),
                    1,
                    color,
                );
            }
        }
        if ui.memory(|memory| memory.has_focus(id.with("pause"))) {
            painter.rect_stroke(
                pause_rect.shrink(2.0),
                5,
                Stroke::new(1.0, ACCENT()),
                egui::StrokeKind::Inside,
            );
        }
    }
    if let Some(delay) = playback.next_tick(now, duration, visible) {
        ui.ctx().request_repaint_after(delay);
    }
    ui.data_mut(|data| data.insert_temp(id, playback));
}

fn explanation(ui: &mut egui::Ui, scale: f32, compact: bool) {
    let features = [
        (
            "⌕",
            tr!(intro_discover),
            tr!(find_anime_and_manga_to_explore),
        ),
        ("✓", tr!(track), tr!(keep_your_library_and_progress_close)),
        (
            "↻",
            tr!(sync_optional),
            tr!(connect_anilist_whenever_you_re_ready),
        ),
    ];
    let feature = |ui: &mut egui::Ui, (icon, heading, description): (&str, &str, &str)| {
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                vec2(24.0 * scale, 24.0 * scale),
                egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                |ui| {
                    ui.label(RichText::new(icon).size(18.0 * scale).color(ACCENT()));
                },
            );
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(heading)
                        .size(13.0 * scale)
                        .strong()
                        .color(TEXT()),
                );
                ui.label(RichText::new(description).size(12.0 * scale).color(MUTED()));
            });
        });
    };
    if compact {
        for item in features {
            feature(ui, item);
            ui.add_space(2.0 * scale);
        }
    } else {
        ui.columns(3, |columns| {
            for (column, item) in columns.iter_mut().zip(features) {
                feature(column, item);
            }
        });
    }
}

fn text(p: &Painter, rect: Rect, value: &str, size: f32, color: egui::Color32) -> f32 {
    let galley = p.layout(
        value.to_owned(),
        FontId::proportional(size),
        color,
        rect.width().max(1.0),
    );
    let height = galley.size().y;
    p.galley(rect.min, galley, color);
    height
}

// Measure every slide so navigation never changes the cover or its control hitboxes.
fn copy_height(p: &Painter, width: f32, compact: bool, scale: f32) -> f32 {
    slides()
        .iter()
        .map(|(category, title, description)| {
            [
                (category, 10.0),
                (title, if compact { 16.0 } else { 17.0 }),
                (description, 13.0),
            ]
            .into_iter()
            .map(|(value, size)| {
                p.layout(
                    (*value).to_owned(),
                    FontId::proportional(size * scale),
                    TEXT(),
                    width.max(1.0),
                )
                .size()
                .y
            })
            .sum::<f32>()
                + 6.0 * scale
        })
        .fold(0.0, f32::max)
}

// A static, rounded vertex-color wash, following the existing effects mesh pattern.
// Opaque palette blends keep decorative color away from text contrast decisions.
fn rounded_wash(p: &Painter, rect: Rect, radius: f32, base: egui::Color32, tint: egui::Color32) {
    if !rect.is_positive() || !p.clip_rect().intersects(rect) {
        return;
    }
    let radius = radius.min(rect.width() * 0.5).min(rect.height() * 0.5);
    let mut mesh = egui::epaint::Mesh::default();
    mesh.colored_vertex(rect.center(), base.lerp_to_gamma(tint, 0.5));
    for (corner, start) in [
        (
            rect.right_top() + vec2(-radius, radius),
            -std::f32::consts::FRAC_PI_2,
        ),
        (rect.right_bottom() - vec2(radius, radius), 0.0),
        (
            rect.left_bottom() + vec2(radius, -radius),
            std::f32::consts::FRAC_PI_2,
        ),
        (rect.left_top() + vec2(radius, radius), std::f32::consts::PI),
    ] {
        for step in 0..=6 {
            let angle = start + step as f32 / 6.0 * std::f32::consts::FRAC_PI_2;
            let pos = corner + vec2(angle.cos(), angle.sin()) * radius;
            let amount = ((pos.x - rect.left()) / rect.width() * 0.8
                + (pos.y - rect.top()) / rect.height() * 0.2)
                .clamp(0.0, 1.0);
            mesh.colored_vertex(pos, base.lerp_to_gamma(tint, amount));
        }
    }
    let count = mesh.vertices.len() as u32 - 1;
    for index in 1..=count {
        mesh.add_triangle(0, index, index % count + 1);
    }
    p.add(mesh);
}

fn paint_slide(p: &Painter, stage: Rect, index: usize, compact: bool, scale: f32) {
    let inset = 18.0 * scale;
    let inner = stage.shrink(inset);
    let icon_center = inner.min + vec2(14.0, 14.0) * scale;
    p.circle_filled(icon_center, 14.0 * scale, ACCENT().gamma_multiply(0.12));
    p.text(
        icon_center,
        Align2::CENTER_CENTER,
        ["✦", "✓", "◈", "↻", "⌘"][index],
        FontId::proportional(16.0 * scale),
        ACCENT(),
    );
    let copy = Rect::from_min_max(inner.min + vec2(44.0 * scale, 0.0), inner.max);
    let copy_painter = p.with_clip_rect(p.clip_rect().intersect(copy));
    let (category, title, description) = slides()[index];
    let mut y = copy.top();
    let mut line = |value: &str, size: f32, color, gap: f32| {
        y += text(
            &copy_painter,
            Rect::from_min_max(pos2(copy.left(), y), copy.max),
            value,
            size * scale,
            color,
        ) + gap * scale;
    };
    line(category, 10.0, ACCENT(), 3.0);
    line(title, if compact { 16.0 } else { 17.0 }, TEXT(), 3.0);
    line(description, 13.0, MUTED(), 0.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_clock_navigation_wrap_and_pause() {
        let mut state = Playback::default();
        state.tick(0, 10.0, true, false, false);
        state.tick(1, 15.99, true, false, false);
        assert_eq!(state.current, 0);
        state.tick(2, 16.0, true, false, false);
        assert_eq!(state.current, 1);
        state.select(SLIDE_COUNT - 1, -1.0, 17.0);
        state.select(state.current + 1, 1.0, 18.0);
        assert_eq!(state.current, 0);
        state.select((state.current + SLIDE_COUNT - 1) % SLIDE_COUNT, -1.0, 19.0);
        assert_eq!(state.current, SLIDE_COUNT - 1);
        state.paused = true;
        state.tick(3, 60.0, true, false, false);
        assert_eq!(state.current, SLIDE_COUNT - 1);
        assert_eq!(state.elapsed, 0.0);
        assert!(state.next_tick(60.0, 0.2, true).is_none());
        state.paused = false;
        state.tick(4, 61.0, true, true, false);
        state.tick(5, 90.0, true, false, false);
        assert_eq!(state.elapsed, 0.0);
        state.tick(6, 96.0, true, false, false);
        assert_eq!(state.current, 0);
    }

    #[test]
    fn hidden_time_and_reduced_motion_never_advance_or_busy_loop() {
        let mut state = Playback::default();
        state.tick(0, 0.0, true, false, false);
        state.tick(20, 200.0, true, false, false);
        assert_eq!(state.elapsed, 0.0);
        state.tick(21, 300.0, false, false, false);
        state.tick(22, 400.0, true, false, false);
        assert_eq!(state.current, 0);
        assert!(state.next_tick(400.0, 0.2, false).is_none());
        state.tick(23, 500.0, true, false, true);
        assert_eq!(state.current, 0);
        assert!(state.next_tick(500.0, 0.0, true).is_none());
        state.select(1, 1.0, 500.0);
        assert_eq!(state.progress(500.0, 0.0), 1.0);
        assert_eq!(state.progress(500.1, 0.2), 0.5);
        assert!(state.next_tick(500.1, 0.2, true).unwrap() <= Duration::from_millis(16));
        assert!(state.next_tick(501.0, 0.2, true).unwrap() <= Duration::from_millis(34));
    }

    #[test]
    fn in_cover_segments_keep_working_during_slide_motion() {
        let ctx = egui::Context::default();
        crate::frontend::theme::configure_style(&ctx);
        let mut id = egui::Id::NULL;
        let render = |time, events, id: &mut egui::Id| {
            crate::frontend::tests::run_ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    *id = ui.make_persistent_id("welcome-intro-slideshow");
                    show(ui, 1.0);
                },
            )
        };
        let stage = |output: &egui::FullOutput| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.corner_radius.nw == 16 => Some(rect.rect),
                    _ => None,
                })
                .expect("slide cover")
        };
        let click = |pos| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        let output = render(0.0, vec![], &mut id);
        let cover = stage(&output);
        let point = |index| {
            pos2(
                cover.left() + 32.0 + index as f32 * 38.0,
                cover.bottom() - 21.0,
            )
        };
        for (time, index) in [(0.01, 1), (0.02, 2), (0.03, 0)] {
            let output = render(time, click(point(index)), &mut id);
            assert_eq!(
                ctx.data(|data| data.get_temp::<Playback>(id).unwrap().current),
                index
            );
            assert_eq!(stage(&output), cover);
        }
        render(
            0.04,
            click(pos2(cover.right() - 26.0, cover.bottom() - 21.0)),
            &mut id,
        );
        assert!(ctx.data(|data| data.get_temp::<Playback>(id).unwrap().paused));
        assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if ["Pause", "Play", "‹", "›", "○", "●"].contains(&text.galley.text()))));
    }

    #[test]
    fn window_focus_and_reduced_motion_hold_playback_without_changing_the_wash() {
        for reduced in [false, true] {
            let ctx = egui::Context::default();
            crate::frontend::theme::configure_style(&ctx);
            if reduced {
                ctx.global_style_mut(|style| style.animation_time = 0.0);
            }
            let mut id = egui::Id::NULL;
            let mut previous_wash = None;
            for (time, focused) in [(0.0, true), (10.0, false), (20.0, true), (21.0, true)] {
                let output = crate::frontend::tests::run_ui(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(800.0, 700.0),
                        )),
                        time: Some(time),
                        focused,
                        ..Default::default()
                    },
                    |ui| {
                        id = ui.make_persistent_id("welcome-intro-slideshow");
                        show(ui, 1.0);
                    },
                );
                let state = ctx.data(|data| data.get_temp::<Playback>(id).unwrap());
                assert_eq!(state.current, 0);
                assert_eq!(
                    state.elapsed,
                    if !reduced && time == 21.0 { 1.0 } else { 0.0 }
                );
                if reduced || !focused {
                    assert!(
                        state
                            .next_tick(time, if reduced { 0.0 } else { 0.2 }, true)
                            .is_none()
                    );
                }
                let wash = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Mesh(mesh) => Some(
                            mesh.vertices
                                .iter()
                                .map(|v| (v.pos, v.color))
                                .collect::<Vec<_>>(),
                        ),
                        _ => None,
                    })
                    .expect("cover wash");
                if let Some(previous) = &previous_wash {
                    assert_eq!(&wash, previous, "decorative gradients must not animate");
                }
                previous_wash = Some(wash);
            }
        }
    }

    #[test]
    fn active_segment_visibly_fills_as_the_slide_timer_advances() {
        let ctx = egui::Context::default();
        crate::frontend::theme::configure_style(&ctx);
        let mut widths = Vec::new();
        for time in [0.0, 1.0, 3.0] {
            let output = crate::frontend::tests::run_ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
                    time: Some(time),
                    ..Default::default()
                },
                |ui| show(ui, 1.0),
            );
            let width = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if rect.fill == TEXT().gamma_multiply(0.85)
                            && (rect.rect.height() - 4.0).abs() < 0.1 =>
                    {
                        Some(rect.rect.width())
                    }
                    _ => None,
                })
                .expect("active timer fill");
            widths.push(width);
        }
        assert!(
            widths[0] < widths[1] && widths[1] < widths[2],
            "timer must fill smoothly: {widths:?}"
        );
    }

    #[test]
    fn compact_and_desktop_render_all_slides_in_light_dark_and_custom_without_clipped_copy() {
        use zanui::backend::settings::ThemePalette;
        let custom = ThemePalette {
            accent: [174, 113, 205, 255],
            logo: [82, 166, 153, 255],
            ..ThemePalette::default()
        };
        for palette in [ThemePalette::light(), ThemePalette::default(), custom] {
            let ctx = egui::Context::default();
            crate::frontend::theme::apply_palette(&ctx, &palette);
            for width in [240.0, 320.0, 800.0] {
                for current in 0..SLIDE_COUNT {
                    for scale in [0.85, 1.15] {
                        let mut content = Rect::NOTHING;
                        let output = crate::frontend::tests::run_ui(
                            &ctx,
                            egui::RawInput {
                                screen_rect: Some(Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    vec2(width, 700.0),
                                )),
                                time: Some(100.0),
                                ..Default::default()
                            },
                            |ui| {
                                let id = ui.make_persistent_id("welcome-intro-slideshow");
                                ui.data_mut(|data| {
                                    data.insert_temp(
                                        id,
                                        Playback {
                                            current,
                                            previous: current,
                                            paused: true,
                                            ..Default::default()
                                        },
                                    )
                                });
                                show(ui, scale);
                                content = ui.min_rect();
                            },
                        );
                        assert!(content.is_finite());
                        assert!(content.right() <= width + 0.5, "{content:?} at {width}");
                        assert!(content.height() < 850.0, "{content:?}");
                        let spotlight = output
                            .shapes
                            .iter()
                            .find_map(|shape| match &shape.shape {
                                egui::Shape::Rect(rect) if rect.corner_radius.nw == 16 => {
                                    Some(rect.rect)
                                }
                                _ => None,
                            })
                            .expect("feature spotlight");
                        assert!(
                            spotlight.height() < 220.0 * scale,
                            "oversized spotlight: {spotlight:?}"
                        );
                        let (category, title, description) = slides()[current];
                        for value in [category, title, description] {
                            let (clip, bounds) = output
                                .shapes
                                .iter()
                                .find_map(|shape| match &shape.shape {
                                    egui::Shape::Text(text) if text.galley.job.text == value => {
                                        Some((
                                            shape.clip_rect,
                                            Rect::from_min_size(text.pos, text.galley.size()),
                                        ))
                                    }
                                    _ => None,
                                })
                                .unwrap_or_else(|| panic!("missing slide copy: {value}"));
                            assert!(
                                clip.expand(0.5).contains_rect(bounds),
                                "clipped {value}: {bounds:?} outside {clip:?}, width {width}, scale {scale}"
                            );
                        }
                        let wash = output
                            .shapes
                            .iter()
                            .find_map(|shape| match &shape.shape {
                                egui::Shape::Mesh(mesh) => Some(mesh),
                                _ => None,
                            })
                            .expect("static cover gradient");
                        assert_eq!(wash.vertices.len(), 29);
                        assert_eq!(wash.indices.len(), 84);
                        let base = BACKGROUND().lerp_to_gamma(SURFACE(), 0.25);
                        assert_eq!(
                            wash.vertices[0].color,
                            base.lerp_to_gamma(base.lerp_to_gamma(ACCENT(), 0.08), 0.5)
                        );
                        assert!(wash.vertices.iter().all(|vertex| vertex.pos.is_finite()));
                    }
                }
            }
            crate::frontend::theme::apply_palette(&ctx, &ThemePalette::default());
        }
    }
}
