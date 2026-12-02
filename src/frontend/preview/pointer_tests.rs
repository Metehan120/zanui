use eframe::egui::vec2;
use zanui::backend::cache::ImageType;

use super::{view::anime_heading, *};
use crate::frontend::images::Images;
use crate::frontend::{List, View, Zanui, configure_style};
use zanui::backend::cache::{MediaKind, NextAiring, Season, Status};

fn manga_fixture() -> AnimePage {
    AnimePage {
        id: 42,
        title: "Manga fixture".into(),
        media_type: Some(MediaKind::Manga),
        status: Some(Status::Airing),
        chapters: Some(80),
        volumes: Some(8),
        start_date: Some("2020-01-02".into()),
        end_date: Some("2025-03-04".into()),
        // Even stale broadcast metadata must not turn a manga into an anime UI.
        episodes: Some(12),
        duration_minutes: Some(24),
        season: Some(Season::Fall),
        season_year: Some(2026),
        next_airing: Some(NextAiring {
            episode: 7,
            airing_at: zanui::backend::cache::storage::now() as i64 + 7200,
        }),
        studios: vec!["Anime-only studio".into()],
        studio_links: vec![StudioLink {
            id: 2,
            name: "Anime-only studio".into(),
            is_animation_studio: true,
        }],
        ..Default::default()
    }
}

fn rendered_text(output: &egui::FullOutput) -> Vec<&str> {
    output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        })
        .collect()
}

fn text_center(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
    output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing {label}: {:?}", rendered_text(output)))
}

fn pointer_click(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

#[test]
fn character_related_title_preview_preserves_media_kind_totals_and_history() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    for width in [320.0, 1000.0] {
        for (kind, label) in [
            (Some(MediaKind::Manga), "Manga"),
            (Some(MediaKind::Anime), "Anime"),
            (None, "Media"),
        ] {
            let ctx = egui::Context::default();
            configure_style(&ctx);
            let mut preview = Preview::new(Arc::clone(&runtime));
            let mut images = Images::new(Arc::clone(&runtime));
            images.set_paused(true);
            preview.target = Some(Target::Character(Arc::new(community::Character {
                id: 7,
                name: "Related titles fixture".into(),
                media: vec![community::CharacterMedia {
                    id: 42,
                    media_type: kind,
                    episodes: (kind == Some(MediaKind::Anime)).then_some(12),
                    chapters: (kind == Some(MediaKind::Manga)).then_some(80),
                    volumes: (kind == Some(MediaKind::Manga)).then_some(8),
                    title: "Related title".into(),
                    title_english: None,
                    title_romaji: None,
                    title_native: None,
                    image: String::new(),
                }],
                ..Default::default()
            })));
            let mut render = |preview: &mut Preview, events| {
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
            render(&mut preview, vec![]);
            let output = render(&mut preview, vec![]);
            let labels = rendered_text(&output);
            assert!(labels.contains(&"Related titles"));
            assert!(labels.contains(&format!("{label} · Open title").as_str()));
            assert!(!labels.contains(&"Related anime"));
            assert!(!labels.contains(&"Open anime"));
            let title = text_center(&output, "Related title");
            for pressed in [true, false] {
                render(&mut preview, pointer_click(title, pressed));
            }
            let Some(Target::Anime(page)) = &preview.target else {
                panic!("Related title must replace only the preview");
            };
            assert_eq!(page.id, 42);
            assert_eq!(page.media_type, kind);
            assert_eq!(
                page.episodes,
                (kind == Some(MediaKind::Anime)).then_some(12)
            );
            assert_eq!(
                page.chapters,
                (kind == Some(MediaKind::Manga)).then_some(80)
            );
            assert_eq!(page.volumes, (kind == Some(MediaKind::Manga)).then_some(8));
            assert!(matches!(page.image, ImageType::Missing));
            assert_eq!(preview.history.len(), 1);
            assert!(take_request(&ctx).is_none());
            if kind == Some(MediaKind::Manga) {
                render(&mut preview, vec![]);
                let output = render(&mut preview, vec![]);
                let labels = rendered_text(&output);
                for label in ["Manga", "·  80 chapters", "·  8 volumes"] {
                    assert!(labels.contains(&label), "Missing {label}: {labels:?}");
                }
                assert!(!labels.iter().any(|label| label.contains("episodes")));
            }
            preview.back(&ctx);
            assert!(
                matches!(&preview.target, Some(Target::Character(character)) if character.id == 7)
            );
            assert!(preview.history.is_empty());
        }
    }
}

#[test]
fn manga_preview_heading_and_popup_use_publication_metadata_only() {
    for (status, expected) in [
        (Status::Airing, "Publishing"),
        (Status::Upcoming, "Not yet published"),
        (Status::Ended, "Finished"),
        (Status::Suspended, "On hiatus"),
    ] {
        let ctx = egui::Context::default();
        configure_style(&ctx);
        let page = AnimePage {
            status: Some(status),
            ..manga_fixture()
        };
        let render = |events| {
            crate::frontend::tests::run_ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(600.0, 700.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| anime_heading(ui, &page),
            )
        };
        let before = render(vec![]);
        let labels = rendered_text(&before);
        for label in ["Manga", expected, "·  80 chapters", "·  8 volumes"] {
            assert!(labels.contains(&label), "Missing {label}: {labels:?}");
        }
        let more = text_center(&before, "More info");
        for pressed in [true, false] {
            render(pointer_click(more, pressed));
        }
        let popup = render(vec![]);
        let labels = rendered_text(&popup);
        for label in [
            "First published · 2020-01-02",
            "Last published · 2025-03-04",
        ] {
            assert!(labels.contains(&label), "Missing {label}: {labels:?}");
        }
        for forbidden in [
            "Anime", "Studio", "aired", "Episode", "episodes", "min/ep", "Fall", "2026",
        ] {
            assert!(
                !labels.iter().any(|label| label.contains(forbidden)),
                "Unexpected {forbidden}: {labels:?}"
            );
        }
        assert!(take_studio_request(&ctx).is_none());
        assert!(
            !popup
                .platform_output
                .commands
                .iter()
                .any(|command| matches!(command, egui::OutputCommand::OpenUrl(_)))
        );
    }
}

#[test]
fn manga_preview_unknown_totals_do_not_show_zero_or_anime_placeholders() {
    for (chapters, volumes) in [(None, None), (Some(0), Some(-1)), (None, Some(8))] {
        let ctx = egui::Context::default();
        let page = AnimePage {
            chapters,
            volumes,
            ..manga_fixture()
        };
        let output = crate::frontend::tests::run_ui(&ctx, Default::default(), |ui| {
            anime_heading(ui, &page);
        });
        let labels = rendered_text(&output);
        assert!(labels.contains(&"Manga"));
        assert!(!labels.iter().any(|label| label.contains("chapters")
            || label.contains("episodes")
            || label.contains("min/ep")));
        assert_eq!(labels.contains(&"·  8 volumes"), volumes == Some(8));
        assert!(
            !labels
                .iter()
                .any(|label| label.contains("0 volumes") || label.contains("-1 volumes"))
        );
    }
}

#[test]
fn manga_preview_relations_keep_internal_back_and_full_page_navigation() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let ctx = egui::Context::default();
    configure_style(&ctx);
    let mut preview = Preview::new(Arc::clone(&runtime));
    let mut images = Images::new(runtime);
    images.set_paused(true);
    preview.open(&ctx, Target::Anime(Arc::new(manga_fixture())));
    preview.ensure_relations(&ctx, 42);
    preview.relations[0] = RelationState {
        items: vec![AnimePage {
            id: 7,
            title: "Earlier manga".into(),
            ..manga_fixture()
        }],
        ..Default::default()
    };
    let mut render = |preview: &mut Preview, events| {
        let mut selected = None;
        let output = crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(1000.0, 1200.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| selected = preview.show(ctx, &mut images, &mut Default::default()),
        );
        (output, selected)
    };
    render(&mut preview, vec![]);
    let (output, _) = render(&mut preview, vec![]);
    assert!(
        rendered_text(&output)
            .iter()
            .filter(|label| **label == "Manga")
            .count()
            >= 2
    );
    let earlier = text_center(&output, "Earlier manga");
    for pressed in [true, false] {
        assert!(
            render(&mut preview, pointer_click(earlier, pressed))
                .1
                .is_none()
        );
    }
    assert!(
        matches!(&preview.target, Some(Target::Anime(page)) if page.id == 7 && page.media_type == Some(MediaKind::Manga))
    );
    assert_eq!(preview.history.len(), 1);
    assert!(take_request(&ctx).is_none());
    render(&mut preview, vec![]);
    let (output, _) = render(&mut preview, vec![]);
    let back = text_center(&output, "Back");
    for pressed in [true, false] {
        render(&mut preview, pointer_click(back, pressed));
    }
    assert!(matches!(&preview.target, Some(Target::Anime(page)) if page.id == 42));
    assert!(preview.history.is_empty());
    render(&mut preview, vec![]);
    let (output, _) = render(&mut preview, vec![]);
    let full = text_center(&output, "Open full page");
    render(&mut preview, pointer_click(full, true));
    let (_, selected) = render(&mut preview, pointer_click(full, false));
    assert!(
        matches!(selected, Some(Target::Anime(page)) if page.id == 42 && page.media_type == Some(MediaKind::Manga))
    );
    assert!(!preview.is_open());
}

#[test]
fn manga_preview_add_preserves_default_preferences_and_media_metadata() {
    use zanui::backend::{library::Library, settings::DefaultAddMode};
    for (mode, label, without_sync) in [
        (DefaultAddMode::Sync, "Add to library", false),
        (DefaultAddMode::WithoutSync, "Add to library", true),
        (DefaultAddMode::Sync, "Add without sync", true),
        (DefaultAddMode::WithoutSync, "Add with sync", false),
    ] {
        let ctx = egui::Context::default();
        configure_style(&ctx);
        super::super::card_menu::prepare(&ctx, &Library::default(), 0, true);
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique("zanui-default-add-mode"), mode));
        let page = manga_fixture();
        let render = |events| {
            crate::frontend::tests::run_ui(
                &ctx,
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| super::super::card_menu::library_actions(ui, &page),
            )
        };
        let output = render(vec![]);
        assert!(crate::frontend::card_menu::take(&ctx).is_none());
        let button = text_center(&output, label);
        for pressed in [true, false] {
            render(pointer_click(button, pressed));
        }
        let command = super::super::card_menu::take(&ctx).expect("manga add command");
        assert_eq!(
            command.action,
            crate::frontend::card_menu::Action::Add { without_sync }
        );
        assert_eq!(command.page.media_type, Some(MediaKind::Manga));
        assert_eq!(command.page.chapters, Some(80));
        assert_eq!(command.page.volumes, Some(8));
        assert!(crate::frontend::card_menu::take(&ctx).is_none());
        assert!(take_request(&ctx).is_none());
    }
}

#[test]
fn preview_metadata_studio_click_queues_once_without_external_url() {
    let ctx = egui::Context::default();
    configure_style(&ctx);
    let studio = StudioLink {
        id: 2,
        name: "Kyoto Animation".into(),
        is_animation_studio: true,
    };
    let page = AnimePage {
        id: 42,
        studios: vec![studio.name.clone()],
        studio_links: vec![studio.clone()],
        ..Default::default()
    };
    let render = |events, measuring| {
        crate::frontend::tests::run_ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(600.0, 600.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                let mut measure = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt("measure-heading")
                        .sizing_pass()
                        .invisible(),
                );
                measure.disable();
                if measuring {
                    anime_heading(&mut measure, &page);
                }
                anime_heading(ui, &page);
            },
        )
    };
    let text_center = |output: &egui::FullOutput, label: &str| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing {label}"))
    };
    let click = |pos| {
        for pressed in [true, false] {
            let output = render(
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                false,
            );
            assert!(
                !output
                    .platform_output
                    .commands
                    .iter()
                    .any(|command| { matches!(command, egui::OutputCommand::OpenUrl(_)) })
            );
        }
    };
    let before = render(vec![], false);
    click(text_center(&before, "More info"));
    render(vec![], false);
    assert!(egui::Popup::is_any_open(&ctx));
    assert!(take_studio_request(&ctx).is_none());
    render(vec![], true);
    assert!(take_studio_request(&ctx).is_none());
    let popup = render(vec![], false);
    click(text_center(&popup, "Studio · Kyoto Animation"));
    assert!(!egui::Popup::is_any_open(&ctx));
    // Sizing must neither enqueue a request nor discard the live click.
    render(vec![], true);
    let selected = take_studio_request(&ctx).expect("studio navigation request");
    assert_eq!(selected.id, studio.id);
    assert_eq!(selected.name, studio.name);
    assert_eq!(selected.is_animation_studio, studio.is_animation_studio);
    assert!(take_studio_request(&ctx).is_none());
    render(vec![], false);
    assert!(take_studio_request(&ctx).is_none());
}

#[test]
fn preview_studio_navigation_consumes_once_and_preserves_history_and_guards() {
    for origin in [View::Home, View::Studios] {
        for (ready, refreshing) in [(true, false), (false, false), (true, true)] {
            let runtime = Arc::new(
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap(),
            );
            let mut app = Zanui::empty(runtime);
            let ctx = egui::Context::default();
            app.workspace.ready = ready;
            app.refreshing_cache = refreshing;
            app.view = origin;
            if origin == View::Studios {
                app.studios.open_studio(
                    &ctx,
                    zanui::backend::studios::Studio {
                        id: 7,
                        name: "Previous studio".into(),
                        ..Default::default()
                    },
                );
            }
            let original_key = app.navigation_key();
            app.preview
                .open(&ctx, Target::Anime(Arc::new(AnimePage::default())));
            queue_studio_request(
                &ctx,
                StudioLink {
                    id: 2,
                    name: "Kyoto Animation".into(),
                    is_animation_studio: true,
                },
            );
            app.dispatch_preview_studio_request(&ctx);
            assert!(take_studio_request(&ctx).is_none());
            app.dispatch_preview_studio_request(&ctx);
            if !ready || refreshing {
                assert!(app.preview.is_open());
                assert_eq!(app.navigation_key(), original_key);
                assert!(app.history.is_empty());
                continue;
            }
            assert!(!app.preview.is_open());
            assert_eq!(app.view, View::Studios);
            assert!(app.studios.scroll_key().starts_with("studio-catalog-2-"));
            assert_eq!(app.history.len(), 1);
            let studio_key = app.navigation_key();
            app.go_back(&ctx);
            assert_eq!(app.navigation_key(), original_key);
            app.go_forward(&ctx);
            assert_eq!(app.navigation_key(), studio_key);
            assert_eq!(app.history.len(), 1);
        }
    }
}

// Keep the runtime undriven so navigation/preview tests never perform network I/O.
#[test]
fn preview_cards_pointer_activation_preserves_routes_and_drag_semantics() {
    for shelf in [false, true] {
        for (button, modifiers, drag, disabled) in [
            (
                egui::PointerButton::Secondary,
                egui::Modifiers::NONE,
                false,
                false,
            ),
            (
                egui::PointerButton::Middle,
                egui::Modifiers::NONE,
                false,
                false,
            ),
            (
                egui::PointerButton::Primary,
                egui::Modifiers::NONE,
                false,
                false,
            ),
            (
                egui::PointerButton::Primary,
                egui::Modifiers::ALT,
                false,
                false,
            ),
            (
                egui::PointerButton::Primary,
                egui::Modifiers::SHIFT,
                false,
                false,
            ),
            (
                egui::PointerButton::Primary,
                egui::Modifiers::NONE,
                true,
                false,
            ),
            (
                egui::PointerButton::Middle,
                egui::Modifiers::NONE,
                true,
                false,
            ),
            (
                egui::PointerButton::Middle,
                egui::Modifiers::NONE,
                false,
                true,
            ),
        ] {
            let runtime = Arc::new(
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap(),
            );
            let mut app = Zanui::empty(runtime);
            app.images.set_paused(true);
            app.refreshing_cache = disabled;
            app.listings.get_mut(&List::Trending).unwrap().items = (42..50)
                .map(|id| {
                    Arc::new(AnimePage {
                        id,
                        title: format!("Fixture {id}"),
                        ..Default::default()
                    })
                })
                .collect();
            let ctx = egui::Context::default();
            configure_style(&ctx);
            let render = |app: &mut Zanui, events| {
                crate::frontend::tests::run_ui(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(600.0, 600.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.add_enabled_ui(!disabled, |ui| {
                            egui::ScrollArea::vertical().show(ui, |ui| {
                                if shelf {
                                    app.shelf(ui, List::Trending, 180.0, None);
                                } else {
                                    app.cards(ui, List::Trending);
                                }
                            });
                        });
                    },
                )
            };
            render(&mut app, vec![]);
            render(&mut app, vec![]);
            let start = egui::pos2(70.0, 80.0);
            render(&mut app, vec![egui::Event::PointerMoved(start)]);
            render(
                &mut app,
                vec![
                    egui::Event::ModifiersChanged(modifiers),
                    egui::Event::PointerButton {
                        pos: start,
                        button,
                        pressed: true,
                        modifiers,
                    },
                ],
            );
            let end = if drag {
                start + vec2(0.0, -60.0)
            } else {
                start
            };
            if drag {
                render(&mut app, vec![egui::Event::PointerMoved(end)]);
            }
            render(
                &mut app,
                vec![egui::Event::PointerButton {
                    pos: end,
                    button,
                    pressed: false,
                    modifiers,
                }],
            );
            let queued = take_request(&ctx);
            if drag || disabled || button == egui::PointerButton::Secondary {
                assert!(queued.is_none());
                assert!(app.detail.is_none());
            } else if button == egui::PointerButton::Middle || modifiers.alt || modifiers.shift {
                assert!(matches!(queued, Some(Target::Anime(page)) if page.id == 42));
                assert!(app.detail.is_none());
            } else {
                assert!(queued.is_none());
                assert_eq!(app.detail.as_ref().map(|detail| detail.page.id), Some(42));
                assert_eq!(app.view, View::Detail);
                continue;
            }
            assert_eq!(app.view, View::Home);
            assert!(app.history.is_empty());
        }
    }
}
