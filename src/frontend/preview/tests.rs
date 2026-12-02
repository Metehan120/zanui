use eframe::egui::{RichText, vec2};

use crate::frontend::{images::Images, markdown, tests::run_ui, theme::BACKGROUND, widgets};

use super::{
    view::{anime_header, anime_heading, preview_card_frame, preview_card_glass},
    *,
};

#[test]
fn description_cache_tracks_raw_text_and_spoiler_mode() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap(),
    );
    let mut preview = Preview::new(runtime);
    let ctx = egui::Context::default();
    let raw = "Before ~!secret!~ after";
    let render = |preview: &mut Preview, text: &str, character| {
        run_ui(&ctx, egui::RawInput::default(), |ui| {
            preview.description(ui, text, character);
        });
    };
    render(&mut preview, raw, true);
    let prepared = &preview.prepared_description.as_ref().unwrap().3;
    assert!(prepared.contains("[Spoiler hidden]"));
    assert!(!prepared.contains("secret"));
    let pointer = prepared.as_ptr();
    render(&mut preview, raw, true);
    assert_eq!(
        preview.prepared_description.as_ref().unwrap().3.as_ptr(),
        pointer
    );
    preview.show_spoilers = true;
    render(&mut preview, raw, true);
    assert!(
        preview
            .prepared_description
            .as_ref()
            .unwrap()
            .3
            .contains("secret")
    );
    render(&mut preview, "Changed", true);
    assert_eq!(
        preview.prepared_description.as_ref().unwrap().3,
        markdown::source("Changed")
    );
    render(&mut preview, raw, false);
    assert_eq!(
        preview.prepared_description.as_ref().unwrap().3,
        markdown::source(raw)
    );
}

#[test]
fn preview_relation_labels_are_right_aligned_and_cards_follow_glass_preference() {
    for width in [220.0, 700.0] {
        for glass in [false, true] {
            let runtime = Arc::new(
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap(),
            );
            let mut preview = Preview::new(Arc::clone(&runtime));
            let mut images = Images::new(runtime);
            images.set_paused(true);
            preview.relations[0].items.push(AnimePage {
                id: 1,
                title: "Short title".into(),
                ..Default::default()
            });
            let ctx = egui::Context::default();
            let mut expected_fill = egui::Color32::TRANSPARENT;
            let output = run_ui(&ctx, egui::RawInput::default(), |ui| {
                ui.set_width(width);
                expected_fill = preview_card_frame(ui, glass).fill;
                preview.relation_cards(ui, &mut images, glass);
            });
            let card = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if rect.fill == expected_fill && rect.rect.width() > width - 10.0 =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .expect("relation card frame");
            let label = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "Prequel" => {
                        Some(text.pos.x + text.galley.size().x)
                    }
                    _ => None,
                })
                .expect("relation label");
            assert!(
                (card.right() - 8.0 - label).abs() < 3.0,
                "label {label}, card {card:?}"
            );
            assert_eq!(expected_fill.a() < 255, glass);
        }
    }
}

#[test]
fn preview_portrait_card_scope_keeps_parent_visuals_unchanged() {
    for glass in [false, true] {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let mut images = Images::new(runtime);
        images.set_paused(true);
        let ctx = egui::Context::default();
        let mut parent_fill = egui::Color32::TRANSPARENT;
        let mut card_fill = egui::Color32::TRANSPARENT;
        let output = run_ui(&ctx, egui::RawInput::default(), |ui| {
            parent_fill = ui.visuals().widgets.inactive.bg_fill;
            ui.scope(|ui| {
                if glass {
                    preview_card_glass(ui);
                }
                card_fill = widgets::contextual_panel(ui).fill;
                super::super::characters::widgets::portrait_card(
                    ui,
                    &mut images,
                    ("test", 1),
                    200.0,
                    "Character",
                    "",
                    "",
                    "",
                );
            });
            assert_eq!(ui.visuals().widgets.inactive.bg_fill, parent_fill);
        });
        assert_eq!(card_fill.a() < 255, glass);
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == card_fill && rect.rect.width() > 190.0)));
    }
}

#[test]
fn preview_long_title_adaptive_cover_is_stable_and_responsive() {
    for (width, long) in [440.0, 600.0, 1000.0]
        .into_iter()
        .flat_map(|width| [(width, true), (width, false)])
    {
        let ctx = egui::Context::default();
        let mut sizes = Vec::new();
        let heading = |ui: &mut egui::Ui| {
            ui.label(
                RichText::new(if long {
                    "An extraordinarily long anime title with many words ".repeat(8)
                } else {
                    "Short title".into()
                })
                .size(28.0),
            );
        };
        for _ in 0..3 {
            let mut calls = 0;
            run_ui(&ctx, egui::RawInput::default(), |ui| {
                ui.scope(|ui| {
                    ui.set_width(width);
                    let origin = ui.cursor().min;
                    let mut title_left = 0.0;
                    anime_header(
                        ui,
                        |ui| {
                            heading(ui);
                            ui.label("Edit your library...");
                            ui.button("Add to library").clicked();
                        },
                        |ui| {
                            calls += 1;
                            title_left = ui.cursor().min.x;
                            heading(ui);
                            ui.label("Edit your library...");
                            ui.button("Add to library").clicked();
                        },
                        |ui, size| {
                            assert!((ui.cursor().min.x - origin.x).abs() < 0.01);
                            sizes.push(size);
                            ui.allocate_space(size);
                        },
                    );
                    let size = sizes.last().unwrap();
                    assert!((title_left - origin.x - size.x - 16.0).abs() < 0.01);
                });
            });
            assert_eq!(calls, 1, "interactive controls must render once");
        }
        assert_eq!(
            sizes[0], sizes[2],
            "layout must not feed back between frames"
        );
        let size = sizes[2];
        if long {
            assert!(size.x > 136.0);
        } else {
            assert_eq!(size.x, 136.0);
        }
        assert!(size.x <= 240.0 && size.x <= width * 0.34 + 0.01);
        assert!((size.y / size.x - 1.42).abs() < 0.001);
    }
}

#[test]
fn preview_cover_includes_library_row_without_replaying_tools() {
    for width in [440.0, 600.0, 1000.0] {
        for repeats in [1, 4, 16] {
            for existing in [false, true] {
                let ctx = egui::Context::default();
                super::super::configure_style(&ctx);
                let page = AnimePage {
                    id: 42,
                    ..Default::default()
                };
                let mut library = zanui::backend::library::Library::default();
                if existing {
                    library.add(&page);
                }
                super::super::card_menu::prepare(&ctx, &library, 0, true);
                let heading = |ui: &mut egui::Ui| {
                    ui.label(
                        RichText::new("An anime title with many words ".repeat(repeats)).size(28.0),
                    );
                    ui.label("TV · Finished · 24 episodes");
                };
                let mut sizes = Vec::new();
                for _ in 0..3 {
                    let mut calls = 0;
                    run_ui(&ctx, egui::RawInput::default(), |ui| {
                        ui.set_width(width);
                        let origin = ui.cursor().min;
                        let mut text_left = 0.0;
                        let mut column_height = 0.0;
                        anime_header(
                            ui,
                            |ui| {
                                heading(ui);
                                super::super::card_menu::measure_library_actions(ui, &page);
                            },
                            |ui| {
                                calls += 1;
                                text_left = ui.cursor().min.x;
                                heading(ui);
                                super::super::card_menu::library_actions(ui, &page);
                                column_height = ui.min_rect().height();
                            },
                            |ui, size| {
                                assert_eq!(ui.cursor().min.x, origin.x);
                                sizes.push(size);
                                ui.allocate_space(size);
                            },
                        );
                        let size = *sizes.last().unwrap();
                        let cap = (width * 0.34).clamp(136.0, 240.0);
                        assert!((text_left - origin.x - size.x - 16.0).abs() < 0.01);
                        assert!(size.x <= cap);
                        assert!(
                            size.y + 0.01 >= column_height || (size.x - cap).abs() < 0.01,
                            "cover must include the library row unless capped: {size:?}, column={column_height}"
                        );
                    });
                    assert_eq!(calls, 1);
                    assert!(crate::frontend::card_menu::take(&ctx).is_none());
                }
                assert_eq!(sizes[0], sizes[2], "first-frame geometry must be stable");
            }
        }
    }
}

#[test]
fn preview_more_info_opens_anchored_popup_without_moving_content() {
    for width in [260.0, 600.0] {
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        let page = AnimePage {
            id: 42,
            source: Some("Original".into()),
            studios: vec!["A studio with a longer name".into()],
            popularity: Some(1234),
            genres: vec!["Adventure".into()],
            ..Default::default()
        };
        let render = |events| {
            run_ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(width, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    anime_heading(ui, &page);
                    ui.label("Content below heading");
                },
            )
        };
        let text_rect = |output: &egui::FullOutput, label: &str| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                }
                _ => None,
            })
        };
        let before = render(vec![]);
        assert!(text_rect(&before, "Source · Original").is_none());
        let pos = text_rect(&before, "More info")
            .expect("metadata disclosure")
            .center();
        for pressed in [true, false] {
            render(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        let after = render(vec![]);
        for label in [
            "Source · Original",
            "Studio · A studio with a longer name",
            "1234 tracking",
            "More info",
        ] {
            let rect = text_rect(&after, label).unwrap_or_else(|| panic!("Missing {label}"));
            assert!(
                rect.left() >= 0.0 && rect.right() <= width + 1.0,
                "{label}: {rect:?}"
            );
        }
        assert_eq!(
            text_rect(&before, "Content below heading"),
            text_rect(&after, "Content below heading")
        );
        assert!(egui::Popup::is_any_open(&ctx));
        let metadata = text_rect(&after, "Source · Original").unwrap();
        let anchor = text_rect(&after, "More info").unwrap();
        assert!(metadata.top() >= anchor.bottom());
        let pos = anchor.center();
        for pressed in [true, false] {
            render(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        assert!(text_rect(&render(vec![]), "Source · Original").is_none());
        for pressed in [true, false] {
            render(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        assert!(egui::Popup::is_any_open(&ctx));
        render(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert!(!egui::Popup::is_any_open(&ctx));
        let closed = render(vec![]);
        assert!(text_rect(&closed, "Source · Original").is_none());
        assert_eq!(
            text_rect(&before, "Content below heading"),
            text_rect(&closed, "Content below heading")
        );
    }
}

#[test]
fn preview_relations_preserve_cache_filter_and_reject_stale_navigation_results() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let ctx = egui::Context::default();
    let mut preview = Preview::new(runtime);
    preview.open(
        &ctx,
        Target::Anime(Arc::new(AnimePage {
            id: 42,
            ..Default::default()
        })),
    );
    preview.ensure_relations(&ctx, 42);
    let generation = preview.relation_generation;
    let send = |preview: &Preview, generation, finished, result| {
        preview
            .relation_sender
            .send(RelationMessage {
                generation,
                include_adult: false,
                index: 0,
                finished,
                result,
            })
            .unwrap();
    };
    send(
        &preview,
        generation,
        false,
        Ok(vec![
            AnimePage {
                id: 7,
                is_adult: Some(false),
                ..Default::default()
            },
            AnimePage {
                id: 8,
                is_adult: Some(true),
                ..Default::default()
            },
            AnimePage {
                id: 9,
                ..Default::default()
            },
        ]),
    );
    preview.poll_relations(&ctx);
    assert!(preview.loading, "relations must not finish detail loading");
    assert!(preview.relations[0].loading);
    assert_eq!(preview.relations[0].items.len(), 1);
    send(&preview, generation, true, Err("offline".into()));
    preview.poll_relations(&ctx);
    assert_eq!(
        preview.poll(&ctx),
        vec![("Preview relations failed", "offline".into())]
    );
    assert!(preview.poll(&ctx).is_empty());
    assert!(!preview.relations[0].loading);
    assert_eq!(preview.relations[0].error.as_deref(), Some("offline"));
    let related = preview.relations[0].items[0].clone();
    preview.navigate(&ctx, Target::Anime(Arc::new(related)));
    assert_eq!(preview.history.len(), 1);
    assert!(matches!(&preview.target, Some(Target::Anime(page)) if page.id == 7));
    assert!(preview.relations[0].items.is_empty());
    preview.ensure_relations(&ctx, 7);
    send(
        &preview,
        generation,
        true,
        Ok(vec![AnimePage {
            id: 99,
            is_adult: Some(false),
            ..Default::default()
        }]),
    );
    preview.poll_relations(&ctx);
    assert!(preview.relations[0].items.is_empty());
    preview.back(&ctx);
    assert!(matches!(&preview.target, Some(Target::Anime(page)) if page.id == 42));
    assert!(preview.history.is_empty());
    preview.close(&ctx);
    send(&preview, generation, true, Err("late".into()));
    preview.poll_relations(&ctx);
    assert!(!preview.is_open());
    assert!(preview.relations[0].error.is_none());
}

#[test]
fn peek_artwork_can_be_saved_and_enlarged_without_closing_the_peek() {
    use zanui::backend::cache::ImageType;

    for target in [
        Target::Anime(Arc::new(AnimePage {
            id: 42,
            title: "Artwork fixture".into(),
            image: ImageType::ImageUrl("https://example.invalid/poster.png".into()),
            banner: Some(ImageType::ImageUrl(
                "https://example.invalid/banner.png".into(),
            )),
            ..Default::default()
        })),
        Target::Character(Arc::new(community::Character {
            id: 42,
            name: "Portrait fixture".into(),
            image: "https://example.invalid/portrait.png".into(),
            ..Default::default()
        })),
    ] {
        let title = matches!(target, Target::Anime(_));
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique("zanui-reduced-motion"), true));
        let mut preview = Preview::new(Arc::clone(&runtime));
        let mut images = Images::new(runtime);
        images.set_paused(true);
        preview.target = Some(target);
        let render = |preview: &mut Preview, images: &mut Images, events| {
            let mut saved = false;
            let output = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(960.0, 800.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    // Match the application: both the shell and peek process Escape before painting.
                    preview.handle_escape(ctx);
                    saved |= matches!(
                        preview.show_with_tools(
                            ctx,
                            images,
                            &mut Default::default(),
                            false,
                            true,
                            &mut |_, _| {}
                        ),
                        Some(Outcome::SaveArtwork(_))
                    );
                },
            );
            (output, saved)
        };
        let click = |preview: &mut Preview, images: &mut Images, pos, button| {
            let (hover, _) = render(preview, images, vec![egui::Event::PointerMoved(pos)]);
            assert_eq!(hover.platform_output.cursor_icon, egui::CursorIcon::Default);
            let mut saved = false;
            for pressed in [true, false] {
                saved |= render(
                    preview,
                    images,
                    vec![egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                )
                .1;
            }
            saved
        };
        let labels = |output: &egui::FullOutput| {
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "Save as…" => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        render(&mut preview, &mut images, vec![]);
        let (page, _) = render(&mut preview, &mut images, vec![]);
        let artwork = page
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect.fill == crate::frontend::SURFACE() && rect.corner_radius.nw == 10 =>
                {
                    Some(rect.rect.center())
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(artwork.len(), if title { 2 } else { 1 });
        for pos in artwork {
            click(
                &mut preview,
                &mut images,
                pos,
                egui::PointerButton::Secondary,
            );
            let (menu, _) = render(&mut preview, &mut images, vec![]);
            let save = labels(&menu);
            assert_eq!(save.len(), 1);
            assert!(click(
                &mut preview,
                &mut images,
                save[0],
                egui::PointerButton::Primary
            ));
            assert!(preview.artwork.is_none());
            click(&mut preview, &mut images, pos, egui::PointerButton::Primary);
            assert!(preview.artwork.is_some());
            render(&mut preview, &mut images, vec![]);
            let (modal, _) = render(&mut preview, &mut images, vec![]);
            let save = labels(&modal);
            assert_eq!(save.len(), 1);
            assert!(click(
                &mut preview,
                &mut images,
                save[0],
                egui::PointerButton::Primary
            ));
            render(
                &mut preview,
                &mut images,
                [true, false]
                    .into_iter()
                    .map(|pressed| egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    })
                    .collect(),
            );
            assert!(preview.artwork.is_none());
            assert!(preview.is_open());
            render(&mut preview, &mut images, vec![]);
        }
    }
}

#[test]
fn anime_preview_characters_click_navigates_internally_without_closing() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    super::super::card_menu::prepare(&ctx, &zanui::backend::library::Library::default(), 0, true);
    let mut preview = Preview::new(Arc::clone(&runtime));
    let mut images = Images::new(runtime);
    images.set_paused(true);
    for target in [
        Target::Character(Arc::new(community::Character::default())),
        Target::Staff {
            media_id: 42,
            entries: Arc::new(Vec::new()),
        },
        Target::Anime(Arc::new(AnimePage {
            id: 42,
            title: "Cast fixture".into(),
            ..Default::default()
        })),
    ] {
        let anime = matches!(target, Target::Anime(_));
        preview.target = Some(target);
        let mut render = |events| {
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(960.0, 800.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    assert!(
                        preview
                            .show(ctx, &mut images, &mut Default::default())
                            .is_none()
                    );
                },
            )
        };
        render(vec![]);
        let output = render(vec![]);
        let button = output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Meet the characters" => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        });
        assert_eq!(button.is_some(), anime);
        if let Some(pos) = button {
            render(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                render(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            assert!(preview.is_open());
            assert!(matches!(
                preview.target,
                Some(Target::Cast { media_id: 42, .. })
            ));
            assert!(crate::frontend::card_menu::take(&ctx).is_none());
        }
    }
}

#[test]
fn preview_history_tracks_transitions_not_refreshes_and_resets_on_external_open() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let ctx = egui::Context::default();
    let mut preview = Preview::new(runtime);
    let anime = Target::Anime(Arc::new(AnimePage {
        id: 42,
        ..Default::default()
    }));
    preview.open(&ctx, anime.clone());
    preview.navigate(&ctx, cast_fixture());
    preview.load(&ctx, cast_fixture()); // Retry/pagination replaces the current entry.
    assert_eq!(preview.history.len(), 1);
    preview.navigate(
        &ctx,
        Target::Character(Arc::new(community::Character {
            id: 7,
            ..Default::default()
        })),
    );
    preview.back(&ctx);
    assert!(matches!(
        preview.target,
        Some(Target::Cast { media_id: 42, .. })
    ));
    preview.back(&ctx);
    assert!(matches!(preview.target, Some(Target::Anime(_))));
    assert!(preview.history.is_empty());
    preview.navigate(&ctx, cast_fixture());
    preview.open(&ctx, anime);
    assert!(preview.history.is_empty());
    preview.navigate(&ctx, cast_fixture());
    preview.close(&ctx);
    assert!(preview.history.is_empty());
}

fn cast_fixture() -> Target {
    Target::Cast {
        media_id: 42,
        title: "Cast fixture".into(),
        entries: Arc::new(vec![community::Character {
            id: 7,
            name: "Cast member".into(),
            ..Default::default()
        }]),
        page: 1,
        has_next_page: true,
    }
}

#[test]
fn cast_cached_results_errors_and_stale_generations() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let ctx = egui::Context::default();
    let mut preview = Preview::new(runtime);
    preview.target = Some(cast_fixture());
    preview.loading = true;
    for (generation, finished, result) in [
        (0, false, Ok(cast_fixture())),
        (
            99,
            true,
            Ok(Target::Character(Arc::new(community::Character::default()))),
        ),
    ] {
        preview
            .sender
            .send(Message {
                generation,
                finished,
                result,
            })
            .unwrap();
    }
    preview.poll(&ctx);
    assert!(preview.loading);
    assert!(matches!(
        preview.target,
        Some(Target::Cast { media_id: 42, .. })
    ));
    preview
        .sender
        .send(Message {
            generation: 0,
            finished: true,
            result: Err("offline".into()),
        })
        .unwrap();
    assert_eq!(
        preview.poll(&ctx),
        vec![("Preview failed", "offline".into())]
    );
    assert!(preview.poll(&ctx).is_empty());
    assert!(!preview.loading);
    assert_eq!(preview.error.as_deref(), Some("offline"));
    assert!(matches!(&preview.target, Some(Target::Cast { entries, .. }) if entries.len() == 1));
    preview.close(&ctx);
    preview
        .sender
        .send(Message {
            generation: 0,
            finished: true,
            result: Ok(cast_fixture()),
        })
        .unwrap();
    preview.poll(&ctx);
    assert!(!preview.is_open());
}

#[test]
fn compact_cast_layout_and_character_click_replace_only_preview() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    for dark in [false, true] {
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        ctx.set_visuals(if dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        });
        let mut preview = Preview::new(Arc::clone(&runtime));
        preview.target = Some(cast_fixture());
        let mut images = Images::new(Arc::clone(&runtime));
        images.set_paused(true);
        let mut render = |events| {
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(320.0, 700.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    assert!(
                        preview
                            .show(ctx, &mut images, &mut Default::default())
                            .is_none()
                    );
                },
            )
        };
        render(vec![]);
        let output = render(vec![]);
        let text_pos = |label: &str| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
        };
        assert!(text_pos("Open full page").is_none());
        assert!(text_pos("Open characters page").is_some());
        let pos = text_pos("Cast member").unwrap();
        assert!(pos.x < 320.0 && pos.y < 700.0);
        render(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            render(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        assert!(matches!(&preview.target, Some(Target::Character(character)) if character.id == 7));
        assert!(take_request(&ctx).is_none());
    }
}

#[test]
fn character_preview_responsive_header_and_related_navigation() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    for width in [320.0, 1000.0] {
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        let mut preview = Preview::new(Arc::clone(&runtime));
        preview.target = Some(Target::Character(Arc::new(community::Character {
            id: 7,
            name: "Preview character".into(),
            gender: "Female".into(),
            media: vec![community::CharacterMedia {
                id: 42,
                media_type: Some(zanui::backend::cache::MediaKind::Anime),
                episodes: Some(12),
                chapters: None,
                volumes: None,
                title: "Related title".into(),
                title_english: None,
                title_romaji: None,
                title_native: None,
                image: String::new(),
            }],
            ..Default::default()
        })));
        let mut images = Images::new(Arc::clone(&runtime));
        images.set_paused(true);
        let mut render = |events| {
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(width, 1100.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    assert!(
                        preview
                            .show(ctx, &mut images, &mut Default::default())
                            .is_none()
                    );
                },
            )
        };
        render(vec![]);
        let output = render(vec![]);
        let position = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap()
        };
        let name = position("Preview character");
        let about = position("About");
        assert!(about.y > name.y);
        if width < 440.0 {
            assert!(name.y > 180.0, "narrow header must stack below portrait");
        } else {
            assert!(name.x > 180.0, "wide header must sit beside portrait");
            assert!(about.y - name.y > 120.0, "About must remain below portrait");
        }
        let pos = position("Related title");
        assert!(pos.x < width && pos.y < 1100.0);
        render(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            render(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        assert!(
            matches!(&preview.target, Some(Target::Anime(page)) if page.id == 42
            && page.media_type == Some(zanui::backend::cache::MediaKind::Anime)
            && page.episodes == Some(12))
        );
        assert_eq!(preview.history.len(), 1);
        assert!(take_request(&ctx).is_none());
        preview.back(&ctx);
        assert!(matches!(&preview.target, Some(Target::Character(character)) if character.id == 7));
        assert!(preview.history.is_empty());
    }
}

#[test]
fn short_previews_use_available_height_without_overflowing_small_screens() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    for size in [vec2(320.0, 360.0), vec2(1280.0, 1000.0)] {
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        let mut preview = Preview::new(Arc::clone(&runtime));
        preview.target = Some(Target::Anime(Arc::new(AnimePage {
            title: "Short preview".into(),
            description: "A short synopsis.".into(),
            ..Default::default()
        })));
        let mut images = Images::new(Arc::clone(&runtime));
        images.set_paused(true);
        let mut output = egui::FullOutput::default();
        for frame in 0..3 {
            output = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    time: Some(frame as f64 * 0.25),
                    ..Default::default()
                },
                |ctx| {
                    preview.show(ctx, &mut images, &mut Default::default());
                },
            );
        }
        fn frame_rect(shape: &egui::Shape) -> Option<egui::Rect> {
            match shape {
                egui::Shape::Rect(rect)
                    if rect.corner_radius.nw == 16
                        && rect.fill == super::super::theme::alpha(BACKGROUND(), 224) =>
                {
                    Some(rect.rect)
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(frame_rect),
                _ => None,
            }
        }
        let frame = output
            .shapes
            .iter()
            .find_map(|shape| frame_rect(&shape.shape))
            .expect("preview frame");
        assert!(
            frame.top() >= 0.0 && frame.bottom() <= size.y + 1.0,
            "preview exceeds viewport: {frame:?}"
        );
        if size.y > 600.0 {
            assert!(
                frame.height() >= 560.0,
                "short content should not collapse the preview: {frame:?}"
            );
        }
    }
}
