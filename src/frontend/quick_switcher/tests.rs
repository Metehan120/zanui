use super::*;
use zanui::backend::{
    cache::MediaKind,
    shortcuts::{Action, Shortcuts},
};

#[test]
fn palette_stays_anchored_and_fits_compact_windows() {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(360.0, 420.0));
    for palette in [
        zanui::backend::settings::ThemePalette::default(),
        zanui::backend::settings::ThemePalette::light(),
    ] {
        let mut app = Zanui::empty(Arc::new(tokio::runtime::Runtime::new().unwrap()));
        app.quick_switcher = Some(Switcher::default());
        let ctx = egui::Context::default();
        super::super::theme::apply_palette(&ctx, &palette);
        let mut frame = |events| {
            super::super::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| app.draw_quick_switcher(ctx),
            )
        };
        let bounds = |output: egui::FullOutput| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if rect.corner_radius == egui::CornerRadius::same(16) =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .expect("palette panel")
        };
        let check_search_alignment = |output: &egui::FullOutput, label: &str| {
            let field = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if rect.corner_radius == egui::CornerRadius::same(9) =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .expect("search field");
            let text = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => Some(text),
                    _ => None,
                })
                .expect("search text");
            let text_y = text.pos.y + text.galley.size().y * 0.5;
            assert!(
                (text_y - field.center().y).abs() <= 2.0,
                "{label}: {text_y} vs {}",
                field.center().y
            );
        };
        frame(vec![]);
        let initial = frame(vec![]);
        check_search_alignment(&initial, "Jump to a page or search titles…");
        frame(vec![egui::Event::Text("Cowboy Bebop".into())]);
        let filtered = frame(vec![]);
        check_search_alignment(&filtered, "Cowboy Bebop");
        let (initial, filtered) = (bounds(initial), bounds(filtered));
        assert!(screen.contains_rect(initial), "{initial:?}");
        assert!(screen.contains_rect(filtered), "{filtered:?}");
        assert!(
            (initial.top() - filtered.top()).abs() < 1.0,
            "{initial:?} vs {filtered:?}"
        );
    }
}

#[test]
fn local_matching_prefers_title_prefixes_but_includes_aliases() {
    let mut library = Library::default();
    library.add(&AnimePage {
        id: 1,
        title: "Bebop".into(),
        ..Default::default()
    });
    library.add(&AnimePage {
        id: 2,
        title: "Cowboy Bebop".into(),
        ..Default::default()
    });
    library.add(&AnimePage {
        id: 3,
        title: "Another title".into(),
        title_romaji: Some("Bebop alias".into()),
        ..Default::default()
    });
    let destinations = |query| {
        matches(
            &library,
            query,
            TitleLanguage::Preferred,
            BrowseMedia::Anime,
            None,
        )
        .into_iter()
        .map(|row| row.destination)
        .collect::<Vec<_>>()
    };
    let pages = destinations("");
    assert_eq!(&pages[..2], [Destination::UpNext, Destination::MyLists]);
    assert_eq!(pages[2..], navigation::PAGE_ORDER.map(Destination::Page));
    assert_eq!(
        destinations("  BEBOP "),
        [
            Destination::Title(1),
            Destination::Title(2),
            Destination::Title(3),
            Destination::Search(BrowseMedia::Anime),
            Destination::Search(BrowseMedia::Manga),
        ]
    );
    assert_eq!(destinations("lists")[0], Destination::MyLists);
    assert_eq!(
        destinations("statistics")[0],
        Destination::Page(View::Statistics)
    );
    assert_eq!(
        destinations("missing"),
        [
            Destination::Search(BrowseMedia::Anime),
            Destination::Search(BrowseMedia::Manga)
        ]
    );
}

#[test]
fn typo_matches_rank_after_literal_hits_and_use_aliases() {
    let mut library = Library::default();
    for (id, title, alias) in [
        (1, "Cowboy Bebop", None),
        (2, "Bbeop Stories", None),
        (3, "Another title", Some("Space Bebop")),
    ] {
        library.add(&AnimePage {
            id,
            title: title.into(),
            title_romaji: alias.map(str::to_owned),
            ..Default::default()
        });
    }
    let results = matches(
        &library,
        "bbeop",
        TitleLanguage::Preferred,
        BrowseMedia::Anime,
        None,
    );
    assert_eq!(results[0].destination, Destination::Title(2));
    assert!(
        results
            .iter()
            .any(|item| item.destination == Destination::Title(1))
    );
    assert!(
        results
            .iter()
            .any(|item| item.destination == Destination::Title(3))
    );
    assert_eq!(
        TypoQuery::new("cowbo bebob")
            .unwrap()
            .distance("cowboy bebop"),
        Some(2)
    );
    assert_eq!(
        TypoQuery::new("bebopp").unwrap().distance("cowboy bebop"),
        Some(1)
    );
    assert!(TypoQuery::new("beb").is_none());
    assert_eq!(
        TypoQuery::new("galaxy").unwrap().distance("cowboy bebop"),
        None
    );
}

#[test]
fn autocomplete_caps_prefix_rows_and_keeps_local_matches_first() {
    let mut library = Library::default();
    library.add(&AnimePage {
        id: 1,
        title: "Home in Space".into(),
        ..Default::default()
    });
    let suggestions = Suggestions {
        literal: [
            ["Home A", "Home B", "Home C", "Home D"]
                .map(str::to_owned)
                .into(),
            ["Home E", "Home F"].map(str::to_owned).into(),
        ],
        typos: [None, None],
    };
    let rows = matches(
        &library,
        "home",
        TitleLanguage::Preferred,
        BrowseMedia::Manga,
        Some(&suggestions),
    );
    assert_eq!(rows.len(), 9);
    assert_eq!(rows[0].destination, Destination::Page(View::Home));
    assert_eq!(rows[1].destination, Destination::Title(1));
    for (row, (title, media)) in rows[2..7].iter().zip([
        ("Home A", BrowseMedia::Manga),
        ("Home B", BrowseMedia::Manga),
        ("Home C", BrowseMedia::Manga),
        ("Home D", BrowseMedia::Manga),
        ("Home E", BrowseMedia::Anime),
    ]) {
        assert_eq!(row.completion(), Some(title));
        assert_eq!(
            row.choice(),
            (Destination::Search(media), Some(title.into()))
        );
    }
    assert_eq!(
        rows[7].choice(),
        (Destination::Search(BrowseMedia::Manga), None)
    );
    assert_eq!(
        rows[8].choice(),
        (Destination::Search(BrowseMedia::Anime), None)
    );
}

#[test]
fn async_suggestions_keep_the_selected_raw_search() {
    let library = Library::default();
    let input = "cowoby bebop";
    let source = MatchSource {
        jumps: recent_test_app().jump_source(),
        library_revision: 0,
        library_len: 0,
        language: TitleLanguage::Preferred,
        media: BrowseMedia::Anime,
        allow_adult: false,
        recent_revision: 0,
        suggestions_token: None,
        online_token: None,
    };
    let title = AnimePage {
        id: 1,
        title: "Cowboy Bebop".into(),
        media_type: Some(MediaKind::Anime),
        ..Default::default()
    };
    let suggestions = Suggestions {
        literal: [vec![], vec![]],
        typos: title_match::corrections(
            [&title],
            input,
            &TypoQuery::new(input).unwrap(),
            source.language,
            source.media,
        ),
    };
    let rows = |suggestions| matches(&library, input, source.language, source.media, suggestions);

    for (selected, media) in [BrowseMedia::Anime, BrowseMedia::Manga]
        .into_iter()
        .enumerate()
    {
        let mut switcher = Switcher::default();
        switcher.replace_results(rows(None), source, true);
        switcher.selected = selected;
        switcher.replace_results(
            rows(Some(&suggestions)),
            MatchSource {
                suggestions_token: Some(1),
                ..source
            },
            false,
        );

        assert_eq!(switcher.results[0].completion(), Some("Cowboy Bebop"));
        assert_eq!(switcher.selected, selected + 1);
        assert_eq!(
            switcher.results[switcher.selected].choice(),
            (Destination::Search(media), None)
        );
    }
}

#[test]
fn online_suggestions_keep_raw_search_selected_on_arrival_and_removal() {
    let library = Library::default();
    let source = MatchSource {
        jumps: recent_test_app().jump_source(),
        library_revision: 0,
        library_len: 0,
        language: TitleLanguage::Preferred,
        media: BrowseMedia::Anime,
        allow_adult: false,
        recent_revision: 0,
        suggestions_token: Some(1),
        online_token: None,
    };
    let raw_rows = || {
        matches(
            &library,
            "cowoby bebop",
            source.language,
            source.media,
            None,
        )
    };
    let titles = ["Cowboy Bebop", "B", "C", "D", "E", "F"].map(str::to_owned);

    for (selected, media) in [BrowseMedia::Anime, BrowseMedia::Manga]
        .into_iter()
        .enumerate()
    {
        let mut switcher = Switcher::default();
        switcher.replace_results(raw_rows(), source, true);
        switcher.selected = selected;
        let mut results = raw_rows();
        results.splice(..0, online_rows(&titles, media));
        switcher.replace_results(
            results,
            MatchSource {
                online_token: Some(1),
                ..source
            },
            false,
        );

        assert_eq!(switcher.results.len(), 7);
        assert_eq!(switcher.results[0].label, "Cowboy Bebop · AniList");
        assert_eq!(
            switcher.results[0].choice(),
            (Destination::Search(media), Some(titles[0].clone()))
        );
        assert_eq!(switcher.selected, selected + 5);
        assert_eq!(
            switcher.results[switcher.selected].choice(),
            (Destination::Search(media), None)
        );

        switcher.replace_results(raw_rows(), source, false);
        assert_eq!(switcher.results.len(), 2);
        assert_eq!(switcher.selected, selected);
    }
}

#[test]
fn palette_search_waits_for_confirmation_then_uses_normal_search() {
    use super::super::List;
    use data::Request;

    for direct in [false, true] {
        let mut app = Zanui::empty(Arc::new(tokio::runtime::Runtime::new().unwrap()));
        app.view = View::Discover;
        if direct {
            app.discover_filters.media = BrowseMedia::Manga;
        }
        app.quick_switcher = Some(Switcher::default());
        let ctx = egui::Context::default();
        let mut frame = |events| {
            super::super::tests::run_pass(
                &ctx,
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.draw_quick_switcher(ctx);
                },
            );
            (app.view, app.listings[&List::Search].request.clone())
        };
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        frame(vec![]);
        frame(vec![]);
        assert_eq!(
            frame(vec![egui::Event::Text("  Pluto  ".into())]),
            (View::Discover, None)
        );
        let modifiers = if direct {
            Modifiers {
                command: true,
                ctrl: true,
                ..Default::default()
            }
        } else {
            assert_eq!(
                frame(vec![key(Key::ArrowDown, Modifiers::NONE)]),
                (View::Discover, None)
            );
            Modifiers::NONE
        };
        let (view, request) = frame(vec![key(Key::Enter, modifiers)]);
        assert_eq!(view, View::Search);
        let Some(Request::Search(spec)) = request else {
            panic!("expected a search request")
        };
        assert_eq!(spec.media, BrowseMedia::Manga);
        assert_eq!(spec.query, "Pluto");
        assert_eq!(app.submitted_query, "Pluto");
        assert!(app.quick_switcher.is_none());
    }
}

fn recent_test_app() -> Zanui {
    Zanui::empty(Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    ))
}

#[test]
fn recents_deduplicate_and_keep_only_the_latest_valid_ids() {
    let mut recents = RecentlyViewed::default();
    for id in 0..=5 {
        recents.record(&Arc::new(AnimePage {
            id,
            ..Default::default()
        }));
    }
    let ids =
        |recents: &RecentlyViewed| recents.pages.iter().map(|page| page.id).collect::<Vec<_>>();
    assert_eq!(ids(&recents), [5, 4, 3]);
    for id in [4, 4, 0] {
        recents.record(&Arc::new(AnimePage {
            id,
            ..Default::default()
        }));
    }
    assert_eq!(ids(&recents), [4, 5, 3]);
}

#[test]
fn restoration_and_refresh_do_not_promote_recent_titles() {
    use super::super::Message;

    let mut app = recent_test_app();
    let ctx = egui::Context::default();
    let ids = |app: &Zanui| {
        app.recently_viewed
            .pages
            .iter()
            .map(|page| page.id)
            .collect::<Vec<_>>()
    };
    app.follow_markdown_link(&ctx, super::super::markdown::Target::Manga(42));
    app.open_full(
        &ctx,
        Arc::new(AnimePage {
            id: 84,
            ..Default::default()
        }),
    );
    assert_eq!(ids(&app), [84, 42]);

    app.go_back(&ctx); // The previously pending detail request is resumed.
    let detail = app.detail.as_ref().unwrap();
    assert!(detail.loading);
    let generation = detail.generation;
    let mut page = (*detail.page).clone();
    page.title = "Refined manga title".into();
    app.accept(Message::CachedDetail {
        generation,
        page: page.clone(),
    });
    assert_eq!(app.recently_viewed.pages[1].title, "Refined manga title");
    page.title_english = Some("English manga title".into());
    app.accept(Message::Detail {
        generation,
        result: Ok(page),
    });
    assert_eq!(
        app.recently_viewed
            .rows(TitleLanguage::English, false)
            .nth(1)
            .unwrap()
            .label,
        "English manga title · Manga"
    );

    app.reload_current_view(&ctx);
    assert_eq!(ids(&app), [84, 42]);
    app.go_forward(&ctx);
    assert_eq!(ids(&app), [84, 42]);
    app.go_back(&ctx);
    let reopened = Arc::clone(&app.detail.as_ref().unwrap().page);
    app.open_full(&ctx, reopened);
    assert_eq!(ids(&app), [42, 84]);
    assert!(ids(&recent_test_app()).is_empty());
}

#[test]
fn empty_switcher_reopens_a_nonlibrary_manga_without_prefetching() {
    let mut app = recent_test_app();
    let ctx = egui::Context::default();
    let manga = Arc::new(AnimePage {
        id: 42,
        title: "Pluto".into(),
        media_type: Some(MediaKind::Manga),
        ..Default::default()
    });
    app.open_full(&ctx, Arc::clone(&manga));
    app.open_full(
        &ctx,
        Arc::new(AnimePage {
            id: 84,
            ..Default::default()
        }),
    );
    app.visit(View::Home);
    assert!(app.workspace.library.entry(42).is_none());
    let generation = app.detail_generation;
    let key = |key, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    let frame = |app: &mut Zanui, events| {
        super::super::tests::run_pass(
            &ctx,
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ctx| {
                app.shortcuts(ctx);
                app.draw_quick_switcher(ctx);
            },
        );
    };
    frame(
        &mut app,
        vec![key(
            Key::K,
            Modifiers {
                ctrl: true,
                command: true,
                ..Modifiers::NONE
            },
        )],
    );
    frame(&mut app, vec![]);
    let switcher = app.quick_switcher.as_ref().unwrap();
    assert_eq!(switcher.results[0].destination, Destination::Recent(84));
    assert_eq!(switcher.results[1].label, "Pluto · Manga");
    assert_eq!(switcher.results[2].destination, Destination::UpNext);

    frame(&mut app, vec![egui::Event::Text("pluto".into())]);
    assert!(
        app.quick_switcher
            .as_ref()
            .unwrap()
            .results
            .iter()
            .all(|row| !matches!(row.destination, Destination::Recent(_)))
    );
    app.quick_switcher.as_mut().unwrap().query = "  ".into();
    frame(&mut app, vec![]);
    assert_eq!(app.detail_generation, generation);
    assert!(
        app.listings
            .values()
            .all(|listing| listing.request.is_none())
    );

    frame(&mut app, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    frame(&mut app, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.quick_switcher.is_none());
    assert_eq!(app.view, View::Detail);
    assert_eq!(app.detail_generation, generation + 1);
    assert!(Arc::ptr_eq(&app.detail.as_ref().unwrap().page, &manga));
    assert_eq!(app.recently_viewed.pages[0].id, 42);
    app.go_back(&ctx);
    assert_eq!(app.view, View::Home);
}

#[test]
fn switcher_default_does_not_override_a_saved_binding() {
    let switcher_key = Action::QuickSwitcher.default_binding();
    let mut custom = Shortcuts::default();
    custom.0.remove(Action::QuickSwitcher.id());
    custom.set(Action::FocusSearch, None).unwrap();
    custom
        .set(Action::Home, Some(switcher_key.clone()))
        .unwrap();
    custom.normalize();
    assert_eq!(custom.get(Action::Home), Some(&switcher_key));
    assert!(custom.get(Action::QuickSwitcher).is_none());
    assert!(custom.get(Action::FocusSearch).is_none());
}

#[test]
fn keyboard_jump_scrolls_to_the_calendar_and_back_restores_the_origin() {
    let mut app = recent_test_app();
    app.view = View::Library;
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    ctx.global_style_mut(|style| style.scroll_animation = egui::style::ScrollAnimation::none());
    let render = |app: &mut Zanui, events| {
        super::super::tests::run_ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(1200.0, 620.0),
                )),
                events,
                ..Default::default()
            },
            |ui| app.draw(ui),
        )
    };
    let key = |key, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    render(
        &mut app,
        vec![key(
            Key::K,
            Modifiers {
                ctrl: true,
                command: true,
                ..Default::default()
            },
        )],
    );
    render(&mut app, vec![egui::Event::Text("calendar".into())]);
    assert_eq!(
        app.quick_switcher.as_ref().unwrap().results[0].destination,
        Destination::Jump(Jump::AiringCalendar)
    );
    render(&mut app, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.view, View::Home);
    assert_eq!(app.history.len(), 1);
    assert!(app.quick_switcher.is_none());
    assert_eq!(
        super::super::jumps::pending(&ctx),
        Some(Jump::AiringCalendar)
    );
    let calendar = |output: egui::FullOutput| {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Airing Calendar" => {
                Some((text.pos + text.galley.size() * 0.5, shape.clip_rect))
            }
            _ => None,
        })
    };
    let initial = calendar(render(&mut app, vec![]));
    let visible = |heading: Option<(egui::Pos2, egui::Rect)>| {
        heading.is_some_and(|(pos, clip)| clip.contains(pos))
    };
    assert!(!visible(initial));
    assert!(
        (0..4).any(|_| visible(calendar(render(&mut app, vec![])))),
        "calendar heading did not scroll into view"
    );
    assert!(super::super::jumps::pending(&ctx).is_none());
    app.jump_to(&ctx, Jump::Trending);
    assert_eq!(
        app.history.len(),
        1,
        "a same-page jump should not push history"
    );
    render(&mut app, vec![]);
    app.go_back(&ctx);
    assert_eq!(app.view, View::Library);
}

#[test]
fn keyboard_opens_selects_and_dismisses_the_switcher() {
    let mut app = Zanui::empty(Arc::new(tokio::runtime::Runtime::new().unwrap()));
    let ctx = egui::Context::default();
    let key = |key, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    let mut render = |events| {
        super::super::tests::run_pass(
            &ctx,
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ctx| {
                app.shortcuts(ctx);
                app.draw_quick_switcher(ctx);
            },
        );
        (
            app.quick_switcher.is_some(),
            app.view,
            app.workspace.collection.is_my_lists(),
        )
    };
    let shortcut = Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    assert!(render(vec![key(Key::K, shortcut)]).0);
    assert!(
        !render(vec![
            egui::Event::Key {
                key: Key::K,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: shortcut,
            },
            key(Key::Escape, Modifiers::NONE),
        ])
        .0
    );
    assert!(render(vec![key(Key::K, shortcut)]).0);
    assert!(render(vec![key(Key::ArrowDown, Modifiers::NONE)]).0);
    assert_eq!(
        render(vec![key(Key::Enter, Modifiers::NONE)]),
        (false, View::Library, true)
    );
}
