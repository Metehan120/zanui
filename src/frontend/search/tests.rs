use anilist_moe::enums::media::{MediaSeason, MediaSort};

use super::*;

#[test]
fn saved_search_filters_restore_options_without_saving_the_title() {
    let draft = SearchSpec {
        media: BrowseMedia::Manga,
        query: "Private draft title".into(),
        genre: "Fantasy".into(),
        tag: " Time Manipulation ".into(),
        year: Some(2022),
        sort: MediaSort::ChaptersDesc,
        minimum_score: 75,
        ..Default::default()
    };
    let preset = saved_search_preset("Fantasy manga".into(), &draft);
    let bytes = rkyv::to_bytes::<rkyv::rancor::Error>(&preset).unwrap();
    assert!(
        !bytes
            .windows(draft.query.len())
            .any(|part| part == draft.query.as_bytes())
    );
    let preset = rkyv::from_bytes::<SearchPreset, rkyv::rancor::Error>(&bytes).unwrap();
    assert_eq!(
        search_preset_filters(&preset),
        SearchSpec {
            query: String::new(),
            tag: "Time Manipulation".into(),
            ..draft
        }
    );
}

#[test]
fn cached_suggestions_support_keyboard_completion_without_replacing_raw_queries() {
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };
    use zanui::backend::cache::{AnimePage, MediaKind, title_index::CachedTitle};

    for (disk_only, topbar, completion_key, prefix) in [false, true]
        .into_iter()
        .flat_map(|disk_only| [true, false].map(|topbar| (disk_only, topbar)))
        .flat_map(|(disk_only, topbar)| {
            [
                None,
                Some(egui::Key::Tab),
                Some(egui::Key::ArrowDown),
                Some(egui::Key::ArrowUp),
            ]
            .map(|key| (disk_only, topbar, key))
        })
        .flat_map(|(disk_only, topbar, key)| {
            [false, true].map(|prefix| (disk_only, topbar, key, prefix))
        })
    {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let mut app = Zanui::empty(runtime);
        app.view = View::Search;
        let names = if prefix {
            ["Madoka Magica: The Movie", "A Madoka Story"]
        } else {
            ["Cowboy Bebop", ""]
        };
        let titles = names
            .into_iter()
            .take(if prefix { 2 } else { 1 })
            .enumerate();
        if disk_only {
            app.disk_titles = super::super::title_match::DiskTitles::from_snapshot(
                titles
                    .map(|(id, title)| CachedTitle {
                        id: id + 1,
                        title: title.into(),
                        title_english: None,
                        title_romaji: None,
                        title_native: None,
                        synonyms: Vec::new(),
                        media_type: MediaKind::Anime,
                        is_adult: false,
                    })
                    .collect(),
            );
        } else {
            app.listings
                .get_mut(&List::Discover)
                .unwrap()
                .items
                .extend(titles.map(|(id, title)| {
                    Arc::new(AnimePage {
                        id: id + 1,
                        title: title.into(),
                        media_type: Some(MediaKind::Anime),
                        ..Default::default()
                    })
                }));
        }
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        let mut draw = |events| {
            let output = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        if topbar {
                            app.topbar(ui);
                        } else {
                            app.search_page(ui);
                        }
                    });
                },
            );
            (output, app.listings[&List::Search].request.clone())
        };
        draw(vec![]);
        let (output, _) = draw(vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().starts_with("Search anime") => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("search input hint");
        for pressed in [true, false] {
            draw(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        let typed = if prefix { "mAdOkA" } else { "Cowoby Bebop" };
        assert!(draw(vec![egui::Event::Text(typed.into())]).1.is_none());
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let (suggested, request) = draw(vec![]);
            assert!(request.is_none());
            let has_text = |label| {
                suggested.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label)
            })
            };
            let heading = if prefix {
                "Cached titles"
            } else {
                "Did you mean? · Cached title"
            };
            if has_text(heading)
                && names
                    .into_iter()
                    .take(if prefix { 2 } else { 1 })
                    .all(has_text)
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "cached suggestion missing for topbar={topbar}, disk_only={disk_only}, prefix={prefix}"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        let press = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        if let Some(key) = completion_key {
            assert!(draw(vec![press(key)]).1.is_none());
            if key == egui::Key::Tab {
                let (filled, _) = draw(vec![]);
                assert!(filled.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Text(text) if text.galley.text() == names[0]
                )));
            }
        }
        let (_, request) = draw(vec![press(egui::Key::Enter)]);
        let Some(Request::Search(spec)) = request else {
            panic!("expected submitted search for topbar={topbar}")
        };
        let expected = match completion_key {
            Some(egui::Key::ArrowUp) if prefix => names[1],
            Some(_) => names[0],
            None => typed,
        };
        assert_eq!(
            spec.query, expected,
            "topbar={topbar}, key={completion_key:?}"
        );
    }
}

fn render(
    ctx: &egui::Context,
    recent: &[SearchSpec],
    width: f32,
    events: Vec<egui::Event>,
) -> (egui::FullOutput, Option<HistoryAction>) {
    let mut action = None;
    let output = crate::frontend::tests::run_pass(
        ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 1000.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let right = ui.max_rect().right();
                    let applied = recent.first().cloned().map(Request::Search);
                    action = search_history(ui, recent, applied.as_ref(), 0.0);
                    assert!(
                        ui.min_rect().right() <= right + 1.0,
                        "history overflow at {width}px"
                    );
                });
            });
        },
    );
    (output, action)
}

#[test]
fn history_sits_beside_filters_on_wide_screens_and_stacks_compactly_on_small_screens() {
    let runtime = std::sync::Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut app = Zanui::empty(runtime);
    app.query = "Unsubmitted title".into();
    app.search_filters.tag = "Time Manipulation".into();
    app.search_filters.minimum_score = 75;
    app.search_filters.year = Some(2024);
    let draft = app.search_filters.clone();
    app.recent_searches = vec![SearchSpec {
        query: "Frieren".into(),
        ..Default::default()
    }];
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    for palette in [
        zanui::backend::settings::ThemePalette::default(),
        zanui::backend::settings::ThemePalette::light(),
    ] {
        super::super::theme::apply_palette(&ctx, &palette);
        for width in [280.0, 320.0, 560.0, 720.0, 1030.0, 1280.0, 1920.0] {
            let mut side_history = false;
            let output = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 1600.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            let right = ui.max_rect().right();
                            side_history = ui.available_width() >= 1030.0;
                            app.search_page(ui);
                            assert!(
                                ui.min_rect().right() <= right + 1.0,
                                "search page overflow at {width}px"
                            );
                        });
                    });
                },
            );
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if text.galley.text() == "Search" && text.galley.size().x > 30.0)),
            "Search action must stay readable at {width}px");
            let panels: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if rect.corner_radius.nw == 12 && rect.fill == super::super::SURFACE() =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(panels.len(), 2);
            let (filters, history) = (panels[0], panels[1]);
            if width >= 720.0 {
                assert!(
                    filters.height() < 240.0,
                    "collapsed search must stay compact: {filters:?}"
                );
            }
            if side_history {
                assert!((filters.top() - history.top()).abs() < 1.0);
                assert!(
                    (filters.height() - history.height()).abs() < 1.0,
                    "panel heights should match: {filters:?} vs {history:?}"
                );
                assert!((history.left() - filters.right() - 14.0).abs() < 1.0);
            } else {
                assert!(history.top() >= filters.bottom());
                assert!(history.top() - filters.bottom() <= 24.0);
            }
        }
    }
    super::super::configure_style(&ctx);
    assert!(app.listings[&List::Search].task.is_none());
    assert!(app.listings[&List::Search].request.is_none());
    assert_eq!(app.query, "Unsubmitted title");
    assert_eq!(app.search_filters, draft);
}

#[test]
fn expanded_filter_controls_fit_compact_and_wide_screens() {
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let mut filters = SearchSpec {
        tag: "Time Manipulation".into(),
        year: Some(2024),
        ..Default::default()
    };
    let before = filters.clone();
    for width in [260.0, 320.0, 560.0, 720.0, 1280.0] {
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 1400.0),
                )),
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let right = ui.max_rect().right();
                        assert!(!filter_controls(ui, &mut filters, 2026, false));
                        assert!(ui.min_rect().right() <= right + 1.0);
                    });
                })
            },
        );
    }
    assert_eq!(filters, before);
}

#[test]
fn manga_filters_wrap_and_use_publication_controls_without_seasons() {
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let mut filters = SearchSpec {
        format: Some(anilist_moe::enums::media::MediaFormat::Novel),
        sort: MediaSort::ChaptersDesc,
        year: Some(2024),
        ..SearchSpec::for_media(BrowseMedia::Manga)
    };
    let before = filters.clone();
    for width in [260.0, 320.0, 560.0, 1280.0] {
        let output = crate::frontend::tests::run_ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 1600.0),
                )),
                ..Default::default()
            },
            |ui| {
                let right = ui.max_rect().right();
                assert!(!filter_controls(ui, &mut filters, 2026, false));
                assert!(ui.min_rect().right() <= right + 1.0);
            },
        );
        for label in [
            "Publication status",
            "Publication year",
            "Novel",
            "Most chapters",
        ] {
            assert!(
                output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text() == label)),
                "Missing {label} at {width}"
            );
        }
        assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if ["Season", "Airing status", "All seasons", "Most episodes"].contains(&text.galley.text()))));
    }
    assert_eq!(filters, before);
}

#[test]
fn search_media_selector_submits_manga_and_history_restores_it() {
    let runtime = std::sync::Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut app = Zanui::empty(runtime);
    app.view = View::Search;
    app.query = "Frieren".into();
    app.search_filters.format = Some(anilist_moe::enums::media::MediaFormat::Tv);
    app.search_filters.season = Some(MediaSeason::Fall);
    app.search_filters.sort = MediaSort::EpisodesDesc;
    app.search_filters.include_adult = true;
    let initial = Request::Search(SearchSpec::from("Frieren"));
    app.listings.get_mut(&List::Search).unwrap().request = Some(initial.clone());
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let render = |app: &mut Zanui, events| {
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 1600.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|ui| {
                    app.topbar(ui);
                    egui::CentralPanel::default().show(ui, |ui| app.search_page(ui));
                });
            },
        )
    };
    render(&mut app, vec![]);
    let output = render(&mut app, vec![]);
    let point = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Manga" && text.pos.y < 72.0 => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("Manga selector is visible in the topbar outside collapsed filters");
    for pressed in [true, false] {
        render(
            &mut app,
            vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    assert_eq!(app.search_filters.media, BrowseMedia::Manga);
    assert_eq!(app.search_filters.format, None);
    assert_eq!(app.search_filters.season, None);
    assert_eq!(app.search_filters.sort, MediaSort::ChaptersDesc);
    let request = app.listings[&List::Search].request.clone().unwrap();
    let Request::Search(spec) = &request else {
        panic!("Search request expected")
    };
    assert_eq!(spec.media, BrowseMedia::Manga);
    assert_eq!(spec.query, "Frieren");
    assert!(!spec.include_adult);
    assert_ne!(request, initial);
    app.visit(View::Library);
    app.clear_search();
    assert_eq!(app.search_filters.media, BrowseMedia::Manga);
    app.go_back(&ctx);
    assert_eq!(app.search_filters.media, BrowseMedia::Manga);
    assert_eq!(app.listings[&List::Search].request.as_ref(), Some(&request));
    assert_eq!(app.recent_searches[0].media, BrowseMedia::Manga);
    assert!(summary(&app.recent_searches[0]).starts_with("Manga ·"));
    let publishing = SearchSpec {
        status: Some(anilist_moe::enums::media::MediaStatus::Releasing),
        ..SearchSpec::for_media(BrowseMedia::Manga)
    };
    assert_eq!(summary(&publishing), "Manga · Publishing");
}

#[test]
fn history_summary_localizes_filters_without_changing_the_search() {
    use crate::frontend::i18n::with_language;
    use anilist_moe::enums::media::{MediaFormat, MediaSeason};
    use zanui::backend::settings::UiLanguage;

    let spec = SearchSpec {
        query: "Cowboy Bebop".into(),
        genre: "Action".into(),
        format: Some(MediaFormat::Tv),
        season: Some(MediaSeason::Winter),
        minimum_score: 80,
        ..SearchSpec::for_media(BrowseMedia::Anime)
    };
    let original = spec.clone();
    for (language, labels) in [
        (UiLanguage::Turkish, ["Aksiyon", "TV dizisi", "Puan ≥ %80"]),
        (
            UiLanguage::Japanese,
            ["アクション", "テレビシリーズ", "評価 ≥ 80%"],
        ),
    ] {
        let text = with_language(language, || summary(&spec));
        for label in labels.into_iter().chain(["Cowboy Bebop"]) {
            assert!(text.contains(label), "missing {label} in {text}");
        }
    }
    assert_eq!(spec, original);
}

#[test]
fn recent_search_chips_wrap_long_and_filter_only_searches() {
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let recent: Vec<_> = (0..8)
        .map(|index| SearchSpec {
            query: if index == 0 {
                String::new()
            } else {
                "A long anime title with several words that must not stretch the history panel"
                    .into()
            },
            genre: "Fantasy".into(),
            tag: format!("Tag {index}"),
            ..Default::default()
        })
        .collect();
    for width in [260.0, 320.0, 720.0, 1280.0] {
        let (_, action) = render(&ctx, &recent, width, vec![]);
        assert_eq!(action, None);
    }
    assert_eq!(render(&ctx, &[], 320.0, vec![]).1, None);
}

#[test]
fn history_chips_restore_the_full_search_and_clear_is_a_separate_action() {
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let recent = vec![SearchSpec {
        query: "Frieren".into(),
        ..Default::default()
    }];
    for (label, expected) in [
        ("Frieren", HistoryAction::Restore(0)),
        ("Clear history", HistoryAction::Clear),
    ] {
        let (output, _) = render(&ctx, &recent, 720.0, vec![]);
        let point = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        let mut result = None;
        for pressed in [true, false] {
            result = render(
                &ctx,
                &recent,
                720.0,
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            )
            .1;
        }
        assert_eq!(result, Some(expected));
    }
    assert_eq!(
        recent.len(),
        1,
        "rendering emits an action rather than modifying history or results"
    );
}
