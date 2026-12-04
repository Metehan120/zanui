use crate::frontend::data::{entry_artwork, entry_page};
use std::sync::Arc;

use eframe::egui::{self, vec2};
use zanui::backend::{
    cache::{ImageType, MediaKind},
    library::{Entry, Library, ListStatus, SyncFields},
    settings::TitleLanguage,
};

use super::super::images::Images;
use super::*;
use super::{
    metadata::status_counts,
    visibility::cached_item,
    widgets::{grid_layout, increment, list_row, progress_label, table_heading},
};

pub(super) fn entry(id: u32, name: &str) -> Entry {
    Entry {
        media_id: id,
        media_kind: MediaKind::Anime,
        title: name.into(),
        title_english: None,
        title_romaji: None,
        title_native: None,
        image: String::new(),
        episodes: Some(12),
        chapters: None,
        volumes: None,
        volume_progress: 0,
        next_airing: None,
        duration_minutes: 24,
        genres: vec!["Drama".into()],
        status: ListStatus::Watching,
        progress: 3,
        score: 0.0,
        notes: String::new(),
        favorite: false,
        sync_disabled: false,
        updated_at: 100,
        last_watched_at: None,
        revision: 7,
        sync_fields: SyncFields::NONE,
    }
}

pub(super) fn manga_entry(id: u32, name: &str) -> Entry {
    let mut entry = entry(id, name);
    entry.media_kind = MediaKind::Manga;
    entry.chapters = Some(100);
    entry.volumes = Some(10);
    entry.volume_progress = 1;
    entry
}

#[test]
fn manga_filters_counts_and_sorts_use_chapters_and_volumes() {
    let mut anime = entry(1, "Anime");
    anime.progress = 12;
    anime.volume_progress = 99;
    let mut manga = manga_entry(2, "Manga");
    manga.progress = 90;
    manga.volume_progress = 4;
    manga.favorite = true;
    manga.title_native = Some("漫画".into());
    let mut second_manga = manga_entry(3, "Another manga");
    second_manga.progress = 200;
    second_manga.volume_progress = 200;
    second_manga.status = ListStatus::Completed;
    let library = Library {
        entries: vec![anime, manga, second_manga],
        ..Default::default()
    };
    let mut collection = CollectionUi {
        sort: Sort::Progress,
        ..Default::default()
    };
    assert_eq!(
        collection.filtered_indices(&library, TitleLanguage::Preferred),
        [2, 1, 0]
    );
    collection.sort = Sort::Volumes;
    assert_eq!(
        collection.filtered_indices(&library, TitleLanguage::Preferred),
        [2, 1, 0]
    );
    assert_eq!(metadata::recorded_progress(&library.entries[2]), 100);
    assert_eq!(metadata::recorded_volumes(&library.entries[2]), 10);
    collection.media_kind = Some(MediaKind::Manga);
    assert!(collection.has_filters());
    assert_eq!(
        collection.filtered_indices(&library, TitleLanguage::Preferred),
        [2, 1]
    );
    assert_eq!(
        metadata::status_counts_for(&library, collection.media_kind),
        [1, 0, 1, 0, 0, 0]
    );
    collection.status = Some(ListStatus::Watching);
    collection.search = "漫画".into();
    collection.favorites_only = true;
    assert_eq!(
        collection.filtered_indices(&library, TitleLanguage::Preferred),
        [1]
    );
    collection.media_kind = Some(MediaKind::Anime);
    assert!(
        collection
            .filtered_indices(&library, TitleLanguage::Preferred)
            .is_empty()
    );
    collection.clear_filters();
    assert!(!collection.has_filters());
    assert_eq!(
        collection.filtered_indices(&library, TitleLanguage::Preferred),
        [2, 1, 0]
    );
}

#[test]
fn manga_progress_labels_navigation_and_quick_steps_preserve_media_semantics() {
    let mut entry = manga_entry(42, "A manga");
    entry.progress = 99;
    entry.volume_progress = 9;
    assert_eq!(progress_label(&entry), "99 / 100 chapters · 9 / 10 volumes");
    let page = entry_page(&entry);
    assert_eq!(page.media_type, Some(MediaKind::Manga));
    assert_eq!((page.chapters, page.volumes), (Some(100), Some(10)));
    assert_eq!(Entry::from_page(&page).progress_total(), Some(100));
    assert_eq!(entry.status.label_for(entry.media_kind), "Reading");
    assert!(increment(&mut entry));
    assert_eq!(
        (entry.progress, entry.volume_progress, entry.revision),
        (100, 9, 8)
    );
    assert_eq!(entry.status, ListStatus::Watching);
    let activity = entry.last_watched_at;
    assert!(activity.is_some());
    assert!(!increment(&mut entry));
    assert!(widgets::decrement(&mut entry));
    assert_eq!(entry.last_watched_at, activity);
    entry.chapters = None;
    entry.volumes = Some(0);
    assert!(progress_label(&entry).contains("99 chapters · ? total"));
    assert!(progress_label(&entry).contains("9 volumes · ? total"));
    entry.progress = u32::MAX;
    assert!(!increment(&mut entry));
}

pub(super) fn library() -> Library {
    Library {
        entries: vec![entry(1, "Alpha"), entry(2, "beta")],
        ..Default::default()
    }
}

pub(super) fn render_editor(collection: &mut CollectionUi, library: &mut Library) -> bool {
    let ctx = egui::Context::default();
    let mut changed = false;
    let _ = crate::frontend::tests::run_pass(&ctx, egui::RawInput::default(), |ctx| {
        ctx.root_ui(|ui| egui::CentralPanel::default().show(ui, |_| {}));
        changed |= collection.editor(ctx, library);
    });
    changed
}

#[test]
fn offscreen_library_items_preserve_variable_layouts_in_grid_and_list() {
    let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
    for view in [View::Grid, View::Table] {
        for width in [320.0, 1000.0] {
            for offset in [0.0, 2500.0] {
                let ctx = egui::Context::default();
                let mut images = Images::new(Arc::clone(&runtime));
                images.set_paused(true);
                let mut library = Library {
                    entries: (1..=60)
                        .map(|id| {
                            let mut item = entry(id, &format!("Anime {id} with a longer title"));
                            item.status = ListStatus::ALL[id as usize % 6];
                            if id % 2 == 0 {
                                item.sync_fields = SyncFields::STATUS;
                            }
                            item.episodes = if id % 3 == 0 { None } else { Some(12) };
                            item.score = if id % 4 == 0 { 8.5 } else { 0.0 };
                            item
                        })
                        .collect(),
                    ..Default::default()
                };
                let mut collection = CollectionUi {
                    view,
                    ..Default::default()
                };
                let mut heights = Vec::new();
                let mut shape_counts = Vec::new();
                for _ in 0..3 {
                    let output = crate::frontend::tests::run_pass(
                        &ctx,
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                vec2(width, 700.0),
                            )),
                            ..Default::default()
                        },
                        |ctx| {
                            ctx.root_ui(|ui| {
                                egui::CentralPanel::default().show(ui, |ui| {
                                    let scroll = egui::ScrollArea::vertical()
                                        .scroll_bar_visibility(
                                            egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                                        )
                                        .vertical_scroll_offset(offset)
                                        .show(ui, |ui| {
                                            collection.show(ui, &mut library, &mut images);
                                        });
                                    heights.push(scroll.content_size.y);
                                })
                            });
                        },
                    );
                    shape_counts.push(output.shapes.len());
                }
                assert!(
                    (heights[0] - heights[2]).abs() < 1.0,
                    "layout changed for {view:?} at {width}: {heights:?}"
                );
                assert!(
                    shape_counts[2] + library.entries.len() / 2 < shape_counts[0],
                    "offscreen widgets still constructed for {view:?} at {width}: {shape_counts:?}"
                );
            }
        }
    }
}

#[test]
fn cached_item_remeasures_hidden_items_after_layout_changes() {
    let ctx = egui::Context::default();
    let mut item = entry(1, "Alpha");
    let mut draws = 0;
    for frame in 0..9 {
        match frame {
            2 => item.title = "New title".into(),
            5 => item.media_kind = MediaKind::Manga,
            6 => item.chapters = Some(100),
            7 => item.volumes = Some(10),
            8 => item.volume_progress = 2,
            _ => {}
        }
        let _ = crate::frontend::tests::run_pass(&ctx, egui::RawInput::default(), |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.set_clip_rect(egui::Rect::NOTHING);
                    let width = if frame >= 3 { 200.0 } else { 100.0 };
                    if frame >= 4 {
                        ui.style_mut().spacing.item_spacing.y += 1.0;
                    }
                    cached_item(ui, &mut item, width, 0, |ui, _| {
                        draws += 1;
                        ui.allocate_space(vec2(width, 80.0));
                        ItemAction::default()
                    });
                })
            });
        });
        assert_eq!(draws, [1, 1, 2, 3, 4, 5, 6, 7, 8][frame]);
    }
}

#[test]
fn index_cache_reuses_order_and_tracks_filter_sort_language_and_library_changes() {
    let mut library = Library {
        entries: vec![entry(1, "Alpha"), manga_entry(2, "Beta")],
        ..Default::default()
    };
    library.entries[0].title_english = Some("Zulu".into());
    library.entries[0].favorite = true;
    library.entries[1].score = 9.0;
    library.entries[1].status = ListStatus::Completed;
    let mut ui = CollectionUi::default();
    let preferred = TitleLanguage::Preferred;
    let first = ui.cached_indices(&library, preferred);
    assert_eq!(first.as_slice(), [0, 1]);
    ui.view = View::Table;
    assert!(Arc::ptr_eq(&first, &ui.cached_indices(&library, preferred)));
    assert_eq!(
        ui.cached_indices(&library, TitleLanguage::English)
            .as_slice(),
        [1, 0]
    );
    assert_eq!(ui.cached_indices(&library, preferred).as_slice(), [0, 1]);
    ui.sort = Sort::Score;
    assert_eq!(ui.cached_indices(&library, preferred).as_slice(), [1, 0]);
    ui.search = "ZULU".into();
    assert_eq!(ui.cached_indices(&library, preferred).as_slice(), [0]);
    ui.search.clear();
    assert_eq!(ui.cached_indices(&library, preferred).as_slice(), [1, 0]);
    ui.favorites_only = true;
    assert_eq!(ui.cached_indices(&library, preferred).as_slice(), [0]);
    ui.favorites_only = false;
    assert_eq!(ui.cached_indices(&library, preferred).as_slice(), [1, 0]);
    ui.media_kind = Some(MediaKind::Manga);
    assert_eq!(ui.cached_indices(&library, preferred).as_slice(), [1]);
    ui.status = Some(ListStatus::Watching);
    assert!(ui.cached_indices(&library, preferred).is_empty());

    ui.clear_filters();
    let before_edit = ui.cached_indices(&library, preferred);
    library.entries[0].score = 10.0;
    ui.invalidate_index_cache();
    let after_edit = ui.cached_indices(&library, preferred);
    assert_eq!(before_edit.as_slice(), [1, 0]);
    assert_eq!(after_edit.as_slice(), [0, 1]);

    library.entries.remove(0);
    ui.invalidate_index_cache();
    assert_eq!(ui.cached_indices(&library, preferred).as_slice(), [0]);
}

#[test]
fn filters_and_sorts_are_title_based_and_deterministic() {
    let mut library = library();
    library.entries[0].favorite = true;
    library.entries[1].score = 9.0;
    library.entries[1].updated_at = 200;
    library.entries[1].progress = 10;
    library.entries[1].status = ListStatus::Completed;
    let mut collection = CollectionUi::default();
    assert_eq!(
        collection.filtered_indices(&library, TitleLanguage::Preferred),
        [0, 1]
    );
    for sort in [Sort::Recent, Sort::Score, Sort::Progress] {
        collection.sort = sort;
        assert_eq!(
            collection.filtered_indices(&library, TitleLanguage::Preferred),
            [1, 0]
        );
    }
    collection.search = "  ALP  ".into();
    assert_eq!(
        collection.filtered_indices(&library, TitleLanguage::Preferred),
        [0]
    );
    collection.favorites_only = true;
    collection.status = Some(ListStatus::Completed);
    assert!(
        collection
            .filtered_indices(&library, TitleLanguage::Preferred)
            .is_empty()
    );
    collection.clear_filters();
    collection.favorites_only = true;
    assert_eq!(
        collection.filtered_indices(&library, TitleLanguage::Preferred),
        [0]
    );
    assert_eq!(status_counts(&library), [1, 0, 1, 0, 0, 0]);
    for kind in [None, Some(MediaKind::Anime), Some(MediaKind::Manga)] {
        let counts = metadata::status_counts_for(&library, kind);
        assert_eq!(
            counts.iter().sum::<usize>(),
            library
                .entries
                .iter()
                .filter(|entry| kind.is_none_or(|kind| entry.media_kind == kind))
                .count()
        );
    }
}
#[test]
fn quick_progress_clamps_without_changing_status_and_marks_once() {
    let mut entry = entry(1, "Alpha");
    entry.progress = 11;
    let before = zanui::backend::cache::storage::now();
    assert!(increment(&mut entry));
    let watched_at = entry.last_watched_at.unwrap();
    assert!((before..=zanui::backend::cache::storage::now()).contains(&watched_at));
    assert_eq!(entry.progress, 12);
    assert_eq!(entry.revision, 8);
    assert_eq!(entry.sync_fields, SyncFields::PROGRESS);
    assert_eq!(entry.status, ListStatus::Watching);
    assert!(!increment(&mut entry));
    assert_eq!(entry.last_watched_at, Some(watched_at));
    assert_eq!(entry.revision, 8);
    entry.episodes = None;
    entry.progress = u32::MAX;
    assert!(!increment(&mut entry));
    assert_eq!(entry.last_watched_at, Some(watched_at));
}
#[test]
fn decrement_grid_and_table_is_local_and_zero_is_noop() {
    let runtime = Arc::new(tokio::runtime::Runtime::new().unwrap());
    for grid in [true, false] {
        for progress in [1, 0] {
            let ctx = egui::Context::default();
            super::super::configure_style(&ctx);
            let mut images = Images::new(Arc::clone(&runtime));
            images.set_paused(true);
            let mut library = library();
            library.entries[0].progress = progress;
            library.entries[0].last_watched_at = Some(42);
            let before = library.clone();
            let mut draw = |events| {
                crate::frontend::tests::run_pass(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(1100.0, 1200.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                for item in &mut library.entries {
                                    let action = if grid {
                                        super::widgets::card(ui, &mut images, item, 300.0)
                                    } else {
                                        list_row(ui, &mut images, item, true)
                                    };
                                    assert!(!action.open && action.edit.is_none());
                                }
                            })
                        });
                    },
                )
            };
            let output = draw(vec![]);
            let point = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "-1 ep" => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap();
            for pressed in [true, false] {
                draw(vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
            assert_eq!(
                serde_json::to_value(&library.entries[1]).unwrap(),
                serde_json::to_value(&before.entries[1]).unwrap()
            );
            let item = &library.entries[0];
            assert_eq!(item.progress, 0);
            assert_eq!(item.status, before.entries[0].status);
            assert_eq!(item.last_watched_at, Some(42));
            assert_eq!(
                item.revision,
                before.entries[0].revision + u64::from(progress > 0)
            );
            if progress == 0 {
                assert_eq!(library.to_json().unwrap(), before.to_json().unwrap());
            } else {
                assert_eq!(item.sync_fields, SyncFields::PROGRESS);
            }
        }
    }
}

#[test]
fn navigation_retains_metadata_without_fabricating_public_scores() {
    let mut entry = entry(42, "A story");
    entry.score = 9.5;
    entry.favorite = true;
    let page = entry_page(&entry);
    assert_eq!(page.id, 42);
    assert_eq!(page.episodes, Some(12));
    assert_eq!(page.duration_minutes, Some(24));
    assert_eq!(page.genres, entry.genres);
    assert!(page.average_score.is_none());
    assert!(page.status.is_none());
    assert!(matches!(page.image, ImageType::Missing));
    assert!(matches!(entry_artwork(" \n\t"), ImageType::Missing));
}
#[test]
fn excluded_list_row_does_not_advertise_pending_upload() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap(),
    );
    let mut images = Images::new(runtime);
    let ctx = egui::Context::default();
    let mut item = entry(1, "Local anime");
    item.mark_dirty(SyncFields::PROGRESS);
    item.set_sync_disabled(true);
    let output = crate::frontend::tests::run_pass(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(1100.0, 400.0),
            )),
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    list_row(ui, &mut images, &mut item, true);
                });
            });
        },
    );
    let labels: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.job.text.as_str()),
            _ => None,
        })
        .collect();
    assert!(labels.contains(&"Excluded from sync"));
    assert!(!labels.contains(&"Pending sync"));
    assert!(item.is_dirty());
}

#[test]
fn table_rows_reserve_columns_and_align_with_their_headers() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap(),
    );
    let mut images = Images::new(runtime);
    for width in [780.0, 1100.0, 1560.0] {
        for title in [
            "Short title".to_owned(),
            "A very long anime title with a subtitle ".repeat(6),
        ] {
            let ctx = egui::Context::default();
            super::super::configure_style(&ctx);
            let mut item = entry(1, &title);
            item.sync_fields = SyncFields::NONE;
            let output = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(width, 400.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            let right = ui.max_rect().right();
                            table_heading(ui);
                            list_row(ui, &mut images, &mut item, true);
                            assert!(ui.min_rect().right() <= right + 1.0);
                        })
                    });
                },
            );
            let text_position = |label: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.job.text == label => Some(text.pos),
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("Missing {label}"))
            };
            let progress = text_position(&progress_label(&item));
            assert!((progress.x - text_position("PROGRESS").x).abs() < 1.0);
            assert!(
                text_position("Edit").x > width - 150.0,
                "Actions collapsed toward title at {width}"
            );
            assert!(text_position(item.status.label()).x > width - 610.0);
        }
    }
}

#[test]
fn collection_and_dashboard_render_headlessly_empty_and_populated() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap(),
    );
    let mut images = Images::new(runtime);
    let ctx = egui::Context::default();
    let mut collection = CollectionUi::default();
    let mut populated = Library::default();
    for (index, status) in ListStatus::ALL.into_iter().enumerate() {
        let mut entry = entry(
            index as u32 + 1,
            &"A long anime title with a subtitle ".repeat(4),
        );
        entry.status = status;
        entry.score = [0.0, 0.5, 3.5, 7.0, 8.9, 10.0][index];
        entry.favorite = index % 2 == 0;
        if index % 2 == 1 {
            entry.sync_fields = SyncFields::STATUS;
        }
        if index == 1 {
            entry.episodes = None;
            entry.duration_minutes = 0;
        }
        entry
            .genres
            .push("An exceptionally long genre label ".repeat(4));
        populated.entries.push(entry);
    }
    let mut manga = manga_entry(100, "A manga with independent volume progress");
    manga.status = ListStatus::Repeating;
    populated.entries.push(manga);
    let mut unknown = manga_entry(101, "Unknown chapter and volume totals");
    unknown.chapters = None;
    unknown.volumes = None;
    populated.entries.push(unknown);
    ctx.global_style_mut(|style| {
        style.spacing.item_spacing = vec2(10.0, 7.0);
        style.spacing.button_padding = vec2(14.0, 9.0);
    });
    for mut library in [Library::default(), populated] {
        for width in [260.0, 320.0, 640.0, 1100.0] {
            for (view, sort) in [View::Grid, View::Table].into_iter().flat_map(|view| {
                [
                    Sort::Title,
                    Sort::Recent,
                    Sort::Score,
                    Sort::Progress,
                    Sort::Volumes,
                ]
                .map(|sort| (view, sort))
            }) {
                collection.view = view;
                collection.sort = sort;
                let before = library.to_json().unwrap();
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
                                let action = collection.show(ui, &mut library, &mut images);
                                assert!(!action.changed && action.open.is_none());
                                assert!(
                                    ui.min_rect().right() <= right + 1.0,
                                    "Collection overflow at {width}px in {view:?}, {} titles: {:?}",
                                    library.entries.len(),
                                    ui.min_rect()
                                );
                                statistics(ui, &library);
                                assert!(
                                    ui.min_rect().right() <= right + 1.0,
                                    "Dashboard overflow at {width}px in {view:?}: {:?}",
                                    ui.min_rect()
                                );
                            })
                        });
                    },
                );
                assert_eq!(library.to_json().unwrap(), before);
            }
        }
        collection.search = "no matching title".into();
        let _ = crate::frontend::tests::run_pass(&ctx, egui::RawInput::default(), |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    collection.show(ui, &mut library, &mut images);
                })
            });
        });
        collection.clear_filters();
    }
    assert_eq!(grid_layout(100.0, 230.0, 6).0, 1);
}
