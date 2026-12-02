use super::*;

#[test]
fn global_history_restores_character_cast_anime_and_home_without_pushes() {
    use crate::frontend::{View, Zanui};

    // Never drive the runtime: routing schedules requests but cannot poll HTTP.
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let ctx = egui::Context::default();
    let mut app = Zanui::empty(runtime);
    assert_eq!(app.view, View::Home);
    assert!(app.history.is_empty());

    app.open(
        &ctx,
        Arc::new(AnimePage {
            id: 42,
            ..Default::default()
        }),
    );
    assert_eq!(app.history.len(), 1);
    app.visit(View::Characters);
    app.characters.cast(&ctx, 42, "Anime A");
    assert_eq!(app.history.len(), 2);
    let cast_source = Source::Cast {
        media_id: 42,
        title: "Anime A".into(),
    };
    assert_eq!(app.characters.source, cast_source);

    // Match the parent UI: remember the pre-show route after opening a card.
    let previous = app.location();
    app.characters.open(&ctx, character(7));
    app.remember_location(previous);
    assert_eq!(app.history.len(), 3);
    let old_list_generation = app.characters.list_generation;
    let old_detail_generation = app.characters.detail_generation;
    app.open(
        &ctx,
        Arc::new(AnimePage {
            id: 84,
            ..Default::default()
        }),
    );
    assert_eq!(app.view, View::Detail);
    assert_eq!(app.detail.as_ref().unwrap().page.id, 84);
    assert_eq!(app.history.len(), 4);

    send_page(
        &app.characters,
        old_list_generation,
        1,
        Ok(page(&[99], false)),
    );
    app.characters
        .sender
        .send(Message::Detail {
            generation: old_detail_generation,
            id: 7,
            result: Err("stale detail failure".into()),
        })
        .unwrap();
    app.go_back(&ctx);
    assert_eq!(app.history.len(), 3);
    assert_eq!(app.view, View::Characters);
    assert_eq!(app.characters.source, cast_source);
    assert_eq!(app.characters.detail.as_ref().unwrap().character.id, 7);
    assert!(app.characters.list_generation > old_list_generation);
    assert!(app.characters.detail_generation > old_detail_generation);
    app.characters.poll(&ctx);
    assert!(app.characters.listing.loading);
    assert!(app.characters.listing.items.is_empty());
    let detail = app.characters.detail.as_ref().unwrap();
    assert!(detail.loading);
    assert!(detail.error.is_none());
    assert_eq!(app.history.len(), 3);

    let resumed_list_generation = app.characters.list_generation;
    let resumed_detail_generation = app.characters.detail_generation;
    app.go_back(&ctx);
    assert_eq!(app.history.len(), 2);
    assert_eq!(app.view, View::Characters);
    assert_eq!(app.characters.source, cast_source);
    assert!(app.characters.detail.is_none());
    assert!(app.characters.list_generation > resumed_list_generation);
    assert!(app.characters.detail_generation > resumed_detail_generation);
    send_page(
        &app.characters,
        resumed_list_generation,
        1,
        Ok(page(&[99], false)),
    );
    app.characters
        .sender
        .send(Message::Detail {
            generation: resumed_detail_generation,
            id: 7,
            result: Ok(character(7)),
        })
        .unwrap();
    app.characters.poll(&ctx);
    assert!(app.characters.listing.items.is_empty());
    assert!(app.characters.listing.loading);
    assert!(app.characters.detail.is_none());
    assert_eq!(app.history.len(), 2);

    app.go_back(&ctx);
    assert_eq!(app.history.len(), 1);
    assert_eq!(app.view, View::Detail);
    assert_eq!(app.detail.as_ref().unwrap().page.id, 42);
    app.go_back(&ctx);
    assert!(app.history.is_empty());
    assert_eq!(app.view, View::Home);
    app.go_back(&ctx);
    assert!(app.history.is_empty());
    assert_eq!(app.view, View::Home);
}

#[test]
fn completed_snapshots_preserve_cast_query_detail_without_requests() {
    let mut browser = navigation_browser();
    let ctx = egui::Context::default();
    for source in [
        Source::Cast {
            media_id: 42,
            title: "Anime title".into(),
        },
        Source::Browse("submitted search".into()),
        Source::Favorites {
            ids: vec![7, 8, 999],
            search: "saved".into(),
        },
    ] {
        browser.set_source(source.clone());
        browser.query = "unsubmitted query".into();
        let generation = browser.prepare_list(1);
        send_page(&browser, generation, 1, Ok(page(&[7, 8], true)));
        browser.poll(&ctx);
        let generation = browser.prepare_list(2);
        send_page(&browser, generation, 2, Err("page unavailable".into()));
        browser.poll(&ctx);
        browser.open(&ctx, character(7));
        browser.accept(Message::Detail {
            generation: browser.detail_generation,
            id: 7,
            result: Ok(Character {
                description: "Full description".into(),
                ..character(7)
            }),
        });
        let detail = browser.detail.as_mut().unwrap();
        detail.show_spoilers = true;
        detail.error = Some("retained detail error".into());
        let state = browser.snapshot();
        let key = browser.scroll_key();
        browser.set_source(Source::Browse("other".into()));
        browser.restore(&ctx, state.clone(), true);

        assert_eq!(browser.source, source);
        assert_eq!(browser.query, "unsubmitted query");
        assert_eq!(browser.scroll_key(), key);
        assert_eq!(
            browser
                .listing
                .items
                .iter()
                .map(|item| item.id)
                .collect::<Vec<_>>(),
            [7, 8]
        );
        assert!(browser.listing.started);
        assert_eq!(browser.listing.page, 1);
        assert!(browser.listing.has_next_page);
        assert_eq!(browser.listing.failed_page, Some(2));
        assert_eq!(browser.listing.error.as_deref(), Some("page unavailable"));
        assert_eq!(browser.listing.checked_at, state.listing.checked_at);
        let detail = browser.detail.as_ref().unwrap();
        assert_eq!(detail.character.id, 7);
        assert_eq!(detail.character.description, "Full description");
        assert!(detail.show_spoilers);
        assert_eq!(detail.error.as_deref(), Some("retained detail error"));
        assert_eq!(detail.checked_at, state.detail.as_ref().unwrap().checked_at);
        browser.refresh_if_due(&ctx);
        assert!(browser.detail.as_ref().unwrap().task.is_none());
        assert!(!browser.detail.as_ref().unwrap().loading);
        browser.close_detail();
        browser.refresh_if_due(&ctx);
        assert!(browser.listing.task.is_none());
        assert!(!browser.listing.loading);
    }
}

#[test]
fn restore_resumes_in_flight_pages_and_rejects_queued_old_generations() {
    let mut browser = navigation_browser();
    let ctx = egui::Context::default();
    let generation = browser.prepare_list(1);
    send_page(&browser, generation, 1, Ok(page(&[7], true)));
    browser.poll(&ctx);
    browser.load_list(&ctx, 2);
    browser.open(&ctx, character(7));
    let state = browser.snapshot();
    let old_list = browser.list_generation;
    let old_detail = browser.detail_generation;
    send_page(&browser, old_list, 2, Ok(page(&[99], false)));
    browser
        .sender
        .send(Message::Detail {
            generation: old_detail,
            id: 7,
            result: Err("late failure".into()),
        })
        .unwrap();

    browser.restore(&ctx, state, true);
    assert!(browser.list_generation > old_list);
    assert!(browser.detail_generation > old_detail);
    assert!(browser.listing.task.is_some());
    assert_eq!(browser.listing.requested_page, Some(2));
    assert!(browser.detail.as_ref().unwrap().task.is_some());
    browser.poll(&ctx);
    assert!(browser.listing.loading);
    assert_eq!(browser.listing.items.len(), 1);
    assert_eq!(browser.listing.items[0].id, 7);
    assert!(browser.detail.as_ref().unwrap().loading);
    assert!(browser.detail.as_ref().unwrap().error.is_none());

    send_page(&browser, browser.list_generation, 2, Ok(page(&[8], false)));
    browser.accept(Message::Detail {
        generation: browser.detail_generation,
        id: 7,
        result: Ok(character(7)),
    });
    browser.poll(&ctx);
    assert_eq!(browser.listing.page, 2);
    assert_eq!(browser.listing.items.len(), 2);
    assert!(!browser.detail.as_ref().unwrap().loading);
}

#[test]
fn restore_without_requests_defers_interrupted_work_to_normal_refresh() {
    let mut browser = navigation_browser();
    let ctx = egui::Context::default();
    browser.browse(&ctx);
    browser.listing.checked_at = Some(Instant::now());
    browser.open(&ctx, character(7));
    browser.detail.as_mut().unwrap().checked_at = Some(Instant::now());
    let state = browser.snapshot();
    browser.restore(&ctx, state, false);
    assert!(browser.listing.task.is_none());
    assert!(!browser.listing.loading);
    assert!(browser.listing.requested_page.is_none());
    assert!(browser.listing.checked_at.is_none());
    let detail = browser.detail.as_ref().unwrap();
    assert!(detail.task.is_none());
    assert!(!detail.loading);
    assert!(detail.checked_at.is_none());
    browser.refresh_if_due(&ctx);
    assert!(browser.detail.as_ref().unwrap().loading);
    browser.close_detail();
    browser.refresh_if_due(&ctx);
    assert!(browser.listing.loading);

    // A never-started listing remains lazy after restoration as well.
    let empty = navigation_browser().snapshot();
    browser.restore(&ctx, empty, true);
    browser.refresh_if_due(&ctx);
    assert!(!browser.listing.started);
    assert!(browser.listing.task.is_none());
}
