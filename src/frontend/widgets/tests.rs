use eframe::egui::{self, Stroke, pos2, vec2};

use super::controls::slider_track;
use super::*;
use crate::frontend::{ACCENT, BORDER, SURFACE, TEXT};

#[test]
fn contextual_surfaces_keep_geometry_and_follow_glass_in_both_themes() {
    for palette in [
        zanui::backend::settings::ThemePalette::default(),
        zanui::backend::settings::ThemePalette::light(),
    ] {
        let ctx = egui::Context::default();
        crate::frontend::theme::apply_palette(&ctx, &palette);
        render_widget(&ctx, 420.0, vec![], |ui| {
            let classic = contextual_panel(ui);
            let original = panel();
            assert_eq!(classic.fill, original.fill);
            assert_eq!(classic.stroke, original.stroke);
            match_background(ui);
            let glass = contextual_panel(ui);
            assert!(glass.fill.a() < 255);
            assert_eq!(glass.inner_margin, original.inner_margin);
            assert_eq!(glass.corner_radius, original.corner_radius);
            ui.label("Surface")
        });
    }
}

#[test]
fn glass_inputs_and_open_combo_use_contextual_visuals_without_leaking() {
    for palette in [
        zanui::backend::settings::ThemePalette::default(),
        zanui::backend::settings::ThemePalette::light(),
    ] {
        let ctx = egui::Context::default();
        crate::frontend::theme::apply_palette(&ctx, &palette);
        for glass in [false, true] {
            let mut text = String::from("Search");
            let mut expected_input = egui::Color32::TRANSPARENT;
            let mut expected_combo = egui::Color32::TRANSPARENT;
            let mut expected_popup = egui::Color32::TRANSPARENT;
            let mut popup_shown = false;
            let mut render = || {
                render_widget(&ctx, 420.0, vec![], |ui| {
                    ui.scope(|ui| {
                        if glass {
                            match_background(ui);
                        }
                        expected_input = ui.visuals().text_edit_bg_color.unwrap();
                        expected_combo = ui.visuals().widgets.open.weak_bg_fill;
                        expected_popup = egui::Frame::popup(ui.style()).fill;
                        let response = ui.add(egui::TextEdit::singleline(&mut text));
                        let combo = egui::ComboBox::from_id_salt("glass-test-combo")
                            .selected_text("Current")
                            .show_ui(ui, |ui| {
                                let _ = ui.selectable_label(false, "Option");
                            });
                        popup_shown = combo.inner.is_some();
                        egui::Popup::open_id(ui.ctx(), combo.response.id.with("popup"));
                        response
                    })
                    .inner
                })
            };
            render();
            render();
            let (output, response) = render();
            assert_eq!(frame(&output, response.rect).fill, expected_input);
            assert_eq!(expected_input.a() < 255, glass);
            assert_eq!(expected_combo.a() < 255, glass);
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Rect(rect) if rect.fill == expected_combo)));
            assert!(popup_shown);
            assert_eq!(expected_input.a(), if glass { 85 } else { 255 });
            assert_eq!(expected_popup.a(), 242);
            assert_eq!(
                ctx.global_style().visuals.text_edit_bg_color.unwrap().a(),
                255
            );
        }
    }
}

const LONG_LABEL: &str = "A very long title with many words that should wrap across multiple lines rather than escape the compact card or navigation control";

fn render_widget(
    ctx: &egui::Context,
    width: f32,
    events: Vec<egui::Event>,
    widget: impl FnMut(&mut egui::Ui) -> egui::Response,
) -> (egui::FullOutput, egui::Response) {
    render_widget_at(ctx, width, None, events, widget)
}

fn render_widget_at(
    ctx: &egui::Context,
    width: f32,
    time: Option<f64>,
    events: Vec<egui::Event>,
    mut widget: impl FnMut(&mut egui::Ui) -> egui::Response,
) -> (egui::FullOutput, egui::Response) {
    let mut response = None;
    let output = crate::frontend::tests::run_pass(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(width, 200.0),
            )),
            time,
            events,
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    response = Some(widget(ui));
                })
            });
        },
    );
    (output, response.expect("widget response"))
}

fn ripple(output: &egui::FullOutput) -> Option<&egui::epaint::PathShape> {
    output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Path(path) if path.closed && path.points.len() == 32 => Some(path),
        _ => None,
    })
}

#[test]
fn button_ripple_starts_on_press_and_leaves_native_click_on_release() {
    for button in [
        secondary as fn(&mut egui::Ui, &str) -> egui::Response,
        |ui, text| action(ui, Icon::Search, text, false),
        |ui, text| segmented(ui, text, true),
        |ui, text| icon_button(ui, Icon::Search, text),
        |ui, text| picker_row(ui, text, Icon::Search, false),
        |ui, text| button(ui, text),
        tertiary,
    ] {
        let ctx = egui::Context::default();
        let render = |time, events| {
            render_widget_at(&ctx, 420.0, Some(time), events, |ui| {
                button(ui, "Apply changes")
            })
        };
        let (idle, initial) = render(0.0, vec![]);
        assert!(ripple(&idle).is_none());
        let pos = initial.rect.left_top() + vec2(15.0, 10.0);
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let (hovered, _) = render(0.01, vec![egui::Event::PointerMoved(pos)]);
        let (pressed, response) = render(0.02, vec![click(true)]);
        assert!(!response.clicked());
        assert_eq!(response.rect.min, initial.rect.min);
        assert_eq!(
            pressed.platform_output.cursor_icon,
            hovered.platform_output.cursor_icon
        );
        let first = ripple(&pressed).expect("ripple immediately on press");
        assert!((first.points[0] - (pos + vec2(3.0, 0.0))).length() < 0.01);
        let (released, response) = render(0.10, vec![click(false)]);
        assert!(response.clicked());
        let expanded = ripple(&released).expect("ripple continues after release");
        assert!(expanded.points[0].x > first.points[0].x + 5.0);
        // Every point is inside the inset rounded rect, not just its bounding box.
        let inner = response.rect.shrink(8.0);
        for point in &expanded.points {
            assert!(point.distance(point.clamp(inner.min, inner.max)) <= 6.51);
        }
        assert!(ripple(&render(0.23, vec![]).0).is_none());
    }
}

#[test]
fn right_click_menu_blocks_background_scroll_until_dismissed() {
    let ctx = egui::Context::default();
    let render = |events| {
        let mut offset = 0.0;
        let mut trigger = egui::Rect::NOTHING;
        crate::frontend::tests::run_ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(420.0, 240.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                let source = background_scroll_source(ui.ctx());
                let scroll = egui::ScrollArea::vertical()
                    .scroll_source(source)
                    .show(ui, |ui| {
                        let response = ui.button("Open card");
                        trigger = response.rect;
                        context_menu(&response, |ui| {
                            ui.label("Card actions");
                        });
                        ui.allocate_space(vec2(300.0, 900.0));
                    });
                offset = scroll.state.clamped_offset().y;
            },
        );
        (trigger, offset)
    };
    let pos = render(vec![]).0.center();
    render(vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        render(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }]);
    }
    assert!(egui::Popup::is_any_open(&ctx));
    let wheel = || {
        vec![
            egui::Event::PointerMoved(pos2(200.0, 180.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -160.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    assert_eq!(render(wheel()).1, 0.0);
    assert_eq!(render(vec![]).1, 0.0);
    assert!(egui::Popup::is_any_open(&ctx));
    render(vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    assert!(!egui::Popup::is_any_open(&ctx));
    assert!(render(wheel()).1 > 0.0);
}

#[test]
fn menu_triggers_ripple_without_changing_when_the_popup_opens() {
    for draw in [
        (|ui: &mut egui::Ui, open: &mut bool| menu_button(ui, "Options", |_| *open = true).response)
            as fn(&mut egui::Ui, &mut bool) -> egui::Response,
        |ui, open| {
            egui::ComboBox::from_id_salt("test-picker")
                .selected_text("Options")
                .show_ui_with_ripple(ui, |_| *open = true)
                .response
        },
    ] {
        let ctx = egui::Context::default();
        let render = |time, events| {
            let mut open = false;
            let (output, response) =
                render_widget_at(&ctx, 420.0, Some(time), events, |ui| draw(ui, &mut open));
            (output, response, open)
        };
        let (idle, trigger, open) = render(0.0, vec![]);
        assert!(!open);
        assert!(ripple(&idle).is_none());
        let pos = trigger.rect.center();
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let (pressed, _, open) = render(0.02, vec![egui::Event::PointerMoved(pos), click(true)]);
        assert!(!open);
        assert!(ripple(&pressed).is_some());
        let (released, _, open) = render(0.06, vec![click(false)]);
        assert!(open);
        assert!(ripple(&released).is_some());
        let (settled, _, open) = render(0.25, vec![]);
        assert!(open);
        assert!(ripple(&settled).is_none());
    }
}

#[test]
fn primary_style_uses_normal_press_feedback_without_ripple() {
    for draw in [
        (|ui: &mut egui::Ui| primary(ui, "Apply changes")) as fn(&mut egui::Ui) -> egui::Response,
        |ui| action(ui, Icon::Plus, "Add to library", true),
        |ui| action_animated(ui, Icon::Search, "Search", true, true),
    ] {
        let ctx = egui::Context::default();
        let (_, initial) = render_widget(&ctx, 420.0, vec![], draw);
        let pos = initial.rect.center();
        let event = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let (pressed, response) = render_widget(
            &ctx,
            420.0,
            vec![egui::Event::PointerMoved(pos), event(true)],
            draw,
        );
        assert!(response.is_pointer_button_down_on());
        assert!(ripple(&pressed).is_none());
        let (released, response) = render_widget(&ctx, 420.0, vec![event(false)], draw);
        assert!(response.clicked());
        assert!(ripple(&released).is_none());
    }
}

#[test]
fn button_ripple_keyboard_activation_and_reduced_motion() {
    for reduced in [false, true] {
        let ctx = egui::Context::default();
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique("zanui-reduced-motion"), reduced));
        let render = |time, events| {
            render_widget_at(&ctx, 420.0, Some(time), events, |ui| {
                secondary(ui, "Apply changes")
            })
        };
        let (_, initial) = render(0.0, vec![]);
        initial.request_focus();
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let (activated, button) = render(0.02, vec![enter]);
        assert!(button.clicked());
        if reduced {
            assert!(ripple(&activated).is_none());
            let tint = button.rect.shrink(1.5);
            assert!(activated.shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::Rect(rect) if rect.rect == tint)));
            assert!(
                !render(0.04, vec![])
                    .0
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape,
                egui::Shape::Rect(rect) if rect.rect == tint))
            );
        } else {
            let path = ripple(&activated).expect("centered keyboard ripple");
            assert!((path.points[0] - (button.rect.center() + vec2(3.0, 0.0))).length() < 0.01);
        }
    }
}

fn frame(output: &egui::FullOutput, rect: egui::Rect) -> &egui::epaint::RectShape {
    output
        .shapes
        .iter()
        .rev()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(frame) if frame.rect == rect => Some(frame),
            _ => None,
        })
        .expect("control frame")
}

fn text_shape<'a>(output: &'a egui::FullOutput, label: &str) -> &'a egui::epaint::TextShape {
    output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => Some(text),
            _ => None,
        })
        .expect("label text")
}

fn key_press(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn set_reduced_motion(ctx: &egui::Context, reduced: bool) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("zanui-reduced-motion"), reduced));
}

#[test]
fn buttons_have_no_extra_tinted_outline_on_hover_or_press() {
    for close in [false, true] {
        let ctx = egui::Context::default();
        crate::frontend::configure_style(&ctx);
        set_reduced_motion(&ctx, true);
        let draw = |ui: &mut egui::Ui| {
            if close {
                tertiary(ui, "Close ×")
            } else {
                action(ui, Icon::Characters, "Meet the characters", false)
            }
        };
        let (_, idle) = render_widget(&ctx, 420.0, vec![], draw);
        let pos = idle.rect.center();
        let (hover, hovered) =
            render_widget(&ctx, 420.0, vec![egui::Event::PointerMoved(pos)], draw);
        assert!(hovered.hovered());
        let (held, pressed) = render_widget(
            &ctx,
            420.0,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            draw,
        );
        assert!(pressed.is_pointer_button_down_on());
        for (output, response) in [(hover, hovered), (held, pressed)] {
            assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Rect(rect) if rect.rect == response.rect.shrink(0.5)
            )));
        }
    }
}

#[test]
fn card_border_reacts_to_primary_press_and_tab_focus_without_moving() {
    let ctx = egui::Context::default();
    crate::frontend::configure_style(&ctx);
    set_reduced_motion(&ctx, true);
    let render = |events| {
        render_widget(&ctx, 420.0, events, |ui| {
            let (_, response) = ui.allocate_exact_size(vec2(120.0, 90.0), egui::Sense::click());
            effects::card_hover(ui, &response, 12);
            response
        })
    };
    let (_, initial) = render(vec![]);
    let rect = initial.rect;
    let pos = rect.center();
    let pointer = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let (hover, _) = render(vec![egui::Event::PointerMoved(pos)]);
    let hovered_edge = frame(&hover, rect).stroke.color;
    let (held, response) = render(vec![pointer(true)]);
    assert_eq!(response.rect, rect);
    assert!(response.is_pointer_button_down_on());
    assert!(frame(&held, rect).stroke.color.a() > hovered_edge.a());
    let (released, response) = render(vec![pointer(false)]);
    assert_eq!(response.rect, rect);
    assert_eq!(frame(&released, rect).stroke.color, hovered_edge);
    assert!(!response.has_focus());

    let (focused, response) = render(vec![egui::Event::PointerGone, key_press(egui::Key::Tab)]);
    assert_eq!(response.rect, rect);
    assert!(response.has_focus());
    let ring = frame(&focused, rect.shrink(3.0));
    assert_eq!(ring.stroke.width, 1.5);
    assert!(ring.stroke.color.a() > hovered_edge.a());
}

#[test]
fn reduced_motion_snaps_live_transitions_and_does_not_restart_when_restored() {
    let ctx = egui::Context::default();
    assert!(!effects::reduced_motion(&ctx));
    let id = egui::Id::unique("motion-test");
    render_widget(&ctx, 420.0, vec![], |ui| {
        effects::animate_bool(ui.ctx(), id, false, 0.2);
        effects::animate_value(ui.ctx(), id, 0.0, 0.2);
        ui.label("Motion")
    });
    set_reduced_motion(&ctx, true);
    for reduced in [true, false] {
        set_reduced_motion(&ctx, reduced);
        render_widget(&ctx, 420.0, vec![], |ui| {
            assert_eq!(effects::animate_bool(ui.ctx(), id, true, 0.2), 1.0);
            assert_eq!(effects::animate_value(ui.ctx(), id, 0.75, 0.2), 0.75);
            ui.label("Motion")
        });
    }
}

#[test]
fn page_transitions_handle_empty_keys_and_reduced_motion_changes() {
    let ctx = egui::Context::default();
    render_widget(&ctx, 420.0, vec![], |ui| {
        assert!(page_opacity(ui.ctx(), "") < 1.0);
        ui.label("Page")
    });
    set_reduced_motion(&ctx, true);
    render_widget(&ctx, 420.0, vec![], |ui| {
        assert_eq!(page_opacity(ui.ctx(), "another-page"), 1.0);
        ui.label("Page")
    });
    set_reduced_motion(&ctx, false);
    render_widget(&ctx, 420.0, vec![], |ui| {
        assert_eq!(page_opacity(ui.ctx(), "another-page"), 1.0);
        finish_page_transition(ui.ctx(), "restored-page");
        assert_eq!(page_opacity(ui.ctx(), "restored-page"), 1.0);
        assert!(page_opacity(ui.ctx(), "") < 1.0);
        ui.label("Page")
    });
}

#[test]
fn reduced_decorative_effects_settle_but_loading_feedback_remains_visible() {
    let ctx = egui::Context::default();
    set_reduced_motion(&ctx, true);
    let started = std::time::Instant::now();
    let mut last = None;
    for _ in 0..5 {
        last = Some(
            render_widget(&ctx, 420.0, vec![], |ui| {
                assert_eq!(page_opacity(ui.ctx(), "new-page"), 1.0);
                assert_eq!(arrival_opacity(ui, Some((started, 0)), 5), 1.0);
                let rect = egui::Rect::from_min_size(ui.cursor().min, vec2(200.0, 4.0));
                loading_shimmer(ui, rect);
                loading_bar(ui, rect);
                ui.label("Loading…")
            })
            .0,
        );
    }
    let output = last.as_ref().unwrap();
    assert!(
        !output.viewport_output[&egui::ViewportId::ROOT]
            .repaint_delay
            .is_zero()
    );
    assert!(
        output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Mesh(mesh) if !mesh.vertices.is_empty()
        )),
        "Static loading bar must remain visible"
    );

    for _ in 0..4 {
        last = Some(
            render_widget(&ctx, 420.0, vec![], |ui| {
                action_animated(ui, Icon::Plus, "Loading…", false, true)
            })
            .0,
        );
    }
    assert!(
        last.unwrap().viewport_output[&egui::ViewportId::ROOT]
            .repaint_delay
            .is_zero(),
        "Functional loading spinner must continue repainting"
    );
}

#[test]
fn arrivals_settle_and_do_not_dim_the_unchanged_prefix() {
    let ctx = egui::Context::default();
    let now = std::time::Instant::now();
    render_widget(&ctx, 420.0, vec![], |ui| {
        assert_eq!(arrival_opacity(ui, None, 0), 1.0);
        assert_eq!(arrival_opacity(ui, Some((now, 2)), 0), 1.0);
        assert!(arrival_opacity(ui, Some((now, 2)), 2) < 1.0);
        assert_eq!(
            arrival_opacity(ui, Some((now - std::time::Duration::from_secs(1), 2)), 9),
            1.0
        );
        ui.label("Arrival animation")
    });
}

#[test]
fn sliders_have_visible_tracks_round_thumbs_and_keep_native_dragging() {
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let original_fill = ctx.global_style().visuals.widgets.inactive.bg_fill;
    let mut value = 0.25_f32;
    let (output, _) = render_widget(&ctx, 420.0, vec![], |ui| {
        slider(ui, egui::Slider::new(&mut value, 0.0..=1.0))
    });
    let track = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect)
                if rect.fill == slider_track() && (rect.rect.height() - 6.0).abs() < 0.1 =>
            {
                Some(rect.rect)
            }
            _ => None,
        })
        .expect("Visible slider rail");
    assert_ne!(slider_track(), SURFACE());
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Rect(rect) if rect.fill == ACCENT() && (rect.rect.height() - 6.0).abs() < 0.1
    )));
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Circle(circle) if circle.fill == slider_track() && circle.stroke.color == ACCENT() && circle.stroke.width == 2.0
    )));
    assert_eq!(
        ctx.global_style().visuals.widgets.inactive.bg_fill,
        original_fill
    );
    let target = pos2(track.left() + track.width() * 0.8, track.center().y);
    let _ = render_widget(
        &ctx,
        420.0,
        vec![
            egui::Event::PointerMoved(target),
            egui::Event::PointerButton {
                pos: target,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
        |ui| slider(ui, egui::Slider::new(&mut value, 0.0..=1.0)),
    );
    assert!(
        value > 0.7,
        "Slider track click must update the value: {value}"
    );
}

#[test]
fn clamped_titles_wrap_and_elide_only_on_the_last_row() {
    for rows in [0, 1, 2, 3] {
        let ctx = egui::Context::default();
        let (output, _) = render_widget(&ctx, 160.0, vec![], |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            clamped_text(ui, LONG_LABEL, 14.0, TEXT(), rows)
        });
        let galley = &text_shape(&output, LONG_LABEL).galley;
        assert_eq!(galley.rows.len(), rows.max(1));
        assert!(galley.elided);
        assert_eq!(galley.rows.last().unwrap().glyphs.last().unwrap().chr, '…');
    }
    let ctx = egui::Context::default();
    let (output, _) = render_widget(&ctx, 160.0, vec![], |ui| {
        clamped_text(ui, "Short title", 14.0, TEXT(), 3)
    });
    let galley = &text_shape(&output, "Short title").galley;
    assert_eq!(galley.rows.len(), 1);
    assert!(!galley.elided);
}

#[test]
fn long_control_labels_stay_inside_compact_widths() {
    for width in [48.0, 96.0, 160.0, 240.0] {
        for is_navigation in [false, true] {
            let ctx = egui::Context::default();
            let (output, response) = render_widget(&ctx, width, vec![], |ui| {
                if is_navigation {
                    navigation(ui, Icon::Library, LONG_LABEL, true)
                } else {
                    action(ui, Icon::External, LONG_LABEL, false)
                }
            });
            assert!(response.rect.right() <= width - 8.0 + 0.01);
            let galley = &text_shape(&output, LONG_LABEL).galley;
            assert_eq!(galley.rows.len(), 1);
            assert!(galley.elided);
            for shape in &output.shapes {
                if let egui::Shape::Text(text) = &shape.shape
                    && text.galley.text() == LONG_LABEL
                {
                    assert!(response.rect.contains_rect(shape.clip_rect));
                }
            }
        }
    }
}

#[test]
fn actions_center_the_icon_and_label_as_a_group() {
    let ctx = egui::Context::default();
    let label = "Meet the characters";
    for width in [150.0, 420.0] {
        let (output, response) = render_widget(&ctx, width, vec![], |ui| {
            action(ui, Icon::Characters, label, false)
        });
        let first_circle = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Circle(circle) => Some(circle),
                _ => None,
            })
            .expect("character icon");
        let text = text_shape(&output, label);
        let icon_left = first_circle.center.x - 0.38 * 16.0;
        let text_right = text.pos.x + text.galley.size().x;
        assert!(((icon_left + text_right) * 0.5 - response.rect.center().x).abs() < 0.1);
        assert!((text.pos.y + text.galley.size().y * 0.5 - response.rect.center().y).abs() < 0.1);
    }
}

#[test]
fn actions_distinguish_idle_hover_and_keyboard_focus() {
    for emphasis in [false, true] {
        let ctx = egui::Context::default();
        let draw = |ui: &mut egui::Ui| action(ui, Icon::Plus, "Add to library", emphasis);
        let (idle, response) = render_widget(&ctx, 240.0, vec![], draw);
        let idle_frame = frame(&idle, response.rect);
        let (hovered, response) = render_widget(
            &ctx,
            240.0,
            vec![egui::Event::PointerMoved(response.rect.center())],
            draw,
        );
        assert!(response.hovered());
        assert_ne!(frame(&hovered, response.rect).fill, idle_frame.fill);
        assert!(frame(&hovered, response.rect).stroke.width > 0.0);

        ctx.memory_mut(|memory| memory.request_focus(response.id));
        let (focused, response) = render_widget(
            &ctx,
            240.0,
            vec![egui::Event::PointerMoved(pos2(230.0, 190.0))],
            draw,
        );
        assert!(response.has_focus());
        assert!(!response.hovered());
        let focused_frame = frame(&focused, response.rect);
        assert_ne!(focused_frame.fill, idle_frame.fill);
        assert_eq!(focused_frame.stroke.color, ACCENT());
        assert!(focused_frame.stroke.width > idle_frame.stroke.width);
    }
}

#[test]
fn navigation_hover_and_focus_preserve_selection() {
    for selected in [false, true] {
        let ctx = egui::Context::default();
        let draw = |ui: &mut egui::Ui| navigation(ui, Icon::Home, "Overview", selected);
        let (idle, response) = render_widget(&ctx, 160.0, vec![], draw);
        let idle_fill = frame(&idle, response.rect).fill;
        let (hovered, response) = render_widget(
            &ctx,
            160.0,
            vec![egui::Event::PointerMoved(response.rect.center())],
            draw,
        );
        assert!(response.hovered());
        if selected {
            assert_eq!(frame(&hovered, response.rect).fill, idle_fill);
        } else {
            assert_ne!(frame(&hovered, response.rect).fill, idle_fill);
        }
        ctx.memory_mut(|memory| memory.request_focus(response.id));
        let (focused, response) = render_widget(
            &ctx,
            160.0,
            vec![egui::Event::PointerMoved(pos2(150.0, 190.0))],
            draw,
        );
        assert!(response.has_focus());
        assert_eq!(frame(&focused, response.rect).stroke.color, ACCENT());
        if selected {
            assert_eq!(frame(&focused, response.rect).fill, idle_fill);
        }
        let pos = response.rect.center();
        let (pressed, response) = render_widget(
            &ctx,
            160.0,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            draw,
        );
        assert!(response.is_pointer_button_down_on());
        assert!(ripple(&pressed).is_none());
    }
}

#[test]
fn native_controls_keep_keyboard_click_and_accessible_labels() {
    for is_navigation in [false, true] {
        for key in [egui::Key::Enter, egui::Key::Space] {
            let ctx = egui::Context::default();
            let draw = |ui: &mut egui::Ui| {
                if is_navigation {
                    navigation(ui, Icon::Home, LONG_LABEL, true)
                } else {
                    action(ui, Icon::Left, LONG_LABEL, true)
                }
            };
            let (_, response) = render_widget(&ctx, 160.0, vec![], draw);
            ctx.memory_mut(|memory| memory.request_focus(response.id));
            let (output, response) = render_widget(&ctx, 160.0, vec![key_press(key)], draw);
            assert!(response.clicked());
            assert!(output.platform_output.events.iter().any(|event| {
                let info = event.widget_info();
                info.role == egui::Role::Button
                    && info.enabled
                    && info.label.as_deref() == Some(LONG_LABEL)
            }));

            let position = response.rect.center();
            let pointer_event = |pressed| egui::Event::PointerButton {
                pos: position,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let _ = render_widget(
                &ctx,
                160.0,
                vec![egui::Event::PointerMoved(position), pointer_event(true)],
                draw,
            );
            let (_, response) = render_widget(&ctx, 160.0, vec![pointer_event(false)], draw);
            assert!(response.clicked());
        }
    }
}

#[test]
fn disabled_controls_subdue_fill_and_reject_activation() {
    for is_navigation in [false, true] {
        let ctx = egui::Context::default();
        let draw = |ui: &mut egui::Ui| {
            ui.add_enabled_ui(false, |ui| {
                if is_navigation {
                    navigation(ui, Icon::Home, "Overview", true)
                } else {
                    action(ui, Icon::Heart, "Favorite", true)
                }
            })
            .inner
        };
        let (output, response) = render_widget(&ctx, 160.0, vec![], draw);
        let disabled_frame = frame(&output, response.rect);
        let alpha = ctx.global_style().visuals.disabled_alpha();
        assert_eq!(disabled_frame.fill, SURFACE().gamma_multiply(alpha));
        if is_navigation {
            assert_eq!(disabled_frame.stroke, Stroke::NONE);
        } else {
            assert_eq!(disabled_frame.stroke.color, BORDER().gamma_multiply(alpha));
        }
        assert!(!response.enabled());
        let position = response.rect.center();
        ctx.memory_mut(|memory| memory.request_focus(response.id));
        let (output, response) = render_widget(
            &ctx,
            160.0,
            vec![
                egui::Event::PointerMoved(position),
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
                key_press(egui::Key::Enter),
            ],
            draw,
        );
        assert!(!response.clicked());
        assert!(!response.hovered());
        assert_eq!(frame(&output, response.rect).fill, disabled_frame.fill);
    }
}
