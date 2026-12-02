use super::*;

#[test]
fn navigation_loads_lazily_and_reuses_the_current_listing() {
    // Never drive this runtime: navigation can schedule requests without
    // polling a backend future or touching the network in this test.
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut browser = CharacterBrowser::new(runtime);
    let ctx = egui::Context::default();
    assert!(!browser.listing.started);
    assert!(browser.listing.task.is_none());
    browser.browse(&ctx);
    let popular_generation = browser.list_generation;
    assert!(browser.listing.loading);
    assert_eq!(browser.source, Source::Browse(String::new()));
    browser.browse(&ctx);
    assert_eq!(browser.list_generation, popular_generation);

    browser.cast(&ctx, 42, "Original title");
    let cast_generation = browser.list_generation;
    assert!(cast_generation > popular_generation);
    browser.cast(&ctx, 42, "Updated title");
    assert_eq!(browser.list_generation, cast_generation);
    assert_eq!(
        browser.source,
        Source::Cast {
            media_id: 42,
            title: "Updated title".into()
        }
    );
    browser.refresh(&ctx);
    assert!(browser.list_generation > cast_generation);
    assert_eq!(browser.listing.requested_page, Some(1));
    browser.browse(&ctx);
    assert_eq!(browser.source, Source::Browse(String::new()));
    assert!(browser.listing.loading);
}

#[test]
fn stale_search_and_cast_responses_are_ignored() {
    let mut browser = CharacterBrowser::new(Arc::new(Runtime::new().unwrap()));
    let ctx = egui::Context::default();
    let old = browser.prepare_list(1);
    browser.set_source(Source::Browse("current".into()));
    let current = browser.prepare_list(1);
    send_page(&browser, old, 1, Ok(page(&[1], false)));
    send_page(&browser, old, 1, Err("old failure".into()));
    assert!(browser.poll(&ctx).is_empty());
    assert!(browser.listing.loading);
    assert!(browser.listing.items.is_empty());
    assert!(browser.listing.error.is_none());
    send_page(&browser, current, 1, Ok(page(&[2], true)));
    browser.poll(&ctx);
    assert_eq!(browser.listing.items[0].id, 2);

    browser.set_source(Source::Cast {
        media_id: 10,
        title: "First anime".into(),
    });
    let old_cast = browser.prepare_list(1);
    browser.set_source(Source::Cast {
        media_id: 20,
        title: "Second anime".into(),
    });
    let current_cast = browser.prepare_list(1);
    send_page(&browser, old_cast, 1, Ok(page(&[3], false)));
    send_page(&browser, current, 1, Err("late search failure".into()));
    send_page(&browser, current_cast, 1, Ok(page(&[4], false)));
    browser.poll(&ctx);
    assert_eq!(browser.listing.items.len(), 1);
    assert_eq!(browser.listing.items[0].id, 4);
    assert!(browser.listing.error.is_none());
}

#[test]
fn pagination_deduplicates_and_retry_preserves_progress() {
    let mut browser = CharacterBrowser::new(Arc::new(Runtime::new().unwrap()));
    let ctx = egui::Context::default();
    let generation = browser.prepare_list(1);
    send_page(&browser, generation, 1, Ok(page(&[1, 1, 2], true)));
    browser.poll(&ctx);
    let generation = browser.prepare_list(2);
    send_page(&browser, generation, 2, Err("offline".into()));
    assert_eq!(
        browser.poll(&ctx),
        vec![("Characters failed", "offline".into())]
    );
    assert!(browser.poll(&ctx).is_empty());
    assert_eq!(browser.listing.page, 1);
    assert_eq!(browser.listing.failed_page, Some(2));
    assert_eq!(browser.listing.items.len(), 2);
    assert!(browser.listing.has_next_page);
    let generation = browser.prepare_list(2);
    send_page(&browser, generation, 2, Ok(page(&[2, 3], false)));
    browser.poll(&ctx);
    assert_eq!(browser.listing.page, 2);
    assert_eq!(
        browser
            .listing
            .items
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert!(!browser.listing.has_next_page);
    assert!(browser.listing.error.is_none());

    let generation = browser.prepare_list(1);
    send_page(&browser, generation, 1, Err("refresh failed".into()));
    browser.poll(&ctx);
    assert_eq!(browser.listing.items.len(), 3);
    assert_eq!(browser.listing.page, 2);
    let generation = browser.prepare_list(1);
    send_page(&browser, generation, 1, Ok(page(&[4], true)));
    browser.poll(&ctx);
    assert_eq!(browser.listing.items.len(), 1);
    assert_eq!(browser.listing.items[0].id, 4);
    assert_eq!(browser.listing.page, 1);
}

#[test]
fn detail_generations_reject_late_results_even_for_the_same_character() {
    let mut browser = CharacterBrowser::new(Arc::new(Runtime::new().unwrap()));
    let ctx = egui::Context::default();
    browser.detail = Some(Detail {
        character: character(1),
        ..Default::default()
    });
    let (old, id) = browser.prepare_detail().unwrap();
    browser.close_detail();
    browser.detail = Some(Detail {
        character: character(1),
        ..Default::default()
    });
    let (current, _) = browser.prepare_detail().unwrap();
    browser
        .sender
        .send(Message::Detail {
            generation: old,
            id,
            result: Err("late failure".into()),
        })
        .unwrap();
    browser.poll(&ctx);
    assert!(browser.detail.as_ref().unwrap().loading);
    assert!(browser.detail.as_ref().unwrap().error.is_none());
    browser
        .sender
        .send(Message::Detail {
            generation: current,
            id,
            result: Ok(Character {
                description: "Current details".into(),
                ..character(1)
            }),
        })
        .unwrap();
    browser.poll(&ctx);
    let detail = browser.detail.as_ref().unwrap();
    assert!(!detail.loading);
    assert_eq!(detail.character.description, "Current details");
    browser.close_detail();
    browser
        .sender
        .send(Message::Detail {
            generation: current,
            id,
            result: Ok(character(1)),
        })
        .unwrap();
    browser.poll(&ctx);
    assert!(browser.detail.is_none());
}

#[test]
fn invalidation_cancels_work_preserves_the_view_and_allows_refresh() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut browser = CharacterBrowser::new(Arc::clone(&runtime));
    let ctx = egui::Context::default();
    let source = Source::Cast {
        media_id: 42,
        title: "Current anime".into(),
    };
    browser.set_source(source.clone());
    browser.query = "unfinished search".into();
    browser.listing.items = vec![character(1)];
    browser.listing.page = 2;
    browser.listing.has_next_page = true;
    let old_list = browser.prepare_list(3);
    let list_task = runtime.spawn(std::future::pending::<()>());
    let list_abort = list_task.abort_handle();
    browser.listing.task = Some(list_task);
    browser.detail = Some(Detail {
        character: character(5),
        show_spoilers: true,
        ..Default::default()
    });
    let (old_detail, id) = browser.prepare_detail().unwrap();
    let detail_task = runtime.spawn(std::future::pending::<()>());
    let detail_abort = detail_task.abort_handle();
    browser.detail.as_mut().unwrap().task = Some(detail_task);

    // Completions already queued before the clear must also be rejected.
    send_page(&browser, old_list, 3, Ok(page(&[99], false)));
    browser
        .sender
        .send(Message::Detail {
            generation: old_detail,
            id,
            result: Ok(character(99)),
        })
        .unwrap();
    browser.invalidate();
    wait_for_cancellation(&runtime, &[list_abort, detail_abort]);
    send_page(&browser, old_list, 3, Err("late list failure".into()));
    browser
        .sender
        .send(Message::Detail {
            generation: old_detail,
            id,
            result: Err("late detail failure".into()),
        })
        .unwrap();
    browser.poll(&ctx);

    assert!(browser.list_generation > old_list);
    assert!(browser.detail_generation > old_detail);
    assert_eq!(browser.source, source);
    assert_eq!(browser.query, "unfinished search");
    assert_eq!(browser.listing.items[0].id, 1);
    assert_eq!(browser.listing.page, 2);
    assert!(browser.listing.has_next_page);
    assert!(browser.listing.started);
    assert!(!browser.listing.loading);
    assert!(browser.listing.task.is_none());
    assert!(browser.listing.requested_page.is_none());
    assert!(browser.listing.error.is_none());
    let detail = browser.detail.as_ref().unwrap();
    assert_eq!(detail.character.id, 5);
    assert!(detail.show_spoilers);
    assert!(!detail.loading);
    assert!(detail.task.is_none());
    assert!(detail.error.is_none());

    // Do not drive the runtime after scheduling real backend futures.
    browser.refresh(&ctx);
    let current_detail = browser.detail_generation;
    browser
        .sender
        .send(Message::Detail {
            generation: old_detail,
            id,
            result: Err("stale after refresh".into()),
        })
        .unwrap();
    browser.poll(&ctx);
    assert!(browser.detail.as_ref().unwrap().loading);
    assert!(browser.detail.as_ref().unwrap().task.is_some());
    browser
        .sender
        .send(Message::Detail {
            generation: current_detail,
            id,
            result: Ok(Character {
                description: "Refreshed details".into(),
                ..character(id)
            }),
        })
        .unwrap();
    browser.poll(&ctx);
    let detail = browser.detail.as_ref().unwrap();
    assert_eq!(detail.character.description, "Refreshed details");
    assert!(detail.show_spoilers);
    assert!(!detail.loading);
    assert!(detail.checked_at.is_some());

    browser.close_detail();
    browser.refresh(&ctx);
    assert!(browser.listing.loading);
    assert!(browser.listing.task.is_some());
    send_page(&browser, old_list, 3, Ok(page(&[99], false)));
    send_page(&browser, browser.list_generation, 1, Ok(page(&[2], true)));
    browser.poll(&ctx);
    assert_eq!(browser.listing.items.len(), 1);
    assert_eq!(browser.listing.items[0].id, 2);
    assert_eq!(browser.listing.page, 1);
    assert_eq!(browser.source, source);
    assert!(!browser.listing.loading);
}

#[test]
fn visible_ttl_refresh_is_lazy_single_flight_and_backs_off_on_failure() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut browser = CharacterBrowser::new(runtime);
    let ctx = egui::Context::default();
    browser.refresh_if_due(&ctx);
    assert!(!browser.listing.started);
    assert!(browser.listing.task.is_none());

    browser.listing.started = true;
    browser.listing.items = vec![character(1)];
    browser.listing.checked_at = Some(Instant::now());
    browser.refresh_if_due(&ctx);
    assert_eq!(browser.list_generation, 0);
    browser.listing.checked_at = Some(Instant::now() - CACHE_TTL);
    browser.detail = Some(Detail {
        character: character(1),
        checked_at: Some(Instant::now()),
        ..Default::default()
    });
    browser.refresh_if_due(&ctx);
    assert_eq!(browser.list_generation, 0);
    assert_eq!(browser.detail_generation, 0);

    browser.detail.as_mut().unwrap().checked_at = Some(Instant::now() - CACHE_TTL);
    browser.refresh_if_due(&ctx);
    let generation = browser.detail_generation;
    assert!(browser.detail.as_ref().unwrap().loading);
    assert!(browser.detail.as_ref().unwrap().task.is_some());
    assert!(browser.listing.task.is_none());
    browser.refresh_if_due(&ctx);
    assert_eq!(browser.detail_generation, generation);
    browser.accept(Message::Detail {
        generation,
        id: 1,
        result: Err("offline".into()),
    });
    browser.refresh_if_due(&ctx);
    assert_eq!(browser.detail_generation, generation);
    assert!(!browser.detail.as_ref().unwrap().loading);
    assert_eq!(browser.detail.as_ref().unwrap().character.id, 1);

    browser.close_detail();
    browser.refresh_if_due(&ctx);
    let generation = browser.list_generation;
    assert!(browser.listing.loading);
    assert!(browser.listing.task.is_some());
    browser.refresh_if_due(&ctx);
    assert_eq!(browser.list_generation, generation);
    browser.accept(Message::Listing {
        generation,
        page: 1,
        result: Err("offline".into()),
    });
    browser.refresh_if_due(&ctx);
    assert_eq!(browser.list_generation, generation);
    assert!(!browser.listing.loading);
    assert_eq!(browser.listing.items[0].id, 1);
}

#[test]
fn cache_preview_stays_pending_during_slow_refresh_then_is_replaced() {
    let mut browser = navigation_browser();
    let ctx = egui::Context::default();
    let age = Instant::now() - CACHE_TTL;
    browser.listing.checked_at = Some(age);
    let generation = browser.prepare_list(1);
    browser.accept(Message::CachedListing {
        generation,
        page: 1,
        result: page(&[1, 2, 3], true),
    });
    assert_eq!(browser.listing.items.len(), 3);
    assert!(browser.listing.loading);
    assert_eq!(browser.listing.requested_page, Some(1));
    assert_eq!(browser.listing.checked_at, Some(age));
    browser.refresh_if_due(&ctx);
    assert_eq!(browser.list_generation, generation);
    browser.accept(Message::Listing {
        generation,
        page: 1,
        result: Ok(page(&[3, 1], false)),
    });
    assert_eq!(
        browser
            .listing
            .items
            .iter()
            .map(|c| c.id)
            .collect::<Vec<_>>(),
        [3, 1]
    );
    assert!(!browser.listing.loading);
    // Delayed previews cannot overwrite the final response.
    browser.accept(Message::CachedListing {
        generation,
        page: 1,
        result: page(&[99], true),
    });
    assert_eq!(browser.listing.items[0].id, 3);
}

#[test]
fn appended_preview_failure_retry_and_navigation_keep_confirmed_page_and_prefix() {
    let mut browser = navigation_browser();
    let ctx = egui::Context::default();
    let generation = browser.prepare_list(1);
    browser.accept(Message::Listing {
        generation,
        page: 1,
        result: Ok(page(&[1, 2], true)),
    });
    let generation = browser.prepare_list(2);
    browser.accept(Message::CachedListing {
        generation,
        page: 2,
        result: page(&[2, 3, 4], false),
    });
    assert_eq!(browser.listing.page, 1);
    assert_eq!(browser.listing.items.len(), 4);
    let state = browser.snapshot();
    browser.restore(&ctx, state, true);
    assert_eq!(browser.listing.requested_page, Some(2));
    browser.accept(Message::CachedListing {
        generation,
        page: 2,
        result: page(&[99], false),
    });
    assert_eq!(browser.listing.items.len(), 4);
    let generation = browser.list_generation;
    browser.accept(Message::Listing {
        generation,
        page: 2,
        result: Err("offline".into()),
    });
    assert_eq!(browser.listing.page, 1);
    assert_eq!(browser.listing.failed_page, Some(2));
    assert_eq!(browser.listing.items.len(), 4);
    let backoff = browser.listing.checked_at;
    let generation = browser.prepare_list(2);
    browser.accept(Message::CachedListing {
        generation,
        page: 2,
        result: page(&[2, 3, 4], false),
    });
    assert_eq!(browser.listing.checked_at, backoff);
    assert_eq!(browser.listing.page, 1);
    browser.accept(Message::Listing {
        generation,
        page: 2,
        result: Ok(page(&[2, 5, 3], false)),
    });
    assert_eq!(
        browser
            .listing
            .items
            .iter()
            .map(|c| c.id)
            .collect::<Vec<_>>(),
        [1, 2, 5, 3]
    );
    assert_eq!(browser.listing.page, 2);
    assert!(browser.listing.preview_base.is_none());
}

#[test]
fn detail_preview_retained_on_error_and_fresh_detail_replaces_removed_media() {
    let mut browser = navigation_browser();
    let ctx = egui::Context::default();
    browser.detail = Some(Detail {
        character: character(7),
        ..Default::default()
    });
    let (generation, id) = browser.prepare_detail().unwrap();
    let mut cached = character(id);
    cached.description = "Cached profile".into();
    cached.media.push(CharacterMedia {
        id: 42,
        media_type: Some(zanui::backend::cache::MediaKind::Manga),
        episodes: None,
        chapters: Some(100),
        volumes: Some(10),
        title: "Cached related title".into(),
        title_english: None,
        title_romaji: None,
        title_native: None,
        image: String::new(),
    });
    browser.accept(Message::CachedDetail {
        generation,
        id,
        character: cached,
    });
    assert!(browser.detail.as_ref().unwrap().loading);
    assert!(browser.detail.as_ref().unwrap().checked_at.is_none());
    browser.refresh_if_due(&ctx);
    assert_eq!(browser.detail_generation, generation);
    browser.accept(Message::Detail {
        generation,
        id,
        result: Err("offline".into()),
    });
    assert_eq!(
        browser.detail.as_ref().unwrap().character.description,
        "Cached profile"
    );
    assert_eq!(browser.detail.as_ref().unwrap().character.media.len(), 1);
    let backoff = browser.detail.as_ref().unwrap().checked_at;
    let (next, _) = browser.prepare_detail().unwrap();
    browser.accept(Message::CachedDetail {
        generation: next,
        id,
        character: character(id),
    });
    assert_eq!(browser.detail.as_ref().unwrap().checked_at, backoff);
    assert_eq!(
        browser.detail.as_ref().unwrap().character.description,
        "Cached profile"
    );
    browser.accept(Message::Detail {
        generation: next,
        id,
        result: Ok(character(id)),
    });
    assert!(browser.detail.as_ref().unwrap().character.media.is_empty());
    assert!(
        browser
            .detail
            .as_ref()
            .unwrap()
            .character
            .description
            .is_empty()
    );
    browser.close_detail();
    browser.accept(Message::CachedDetail {
        generation: next,
        id,
        character: character(id),
    });
    assert!(browser.detail.is_none());
}

#[test]
fn switching_and_dropping_cancel_owned_tasks() {
    let runtime = Arc::new(Runtime::new().unwrap());
    let mut browser = CharacterBrowser::new(Arc::clone(&runtime));
    let listing_task = runtime.spawn(std::future::pending::<()>());
    browser.listing.task = Some(listing_task);
    let listing_abort = browser.listing.task.as_ref().unwrap().abort_handle();
    browser.set_source(Source::Browse("new".into()));
    wait_for_cancellation(&runtime, &[listing_abort]);

    browser.detail = Some(Detail::default());
    let detail_task = runtime.spawn(std::future::pending::<()>());
    let detail_abort = detail_task.abort_handle();
    browser.detail.as_mut().unwrap().task = Some(detail_task);
    let listing_task = runtime.spawn(std::future::pending::<()>());
    let listing_abort = listing_task.abort_handle();
    browser.listing.task = Some(listing_task);
    drop(browser);
    wait_for_cancellation(&runtime, &[detail_abort, listing_abort]);
}

fn wait_for_cancellation(runtime: &Runtime, handles: &[tokio::task::AbortHandle]) {
    runtime.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while handles.iter().any(|handle| !handle.is_finished()) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("owned tasks should be cancelled");
    });
}
