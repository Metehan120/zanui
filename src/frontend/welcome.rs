use crate::frontend::i18n::tr;
mod intro;

use eframe::egui::{self, RichText, vec2};

use super::{
    ACCENT, BACKGROUND, MUTED, TEXT, View, Zanui,
    widgets::{page_opacity, panel, primary, secondary},
};

const STEP_ID: &str = "welcome-current-step";
const FADE_KEYS: [&str; 3] = ["welcome-introduction", "welcome-content", "welcome-anilist"];

fn sign_in_backdrop(rect: egui::Rect) -> egui::Mesh {
    let background = BACKGROUND();
    let mut mesh = egui::Mesh::default();
    for (pos, color) in [
        (rect.left_top(), background.lerp_to_gamma(ACCENT(), 0.08)),
        (rect.right_top(), background),
        (
            rect.right_bottom(),
            background.lerp_to_gamma(super::SURFACE(), 0.3),
        ),
        (rect.left_bottom(), background),
    ] {
        mesh.colored_vertex(pos, color);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    mesh
}

fn welcome_step_header(
    ui: &mut egui::Ui,
    step: usize,
    reached: usize,
    scale: f32,
) -> Option<usize> {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Z")
                .size(22.0 * scale)
                .strong()
                .color(ACCENT()),
        );
        ui.label(
            RichText::new("zanui")
                .size(20.0 * scale)
                .strong()
                .color(TEXT()),
        );
        ui.label(RichText::new(tr!(setup)).size(13.0 * scale).color(MUTED()));
    });
    ui.add_space(10.0 * scale);
    ui.horizontal_wrapped(|ui| {
        let mut requested = None;
        for (index, label) in [tr!(welcome), tr!(preferences), "AniList"]
            .into_iter()
            .enumerate()
        {
            let active = index == step;
            let available = index <= reached;
            let color = if available { ACCENT() } else { MUTED() };
            let can_review = available && !active;
            let marker = if index < reached && !active {
                "✓".into()
            } else {
                format!("{:02}", index + 1)
            };
            let response = ui.add(
                egui::Button::new(
                    RichText::new(format!("{marker}  {label}"))
                        .size(12.0 * scale)
                        .color(color),
                )
                .sense(if can_review {
                    egui::Sense::click()
                } else {
                    egui::Sense::hover()
                })
                .fill(if active {
                    super::SURFACE().lerp_to_gamma(ACCENT(), 0.09)
                } else {
                    egui::Color32::TRANSPARENT
                })
                .stroke(egui::Stroke::new(
                    1.0,
                    if active {
                        super::theme::alpha(ACCENT(), 70)
                    } else {
                        egui::Color32::TRANSPARENT
                    },
                ))
                .corner_radius(8)
                .min_size(vec2(0.0, 30.0 * scale)),
            );
            if can_review
                && response
                    .on_hover_text(tr!(review_step; step = label.to_lowercase()))
                    .clicked()
            {
                requested = Some(index);
            }
        }
        requested
    })
    .inner
}

impl Zanui {
    pub(super) fn welcome(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let screen = ctx.content_rect().size();
        let scale = (screen.x / 1280.0).min(screen.y / 800.0).clamp(0.85, 1.15);
        let id = egui::Id::unique(STEP_ID);
        let mut step = ctx
            .data(|data| data.get_temp::<usize>(id))
            .unwrap_or(0)
            .min(2);
        let previous_step = step;
        let reached_id = egui::Id::unique("welcome-reached-step");
        let reached = ctx
            .data(|data| data.get_temp::<usize>(reached_id))
            .unwrap_or(0)
            .max(step)
            .min(2);
        let mut requested_step = None;
        let loading = self.workspace.startup_loading();
        let mut complete = false;
        let inset = if ctx.content_rect().width() < 640.0 {
            12
        } else {
            32
        };
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BACKGROUND()).inner_margin(inset))
            .show(ui, |ui| {
                if step == 2 && !loading && self.workspace.needs_sign_in() {
                    ui.painter().add(sign_in_backdrop(ctx.content_rect()));
                }
                let style = ui.style_mut();
                for font in style.text_styles.values_mut() {
                    font.size *= scale;
                }
                style.spacing.item_spacing *= scale;
                style.spacing.button_padding *= scale;
                style.spacing.interact_size *= scale;
                if loading {
                    ui.add_space((ui.available_height() * 0.5 - 26.0).max(0.0));
                    ui.vertical_centered(|ui| {
                        ui.spinner();
                        ui.add_space(12.0);
                        ui.label(RichText::new(tr!(preparing_your_space)).color(MUTED()));
                    });
                    return;
                }
                let width = ui.available_width().min(880.0 * scale);
                let height = ui.available_height().min(if step == 0 { 600.0 } else { 720.0 } * scale);
                let margin = ((if height < 440.0 { 14.0 } else { 28.0 }) * scale).round() as i8;
                ui.add_space(((ui.available_height() - height) * 0.5).max(0.0));
                ui.vertical_centered(|ui| {
                    ui.allocate_ui_with_layout(
                        vec2(width, height),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            panel()
                                .fill(if self.workspace.glass_home_page {
                                    super::theme::alpha(super::SURFACE(), 200)
                                } else {
                                    super::SURFACE()
                                })
                                .corner_radius(24)
                                .inner_margin(margin)
                                .show(ui, |ui| {
                                    ui.set_width((width - 2.0 * margin as f32 - 2.0).max(1.0));
                                    ui.set_min_height((height - 2.0 * margin as f32 - 2.0).max(1.0));
                                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                                    let top = ui.cursor().top();
                                    requested_step = welcome_step_header(ui, step, reached, scale);
                                    ui.add_space(8.0);
                                    let motion = if ui.style().animation_time > 0.0 { 0.22 } else { 0.0 };
                                    let progress = ctx.animate_value_with_time(egui::Id::unique("welcome-step-progress"), (step + 1) as f32 / 3.0, motion);
                                    ui.add(egui::ProgressBar::new(progress)
                                        .desired_height(3.0).fill(ACCENT()));
                                    ui.add_space(16.0);
                                    let header_height = ui.cursor().top() - top;
                                    let compact_language = ui.available_width() < 470.0;
                                    let footer_space = if step == 0 {
                                        if compact_language { 140.0 } else { 124.0 }
                                    } else {
                                        80.0
                                    };
                                    let body_height = (height - 2.0 * margin as f32 - 2.0 - header_height - footer_space * scale.max(1.0)).max(1.0);
                                    let opacity = if motion > 0.0 { page_opacity(&ctx, FADE_KEYS[step]) } else { 1.0 };
                                    ui.allocate_ui_with_layout(
                                        vec2(ui.available_width(), body_height),
                                        egui::Layout::top_down(egui::Align::LEFT),
                                        |ui| {
                                            egui::ScrollArea::vertical()
                                                .id_salt(("welcome-body", step))
                                                .scroll_source(egui::scroll_area::ScrollSource::ALL)
                                                .auto_shrink([false, false])
                                                .min_scrolled_height(0.0)
                                                .max_height(body_height)
                                                .show(ui, |ui| {
                                                    ui.multiply_opacity(opacity);
                                                    match step {
                                                        0 => intro::show(ui, scale),
                                                        1 => {
                                                            let was_enabled = self.workspace.enable_hentai;
                                                            self.workspace.welcome_content(ui);
                                                            if was_enabled && !self.workspace.enable_hentai {
                                                                self.disable_adult_content(ui.ctx());
                                                            }
                                                        }
                                                        _ => {
                                                            self.workspace.welcome_sign_in(ui);
                                                            ui.add_space(12.0);
                                                            ui.label(RichText::new(tr!(your_preferences_stay_on_this_device_you)).small().color(MUTED()));
                                                        }
                                                    }
                                                });
                                        },
                                    );
                                    ui.add_space(12.0);
                                    ui.separator();
                                    ui.add_space(8.0);
                                    ui.horizontal(|ui| {
                                        if step > 0 && secondary(ui, tr!(back)).clicked() {
                                            step -= 1;
                                        }
                                        if step == 0 {
                                            let footer_width = ui.available_width();
                                            let left_width = (footer_width - 120.0 - ui.spacing().item_spacing.x).max(1.0);
                                            ui.allocate_ui_with_layout(
                                                vec2(left_width, 0.0),
                                                egui::Layout::top_down(egui::Align::LEFT),
                                                |ui| {
                                                    ui.spacing_mut().item_spacing.y = 4.0;
                                                    if compact_language {
                                                        ui.label(tr!(interface_language));
                                                        self.workspace.ui_language_picker(ui);
                                                    } else {
                                                        ui.horizontal_wrapped(|ui| {
                                                            ui.label(tr!(interface_language));
                                                            self.workspace.ui_language_picker(ui);
                                                        });
                                                    }
                                                    ui.horizontal_wrapped(|ui| {
                                                        ui.label(RichText::new(tr!(step_current_of_3; current = 1)).small().color(MUTED()));
                                                        if footer_width > 500.0 {
                                                            ui.label(RichText::new(tr!(local_first_no_account_required)).small().color(MUTED()));
                                                        }
                                                    });
                                                },
                                            );
                                        } else if step < 2 {
                                            ui.label(RichText::new(tr!(step_current_of_3; current = step + 1)).small().color(MUTED()));
                                        }
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            if step < 2 {
                                                if primary(ui, tr!(text_continue)).clicked() {
                                                    step += 1;
                                                }
                                            } else {
                                                complete = self.workspace.welcome_finish_button(ui);
                                            }
                                        });
                                    });
                                });
                        },
                    );
                });
            });
        if let Some(target) = requested_step {
            step = target;
        }
        ctx.data_mut(|data| {
            data.insert_temp(id, step);
            data.insert_temp(reached_id, reached.max(step));
        });
        if step != previous_step {
            ctx.request_repaint();
        }
        if complete {
            self.workspace.finish_welcome();
            self.view = View::Home;
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn app() -> Zanui {
        Zanui::empty(Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        ))
    }

    fn render(
        app: &mut Zanui,
        ctx: &egui::Context,
        size: egui::Vec2,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        crate::frontend::tests::run_ui(
            ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ui| app.welcome(ui),
        )
    }

    fn position(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == label => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
    }

    fn click(app: &mut Zanui, ctx: &egui::Context, size: egui::Vec2, label: &str) {
        let output = render(app, ctx, size, vec![]);
        let pointer = position(&output, label).unwrap_or_else(|| panic!("Missing {label}"));
        for pressed in [true, false] {
            render(
                app,
                ctx,
                size,
                vec![
                    egui::Event::PointerMoved(pointer),
                    egui::Event::PointerButton {
                        pos: pointer,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    }

    #[test]
    fn sign_in_backdrop_uses_current_palette_and_stays_subtle() {
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0));
        for palette in [
            zanui::backend::settings::ThemePalette::default(),
            zanui::backend::settings::ThemePalette::light(),
            zanui::backend::settings::ThemePalette {
                background: [32, 20, 45, 255],
                accent: [220, 100, 180, 255],
                surface: [60, 35, 70, 255],
                ..Default::default()
            },
        ] {
            super::super::theme::apply_palette(&ctx, &palette);
            let mesh = sign_in_backdrop(rect);
            assert_eq!(mesh.vertices.len(), 4);
            assert_eq!(
                mesh.vertices[0].color,
                BACKGROUND().lerp_to_gamma(ACCENT(), 0.08)
            );
            assert_eq!(mesh.vertices[1].color, BACKGROUND());
            assert_eq!(
                mesh.vertices[2].color,
                BACKGROUND().lerp_to_gamma(crate::frontend::SURFACE(), 0.3)
            );
            assert_eq!(mesh.vertices[3].color, BACKGROUND());
        }
        super::super::theme::apply_palette(&ctx, &Default::default());
    }

    #[test]
    fn welcome_shows_the_full_slideshow_and_continue_button() {
        for size in [
            vec2(960.0, 700.0),
            vec2(1044.0, 640.0),
            vec2(1600.0, 1000.0),
        ] {
            let mut app = app();
            let ctx = egui::Context::default();
            super::super::configure_style(&ctx);
            ctx.global_style_mut(|style| style.animation_time = 0.0);
            let output = render(&mut app, &ctx, size, vec![]);
            let visible_track = output.shapes.iter().any(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == TEXT().gamma_multiply(0.12) => {
                    shape.clip_rect.contains_rect(rect.rect)
                }
                _ => false,
            });
            assert!(visible_track, "slideshow controls are clipped at {size:?}");
            let button = position(&output, "Continue").expect("Continue button");
            assert!(egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains(button));
        }
    }

    #[test]
    fn welcome_three_steps_preserve_preferences_and_skip_goes_home_without_network() {
        let mut app = app();
        app.view = View::Discover;
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        let size = vec2(1000.0, 1000.0);
        let output = render(&mut app, &ctx, size, vec![]);
        assert!(position(&output, "Your next story starts here").is_some());
        assert!(position(&output, "Title language").is_none());
        assert!(position(&output, "Connect to AniList").is_none());
        click(&mut app, &ctx, size, "Continue");
        let output = render(&mut app, &ctx, size, vec![]);
        assert!(position(&output, "Title language").is_some());
        assert!(position(&output, "Make ZanUI yours").is_some());
        assert!(position(&output, "System").is_some());
        click(&mut app, &ctx, size, "System");
        click(&mut app, &ctx, size, "Light");
        assert!(!ctx.global_style().visuals.dark_mode);
        assert!(
            position(
                &output,
                "Show Hentai category and adult-content filters (18+)"
            )
            .is_some()
        );
        assert!(!app.workspace.enable_hentai);
        app.workspace.title_language = zanui::backend::settings::TitleLanguage::English;
        click(&mut app, &ctx, size, "Back");
        click(&mut app, &ctx, size, "Continue");
        assert!(
            !ctx.global_style().visuals.dark_mode,
            "theme choice survives step navigation"
        );
        assert_eq!(
            app.workspace.title_language,
            zanui::backend::settings::TitleLanguage::English
        );
        click(&mut app, &ctx, size, "Continue");
        let output = render(&mut app, &ctx, size, vec![]);
        assert!(position(&output, "Connect to AniList").is_some());
        assert!(position(&output, "Access token or redirect URL").is_some());
        assert!(position(&output, "Continue").is_none());
        assert_eq!(app.view, View::Discover);
        assert_eq!(app.runtime.metrics().num_alive_tasks(), 0);
        click(&mut app, &ctx, size, "Continue locally");
        assert_eq!(app.view, View::Home);
        assert_eq!(app.runtime.metrics().num_alive_tasks(), 0);
        super::super::configure_style(&ctx);
    }

    #[test]
    fn completed_steps_can_be_reviewed_without_resetting_preferences() {
        let mut app = app();
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        let size = vec2(1100.0, 1000.0);
        click(&mut app, &ctx, size, "Continue");
        click(&mut app, &ctx, size, "System");
        click(&mut app, &ctx, size, "Light");
        app.workspace.title_language = zanui::backend::settings::TitleLanguage::English;
        click(&mut app, &ctx, size, "Continue");
        click(&mut app, &ctx, size, "✓  Preferences");
        let output = render(&mut app, &ctx, size, vec![]);
        assert!(position(&output, "Make ZanUI yours").is_some());
        assert_eq!(
            app.workspace.title_language,
            zanui::backend::settings::TitleLanguage::English
        );
        assert!(!ctx.global_style().visuals.dark_mode);
        click(&mut app, &ctx, size, "✓  Welcome");
        let output = render(&mut app, &ctx, size, vec![]);
        assert!(position(&output, "Your next story starts here").is_some());
        assert_eq!(app.runtime.metrics().num_alive_tasks(), 0);
        super::super::configure_style(&ctx);
    }

    #[test]
    fn glass_background_controls_preserve_choices_when_glass_is_disabled() {
        let mut app = app();
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        let size = vec2(1400.0, 1200.0);
        click(&mut app, &ctx, size, "Continue");
        let output = render(&mut app, &ctx, size, vec![]);
        let pointer = position(&output, "Page appearance").unwrap();
        render(
            &mut app,
            &ctx,
            size,
            vec![
                egui::Event::PointerMoved(pointer),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0.0, -300.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let banner = "Use spotlight banner for Home background";
        let tint = "Show glass background accent tint";
        click(&mut app, &ctx, size, banner);
        click(&mut app, &ctx, size, tint);
        assert!(app.workspace.use_spotlight_banner_for_home_background);
        assert!(!app.workspace.show_glass_background_accent_tint);
        click(&mut app, &ctx, size, "Glass pages");
        click(&mut app, &ctx, size, banner);
        click(&mut app, &ctx, size, tint);
        assert!(app.workspace.use_spotlight_banner_for_home_background);
        assert!(!app.workspace.show_glass_background_accent_tint);
        click(&mut app, &ctx, size, "Glass pages");
        click(&mut app, &ctx, size, "Continue");
        click(&mut app, &ctx, size, "Back");
        assert!(app.workspace.use_spotlight_banner_for_home_background);
        assert!(!app.workspace.show_glass_background_accent_tint);
    }

    #[test]
    fn welcome_surface_follows_the_glass_preference() {
        let mut app = app();
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        for glass in [false, true] {
            app.workspace.glass_home_page = glass;
            let output = render(&mut app, &ctx, vec2(1600.0, 1100.0), vec![]);
            let fill = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.corner_radius.nw == 24 => Some(rect.fill),
                    _ => None,
                })
                .expect("welcome surface");
            assert_eq!(fill.a(), if glass { 200 } else { 255 });
        }
    }

    #[test]
    fn welcome_steps_are_inset_and_centered_with_scrollable_compact_content() {
        let mut app = app();
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        for size in [
            vec2(1600.0, 1100.0),
            vec2(900.0, 1400.0),
            vec2(640.0, 360.0),
            vec2(320.0, 640.0),
        ] {
            for step in 0usize..3 {
                ctx.data_mut(|data| data.insert_temp(egui::Id::unique(STEP_ID), step));
                let output = render(&mut app, &ctx, size, vec![]);
                let card = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Rect(rect)
                            if rect.corner_radius.nw == 24 && rect.rect.width() > 200.0 =>
                        {
                            Some(rect.rect)
                        }
                        _ => None,
                    })
                    .expect("welcome panel");
                assert!(
                    card.left() >= 12.0 && card.top() >= 12.0,
                    "welcome needs space around its edges: {card:?}"
                );
                assert!(
                    card.center()
                        .distance(egui::pos2(size.x * 0.5, size.y * 0.5))
                        < 2.0,
                    "welcome must stay centered at {size:?}, step {step}: {card:?}; language {:?}, Continue {:?}",
                    position(&output, "Interface language"),
                    position(&output, "Continue")
                );
                assert!(
                    card.width()
                        <= 1100.0 * (size.x / 1280.0).min(size.y / 800.0).clamp(0.85, 1.15) + 1.0
                        && card.height()
                            <= 780.0 * (size.x / 1280.0).min(size.y / 800.0).clamp(0.85, 1.15)
                                + 1.0,
                    "welcome must not become oversized: {card:?}"
                );
                assert!(card.top() >= 0.0 && card.bottom() <= size.y);
                let footer = position(&output, if step < 2 { "Continue" } else { "Back" })
                    .expect("fixed navigation");
                assert!(footer.y < size.y && footer.y > 0.0);
                if step == 0 {
                    let language =
                        position(&output, "Interface language").expect("footer language label");
                    let picker = position(&output, "English").expect("footer language picker");
                    assert!(card.contains(language) && card.contains(picker));
                    assert!(language.x < footer.x && picker.x < footer.x);
                    assert!((picker.y - footer.y).abs() < 36.0);
                }
                if step == 2 {
                    let finish =
                        position(&output, "Continue locally").expect("fixed local continuation");
                    assert!(
                        card.contains(finish),
                        "Continue locally must remain inside the setup card: {finish:?} {card:?}"
                    );
                }
                if size.y < 400.0 {
                    assert!(
                        output
                            .shapes
                            .iter()
                            .any(|shape| shape.clip_rect.height() < 180.0
                                && matches!(&shape.shape, egui::Shape::Text(_))),
                        "scrolling body is clipped"
                    );
                }
            }
        }
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique(STEP_ID), usize::MAX));
        render(&mut app, &ctx, vec2(640.0, 360.0), vec![]);
        assert_eq!(
            ctx.data(|data| data.get_temp::<usize>(egui::Id::unique(STEP_ID))),
            Some(2)
        );
    }
}
