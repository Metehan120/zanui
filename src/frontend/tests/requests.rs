use super::*;

#[test]
fn opening_the_spotlight_reuses_fresh_details_and_revalidates_only_when_stale() {
    for fresh in [true, false] {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let mut app = Zanui::empty(runtime);
        let now = zanui::backend::cache::storage::now();
        let page = Arc::new(AnimePage {
            id: 42,
            title: "Loaded spotlight".into(),
            description: "Already loaded synopsis".into(),
            fetched_at: if fresh {
                now
            } else {
                now - zanui::backend::cache::storage::CACHE_TTL.as_secs()
            },
            ..Default::default()
        });
        app.spotlight = Some(crate::frontend::Detail {
            page: Arc::clone(&page),
            refreshed_at: Some(Instant::now()),
            generation: 1,
            loading: false,
            error: None,
            task: None,
        });
        app.open_full(
            &egui::Context::default(),
            Arc::new(AnimePage {
                id: 42,
                ..Default::default()
            }),
        );
        let detail = app.detail.as_ref().unwrap();
        assert!(
            Arc::ptr_eq(&detail.page, &page),
            "even shelf clicks should retain the loaded spotlight data"
        );
        assert_eq!(detail.loading, !fresh);
        assert_eq!(detail.task.is_some(), !fresh);
        assert_eq!(app.detail_loading_since.is_some(), !fresh);
        assert_eq!(app.view, View::Detail);
        assert_eq!(app.history.len(), 1);
    }
}

#[test]
fn list_arrivals_animate_only_changed_or_appended_items() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut app = Zanui::empty(runtime);
    let page = |ids: &[usize]| SearchPage {
        items: ids
            .iter()
            .map(|&id| AnimePage {
                id,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    app.accept(Message::Listing {
        list: List::Search,
        generation: 0,
        page: 1,
        result: Ok(page(&[1, 2])),
    });
    let initial = app.listings[&List::Search].reveal.unwrap();
    assert_eq!(initial.1, 0);
    app.accept(Message::Listing {
        list: List::Search,
        generation: 0,
        page: 1,
        result: Ok(page(&[1, 2])),
    });
    assert_eq!(
        app.listings[&List::Search].reveal,
        Some(initial),
        "unchanged revalidation must not flash existing results"
    );
    app.listings.get_mut(&List::Search).unwrap().replace_pending = false;
    app.accept(Message::Listing {
        list: List::Search,
        generation: 0,
        page: 2,
        result: Ok(page(&[3, 4])),
    });
    assert_eq!(app.listings[&List::Search].reveal.unwrap().1, 2);
    app.accept(Message::Listing {
        list: List::Search,
        generation: 0,
        page: 1,
        result: Ok(page(&[9, 10])),
    });
    assert_eq!(app.listings[&List::Search].reveal.unwrap().1, 0);
}

#[test]
fn logic_processes_completions_without_rendering_a_frame() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut app = Zanui::empty(runtime);
    app.listings.get_mut(&List::Search).unwrap().loading = true;
    app.sender
        .send(Message::Listing {
            list: List::Search,
            generation: 0,
            page: 1,
            result: Ok(SearchPage {
                items: vec![AnimePage {
                    id: 42,
                    ..Default::default()
                }],
                ..Default::default()
            }),
        })
        .unwrap();
    let ctx = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| {
        eframe::App::logic(&mut app, ctx, &mut frame);
    });
    let state = &app.listings[&List::Search];
    assert!(!state.loading);
    assert_eq!(state.items[0].id, 42);
    assert_eq!(ctx.cumulative_frame_nr(), 0);
}

#[test]
fn cached_search_age_and_visible_refresh_follow_the_fifteen_minute_ttl() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut app = Zanui::empty(runtime);
    app.view = View::Search;
    let state = app.listings.get_mut(&List::Search).unwrap();
    state.request = Some(Request::Search("Frieren".into()));
    app.accept(Message::Listing {
        list: List::Search,
        generation: 0,
        page: 1,
        result: Ok(SearchPage {
            fetched_at: zanui::backend::cache::storage::now() - 450,
            ..Default::default()
        }),
    });
    assert!(
        app.listings[&List::Search].refreshed_at.unwrap().elapsed() >= Duration::from_secs(450)
    );
    app.refresh_visible(&egui::Context::default());
    assert!(!app.listings[&List::Search].loading);
    app.listings.get_mut(&List::Search).unwrap().refreshed_at =
        Some(Instant::now() - Duration::from_secs(900));
    app.refresh_visible(&egui::Context::default());
    assert!(app.listings[&List::Search].loading);
}

#[test]
fn manual_cache_clear_invalidates_searches_for_their_full_ttl() {
    let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
    app.listings.get_mut(&List::Search).unwrap().request = Some(Request::Search("Frieren".into()));
    app.prepare_cache_refresh();
    app.accept(Message::CacheCleared(Ok(())));
    assert!(
        app.listings[&List::Search].refreshed_at.unwrap().elapsed() >= Duration::from_secs(900)
    );
}

#[test]
fn stale_responses_do_not_replace_current_search() {
    let runtime = Arc::new(Runtime::new().unwrap());
    let mut app = Zanui::empty(runtime);
    app.listings.get_mut(&List::Search).unwrap().generation = 2;
    app.accept(Message::Listing {
        list: List::Search,
        generation: 1,
        page: 1,
        result: Ok(SearchPage {
            items: vec![AnimePage {
                id: 1,
                ..Default::default()
            }],
            has_next_page: false,
            ..Default::default()
        }),
    });
    assert!(app.listings[&List::Search].items.is_empty());
    app.accept(Message::Listing {
        list: List::Search,
        generation: 2,
        page: 1,
        result: Ok(SearchPage {
            items: vec![AnimePage {
                id: 2,
                ..Default::default()
            }],
            has_next_page: true,
            ..Default::default()
        }),
    });
    assert_eq!(app.listings[&List::Search].items[0].id, 2);
    assert!(app.listings[&List::Search].has_next_page);
}

#[test]
fn adult_controls_are_opt_in_and_disabling_invalidates_results() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut app = Zanui::empty(runtime);
    let ctx = egui::Context::default();
    assert!(!app.workspace.enable_hentai);
    app.search_filters.genre = "Hentai".into();
    app.search_filters.include_adult = true;
    app.search(&ctx);
    assert_eq!(
        app.listings[&List::Search].request,
        Some(Request::Search(data::SearchSpec::default()))
    );
    app.workspace.enable_hentai = true;
    app.search(&ctx);
    let old_generation = app.listings[&List::Search].generation;
    app.listings
        .get_mut(&List::Search)
        .unwrap()
        .items
        .push(Arc::new(AnimePage::default()));
    app.workspace.enable_hentai = false;
    app.disable_adult_content(&ctx);
    let state = &app.listings[&List::Search];
    assert!(state.items.is_empty());
    assert!(state.generation > old_generation);
    assert_eq!(
        state.request,
        Some(Request::Search(data::SearchSpec::default()))
    );
    assert!(!app.search_filters.include_adult);
    assert!(app.search_filters.genre.is_empty());
    assert!(
        app.recent_searches
            .iter()
            .all(|spec| !spec.include_adult && spec.genre != "Hentai")
    );
}

#[test]
fn blank_title_search_loads_without_any_filters() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut app = Zanui::empty(runtime);
    app.query = "   ".into();
    app.search(&egui::Context::default());
    let state = &app.listings[&List::Search];
    assert_eq!(
        state.request,
        Some(Request::Search(data::SearchSpec::default()))
    );
    assert!(state.loading);
    assert_eq!(app.recent_searches.len(), 1);
}

#[test]
fn search_menu_loads_on_first_visit_only() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut app = Zanui::empty(runtime);
    let ctx = egui::Context::default();
    app.navigate(&ctx, View::Search);
    assert_eq!(
        app.listings[&List::Search].request,
        Some(Request::Search(data::SearchSpec::default()))
    );
    assert!(app.listings[&List::Search].loading);
    let generation = app.listings[&List::Search].generation;
    app.navigate(&ctx, View::Home);
    app.navigate(&ctx, View::Search);
    assert_eq!(app.listings[&List::Search].generation, generation);
}

#[test]
fn filter_only_search_and_refresh_preserve_applied_filters() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut app = Zanui::empty(runtime);
    let ctx = egui::Context::default();
    app.search_filters.genre = "Fantasy".into();
    app.search(&ctx);
    let applied = app.listings[&List::Search].request.clone();
    assert!(
        matches!(&applied, Some(Request::Search(spec)) if spec.query.is_empty() && spec.genre == "Fantasy")
    );
    assert_eq!(app.recent_searches.len(), 1);
    app.search_filters.genre = "Comedy".into();
    app.reload_current_view(&ctx);
    assert_eq!(app.listings[&List::Search].request, applied);
    app.search_filters.genre = "Fantasy".into();
    app.search(&ctx);
    assert_eq!(app.recent_searches.len(), 1);
}

#[test]
fn clear_search_clears_results_and_invalidates_pending_responses() {
    let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
    app.submitted_query = "old query".into();
    app.query = "   ".into();
    let state = app.listings.get_mut(&List::Search).unwrap();
    state.generation = 3;
    state.loading = true;
    state.items.push(Arc::new(AnimePage::default()));

    app.clear_search();

    assert!(app.submitted_query.is_empty());
    assert!(app.listings[&List::Search].items.is_empty());
    assert!(!app.listings[&List::Search].loading);
    assert_eq!(app.listings[&List::Search].generation, 4);
}

#[test]
fn pagination_deduplicates_results_and_preserves_progress_on_error() {
    let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
    for (page, ids) in [(1, vec![1, 2]), (2, vec![2, 3])] {
        app.accept(Message::Listing {
            list: List::Discover,
            generation: 0,
            page,
            result: Ok(SearchPage {
                items: ids
                    .into_iter()
                    .map(|id| AnimePage {
                        id,
                        ..Default::default()
                    })
                    .collect(),
                has_next_page: true,
                ..Default::default()
            }),
        });
    }
    assert_eq!(
        app.listings[&List::Discover]
            .items
            .iter()
            .map(|page| page.id)
            .collect::<Vec<_>>(),
        [1, 2, 3]
    );
    app.accept(Message::Listing {
        list: List::Discover,
        generation: 0,
        page: 3,
        result: Err("Temporary failure".into()),
    });
    assert_eq!(app.listings[&List::Discover].page, 2);
    assert_eq!(app.listings[&List::Discover].items.len(), 3);
    assert!(app.listings[&List::Discover].error.is_some());
}

#[test]
fn refreshed_ranges_replace_results_without_losing_page_progress() {
    let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
    let state = app.listings.get_mut(&List::Discover).unwrap();
    state.page = 3;
    state.replace_pending = true;
    state.items.push(Arc::new(AnimePage {
        id: 999,
        ..Default::default()
    }));
    let fetched_at = zanui::backend::cache::storage::now() - 120;
    app.accept(Message::Listing {
        list: List::Discover,
        generation: 0,
        page: 3,
        result: Ok(SearchPage {
            items: vec![AnimePage {
                id: 42,
                ..Default::default()
            }],
            has_next_page: true,
            fetched_at,
        }),
    });
    let state = &app.listings[&List::Discover];
    assert_eq!(state.page, 3);
    assert_eq!(state.items.len(), 1);
    assert_eq!(state.items[0].id, 42);
    assert!(state.refreshed_at.unwrap().elapsed() >= Duration::from_secs(120));
}

#[test]
fn manual_refresh_invalidates_old_results_and_preserves_view_state() {
    let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
    app.view = View::Discover;
    app.genre = "Adventure".into();
    let request = app.discover_request();
    let state = app.listings.get_mut(&List::Discover).unwrap();
    state.generation = 4;
    state.page = 3;
    state.request = Some(request.clone());
    state.items.push(Arc::new(AnimePage {
        id: 42,
        ..Default::default()
    }));

    assert!(app.prepare_cache_refresh());
    assert!(!app.prepare_cache_refresh());
    app.accept(Message::Listing {
        list: List::Discover,
        generation: 4,
        page: 1,
        result: Ok(SearchPage {
            items: vec![AnimePage {
                id: 99,
                ..Default::default()
            }],
            ..Default::default()
        }),
    });
    assert_eq!(app.listings[&List::Discover].items[0].id, 42);
    app.accept(Message::CacheCleared(Ok(())));
    assert!(!app.refreshing_cache);
    assert!(app.cache_reload_pending);
    assert_eq!(app.view, View::Discover);
    assert_eq!(app.listings[&List::Discover].page, 3);
    assert_eq!(app.discover_request(), request);
    assert!(
        app.listings[&List::Discover]
            .refreshed_at
            .unwrap()
            .elapsed()
            >= CACHE_TTL
    );
}

#[test]
fn cache_refresh_cooldown_starts_after_completion_and_blocks_repeat_requests() {
    for result in [Ok(()), Err("injected cache failure".into())] {
        let mut app = shelf_app();
        let ctx = egui::Context::default();
        assert!(app.cache_refresh_status(&ctx).is_none());
        assert!(app.prepare_cache_refresh());
        assert_eq!(
            app.cache_refresh_status(&ctx).as_deref(),
            Some("Refreshing…")
        );
        assert!(!app.prepare_cache_refresh());
        app.accept(Message::CacheCleared(result));
        assert!(!app.refreshing_cache);
        assert!(app.cache_refresh_remaining() > Duration::ZERO);
        assert!(app.cache_refresh_remaining() <= CACHE_REFRESH_COOLDOWN);
        assert!(
            app.cache_refresh_status(&ctx)
                .unwrap()
                .starts_with("Refresh in ")
        );
        let generation = app.listings[&List::Trending].generation;
        assert!(!app.prepare_cache_refresh());
        assert_eq!(app.listings[&List::Trending].generation, generation);
        app.cache_refresh_ready_at = Some(Instant::now() - Duration::from_secs(1));
        assert!(app.cache_refresh_status(&ctx).is_none());
        assert!(app.prepare_cache_refresh());
    }
}

#[test]
fn manual_refresh_failure_is_reported_without_discarding_visible_data() {
    let mut app = Zanui::empty(Arc::new(Runtime::new().unwrap()));
    app.listings
        .get_mut(&List::Trending)
        .unwrap()
        .items
        .push(Arc::new(AnimePage::default()));
    app.prepare_cache_refresh();
    app.accept(Message::CacheCleared(Err("disk unavailable".into())));
    assert_eq!(app.cache_refresh_error.as_deref(), Some("disk unavailable"));
    assert!(!app.refreshing_cache);
    assert!(!app.cache_reload_pending);
    assert_eq!(app.listings[&List::Trending].items.len(), 1);
}
