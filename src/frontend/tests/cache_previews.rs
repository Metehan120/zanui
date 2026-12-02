use super::*;

fn cached_page(ids: &[usize], label: &str) -> SearchPage {
    SearchPage {
        items: ids
            .iter()
            .map(|&id| AnimePage {
                id,
                title: format!("{label} {id}"),
                fetched_at: 1,
                ..Default::default()
            })
            .collect(),
        has_next_page: true,
        fetched_at: 1,
    }
}

fn ids(app: &Zanui, list: List) -> Vec<usize> {
    app.listings[&list]
        .items
        .iter()
        .map(|item| item.id)
        .collect()
}

#[test]
fn stale_listing_is_visible_while_refreshing_and_survives_failure() {
    let mut app = shelf_app();
    *app.listings.get_mut(&List::Discover).unwrap() = Listing {
        generation: 3,
        loading: true,
        replace_pending: true,
        ..Default::default()
    };
    app.accept(Message::CachedListing {
        list: List::Discover,
        generation: 2,
        page: 1,
        result: cached_page(&[99], "obsolete"),
    });
    assert!(ids(&app, List::Discover).is_empty());
    app.accept(Message::CachedListing {
        list: List::Discover,
        generation: 3,
        page: 1,
        result: cached_page(&[1], "cached"),
    });
    let state = &app.listings[&List::Discover];
    assert_eq!(ids(&app, List::Discover), [1]);
    assert!(state.loading);
    assert_eq!(state.page, 0);
    assert!(state.refreshed_at.is_none());
    app.accept(Message::Listing {
        list: List::Discover,
        generation: 3,
        page: 1,
        result: Err("offline".into()),
    });
    assert_eq!(ids(&app, List::Discover), [1]);
    assert!(!app.listings[&List::Discover].loading);
    app.listings.get_mut(&List::Discover).unwrap().loading = true;
    app.accept(Message::Listing {
        list: List::Discover,
        generation: 3,
        page: 1,
        result: Ok(cached_page(&[2], "fresh")),
    });
    assert_eq!(ids(&app, List::Discover), [2]);
    assert_eq!(app.listings[&List::Discover].page, 1);
}

#[test]
fn appended_cache_preview_does_not_skip_retry_pages_or_keep_removed_items() {
    let mut app = shelf_app();
    let request = Request::feed(data::Feed::Trending);
    *app.listings.get_mut(&List::Trending).unwrap() = Listing {
        items: vec![Arc::new(AnimePage {
            id: 1,
            ..Default::default()
        })],
        request: Some(request.clone()),
        generation: 7,
        page: 1,
        loading: true,
        ..Default::default()
    };
    let confirmed = Arc::clone(&app.listings[&List::Trending].items[0]);
    let mut preview = cached_page(&[2, 1, 3], "cached");
    preview.items.extend(cached_page(&[2], "duplicate").items);
    app.accept(Message::CachedListing {
        list: List::Trending,
        generation: 7,
        page: 2,
        result: preview,
    });
    assert_eq!(ids(&app, List::Trending), [1, 2, 3]);
    assert_eq!(app.listings[&List::Trending].items[1].title, "cached 2");
    assert_eq!(app.listings[&List::Trending].page, 1);
    app.accept(Message::Listing {
        list: List::Trending,
        generation: 7,
        page: 2,
        result: Err("offline".into()),
    });
    assert_eq!(ids(&app, List::Trending), [1, 2, 3]);
    assert_eq!(app.listings[&List::Trending].page, 1);
    assert_eq!(app.listings[&List::Trending].failed_page, Some(2));
    let ctx = egui::Context::default();
    app.view = View::Discover;
    // A retry must retain the confirmed prefix separately from the visible preview.
    app.load(&ctx, List::Trending, request, true);
    let generation = app.listings[&List::Trending].generation;
    app.accept(Message::CachedListing {
        list: List::Trending,
        generation,
        page: 2,
        result: cached_page(&[3, 2], "cached"),
    });
    assert_eq!(ids(&app, List::Trending), [1, 3, 2]);
    app.accept(Message::Listing {
        list: List::Trending,
        generation,
        page: 2,
        result: Ok(cached_page(&[4, 1, 2, 4], "fresh")),
    });
    assert_eq!(ids(&app, List::Trending), [1, 4, 2]);
    assert!(Arc::ptr_eq(
        &app.listings[&List::Trending].items[0],
        &confirmed
    ));
    assert_eq!(app.listings[&List::Trending].items[2].title, "fresh 2");
    assert_eq!(app.listings[&List::Trending].page, 2);
    assert!(app.listings[&List::Trending].preview_base.is_none());
}

#[test]
fn cached_anime_details_are_immediate_and_not_discarded_on_refresh_error() {
    let mut app = shelf_app();
    let ctx = egui::Context::default();
    app.open(
        &ctx,
        Arc::new(AnimePage {
            id: 42,
            ..Default::default()
        }),
    );
    let generation = app.detail_generation;
    app.accept(Message::CachedDetail {
        generation,
        page: AnimePage {
            id: 42,
            title: "Cached title".into(),
            description: "Cached synopsis".into(),
            fetched_at: 1,
            ..Default::default()
        },
    });
    let detail = app.detail.as_ref().unwrap();
    assert_eq!(detail.page.description, "Cached synopsis");
    assert!(detail.loading);
    assert!(detail.refreshed_at.is_none());
    app.accept(Message::Detail {
        generation,
        result: Err("offline".into()),
    });
    assert_eq!(app.detail.as_ref().unwrap().page.title, "Cached title");
    app.open(
        &ctx,
        Arc::new(AnimePage {
            id: 84,
            ..Default::default()
        }),
    );
    app.accept(Message::CachedDetail {
        generation,
        page: AnimePage {
            id: 42,
            title: "Late result".into(),
            ..Default::default()
        },
    });
    assert_eq!(app.detail.as_ref().unwrap().page.id, 84);
}
