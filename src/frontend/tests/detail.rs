use super::*;

#[test]
fn manga_detail_heading_and_library_editor_use_reading_labels() {
    use zanui::backend::{
        cache::{MediaKind, NextAiring, Season, Status},
        library::ListStatus,
    };
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut app = Zanui::empty(runtime);
    app.workspace.ready = true;
    let page = AnimePage {
        id: 42,
        title: "Manga details".into(),
        media_type: Some(MediaKind::Manga),
        status: Some(Status::Airing),
        chapters: Some(80),
        volumes: Some(8),
        episodes: Some(12),
        duration_minutes: Some(24),
        season: Some(Season::Fall),
        season_year: Some(2026),
        studios: vec!["Anime-only studio".into()],
        next_airing: Some(NextAiring {
            episode: 7,
            airing_at: zanui::backend::cache::storage::now() as i64 + 7200,
        }),
        ..Default::default()
    };
    app.workspace.library.add(&page);
    for width in [320.0, 900.0] {
        let ctx = egui::Context::default();
        configure_style(&ctx);
        let output = crate::frontend::tests::run_ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(width, 1200.0),
                )),
                ..Default::default()
            },
            |ui| app.detail_heading(ui, &page),
        );
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        for label in [
            "Manga",
            "Publishing",
            "·  80 chapters",
            "·  8 volumes",
            "0 / 80 chapters read",
            "+1 chapter",
        ] {
            assert!(
                labels.contains(&label),
                "Missing {label} at {width}: {labels:?}"
            );
        }
        for forbidden in [
            "Favorite",
            "Volumes read",
            "+1 volume",
            "episodes",
            "Episode",
            "watched",
            "min/ep",
            "Fall",
            "Studio",
            "> More info",
        ] {
            assert!(
                !labels.iter().any(|label| label.contains(forbidden)),
                "Unexpected {forbidden}: {labels:?}"
            );
        }
    }
    for (status, expected) in [
        (ListStatus::Planned, "Plan to read"),
        (ListStatus::Watching, "Reading"),
        (ListStatus::Repeating, "Rereading"),
    ] {
        app.workspace.library.entry_mut(42).unwrap().status = status;
        app.workspace.collection.edit(42);
        let ctx = egui::Context::default();
        configure_style(&ctx);
        let mut render = || {
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(1000.0, 1000.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    app.workspace
                        .collection
                        .editor(ctx, &mut app.workspace.library);
                },
            )
        };
        render();
        let output = render();
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        assert!(labels.contains(&expected), "Missing {expected}: {labels:?}");
        assert!(!labels.iter().any(|label| label.contains("Watching")
            || label.contains("Repeating")
            || label.contains("Episodes watched")));
    }
}

#[test]
fn manga_detail_recommendations_use_reading_and_media_neutral_empty_captions() {
    use zanui::backend::cache::MediaKind;
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut app = Zanui::empty(runtime);
    app.detail = Some(Detail {
        page: Arc::new(AnimePage {
            id: 42,
            media_type: Some(MediaKind::Manga),
            ..Default::default()
        }),
        refreshed_at: None,
        generation: 1,
        loading: false,
        error: None,
        task: None,
    });
    let state = app.listings.get_mut(&List::Recommendations).unwrap();
    state.request = Some(Request::Recommendations {
        id: 42,
        include_adult: false,
    });
    let ctx = egui::Context::default();
    for more in [false, true] {
        app.listings
            .get_mut(&List::Recommendations)
            .unwrap()
            .has_next_page = more;
        let output = crate::frontend::tests::run_ui(&ctx, Default::default(), |ui| {
            app.detail_recommendations(ui, 42)
        });
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        assert!(
            labels
                .contains(&"Community picks for your next read · ranked by recommendation votes.")
        );
        assert!(labels.contains(&if more {
            "No matching titles on this page. There may be more recommendations."
        } else {
            "No recommendations available for this title yet."
        }));
        assert!(
            !labels
                .iter()
                .any(|label| label.contains("anime") || label.contains("watch"))
        );
    }
}

#[test]
fn anime_refresh_preserves_visible_page_and_rejects_obsolete_results() {
    let mut app = shelf_app();
    let ctx = egui::Context::default();
    let page = Arc::new(AnimePage {
        id: 42,
        title: "Existing details".into(),
        ..Default::default()
    });
    app.detail = Some(Detail {
        page: Arc::clone(&page),
        refreshed_at: None,
        generation: 7,
        loading: false,
        error: None,
        task: None,
    });
    app.detail_generation = 7;
    app.workspace.library.add(&page).progress = 3;
    let unrelated = Arc::clone(&app.listings[&List::Trending].items[0]);
    app.refresh_anime_cache(&ctx);
    let generation = app.detail.as_ref().unwrap().generation;
    assert_eq!(generation, 8);
    assert!(app.detail.as_ref().unwrap().loading);
    assert!(Arc::ptr_eq(&app.detail.as_ref().unwrap().page, &page));
    app.refresh_anime_cache(&ctx);
    assert_eq!(app.detail_generation, generation);
    // The current-thread runtime is not driven, so the task never starts I/O.
    app.detail.as_mut().unwrap().task.take().unwrap().abort();
    app.accept(Message::AnimeRefreshed {
        generation,
        result: Err("offline".into()),
    });
    assert!(!app.detail.as_ref().unwrap().loading);
    assert_eq!(app.detail.as_ref().unwrap().page.title, "Existing details");
    assert_eq!(
        app.detail.as_ref().unwrap().error.as_deref(),
        Some("offline")
    );
    app.accept(Message::AnimeRefreshed {
        generation: generation - 1,
        result: Ok(AnimePage {
            id: 99,
            title: "Obsolete".into(),
            ..Default::default()
        }),
    });
    assert_eq!(app.detail.as_ref().unwrap().page.id, 42);
    app.detail.as_mut().unwrap().error = None;
    app.accept(Message::AnimeRefreshed {
        generation,
        result: Ok(AnimePage {
            id: 42,
            title: "Fresh details".into(),
            ..Default::default()
        }),
    });
    assert_eq!(app.detail.as_ref().unwrap().page.title, "Fresh details");
    assert_eq!(app.workspace.library.entry(42).unwrap().progress, 3);
    assert!(Arc::ptr_eq(
        &app.listings[&List::Trending].items[0],
        &unrelated
    ));
}

#[test]
fn detail_removal_requires_confirmation_and_preserves_other_entries() {
    for (choice, without_sync) in [("Add with sync", false), ("Add without sync", true)] {
        let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
        app.workspace.ready = true;
        let page = AnimePage {
            id: 1,
            title: "Remove me".into(),
            ..Default::default()
        };
        app.workspace.library.add(&page);
        app.workspace.library.add(&AnimePage {
            id: 2,
            title: "Keep me".into(),
            ..Default::default()
        });
        let ctx = egui::Context::default();
        let render = |app: &mut Zanui, events| {
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        egui::CentralPanel::default().show(ui, |ui| app.detail_tools(ui, &page))
                    });
                    if app
                        .workspace
                        .collection
                        .editor(ctx, &mut app.workspace.library)
                    {
                        app.workspace.changed();
                    }
                    if let Some(id) = app.workspace.collection.take_removal() {
                        app.workspace.remove_local(id);
                    }
                },
            )
        };
        let click = |app: &mut Zanui, label: &str| {
            let output = render(app, vec![]);
            let pointer = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing control: {label}"));
            for pressed in [true, false] {
                render(
                    app,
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
        };
        click(&mut app, "Edit library entry");
        click(&mut app, "Remove from library");
        assert!(
            app.workspace.library.entry(1).is_some(),
            "Opening confirmation must not remove the entry"
        );
        click(&mut app, "Confirm removal");
        assert!(app.workspace.library.entry(1).is_none());
        assert!(app.workspace.library.entry(2).is_some());
        let output = render(&mut app, vec![]);
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if text.galley.job.text == "Add to my library"
        )));
        assert!(app.workspace.library.is_removed(1));
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if text.galley.job.text == "Removed"
        )));
        let control_rect = |output: &egui::FullOutput, label: &str| {
            let center = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing control: {label}"));
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.rect.contains(center) => Some(rect.rect),
                    _ => None,
                })
                .min_by(|a, b| a.area().total_cmp(&b.area()))
                .unwrap()
        };
        let trigger = control_rect(&output, "Add to my library");
        click(&mut app, "Add to my library");
        assert!(app.workspace.library.entry(1).is_none());
        let menu = render(&mut app, vec![]);
        let with_sync = control_rect(&menu, "Add with sync");
        let without_sync_rect = control_rect(&menu, "Add without sync");
        assert!((with_sync.width() - without_sync_rect.width()).abs() < 1.0);
        assert!(with_sync.height() >= 36.0);
        assert!(without_sync_rect.height() >= 36.0);
        let margins = egui::Frame::popup(&ctx.global_style())
            .total_margin()
            .sum()
            .x;
        assert!((with_sync.width() + margins - trigger.width()).abs() < 1.0);
        // The whole row, not just its label, selects the original direct-add action.
        let row = control_rect(&menu, choice);
        let pointer = egui::pos2(row.right() - 4.0, row.center().y);
        for pressed in [true, false] {
            render(
                &mut app,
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
        assert!(!app.workspace.collection.is_editing());
        assert_eq!(
            app.workspace.library.entry(1).unwrap().sync_disabled,
            without_sync
        );
        assert!(!app.workspace.library.is_removed(1));
        assert!(app.workspace.library.entry(1).is_some());
    }
}

#[test]
fn detail_add_uses_default_mode_and_preserves_explicit_choices() {
    use zanui::backend::settings::DefaultAddMode;

    for mode in [
        DefaultAddMode::Ask,
        DefaultAddMode::Sync,
        DefaultAddMode::WithoutSync,
    ] {
        for choice in [None, Some(false), Some(true)] {
            for (ready, id) in [
                (true, 42),
                (false, 42),
                (true, 0),
                (true, i32::MAX as usize + 1),
            ] {
                let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
                app.workspace.ready = ready;
                app.workspace.default_add_mode = mode;
                let page = AnimePage {
                    id,
                    ..Default::default()
                };
                let ctx = egui::Context::default();
                configure_style(&ctx);
                let render = |app: &mut Zanui, events| {
                    run_ui(
                        &ctx,
                        egui::RawInput {
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            app.detail_tools(ui, &page);
                        },
                    )
                };
                let click = |app: &mut Zanui, label: &str| {
                    let output = render(app, vec![]);
                    let pos = output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Text(text) if text.galley.text() == label => {
                                Some(text.pos + text.galley.size() * 0.5)
                            }
                            _ => None,
                        })
                        .unwrap_or_else(|| panic!("Missing control: {label}"));
                    for pressed in [true, false] {
                        render(
                            app,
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
                };
                let enabled = ready && super::super::card_menu::valid_id(id);
                if choice.is_some() && mode != DefaultAddMode::Ask {
                    click(&mut app, "▾");
                } else {
                    click(&mut app, "Add to my library");
                }
                let expected = if let Some(without_sync) = choice {
                    assert!(app.workspace.library.entries.is_empty());
                    if enabled {
                        click(
                            &mut app,
                            if without_sync {
                                "Add without sync"
                            } else {
                                "Add with sync"
                            },
                        );
                    }
                    Some(without_sync)
                } else {
                    mode.without_sync()
                };
                assert_eq!(
                    app.workspace.library.entries.len(),
                    usize::from(enabled && expected.is_some())
                );
                if let Some(entry) = app.workspace.library.entries.first() {
                    assert_eq!(entry.sync_disabled, expected.unwrap());
                }
                assert!(!app.workspace.collection.is_editing());
            }
        }
    }
}

#[test]
fn cache_clear_keeps_library_removal_stamps() {
    let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
    app.workspace.ready = true;
    let page = AnimePage {
        id: 1,
        title: "Removed anime".into(),
        ..Default::default()
    };
    app.workspace.library.add(&page);
    app.workspace.remove_local(1);
    let stamps = app.workspace.library.removed.clone();
    assert!(app.prepare_cache_refresh());
    app.accept(Message::CacheCleared(Ok(())));
    assert_eq!(app.workspace.library.removed, stamps);
    app.workspace
        .library
        .merge_remote(vec![zanui::backend::library::Entry::from_page(&page)]);
    assert!(app.workspace.library.entry(1).is_none());
}

#[test]
fn preview_library_editor_keeps_preview_and_route_on_escape_and_outside_click() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut app = Zanui::empty(runtime);
    let page = Arc::new(AnimePage {
        id: 1,
        title: "Preview editor test".into(),
        ..Default::default()
    });
    app.workspace.ready = true;
    app.workspace.library.add(&page);
    let before = app.workspace.library.to_json().unwrap();
    let route = app.view;
    let ctx = egui::Context::default();
    app.preview
        .open(&ctx, crate::frontend::preview::Target::Anime(page));
    let mut time = 0.0;
    let mut render = |app: &mut Zanui, events| {
        time += 0.2;
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 900.0),
                )),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ctx| ctx.root_ui(|ui| app.draw(ui)),
        )
    };
    for outside in [false, true] {
        for _ in 0..3 {
            render(&mut app, vec![]);
        }
        let output = render(&mut app, vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Edit library entry…" => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("preview edit button");
        render(&mut app, vec![egui::Event::PointerMoved(pos)]);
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
        for _ in 0..3 {
            render(&mut app, vec![]);
        }
        assert!(app.preview.is_open());
        assert!(app.workspace.collection.is_editing());
        if outside {
            let pos = egui::pos2(2.0, 2.0);
            render(&mut app, vec![egui::Event::PointerMoved(pos)]);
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
        } else {
            render(
                &mut app,
                vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
        assert!(!app.workspace.collection.is_editing(), "outside={outside}");
        assert!(app.preview.is_open());
        assert_eq!(app.view, route);
        assert_eq!(app.workspace.library.to_json().unwrap(), before);
    }
}

#[test]
fn escape_closes_the_editor_before_leaving_anime_details() {
    let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
    let page = Arc::new(AnimePage {
        id: 1,
        title: "Test".into(),
        ..Default::default()
    });
    app.workspace.ready = true;
    app.workspace.library.add(&page);
    app.workspace.collection.edit(1);
    app.view = View::Detail;
    app.detail = Some(Detail {
        page,
        refreshed_at: None,
        generation: 1,
        loading: false,
        error: None,
        task: None,
    });
    let ctx = egui::Context::default();
    let _ = crate::frontend::tests::run_pass(
        &ctx,
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ctx| ctx.root_ui(|ui| app.draw(ui)),
    );
    assert_eq!(app.view, View::Detail);
    assert!(!app.workspace.collection.is_editing());
}

#[test]
fn detail_loading_is_silent_for_existing_content_and_quick_cache_hits() {
    let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
    let ctx = egui::Context::default();
    for (description, age, loading, expected) in [
        (
            "An already cached synopsis.",
            Duration::from_secs(1),
            true,
            false,
        ),
        ("", Duration::ZERO, true, false),
        ("", Duration::from_secs(1), true, true),
        ("", Duration::from_secs(1), false, false),
    ] {
        let page = Arc::new(AnimePage {
            id: 1,
            title: "Test anime".into(),
            description: description.into(),
            ..Default::default()
        });
        app.detail_loading_since = Some(Instant::now() - age);
        let output = crate::frontend::tests::run_pass(&ctx, egui::RawInput::default(), |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default()
                    .show(ui, |ui| app.detail_story(ui, &page, loading, None))
            });
        });
        let visible = output.shapes.iter().any(|shape| {
            matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.job.text == "Loading full details…"
            )
        });
        assert_eq!(
            visible, expected,
            "Existing content: {description:?}, age: {age:?}, loading: {loading}"
        );
    }
}

#[test]
fn detail_library_controls_stay_readable_at_compact_and_wide_widths() {
    let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
    app.workspace.ready = true;
    let page = AnimePage {
        id: 1,
        title: "Test anime".into(),
        title_romaji: Some("Romaji title".into()),
        synonyms: vec!["An alternate title".into()],
        ..Default::default()
    };
    app.workspace.library.add(&page);
    for width in [320.0, 480.0, 900.0] {
        let ctx = egui::Context::default();
        configure_style(&ctx);
        let output = crate::frontend::tests::run_pass(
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
                    egui::CentralPanel::default().show(ui, |ui| app.detail_heading(ui, &page))
                });
            },
        );
        for label in ["Your rating", "Edit library entry", "+1 episode"] {
            let text = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => Some(text),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing {label} at width {width}"));
            assert!(
                text.pos.x >= 0.0 && text.pos.x + text.galley.size().x <= width,
                "{label} overflows at width {width}"
            );
        }
        assert!(
            !output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.job.text == "An alternate title"
            )),
            "Alternate titles should start collapsed"
        );
    }
}

#[test]
fn other_titles_button_never_wraps_into_a_vertical_column() {
    let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
    let page = AnimePage {
        title: "Main title".into(),
        title_english: Some("Main title".into()),
        title_romaji: Some(
            "Romelia Senki: Maou wo Taoshita Nochi mo Jinrui Yabai Sou dakara Guntai Soshiki Shita"
                .into(),
        ),
        synonyms: vec!["An alternate title".into()],
        ..Default::default()
    };
    for width in [180.0, 320.0, 560.0] {
        let ctx = egui::Context::default();
        configure_style(&ctx);
        data::set_title_language(&ctx, zanui::backend::settings::TitleLanguage::English);
        let output = crate::frontend::tests::run_pass(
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
                    egui::CentralPanel::default().show(ui, |ui| app.detail_title(ui, &page))
                });
            },
        );
        let button = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == "> More titles" => Some(text),
                _ => None,
            })
            .expect("Other titles button");
        assert_eq!(button.galley.rows.len(), 1, "button wraps at width {width}");
        if width >= 320.0 {
            let title = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == "Main title" => Some(text),
                    _ => None,
                })
                .expect("Main title");
            assert!(button.pos.x >= title.pos.x + title.galley.size().x);
            assert!(button.pos.y < title.pos.y + title.galley.size().y);
        }
        assert!(
            button.pos.x + button.galley.size().x <= width,
            "button overflows at width {width}"
        );
    }
}

#[test]
fn detail_subtitle_falls_back_to_the_first_distinct_available_title() {
    let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
    for (romaji, native, expected) in [
        (Some("Romaji title"), Some("Native title"), "Romaji title"),
        (None, Some("Native title"), "Native title"),
        (Some("Main title"), Some("Native title"), "Native title"),
        (Some("  "), None, "First synonym"),
        (None, Some("Main title"), "First synonym"),
    ] {
        let ctx = egui::Context::default();
        data::set_title_language(&ctx, zanui::backend::settings::TitleLanguage::English);
        let page = AnimePage {
            title: "Main title".into(),
            title_english: Some("Main title".into()),
            title_romaji: romaji.map(str::to_owned),
            title_native: native.map(str::to_owned),
            synonyms: vec![
                "".into(),
                "Main title".into(),
                "First synonym".into(),
                "Second synonym".into(),
            ],
            ..Default::default()
        };
        let output = crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| app.detail_title(ui, &page))
            });
        });
        assert!(
            output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.job.text == expected
            )),
            "Missing fallback subtitle: {expected}"
        );
    }
}

#[test]
fn detail_content_leads_with_the_title_and_keeps_synopsis_lines_readable() {
    let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
    let page = Arc::new(AnimePage {
        id: 1,
        title: "Boku no Hero Academia".into(),
        status: Some(zanui::backend::cache::Status::Ended),
        description: "A good synopsis should wrap into a comfortable reading column instead of stretching across the whole window. ".repeat(24),
        ..Default::default()
    });
    app.detail = Some(Detail {
        page: Arc::clone(&page),
        refreshed_at: None,
        generation: 1,
        loading: false,
        error: None,
        task: None,
    });
    let ctx = egui::Context::default();
    configure_style(&ctx);
    let output = crate::frontend::tests::run_pass(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(1560.0, 1800.0),
            )),
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| egui::CentralPanel::default().show(ui, |ui| app.detail_page(ui)));
        },
    );
    let text = |label: &str| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => Some(text),
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing text: {label}"))
    };
    let poster = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect)
                if rect.fill == SURFACE()
                    && rect.corner_radius.nw == 10
                    && (rect.rect.width() - 205.0).abs() < 1.0 =>
            {
                Some(rect.rect)
            }
            _ => None,
        })
        .expect("Detail poster");
    assert!((text(&page.title).pos.y - poster.top()).abs() < 4.0);
    assert!(text(&page.title).pos.y < text("Finished").pos.y);
    let synopsis_width = text(&plain_text(&page.description)).galley.size().x;
    assert!((1000.0..=1221.0).contains(&synopsis_width));
}

#[test]
fn detail_long_title_adaptive_cover_is_stable_and_responsive() {
    check_adaptive_detail_cover(true);
}

#[test]
fn detail_short_title_adaptive_cover_is_stable_and_left_aligned() {
    check_adaptive_detail_cover(false);
}

fn check_adaptive_detail_cover(long: bool) {
    for width in [600.0, 680.0, 840.0, 1100.0, 1280.0, 1560.0] {
        let mut app = shelf_app();
        app.detail = Some(Detail {
            page: Arc::new(AnimePage {
                id: 42,
                title: if long {
                    "An extraordinarily long anime title with many words ".repeat(12)
                } else {
                    "Short title".into()
                },
                url: "https://anilist.co/anime/42".into(),
                description: "The synopsis. ".repeat(200),
                ..Default::default()
            }),
            refreshed_at: None,
            generation: 1,
            loading: false,
            error: None,
            task: None,
        });
        let ctx = egui::Context::default();
        configure_style(&ctx);
        let mut covers = Vec::new();
        for _ in 0..3 {
            let mut content_left = 0.0;
            let output = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(width, 2400.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            content_left = ui.cursor().left();
                            app.detail_page(ui);
                        })
                    });
                },
            );
            let cover = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if rect.fill == SURFACE() && rect.corner_radius.nw == 10 =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .expect("Detail cover");
            let links: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == "View on AniList" => {
                        Some(text.pos)
                    }
                    _ => None,
                })
                .collect();
            assert!((cover.left() - content_left).abs() < 0.01);
            let titles: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text)
                        if text.galley.job.text == app.detail.as_ref().unwrap().page.title =>
                    {
                        Some(text.pos)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(titles.len(), 1, "measured header must be invisible");
            if width >= 640.0 {
                assert!(
                    (titles[0].x - cover.right() - 24.0).abs() < 0.1,
                    "width {width}: cover {cover:?}, title {:?}",
                    titles[0]
                );
            }
            assert_eq!(links.len(), 1, "cover links render once");
            assert!(links[0].y > cover.bottom());
            assert!((cover.height() / cover.width() - 1.42).abs() < 0.001);
            if width < 640.0 {
                assert_eq!(cover.width(), 150.0);
            } else {
                let available = width - 16.0;
                if long {
                    assert!(cover.width() > (available * 0.22).clamp(160.0, 205.0));
                }
                assert!(
                    cover.width() <= (available * 0.26).min(300.0) + 1.0,
                    "width {width}: {cover:?}"
                );
            }
            covers.push(cover);
        }
        assert_eq!(covers[0], covers[1], "cover must settle on the first frame");
        assert_eq!(
            covers[1], covers[2],
            "cover must not feed back into wrapping"
        );
    }
}

#[test]
fn detail_copies_canonical_anilist_link_from_context_menu() {
    use zanui::backend::cache::MediaKind;

    let mut app = shelf_app();
    for (kind, source_url, expected) in [
        (
            MediaKind::Anime,
            "https://example.invalid/anime/42",
            "https://anilist.co/anime/42",
        ),
        (MediaKind::Manga, "", "https://anilist.co/manga/42"),
    ] {
        let ctx = egui::Context::default();
        configure_style(&ctx);
        let page = AnimePage {
            id: 42,
            media_type: Some(kind),
            url: source_url.into(),
            ..Default::default()
        };
        let mut render = |events| {
            crate::frontend::tests::run_ui(
                &ctx,
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    app.detail_cover(ui, &page, 150.0);
                },
            )
        };
        let initial = render(vec![]);
        assert!(initial.platform_output.commands.is_empty());
        let label_center = |output: &egui::FullOutput, label: &str| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
        };
        assert!(label_center(&initial, "Copy AniList link").is_none());
        let link = label_center(&initial, "View on AniList").expect("AniList link below the cover");
        let click = |pos, button, pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        render(vec![egui::Event::PointerMoved(link)]);
        for pressed in [true, false] {
            assert!(
                render(vec![click(link, egui::PointerButton::Secondary, pressed)])
                    .platform_output
                    .commands
                    .iter()
                    .all(|command| matches!(command, egui::OutputCommand::TextSelectionSettled(_)))
            );
        }
        let menu = render(vec![]);
        let copy =
            label_center(&menu, "Copy AniList link").expect("copy action in the context menu");
        render(vec![egui::Event::PointerMoved(copy)]);
        assert!(
            render(vec![click(copy, egui::PointerButton::Primary, true)])
                .platform_output
                .commands
                .is_empty()
        );
        assert_eq!(
            render(vec![click(copy, egui::PointerButton::Primary, false)])
                .platform_output
                .commands
                .into_iter()
                .filter(|command| !matches!(command, egui::OutputCommand::TextSelectionSettled(_)))
                .collect::<Vec<_>>(),
            [egui::OutputCommand::CopyText(expected.into())]
        );
        assert!(label_center(&render(vec![]), "Copy AniList link").is_none());
        render(vec![egui::Event::PointerMoved(link)]);
        render(vec![click(link, egui::PointerButton::Primary, true)]);
        assert!(render(vec![click(link, egui::PointerButton::Primary, false)])
            .platform_output
            .commands
            .iter()
            .any(|command| matches!(command, egui::OutputCommand::OpenUrl(url) if url.url == expected)));
    }
}

#[test]
fn detail_artwork_opens_centered_and_dismisses_without_leaving_details() {
    use zanui::backend::cache::ImageType;

    for viewport in [vec2(1200.0, 850.0), vec2(420.0, 700.0)] {
        // The current-thread runtime stays undriven so save actions never open a native dialog.
        let mut app = shelf_app();
        app.images.set_paused(true);
        app.view = View::Detail;
        app.detail = Some(Detail {
            page: Arc::new(AnimePage {
                id: 42,
                title: "Artwork preview fixture".into(),
                image: ImageType::ImageUrl("https://example.invalid/poster.png".into()),
                banner: Some(ImageType::ImageUrl(
                    "https://example.invalid/banner.png".into(),
                )),
                ..Default::default()
            }),
            refreshed_at: Some(Instant::now()),
            generation: 1,
            loading: false,
            error: None,
            task: None,
        });
        let ctx = egui::Context::default();
        configure_style(&ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, viewport);
        let render = |app: &mut Zanui, events| {
            crate::frontend::tests::run_ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| {
                    app.shortcuts(&ctx);
                    app.detail_page(ui);
                    app.show_detail_artwork(&ctx);
                },
            )
        };
        let click_button = |app: &mut Zanui, pos, button| {
            let hover = render(app, vec![egui::Event::PointerMoved(pos)]);
            assert_eq!(hover.platform_output.cursor_icon, egui::CursorIcon::Default);
            for pressed in [true, false] {
                render(
                    app,
                    vec![egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
        };
        let click = |app: &mut Zanui, pos| click_button(app, pos, egui::PointerButton::Primary);
        let save_labels = |output: &egui::FullOutput| {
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
        let check_menu = |app: &mut Zanui, pos, modal| {
            click_button(app, pos, egui::PointerButton::Secondary);
            assert_eq!(app.detail_artwork_open(), modal);
            render(app, vec![]);
            let labels = save_labels(&render(app, vec![]));
            assert_eq!(labels.len(), if modal { 2 } else { 1 });
            // The popup action is painted above the standalone modal button.
            click(app, *labels.last().unwrap());
            assert!(app.saving_detail_artwork);
            assert_eq!(app.detail_artwork_open(), modal);
            app.accept(Message::ArtworkSaved(Ok(())));
            render(app, vec![]);
        };
        let art_rects = |output: &egui::FullOutput, radius| {
            output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if rect.fill == SURFACE() && rect.corner_radius.nw == radius =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let page = render(&mut app, vec![]);
        let poster = art_rects(&page, 10)[0];
        let banner = art_rects(&page, 12)[0];
        assert!(save_labels(&page).is_empty());
        let banner_hit = banner.center_top() + vec2(0.0, 24.0);
        let poster_hit = poster.center_top() + vec2(0.0, 12.0);
        check_menu(&mut app, poster_hit, false);
        check_menu(&mut app, banner_hit, false);

        // The poster's top edge overlaps the banner; it must still win the click.
        click(&mut app, poster_hit);
        assert!(app.detail_artwork_open());
        render(&mut app, vec![]);
        let output = render(&mut app, vec![]);
        let enlarged = *art_rects(&output, 10).last().unwrap();
        assert!(
            enlarged.height() > poster.height(),
            "{viewport:?}: poster {poster:?}, preview rects {:?}",
            art_rects(&output, 10)
        );
        assert!((enlarged.height() / enlarged.width() - 1.42).abs() < 0.01);
        assert!((enlarged.center().x - screen.center().x).abs() < 4.0);
        assert!((enlarged.center().y - screen.center().y).abs() < 30.0);
        assert!(screen.shrink(12.0).contains_rect(enlarged));
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Rect(rect) if rect.rect == screen && rect.fill == egui::Color32::from_black_alpha(100)
        )));
        check_menu(&mut app, enlarged.center(), true);
        let labels = save_labels(&render(&mut app, vec![]));
        assert_eq!(labels.len(), 1);
        assert!(labels[0].y > enlarged.bottom());
        click(&mut app, labels[0]);
        assert!(app.saving_detail_artwork);
        assert!(app.detail_artwork_open());
        app.accept(Message::ArtworkSaved(Ok(())));
        render(
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(!app.detail_artwork_open());
        assert_eq!(app.view, View::Detail);

        click(&mut app, banner_hit);
        assert!(app.detail_artwork_open());
        render(&mut app, vec![]);
        let output = render(&mut app, vec![]);
        let enlarged = *art_rects(&output, 10).last().unwrap();
        assert!((enlarged.width() / enlarged.height() - 5.0).abs() < 0.01);
        assert!(screen.shrink(12.0).contains_rect(enlarged));
        check_menu(&mut app, enlarged.center(), true);
        let dismiss = if viewport.x > 600.0 {
            screen.right_top() + vec2(-8.0, 8.0)
        } else {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "Close ×" => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .expect("visible Close button")
        };
        click(&mut app, dismiss);
        assert!(!app.detail_artwork_open());
        assert_eq!(app.view, View::Detail);
    }
}

#[test]
fn detail_hero_overlaps_banner_and_places_story_below() {
    for width in [480.0, 840.0, 1560.0] {
        let mut app = shelf_app();
        app.detail = Some(Detail {
            page: Arc::new(AnimePage {
                id: 42,
                title: "Story layout test".into(),
                title_romaji: Some("Alternate story title".into()),
                popularity: Some(123),
                banner: Some(zanui::backend::cache::ImageType::Missing),
                description: "The synopsis should wrap to fit the available width. ".repeat(12),
                genres: vec!["Action".into()],
                ..Default::default()
            }),
            refreshed_at: Some(Instant::now()),
            generation: 1,
            loading: false,
            error: None,
            task: None,
        });
        let ctx = egui::Context::default();
        configure_style(&ctx);
        let output = crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(width, 1200.0),
                )),
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let right = ui.max_rect().right();
                        app.detail_page(ui);
                        assert!(ui.min_rect().right() <= right + 1.0);
                    })
                });
            },
        );
        let position = |label| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => Some(text.pos),
                    _ => None,
                })
                .expect("Detail text is rendered")
        };
        let artwork = |radius| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if rect.fill == SURFACE() && rect.corner_radius.nw == radius =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .expect("Detail artwork is rendered")
        };
        let banner = artwork(12);
        let cover = artwork(10);
        let story = position("The story");
        let title = position("Story layout test");
        let action = position("Add to my library");
        assert!(cover.top() < banner.bottom() - 30.0);
        assert!(cover.bottom() > banner.bottom());
        if width >= 640.0 {
            assert!(cover.left() > story.x + 8.0);
            assert!(story.x > banner.left() + 8.0);
        } else {
            assert!((story.x - cover.left()).abs() < 1.0);
        }
        let synopsis_right = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text)
                    if text.galley.job.text.starts_with("The synopsis should wrap") =>
                {
                    Some(text.pos.x + text.galley.size().x)
                }
                _ => None,
            })
            .expect("Synopsis is rendered");
        assert!(synopsis_right <= banner.right() + 1.0);
        let genre = position("Action");
        if width >= 1560.0 {
            let more_info = position("> More info");
            let more_titles = position("> More titles");
            assert!(more_info.x > more_titles.x);
            assert!((more_info.y - more_titles.y).abs() < 1.0);
            let staff_right = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == "View staff info" => {
                        Some(text.pos.x + text.galley.size().x)
                    }
                    _ => None,
                })
                .expect("Staff action is rendered");
            let inset = cover.left() - banner.left();
            let right_gap = banner.right() - inset - staff_right;
            assert!((10.0..24.0).contains(&right_gap), "right gap: {right_gap}");
            assert!(action.y < position("Anime").y);
            assert!((action.y - title.y).abs() < 32.0);
            assert!((action.y - position("View staff info").y).abs() < 1.0);
        } else {
            assert!(action.y > genre.y);
        }
        assert!(story.y > cover.bottom().max(action.y).max(genre.y));
        if width >= 640.0 {
            assert!(title.x > cover.right());
            assert!(title.y > cover.top());
            assert!(title.y < banner.bottom());
        } else {
            assert!(title.y > cover.bottom());
        }
    }
}

#[test]
fn detail_facts_are_integrated_into_the_heading_without_a_separate_panel() {
    let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
    let page = Arc::new(AnimePage {
        id: 1,
        title: "Test anime".into(),
        url: "https://anilist.co/anime/1".into(),
        season: Some(zanui::backend::cache::Season::Fall),
        season_year: Some(2026),
        duration_minutes: Some(24),
        popularity: Some(45249),
        favourites: Some(1131),
        description: "A long synopsis that should not push the facts below the entire detail row. "
            .repeat(60),
        ..Default::default()
    });
    app.detail = Some(Detail {
        page: Arc::clone(&page),
        refreshed_at: None,
        generation: 1,
        loading: false,
        error: None,
        task: None,
    });
    let ctx = egui::Context::default();
    configure_style(&ctx);
    let output = crate::frontend::tests::run_pass(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(1100.0, 1800.0),
            )),
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| egui::CentralPanel::default().show(ui, |ui| app.detail_page(ui)));
        },
    );
    let rect = |label: &str| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => {
                    Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing label: {label}"))
    };
    let title = rect(&page.title);
    let story = rect("The story");
    let info = rect("> More info");
    assert!(info.left() >= title.right());
    assert!(info.top() < title.bottom());
    for label in ["·  Fall 2026", "·  24 min/ep"] {
        let detail = rect(label);
        assert!(detail.top() > title.bottom());
        assert!(detail.bottom() < story.top());
    }
    assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Text(text) if matches!(text.galley.job.text.as_str(),
            "At a glance" | "·  2026" | "45249 tracking" | "1131 favorites")
    )));
}

#[test]
fn missing_extra_detail_fields_do_not_add_placeholders_or_a_panel() {
    let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
    let page = Arc::new(AnimePage {
        id: 1,
        title: "Test anime".into(),
        description: "A short synopsis.".into(),
        ..Default::default()
    });
    app.detail = Some(Detail {
        page,
        refreshed_at: None,
        generation: 1,
        loading: false,
        error: None,
        task: None,
    });
    let ctx = egui::Context::default();
    configure_style(&ctx);
    let output = crate::frontend::tests::run_pass(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(840.0, 1400.0),
            )),
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| egui::CentralPanel::default().show(ui, |ui| app.detail_page(ui)));
        },
    );
    let rect = |label: &str| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => {
                    Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                }
                _ => None,
            })
            .expect("Rendered detail label")
    };
    let title = rect("Test anime");
    let format = rect("Anime");
    let synopsis = rect("A short synopsis.");
    assert!(format.top() > title.bottom());
    assert!(format.bottom() < synopsis.top());
    assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Text(text) if text.galley.job.text == "At a glance"
            || text.galley.job.text.contains("tracking")
            || text.galley.job.text.contains("favorites")
            || text.galley.job.text.contains("min/ep")
    )));
}

#[test]
fn long_titles_and_detail_panels_stay_within_the_available_width() {
    let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
    app.workspace.ready = true;
    let page = Arc::new(AnimePage {
        id: 1,
        title: "A very long anime title with a subtitle that needs to wrap across several lines"
            .into(),
        description: "A readable synopsis with enough detail to span several lines. ".repeat(8),
        genres: vec![
            "Action".into(),
            "Slice of Life".into(),
            "Supernatural".into(),
        ],
        episodes: Some(12),
        season: Some(zanui::backend::cache::Season::Fall),
        season_year: Some(2026),
        duration_minutes: Some(24),
        popularity: Some(1007342),
        favourites: Some(55271),
        banner: Some(ImageType::Missing),
        ..Default::default()
    });
    app.detail = Some(Detail {
        page: Arc::clone(&page),
        refreshed_at: None,
        generation: 1,
        loading: false,
        error: None,
        task: None,
    });
    let ctx = egui::Context::default();
    configure_style(&ctx);
    for width in [320.0, 540.0, 720.0, 1100.0] {
        let _ = crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(width, 1800.0),
                )),
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let right = ui.max_rect().right();
                        app.detail_page(ui);
                        assert!(
                            ui.min_rect().right() <= right + 1.0,
                            "Detail overflow at {width}: {:?}",
                            ui.min_rect()
                        );
                    })
                });
            },
        );
    }
}
