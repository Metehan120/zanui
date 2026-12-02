use super::*;

#[test]
fn spoilers_are_opt_in_including_nested_and_unclosed_blocks() {
    let text = plain_text("<p>Hello ~!secret &amp; hidden!~ world.</p>");
    assert_eq!(spoiler_text(&text, false), "Hello [Spoiler hidden] world.");
    assert_eq!(spoiler_text(&text, true), "Hello secret & hidden world.");
    assert_eq!(
        spoiler_text("~!outer ~!inner!~ end!~ safe", false),
        "[Spoiler hidden] safe"
    );
    assert_eq!(
        spoiler_text("safe ~!unfinished 秘密", false),
        "safe [Spoiler hidden]"
    );
    assert_eq!(spoiler_text("~!秘密!~ / ~!other!~", true), "秘密 / other");
    assert_eq!(
        spoiler_text(&plain_text("~&#33;encoded!~"), false),
        "[Spoiler hidden]"
    );
}

#[test]
fn related_anime_is_a_minimal_placeholder_and_blank_artwork_is_missing() {
    let media = CharacterMedia {
        id: 42,
        media_type: Some(zanui::backend::cache::MediaKind::Anime),
        episodes: Some(12),
        chapters: None,
        volumes: None,
        title: "Related anime".into(),
        title_english: Some("English title".into()),
        title_romaji: Some("Romaji title".into()),
        title_native: Some("日本語".into()),
        image: String::new(),
    };
    let anime = anime_placeholder(&media);
    assert_eq!(anime.id, 42);
    assert_eq!(
        anime.media_type,
        Some(zanui::backend::cache::MediaKind::Anime)
    );
    assert_eq!(anime.episodes, Some(12));
    assert_eq!(anime.title, "Related anime");
    assert_eq!(anime.title_english, media.title_english);
    assert_eq!(anime.title_romaji, media.title_romaji);
    assert_eq!(anime.title_native, media.title_native);
    assert!(matches!(anime.image, ImageType::Missing));
    assert!(anime.description.is_empty());
    assert!(matches!(entry_artwork("  "), ImageType::Missing));
    assert!(matches!(
        entry_artwork("https://example.invalid/art.jpg"),
        ImageType::ImageUrl(_)
    ));
}

#[test]
fn related_manga_and_unknown_media_preserve_kind_totals_and_labels() {
    use super::super::detail::media_label;
    use zanui::backend::cache::MediaKind;

    let mut media = CharacterMedia {
        id: 43,
        media_type: Some(MediaKind::Manga),
        episodes: None,
        chapters: Some(100),
        volumes: Some(10),
        title: "Related manga".into(),
        title_english: Some("English manga".into()),
        title_romaji: None,
        title_native: None,
        image: String::new(),
    };
    let page = anime_placeholder(&media);
    assert_eq!(page.media_type, Some(MediaKind::Manga));
    assert_eq!(
        (page.episodes, page.chapters, page.volumes),
        (None, Some(100), Some(10))
    );
    let entry = zanui::backend::library::Entry::from_page(&page);
    assert!(entry.is_manga());
    assert_eq!(entry.progress_total(), Some(100));
    assert_eq!(entry.volumes, Some(10));
    assert_eq!(media_label(page.media_type), "Manga");
    assert_eq!(media_label(Some(MediaKind::Anime)), "Anime");
    media.media_type = None;
    assert_eq!(anime_placeholder(&media).media_type, None);
    assert_eq!(media_label(None), "Media");
}

struct GridFrame {
    height: f32,
    shapes: usize,
    cards: Vec<egui::Rect>,
    clicked: Option<u32>,
}

#[allow(clippy::too_many_arguments)]
fn render_portrait_grid(
    ctx: &egui::Context,
    images: &mut Images,
    cull: bool,
    width: f32,
    offset: f32,
    changed: bool,
    events: Vec<egui::Event>,
) -> GridFrame {
    let mut frame = GridFrame {
        height: 0.0,
        shapes: 0,
        cards: Vec::new(),
        clicked: None,
    };
    let output = crate::frontend::tests::run_pass(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(width, 600.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let scroll = egui::ScrollArea::vertical()
                        .vertical_scroll_offset(offset)
                        .show(ui, |ui| {
                            let (columns, width) = card_layout(ui.available_width());
                            // Include an incomplete final row and both character/cast and
                            // related-anime field combinations, including empty footers.
                            for row in (0..61_u32).collect::<Vec<_>>().chunks(columns) {
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = CARD_GAP;
                                    for &id in row {
                                        let id_salt = ("test-portrait", id);
                                        if !cull {
                                            ui.data_mut(|data| {
                                                data.remove::<Arc<PortraitLayout>>(
                                                    ui.scope_id()
                                                        .with(id_salt)
                                                        .with("portrait-layout"),
                                                );
                                            });
                                        }
                                        let secondary = if (id + u32::from(changed)) % 3 == 0 {
                                            "Native name 日本語"
                                        } else {
                                            ""
                                        };
                                        let footer = match (id + u32::from(changed)) % 3 {
                                            0 => "123 favourites",
                                            1 => "Open anime",
                                            _ => "",
                                        };
                                        let response = portrait_card(
                                            ui,
                                            images,
                                            id_salt,
                                            width,
                                            "A very long title that must be truncated 日本語",
                                            "",
                                            secondary,
                                            footer,
                                        );
                                        frame.cards.push(response.rect);
                                        if response.clicked() {
                                            frame.clicked = Some(id);
                                        }
                                    }
                                });
                                ui.add_space(CARD_GAP);
                            }
                        });
                    frame.height = scroll.content_size.y;
                })
            });
        },
    );
    frame.shapes = output.shapes.len();
    frame
}

#[test]
fn clipped_portraits_preserve_variable_rows_extents_and_invalidate_layout() {
    let runtime = Arc::new(Runtime::new().unwrap());
    let mut images = Images::new(runtime);
    images.set_paused(true);
    let ctx = egui::Context::default();
    for width in [320.0, 1000.0] {
        for changed in [false, true] {
            ctx.global_style_mut(|style| {
                style.spacing.item_spacing.y = if changed { 11.0 } else { 7.0 };
                style.text_styles.insert(
                    egui::TextStyle::Small,
                    egui::FontId::proportional(if changed { 27.0 } else { 10.0 }),
                );
            });
            for offset in [0.0, 2200.0, 100_000.0] {
                // The unculled frame measures every card, then the same grid
                // must retain all geometry while skipping offscreen construction.
                let full =
                    render_portrait_grid(&ctx, &mut images, false, width, offset, changed, vec![]);
                let clipped =
                    render_portrait_grid(&ctx, &mut images, true, width, offset, changed, vec![]);
                assert!((full.height - clipped.height).abs() < 0.1);
                assert_eq!(full.cards, clipped.cards);
                assert!(
                    clipped.shapes * 4 < full.shapes * 3,
                    "width={width} changed={changed} offset={offset}: full={} clipped={} height={}",
                    full.shapes,
                    clipped.shapes,
                    clipped.height,
                );
            }
        }
    }

    // Change fields, width and style while cached cards are offscreen: stale
    // dimensions must not be used even before a subsequent visible frame.
    ctx.global_style_mut(|style| style.spacing.item_spacing.y = 17.0);
    let changed = render_portrait_grid(&ctx, &mut images, true, 700.0, 2200.0, false, vec![]);
    let full = render_portrait_grid(&ctx, &mut images, false, 700.0, 2200.0, false, vec![]);
    assert!((full.height - changed.height).abs() < 0.1);
    assert_eq!(full.cards, changed.cards);
    for (width, changed_fields, spacing) in [
        (700.0, true, 17.0),
        (340.0, true, 17.0),
        (340.0, true, 23.0),
    ] {
        ctx.global_style_mut(|style| style.spacing.item_spacing.y = spacing);
        let changed = render_portrait_grid(
            &ctx,
            &mut images,
            true,
            width,
            2200.0,
            changed_fields,
            vec![],
        );
        let full = render_portrait_grid(
            &ctx,
            &mut images,
            false,
            width,
            2200.0,
            changed_fields,
            vec![],
        );
        assert!((full.height - changed.height).abs() < 0.1);
        assert_eq!(full.cards, changed.cards);
    }
}

#[test]
fn visible_portrait_clicks_survive_culled_cards_above_them() {
    let runtime = Arc::new(Runtime::new().unwrap());
    let mut images = Images::new(runtime);
    images.set_paused(true);
    let ctx = egui::Context::default();
    for _ in 0..2 {
        render_portrait_grid(&ctx, &mut images, true, 1000.0, 2200.0, false, vec![]);
    }
    let frame = render_portrait_grid(&ctx, &mut images, true, 1000.0, 2200.0, false, vec![]);
    let (id, rect) = frame
        .cards
        .iter()
        .enumerate()
        .find(|(_, rect)| rect.center().y > 20.0 && rect.center().y < 580.0)
        .unwrap_or_else(|| panic!("No visible card: {:?}", frame.cards));
    assert!(id > 0);
    let pos = rect.center();
    let mut clicked = None;
    for pressed in [true, false] {
        let frame = render_portrait_grid(
            &ctx,
            &mut images,
            true,
            1000.0,
            2200.0,
            false,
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
        clicked = clicked.or(frame.clicked);
    }
    assert_eq!(clicked, Some(id as u32));
}
