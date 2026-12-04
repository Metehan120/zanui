use std::{
    fs::{self, OpenOptions},
    io::Cursor,
    path::Path,
    sync::atomic::Ordering,
};

use super::{
    chapters::{
        Pick, PickResult, ReaderWork, WorkResult, discovery_from_title, first_added_chapter,
        remove_association,
    },
    decode::{
        DecodeResult, Decoded, MAX_PIXELS, MAX_TEXTURE_PIXELS, WEB_TEXTURE_PIXELS, decode_page,
        decode_page_bytes, texture_dimensions,
    },
    settings::{SETTINGS_TEMP_SEQUENCE, read_settings, update_settings},
    view::{page_size, web_cache_plan, web_page_size, web_size_adjustment},
    *,
};

fn chapter(count: usize, saved_page: usize) -> LocalManga {
    LocalManga {
        path: PathBuf::from("/chapter"),
        source: SourceKind::Folder,
        page: saved_page,
        page_count: count,
    }
}

pub(super) struct TempSettings(PathBuf);
impl TempSettings {
    pub(super) fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "zanui-reader-settings-{}-{}",
            std::process::id(),
            SETTINGS_TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    pub(super) fn path(&self) -> PathBuf {
        self.0.join("reader.rkyv")
    }
}
impl Drop for TempSettings {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn current_settings_preserve_preferences_and_resume_an_associated_folder() {
    let temp = TempSettings::new();
    let path = temp.path();
    update_settings(
        &path,
        &SettingsPatch {
            fit: Some(Fit::Zoom),
            zoom: Some(1.5),
            rtl: Some(false),
            last_chapters: BTreeMap::from([(1, 7), (2, 4)]),
            ..Default::default()
        },
    )
    .unwrap();
    let folder = temp.0.join("downloads").join("chapter-7");
    fs::create_dir_all(&folder).unwrap();
    for page in 1..=3 {
        fs::write(folder.join(format!("{page}.png")), b"page").unwrap();
    }
    let store = ChapterStore::at(temp.0.join("chapters.rkyv"));
    store
        .update(|collection| {
            collection.register(1, "Test", None)?;
            collection.associate_chapter(1, 7, SourceKind::Folder, &folder)?;
            collection.set_page(1, 7, 2)
        })
        .unwrap();
    let mut reader = Reader::default();
    reader.id = Some(1);
    reader.collection = store.load().unwrap();
    let remembered = reader.load_settings_at(path.clone(), 1);
    assert!(reader.settings_error.is_none());
    assert_eq!(remembered, Some(7));
    assert!(!reader.webtoon);
    assert_eq!(
        (reader.fit, reader.zoom, reader.rtl),
        (Fit::Zoom, 1.5, false)
    );
    reader.select_chapter(choose_chapter(reader.manga(), remembered).unwrap());
    assert_eq!(
        reader.current().unwrap().path,
        fs::canonicalize(folder).unwrap()
    );
    assert_eq!(reader.page, 2);
    assert_eq!(reader.navigation_target(false), Some((7, 1)));
    assert_eq!(reader.navigation_target(true), None);

    reader.flush_settings();
    assert!(reader.settings_error.is_none());
    let saved = read_settings(&path).unwrap();
    assert_eq!((saved.fit, saved.zoom, saved.rtl), (Fit::Zoom, 1.5, false));
    assert_eq!(saved.last_chapters, BTreeMap::from([(1, 7), (2, 4)]));
}

#[test]
fn webtoon_mode_is_remembered_per_manga_and_can_be_turned_off() {
    let temp = TempSettings::new();
    let path = temp.path();
    let mut reader = Reader::default();
    reader.id = Some(1);
    reader.load_settings_at(path.clone(), 1);
    reader.toggle_webtoon();
    reader.flush_settings();
    assert!(reader.settings_error.is_none());

    let mut reopened = Reader::default();
    reopened.id = Some(2);
    reopened.load_settings_at(path.clone(), 2);
    assert!(!reopened.webtoon);
    reopened.id = Some(1);
    reopened.load_settings_at(path.clone(), 1);
    assert!(reopened.webtoon);
    reopened.toggle_webtoon();
    reopened.flush_settings();
    assert!(reopened.settings_error.is_none());

    let mut reopened = Reader::default();
    reopened.load_settings_at(path, 1);
    assert!(!reopened.webtoon);
}

#[test]
fn settings_updates_merge_and_round_trip() {
    let temp = TempSettings::new();
    let path = temp.path();
    let mut first = SettingsPatch {
        fit: Some(Fit::Page),
        zoom: Some(2.5),
        ..Default::default()
    };
    first.last_chapters.insert(10, 5);
    update_settings(&path, &first).unwrap();
    let mut second = SettingsPatch {
        rtl: Some(false),
        ..Default::default()
    };
    second.last_chapters.insert(20, 8);
    update_settings(&path, &second).unwrap();
    let saved = read_settings(&path).unwrap();
    assert_eq!(saved.fit, Fit::Page);
    assert_eq!(saved.zoom, 2.5);
    assert!(!saved.rtl);
    assert_eq!(saved.last_chapters.get(&10), Some(&5));
    assert_eq!(saved.last_chapters.get(&20), Some(&8));
}

#[test]
fn reader_restores_settings_and_chapter_after_close() {
    let temp = TempSettings::new();
    let path = temp.path();
    let mut collection = ChapterCollection::default();
    collection.register(1, "Test", None).unwrap();
    collection
        .entries
        .get_mut(&1)
        .unwrap()
        .chapters
        .insert(7, chapter(4, 2));
    let mut first = Reader::default();
    first.id = Some(1);
    first.collection = collection.clone();
    first.settings_path = Some(path.clone());
    first.fit = Fit::Zoom;
    first.zoom = 1.5;
    first.rtl = false;
    first.settings_dirty.fit = Some(first.fit);
    first.settings_dirty.zoom = Some(first.zoom);
    first.settings_dirty.rtl = Some(first.rtl);
    first.select_chapter(7);
    first.close();
    assert!(first.settings_error.is_none());
    let mut restarted = Reader::default();
    restarted.id = Some(1);
    restarted.collection = collection;
    let remembered = restarted.load_settings_at(path, 1);
    assert_eq!(
        (restarted.fit, restarted.zoom, restarted.rtl),
        (Fit::Zoom, 1.5, false)
    );
    let chapter = choose_chapter(restarted.manga(), remembered).unwrap();
    restarted.select_chapter(chapter);
    assert_eq!((restarted.chapter, restarted.page), (Some(7), 2));
}

#[test]
fn locked_settings_keep_pending_changes_for_retry() {
    let temp = TempSettings::new();
    let path = temp.path();
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .open(temp.0.join("reader.rkyv.lock"))
        .unwrap();
    lock.lock().unwrap();
    let mut reader = Reader::default();
    reader.settings_path = Some(path.clone());
    reader.settings_dirty.zoom = Some(1.75);
    reader.flush_settings();
    assert!(reader.settings_error.is_some());
    assert_eq!(reader.settings_dirty.zoom, Some(1.75));
    drop(lock);
    reader.flush_settings();
    assert!(reader.settings_error.is_none());
    assert!(reader.settings_dirty.is_empty());
    assert_eq!(read_settings(&path).unwrap().zoom, 1.75);
}

#[cfg(unix)]
#[test]
fn settings_reject_symlink_and_preserve_target() {
    let temp = TempSettings::new();
    let path = temp.path();
    let target = temp.0.join("target");
    std::fs::write(&target, "untouched").unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert!(read_settings(&path).is_err());
    assert!(
        update_settings(
            &path,
            &SettingsPatch {
                rtl: Some(false),
                ..Default::default()
            }
        )
        .is_err()
    );
    assert_eq!(std::fs::read_to_string(target).unwrap(), "untouched");
}

#[test]
fn remembered_chapter_is_checked_against_current_associations() {
    let mut collection = ChapterCollection::default();
    collection.register(1, "Test", None).unwrap();
    let manga = collection.entries.get_mut(&1).unwrap();
    manga.chapters.insert(3, chapter(2, 1));
    manga.chapters.insert(7, chapter(1, 0));
    assert_eq!(choose_chapter(Some(manga), Some(7)), Some(7));
    assert_eq!(choose_chapter(Some(manga), Some(5)), Some(3));
    assert_eq!(choose_chapter(None, Some(7)), None);
}

#[test]
fn resume_points_restore_saved_pages_and_follow_reader_chapter_selection() {
    let temp = TempSettings::new();
    let store = ChapterStore::at(temp.0.join("chapters.rkyv"));
    store
        .update(|collection| {
            collection.register(1, "Remembered", None)?;
            collection.register(2, "No associations", None)?;
            collection.register(3, "Stale history", None)?;
            let local_chapter = |page| LocalManga {
                path: temp.0.join("chapter"),
                ..chapter(5, page)
            };
            let first = collection.entries.get_mut(&1).unwrap();
            first.chapters.insert(3, local_chapter(4));
            first.chapters.insert(7, local_chapter(0));
            let third = collection.entries.get_mut(&3).unwrap();
            third.chapters.insert(2, local_chapter(1));
            third.chapters.insert(6, local_chapter(3));
            Ok(())
        })
        .unwrap();
    update_settings(
        &settings_path(&store),
        &SettingsPatch {
            last_chapters: BTreeMap::from([(1, 7), (3, 5)]),
            ..Default::default()
        },
    )
    .unwrap();

    assert_eq!(
        load_resume_points(&store, &BTreeMap::new()).unwrap(),
        [
            ResumePoint {
                media_id: 1,
                chapter: 7,
                page: 0,
            },
            ResumePoint {
                media_id: 3,
                chapter: 2,
                page: 1,
            },
        ]
    );
    assert_eq!(
        load_resume_points(&store, &BTreeMap::from([(1, 3)])).unwrap()[0],
        ResumePoint {
            media_id: 1,
            chapter: 3,
            page: 4,
        }
    );
}

#[test]
fn page_steps_cross_gaps_and_use_endpoints_not_saved_pages() {
    let chapters = [(2, chapter(3, 1)), (5, chapter(4, 2))]
        .into_iter()
        .collect();
    assert_eq!(adjacent_chapter(&chapters, 2, true), Some(5));
    assert_eq!(adjacent_chapter(&chapters, 5, false), Some(2));
    assert_eq!(page_step(&chapters, 2, 1, true), Some((2, 2)));
    assert_eq!(page_step(&chapters, 2, 2, true), Some((5, 0)));
    assert_eq!(page_step(&chapters, 5, 0, false), Some((2, 2)));
    assert_eq!(page_step(&chapters, 2, 0, false), None);
    assert_eq!(page_step(&chapters, 5, 3, true), None);
    assert_eq!(page_step(&chapters, 2, 3, true), None);
}
#[test]
fn reader_discovers_named_chapter_folders_and_standalone_archives() {
    use std::io::Write;

    let temp = TempSettings::new();
    let title = temp.0.join("Solo Leveling");
    let chapter = title.join("Solo Leveling 0 - Chapter 0");
    fs::create_dir_all(&chapter).unwrap();
    let page = chapter.join("000.jpg");
    image::RgbImage::from_pixel(8, 16, image::Rgb([255, 0, 0]))
        .save(&page)
        .unwrap();
    let make_archive = |path: &Path| {
        let mut archive = zip::ZipWriter::new(fs::File::create(path).unwrap());
        archive
            .start_file("000.jpg", zip::write::SimpleFileOptions::default())
            .unwrap();
        archive.write_all(&fs::read(&page).unwrap()).unwrap();
        archive.finish().unwrap();
    };
    make_archive(&title.join("Solo Leveling 99 - Chapter 2.CBZ"));
    make_archive(&title.join("10.cbz"));
    fs::write(title.join("cover.jpg"), []).unwrap();

    let discovery = discovery_from_title(&title).unwrap();
    assert!(discovery.conflicts.is_empty());
    assert_eq!(
        discovery.candidates.keys().copied().collect::<Vec<_>>(),
        [0, 2, 10]
    );
    let mut collection = ChapterCollection::default();
    collection.register(1, "Test", None).unwrap();
    let report = collection.apply_discovery(1, &discovery).unwrap();
    assert!(report.conflicts.is_empty());
    assert_eq!(report.added, [0, 2, 10]);
    for (chapter, kind) in [
        (0, SourceKind::Folder),
        (2, SourceKind::Cbz),
        (10, SourceKind::Cbz),
    ] {
        assert_eq!(collection.entries[&1].chapters[&chapter].source, kind);
        assert_eq!(
            decode_page(&collection, 1, chapter, 0, 32, MAX_TEXTURE_PIXELS)
                .unwrap()
                .name,
            "000.jpg"
        );
    }

    let old_source = temp.0.join("old-chapter");
    fs::create_dir(&old_source).unwrap();
    for name in ["000.jpg", "001.jpg", "002.jpg"] {
        fs::copy(&page, old_source.join(name)).unwrap();
    }
    collection
        .associate_chapter(1, 2, SourceKind::Folder, &old_source)
        .unwrap();
    collection.set_page(1, 2, 2).unwrap();
    fs::copy(&page, chapter.join("001.jpg")).unwrap();
    let discovery = discovery_from_title(&title).unwrap();
    collection
        .associate_chapter(1, 0, SourceKind::Folder, &chapter)
        .unwrap();
    collection.set_page(1, 0, 1).unwrap();

    let report = collection.apply_discovery(1, &discovery).unwrap();
    assert!(report.conflicts.is_empty());
    assert!(report.added.is_empty());
    assert_eq!(report.reassociated, [0, 2, 10]);
    let chapters = &collection.entries[&1].chapters;
    assert_eq!(chapters[&0].page, 1);
    assert_eq!(chapters[&2].path, discovery.candidates[&2].path);
    assert_eq!(chapters[&2].source, SourceKind::Cbz);
    assert_eq!(chapters[&2].page, 0);
}

#[test]
fn discovery_selection_uses_first_added_still_present() {
    let mut collection = ChapterCollection::default();
    collection.register(1, "Test", None).unwrap();
    let manga = collection.entries.get_mut(&1).unwrap();
    manga.chapters.insert(3, chapter(1, 0));
    manga.chapters.insert(7, chapter(1, 0));
    assert_eq!(first_added_chapter(Some(manga), &[2, 7, 3]), Some(7));
    assert_eq!(first_added_chapter(Some(manga), &[]), None);
    assert_eq!(first_added_chapter(None, &[3]), None);
    let mut reader = Reader::default();
    reader.id = Some(1);
    reader.collection = collection;
    reader.select_first_added(&[7, 3]);
    assert_eq!(reader.chapter, Some(7));
    assert_eq!(reader.page, 0);
    assert!(reader.pending);
    let generation = reader.generation;
    reader.select_first_added(&[3]);
    assert_eq!(reader.chapter, Some(7));
    assert_eq!(reader.generation, generation);
}
#[test]
fn reader_renders_and_escape_closes_it() {
    let ctx = egui::Context::default();
    let mut reader = Reader::default();
    reader.visible = true;
    reader.title = "Test".into();
    let input = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 600.0),
        )),
        ..Default::default()
    };
    let mut output = ctx.run_pass(input(), |ctx| reader.show(ctx));
    output.textures_delta.clear();
    assert!(reader.is_open());
    let mut escape = input();
    escape.events.push(egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    let mut output = ctx.run_pass(escape, |ctx| reader.show(ctx));
    output.textures_delta.clear();
    assert!(!reader.is_open());
}
#[test]
fn chapter_picker_preserves_source_kind_for_replacement() {
    for (kind, path) in [
        (SourceKind::Folder, "/chapter"),
        (SourceKind::Cbz, "/chapter.zip"),
    ] {
        let mut reader = Reader::default();
        reader.visible = true;
        reader.id = Some(1);
        reader.collection.register(1, "Test", None).unwrap();
        let existing = chapter(2, 1);
        reader
            .collection
            .entries
            .get_mut(&1)
            .unwrap()
            .chapters
            .insert(3, existing.clone());
        let (tx, rx) = mpsc::channel();
        tx.send(PickResult {
            generation: reader.generation,
            kind: Pick::Chapter(3, kind),
            path: Some(PathBuf::from(path)),
        })
        .unwrap();
        reader.picker = Some(rx);
        reader.poll_picker(&egui::Context::default());
        assert_eq!(
            reader.confirm_replace,
            Some((3, kind, PathBuf::from(path), existing))
        );
    }
}

#[test]
fn chapter_work_is_bounded_and_rejects_stale_results() {
    use std::sync::{Arc, atomic::AtomicBool};
    let mut reader = Reader::default();
    reader.visible = true;
    reader.generation = 1;
    let ctx = egui::Context::default();
    let (release, wait) = mpsc::channel();
    reader.start_work(&ctx, "Scanning", move || {
        wait.recv().unwrap();
        WorkResult::Discovery(Err("stale error".into()))
    });
    let ran = Arc::new(AtomicBool::new(false));
    let second_ran = ran.clone();
    reader.start_work(&ctx, "Second", move || {
        second_ran.store(true, Ordering::SeqCst);
        WorkResult::Discovery(Err("second error".into()))
    });
    reader.invalidate();
    release.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while reader.work.is_some() && Instant::now() < deadline {
        reader.poll_work();
        thread::sleep(Duration::from_millis(1));
    }
    assert!(reader.work.is_none());
    assert!(!ran.load(Ordering::SeqCst));
    assert!(reader.error.is_none());
}

#[test]
fn disconnected_chapter_worker_reports_error() {
    let mut reader = Reader::default();
    reader.visible = true;
    let (tx, receiver) = mpsc::channel();
    drop(tx);
    reader.work = Some(ReaderWork {
        generation: reader.generation,
        label: "Testing",
        receiver,
    });
    reader.poll_work();
    assert!(reader.work.is_none());
    assert!(
        reader
            .error
            .as_deref()
            .unwrap()
            .contains("stopped unexpectedly")
    );
}

#[test]
fn stale_archive_picker_result_is_ignored() {
    let mut reader = Reader::default();
    reader.visible = true;
    reader.generation = 2;
    let (tx, rx) = mpsc::channel();
    tx.send(PickResult {
        generation: 1,
        kind: Pick::Chapter(3, SourceKind::Cbz),
        path: Some(PathBuf::from("/chapter.cbz")),
    })
    .unwrap();
    reader.picker = Some(rx);
    reader.poll_picker(&egui::Context::default());
    assert!(reader.picker.is_none());
    assert!(reader.confirm_replace.is_none());
    assert!(reader.error.is_none());
}

#[test]
fn fullscreen_toolbar_wraps_within_narrow_viewport() {
    let ctx = egui::Context::default();
    let mut reader = Reader::default();
    reader.visible = true;
    reader.fullscreen = true;
    reader.fullscreen_restore = Some(false);
    for _ in 0..2 {
        let mut output = ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320.0, 600.0),
                )),
                ..Default::default()
            },
            |ctx| reader.show(ctx),
        );
        output.textures_delta.clear();
    }
    let toolbar = ctx
        .memory(|memory| memory.area_rect(egui::Id::unique("reader-fullscreen-controls")))
        .unwrap();
    assert!(
        toolbar.right() <= 320.0,
        "toolbar extends beyond viewport: {toolbar:?}"
    );
}

#[test]
fn windowed_toolbar_panels_fill_available_width() {
    let ctx = egui::Context::default();
    let mut reader = Reader::default();
    let mut expected_width = 0.0;
    for _ in 0..2 {
        let mut output = ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 700.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::Area::new(egui::Id::unique("reader-width-test"))
                    .fixed_pos(egui::Pos2::ZERO)
                    .show(ctx, |ui| {
                        ui.set_width(984.0);
                        expected_width = ui.available_width();

                        reader.ui(ui);
                    });
            },
        );
        output.textures_delta.clear();
        for id in ["reader-setup-rect", "reader-reading-rect"] {
            let rect: egui::Rect = ctx
                .data(|data| data.get_temp(egui::Id::unique(id)))
                .unwrap();
            assert!(
                (rect.width() - expected_width).abs() < 1.0,
                "{id}: {rect:?}, expected width {expected_width}"
            );
        }
    }
}

#[test]
fn fullscreen_controls_survive_scrolling_and_respect_hide() {
    let ctx = egui::Context::default();
    let mut reader = Reader::default();
    reader.visible = true;
    reader.fullscreen = true;
    reader.fullscreen_restore = Some(false);
    reader.id = Some(1);
    reader.collection.register(1, "Test", None).unwrap();
    reader
        .collection
        .entries
        .get_mut(&1)
        .unwrap()
        .chapters
        .insert(1, chapter(3, 1));
    reader.chapter = Some(1);
    reader.page = 1;
    let frame = |reader: &mut Reader, events| {
        let mut output = ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| reader.show(ctx),
        );
        output.textures_delta.clear();
    };
    let click = |reader: &mut Reader, pos| {
        frame(reader, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                reader,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
    };
    frame(&mut reader, vec![]);
    frame(&mut reader, vec![]);
    let surface = egui::pos2(400.0, 400.0);
    click(&mut reader, surface);
    frame(
        &mut reader,
        vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            delta: egui::vec2(0.0, -100.0),
            modifiers: egui::Modifiers::NONE,
        }],
    );
    for forward in [false, true] {
        let id = egui::Id::unique(("reader-fullscreen-page", forward));
        let button = ctx.memory(|m| m.area_rect(id)).unwrap();
        assert_eq!(ctx.layer_id_at(button.center()).unwrap().id, id);
        click(&mut reader, button.center());
        assert!(
            reader.page != 1 || reader.error.is_some(),
            "page button did not activate: {forward}"
        );
        reader.page = 1;
        reader.error = None;
    }
    let toolbar_id = egui::Id::unique("reader-fullscreen-controls");
    let toolbar = ctx.memory(|m| m.area_rect(toolbar_id)).unwrap();
    let hide = toolbar.min + egui::vec2(40.0, 20.0);
    assert_eq!(ctx.layer_id_at(hide).unwrap().id, toolbar_id);
    click(&mut reader, hide);
    assert!(!reader.fullscreen_controls);
    frame(&mut reader, vec![]);
    let nav_id = egui::Id::unique(("reader-fullscreen-page", true));
    assert_eq!(
        ctx.layer_id_at(egui::pos2(772.0, 300.0)).unwrap().id,
        nav_id
    );
    for forward in [false, true] {
        let id = egui::Id::unique(("reader-fullscreen-page", forward));
        let button = ctx.memory(|m| m.area_rect(id)).unwrap();
        assert_eq!(ctx.layer_id_at(button.center()).unwrap().id, id);
        click(&mut reader, button.center());
        assert!(reader.page != 1 || reader.error.is_some());
        reader.page = 1;
        reader.error = None;
    }
    reader.webtoon = true;
    frame(&mut reader, vec![]);
    frame(&mut reader, vec![]);
    for forward in [false, true] {
        let id = egui::Id::unique(("reader-fullscreen-page", forward));
        let pos = egui::pos2(if forward { 772.0 } else { 28.0 }, 300.0);
        assert_ne!(ctx.layer_id_at(pos).map(|layer| layer.id), Some(id));
    }
    click(&mut reader, hide);
    assert!(reader.fullscreen_controls);
}

#[test]
fn fullscreen_reader_zooms_with_ctrl_wheel_and_opens_the_next_chapter() {
    let ctx = egui::Context::default();
    let mut reader = Reader::default();
    assert_eq!(reader.fit, Fit::Zoom);
    assert_eq!(super::settings::ReaderSettings::default().fit, Fit::Zoom);
    reader.visible = true;
    reader.fullscreen = true;
    reader.id = Some(1);
    reader.collection.register(1, "Test", None).unwrap();
    let chapters = &mut reader.collection.entries.get_mut(&1).unwrap().chapters;
    chapters.insert(1, chapter(3, 0));
    chapters.insert(4, chapter(4, 2));
    reader.chapter = Some(1);
    let frame = |reader: &mut Reader, events| {
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| reader.show(ctx),
        )
    };
    let none = egui::Modifiers::NONE;
    frame(&mut reader, vec![]);
    frame(&mut reader, vec![]);
    let surface = egui::pos2(400.0, 400.0);
    let wheel = |modifiers| egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, 1.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers,
    };
    frame(
        &mut reader,
        vec![egui::Event::PointerMoved(surface), wheel(none)],
    );
    assert_eq!(reader.zoom, 1.0);
    let ctrl = egui::Modifiers::CTRL;
    let output = frame(&mut reader, vec![wheel(ctrl)]);
    assert!(reader.zoom > 1.0);
    assert_eq!(reader.settings_dirty.zoom, Some(reader.zoom));

    let text_center = |output: &egui::FullOutput, label| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing reader control: {label}"))
    };
    let click = |reader: &mut Reader, pos| {
        frame(reader, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                reader,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: none,
                }],
            );
        }
    };
    let next = text_center(&output, tr!(reader_chapter_2));
    let previous = text_center(&output, tr!(reader_chapter));
    assert!(previous.x < 150.0 && previous.y > 550.0);
    assert!(next.x > 650.0 && next.y > 550.0);
    click(&mut reader, next);
    assert_eq!(reader.chapter, Some(4));
    assert_eq!(reader.page, 2);
    click(&mut reader, previous);
    assert_eq!(reader.chapter, Some(1));

    let output = frame(&mut reader, vec![]);
    click(&mut reader, text_center(&output, "Chapter 1"));
    let output = frame(&mut reader, vec![]);
    let input = text_center(&output, tr!(chapter));
    let submit = text_center(&output, tr!(select_chapter));
    assert!(
        (input.y - submit.y).abs() <= 1.0,
        "input: {input:?}, button: {submit:?}"
    );
    click(&mut reader, input);
    frame(&mut reader, vec![egui::Event::Text("4".into())]);
    assert_eq!(reader.chapter_jump_input, "4");
    frame(
        &mut reader,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: none,
        }],
    );
    assert_eq!(reader.chapter, Some(4));
    assert_eq!(reader.page, 2);

    let chapters = &mut reader.collection.entries.get_mut(&1).unwrap().chapters;
    for n in 5..40 {
        chapters.insert(n, chapter(2, 0));
    }
    let output = frame(&mut reader, vec![]);
    let selector = text_center(&output, "Chapter 4");
    click(&mut reader, selector);
    let output = frame(&mut reader, vec![]);
    let start = text_center(&output, "Chapter 8 — 1/2");
    let end = start - egui::vec2(0.0, 55.0);
    frame(&mut reader, vec![egui::Event::PointerMoved(start)]);
    frame(
        &mut reader,
        vec![egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: none,
        }],
    );
    frame(&mut reader, vec![egui::Event::PointerMoved(end)]);
    frame(
        &mut reader,
        vec![egui::Event::PointerButton {
            pos: end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: none,
        }],
    );
    let output = frame(&mut reader, vec![]);
    assert!(text_center(&output, "Chapter 8 — 1/2").y < start.y - 20.0);
    assert_eq!(reader.chapter, Some(4));
    click(&mut reader, selector);

    reader.fullscreen_controls = false;
    let output = frame(&mut reader, vec![]);
    let previous = text_center(&output, tr!(reader_chapter));
    assert!(previous.x < 150.0 && previous.y > 550.0);
    click(&mut reader, previous);
    assert_eq!(reader.chapter, Some(1));
    assert!(!reader.fullscreen_controls);
}

#[test]
fn held_space_and_down_scroll_until_released() {
    for key in [egui::Key::Space, egui::Key::ArrowDown] {
        let ctx = egui::Context::default();
        let frame = |time, pressed: Option<bool>| {
            let mut offset = 0.0;
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    time: Some(time),
                    events: pressed
                        .into_iter()
                        .map(|pressed| egui::Event::Key {
                            key,
                            physical_key: None,
                            pressed,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        })
                        .collect(),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        offset = egui::ScrollArea::vertical()
                            .animated(!super::view::reader_key_scroll_held(ui))
                            .max_height(100.0)
                            .show_viewport(ui, |ui, view| {
                                ui.set_min_height(500.0);
                                super::view::scroll_reader_with_keys(ui, 500.0 - view.max.y);
                            })
                            .state
                            .clamped_offset()
                            .y;
                    })
                },
            );
            offset
        };
        assert_eq!(frame(0.0, None), 0.0);
        let first = frame(0.016, Some(true));
        assert!(first > 0.0);
        let held = frame(0.032, None);
        assert!(held > first);
        assert_eq!(frame(0.048, Some(false)), held);
    }
}

#[test]
fn reader_activity_requires_a_visible_page_and_marks_the_chapter_end() {
    let ctx = egui::Context::default();
    let mut reader = Reader::default();
    reader.visible = true;
    reader.fullscreen = true;
    reader.id = Some(1);
    reader.collection.register(1, "Test", None).unwrap();
    reader
        .collection
        .entries
        .get_mut(&1)
        .unwrap()
        .chapters
        .insert(4, chapter(2, 0));
    reader.chapter = Some(4);
    let frame = |reader: &mut Reader| {
        crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| reader.show(ctx));
    };
    frame(&mut reader);
    assert_eq!(reader.take_reading_activity(), None);
    reader.texture = Some(ctx.load_texture(
        "reader-test",
        egui::ColorImage::filled([16, 32], egui::Color32::WHITE),
        egui::TextureOptions::LINEAR,
    ));
    frame(&mut reader);
    assert_eq!(reader.take_reading_activity(), Some((1, None)));
    reader.page = 1;
    frame(&mut reader);
    assert_eq!(reader.take_reading_activity(), Some((1, Some(4))));
    frame(&mut reader);
    assert_eq!(reader.take_reading_activity(), None);
}

#[test]
fn native_fullscreen_restores_only_reader_changes() {
    for initial in [Some(false), Some(true), None] {
        let ctx = egui::Context::default();
        let mut reader = Reader::default();
        reader.fullscreen = true;
        let input = |state| {
            let mut raw = egui::RawInput::default();
            raw.viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .fullscreen = state;
            raw
        };
        let mut output = ctx.run_pass(input(initial), |ctx| reader.sync_fullscreen(ctx));
        let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
        assert_eq!(
            commands
                .iter()
                .filter(|c| matches!(c, egui::ViewportCommand::Fullscreen(true)))
                .count(),
            usize::from(initial == Some(false))
        );
        output.textures_delta.clear();
        reader.fullscreen = false;
        let mut output = ctx.run_pass(input(Some(true)), |ctx| reader.sync_fullscreen(ctx));
        let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
        assert_eq!(
            commands
                .iter()
                .filter(|c| matches!(c, egui::ViewportCommand::Fullscreen(false)))
                .count(),
            usize::from(initial == Some(false))
        );
        output.textures_delta.clear();
        assert!(reader.fullscreen_restore.is_none());
    }
}

#[test]
fn failed_progress_survives_navigation_and_blocks_close_until_resolved() {
    let mut reader = Reader::default();
    reader.visible = true;
    reader.finish_progress(1, 2, chapter(10, 0), 4, Err("locked".into()));
    reader.invalidate();
    reader.error = None;
    reader.close();
    assert!(reader.visible);
    assert_eq!(reader.failed_progress[&(1, 2)].page, 4);
    assert_eq!(reader.failed_progress[&(1, 2)].error, "locked");
    reader.finish_progress(1, 2, chapter(10, 0), 5, Ok(()));
    assert!(reader.failed_progress.is_empty());
    reader.close();
    assert!(!reader.visible);
}

#[test]
fn loaded_pages_above_viewport_preserve_scroll_anchor() {
    let layout = WebLayout {
        viewport: egui::vec2(600.0, 600.0),
        pixels_per_point: 1.0,
        fit: Fit::Width,
        zoom: 1.0,
        top_page: 3,
        top_inset: 450.0,
        offset: 4000.0,
    };
    let old = egui::vec2(800.0, 1200.0);
    let new = egui::vec2(800.0, 1600.0);
    assert_eq!(web_size_adjustment(layout, 2, old, new), 300.0);
    assert_eq!(web_size_adjustment(layout, 3, old, new), 150.0);
    assert_eq!(web_size_adjustment(layout, 4, old, new), 0.0);
}

#[test]
fn webtoon_admits_short_slices_across_the_viewport_within_its_texture_budget() {
    let planned = web_cache_plan(10..=30, 20, 100, |_| 120_000);
    assert_eq!(planned.len(), 23);
    assert_eq!(planned[0], 20);
    assert!((10..=30).all(|page| planned.contains(&page)));

    let limited = web_cache_plan(10..=30, 20, 100, |_| WEB_TEXTURE_PIXELS);
    assert_eq!(limited.len(), 12);
    assert!(limited.iter().all(|page| (10..=30).contains(page)));
}

#[test]
fn webtoon_fit_keeps_short_and_tall_slices_the_same_width() {
    let viewport = egui::vec2(800.0, 500.0);
    let short = web_page_size(egui::vec2(400.0, 100.0), viewport, Fit::Page, 1.0);
    let tall = web_page_size(egui::vec2(800.0, 1200.0), viewport, Fit::Page, 1.0);
    assert_eq!(short, egui::vec2(800.0, 200.0));
    assert_eq!(tall, egui::vec2(800.0, 1200.0));
}

#[test]
fn webtoon_rejects_stale_decode_and_retains_worker_until_done() {
    let mut reader = Reader::default();
    reader.visible = true;
    reader.webtoon = true;
    reader.generation = 5;
    let (tx, rx) = mpsc::channel();
    reader.web_decode = Some((2, 4, rx));
    reader.poll_web_decode(&egui::Context::default());
    assert!(reader.web_decode.is_some());
    tx.send(DecodeResult {
        generation: 4,
        result: Ok(Decoded {
            image: egui::ColorImage::filled([1, 1], egui::Color32::WHITE),
            native_size: egui::Vec2::splat(1.0),
            name: "stale".into(),
        }),
    })
    .unwrap();
    reader.poll_web_decode(&egui::Context::default());
    assert!(reader.web_cache.is_empty());
    assert!(reader.web_decode.is_none());
}

#[test]
fn fullscreen_escape_returns_to_reader_then_closes() {
    let ctx = egui::Context::default();
    let mut reader = Reader::default();
    reader.visible = true;
    reader.fullscreen = true;
    let input = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 600.0),
        )),
        events: vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    };
    let mut output = ctx.run_pass(input(), |ctx| reader.show(ctx));
    output.textures_delta.clear();
    assert!(reader.visible);
    assert!(!reader.fullscreen);
    let mut output = ctx.run_pass(egui::RawInput::default(), |ctx| reader.show(ctx));
    output.textures_delta.clear();
    let mut output = ctx.run_pass(input(), |ctx| reader.show(ctx));
    output.textures_delta.clear();
    assert!(!reader.visible);
}

#[test]
fn page_fitting_preserves_aspect_ratio() {
    let native = egui::vec2(400.0, 800.0);
    let viewport = egui::vec2(600.0, 600.0);
    assert_eq!(
        page_size(native, viewport, Fit::Width, 1.0),
        egui::vec2(600.0, 1200.0)
    );
    assert_eq!(
        page_size(native, viewport, Fit::Page, 1.0),
        egui::vec2(300.0, 600.0)
    );
    assert_eq!(
        page_size(native, viewport, Fit::Zoom, 2.0),
        egui::vec2(800.0, 1600.0)
    );
}

#[test]
fn stale_decode_is_rejected_after_chapter_change() {
    let mut reader = Reader::default();
    reader.visible = true;
    reader.generation = 2;
    let (tx, rx) = mpsc::channel();
    tx.send(DecodeResult {
        generation: 1,
        result: Ok(Decoded {
            image: egui::ColorImage::filled([1, 1], egui::Color32::WHITE),
            native_size: egui::Vec2::splat(1.0),
            name: "old".into(),
        }),
    })
    .unwrap();
    reader.decode = Some(rx);
    reader.poll_decode(&egui::Context::default());
    assert!(reader.texture.is_none());
    assert!(reader.page_name.is_empty());
    assert!(reader.decode.is_none());
}
#[tokio::test]
async fn online_reader_resumes_by_release_and_does_not_record_local_activity() {
    use std::sync::Arc;
    use zanui::backend::{manga_pages::RemoteChapter, manga_plugins::ProviderPage};

    fn selection(chapter_id: &str) -> Selection {
        Selection {
            index: 0,
            pages: Arc::new(
                RemoteChapter::new(
                    (1..=3)
                        .map(|page| ProviderPage {
                            url: format!("https://img.pages.com/{page}.png"),
                        })
                        .collect(),
                )
                .unwrap(),
            ),
            provider_id: "demo".into(),
            title_id: "manga".into(),
            chapter_id: chapter_id.into(),
        }
    }

    let temp = TempSettings::new();
    let path = temp.path();
    let mut reader = Reader::new(tokio::runtime::Handle::current());
    reader.id = Some(1);
    reader.load_settings_at(path.clone(), 1);
    reader.online = Some(Online::idle(
        "Demo".into(),
        tokio::runtime::Handle::current(),
    ));
    reader.show_remote_chapter(selection("release-a"));
    assert_eq!(reader.page_count(), Some(3));
    reader.navigate(true);
    assert_eq!(reader.page, 1);
    reader.note_reading(true);
    assert_eq!(reader.take_reading_activity(), None);
    reader.close();
    assert!(reader.remote_chapter.is_none());

    let mut reopened = Reader::default();
    assert!(reopened.load_settings_at(path, 1).is_none());
    reopened.show_remote_chapter(selection("release-b"));
    assert_eq!(reopened.page, 0);
    reopened.show_remote_chapter(selection("release-a"));
    assert_eq!(reopened.page, 1);
}

#[test]
fn manual_manga_uses_a_separate_chapter_and_settings_namespace() {
    let manual = chapter_store(true).unwrap();
    let catalog = chapter_store(false).unwrap();
    assert_ne!(manual.path(), catalog.path());
    assert_ne!(settings_path(&manual), settings_path(&catalog));
    let media = i32::MAX as usize + 1;
    assert_eq!(chapter_key(media, true), Ok(1));
    assert_eq!(chapter_key(1, false), Ok(1));
    assert_eq!(chapter_key(media, false), Err(()));
    assert_eq!(chapter_key(1, true), Err(()));
    let mut reader = Reader::default();
    reader.manual = true;
    reader.id = Some(chapter_key(media, true).unwrap());
    reader.chapter = Some(1);
    reader.note_reading(true);
    assert_eq!(reader.take_reading_activity(), None);
}

#[tokio::test]
async fn changing_online_chapters_retires_in_flight_decodes() {
    let mut reader = Reader::new(tokio::runtime::Handle::current());
    reader.online = Some(Online::idle(
        "Demo".into(),
        tokio::runtime::Handle::current(),
    ));
    let old_generation = reader.generation;
    let (tx, rx) = mpsc::channel();
    reader.decode = Some(rx);
    let (tx_started, rx_started) = tokio::sync::oneshot::channel();
    reader.remote_decode = Some(tokio::spawn(async move {
        let _tx = tx;
        let _ = tx_started.send(());
        std::future::pending::<()>().await;
    }));
    rx_started.await.unwrap();
    reader.invalidate();
    assert!(reader.decode.is_none());
    assert!(reader.remote_decode.is_none());
    assert_ne!(reader.generation, old_generation);
}

#[test]
fn decode_uses_association_and_respects_texture_limit() {
    let dir = std::env::temp_dir().join(format!("zanui-reader-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("1.png");
    image::RgbaImage::from_pixel(8, 4, image::Rgba([255, 0, 0, 255]))
        .save(&file)
        .unwrap();
    let mut collection = ChapterCollection::default();
    collection.register(1, "Test", None).unwrap();
    collection
        .associate_chapter(1, 2, SourceKind::Folder, &dir)
        .unwrap();
    let decoded = decode_page(&collection, 1, 2, 0, 4, MAX_TEXTURE_PIXELS).unwrap();
    assert_eq!(decoded.name, "1.png");
    assert_eq!(decoded.image.resolution(), [4, 2]);
    assert!(decode_page(&collection, 1, 2, 1, 4, MAX_TEXTURE_PIXELS).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn tall_jpeg_decodes_from_folder_and_cbz_with_texture_limit() {
    use std::io::Write;

    let temp = TempSettings::new();
    let pages = temp.0.join("pages");
    fs::create_dir(&pages).unwrap();
    let page = pages.join("1.jpg");
    image::RgbImage::from_pixel(64, 32_768, image::Rgb([255, 0, 0]))
        .save(&page)
        .unwrap();

    let cbz = temp.0.join("pages.cbz");
    let mut archive = zip::ZipWriter::new(fs::File::create(&cbz).unwrap());
    archive
        .start_file("1.jpg", zip::write::SimpleFileOptions::default())
        .unwrap();
    archive.write_all(&fs::read(&page).unwrap()).unwrap();
    archive.finish().unwrap();

    let mut collection = ChapterCollection::default();
    collection.register(1, "Test", None).unwrap();
    for (chapter, kind, path) in [(1, SourceKind::Folder, pages), (2, SourceKind::Cbz, cbz)] {
        collection
            .associate_chapter(1, chapter, kind, &path)
            .unwrap();
        let decoded = decode_page(&collection, 1, chapter, 0, 4096, MAX_TEXTURE_PIXELS).unwrap();
        assert_eq!(decoded.name, "1.jpg");
        assert_eq!(decoded.image.resolution(), [8, 4096]);
    }
}

#[test]
fn tall_png_keeps_source_geometry_when_downscaled_for_the_gpu() {
    let dimensions = (480, 36_000);
    let image = image::GrayImage::from_pixel(dimensions.0, dimensions.1, image::Luma([99]));
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let decoded = decode_page_bytes(
        bytes.get_ref(),
        "strip.png".into(),
        6000,
        WEB_TEXTURE_PIXELS,
    )
    .unwrap();
    assert_eq!(decoded.native_size, egui::vec2(480.0, 36_000.0));
    assert_eq!(decoded.image.resolution(), [80, 6000]);
    assert_eq!(
        texture_dimensions(8192, 4096, 8192, WEB_TEXTURE_PIXELS),
        (2896, 1448)
    );
}

#[test]
fn tall_jpeg_still_rejects_images_over_pixel_budget() {
    let temp = TempSettings::new();
    let width = 1024;
    let height = (MAX_PIXELS / u64::from(width)) as u32 + 1;
    image::GrayImage::new(width, height)
        .save(temp.0.join("1.jpg"))
        .unwrap();
    let mut collection = ChapterCollection::default();
    collection.register(1, "Test", None).unwrap();
    collection
        .associate_chapter(1, 1, SourceKind::Folder, &temp.0)
        .unwrap();

    let Err(error) = decode_page(&collection, 1, 1, 0, 4096, MAX_TEXTURE_PIXELS) else {
        panic!("decoded a JPEG over the pixel budget");
    };
    assert!(error.contains("exceed reader limits"), "{error}");
}

#[test]
fn page_save_checks_current_association_before_writing() {
    let dir = std::env::temp_dir().join(format!("zanui-reader-save-test-{}", std::process::id()));
    let pages = dir.join("pages");
    std::fs::create_dir_all(&pages).unwrap();
    for n in 1..=2 {
        image::RgbaImage::new(1, 1)
            .save(pages.join(format!("{n}.png")))
            .unwrap();
    }
    let store = ChapterStore::at(dir.join("chapters.rkyv"));
    store
        .update(|c| {
            c.register(1, "Test", None)?;
            c.associate_chapter(1, 2, SourceKind::Folder, &pages)
        })
        .unwrap();
    let mut expected = store.load().unwrap().entries[&1].chapters[&2].clone();
    save_page(&store, 1, 2, &expected, 1).unwrap();
    assert_eq!(store.load().unwrap().entries[&1].chapters[&2].page, 1);
    expected.path = dir.join("different");
    assert!(save_page(&store, 1, 2, &expected, 0).is_err());
    assert_eq!(store.load().unwrap().entries[&1].chapters[&2].page, 1);
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn removal_worker_cleans_selected_state_and_ignores_stale_results() {
    for stale in [false, true] {
        let mut reader = Reader::default();
        reader.visible = true;
        reader.id = Some(1);
        reader.collection.register(1, "Title", None).unwrap();
        reader
            .collection
            .entries
            .get_mut(&1)
            .unwrap()
            .chapters
            .insert(1, chapter(2, 1));
        reader.chapter = Some(1);
        reader.page = 1;
        reader.chapter_input = "1".into();
        reader.page_name = "page.png".into();
        let mut updated = reader.collection.clone();
        updated.entries.get_mut(&1).unwrap().chapters.remove(&1);
        let (tx, receiver) = mpsc::channel();
        tx.send(WorkResult::Removal(1, Ok(Ok(updated)))).unwrap();
        reader.work = Some(ReaderWork {
            generation: if stale { 1 } else { 0 },
            label: "Removing",
            receiver,
        });
        reader.poll_work();
        if stale {
            assert_eq!(reader.chapter, Some(1));
            assert!(reader.message.is_none());
        } else {
            assert_eq!(reader.chapter, None);
            assert_eq!(reader.page, 0);
            assert!(reader.page_name.is_empty());
            assert!(reader.chapter_input.is_empty());
            assert!(!reader.collection.entries[&1].chapters.contains_key(&1));
        }
    }
}

#[test]
fn removal_checks_snapshot_and_preserves_files_and_other_chapters() {
    let temp = TempSettings::new();
    let pages = temp.0.join("pages");
    std::fs::create_dir(&pages).unwrap();
    for n in 1..=2 {
        image::RgbaImage::new(1, 1)
            .save(pages.join(format!("{n}.png")))
            .unwrap();
    }
    let store = ChapterStore::at(temp.0.join("chapters.rkyv"));
    store
        .update(|c| {
            c.register(1, "Title", None)?;
            c.associate_chapter(1, 1, SourceKind::Folder, &pages)?;
            c.associate_chapter(1, 2, SourceKind::Folder, &pages)
        })
        .unwrap();
    let original = store.load().unwrap().entries[&1].chapters[&1].clone();
    store.update(|c| c.set_page(1, 1, 1)).unwrap();
    assert!(remove_association(&store, 1, 1, &original).is_err());
    let progressed = store.load().unwrap().entries[&1].chapters[&1].clone();
    let mut wrong_source = progressed.clone();
    wrong_source.path = temp.0.join("other");
    assert!(remove_association(&store, 1, 1, &wrong_source).is_err());
    remove_association(&store, 1, 1, &progressed).unwrap();
    let collection = store.load().unwrap();
    assert!(!collection.entries[&1].chapters.contains_key(&1));
    assert!(collection.entries[&1].chapters.contains_key(&2));
    assert!(remove_association(&store, 1, 1, &progressed).is_err());
    assert!(pages.join("1.png").is_file());
    assert!(pages.join("2.png").is_file());
}

#[test]
fn removal_snapshot_requires_flushed_and_resolved_progress() {
    let temp = TempSettings::new();
    let pages = temp.0.join("pages");
    std::fs::create_dir(&pages).unwrap();
    for n in 1..=2 {
        image::RgbaImage::new(1, 1)
            .save(pages.join(format!("{n}.png")))
            .unwrap();
    }
    let store = ChapterStore::at(temp.0.join("chapters.rkyv"));
    store
        .update(|c| {
            c.register(1, "Title", None)?;
            c.associate_chapter(1, 1, SourceKind::Folder, &pages)
        })
        .unwrap();
    let mut reader = Reader::default();
    reader.id = Some(1);
    reader.collection = store.load().unwrap();
    reader.chapter = Some(1);
    reader.page = 1;
    reader.progress_at = Some(Instant::now());
    reader.flush_progress_with(|id, chapter, expected, page| {
        save_page(&store, id, chapter, expected, page)
    });
    let (_, expected) = reader.removal_snapshot(1).unwrap();
    assert_eq!(expected.page, 1);
    reader.progress_at = Some(Instant::now());
    reader.flush_progress_with(|_, _, _, _| Err("write failed".into()));
    assert!(reader.removal_snapshot(1).is_none());
    assert!(reader.failed_progress.contains_key(&(1, 1)));
    reader.failed_progress.clear();
    remove_association(&store, 1, 1, &expected).unwrap();
}

#[test]
fn source_comparison_ignores_progress_but_detects_reassociation() {
    let a = LocalManga {
        path: PathBuf::from("/one"),
        source: SourceKind::Folder,
        page: 0,
        page_count: 3,
    };
    let mut b = a.clone();
    b.page = 2;
    assert!(same_source(&a, &b));
    b.path = PathBuf::from("/two");
    assert!(!same_source(&a, &b));
}
