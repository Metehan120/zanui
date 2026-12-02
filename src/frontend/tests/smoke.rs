use super::*;

#[test]
fn alt_click_peeks_and_escape_preserves_the_underlying_page() {
    // A current-thread runtime stays undriven: no preview requests perform I/O.
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut app = Zanui::empty(runtime);
    app.images.set_paused(true);
    app.listings
        .get_mut(&List::Trending)
        .unwrap()
        .items
        .push(Arc::new(AnimePage {
            id: 42,
            title: "Peek fixture".into(),
            description: "Preview description.".into(),
            ..Default::default()
        }));
    let ctx = egui::Context::default();
    configure_style(&ctx);
    let render = |app: &mut Zanui, modifiers, mut events: Vec<egui::Event>| {
        events.insert(0, egui::Event::ModifiersChanged(modifiers));
        crate::frontend::tests::run_ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(1280.0, 900.0),
                )),
                events,
                ..Default::default()
            },
            |ui| app.draw(ui),
        )
    };
    render(&mut app, egui::Modifiers::NONE, vec![]);
    let output = render(&mut app, egui::Modifiers::NONE, vec![]);
    let pointer = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == "Explore this anime" => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("hero action");
    for pressed in [true, false] {
        render(
            &mut app,
            egui::Modifiers::ALT,
            vec![
                egui::Event::PointerMoved(pointer),
                egui::Event::PointerButton {
                    pos: pointer,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::ALT,
                },
            ],
        );
    }
    assert!(app.preview.is_open());
    assert_eq!(app.view, View::Home);
    assert!(app.history.is_empty());
    assert!(app.detail.is_none());
    render(&mut app, egui::Modifiers::NONE, vec![]);
    render(
        &mut app,
        egui::Modifiers::NONE,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(!app.preview.is_open());
    assert_eq!(app.view, View::Home);
    assert!(app.history.is_empty());
    assert!(app.detail.is_none());
}

#[test]
fn page_content_can_be_scrolled_by_holding_and_dragging_with_a_mouse() {
    let mut app = shelf_app();
    let ctx = egui::Context::default();
    configure_style(&ctx);
    let render = |app: &mut Zanui, events| {
        crate::frontend::tests::run_ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(1280.0, 900.0),
                )),
                events,
                ..Default::default()
            },
            |ui| app.draw(ui),
        )
    };
    let heading_y = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == "In the conversation" => {
                    Some(text.pos.y)
                }
                _ => None,
            })
            .expect("home shelf heading")
    };
    render(&mut app, vec![]);
    let initial_y = heading_y(&render(&mut app, vec![]));
    let start = egui::pos2(950.0, 300.0);
    render(&mut app, vec![egui::Event::PointerMoved(start)]);
    render(
        &mut app,
        vec![egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let end = start - vec2(0.0, 100.0);
    render(&mut app, vec![egui::Event::PointerMoved(end)]);
    let dragged_y = heading_y(&render(&mut app, vec![]));
    assert!(dragged_y < initial_y - 50.0, "{initial_y} -> {dragged_y}");
    render(
        &mut app,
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
fn all_screens_render_without_a_display_or_network() {
    let runtime = Arc::new(Runtime::new().unwrap());
    let mut app = Zanui::empty(runtime);
    let ctx = egui::Context::default();
    configure_style(&ctx);
    let page = Arc::new(AnimePage {
        id: 1,
        title: "A test anime".into(),
        description: "<p>A little adventure.</p>".into(),
        image: ImageType::Missing,
        ..Default::default()
    });
    for listing in app.listings.values_mut() {
        listing.items.push(Arc::clone(&page));
    }
    app.submitted_query = "test".into();
    app.detail = Some(Detail {
        page,
        refreshed_at: None,
        generation: 1,
        loading: false,
        error: None,
        task: None,
    });
    app.workspace.ready = true;
    app.workspace
        .library
        .add(&AnimePage {
            id: 1,
            title: "A test anime".into(),
            episodes: Some(12),
            ..Default::default()
        })
        .status = zanui::backend::library::ListStatus::Watching;
    for view in [
        View::Home,
        View::Discover,
        View::Search,
        View::Detail,
        View::Library,
        View::Characters,
        View::Studios,
        View::Statistics,
        View::Account,
        View::Settings,
    ] {
        app.view = view;
        for size in [vec2(840.0, 640.0), vec2(960.0, 700.0), vec2(1280.0, 900.0)] {
            let output = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                },
                |ctx| ctx.root_ui(|ui| app.draw(ui)),
            );
            assert!(!output.shapes.is_empty());
        }
    }
}
