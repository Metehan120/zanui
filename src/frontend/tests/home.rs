use super::*;
use crate::frontend::home::{SLIDE_INTERVAL, SLIDE_TRANSITION_SECONDS, SlideVisual, Slideshow};

#[test]
fn spotlight_slideshow_caps_the_feed_at_five_and_wraps_on_the_interval() {
    assert_eq!(SLIDE_INTERVAL, Duration::from_secs(8));
    let now = Instant::now();
    let mut slideshow = Slideshow::default();
    slideshow.sync(&[11, 22, 33, 44, 55, 66, 77], now);
    assert_eq!(slideshow.len(), 5);
    assert_eq!(slideshow.index(), 0);

    for step in 1..=6 {
        let deadline = now + SLIDE_INTERVAL * step;
        assert!(!slideshow.advance(deadline - Duration::from_millis(1), true, false));
        assert!(slideshow.advance(deadline, true, false));
        assert_eq!(slideshow.index(), step as usize % 5);
        assert!(!slideshow.advance(deadline, true, false));
    }
}

#[test]
fn spotlight_slideshow_sync_preserves_selection_and_countdown_for_the_same_top_five() {
    let now = Instant::now();
    let mut slideshow = Slideshow::default();
    slideshow.sync(&[11, 22, 33, 44, 55, 66], now);
    slideshow.select(3, now);

    slideshow.sync(&[11, 22, 33, 44, 55, 66], now + SLIDE_INTERVAL / 2);
    assert_eq!(slideshow.index(), 3);
    // Items outside the slideshow do not change its identity or restart its timer.
    slideshow.sync(&[11, 22, 33, 44, 55, 77, 88], now + SLIDE_INTERVAL / 2);
    assert_eq!(slideshow.len(), 5);
    assert_eq!(slideshow.index(), 3);
    assert!(slideshow.advance(now + SLIDE_INTERVAL, true, false));
    assert_eq!(slideshow.index(), 4);
}

#[test]
fn spotlight_slideshow_changed_ids_reset_selection_and_countdown() {
    let now = Instant::now();
    for changed in [vec![11, 22, 99], vec![22, 11, 33], vec![11, 22]] {
        let mut slideshow = Slideshow::default();
        slideshow.sync(&[11, 22, 33], now);
        slideshow.select(1, now);
        let changed_at = now + SLIDE_INTERVAL / 2;
        slideshow.sync(&changed, changed_at);
        assert_eq!(slideshow.len(), changed.len());
        assert_eq!(slideshow.index(), 0, "Changed IDs: {changed:?}");
        assert!(!slideshow.advance(now + SLIDE_INTERVAL, true, false));
        assert!(slideshow.advance(changed_at + SLIDE_INTERVAL, true, false));
        assert_eq!(slideshow.index(), 1);
    }
}

#[test]
fn spotlight_slideshow_empty_and_single_item_feeds_never_autoplay() {
    let now = Instant::now();
    let mut slideshow = Slideshow::default();
    assert_eq!(slideshow.len(), 0);
    assert_eq!(slideshow.index(), 0);
    assert!(!slideshow.advance(now + SLIDE_INTERVAL * 10, true, false));

    slideshow.sync(&[11, 22, 33], now);
    slideshow.select(2, now);
    for ids in [&[11][..], &[][..]] {
        slideshow.sync(ids, now);
        assert_eq!(slideshow.len(), ids.len());
        assert_eq!(slideshow.index(), 0);
        assert!(!slideshow.advance(now + SLIDE_INTERVAL * 10, true, false));
        assert_eq!(slideshow.index(), 0);
    }
}

#[test]
fn spotlight_slideshow_reduced_motion_disables_automatic_advancement() {
    let now = Instant::now();
    let mut slideshow = Slideshow::default();
    slideshow.sync(&[11, 22, 33], now);
    slideshow.select(1, now);
    for elapsed in [SLIDE_INTERVAL, SLIDE_INTERVAL * 2, SLIDE_INTERVAL * 10] {
        assert!(!slideshow.advance(now + elapsed, false, false));
        assert_eq!(slideshow.index(), 1);
    }
    // Reduced motion disables autoplay, not explicit selection.
    slideshow.select(2, now + SLIDE_INTERVAL * 10);
    assert_eq!(slideshow.index(), 2);
}

#[test]
fn spotlight_slideshow_pausing_restarts_a_full_countdown() {
    let now = Instant::now();
    let mut slideshow = Slideshow::default();
    slideshow.sync(&[11, 22, 33], now);
    slideshow.select(1, now);
    assert!(!slideshow.advance(now + SLIDE_INTERVAL / 2, true, true));
    let resumed_at = now + SLIDE_INTERVAL * 3;
    assert!(!slideshow.advance(resumed_at, true, true));
    assert_eq!(slideshow.index(), 1);

    assert!(!slideshow.advance(resumed_at, true, false));
    assert!(!slideshow.advance(
        resumed_at + SLIDE_INTERVAL - Duration::from_millis(1),
        true,
        false,
    ));
    assert_eq!(slideshow.index(), 1);
    assert!(slideshow.advance(resumed_at + SLIDE_INTERVAL, true, false));
    assert_eq!(slideshow.index(), 2);
}

#[test]
fn spotlight_slideshow_manual_selection_restarts_the_countdown() {
    let now = Instant::now();
    let mut slideshow = Slideshow::default();
    slideshow.sync(&[11, 22, 33, 44, 55], now);
    let selected_at = now + SLIDE_INTERVAL - Duration::from_millis(1);
    slideshow.select(4, selected_at);
    assert_eq!(slideshow.index(), 4);
    assert!(!slideshow.advance(now + SLIDE_INTERVAL, true, false));
    assert!(!slideshow.advance(
        selected_at + SLIDE_INTERVAL - Duration::from_millis(1),
        true,
        false,
    ));
    assert!(slideshow.advance(selected_at + SLIDE_INTERVAL, true, false));
    assert_eq!(slideshow.index(), 0);
    slideshow.select(2, selected_at + SLIDE_INTERVAL);
    assert_eq!(slideshow.index(), 2);
}

fn assert_spotlight_visual_settled(visual: SlideVisual) {
    assert_eq!(visual.offset, 0.0);
    assert_eq!(visual.opacity, 1.0);
    assert!(!visual.active);
}

fn assert_spotlight_visual_started(visual: SlideVisual, direction: f32) {
    assert!((visual.offset - direction * 24.0).abs() < 0.001);
    assert!((visual.opacity - 0.1).abs() < 0.001);
    assert!(visual.active);
}

#[test]
fn spotlight_visual_first_render_is_immediate_even_after_selection() {
    assert_eq!(SLIDE_TRANSITION_SECONDS, 0.4);
    let now = Instant::now();
    for index in [0, 3] {
        let mut slideshow = Slideshow::default();
        slideshow.sync(&[11, 22, 33, 44, 55], now);
        slideshow.select(index, now);
        let id = [11, 22, 33, 44, 55][index];
        assert_spotlight_visual_settled(slideshow.visual(id, 10.0, false));
        assert_spotlight_visual_settled(slideshow.visual(id, 10.1, false));
    }
}

#[test]
fn spotlight_visual_selection_slides_and_fades_until_the_deadline() {
    let now = Instant::now();
    let mut slideshow = Slideshow::default();
    slideshow.sync(&[11, 22, 33, 44, 55], now);
    assert_spotlight_visual_settled(slideshow.visual(11, 0.0, false));
    slideshow.select(1, now);
    assert_eq!(slideshow.index(), 1);
    assert_spotlight_visual_started(slideshow.visual(22, 1.0, false), 1.0);
    // Repeated renders at the same time must not advance or restart the animation.
    assert_spotlight_visual_started(slideshow.visual(22, 1.0, false), 1.0);
    let midpoint = slideshow.visual(22, 1.0 + SLIDE_TRANSITION_SECONDS / 2.0, false);
    assert!(midpoint.active);
    assert!(midpoint.offset > 0.0 && midpoint.offset < 24.0);
    assert!(midpoint.opacity > 0.1 && midpoint.opacity < 1.0);
    assert_spotlight_visual_settled(slideshow.visual(22, 1.0 + SLIDE_TRANSITION_SECONDS, false));
    assert_spotlight_visual_settled(slideshow.visual(22, 10.0, false));
}

#[test]
fn spotlight_visual_same_id_refresh_and_sync_do_not_restart_motion() {
    let now = Instant::now();
    let mut slideshow = Slideshow::default();
    slideshow.sync(&[11, 22, 33, 44, 55, 66], now);
    assert_spotlight_visual_settled(slideshow.visual(11, 0.0, false));
    slideshow.select(1, now);
    assert_spotlight_visual_started(slideshow.visual(22, 1.0, false), 1.0);
    let sample_at = 1.0 + SLIDE_TRANSITION_SECONDS / 2.0;
    let before = slideshow.visual(22, sample_at, false);
    // Metadata is deliberately absent from the visual API: refreshed pages retain their ID.
    slideshow.sync(&[11, 22, 33, 44, 55, 77], now);
    slideshow.select(1, now);
    let refreshed = slideshow.visual(22, sample_at, false);
    assert_eq!(refreshed.offset, before.offset);
    assert_eq!(refreshed.opacity, before.opacity);
    assert_eq!(refreshed.active, before.active);
    assert_spotlight_visual_settled(slideshow.visual(22, 2.0, false));
    slideshow.sync(&[11, 22, 33, 44, 55], now);
    assert_spotlight_visual_settled(slideshow.visual(22, 3.0, false));
}

#[test]
fn spotlight_visual_rapid_selection_restarts_for_the_latest_rendered_page() {
    let now = Instant::now();
    let mut slideshow = Slideshow::default();
    slideshow.sync(&[11, 22, 33, 44, 55], now);
    assert_spotlight_visual_settled(slideshow.visual(11, 0.0, false));
    slideshow.select(1, now);
    assert_spotlight_visual_started(slideshow.visual(22, 1.0, false), 1.0);
    let interrupted_at = 1.0 + SLIDE_TRANSITION_SECONDS / 2.0;
    assert!(slideshow.visual(22, interrupted_at, false).active);
    slideshow.select(0, now);
    assert_spotlight_visual_started(slideshow.visual(11, interrupted_at, false), -1.0);
    assert_eq!(slideshow.index(), 0);
    // The old slide's deadline must not prematurely settle the new animation.
    assert!(
        slideshow
            .visual(11, 1.0 + SLIDE_TRANSITION_SECONDS, false)
            .active
    );
    assert_spotlight_visual_settled(slideshow.visual(11, 2.0, false));
}

#[test]
fn spotlight_visual_direction_uses_shortest_wrap_from_the_last_rendered_index() {
    let now = Instant::now();
    for (from, to, direction) in [(4, 0, 1.0), (0, 4, -1.0), (0, 2, 1.0), (4, 2, -1.0)] {
        let mut slideshow = Slideshow::default();
        slideshow.sync(&[11, 22, 33, 44, 55], now);
        slideshow.select(from, now);
        assert_spotlight_visual_settled(slideshow.visual((from + 1) * 11, 0.0, false));
        slideshow.select(to, now);
        assert_spotlight_visual_started(slideshow.visual((to + 1) * 11, 1.0, false), direction);
    }
    let mut slideshow = Slideshow::default();
    slideshow.sync(&[11, 22, 33, 44, 55], now);
    assert_spotlight_visual_settled(slideshow.visual(11, 0.0, false));
    slideshow.select(4, now);
    slideshow.select(2, now);
    // Index 4 was never rendered: direction is 0 -> 2, not 4 -> 2.
    assert_spotlight_visual_started(slideshow.visual(33, 1.0, false), 1.0);
    slideshow.select(3, now);
    slideshow.select(2, now);
    let progressed = slideshow.visual(33, 1.0 + SLIDE_TRANSITION_SECONDS / 2.0, false);
    assert!(progressed.active);
    assert!(progressed.offset > 0.0 && progressed.offset < 24.0);
}

#[test]
fn spotlight_visual_reduced_motion_cancels_in_flight_without_replaying() {
    let now = Instant::now();
    let mut slideshow = Slideshow::default();
    slideshow.sync(&[11, 22, 33], now);
    assert_spotlight_visual_settled(slideshow.visual(11, 0.0, false));
    slideshow.select(1, now);
    assert_spotlight_visual_started(slideshow.visual(22, 1.0, false), 1.0);
    let interrupted_at = 1.0 + SLIDE_TRANSITION_SECONDS / 2.0;
    assert!(slideshow.visual(22, interrupted_at, false).active);
    assert_spotlight_visual_settled(slideshow.visual(22, interrupted_at, true));
    assert_spotlight_visual_settled(slideshow.visual(22, interrupted_at, false));
    assert_spotlight_visual_settled(slideshow.visual(22, 2.0, false));
    slideshow.select(2, now);
    assert_spotlight_visual_settled(slideshow.visual(33, 3.0, true));
    assert_spotlight_visual_settled(slideshow.visual(33, 3.0, false));
    // Returning to Full still permits animation on a subsequent explicit selection.
    slideshow.select(0, now);
    assert_spotlight_visual_started(slideshow.visual(11, 4.0, false), 1.0);
}

#[test]
fn spotlight_visual_changed_feed_clears_identity_and_any_in_flight_motion() {
    let now = Instant::now();
    for replacement in [vec![77, 88, 99], vec![11, 33, 22], vec![11], vec![]] {
        let mut slideshow = Slideshow::default();
        slideshow.sync(&[11, 22, 33], now);
        assert_spotlight_visual_settled(slideshow.visual(11, 0.0, false));
        slideshow.select(1, now);
        assert_spotlight_visual_started(slideshow.visual(22, 1.0, false), 1.0);
        slideshow.sync(&replacement, now);
        if replacement.is_empty() {
            slideshow.sync(&[77, 88, 99], now);
        }
        let id = replacement.first().copied().unwrap_or(77);
        assert_eq!(slideshow.index(), 0);
        assert_spotlight_visual_settled(slideshow.visual(id, 1.01, false));
        assert_spotlight_visual_settled(slideshow.visual(id, 2.0, false));
    }
}

#[test]
fn spotlight_selected_page_changes_but_backdrop_stays_on_the_first_banner() {
    let now = Instant::now();
    let mut app = shelf_app();
    let listings: Vec<_> = (1..=5)
        .map(|id| {
            Arc::new(AnimePage {
                id,
                title: format!("Spotlight listing {id}"),
                image: ImageType::ImageUrl(format!("https://example.invalid/cover-{id}.jpg")),
                banner: Some(ImageType::ImageUrl(format!(
                    "https://example.invalid/banner-{id}.jpg"
                ))),
                ..Default::default()
            })
        })
        .collect();
    app.listings.get_mut(&List::Trending).unwrap().items = listings.clone();
    app.spotlight_slideshow.sync(&[1, 2, 3, 4, 5], now);
    let first_detail = Arc::new(AnimePage {
        description: "Full detail for the first spotlight".into(),
        ..(*listings[0]).clone()
    });
    app.spotlight = Some(Detail {
        page: Arc::clone(&first_detail),
        refreshed_at: Some(now),
        generation: 1,
        loading: false,
        error: None,
        task: None,
    });
    let assert_first_banner = |app: &Zanui| {
        assert!(matches!(
            app.spotlight_background(),
            Some(ImageType::ImageUrl(url)) if url == "https://example.invalid/banner-1.jpg"
        ));
    };
    assert!(Arc::ptr_eq(&app.spotlight_page().unwrap(), &first_detail));
    assert_first_banner(&app);

    for (index, listing) in listings.iter().enumerate().skip(1) {
        app.spotlight_slideshow.select(index, now);
        assert!(Arc::ptr_eq(&app.spotlight_page().unwrap(), listing));
        assert_first_banner(&app);
    }

    let selected_detail = Arc::new(AnimePage {
        description: "Full detail for the selected spotlight".into(),
        ..(*listings[4]).clone()
    });
    app.spotlight.as_mut().unwrap().page = Arc::clone(&selected_detail);
    assert!(Arc::ptr_eq(
        &app.spotlight_page().unwrap(),
        &selected_detail
    ));
    assert_first_banner(&app);

    app.spotlight_slideshow.select(0, now);
    assert!(Arc::ptr_eq(&app.spotlight_page().unwrap(), &listings[0]));
    assert_first_banner(&app);

    app.listings.get_mut(&List::Trending).unwrap().items.clear();
    app.spotlight_slideshow.sync(&[], now);
    assert!(app.spotlight_page().is_none());
    assert!(app.spotlight_background().is_none());
}

fn spotlight_control_app() -> Zanui {
    let mut app = shelf_app();
    app.images.set_paused(true);
    app.listings.get_mut(&List::Trending).unwrap().items = (1..=5)
        .map(|id| {
            Arc::new(AnimePage {
                id,
                title: format!("Control spotlight {id}"),
                image: ImageType::ImageUrl(format!(
                    "https://example.invalid/control-cover-{id}.jpg"
                )),
                banner: Some(ImageType::ImageUrl(format!(
                    "https://example.invalid/control-banner-{id}.jpg"
                ))),
                ..Default::default()
            })
        })
        .collect();
    app.spotlight_slideshow
        .sync(&[1, 2, 3, 4, 5], Instant::now());
    app
}

fn render_spotlight_home(
    app: &mut Zanui,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    run_pass(
        ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(1100.0, 1600.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| app.home(ui));
            });
        },
    )
}

fn render_spotlight_hero_at(
    app: &mut Zanui,
    ctx: &egui::Context,
    time: f64,
) -> (egui::FullOutput, egui::Rect, Vec<egui::Rect>) {
    let mut surface = egui::Rect::NOTHING;
    let output = run_pass(
        ctx,
        egui::RawInput {
            time: Some(time),
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(1100.0, 1600.0),
            )),
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    surface = app.hero(ui, app.spotlight_page().unwrap());
                });
            });
        },
    );
    let controls = [
        spotlight_control_id("previous"),
        spotlight_control_id("next"),
    ]
    .into_iter()
    .chain((0..5_usize).map(|index| spotlight_control_id(("slide", index))))
    .map(|id| {
        ctx.read_response(id)
            .expect("Missing spotlight control")
            .rect
    })
    .collect();
    (output, surface, controls)
}

#[test]
fn spotlight_poster_opens_details_instead_of_the_artwork_viewer() {
    let mut app = spotlight_control_app();
    let ctx = egui::Context::default();
    configure_style(&ctx);
    let render = |app: &mut Zanui, events| {
        run_ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(1100.0, 850.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                app.prepare_standalone_artwork(&ctx);
                app.shortcuts(&ctx);
                app.hero(ui, app.spotlight_page().unwrap());
                app.show_standalone_artwork(&ctx);
            },
        )
    };
    let output = render(&mut app, vec![]);
    let pos = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect) if rect.fill == SURFACE() && rect.corner_radius.nw == 10 => {
                Some(rect.rect.center())
            }
            _ => None,
        })
        .expect("spotlight poster");
    let hovered = render(&mut app, vec![egui::Event::PointerMoved(pos)]);
    assert_eq!(
        hovered.platform_output.cursor_icon,
        egui::CursorIcon::PointingHand
    );
    for pressed in [true, false] {
        render(
            &mut app,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }],
        );
    }
    assert!(app.standalone_artwork.is_none());
    assert_eq!(app.view, View::Detail);
    assert_eq!(app.detail.as_ref().unwrap().page.id, 1);
}

#[test]
fn spotlight_hero_animates_content_with_stationary_navigation_surface_and_backdrop() {
    for glass in [false, true] {
        let mut app = spotlight_control_app();
        app.workspace.glass_home_page = glass;
        for page in &mut app.listings.get_mut(&List::Trending).unwrap().items {
            Arc::make_mut(page).description = "Animated spotlight synopsis".to_owned();
        }
        let ctx = egui::Context::default();
        configure_style(&ctx);
        set_spotlight_reduced_motion(&ctx, false);
        let (first, first_surface, first_controls) = render_spotlight_hero_at(&mut app, &ctx, 0.0);
        let (initial, initial_surface, initial_controls) =
            render_spotlight_hero_at(&mut app, &ctx, 0.5);
        assert_eq!(first_surface, initial_surface);
        assert_eq!(first_controls, initial_controls);
        assert_eq!(
            spotlight_text_position(&first, "Control spotlight 1"),
            spotlight_text_position(&initial, "Control spotlight 1"),
            "The first slide must not animate"
        );
        let backdrop = app.spotlight_background();
        app.spotlight_slideshow.select(2, Instant::now());
        render_spotlight_hero_at(&mut app, &ctx, 1.0);
        let (start, start_surface, start_controls) = render_spotlight_hero_at(&mut app, &ctx, 1.0);
        render_spotlight_hero_at(&mut app, &ctx, 1.0 + SLIDE_TRANSITION_SECONDS / 2.0);
        let (midpoint, mid_surface, mid_controls) =
            render_spotlight_hero_at(&mut app, &ctx, 1.0 + SLIDE_TRANSITION_SECONDS / 2.0);
        render_spotlight_hero_at(&mut app, &ctx, 2.0);
        let (complete, end_surface, end_controls) = render_spotlight_hero_at(&mut app, &ctx, 2.0);
        for surface in [start_surface, mid_surface, end_surface] {
            assert_eq!(surface, initial_surface, "The surface must stay fixed");
        }
        let title = "Control spotlight 3";
        let start_pos = spotlight_text_position(&start, title).expect("Missing incoming title");
        let mid_pos = spotlight_text_position(&midpoint, title).expect("Missing moving title");
        let end_pos = spotlight_text_position(&complete, title).expect("Missing settled title");
        assert!((start_pos.x - end_pos.x - 24.0).abs() < 0.1);
        assert!(mid_pos.x > end_pos.x && mid_pos.x < start_pos.x);
        assert!((start_pos.y - end_pos.y).abs() < 0.1);
        assert!((mid_pos.y - end_pos.y).abs() < 0.1);
        for label in ["Anime", "Animated spotlight synopsis", "Explore this anime"] {
            let start_copy = spotlight_text_position(&start, label)
                .unwrap_or_else(|| panic!("Missing incoming {label}"));
            let mid_copy = spotlight_text_position(&midpoint, label)
                .unwrap_or_else(|| panic!("Missing moving {label}"));
            let end_copy = spotlight_text_position(&complete, label)
                .unwrap_or_else(|| panic!("Missing settled {label}"));
            assert!(
                (start_copy.x - end_copy.x - 24.0).abs() < 0.1,
                "{label} must slide with the title"
            );
            assert!(
                (mid_copy.x - end_copy.x - (mid_pos.x - end_pos.x)).abs() < 0.1,
                "{label} must stay synchronized with the title"
            );
            assert!((mid_copy.y - end_copy.y).abs() < 0.1);
        }
        for controls in [start_controls, mid_controls, end_controls] {
            assert_eq!(
                controls, initial_controls,
                "Navigation must stay stationary"
            );
        }
        assert!(matches!(
            (backdrop, app.spotlight_background()),
            (Some(ImageType::ImageUrl(before)), Some(ImageType::ImageUrl(after)))
                if before == after
        ));
    }
}

#[test]
fn spotlight_inner_content_stays_still_with_reduced_motion() {
    let mut app = spotlight_control_app();
    let ctx = egui::Context::default();
    configure_style(&ctx);
    set_spotlight_reduced_motion(&ctx, true);
    render_spotlight_hero_at(&mut app, &ctx, 0.0);
    let (_, initial_surface, initial_controls) = render_spotlight_hero_at(&mut app, &ctx, 0.5);
    app.spotlight_slideshow.select(2, Instant::now());
    let (start, surface, controls) = render_spotlight_hero_at(&mut app, &ctx, 1.0);
    let (end, end_surface, end_controls) = render_spotlight_hero_at(&mut app, &ctx, 2.0);
    assert_eq!(surface, initial_surface);
    assert_eq!(end_surface, initial_surface);
    assert_eq!(controls, initial_controls);
    assert_eq!(end_controls, initial_controls);
    assert_eq!(
        spotlight_text_position(&start, "Control spotlight 3"),
        spotlight_text_position(&end, "Control spotlight 3")
    );
}

fn spotlight_text_position(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
    output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text() == label => {
            Some(text.pos + text.galley.size() * 0.5)
        }
        _ => None,
    })
}

fn spotlight_control_id(control: impl std::hash::Hash + std::fmt::Debug) -> egui::Id {
    egui::Id::unique("spotlight-controls").with(control)
}

fn click_spotlight_control(app: &mut Zanui, ctx: &egui::Context, id: egui::Id) -> egui::FullOutput {
    render_spotlight_home(app, ctx, vec![]);
    let pointer = ctx
        .read_response(id)
        .unwrap_or_else(|| panic!("Missing spotlight control: {id:?}"))
        .rect
        .center();
    render_spotlight_home(app, ctx, vec![egui::Event::PointerMoved(pointer)]);
    render_spotlight_home(
        app,
        ctx,
        vec![egui::Event::PointerButton {
            pos: pointer,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    render_spotlight_home(
        app,
        ctx,
        vec![egui::Event::PointerButton {
            pos: pointer,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    )
}

fn assert_spotlight_widget_label(output: &egui::FullOutput, label: &str) {
    assert!(
        output
            .platform_output
            .events
            .iter()
            .any(|event| event.widget_info().label.as_deref() == Some(label)),
        "Missing accessible spotlight label: {label}; events: {:?}",
        output.platform_output.events
    );
}

fn assert_spotlight_stays_home(app: &Zanui) {
    assert_eq!(app.view, View::Home);
    assert!(app.detail.is_none());
    assert!(!app.preview.is_open());
}

fn set_spotlight_reduced_motion(ctx: &egui::Context, reduced: bool) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("zanui-reduced-motion"), reduced));
}

#[test]
fn spotlight_home_dot_and_arrow_controls_do_not_open_or_navigate() {
    let mut app = spotlight_control_app();
    let ctx = egui::Context::default();
    configure_style(&ctx);
    render_spotlight_home(&mut app, &ctx, vec![]);
    let output = click_spotlight_control(&mut app, &ctx, spotlight_control_id(("slide", 2_usize)));
    assert_spotlight_widget_label(&output, "Show #3 trending");
    assert_eq!(app.spotlight_slideshow.index(), 2);
    let output = render_spotlight_home(&mut app, &ctx, vec![]);
    let title = output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text().starts_with("Control spotlight ") => {
            Some(text.galley.text())
        }
        _ => None,
    });
    assert_eq!(title, Some("Control spotlight 3"));
    assert_spotlight_stays_home(&app);

    for (control, label, index) in [
        ("previous", "Previous spotlight", 1),
        ("previous", "Previous spotlight", 0),
        ("previous", "Previous spotlight", 4),
        ("next", "Next spotlight", 0),
    ] {
        let output = click_spotlight_control(&mut app, &ctx, spotlight_control_id(control));
        assert_spotlight_widget_label(&output, label);
        assert_eq!(app.spotlight_slideshow.index(), index);
        assert_spotlight_stays_home(&app);
    }
}

#[test]
fn spotlight_home_reduced_motion_keeps_dots_and_arrows_selectable() {
    let mut app = spotlight_control_app();
    let ctx = egui::Context::default();
    configure_style(&ctx);
    set_spotlight_reduced_motion(&ctx, true);
    render_spotlight_home(&mut app, &ctx, vec![]);
    render_spotlight_home(&mut app, &ctx, vec![]);
    assert!(
        ctx.read_response(spotlight_control_id("playback"))
            .is_none()
    );
    for index in 0..5_usize {
        assert!(
            ctx.read_response(spotlight_control_id(("slide", index)))
                .is_some()
        );
    }
    for control in ["previous", "next"] {
        assert!(ctx.read_response(spotlight_control_id(control)).is_some());
    }
    let output = click_spotlight_control(&mut app, &ctx, spotlight_control_id(("slide", 2_usize)));
    assert_spotlight_widget_label(&output, "Show #3 trending");
    assert_eq!(app.spotlight_slideshow.index(), 2);
    let output = render_spotlight_home(&mut app, &ctx, vec![]);
    assert!(spotlight_text_position(&output, "Control spotlight 3").is_some());
    assert!(spotlight_text_position(&output, "Pause").is_none());
    assert!(spotlight_text_position(&output, "Play").is_none());
    assert!(
        ctx.read_response(spotlight_control_id("playback"))
            .is_none()
    );
    assert_spotlight_stays_home(&app);
    for (control, label, index) in [
        ("previous", "Previous spotlight", 1),
        ("next", "Next spotlight", 2),
    ] {
        let output = click_spotlight_control(&mut app, &ctx, spotlight_control_id(control));
        assert_spotlight_widget_label(&output, label);
        assert_eq!(app.spotlight_slideshow.index(), index);
        assert_spotlight_stays_home(&app);
    }
}

#[test]
fn spotlight_home_controls_support_keyboard_activation_and_accessible_labels() {
    let mut app = spotlight_control_app();
    let ctx = egui::Context::default();
    configure_style(&ctx);
    render_spotlight_home(&mut app, &ctx, vec![]);
    render_spotlight_home(&mut app, &ctx, vec![]);

    for (id, label, index, key) in [
        (
            spotlight_control_id(("slide", 2_usize)),
            "Show #3 trending",
            2,
            egui::Key::Enter,
        ),
        (
            spotlight_control_id("previous"),
            "Previous spotlight",
            1,
            egui::Key::Space,
        ),
        (
            spotlight_control_id("next"),
            "Next spotlight",
            2,
            egui::Key::Enter,
        ),
    ] {
        let response = ctx.read_response(id).expect("Missing keyboard control");
        response.request_focus();
        render_spotlight_home(&mut app, &ctx, vec![]);
        assert!(ctx.read_response(id).unwrap().has_focus());
        let output = render_spotlight_home(
            &mut app,
            &ctx,
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert_spotlight_widget_label(&output, label);
        assert_eq!(app.spotlight_slideshow.index(), index);
        assert_spotlight_stays_home(&app);
        render_spotlight_home(
            &mut app,
            &ctx,
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
    }
}

#[test]
fn spotlight_surface_with_all_controls_fits_compact_and_desktop_widths() {
    for width in [320.0, 1100.0, 2400.0] {
        for glass in [false, true] {
            let mut app = spotlight_control_app();
            app.workspace.glass_home_page = glass;
            let ctx = egui::Context::default();
            configure_style(&ctx);
            let mut bounds = egui::Rect::NOTHING;
            let mut surface = egui::Rect::NOTHING;
            let mut output = None;
            for _ in 0..2 {
                output = Some(run_pass(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(width, 1000.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                bounds = ui.available_rect_before_wrap();
                                surface = app.hero(ui, app.spotlight_page().unwrap());
                                assert!(
                                    ui.min_rect().right() <= bounds.right() + 1.0,
                                    "Controls overflow at {width}, glass={glass}"
                                );
                            });
                        });
                    },
                ));
            }
            assert!((surface.left() - bounds.left()).abs() <= 1.0);
            assert!((surface.right() - bounds.right()).abs() <= 1.0);
            let output = output.unwrap();
            for label in ["1", "2", "3", "4", "5", "Pause", "Play"] {
                assert!(
                    spotlight_text_position(&output, label).is_none(),
                    "Legacy control text {label} is visible at width {width}"
                );
            }
            assert_eq!(
                spotlight_text_position(&output, "IN THE SPOTLIGHT").is_some(),
                width > 320.0,
                "Eyebrow visibility at width {width}, glass={glass}"
            );

            let mut controls = Vec::new();
            for index in 0..5_usize {
                let rect = ctx
                    .read_response(spotlight_control_id(("slide", index)))
                    .unwrap_or_else(|| panic!("Missing dot {index} at width {width}"))
                    .rect;
                assert_eq!(rect.size(), vec2(22.0, 28.0));
                let painted = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Rect(pill)
                            if rect.contains_rect(pill.rect)
                                && pill.fill != egui::Color32::TRANSPARENT =>
                        {
                            Some(pill.rect)
                        }
                        egui::Shape::Circle(dot)
                            if rect.contains(dot.center)
                                && dot.fill != egui::Color32::TRANSPARENT =>
                        {
                            Some(egui::Rect::from_center_size(
                                dot.center,
                                vec2(dot.radius * 2.0, dot.radius * 2.0),
                            ))
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("Missing painted dot {index} at width {width}"));
                assert!((painted.center() - rect.center()).length() <= 1.0);
                if index == 0 {
                    assert!(
                        painted.width() > painted.height(),
                        "Active dot must be a pill"
                    );
                } else {
                    assert!((painted.width() - painted.height()).abs() <= 1.0);
                }
                controls.push(rect);
            }
            assert!(
                ctx.read_response(spotlight_control_id("playback"))
                    .is_none()
            );
            for control in ["previous", "next"] {
                let rect = ctx
                    .read_response(spotlight_control_id(control))
                    .unwrap_or_else(|| panic!("Missing {control} at width {width}"))
                    .rect;
                assert_eq!(rect.size(), vec2(28.0, 28.0));
                controls.push(rect);
            }
            let row = controls
                .iter()
                .copied()
                .fold(egui::Rect::NOTHING, |row, rect| row.union(rect));
            assert!(
                (row.right() - (surface.right() - 16.0)).abs() <= 1.0,
                "Controls must be right-aligned at width {width}, glass={glass}: {row:?} vs {surface:?}"
            );
            assert!(
                (row.top() - (surface.top() + 16.0)).abs() <= 1.0,
                "Controls must be in the header at width {width}, glass={glass}: {row:?} vs {surface:?}"
            );
            assert!((row.height() - 28.0).abs() <= 1.0);
            assert!(
                surface.height() <= 300.0,
                "Spotlight should hug its content at {width}: {surface:?}"
            );
            assert!(
                (row.width() - 178.0).abs() <= 1.0,
                "Controls should form a compact group"
            );
            for pair in controls[..5].windows(2) {
                assert!((pair[1].left() - pair[0].right() - 2.0).abs() <= 1.0);
            }
            for (index, rect) in controls.iter().enumerate() {
                assert!(surface.contains_rect(*rect));
                for other in &controls[index + 1..] {
                    assert!(!rect.intersects(*other), "Control hitboxes overlap");
                }
            }
            let title = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "Control spotlight 1" => {
                        Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                    }
                    _ => None,
                })
                .expect("Missing spotlight title");
            assert!(
                title.top() >= row.bottom(),
                "Header controls overlap title at width {width}, glass={glass}"
            );
        }
    }
}

#[test]
fn spotlight_cache_miss_keeps_feed_item_without_ttl_retry_and_manual_refresh_replaces_pending() {
    let mut app = spotlight_control_app();
    let ctx = egui::Context::default();
    app.refresh_spotlight(&ctx, false);
    let generation = app.spotlight.as_ref().unwrap().generation;
    let fallback = (*app.spotlight.as_ref().unwrap().page).clone();
    app.accept(Message::Spotlight {
        generation,
        result: Ok(fallback),
    });
    app.spotlight.as_mut().unwrap().refreshed_at =
        Some(Instant::now() - CACHE_TTL - Duration::from_secs(1));
    app.refresh_spotlight(&ctx, false);
    assert_eq!(app.spotlight.as_ref().unwrap().generation, generation);
    assert_eq!(app.spotlight_page().unwrap().title, "Control spotlight 1");

    app.refresh_spotlight(&ctx, true);
    let forced_generation = app.spotlight.as_ref().unwrap().generation;
    assert!(forced_generation > generation);
    assert!(app.spotlight.as_ref().unwrap().loading);
    app.refresh_spotlight(&ctx, true);
    assert!(app.spotlight.as_ref().unwrap().generation > forced_generation);
}

#[test]
fn spotlight_replaced_selection_rejects_stale_http_results() {
    // shelf_app's current-thread runtime is never driven, so requests cannot perform I/O.
    let mut app = spotlight_control_app();
    let ctx = egui::Context::default();
    app.refresh_spotlight(&ctx, false);
    let old_generation = app.spotlight.as_ref().unwrap().generation;
    assert_eq!(app.spotlight.as_ref().unwrap().page.id, 1);
    assert!(app.spotlight.as_ref().unwrap().task.is_some());

    app.spotlight_slideshow.select(2, Instant::now());
    app.refresh_spotlight(&ctx, false);
    let generation = app.spotlight.as_ref().unwrap().generation;
    assert!(generation > old_generation);
    for result in [
        Ok(AnimePage {
            id: 1,
            title: "Obsolete spotlight detail".into(),
            ..Default::default()
        }),
        Err("Obsolete request failed".into()),
    ] {
        app.accept(Message::Spotlight {
            generation: old_generation,
            result,
        });
        let detail = app.spotlight.as_ref().unwrap();
        assert_eq!(detail.generation, generation);
        assert_eq!(detail.page.id, 3);
        assert!(detail.loading);
        assert!(detail.error.is_none());
        assert!(detail.task.is_some());
    }
    app.accept(Message::Spotlight {
        generation,
        result: Ok(AnimePage {
            id: 3,
            title: "Current spotlight detail".into(),
            ..Default::default()
        }),
    });
    assert!(!app.spotlight.as_ref().unwrap().loading);
    assert_eq!(
        app.spotlight_page().unwrap().title,
        "Current spotlight detail"
    );
}

#[test]
fn manga_home_switches_all_feeds_and_rejects_queued_anime_results() {
    use crate::frontend::data::{BrowseMedia, Feed, Request};
    let mut app = shelf_app();
    let ctx = egui::Context::default();
    app.spotlight = Some(Detail {
        page: Arc::new(AnimePage {
            id: 1,
            ..Default::default()
        }),
        refreshed_at: Some(Instant::now()),
        generation: 7,
        loading: true,
        error: None,
        task: None,
    });
    let old_generation = app.listings[&List::Trending].generation;
    app.set_home_media(&ctx, BrowseMedia::Manga);
    assert_eq!(app.home_media(), BrowseMedia::Manga);
    for (list, feed) in [
        (List::Trending, Feed::Trending),
        (List::Popular, Feed::Popular),
        (List::Upcoming, Feed::Upcoming),
    ] {
        let state = &app.listings[&list];
        assert_eq!(
            state.request,
            Some(Request::feed_for(feed, BrowseMedia::Manga))
        );
        assert!(state.items.is_empty());
        assert!(state.loading);
    }
    app.accept(Message::Spotlight {
        generation: 7,
        result: Ok(AnimePage {
            id: 999,
            ..Default::default()
        }),
    });
    assert_eq!(app.spotlight.as_ref().unwrap().page.id, 1);
    app.accept(Message::Listing {
        list: List::Trending,
        generation: old_generation,
        page: 1,
        result: Ok(SearchPage {
            items: vec![AnimePage {
                id: 999,
                ..Default::default()
            }],
            ..Default::default()
        }),
    });
    assert!(app.listings[&List::Trending].items.is_empty());
    let generation = app.listings[&List::Trending].generation;
    app.set_home_media(&ctx, BrowseMedia::Manga);
    assert_eq!(app.listings[&List::Trending].generation, generation);
    app.refreshing_cache = true;
    app.set_home_media(&ctx, BrowseMedia::Anime);
    assert_eq!(app.home_media(), BrowseMedia::Manga);
    app.refreshing_cache = false;
    // The cancelled spotlight still contains a fresh listing page, not full detail.
    app.spotlight.as_mut().unwrap().page = Arc::new(AnimePage {
        id: 1,
        fetched_at: zanui::backend::cache::storage::now(),
        ..Default::default()
    });
    app.open_full(
        &ctx,
        Arc::new(AnimePage {
            id: 1,
            ..Default::default()
        }),
    );
    assert!(app.detail.as_ref().unwrap().loading);
    assert!(app.detail.as_ref().unwrap().task.is_some());
}

#[test]
fn home_continue_shelf_matches_selected_media_with_a_mixed_library() {
    use crate::frontend::data::{BrowseMedia, Feed, Request};
    use zanui::backend::{cache::MediaKind, library::ListStatus};
    let mut app = shelf_app();
    app.images.set_paused(true);
    app.workspace.ready = true;
    for (list, feed) in [
        (List::Trending, Feed::Trending),
        (List::Popular, Feed::Popular),
        (List::Upcoming, Feed::Upcoming),
    ] {
        let state = app.listings.get_mut(&list).unwrap();
        state.request = Some(Request::feed_for(feed, BrowseMedia::Manga));
        state.items = vec![Arc::new(AnimePage {
            id: 42,
            title: "Home manga".into(),
            media_type: Some(MediaKind::Manga),
            chapters: Some(100),
            volumes: Some(10),
            ..Default::default()
        })];
    }
    let page = Arc::clone(&app.listings[&List::Trending].items[0]);
    let entry = app.workspace.library.add(&page);
    entry.status = ListStatus::Watching;
    entry.progress = 20;
    let anime = app.workspace.library.add(&AnimePage {
        id: 84,
        title: "Watching anime".into(),
        media_type: Some(MediaKind::Anime),
        episodes: Some(24),
        ..Default::default()
    });
    anime.status = ListStatus::Watching;
    let ctx = egui::Context::default();
    configure_style(&ctx);
    let output = run_pass(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(1200.0, 3000.0),
            )),
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| app.home(ui));
            })
        },
    );
    let labels: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.job.text.as_str()),
            _ => None,
        })
        .collect();
    assert!(labels.contains(&"CONTINUE READING"));
    assert!(labels.contains(&"Continue reading"));
    assert!(!labels.contains(&"Pick up where you left off"));
    assert!(!labels.contains(&"CONTINUE WATCHING"));
    assert!(!labels.contains(&"Watching anime"));
    assert!(labels.contains(&"Explore this manga"));
    assert!(labels.contains(&"The manga everyone is talking about."));

    app.listings.get_mut(&List::Trending).unwrap().request = Some(Request::feed(Feed::Trending));
    let output = run_pass(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(1200.0, 3000.0),
            )),
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| app.home(ui));
            })
        },
    );
    let labels: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.job.text.as_str()),
            _ => None,
        })
        .collect();
    assert!(labels.contains(&"CONTINUE WATCHING"));
    assert!(labels.contains(&"Pick up where you left off"));
    assert!(labels.contains(&"Watching anime"));
    assert!(!labels.contains(&"CONTINUE READING"));
    assert!(!labels.contains(&"Continue reading"));
}

#[test]
fn spotlight_surface_fills_content_width_without_stretching_copy() {
    for width in [320.0, 640.0, 1100.0, 1800.0, 2400.0] {
        for glass in [false, true] {
            for long in [false, true] {
                let mut app = shelf_app();
                app.images.set_paused(true);
                app.workspace.glass_home_page = glass;
                let page = Arc::new(AnimePage {
                    id: 42,
                    title: if long {
                        "A spotlight title with many words ".repeat(10)
                    } else {
                        "Short title".into()
                    },
                    description: if long {
                        "A synopsis that should stay readable on a wide screen. ".repeat(50)
                    } else {
                        "Short synopsis.".into()
                    },
                    ..Default::default()
                });
                let ctx = egui::Context::default();
                configure_style(&ctx);
                let mut bounds = egui::Rect::NOTHING;
                let mut surface = egui::Rect::NOTHING;
                let output = run_pass(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(width, 1000.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                bounds = ui.available_rect_before_wrap();
                                surface = app.hero(ui, Arc::clone(&page));
                                assert!(
                                    ui.min_rect().right() <= bounds.right() + 1.0,
                                    "Spotlight overflow at {width}"
                                );
                            });
                        })
                    },
                );

                assert!((surface.left() - bounds.left()).abs() <= 1.0);
                assert!(
                    (surface.right() - bounds.right()).abs() <= 1.0,
                    "Surface should fill available width at {width}, glass={glass}, long={long}: {surface:?} vs {bounds:?}"
                );
                if width >= 1800.0 {
                    for shape in &output.shapes {
                        if let egui::Shape::Text(text) = &shape.shape {
                            assert!(
                                text.galley.size().x <= 921.0,
                                "Copy must remain bounded: {}",
                                text.galley.text()
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn glass_home_topbar_has_no_background_or_separator_in_light_and_dark_themes() {
    let mut app = shelf_app();
    app.view = View::Home;
    let ctx = egui::Context::default();
    for palette in [
        zanui::backend::settings::ThemePalette::default(),
        zanui::backend::settings::ThemePalette::light(),
    ] {
        super::super::theme::apply_palette(&ctx, &palette);
        for glass in [false, true] {
            app.workspace.glass_home_page = glass;
            let output = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(1280.0, 800.0),
                    )),
                    ..Default::default()
                },
                |ctx| ctx.root_ui(|ui| app.topbar(ui)),
            );
            let opaque_frame = output.shapes.iter().any(|shape| {
                matches!(&shape.shape,
                egui::Shape::Rect(rect) if rect.rect.width() >= 1279.0 && rect.fill.a() > 0)
            });
            assert_eq!(
                opaque_frame, !glass,
                "only classic Home should paint a topbar surface"
            );
            if glass {
                assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::LineSegment { points, stroke } if (points[1].x - points[0].x).abs() >= 1279.0 && stroke.width > 0.0)),
                    "glass Home must not paint a full-width separator");
            }
        }
    }
    configure_style(&ctx);
}

#[test]
fn home_shelves_are_single_compact_rows_and_remember_independent_offsets() {
    let mut app = shelf_app();
    let ctx = egui::Context::default();
    configure_style(&ctx);
    let (output, first) = render_shelf(&mut app, &ctx, List::Trending, None, vec![]);
    assert!(first.content_size.x > first.inner_rect.width() * 5.0);
    assert!(first.content_size.y < 350.0);
    let cards: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect)
                if rect.fill == SURFACE()
                    && rect.corner_radius.nw == 12
                    && rect.stroke.color == BORDER() =>
            {
                Some(rect.rect)
            }
            _ => None,
        })
        .collect();
    assert!(cards.len() > 1);
    for card in &cards {
        assert!(card.width() <= 201.0);
        assert!((card.top() - cards[0].top()).abs() < 1.0);
        assert!((card.height() - cards[0].height()).abs() < 1.0);
    }
    let (_, popular) = render_shelf(&mut app, &ctx, List::Popular, None, vec![]);
    assert_ne!(first.id, popular.id);
    let (_, moved) = render_shelf(&mut app, &ctx, List::Trending, Some(600.0), vec![]);
    assert!(moved.state.unclamped_offset().x >= 599.0);
    let (_, other) = render_shelf(&mut app, &ctx, List::Popular, None, vec![]);
    assert_eq!(other.state.unclamped_offset().x, 0.0);
    let (_, remembered) = render_shelf(&mut app, &ctx, List::Trending, None, vec![]);
    assert!(remembered.state.unclamped_offset().x >= 599.0);
}

#[test]
fn loaded_shelves_keep_shape_work_bounded_and_preserve_scroll_extent() {
    for list in [List::Trending, List::Recommendations] {
        let mut app = shelf_app();
        app.images.set_paused(true);
        let ctx = egui::Context::default();
        configure_style(&ctx);
        app.listings.get_mut(&list).unwrap().items = (1..=24)
            .map(|id| {
                Arc::new(AnimePage {
                    id,
                    title: format!("Shelf anime {id}"),
                    ..Default::default()
                })
            })
            .collect();
        render_shelf(&mut app, &ctx, list, None, vec![]);
        let (small, initial) = render_shelf(&mut app, &ctx, list, None, vec![]);
        app.listings
            .get_mut(&list)
            .unwrap()
            .items
            .extend((25..=240).map(|id| {
                Arc::new(AnimePage {
                    id,
                    title: format!("Shelf anime {id}"),
                    ..Default::default()
                })
            }));
        for offset in [0.0, 20_000.0, 100_000.0] {
            render_shelf(&mut app, &ctx, list, Some(offset), vec![]);
            let (large, expanded) = render_shelf(&mut app, &ctx, list, None, vec![]);
            assert!(
                (expanded.content_size.x / initial.content_size.x - 10.0).abs() < 0.1,
                "ten times as many cards should occupy ten times the scroll extent"
            );
            assert!((expanded.content_size.y - initial.content_size.y).abs() < 1.0);
            assert!(
                large.shapes.len() <= small.shapes.len() + 20,
                "offscreen shelf work grew with loaded items: {} vs {}",
                large.shapes.len(),
                small.shapes.len()
            );
        }
    }
}

#[test]
fn shelf_mouse_wheel_and_drag_scroll_without_opening_an_anime() {
    let mut app = shelf_app();
    let ctx = egui::Context::default();
    let (_, first) = render_shelf(&mut app, &ctx, List::Trending, None, vec![]);
    let pointer = first.inner_rect.center();
    let (_, moved) = render_shelf(
        &mut app,
        &ctx,
        List::Trending,
        None,
        vec![
            egui::Event::PointerMoved(pointer),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(-200.0, 0.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert!(moved.state.unclamped_offset().x > 0.0);
    let start = pointer;
    let end = start - vec2(180.0, 0.0);
    render_shelf(
        &mut app,
        &ctx,
        List::Trending,
        Some(0.0),
        vec![egui::Event::PointerMoved(start)],
    );
    render_shelf(
        &mut app,
        &ctx,
        List::Trending,
        None,
        vec![egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let (_, dragged) = render_shelf(
        &mut app,
        &ctx,
        List::Trending,
        None,
        vec![egui::Event::PointerMoved(end)],
    );
    assert!(dragged.state.unclamped_offset().x > 0.0);
    render_shelf(
        &mut app,
        &ctx,
        List::Trending,
        None,
        vec![egui::Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(app.view, View::Home);
    assert!(app.detail.is_none());
}

#[test]
fn shelf_end_can_request_the_next_page_without_losing_existing_items() {
    let mut app = shelf_app();
    let state = app.listings.get_mut(&List::Trending).unwrap();
    state.page = 1;
    state.has_next_page = true;
    state.request = Some(Request::feed(Feed::Trending));
    let ctx = egui::Context::default();
    let (_, shelf) = render_shelf(&mut app, &ctx, List::Trending, None, vec![]);
    // Oversized offsets now rubber-band, so target the measured content end.
    let end = (shelf.content_size.x - shelf.inner_rect.width()).max(0.0);
    assert!(!app.listings[&List::Trending].loading);
    render_shelf(&mut app, &ctx, List::Trending, Some(end), vec![]);
    let generation = app.listings[&List::Trending].generation;
    let (_, loading_shelf) = render_shelf(&mut app, &ctx, List::Trending, None, vec![]);
    assert_eq!(loading_shelf.content_size.y, shelf.content_size.y);
    let loading_end = loading_shelf.content_size.x - loading_shelf.inner_rect.width();
    assert!(loading_end > end);
    let (output, loading_shelf) =
        render_shelf(&mut app, &ctx, List::Trending, Some(loading_end), vec![]);
    let label = output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text() == "Updating results…" => {
            Some(text.pos + text.galley.size() * 0.5)
        }
        _ => None,
    });
    let label = label.expect("loading status in the poster row");
    assert!(loading_shelf.inner_rect.contains(label));
    let last_poster_end = loading_shelf.inner_rect.left() + shelf.content_size.x
        - loading_shelf.state.clamped_offset().x;
    assert!(label.x > last_poster_end);
    let row_center = loading_shelf.inner_rect.top() + loading_shelf.content_size.y * 0.5;
    assert!((label.y - row_center).abs() < 1.0);
    let state = &app.listings[&List::Trending];
    assert_eq!(state.generation, generation);
    assert!(state.loading);
    assert!(!state.replace_pending);
    assert_eq!(state.page, 1);
    assert_eq!(state.items.len(), 24);
}

#[test]
fn recommendations_follow_the_detail_source_and_ignore_old_responses() {
    let mut app = shelf_app();
    let ctx = egui::Context::default();
    let render = |app: &mut Zanui, id| {
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(720.0, 500.0),
                )),
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |ui| app.detail_recommendations(ui, id))
                });
            },
        )
    };
    render(&mut app, 42);
    let first_generation = app.listings[&List::Recommendations].generation;
    assert_eq!(
        app.listings[&List::Recommendations].request,
        Some(Request::Recommendations {
            id: 42,
            include_adult: false
        })
    );
    app.accept(Message::Listing {
        list: List::Recommendations,
        generation: first_generation,
        page: 1,
        result: Ok(SearchPage {
            items: vec![AnimePage {
                id: 7,
                ..Default::default()
            }],
            ..Default::default()
        }),
    });
    render(&mut app, 42);
    assert_eq!(
        app.listings[&List::Recommendations].generation,
        first_generation
    );
    render(&mut app, 84);
    let state = &app.listings[&List::Recommendations];
    assert!(state.loading && state.items.is_empty());
    assert_eq!(
        state.request,
        Some(Request::Recommendations {
            id: 84,
            include_adult: false
        })
    );
    app.accept(Message::Listing {
        list: List::Recommendations,
        generation: first_generation,
        page: 2,
        result: Ok(SearchPage {
            items: vec![AnimePage {
                id: 8,
                ..Default::default()
            }],
            ..Default::default()
        }),
    });
    assert!(app.listings[&List::Recommendations].items.is_empty());
}

#[test]
fn home_cards_in_each_shelf_open_on_title_click() {
    for shelf_index in 0..3 {
        let mut app = shelf_app();
        let ctx = egui::Context::default();
        configure_style(&ctx);
        let render = |app: &mut Zanui, events| {
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(1000.0, 2400.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            app.home(ui);
                        })
                    });
                },
            )
        };
        render(&mut app, vec![]);
        let output = render(&mut app, vec![]);
        let pointer = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == "Shelf anime 2" => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .nth(shelf_index)
            .expect("title in each home shelf");

        render(&mut app, vec![egui::Event::PointerMoved(pointer)]);
        for pressed in [true, false] {
            render(
                &mut app,
                vec![egui::Event::PointerButton {
                    pos: pointer,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
        assert_eq!(
            app.detail.as_ref().map(|detail| detail.page.id),
            Some(2),
            "home shelf {shelf_index}"
        );
    }
}

#[test]
fn shelf_scrolled_cards_open_from_poster_and_title() {
    for id in [2, 4, 8, 16, 24] {
        for y in [40.0, 270.0] {
            let mut app = shelf_app();
            let ctx = egui::Context::default();
            configure_style(&ctx);
            render_shelf(&mut app, &ctx, List::Trending, None, vec![]);
            let offset = ((id - 1) as f32 * 204.0 - 50.0).max(0.0);
            render_shelf(&mut app, &ctx, List::Trending, Some(offset), vec![]);
            let (_, shelf) = render_shelf(&mut app, &ctx, List::Trending, None, vec![]);
            let pointer = shelf.inner_rect.left_top()
                + vec2(
                    (id - 1) as f32 * 204.0 - shelf.state.unclamped_offset().x + 40.0,
                    y,
                );
            render_shelf(
                &mut app,
                &ctx,
                List::Trending,
                None,
                vec![egui::Event::PointerMoved(pointer)],
            );
            for pressed in [true, false] {
                render_shelf(
                    &mut app,
                    &ctx,
                    List::Trending,
                    None,
                    vec![egui::Event::PointerButton {
                        pos: pointer,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
            assert_eq!(
                app.detail.as_ref().map(|detail| detail.page.id),
                Some(id),
                "card {id}, y={y}"
            );
        }
    }
}
