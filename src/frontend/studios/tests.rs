use eframe::egui::vec2;

use super::{
    view::{studio_card, toggle_favorite},
    *,
};

#[test]
fn accepted_failure_is_reported_once_and_stale_failure_is_ignored() {
    let mut browser = browser();
    let ctx = egui::Context::default();
    browser.generation = 2;
    browser.state.listing.loading = true;
    browser.state.listing.requested_page = Some(1);
    for generation in [1, 2, 2] {
        browser
            .sender
            .send(Message {
                generation,
                page: 1,
                preview: false,
                result: Err("offline".into()),
            })
            .unwrap();
    }
    assert_eq!(
        browser.poll(&ctx),
        vec![("Studios failed", "offline".into())]
    );
    assert!(browser.poll(&ctx).is_empty());
}

fn browser() -> StudioBrowser {
    StudioBrowser::new(Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    ))
}

fn render(
    browser: &mut StudioBrowser,
    ctx: &egui::Context,
    width: f32,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    // Leave enough height for every card and the footer, even in one column.
    let height = (browser.state.listing.items.len() as f32 * 220.0 + 800.0).max(2400.0);
    render_listing_at_height(browser, ctx, width, height, events)
}

fn render_listing_at_height(
    browser: &mut StudioBrowser,
    ctx: &egui::Context,
    width: f32,
    height: f32,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    render_frame(ctx, width, height, events, |ui| {
        let right = ui.max_rect().right();
        let mut favorites = browser.state.favorite_ids.iter().copied().collect();
        browser.show_listing(ui, &mut favorites);
        assert!(
            ui.min_rect().right() <= right + 1.0,
            "Studio search overflow at {width}px (items {}, loading {}, error {:?}): {:?}",
            browser.state.listing.items.len(),
            browser.state.listing.loading,
            browser.state.listing.error,
            ui.min_rect()
        );
    })
}

fn render_frame(
    ctx: &egui::Context,
    width: f32,
    height: f32,
    events: Vec<egui::Event>,
    mut draw: impl FnMut(&mut egui::Ui),
) -> egui::FullOutput {
    crate::frontend::tests::run_pass(
        ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(width, height),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, &mut draw);
            });
        },
    )
}

fn click_label(browser: &mut StudioBrowser, ctx: &egui::Context, label: &str) {
    let output = render(browser, ctx, 1100.0, vec![]);
    let pos = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing label {label}"));
    click_at(browser, ctx, pos);
}

fn click_at(browser: &mut StudioBrowser, ctx: &egui::Context, pos: egui::Pos2) {
    for pressed in [true, false] {
        render(
            browser,
            ctx,
            1100.0,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
}

fn paints_label(output: &egui::FullOutput, label: &str) -> bool {
    output
        .shapes
        .iter()
        .any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label))
}

#[test]
fn favorites_empty_toggle_and_compact_render_do_not_request() {
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let mut browser = browser();
    click_label(&mut browser, &ctx, "Filter by favorites (0)");
    assert!(browser.state.favorites_only);
    assert!(browser.state.listing.started);
    assert!(browser.task.is_none());
    for width in [260.0, 320.0, 640.0, 1100.0] {
        let output = render(&mut browser, &ctx, width, vec![]);
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "No favorite studios yet")));
        browser.refresh_if_due(&ctx);
        assert!(browser.task.is_none());
    }
    browser.refresh_cache(&ctx);
    assert!(browser.task.is_none());
}

#[test]
fn favorites_auto_paginate_even_when_no_loaded_card_matches_the_search() {
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let mut browser = browser();
    browser.state.favorites_only = true;
    browser.sync_favorites(&(101..150).collect());
    let first_page = Listing {
        started: true,
        page: 1,
        has_next_page: true,
        items: vec![Studio {
            id: 101,
            name: "A long favorite studio name for compact layouts".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    for width in [260.0, 320.0, 640.0, 1100.0] {
        for query in ["", "not fetched yet"] {
            browser.state.search = query.into();
            browser.state.listing = first_page.clone();
            browser.refresh_if_due(&ctx);
            assert!(browser.task.is_none());

            let output = render(&mut browser, &ctx, width, vec![]);
            assert!(!paints_label(&output, "Load more favorite studios"));
            assert_eq!(browser.state.listing.requested_page, Some(2));
            assert_eq!(browser.state.listing.page, 1);
            browser.cancel();
        }
    }
}

#[test]
fn unfavorite_keeps_other_cards_and_restarts_id_pagination_explicitly() {
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let mut browser = browser();
    let mut favorites: BTreeSet<_> = (1..=50).collect();
    browser.sync_favorites(&favorites);
    browser.state.favorites_only = true;
    browser.state.listing = Listing {
        items: (1..=48)
            .map(|id| Studio {
                id,
                name: format!("Studio {id}"),
                ..Default::default()
            })
            .collect(),
        started: true,
        page: 2,
        has_next_page: true,
        fetched_at: now(),
        ..Default::default()
    };
    // An old-boundary request must not append after a heart changes the IDs.
    browser.load(&ctx, 3);
    let old_generation = browser.generation;
    toggle_favorite(&mut favorites, 1);
    browser.sync_favorites(&favorites);
    assert_eq!(
        browser
            .visible_studios()
            .iter()
            .map(|studio| studio.id)
            .collect::<Vec<_>>(),
        (2..=48).collect::<Vec<_>>()
    );
    assert_eq!(browser.state.listing.page, 0);
    assert!(browser.state.listing.has_next_page);
    assert_eq!(browser.state.listing.requested_page, None);
    assert!(!browser.is_loading());
    assert!(browser.task.is_none());
    browser
        .sender
        .send(Message {
            generation: old_generation,
            page: 3,
            preview: false,
            result: Ok(Page::Studios(StudioPage {
                items: vec![Studio {
                    id: 1,
                    ..Default::default()
                }],
                ..Default::default()
            })),
        })
        .unwrap();
    browser.poll(&ctx);
    browser.refresh_if_due(&ctx);
    render(&mut browser, &ctx, 320.0, vec![]);
    assert_eq!(browser.state.listing.items.len(), 47);
    assert!(
        browser.task.is_none(),
        "heart changes and passive rendering must not fetch"
    );

    let output = render(&mut browser, &ctx, 1100.0, vec![]);
    let refresh = studio_search_controls(&output).1.center();
    click_at(&mut browser, &ctx, refresh);
    assert_eq!(browser.state.listing.requested_page, Some(1));
    assert_eq!(
        browser.state.listing.items.len(),
        47,
        "keep cards while reloading"
    );
    browser
        .sender
        .send(Message {
            generation: browser.generation,
            page: 1,
            preview: false,
            result: Ok(Page::Studios(StudioPage {
                items: (2..=25)
                    .map(|id| Studio {
                        id,
                        ..Default::default()
                    })
                    .collect(),
                has_next_page: true,
                fetched_at: now(),
            })),
        })
        .unwrap();
    browser.poll(&ctx);
    assert_eq!(browser.state.listing.page, 1);
    assert_eq!(
        browser
            .state
            .listing
            .items
            .iter()
            .map(|studio| studio.id)
            .collect::<Vec<_>>(),
        (2..=25).collect::<Vec<_>>(),
        "new page one replaces, rather than mixes with, the old prefix"
    );
    render(&mut browser, &ctx, 1100.0, vec![]);
    assert_eq!(browser.state.listing.requested_page, Some(2));
    browser.cancel();
}

#[test]
fn favorites_use_saved_ids_search_refresh_navigation_and_generation() {
    let ctx = egui::Context::default();
    let mut browser = browser();
    let ids = (100..150).collect();
    browser.sync_favorites(&ids);
    browser.state.listing.items.push(Studio {
        id: 1,
        ..Default::default()
    });
    browser.set_favorites_only(&ctx, true);
    assert_eq!(browser.state.favorite_ids.len(), 50);
    assert!(browser.state.listing.items.is_empty());
    assert!(browser.task.is_some());
    let generation = browser.generation;
    browser
        .sender
        .send(Message {
            generation,
            page: 1,
            preview: false,
            result: Ok(Page::Studios(StudioPage {
                items: vec![Studio {
                    id: 100,
                    name: "MAPPA".into(),
                    ..Default::default()
                }],
                has_next_page: true,
                fetched_at: now(),
            })),
        })
        .unwrap();
    browser.poll(&ctx);
    assert_eq!(browser.visible_studios()[0].id, 100);
    browser.state.search = "mappa".into();
    assert_eq!(browser.visible_studios().len(), 1);
    browser.state.search = "unfetched name".into();
    assert!(browser.visible_studios().is_empty());
    assert!(browser.state.listing.has_next_page);
    browser.load(&ctx, 2);
    let snapshot = browser.snapshot();
    browser.invalidate();
    browser.restore(&ctx, snapshot, false);
    assert!(browser.state.favorites_only);
    assert_eq!(browser.state.favorite_ids.len(), 50);
    assert_eq!(browser.state.listing.fetched_at, 0);
    assert!(!browser.is_loading());
    browser.refresh_if_due(&ctx);
    assert!(browser.task.is_none());
    browser.refresh_cache(&ctx);
    assert_eq!(browser.state.listing.requested_page, Some(1));
    assert!(browser.generation > generation);
    browser.cancel();
    browser.sync_favorites(&BTreeSet::new());
    browser.poll(&ctx);
    assert!(browser.visible_studios().is_empty());
    assert!(browser.task.is_none());
}

#[test]
fn studio_listing_paginates_only_near_the_end_and_waits_for_retry() {
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let mut browser = browser();
    render(&mut browser, &ctx, 1100.0, vec![]);
    assert!(browser.task.is_none());
    click_label(&mut browser, &ctx, "Browse studios");
    assert_eq!(browser.state.listing.requested_page, Some(1));
    browser.cancel();
    browser.state.listing = Listing {
        started: true,
        page: 1,
        has_next_page: true,
        items: (1..=24)
            .map(|id| Studio {
                id,
                name: format!("Studio {id}"),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };

    render_listing_at_height(&mut browser, &ctx, 1100.0, 320.0, vec![]);
    assert_eq!(browser.state.listing.requested_page, None);
    let output = render(&mut browser, &ctx, 1100.0, vec![]);
    assert!(!paints_label(&output, "Load more studios"));
    assert_eq!(browser.state.listing.requested_page, Some(2));

    let generation = browser.generation;
    let output = render(&mut browser, &ctx, 1100.0, vec![]);
    assert!(paints_label(&output, "Loading studios…"));
    assert_eq!(browser.generation, generation, "no duplicate page request");
    browser
        .sender
        .send(Message {
            generation,
            page: 2,
            preview: false,
            result: Err("offline".into()),
        })
        .unwrap();
    browser.poll(&ctx);
    render(&mut browser, &ctx, 1100.0, vec![]);
    assert_eq!(browser.state.listing.requested_page, None);
    assert_eq!(browser.generation, generation);
    click_label(&mut browser, &ctx, "Retry");
    assert_eq!(browser.state.listing.requested_page, Some(2));
}

#[test]
fn studio_catalog_paginates_past_an_empty_nonterminal_page() {
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let mut browser = browser();
    browser.state.selected = Some(Studio {
        id: 1,
        name: "Studio".into(),
        ..Default::default()
    });
    browser.state.catalog = Listing {
        started: true,
        page: 1,
        ..Default::default()
    };
    let mut images = crate::frontend::images::Images::new(browser.runtime.clone());
    let mut favorites = BTreeSet::new();
    let mut render_catalog = |browser: &mut StudioBrowser, enabled| {
        render_frame(&ctx, 1100.0, 800.0, vec![], |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                assert!(browser.show(ui, &mut images, &mut favorites).is_none());
            });
        })
    };
    render_catalog(&mut browser, true);
    assert!(browser.task.is_none());
    browser.state.catalog.has_next_page = true;
    render_catalog(&mut browser, false);
    assert!(browser.task.is_none());
    let output = render_catalog(&mut browser, true);
    assert!(!paints_label(&output, "Load more anime"));
    assert_eq!(browser.state.catalog.requested_page, Some(2));
}

#[test]
fn studio_search_states_fit_compact_and_wide_screens_without_requests() {
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let mut browser = browser();
    for width in [260.0, 320.0, 640.0, 1100.0, 1560.0] {
        for state in 0..5 {
            browser.state.listing = Listing {
                started: true,
                ..Default::default()
            };
            browser.state.query = "An example studio search".into();
            browser.state.search = "An example studio search".into();
            match state {
                0 => browser.state.listing.loading = true,
                1 => browser.state.listing.error = Some("Connection unavailable".into()),
                2 => {},
                _ => browser.state.listing.items = (1..=7).map(|id| Studio {
                    id,
                    name: "A particularly long studio name that should wrap and stay inside its card".into(),
                    favourites: 123456,
                    is_animation_studio: id % 2 == 0,
                    ..Default::default()
                }).collect(),
            }
            if state == 4 {
                browser.state.listing.loading = true;
            }
            render(&mut browser, &ctx, width, vec![]);
            assert!(
                browser.task.is_none(),
                "passive rendering must not initiate requests"
            );
        }
    }
    assert_eq!(browser.runtime.metrics().num_alive_tasks(), 0);
}

#[test]
fn card_favourite_toggle_does_not_open_the_catalog() {
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let studio = Studio {
        id: 2,
        name: "Test Studio".into(),
        favourites: 123,
        ..Default::default()
    };
    let mut favorites = BTreeSet::new();
    let mut point = egui::Pos2::ZERO;
    let mut opened = false;
    let mut draw = |events: Vec<egui::Event>| {
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(400.0, 400.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let (card, favorite) =
                            studio_card(ui, &studio, 320.0, favorites.contains(&2));
                        point = favorite.rect.center();
                        if favorite.clicked() {
                            toggle_favorite(&mut favorites, 2);
                        } else if card.clicked() {
                            opened = true;
                        }
                    });
                });
            },
        );
        (point, favorites.contains(&2))
    };
    let (point, _) = draw(vec![]);
    for expected in [true, false] {
        let mut saved = false;
        for pressed in [true, false] {
            (_, saved) = draw(vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        assert_eq!(saved, expected);
    }
    assert!(!opened);
    assert_eq!(
        studio.favourites, 123,
        "local favourites must not change public AniList counts"
    );
}

#[test]
fn wide_search_row_fills_panel_without_stretching_vertically() {
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let mut browser = browser();
    for query in ["", "kyoto"] {
        browser.state.query = query.into();
        let output = render(&mut browser, &ctx, 1560.0, vec![]);
        let (search_panel, refresh) = studio_search_controls(&output);
        assert!(
            search_panel.height() < 200.0,
            "search controls must not stretch vertically: {search_panel:?}"
        );
        let right_inset = search_panel.right() - refresh.right();
        assert!(
            (right_inset - 16.0).abs() <= 2.0,
            "refresh should sit at the panel's right padding (query {query:?}, inset {right_inset})"
        );
    }
}

fn studio_search_controls(output: &egui::FullOutput) -> (egui::Rect, egui::Rect) {
    let rects = output.shapes.iter().filter_map(|shape| match &shape.shape {
        egui::Shape::Rect(rect) => Some(rect),
        _ => None,
    });
    let search_panel = rects
        .clone()
        .find(|rect| rect.corner_radius.nw == 12 && rect.fill == super::super::SURFACE())
        .expect("search panel")
        .rect;
    let refresh = rects
        .map(|rect| rect.rect)
        .find(|rect| {
            search_panel.contains_rect(*rect)
                && (rect.width() - 36.0).abs() <= 1.0
                && (rect.height() - 36.0).abs() <= 1.0
        })
        .expect("refresh button");
    (search_panel, refresh)
}

#[test]
fn search_submission_trims_query_and_clear_restores_popular_studios() {
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let mut browser = browser();
    browser.state.query = "  Kyoto Animation  ".into();
    click_label(&mut browser, &ctx, "Search");
    assert_eq!(browser.state.search, "Kyoto Animation");
    assert_eq!(browser.state.query, "Kyoto Animation");
    assert!(browser.state.listing.loading);
    click_label(&mut browser, &ctx, "Clear");
    assert!(browser.state.search.is_empty());
    assert!(browser.state.query.is_empty());
    assert!(browser.state.listing.loading);
}

#[test]
fn studio_result_cards_open_the_selected_catalog() {
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let mut browser = browser();
    browser.state.listing.items = vec![Studio {
        id: 2,
        name: "Test Studio".into(),
        ..Default::default()
    }];
    click_label(&mut browser, &ctx, "Test Studio");
    assert_eq!(browser.state.selected.as_ref().unwrap().id, 2);
    assert!(browser.state.catalog.loading);
}
