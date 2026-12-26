use super::super::Message;
use super::*;
use zanui::backend::cache::SearchPage;

fn render_media_topbar(
    app: &mut Zanui,
    ctx: &egui::Context,
    width: f32,
    events: Vec<egui::Event>,
    content: bool,
) -> egui::FullOutput {
    crate::frontend::tests::run_pass(
        ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 1600.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| {
                app.topbar(ui);
                if content {
                    egui::CentralPanel::default().show(ui, |ui| match app.view {
                        View::Home => app.home(ui),
                        View::Discover => app.discover_page(ui),
                        View::Search => app.search_page(ui),
                        View::Library => {
                            app.workspace.collection.show(
                                ui,
                                &mut app.workspace.library,
                                &mut app.images,
                            );
                        }
                        _ => {}
                    });
                }
            });
        },
    )
}

fn media_label_rect(output: &egui::FullOutput, label: &str) -> egui::Rect {
    let rects: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        rects.len(),
        1,
        "Expected one {label} control, got {rects:?}"
    );
    rects[0]
}

fn click_media_topbar(app: &mut Zanui, ctx: &egui::Context, label: &str) {
    render_media_topbar(app, ctx, 1100.0, vec![], false);
    let output = render_media_topbar(app, ctx, 1100.0, vec![], false);
    let point = media_label_rect(&output, label).center();
    let visible_frames = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect.rect.contains(point)
                        && rect.rect.width() < 140.0
                        && rect.rect.height() < 60.0
                        && (rect.fill.a() > 0 || !rect.stroke.is_empty()) =>
                {
                    Some((rect.rect, rect.fill, rect.stroke))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    if app.view != View::Library {
        let hovered = render_media_topbar(
            app,
            ctx,
            1100.0,
            vec![egui::Event::PointerMoved(point)],
            false,
        );
        assert_eq!(visible_frames(&hovered), visible_frames(&output));
    }
    for pressed in [true, false] {
        let clicked = render_media_topbar(
            app,
            ctx,
            1100.0,
            vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            false,
        );
        if app.view != View::Library {
            assert_eq!(visible_frames(&clicked), visible_frames(&output));
        }
        if pressed {
            assert!(
                clicked.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Path(path) if path.closed && path.points.len() == 32
                        && path.points[0].distance(point + egui::vec2(3.0, 0.0)) < 0.05
                )),
                "Expected a ripple at the {label} press"
            );
        }
    }
}

#[test]
fn topbar_media_selectors_are_left_of_search_and_content_has_no_duplicates() {
    for view in [View::Home, View::Discover, View::Search, View::Library] {
        for width in [640.0, 800.0, 1100.0, 1560.0] {
            let mut app = app();
            app.view = view;
            app.query = "topbar-query".into();
            let ctx = egui::Context::default();
            super::super::configure_style(&ctx);
            render_media_topbar(&mut app, &ctx, width, vec![], true);
            let output = render_media_topbar(&mut app, &ctx, width, vec![], true);
            let anime = media_label_rect(&output, "Anime");
            let manga = media_label_rect(&output, "Manga");
            let query = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text)
                        if text.galley.text() == "topbar-query" && text.pos.y < 72.0 =>
                    {
                        Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                    }
                    _ => None,
                })
                .expect("Topbar search field");
            assert!(anime.right() < manga.left(), "{view:?} at {width}");
            assert!(manga.right() < query.left(), "{view:?} at {width}");
            assert!(
                (manga.center().y - query.center().y).abs() < 12.0,
                "{view:?} at {width}: Manga {manga:?}, Search {query:?}"
            );
            assert!(anime.top() >= 0.0 && manga.bottom() <= 72.0);
            if view == View::Library {
                let all = media_label_rect(&output, "All media");
                assert!(all.right() < anime.left());
                assert!(all.bottom() <= 72.0);
            }
            for shape in &output.shapes {
                if let egui::Shape::Text(text) = &shape.shape {
                    if text.pos.y < 72.0 {
                        assert!(text.pos.x >= 0.0, "{view:?} at {width}");
                        assert!(
                            text.pos.x + text.galley.size().x <= width + 1.0,
                            "{view:?} topbar overflow at {width}: {}",
                            text.galley.text()
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn topbar_media_selectors_are_absent_on_other_pages() {
    for view in [
        View::Detail,
        View::Characters,
        View::Studios,
        View::Statistics,
        View::Account,
        View::Settings,
    ] {
        let mut app = app();
        app.view = view;
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        for width in [640.0, 800.0, 1100.0, 1560.0] {
            render_media_topbar(&mut app, &ctx, width, vec![], false);
            let output = render_media_topbar(&mut app, &ctx, width, vec![], false);
            assert!(
                !output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Text(text)
                        if ["Anime", "Manga", "All media", "Browse"].contains(&text.galley.text()))),
                "Unexpected media selector on {view:?} at {width}"
            );
        }
    }
}

#[test]
fn topbar_home_manga_reloads_feeds_without_changing_other_page_filters() {
    use super::super::data::{BrowseMedia, Feed};
    let mut app = app();
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let search = app.search_filters.clone();
    let discover = app.discover_filters.clone();
    let generations: Vec<_> = [List::Trending, List::Popular, List::Upcoming]
        .map(|list| app.listings[&list].generation)
        .into();
    click_media_topbar(&mut app, &ctx, "Manga");
    assert_eq!(app.view, View::Home);
    assert_eq!(app.home_media(), BrowseMedia::Manga);
    for ((list, feed), generation) in [
        (List::Trending, Feed::Trending),
        (List::Popular, Feed::Popular),
        (List::Upcoming, Feed::Upcoming),
    ]
    .into_iter()
    .zip(generations)
    {
        assert_eq!(
            app.listings[&list].request,
            Some(Request::feed_for(feed, BrowseMedia::Manga))
        );
        assert!(app.listings[&list].generation > generation);
    }
    assert_eq!(app.search_filters, search);
    assert_eq!(app.discover_filters, discover);
}

#[test]
fn topbar_library_media_selector_updates_collection_status_labels() {
    let mut app = app();
    app.view = View::Library;
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let search = app.search_filters.clone();
    let discover = app.discover_filters.clone();
    for (selector, status) in [
        ("Manga", "Reading"),
        ("Anime", "Watching"),
        ("All media", "Watching / Reading"),
    ] {
        click_media_topbar(&mut app, &ctx, selector);
        render_media_topbar(&mut app, &ctx, 1100.0, vec![], true);
        let output = render_media_topbar(&mut app, &ctx, 1100.0, vec![], true);
        assert!(
            output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text() == format!("{status}  0"))),
            "Missing collection status {status} after selecting {selector}"
        );
        assert_eq!(app.view, View::Library);
        assert_eq!(app.search_filters, search);
        assert_eq!(app.discover_filters, discover);
    }
}

#[test]
fn forward_roundtrip_breadcrumbs_branching_and_empty_stacks() {
    let mut app = app();
    let ctx = egui::Context::default();
    app.go_back(&ctx);
    app.go_forward(&ctx);
    assert_eq!(app.view, View::Home);
    for view in [View::Library, View::Statistics, View::Account] {
        app.visit(view);
    }
    app.jump_to_breadcrumb(&ctx, View::Home, Some(0));
    assert!(app.history.is_empty());
    assert_eq!(app.forward_history.len(), 3);
    for view in [View::Library, View::Statistics, View::Account] {
        app.go_forward(&ctx);
        assert_eq!(app.view, view);
    }
    app.go_forward(&ctx);
    assert_eq!(app.history.len(), 3);
    app.go_back(&ctx);
    app.visit(View::Settings);
    assert!(app.forward_history.is_empty());
    app.go_forward(&ctx);
    assert_eq!(app.view, View::Settings);
}

#[test]
fn forward_restores_loaded_search_pages_filters_and_scroll_key() {
    let mut app = app();
    let ctx = egui::Context::default();
    app.query = "First".into();
    app.search(&ctx);
    app.query = "Second".into();
    app.search_filters.genre = "Fantasy".into();
    app.search(&ctx);
    let generation = app.listings[&List::Search].generation;
    app.accept(Message::Listing {
        list: List::Search,
        generation,
        page: 1,
        result: Ok(SearchPage {
            items: vec![AnimePage {
                id: 42,
                ..Default::default()
            }],
            has_next_page: true,
            ..Default::default()
        }),
    });
    app.listings.get_mut(&List::Search).unwrap().page = 3;
    let key = app.navigation_key();
    app.go_back(&ctx);
    assert_eq!(app.query, "First");
    app.go_forward(&ctx);
    assert_eq!(app.query, "Second");
    assert_eq!(app.search_filters.genre, "Fantasy");
    assert_eq!(app.navigation_key(), key);
    let listing = &app.listings[&List::Search];
    assert_eq!(listing.page, 3);
    assert_eq!(listing.items[0].id, 42);
    assert!(listing.has_next_page);
    assert!(!listing.loading);
    assert!(listing.generation > generation);
}

#[test]
fn forward_restores_character_and_studio_routes_and_in_page_branches() {
    use super::super::markdown::Target;
    use zanui::backend::studios::Studio;
    let mut app = app();
    let ctx = egui::Context::default();
    app.follow_markdown_link(&ctx, Target::Character(7));
    let character_key = app.navigation_key();
    app.visit(View::Studios);
    app.studios.open_studio(
        &ctx,
        Studio {
            id: 42,
            name: "Studio".into(),
            ..Default::default()
        },
    );
    let studio_key = app.navigation_key();
    app.go_back(&ctx);
    assert_eq!(app.navigation_key(), character_key);
    app.go_forward(&ctx);
    assert_eq!(app.navigation_key(), studio_key);
    app.go_back(&ctx);
    app.follow_markdown_link(&ctx, Target::Character(8));
    assert!(app.forward_history.is_empty());
    app.go_back(&ctx);
    app.go_forward(&ctx);
    assert_eq!(app.characters.scroll_key(), "character-8");
}

#[test]
fn forward_history_survives_refresh_and_compact_topbar_smoke() {
    let mut app = app();
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    app.visit(View::Library);
    app.go_back(&ctx);
    app.refresh_current_area(&ctx);
    assert_eq!(app.forward_history.len(), 1);
    assert!(app.history.is_empty());
    for width in [640.0, 800.0, 1100.0] {
        let output = crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 300.0),
                )),
                ..Default::default()
            },
            |ctx| ctx.root_ui(|ui| app.topbar(ui)),
        );
        for shape in &output.shapes {
            if let egui::Shape::Text(text) = &shape.shape {
                assert!(text.pos.x >= 0.0);
                assert!(
                    text.pos.x + text.galley.size().x <= width + 1.0,
                    "topbar overflow at {width}: {}",
                    text.galley.job.text
                );
            }
        }
        assert_eq!(app.forward_history.len(), 1);
    }
}

#[test]
fn forward_shortcut_dispatches_default_custom_and_unbound() {
    use zanui::backend::shortcuts::{Action, Binding};
    let mut app = app();
    let ctx = egui::Context::default();
    for key in [egui::Key::ArrowRight, egui::Key::F] {
        app.visit(View::Library);
        app.go_back(&ctx);
        app.workspace
            .shortcuts
            .set(
                Action::Forward,
                Some(Binding {
                    key: key.name().into(),
                    alt: true,
                    ..Default::default()
                }),
            )
            .unwrap();
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::ALT,
                }],
                ..Default::default()
            },
            |ctx| app.shortcuts(ctx),
        );
        assert_eq!(app.view, View::Library);
    }
    app.go_back(&ctx);
    app.workspace.shortcuts.set(Action::Forward, None).unwrap();
    crate::frontend::tests::run_pass(
        &ctx,
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::F,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::ALT,
            }],
            ..Default::default()
        },
        |ctx| app.shortcuts(ctx),
    );
    assert_eq!(app.view, View::Home);
}

#[test]
fn manual_library_is_a_separate_destination_in_navigation_history() {
    let mut app = app();
    let ctx = egui::Context::default();
    app.navigate(&ctx, View::Library);
    let library_key = app.navigation_key();
    app.navigate(&ctx, View::ManualLibrary);
    assert_ne!(app.navigation_key(), library_key);
    assert_eq!(label(app.view), tr!(manual_library));
    app.go_back(&ctx);
    assert_eq!(app.view, View::Library);
    app.go_forward(&ctx);
    assert_eq!(app.view, View::ManualLibrary);
}

#[test]
fn manual_detail_history_never_enters_the_catalog_detail_view() {
    let mut app = app();
    let ctx = egui::Context::default();
    let id = i32::MAX as u32 + 1;
    app.navigate(&ctx, View::ManualLibrary);
    app.open_manual_entry(Some(id));
    assert_eq!(app.view, View::ManualLibrary);
    assert_eq!(app.manual_library.detail_id(), Some(id));
    assert!(app.detail.is_none());
    app.go_back(&ctx);
    assert_eq!(app.manual_library.detail_id(), None);
    app.go_forward(&ctx);
    assert_eq!(app.manual_library.detail_id(), Some(id));
    app.navigate(&ctx, View::Home);
    app.navigate(&ctx, View::ManualLibrary);
    assert_eq!(app.manual_library.detail_id(), None);
    app.go_back(&ctx);
    assert_eq!(app.view, View::Home);
}

#[test]
fn manual_actions_appear_to_the_left_of_search_in_the_topbar() {
    let mut app = app();
    app.view = View::ManualLibrary;
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let viewport = render_media_topbar(&mut app, &ctx, 1200.0, vec![], false);
    let add = media_label_rect(&viewport, tr!(add_manually));
    let all = media_label_rect(&viewport, "All media");
    let submit = media_label_rect(&viewport, tr!(search));
    assert!(add.right() < all.left() && all.right() < submit.left());
    assert!(add.bottom() < 72.0);

    let compact = render_media_topbar(&mut app, &ctx, 440.0, vec![], false);
    let filter = media_label_rect(&compact, tr!(all_media));
    let submit = media_label_rect(&compact, tr!(search));
    assert!(filter.left() >= 0.0 && filter.right() < submit.left());
    assert!(submit.right() < 440.0);
}

#[test]
fn page_cycle_follows_sidebar_wraps_and_uses_detail_origin() {
    for (index, view) in PAGE_ORDER.into_iter().enumerate() {
        let next = PAGE_ORDER[(index + 1) % PAGE_ORDER.len()];
        let previous = PAGE_ORDER[(index + PAGE_ORDER.len() - 1) % PAGE_ORDER.len()];
        assert_eq!(cycle_page(view, View::Home, false), next);
        assert_eq!(cycle_page(view, View::Home, true), previous);
        assert_eq!(cycle_page(View::Detail, view, false), next);
        assert_eq!(cycle_page(View::Detail, view, true), previous);
    }
    assert_eq!(
        cycle_page(View::Detail, View::Detail, false),
        View::Discover
    );
    assert_eq!(cycle_page(View::Detail, View::Detail, true), View::Settings);
    let mut app = app();
    app.view = View::Detail;
    assert_eq!(app.navigation_origin(), View::Home);
    app.view = View::Library;
    app.visit(View::Detail);
    assert_eq!(app.navigation_origin(), View::Library);
}

#[test]
fn page_cycle_dispatches_default_and_custom_bindings() {
    use zanui::backend::shortcuts::{Action, Binding};
    let mut app = app();
    let ctx = egui::Context::default();
    app.view = View::Account;
    for (key, modifiers, expected) in [
        (egui::Key::Tab, egui::Modifiers::COMMAND, View::Settings),
        (egui::Key::Tab, egui::Modifiers::COMMAND, View::Home),
        (
            egui::Key::Tab,
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
            View::Settings,
        ),
    ] {
        let ctx = egui::Context::default();
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            },
            |ctx| app.shortcuts(ctx),
        );
        assert_eq!(app.view, expected);
    }
    app.workspace
        .shortcuts
        .set(
            Action::NextPage,
            Some(Binding {
                key: "N".into(),
                alt: true,
                ..Default::default()
            }),
        )
        .unwrap();
    crate::frontend::tests::run_pass(
        &ctx,
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::N,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::ALT,
            }],
            ..Default::default()
        },
        |ctx| app.shortcuts(ctx),
    );
    assert_eq!(app.view, View::Home);
}

#[test]
fn f5_refreshes_the_current_view_and_respects_unbinding() {
    use crate::frontend::List;
    use zanui::backend::shortcuts::Action;

    let mut app = app();
    app.view = View::Discover;
    let press_f5 = |app: &mut Zanui| {
        let ctx = egui::Context::default();
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::F5,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| app.shortcuts(ctx),
        );
    };
    app.workspace.shortcuts.set(Action::Refresh, None).unwrap();
    app.workspace.shortcuts.normalize();
    press_f5(&mut app);
    assert!(!app.listings[&List::Discover].loading);

    app.workspace.shortcuts.0.remove(Action::Refresh.id());
    app.workspace.shortcuts.normalize();
    press_f5(&mut app);
    assert!(app.listings[&List::Discover].loading);
    assert_eq!(app.view, View::Discover);
    assert!(app.history.is_empty());
}

fn app() -> Zanui {
    Zanui::empty(Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    ))
}

#[test]
fn in_page_changes_update_scroll_keys_without_restarting_page_fades() {
    use super::super::{collection::Section, widgets::page_opacity};
    let mut app = app();
    let ctx = egui::Context::default();
    let opacity_at = |app: &Zanui, time| {
        let mut opacity = 0.0;
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                time: Some(time),
                ..Default::default()
            },
            |ctx| opacity = page_opacity(ctx, app.page_transition_key()),
        );
        opacity
    };

    let assert_entrance = |app: &Zanui, start| {
        assert!(opacity_at(app, start) < 1.0);
        for frame in 1..20 {
            opacity_at(app, start + f64::from(frame) / 60.0);
        }
        assert_eq!(opacity_at(app, start + 0.35), 1.0);
    };

    app.visit(View::Discover);
    assert_entrance(&app, 0.0);
    let scroll_key = app.navigation_key();
    app.genre = "Fantasy".into();
    app.discover(&ctx);
    assert_ne!(app.navigation_key(), scroll_key);
    assert_eq!(opacity_at(&app, 1.1), 1.0);

    app.query = "First".into();
    app.search(&ctx);
    assert_entrance(&app, 2.0);
    let scroll_key = app.navigation_key();
    app.search_filters.genre = "Fantasy".into();
    app.search(&ctx);
    assert_ne!(app.navigation_key(), scroll_key);
    assert_eq!(opacity_at(&app, 3.1), 1.0);
    app.clear_search();
    assert_eq!(opacity_at(&app, 3.2), 1.0);

    app.visit(View::Library);
    assert_entrance(&app, 4.0);
    let scroll_key = app.navigation_key();
    app.workspace.collection.set_section(Section::UpNext);
    assert_ne!(app.navigation_key(), scroll_key);
    assert_eq!(opacity_at(&app, 5.1), 1.0);

    app.visit(View::Studios);
    assert_entrance(&app, 6.0);
    let scroll_key = app.navigation_key();
    app.studios.search_name(&ctx, "Studio");
    assert_ne!(app.navigation_key(), scroll_key);
    assert_eq!(opacity_at(&app, 7.1), 1.0);
    app.studios.open_studio(
        &ctx,
        zanui::backend::studios::Studio {
            id: 42,
            name: "Studio".into(),
            ..Default::default()
        },
    );
    assert!(opacity_at(&app, 7.2) < 1.0);
}

#[test]
fn going_back_restores_full_opacity_without_disabling_forward_fades() {
    let mut app = app();
    let ctx = egui::Context::default();
    let mut opacity = 0.0;
    app.visit(View::Settings);
    crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
        opacity = super::super::widgets::page_opacity(ctx, app.page_transition_key());
    });
    assert!(opacity < 1.0);
    crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
        app.go_back(ctx);
        opacity = super::super::widgets::page_opacity(ctx, app.page_transition_key());
    });
    assert_eq!(opacity, 1.0);
    crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
        opacity = super::super::widgets::page_opacity(ctx, app.page_transition_key());
    });
    assert_eq!(opacity, 1.0);
    app.visit(View::Settings);
    crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
        opacity = super::super::widgets::page_opacity(ctx, app.page_transition_key());
    });
    assert!(opacity < 1.0);
}

#[test]
fn markdown_links_preserve_cross_page_history_and_ignore_self_links() {
    use super::super::markdown::Target;
    let mut app = app();
    let ctx = egui::Context::default();
    app.follow_markdown_link(&ctx, Target::Anime(42));
    app.detail.as_mut().unwrap().loading = false;
    app.follow_markdown_link(&ctx, Target::Anime(42));
    assert_eq!(app.history.len(), 1);
    app.follow_markdown_link(&ctx, Target::Character(121101));
    assert_eq!(app.view, View::Characters);
    assert_eq!(app.characters.scroll_key(), "character-121101");
    app.follow_markdown_link(&ctx, Target::Character(121101));
    assert_eq!(app.history.len(), 2);
    app.follow_markdown_link(&ctx, Target::Character(2));
    app.follow_markdown_link(&ctx, Target::Anime(84));
    assert_eq!(app.view, View::Detail);
    assert_eq!(app.detail.as_ref().unwrap().page.id, 84);
    assert_eq!(app.history.len(), 4);
    app.go_back(&ctx);
    assert_eq!(app.view, View::Characters);
    assert_eq!(app.characters.scroll_key(), "character-2");
    app.go_back(&ctx);
    assert_eq!(app.characters.scroll_key(), "character-121101");
    app.go_back(&ctx);
    assert_eq!(app.view, View::Detail);
    assert_eq!(app.detail.as_ref().unwrap().page.id, 42);
    app.go_back(&ctx);
    assert_eq!(app.view, View::Home);
    assert!(app.history.is_empty());
    app.refreshing_cache = true;
    app.follow_markdown_link(&ctx, Target::Character(7));
    assert_eq!(app.view, View::Home);
    assert!(app.history.is_empty());
}

#[test]
fn manga_links_preserve_kind_and_history_without_duplicate_self_navigation() {
    use super::super::markdown::Target;
    use zanui::backend::cache::MediaKind;
    let mut app = app();
    let ctx = egui::Context::default();
    app.follow_markdown_link(&ctx, Target::Anime(42));
    app.detail.as_mut().unwrap().loading = false;
    app.follow_markdown_link(&ctx, Target::Manga(84));
    let page = &app.detail.as_ref().unwrap().page;
    assert_eq!(page.id, 84);
    assert_eq!(page.media_type, Some(MediaKind::Manga));
    assert_eq!(page.url, "https://anilist.co/manga/84");
    app.detail.as_mut().unwrap().loading = false;
    let history_len = app.history.len();
    app.follow_markdown_link(&ctx, Target::Manga(84));
    assert_eq!(app.history.len(), history_len);
    app.go_back(&ctx);
    assert_eq!(app.detail.as_ref().unwrap().page.id, 42);
    app.go_forward(&ctx);
    assert_eq!(
        app.detail.as_ref().unwrap().page.media_type,
        Some(MediaKind::Manga)
    );
    app.refreshing_cache = true;
    app.follow_markdown_link(&ctx, Target::Manga(126));
    assert_eq!(app.detail.as_ref().unwrap().page.id, 84);
}

#[test]
fn anime_history_restores_each_title_and_does_not_record_refreshes() {
    let mut app = app();
    let ctx = egui::Context::default();
    let first = Arc::new(AnimePage {
        id: 42,
        title: "First anime".into(),
        ..Default::default()
    });
    app.open(&ctx, Arc::clone(&first));
    assert_eq!(app.history.len(), 1);
    app.open(&ctx, first);
    assert_eq!(app.history.len(), 1);
    app.detail.as_mut().unwrap().loading = false;
    app.open(
        &ctx,
        Arc::new(AnimePage {
            id: 84,
            ..Default::default()
        }),
    );
    app.detail.as_mut().unwrap().loading = false;
    app.open(
        &ctx,
        Arc::new(AnimePage {
            id: 126,
            ..Default::default()
        }),
    );
    app.go_back(&ctx);
    assert_eq!(app.detail.as_ref().unwrap().page.id, 84);
    assert_eq!(app.history.len(), 2);
    app.go_back(&ctx);
    assert_eq!(app.detail.as_ref().unwrap().page.id, 42);
    assert_eq!(app.history.len(), 1);
    app.go_back(&ctx);
    assert_eq!(app.view, View::Home);
    assert!(app.history.is_empty());
    app.go_back(&ctx);
    assert_eq!(app.view, View::Home);
}

#[test]
fn back_restores_search_results_and_rejects_late_responses() {
    let mut app = app();
    let ctx = egui::Context::default();
    app.query = "First search".into();
    app.search(&ctx);
    let first_generation = app.listings[&List::Search].generation;
    app.accept(Message::Listing {
        list: List::Search,
        generation: first_generation,
        page: 1,
        result: Ok(SearchPage {
            items: vec![AnimePage {
                id: 1,
                ..Default::default()
            }],
            has_next_page: true,
            ..Default::default()
        }),
    });
    app.query = "Second search".into();
    app.search(&ctx);
    let second_generation = app.listings[&List::Search].generation;
    app.go_back(&ctx);
    assert_eq!(app.view, View::Search);
    assert_eq!(app.query, "First search");
    assert_eq!(app.listings[&List::Search].items[0].id, 1);
    assert!(app.listings[&List::Search].has_next_page);
    assert_eq!(app.listings[&List::Search].page, 1);
    app.accept(Message::Listing {
        list: List::Search,
        generation: second_generation,
        page: 1,
        result: Ok(SearchPage {
            items: vec![AnimePage {
                id: 2,
                ..Default::default()
            }],
            ..Default::default()
        }),
    });
    assert_eq!(app.listings[&List::Search].items[0].id, 1);
}

#[test]
fn discover_breadcrumb_jumps_directly_to_the_previous_listing() {
    let mut app = app();
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    app.visit(View::Discover);
    app.open(
        &ctx,
        Arc::new(AnimePage {
            id: 42,
            ..Default::default()
        }),
    );
    app.detail.as_mut().unwrap().loading = false;
    app.open(
        &ctx,
        Arc::new(AnimePage {
            id: 84,
            ..Default::default()
        }),
    );
    let path = app.breadcrumbs();
    assert_eq!(
        path.iter().map(|(view, _)| *view).collect::<Vec<_>>(),
        vec![View::Home, View::Discover, View::Detail]
    );
    let render = |app: &mut Zanui, events| {
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100.0, 300.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| ctx.root_ui(|ui| app.topbar(ui)),
        )
    };
    render(&mut app, vec![]);
    let output = render(&mut app, vec![]);
    let pointer = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == "Discover" => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("Discover breadcrumb");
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
    assert_eq!(app.view, View::Discover);
    assert_eq!(app.history.len(), 1);
    let home = app.breadcrumbs()[0];
    app.jump_to_breadcrumb(&ctx, home.0, home.1);
    assert_eq!(app.view, View::Home);
    assert!(app.history.is_empty());
}

#[test]
fn go_back_button_pops_history_on_click() {
    let mut app = app();
    app.visit(View::Settings);
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let render = |app: &mut Zanui, events| {
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1100.0, 300.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| ctx.root_ui(|ui| app.topbar(ui)),
        )
    };
    render(&mut app, vec![]);
    let output = render(&mut app, vec![]);
    let pointer = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == "Go back" => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("Go back button");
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
    assert_eq!(app.view, View::Home);
    assert!(app.history.is_empty());
    let output = render(&mut app, vec![]);
    let pointer = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == "Go forward" => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("Go forward button");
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
    assert_eq!(app.view, View::Settings);
    assert!(app.forward_history.is_empty());
    assert_eq!(app.history.len(), 1);
}

#[test]
fn shortcuts_custom_navigation_and_one_action_per_frame() {
    use zanui::backend::shortcuts::{Action, Binding};
    let mut app = app();
    let ctx = egui::Context::default();
    app.workspace
        .shortcuts
        .set(
            Action::Account,
            Some(Binding {
                key: "B".into(),
                command: false,
                alt: true,
                shift: true,
            }),
        )
        .unwrap();
    crate::frontend::tests::run_pass(
        &ctx,
        egui::RawInput {
            events: vec![
                egui::Event::Key {
                    key: egui::Key::B,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers {
                        alt: true,
                        shift: true,
                        ..Default::default()
                    },
                },
                egui::Event::Key {
                    key: egui::Key::Num1,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::ALT,
                },
            ],
            ..Default::default()
        },
        |ctx| {
            app.shortcuts(ctx);
        },
    );
    assert_eq!(app.view, View::Account);
}
