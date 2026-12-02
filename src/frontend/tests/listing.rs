use super::*;

#[test]
fn adult_posters_show_an_overlay_only_when_explicitly_flagged() {
    let mut app = shelf_app();
    let ctx = egui::Context::default();
    configure_style(&ctx);
    for is_adult in [None, Some(false), Some(true)] {
        let page = AnimePage {
            id: 42,
            title: "Age flag example".into(),
            is_adult,
            average_score: Some(85),
            ..Default::default()
        };
        let output = crate::frontend::tests::run_pass(&ctx, egui::RawInput::default(), |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    Zanui::anime_card(ui, &mut app.images, &page, 188.0);
                    app.detail_cover(ui, &page, 180.0);
                })
            });
        });
        let badges: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == "18+" => Some(text),
                _ => None,
            })
            .collect();
        assert_eq!(badges.len(), if is_adult == Some(true) { 2 } else { 0 });
        if let Some(badge) = badges.first() {
            let score = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == "8.5" => Some(text),
                    _ => None,
                })
                .unwrap();
            assert!(badge.pos.x + badge.galley.size().x < score.pos.x);
            assert!((badge.pos.y - score.pos.y).abs() < 1.0);
        }
    }
}

#[test]
fn clipped_grid_rows_preserve_scroll_extent_and_skip_card_shapes() {
    fn render(cull: bool, offset: f32, list: List) -> (f32, usize, Vec<(String, egui::Pos2)>) {
        let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
        app.images.set_paused(true);
        let items: Vec<_> = (1..=119)
            .map(|id| {
                Arc::new(AnimePage {
                    id,
                    title: format!("Anime {id} with a title that can span two lines"),
                    average_score: Some(85),
                    ..Default::default()
                })
            })
            .collect();
        let ctx = egui::Context::default();
        let mut height = 0.0;
        let mut shapes = 0;
        let mut visible_titles = Vec::new();
        for pass in 0..2 {
            let output = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(1000.0, 700.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            let mut scroll = egui::ScrollArea::vertical();
                            // Let egui clamp an overshoot before checking the bottom row.
                            if pass == 0 {
                                scroll = scroll.vertical_scroll_offset(offset);
                            }
                            let scroll = scroll.show(ui, |ui| {
                                if cull {
                                    app.listings.get_mut(&list).unwrap().items = items.clone();
                                    app.cards(ui, list);
                                } else {
                                    let count = columns(ui.available_width());
                                    let width = ((ui.available_width()
                                        - 16.0 * (count - 1) as f32)
                                        / count as f32)
                                        .floor()
                                        .clamp(1.0, 200.0);
                                    for row in items.chunks(count) {
                                        ui.horizontal_top(|ui| {
                                            ui.spacing_mut().item_spacing.x = 16.0;
                                            for page in row {
                                                Zanui::anime_card(ui, &mut app.images, page, width);
                                            }
                                        });
                                        ui.add_space(16.0);
                                    }
                                }
                            });
                            height = scroll.content_size.y;
                        })
                    });
                },
            );
            shapes = output.shapes.len();
            visible_titles = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text)
                        if text.galley.job.text.starts_with("Anime ")
                            && shape.clip_rect.contains(text.pos) =>
                    {
                        Some((text.galley.job.text.clone(), text.pos))
                    }
                    _ => None,
                })
                .collect();
        }
        (height, shapes, visible_titles)
    }
    for list in [List::Discover, List::Search] {
        for offset in [0.0, 2000.0, 20_000.0] {
            let (full_height, full_shapes, full_titles) = render(false, offset, list);
            let (culled_height, culled_shapes, culled_titles) = render(true, offset, list);
            assert!(
                (full_height - culled_height).abs() < 1.0,
                "scroll extent changed: {full_height} vs {culled_height}"
            );
            assert!(
                culled_shapes < full_shapes / 2,
                "offscreen cards still emit shapes: {culled_shapes} vs {full_shapes}"
            );
            assert!(!full_titles.is_empty(), "no titles at offset {offset}");
            assert_eq!(full_titles.len(), culled_titles.len());
            for ((full_title, full_pos), (culled_title, culled_pos)) in
                full_titles.iter().zip(&culled_titles)
            {
                assert_eq!(full_title, culled_title);
                assert!(full_pos.distance(*culled_pos) < 1.0);
            }
        }
    }
}

#[test]
fn title_language_changes_cards_and_details_without_mutating_metadata() {
    use zanui::backend::settings::TitleLanguage;
    let mut app = shelf_app();
    let ctx = egui::Context::default();
    configure_style(&ctx);
    let page = AnimePage {
        id: 42,
        title: "Preferred title".into(),
        title_english: Some("English title".into()),
        title_romaji: Some("Nihongo no namae".into()),
        title_native: Some("日本語の名前".into()),
        ..Default::default()
    };
    for (language, expected) in [
        (TitleLanguage::English, "English title"),
        (TitleLanguage::Romaji, "Nihongo no namae"),
    ] {
        data::set_title_language(&ctx, language);
        let output = crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(900.0, 1200.0),
                )),
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        Zanui::anime_card(ui, &mut app.images, &page, 188.0);
                        app.detail_heading(ui, &page);
                    })
                });
            },
        );
        let titles = output.shapes.iter().filter(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == expected)).count();
        assert_eq!(titles, 2);
        assert_eq!(page.title, "Preferred title");
    }
}

#[test]
fn grid_columns_fill_wide_views_without_oversized_cards() {
    for width in [320.0, 720.0, 1100.0, 1500.0, 1920.0, 2560.0] {
        let count = columns(width);
        let card = ((width - 16.0 * (count - 1) as f32) / count as f32).floor();
        assert!(card <= 200.0);
        let unused = width - (card * count as f32 + 16.0 * (count - 1) as f32);
        assert!(
            unused < count as f32,
            "Unused grid space at {width}: {unused}"
        );
    }
    assert!(columns(1920.0) > 7);
}

#[test]
fn poster_grid_is_compact_and_places_titles_below_the_artwork() {
    let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
    let items: Vec<_> = (1..=7)
        .map(|id| {
            Arc::new(AnimePage {
                id,
                title: format!("An anime with a longer title {id}"),
                ..Default::default()
            })
        })
        .collect();
    for width in [320.0, 720.0, 1100.0, 1920.0] {
        let ctx = egui::Context::default();
        configure_style(&ctx);
        for _ in 0..3 {
            let output = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(width, 4000.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            let right = ui.max_rect().right();
                            app.listings.get_mut(&List::Discover).unwrap().items = items.clone();
                            app.cards(ui, List::Discover);
                            assert!(
                                ui.min_rect().right() <= right + 1.0,
                                "Grid overflow at {width}: {:?}",
                                ui.min_rect()
                            );
                        })
                    });
                },
            );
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
            assert_eq!(cards.len(), items.len());
            for (card, item) in cards.iter().zip(&items) {
                assert!(card.width() <= 201.0, "Oversized card at {width}: {card:?}");
                assert!(
                    card.height() <= 350.0,
                    "Oversized card height at {width}: {card:?}"
                );
                let title = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.job.text == item.title => {
                            Some(text.pos)
                        }
                        _ => None,
                    })
                    .expect("Card title must be rendered");
                let poster_bottom = card.top() + 11.0 + (card.width() - 22.0) * 1.42;
                assert!(
                    title.y >= poster_bottom,
                    "Title is beside its poster at {width}: {title:?}, {card:?}"
                );
            }
        }
    }
}

#[test]
fn loading_posters_use_the_same_compact_vertical_layout() {
    let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
    app.listings.get_mut(&List::Trending).unwrap().loading = true;
    for width in [320.0, 1100.0] {
        let ctx = egui::Context::default();
        configure_style(&ctx);
        let output = crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(width, 700.0),
                )),
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let right = ui.max_rect().right();
                        app.list_feedback(ui, List::Trending, false);
                        assert!(ui.min_rect().right() <= right + 1.0);
                    })
                });
            },
        );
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
        assert!(!cards.is_empty());
        for card in cards {
            assert!(card.width() <= 201.0);
            assert!(card.height() <= 380.0);
            let caption = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if rect.fill == BORDER()
                            && rect.corner_radius.nw == 3
                            && card.contains(rect.rect.center()) =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .expect("Loading card caption");
            assert!(caption.top() >= card.top() + 11.0 + (card.width() - 22.0) * 1.42);
        }
    }
}
