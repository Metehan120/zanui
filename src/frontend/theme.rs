use eframe::egui::{self, Color32, FontId, Stroke, vec2};

use std::cell::Cell;
use zanui::backend::settings::{ThemeMode, ThemePalette};

thread_local! {
    // Rendering and palette changes run on the UI thread. Copying avoids borrow guards
    // in the many small drawing helpers that read these colors.
    static PALETTE: Cell<ThemePalette> = Cell::new(ThemePalette::default());
}

macro_rules! palette_accessors {
    ($($name:ident => $field:ident),+ $(,)?) => {
        $(
            #[allow(non_snake_case)]
            pub(super) fn $name() -> Color32 {
                PALETTE.with(|palette| {
                    let [r, g, b, a] = palette.get().$field;
                    Color32::from_rgba_unmultiplied(r, g, b, a)
                })
            }
        )+
    };
}

palette_accessors! {
    BACKGROUND => background,
    SIDEBAR => sidebar,
    SURFACE => surface,
    TEXT => text,
    MUTED => muted,
    ACCENT => accent,
    LOGO => logo,
    BORDER => border,
    GOLD => gold,
}

pub(super) fn alpha(color: Color32, opacity: u8) -> Color32 {
    color.gamma_multiply_u8(opacity)
}

/// Read the OS theme, never the visuals overridden by `apply_palette`.
pub(super) fn system_is_dark(ctx: &egui::Context) -> bool {
    #[cfg(target_os = "linux")]
    if let Some(theme) = super::native_theme::theme(ctx) {
        return theme == egui::Theme::Dark;
    }
    ctx.system_theme().unwrap_or(egui::Theme::Dark) == egui::Theme::Dark
}

pub(super) fn palette_for(mode: ThemeMode, ctx: &egui::Context) -> ThemePalette {
    match mode {
        ThemeMode::Light => ThemePalette::light(),
        ThemeMode::System if !system_is_dark(ctx) => ThemePalette::light(),
        ThemeMode::System | ThemeMode::Dark => ThemePalette::default(),
    }
}

fn luminance(color: Color32) -> f32 {
    let [r, g, b, _] = color.to_srgba_unmultiplied();
    let linear = |value: u8| {
        let value = f32::from(value) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

/// Choose legible text for solid semantic fills, including the independent logo.
pub(super) fn on_color(color: Color32) -> Color32 {
    if luminance(color) > 0.179 {
        Color32::from_rgb(15, 19, 24)
    } else {
        Color32::WHITE
    }
}

pub(super) fn configure_style(ctx: &egui::Context) {
    apply_palette(ctx, &ThemePalette::default());
}

/// Update both explicit application drawing colors and egui's native controls.
/// Call on the UI thread before rendering the next frame.
pub(super) fn apply_palette(ctx: &egui::Context, palette: &ThemePalette) {
    PALETTE.with(|current| current.set(*palette));
    let native_theme = if luminance(BACKGROUND()) > 0.179 {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    };
    // Egui selects separate style slots by theme preference. Pin the slot so an
    // OS change cannot replace this palette when the effective colors are unchanged.
    // System mode is resolved independently through `system_theme()` above.
    ctx.set_theme(native_theme);
    let mut style = (*ctx.global_style()).clone();
    style.visuals = match native_theme {
        egui::Theme::Light => egui::Visuals::light(),
        egui::Theme::Dark => egui::Visuals::dark(),
    };
    style.visuals.override_text_color = Some(TEXT());
    style.visuals.panel_fill = BACKGROUND();
    style.visuals.window_fill = alpha(SURFACE(), 242);
    style.visuals.extreme_bg_color = SIDEBAR();
    style.visuals.faint_bg_color = SURFACE();
    style.visuals.selection.bg_fill = SURFACE().lerp_to_gamma(ACCENT(), 0.21);
    style.visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT());
    style.animation_time = if super::widgets::reduced_motion(ctx) {
        0.0
    } else {
        0.16
    };
    style.visuals.window_corner_radius = egui::CornerRadius::same(16);
    style.visuals.window_stroke = Stroke::new(1.0_f32, alpha(TEXT(), 28));
    style.visuals.window_shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 2,
        color: Color32::from_black_alpha(64),
    };
    style.visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 1,
        color: Color32::from_black_alpha(72),
    };
    style.visuals.widgets.noninteractive.bg_fill = SURFACE();
    style.visuals.widgets.noninteractive.weak_bg_fill = SURFACE();
    style.visuals.code.bg_color = SIDEBAR();
    style.visuals.text_edit_bg_color = Some(SIDEBAR());
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER());
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, MUTED());
    for visuals in [
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
        &mut style.visuals.widgets.open,
    ] {
        visuals.corner_radius = egui::CornerRadius::same(8);
        visuals.fg_stroke = Stroke::new(1.0_f32, TEXT());
    }
    style.visuals.widgets.inactive.bg_fill = SURFACE();
    style.visuals.widgets.inactive.weak_bg_fill = SURFACE();
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER());
    style.visuals.widgets.hovered.bg_fill = SURFACE().lerp_to_gamma(ACCENT(), 0.07);
    style.visuals.widgets.hovered.weak_bg_fill = SURFACE().lerp_to_gamma(ACCENT(), 0.07);
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT().gamma_multiply(0.65));
    style.visuals.widgets.active.bg_fill = SURFACE().lerp_to_gamma(ACCENT(), 0.17);
    style.visuals.widgets.active.weak_bg_fill = SURFACE().lerp_to_gamma(ACCENT(), 0.17);
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT());
    style.visuals.widgets.open.bg_fill = SURFACE();
    style.visuals.widgets.open.weak_bg_fill = SURFACE();
    style.visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, BORDER());
    style.visuals.hyperlink_color = ACCENT();
    style.spacing.item_spacing = vec2(10.0, 8.0);
    style.spacing.button_padding = vec2(12.0, 8.0);
    style.spacing.interact_size.y = 32.0;
    style.spacing.scroll.floating = true;
    style.spacing.scroll.dormant_background_opacity = 0.0;
    style.spacing.scroll.dormant_handle_opacity = 0.0;
    style.spacing.scroll.active_background_opacity = 0.0;
    style.spacing.scroll.active_handle_opacity = 0.0;
    style.spacing.scroll.interact_background_opacity = 0.15;
    style.spacing.scroll.interact_handle_opacity = 1.0;
    style.spacing.scroll.bar_width = 6.0;
    style.spacing.scroll.floating_width = 4.0;
    style.spacing.scroll.handle_min_length = 36.0;
    style
        .text_styles
        .insert(egui::TextStyle::Body, FontId::proportional(14.0));
    style
        .text_styles
        .insert(egui::TextStyle::Button, FontId::proportional(13.0));
    style
        .text_styles
        .insert(egui::TextStyle::Heading, FontId::proportional(24.0));
    style
        .text_styles
        .insert(egui::TextStyle::Small, FontId::proportional(11.0));
    ctx.set_global_style(style);
    ctx.request_repaint();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn custom_palette() -> ThemePalette {
        ThemePalette {
            background: [220, 225, 230, 255],
            sidebar: [210, 215, 220, 255],
            surface: [240, 245, 250, 255],
            text: [20, 25, 30, 255],
            muted: [80, 85, 90, 255],
            accent: [140, 30, 170, 255],
            logo: [128, 227, 196, 255],
            border: [160, 165, 170, 255],
            gold: [180, 110, 20, 255],
        }
    }

    #[test]
    fn system_mode_uses_os_input_and_defaults_to_dark() {
        let ctx = egui::Context::default();
        assert!(system_is_dark(&ctx));
        assert_eq!(
            palette_for(ThemeMode::System, &ctx),
            ThemePalette::default()
        );
        for system in [egui::Theme::Light, egui::Theme::Dark] {
            let _ = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    system_theme: Some(system),
                    ..Default::default()
                },
                |ctx| {
                    // Deliberately override visuals to the opposite mode.
                    let opposite = if system == egui::Theme::Light {
                        ThemePalette::default()
                    } else {
                        ThemePalette::light()
                    };
                    apply_palette(ctx, &opposite);
                    assert_eq!(system_is_dark(ctx), system == egui::Theme::Dark);
                    let expected = if system == egui::Theme::Light {
                        ThemePalette::light()
                    } else {
                        ThemePalette::default()
                    };
                    assert_eq!(palette_for(ThemeMode::System, ctx), expected);
                    assert_eq!(palette_for(ThemeMode::Light, ctx), ThemePalette::light());
                    assert_eq!(palette_for(ThemeMode::Dark, ctx), ThemePalette::default());
                },
            );
        }
        configure_style(&ctx);
    }

    #[test]
    fn native_palette_survives_os_changes_without_reapplying() {
        for palette in [
            ThemePalette::default(),
            ThemePalette::light(),
            custom_palette(),
        ] {
            let ctx = egui::Context::default();
            apply_palette(&ctx, &palette);
            let theme = ctx.theme();
            let style = ctx.global_style();
            for system in [egui::Theme::Light, egui::Theme::Dark, egui::Theme::Light] {
                let _ = crate::frontend::tests::run_pass(
                    &ctx,
                    egui::RawInput {
                        system_theme: Some(system),
                        ..Default::default()
                    },
                    |ctx| {
                        assert_eq!(ctx.theme(), theme);
                        assert_eq!(ctx.global_style(), style);
                        assert_eq!(ctx.global_style().visuals.panel_fill, BACKGROUND());
                        assert_eq!(system_is_dark(ctx), system == egui::Theme::Dark);
                        let expected = if system == egui::Theme::Dark {
                            ThemePalette::default()
                        } else {
                            ThemePalette::light()
                        };
                        assert_eq!(palette_for(ThemeMode::System, ctx), expected);
                    },
                );
            }
            configure_style(&ctx);
        }
    }

    #[test]
    fn system_palette_changes_select_the_correct_native_style_slot() {
        let ctx = egui::Context::default();
        let mut effective = None;
        for system in [egui::Theme::Dark, egui::Theme::Light, egui::Theme::Dark] {
            let _ = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    system_theme: Some(system),
                    ..Default::default()
                },
                |ctx| {
                    let palette = palette_for(ThemeMode::System, ctx);
                    if effective != Some(palette) {
                        apply_palette(ctx, &palette);
                        effective = Some(palette);
                    }
                    assert_eq!(ctx.theme(), system);
                    assert_eq!(
                        ctx.global_style().visuals.dark_mode,
                        system == egui::Theme::Dark
                    );
                    assert_eq!(ctx.global_style().visuals.panel_fill, BACKGROUND());
                },
            );
        }
        configure_style(&ctx);
    }

    #[test]
    fn palette_luminance_selects_native_visuals_and_readable_semantic_text() {
        let ctx = egui::Context::default();
        for (palette, dark) in [
            (ThemePalette::light(), false),
            (ThemePalette::default(), true),
        ] {
            apply_palette(&ctx, &palette);
            assert_eq!(ctx.global_style().visuals.dark_mode, dark);
            let contrast = |a: Color32, b: Color32| {
                let a = luminance(a);
                let b = luminance(b);
                (a.max(b) + 0.05) / (a.min(b) + 0.05)
            };
            assert!(contrast(TEXT(), BACKGROUND()) >= 7.0);
            assert!(contrast(MUTED(), SURFACE()) >= 4.5);
            assert!(contrast(ACCENT(), SURFACE()) >= 4.5);
            assert!(contrast(on_color(ACCENT()), ACCENT()) >= 4.5);
            assert!(contrast(on_color(LOGO()), LOGO()) >= 4.5);
        }
        configure_style(&ctx);
    }

    #[test]
    fn light_glass_and_welcome_surfaces_keep_text_readable() {
        let ctx = egui::Context::default();
        apply_palette(&ctx, &ThemePalette::light());
        let glass = super::super::widgets::glass_panel();
        // Welcome uses a 200-alpha surface over the page background.
        for fill in [glass.fill, alpha(SURFACE(), 200)] {
            let inverse_alpha = 1.0 - f32::from(fill.a()) / 255.0;
            let composite = |foreground: u8, background: u8| {
                (f32::from(foreground) + f32::from(background) * inverse_alpha).round() as u8
            };
            let background = Color32::from_rgb(
                composite(fill.r(), BACKGROUND().r()),
                composite(fill.g(), BACKGROUND().g()),
                composite(fill.b(), BACKGROUND().b()),
            );
            for text in [TEXT(), MUTED(), ACCENT()] {
                let a = luminance(text);
                let b = luminance(background);
                assert!((a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5);
            }
        }
        configure_style(&ctx);
        let dark_glass = super::super::widgets::glass_panel();
        assert_eq!(dark_glass.fill, alpha(SURFACE(), 224));
        assert_eq!(dark_glass.shadow.color, Color32::from_black_alpha(48));
    }

    #[test]
    fn runtime_preserves_rgba_and_keeps_logo_independent() {
        let ctx = egui::Context::default();
        let mut palette = custom_palette();
        palette.accent = [20, 40, 60, 100];
        palette.logo = [80, 160, 120, 200];
        apply_palette(&ctx, &palette);
        assert_eq!(ACCENT(), Color32::from_rgba_unmultiplied(20, 40, 60, 100));
        assert_eq!(LOGO(), Color32::from_rgba_unmultiplied(80, 160, 120, 200));
        assert_eq!(alpha(LOGO(), 255), LOGO());
        assert!(alpha(LOGO(), 128).a() < LOGO().a());
        palette.accent = [200, 30, 70, 255];
        apply_palette(&ctx, &palette);
        assert_eq!(LOGO(), Color32::from_rgba_unmultiplied(80, 160, 120, 200));
        configure_style(&ctx);
    }

    #[test]
    fn applying_palette_updates_every_accessor_and_native_visuals() {
        let ctx = egui::Context::default();
        let palette = custom_palette();
        apply_palette(&ctx, &palette);
        for (actual, [r, g, b, a]) in [
            (BACKGROUND(), palette.background),
            (SIDEBAR(), palette.sidebar),
            (SURFACE(), palette.surface),
            (TEXT(), palette.text),
            (MUTED(), palette.muted),
            (ACCENT(), palette.accent),
            (LOGO(), palette.logo),
            (BORDER(), palette.border),
            (GOLD(), palette.gold),
        ] {
            assert_eq!(actual, Color32::from_rgba_unmultiplied(r, g, b, a));
        }
        let style = ctx.global_style();
        let visuals = &style.visuals;
        assert_eq!(visuals.panel_fill, BACKGROUND());
        assert_eq!(visuals.override_text_color, Some(TEXT()));
        assert_eq!(visuals.window_fill, alpha(SURFACE(), 242));
        assert_eq!(visuals.extreme_bg_color, SIDEBAR());
        assert_eq!(visuals.widgets.inactive.bg_fill, SURFACE());
        assert_eq!(visuals.widgets.inactive.bg_stroke.color, BORDER());
        assert_eq!(visuals.widgets.noninteractive.fg_stroke.color, MUTED());
        assert_eq!(visuals.hyperlink_color, ACCENT());
        assert_eq!(visuals.selection.stroke.color, ACCENT());
        assert_eq!(
            visuals.selection.bg_fill,
            SURFACE().lerp_to_gamma(ACCENT(), 0.21)
        );
        assert_eq!(
            visuals.widgets.hovered.bg_fill,
            SURFACE().lerp_to_gamma(ACCENT(), 0.07)
        );
        assert_eq!(
            visuals.widgets.active.bg_fill,
            SURFACE().lerp_to_gamma(ACCENT(), 0.17)
        );
        configure_style(&ctx);
    }

    #[test]
    fn applying_palette_copies_colors_and_replaces_previous_derived_fills() {
        let ctx = egui::Context::default();
        let mut palette = custom_palette();
        apply_palette(&ctx, &palette);
        palette.accent = [10, 120, 240, 255];
        palette.surface = [30, 40, 50, 255];

        assert_eq!(ACCENT(), Color32::from_rgb(140, 30, 170));
        assert_eq!(SURFACE(), Color32::from_rgb(240, 245, 250));

        apply_palette(&ctx, &palette);
        let style = ctx.global_style();
        assert_eq!(ACCENT(), Color32::from_rgb(10, 120, 240));
        assert_eq!(SURFACE(), Color32::from_rgb(30, 40, 50));
        assert_eq!(style.visuals.window_fill, alpha(SURFACE(), 242));
        for (visuals, blend) in [
            (&style.visuals.widgets.hovered, 0.07),
            (&style.visuals.widgets.active, 0.17),
        ] {
            let fill = SURFACE().lerp_to_gamma(ACCENT(), blend);
            assert_eq!(visuals.bg_fill, fill);
            assert_eq!(visuals.weak_bg_fill, fill);
        }
        configure_style(&ctx);
    }

    #[test]
    fn alpha_preserves_palette_color_with_requested_opacity() {
        let color = Color32::from_rgb(140, 30, 170);
        for opacity in [0, 28, 145, 242, 255] {
            assert_eq!(
                alpha(color, opacity),
                Color32::from_rgba_unmultiplied(140, 30, 170, opacity)
            );
        }
    }

    #[test]
    fn configure_style_resets_runtime_palette_and_preserves_default_base_colors() {
        let ctx = egui::Context::default();
        apply_palette(&ctx, &custom_palette());
        configure_style(&ctx);
        assert_eq!(BACKGROUND(), Color32::from_rgb(15, 19, 24));
        assert_eq!(SIDEBAR(), Color32::from_rgb(18, 23, 29));
        assert_eq!(SURFACE(), Color32::from_rgb(24, 31, 38));
        assert_eq!(TEXT(), Color32::from_rgb(233, 238, 235));
        assert_eq!(MUTED(), Color32::from_rgb(152, 168, 176));
        assert_eq!(ACCENT(), Color32::from_rgb(128, 227, 196));
        assert_eq!(BORDER(), Color32::from_rgb(38, 51, 59));
        assert_eq!(GOLD(), Color32::from_rgb(241, 194, 125));
        assert_eq!(ctx.global_style().visuals.panel_fill, BACKGROUND());
    }

    #[test]
    fn runtime_palette_is_local_to_the_rendering_thread() {
        let ctx = egui::Context::default();
        apply_palette(&ctx, &custom_palette());
        let other_background = std::thread::spawn(BACKGROUND).join().unwrap();
        assert_eq!(other_background, Color32::from_rgb(15, 19, 24));
        assert_ne!(BACKGROUND(), other_background);
        configure_style(&ctx);
    }

    #[test]
    fn application_shapes_read_the_new_palette_on_the_next_frame() {
        let ctx = egui::Context::default();
        for palette in [
            ThemePalette::default(),
            custom_palette(),
            ThemePalette::default(),
        ] {
            apply_palette(&ctx, &palette);
            let output = crate::frontend::tests::run_pass(&ctx, egui::RawInput::default(), |ctx| {
                super::super::widgets::paint_backdrop(ctx, true);
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        super::super::widgets::panel().show(ui, |ui| {
                            ui.label(egui::RichText::new("Palette text").color(TEXT()));
                            super::super::widgets::primary(ui, "Palette button");
                        });
                    });
                });
            });
            assert!(output.shapes.iter().any(|shape| matches!(
                &shape.shape,
                egui::Shape::Rect(rect) if rect.fill == SURFACE() && rect.stroke.color == BORDER()
            )));
            assert!(output.shapes.iter().any(|shape| matches!(
                &shape.shape,
                egui::Shape::Rect(rect) if rect.fill == ACCENT()
            )));
            assert!(output.shapes.iter().any(|shape| matches!(
                &shape.shape,
                egui::Shape::Text(text) if text.galley.text() == "Palette text"
                    && text.galley.job.sections.iter().all(|section| section.format.color == TEXT())
            )));
            assert!(output.shapes.iter().any(|shape| matches!(
                &shape.shape,
                egui::Shape::Mesh(mesh) if mesh.vertices.iter().any(|vertex| vertex.color == BACKGROUND())
            )));
        }
        configure_style(&ctx);
    }
}
