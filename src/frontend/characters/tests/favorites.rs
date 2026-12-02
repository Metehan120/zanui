use super::*;

#[test]
fn favorite_filter_checks_local_membership_and_names_without_changing_public_counts() {
    let mut browser = navigation_browser();
    let mut favorites = BTreeSet::from([1, 999]);
    browser.source = Source::Favorites {
        ids: favorites.iter().copied().collect(),
        search: "CHARACTER 1".into(),
    };
    let mut saved = character(1);
    saved.favourites = 321;
    assert!(browser.matches_favorites(&saved, &favorites));
    assert!(!browser.matches_favorites(&character(2), &favorites));
    assert!(!browser.matches_favorites(&character(999), &favorites));
    favorites.remove(&1);
    assert!(!browser.matches_favorites(&saved, &favorites));
    assert_eq!(saved.favourites, 321);
    assert!(browser.listing.task.is_none());
}

#[test]
fn favorite_request_identity_includes_saved_ids_and_search_and_rejects_stale_pages() {
    let mut browser = navigation_browser();
    browser.set_source(Source::Favorites {
        ids: vec![1],
        search: String::new(),
    });
    let old = browser.prepare_list(1);
    browser.set_source(Source::Favorites {
        ids: vec![999],
        search: String::new(),
    });
    let current = browser.prepare_list(1);
    browser.accept(Message::Listing {
        generation: old,
        page: 1,
        result: Ok(page(&[1], false)),
    });
    assert!(browser.listing.items.is_empty());
    browser.accept(Message::Listing {
        generation: current,
        page: 1,
        result: Ok(page(&[999], false)),
    });
    assert_eq!(browser.listing.items[0].id, 999);
    browser.set_source(Source::Favorites {
        ids: vec![999],
        search: "new query".into(),
    });
    assert!(browser.listing.items.is_empty());
    assert!(browser.list_generation > current);
}

#[test]
fn empty_favorites_load_without_a_task_and_refresh_reconciles_observed_membership() {
    let mut browser = navigation_browser();
    let ctx = egui::Context::default();
    browser.set_source(Source::Favorites {
        ids: vec![],
        search: "saved".into(),
    });
    browser.load_list(&ctx, 1);
    assert!(browser.listing.started);
    assert!(!browser.listing.loading);
    assert!(browser.listing.items.is_empty());
    assert!(!browser.listing.has_next_page);
    assert!(browser.listing.task.is_none());
    browser.known_favorites = Some(vec![999]);
    browser.refresh(&ctx);
    assert_eq!(
        browser.source,
        Source::Favorites {
            ids: vec![999],
            search: "saved".into()
        }
    );
    assert_eq!(browser.listing.requested_page, Some(1));
    let stale = browser.list_generation;
    browser.known_favorites = Some(vec![]);
    browser.refresh(&ctx);
    assert!(browser.listing.task.is_none());
    browser.accept(Message::Listing {
        generation: stale,
        page: 1,
        result: Ok(page(&[999], false)),
    });
    assert!(browser.listing.items.is_empty());
}

#[test]
fn heart_and_card_have_separate_hit_targets_and_heart_never_navigates() {
    let mut browser = navigation_browser();
    let mut images = Images::new(Arc::clone(&browser.runtime));
    images.set_paused(true);
    let ctx = egui::Context::default();
    let mut favorites = BTreeSet::new();
    let mut heart_rect = egui::Rect::NOTHING;
    let mut card_rect = egui::Rect::NOTHING;
    let mut navigation_clicks = 0;
    let mut frame = |events: Vec<egui::Event>| {
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        ui.vertical(|ui| {
                            let card = portrait_card(
                                ui,
                                &mut images,
                                ("character", 42),
                                200.0,
                                "Character",
                                "",
                                "",
                                "10 favourites",
                            );
                            card_rect = card.rect;
                            let heart = super::super::widgets::favorite_in_rect(
                                ui,
                                &mut favorites,
                                42,
                                card.rect,
                            );
                            heart_rect = heart.rect;
                            if card.clicked() && !heart.contains_pointer() {
                                navigation_clicks += 1;
                            }
                        });
                    })
                });
            },
        );
        (card_rect, heart_rect)
    };
    frame(vec![]);
    let (card, heart) = frame(vec![]);
    assert!(card.contains_rect(heart));
    assert!(heart.center().x > card.center().x);
    assert!(heart.center().y > card.center().y);
    for pos in [heart.center(), heart.center(), card.center()] {
        for pressed in [true, false] {
            frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
    }
    drop(frame);
    assert!(favorites.is_empty());
    assert_eq!(navigation_clicks, 1);
    assert!(browser.detail.is_none());
    assert!(browser.listing.task.is_none());
    browser.poll(&ctx);
    assert!(browser.receiver.try_recv().is_err());
}
