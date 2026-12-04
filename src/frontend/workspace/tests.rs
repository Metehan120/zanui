use super::{
    account::access_token,
    backups::{read_backup, write_backup},
};
use crate::frontend::images::Images;
use eframe::egui::vec2;
use std::path::PathBuf;
use zanui::backend::{
    account::AccountStore,
    cache::storage::now,
    library::{LibraryStore, ListStatus},
    settings::SettingsStore,
};

use super::*;

#[derive(Default)]
struct TestCredentials(
    std::sync::Mutex<std::collections::HashMap<String, String>>,
    std::sync::atomic::AtomicBool,
);

impl zanui::backend::account::CredentialBackend for TestCredentials {
    fn get(&self, key: &str) -> Result<String, zanui::backend::account::CredentialError> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or(zanui::backend::account::CredentialError::Missing)
    }
    fn set(&self, key: &str, token: &str) -> Result<(), zanui::backend::account::CredentialError> {
        if self.1.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(zanui::backend::account::CredentialError::Unavailable);
        }
        self.0.lock().unwrap().insert(key.into(), token.into());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<(), zanui::backend::account::CredentialError> {
        self.0.lock().unwrap().remove(key);
        Ok(())
    }
}

fn account_store(path: PathBuf) -> AccountStore {
    static CREDENTIALS: std::sync::LazyLock<Arc<TestCredentials>> =
        std::sync::LazyLock::new(|| Arc::new(TestCredentials::default()));
    AccountStore::with_backend(path, CREDENTIALS.clone())
}

#[test]
fn workspace_ignores_legacy_json_and_leaves_it_untouched() {
    let directory = TestDirectory::new();
    let legacy = directory.0.join("settings.json");
    let old = br#"{"show_frame_times":true,"interface_scale":1.25}"#;
    std::fs::write(&legacy, old).unwrap();
    let app = boot_with_account(&directory.0);
    let current = app.current_settings();
    assert!(!current.show_frame_times);
    assert_eq!(current.interface_scale, 1.0);
    assert!(current.sync_after_edits);
    assert_eq!(std::fs::read(legacy).unwrap(), old);
}

#[test]
fn notification_preferences_survive_account_reset_and_merge_late_settings() {
    let mut app = workspace();
    app.notifications.notify_sync_started = false;
    let settings = Settings {
        notify_sync_started: true,
        notify_sync_complete: false,
        show_notification_popups: true,
        notification_popup_seconds: 4,

        notify_episode_aired: false,
        ..Default::default()
    };
    app.accept(Message::SettingsLoaded(Ok(Some(settings))));
    let current = app.current_settings();
    assert!(!current.notify_sync_started);
    assert!(!current.notify_sync_complete);

    assert!(!current.notify_episode_aired);
    assert!(current.show_notification_popups);
    assert_eq!(current.notification_popup_seconds, 4);
    app.reset_private_notifications();
    assert_eq!(app.current_settings(), current);
}

#[test]
fn background_metadata_preference_loads_and_preserves_early_edits() {
    let mut restored = workspace();
    restored.accept(Message::SettingsLoaded(Ok(Some(Settings {
        notify_background_metadata_errors: false,
        ..Default::default()
    }))));
    assert!(
        !restored
            .current_settings()
            .notify_background_metadata_errors
    );

    let mut edited = workspace();
    edited.notifications.notify_background_metadata_errors = false;
    edited.persist_settings_if_changed();
    edited.accept(Message::SettingsLoaded(Ok(Some(Settings::default()))));
    assert!(!edited.current_settings().notify_background_metadata_errors);
    let before = edited.notification_unread_count();
    edited.accept(Message::SettingsLoaded(Err("unreadable".into())));
    assert_eq!(
        edited.notification_unread_count(),
        before + 1,
        "settings errors remain mandatory"
    );
}

#[test]
fn glass_preference_loads_and_preserves_early_edits() {
    let mut restored = workspace();
    restored.accept(Message::SettingsLoaded(Ok(Some(Settings {
        glass_home_page: false,
        ..Default::default()
    }))));
    assert!(!restored.current_settings().glass_home_page);

    let mut edited = workspace();
    edited.glass_home_page = false;
    edited.persist_settings_if_changed();
    edited.accept(Message::SettingsLoaded(Ok(Some(Settings::default()))));
    assert!(!edited.current_settings().glass_home_page);
}

#[test]
fn page_background_preferences_load_and_preserve_early_edits() {
    let mut restored = workspace();
    restored.accept(Message::SettingsLoaded(Ok(Some(Settings {
        use_spotlight_banner_for_home_background: true,
        show_glass_background_accent_tint: false,
        ..Default::default()
    }))));
    assert!(restored.use_spotlight_banner_for_home_background);
    assert!(!restored.show_glass_background_accent_tint);

    let mut edited = workspace();
    edited.use_spotlight_banner_for_home_background = true;
    edited.show_glass_background_accent_tint = false;
    edited.persist_settings_if_changed();
    edited.accept(Message::SettingsLoaded(Ok(Some(Settings::default()))));
    assert!(
        edited
            .current_settings()
            .use_spotlight_banner_for_home_background
    );
    assert!(!edited.current_settings().show_glass_background_accent_tint);
}

#[test]
fn background_metadata_preference_disk_roundtrip() {
    let directory = TestDirectory::new();
    let store = SettingsStore::at(directory.0.join("settings.rkyv"));
    let mut app = workspace();
    app.notifications.notify_background_metadata_errors = false;
    store.save(&app.current_settings()).unwrap();
    let mut restored = workspace();
    restored.accept(Message::SettingsLoaded(Ok(Some(store.load().unwrap()))));
    assert!(
        !restored
            .current_settings()
            .notify_background_metadata_errors
    );
}

#[test]
fn notification_sync_events_profile_and_account_isolation() {
    let mut app = scheduled_workspace();
    assert_eq!(app.account_profile(), None);
    app.restore_account(saved_profile(7)).unwrap();
    assert_eq!(app.account_profile(), Some(("Test profile".into(), None)));
    app.viewer.as_mut().unwrap().avatar = "https://example.com/avatar.png".into();
    assert_eq!(
        app.account_profile().unwrap().1.as_deref(),
        Some("https://example.com/avatar.png")
    );
    app.sync(&egui::Context::default(), true);
    assert_eq!(app.notification_unread_count(), 1);
    app.sync(&egui::Context::default(), true);
    assert_eq!(
        app.notification_unread_count(),
        2,
        "queued request adds one scheduled notification"
    );
    app.accept(Message::Synced {
        epoch: app.epoch,
        result: Ok(vec![]),
    });
    assert_eq!(app.notification_unread_count(), 3);
    app.accept(Message::Synced {
        epoch: app.epoch,
        result: Ok(vec![]),
    });
    assert_eq!(
        app.notification_unread_count(),
        3,
        "no duplicate completion"
    );
    app.sync_not_before = None;
    app.sync(&egui::Context::default(), false);
    app.accept(Message::Synced {
        epoch: app.epoch,
        result: Err("Offline".into()),
    });
    assert_eq!(app.notification_unread_count(), 5);
    let old_epoch = app.epoch;
    app.disconnect();
    assert_eq!(app.notification_unread_count(), 1);
    assert_eq!(app.account_profile(), None);
    app.accept(Message::Synced {
        epoch: old_epoch,
        result: Err("Late".into()),
    });
    assert_eq!(app.notification_unread_count(), 1);
    app.restore_account(saved_profile(7)).unwrap();
    assert_eq!(app.notification_unread_count(), 0);
}

#[test]
fn notification_popup_renders_without_marking_read_or_io() {
    let mut app = scheduled_workspace();
    app.notifications.sync_started(true);
    let ctx = egui::Context::default();
    let _ = crate::frontend::tests::run_pass(&ctx, egui::RawInput::default(), |ctx| {
        ctx.root_ui(|ui| {
            egui::CentralPanel::default().show(ui, |ui| app.show_notifications(ui));
        });
    });
    assert_eq!(app.notification_unread_count(), 1);
    assert!(app.account_task.is_none());
}

fn workspace() -> Workspace {
    Workspace::new(Arc::new(Runtime::new().unwrap()))
}
fn entry(id: usize) -> AnimePage {
    AnimePage {
        id,
        title: "Test anime".into(),
        episodes: Some(12),
        ..Default::default()
    }
}

#[test]
fn reader_activity_starts_reading_and_only_advances_chapter_progress() {
    use zanui::backend::cache::MediaKind;

    let mut app = workspace();
    app.ready = true;
    let mut manga = entry(42);
    manga.media_type = Some(MediaKind::Manga);
    manga.chapters = Some(12);
    let entry = app.library.add(&manga);
    entry.status = ListStatus::Planned;
    entry.progress = 2;
    entry.set_sync_disabled(true);
    entry.sync_fields = SyncFields::NONE;

    assert!(app.record_local_reading(42, None));
    let entry = app.library.entry(42).unwrap();
    assert_eq!(entry.status, ListStatus::Watching);
    assert_eq!(entry.progress, 2);
    assert_eq!(entry.sync_fields, SyncFields::STATUS);
    assert!(!app.record_local_reading(42, Some(1)));
    app.library.entry_mut(42).unwrap().sync_fields = SyncFields::NONE;
    assert!(app.record_local_reading(42, Some(4)));
    let entry = app.library.entry(42).unwrap();
    assert_eq!(entry.progress, 4);
    assert_eq!(entry.sync_fields, SyncFields::PROGRESS);
    assert!(entry.last_watched_at.is_some());
    assert!(entry.sync_disabled);
    assert!(!app.record_local_reading(42, Some(4)));
    assert!(!app.record_local_reading(9, Some(1)));

    let entry = app.library.entry_mut(42).unwrap();
    entry.status = ListStatus::Paused;
    entry.sync_fields = SyncFields::NONE;
    assert!(app.record_local_reading(42, Some(20)));
    let entry = app.library.entry(42).unwrap();
    assert_eq!((entry.status, entry.progress), (ListStatus::Watching, 12));
    assert_eq!(entry.sync_fields, SyncFields::STATUS | SyncFields::PROGRESS);
}

fn scheduled_workspace() -> Workspace {
    let mut app = Workspace::new(Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    ));
    app.ready = true;
    app
}

#[test]
fn card_menu_direct_add_is_atomic_and_never_edits_existing_entries() {
    for without_sync in [false, true] {
        let mut app = scheduled_workspace();
        app.restore_account(saved_profile(7)).unwrap();
        app.auto_sync = true;
        app.add_direct(&entry(1), without_sync);
        assert!(!app.collection.is_editing());
        let added = app.library.entry(1).unwrap();
        assert_eq!(added.sync_disabled, without_sync);
        assert_eq!(added.title, "Test anime");
        assert_eq!(added.episodes, Some(12));
        assert_eq!(app.pending(), usize::from(!without_sync));
        assert_eq!(app.sync_due.is_some(), !without_sync);
        let before = serde_json::to_value(added).unwrap();
        let revision = app.revision;
        let mut replacement = entry(1);
        replacement.title = "Do not replace".into();
        app.add_direct(&replacement, !without_sync);
        assert_eq!(
            serde_json::to_value(app.library.entry(1).unwrap()).unwrap(),
            before
        );
        assert_eq!(app.revision, revision);
        assert!(!app.collection.is_editing());
    }
}

#[test]
fn card_menu_direct_add_rejects_startup_and_invalid_ids() {
    let mut app = scheduled_workspace();
    for id in [0, i32::MAX as usize + 1] {
        app.add_direct(&entry(id), true);
    }
    app.ready = false;
    app.add_direct(&entry(1), false);
    assert!(app.library.entries.is_empty());
}

#[test]
fn card_menu_remove_requires_confirmation_and_persists_tombstone() {
    fn frame(
        app: &mut Workspace,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        crate::frontend::tests::run_ui(
            ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 800.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                use crate::frontend::card_menu;
                card_menu::prepare(ui.ctx(), &app.library, app.library_revision(), app.ready);
                let response = ui.allocate_response(egui::vec2(180.0, 240.0), egui::Sense::click());
                card_menu::show(&response, &entry(1));
                if let Some(command) = card_menu::take(ui.ctx()) {
                    assert_eq!(command.action, card_menu::Action::Remove);
                    app.remove_local(command.page.id as u32);
                    assert!(card_menu::take(ui.ctx()).is_none());
                }
                assert!(!app.collection.is_editing());
            },
        )
    }
    fn open(app: &mut Workspace, ctx: &egui::Context) {
        frame(app, ctx, vec![]);
        frame(app, ctx, vec![]);
        let pos = egui::pos2(60.0, 60.0);
        frame(app, ctx, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                app,
                ctx,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
    }
    fn click(app: &mut Workspace, ctx: &egui::Context, label: &str) {
        frame(app, ctx, vec![]);
        let output = frame(app, ctx, vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| {
                if let egui::epaint::Shape::Text(text) = &shape.shape {
                    (text.galley.text() == label).then_some(text.pos + text.galley.size() * 0.5)
                } else {
                    None
                }
            })
            .expect("context submenu control is visible");
        frame(app, ctx, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                app,
                ctx,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
    }
    let directory = TestDirectory::new();
    let mut app = boot_with_account(&directory.0);
    verified_sign_in(&mut app, saved_profile(7));
    app.library.add(&entry(1));
    let ctx = egui::Context::default();
    crate::frontend::configure_style(&ctx);
    open(&mut app, &ctx);
    click(&mut app, &ctx, "Remove from library");
    assert!(app.library.entry(1).is_some());
    assert!(app.library.removed.is_empty());
    let output = frame(&mut app, &ctx, vec![]);
    let text_pos = |label: &str| {
        output
            .shapes
            .iter()
            .find_map(|shape| {
                if let egui::epaint::Shape::Text(text) = &shape.shape {
                    (text.galley.text() == label).then_some(text.pos)
                } else {
                    None
                }
            })
            .expect("parent and nested confirmation are visible together")
    };
    assert!(text_pos("Confirm removal").x > text_pos("Remove from library").x);
    assert!(!output.shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::epaint::Shape::Text(text) if text.galley.text() == "Cancel")
    }));
    let outside = egui::pos2(780.0, 780.0);
    for pressed in [true, false] {
        frame(
            &mut app,
            &ctx,
            vec![
                egui::Event::PointerMoved(outside),
                egui::Event::PointerButton {
                    pos: outside,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    let output = frame(&mut app, &ctx, vec![]);
    assert!(!output.shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::epaint::Shape::Text(text)
            if matches!(text.galley.text(), "Confirm removal" | "Remove from library"))
    }));
    assert!(!app.collection.is_editing());
    assert!(app.library.entry(1).is_some());
    assert!(app.library.removed.is_empty());
    open(&mut app, &ctx);
    click(&mut app, &ctx, "Remove from library");
    click(&mut app, &ctx, "Confirm removal");
    assert!(!app.collection.is_editing());
    assert!(app.library.entry(1).is_none());
    let output = frame(&mut app, &ctx, vec![]);
    assert!(!output.shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::epaint::Shape::Text(text)
            if matches!(text.galley.text(), "Confirm removal" | "Remove from library"))
    }));
    let stamps = app.library.removed.clone();
    assert_eq!(stamps.len(), 1);
    app.disconnect();
    drop(app);
    let restarted = boot_with_account(&directory.0);
    assert!(restarted.library.entry(1).is_none());
    assert_eq!(restarted.library.removed, stamps);
}

#[test]
fn excluded_edits_are_not_pending_or_automatically_scheduled_and_resume() {
    let mut app = scheduled_workspace();
    app.restore_account(saved_profile(7)).unwrap();
    app.auto_sync = true;
    app.library.add(&entry(1));
    app.changed();
    assert!(app.sync_due.is_some());
    app.library.entry_mut(1).unwrap().set_sync_disabled(true);
    app.changed();
    assert_eq!(app.pending(), 0);
    assert!(app.sync_due.is_none());
    let ctx = egui::Context::default();
    app.poll(&ctx);
    assert!(!app.account_busy);
    // Both ordinary and explicit restore sync filter the initial upload snapshot.
    for restore in [false, true] {
        app.sync_not_before = None;
        if restore {
            app.sync_with_removed(&ctx, true);
        } else {
            app.sync(&ctx, true);
        }
        assert_eq!(app.sync_progress, (0, 0));
        app.account_task.take().unwrap().abort();
        let mut remote = app.library.entry(1).unwrap().clone();
        remote.sync_disabled = false;
        remote.progress = 9;
        app.accept(Message::Synced {
            epoch: app.epoch,
            result: Ok(vec![remote]),
        });
        assert_eq!(app.library.entry(1).unwrap().progress, 0);
        assert!(app.library.entry(1).unwrap().is_dirty());
    }
    app.disconnect();
    assert!(app.library.entry(1).unwrap().sync_disabled);
    app.restore_account(saved_profile(7)).unwrap();
    app.library.entry_mut(1).unwrap().set_sync_disabled(false);
    app.changed();
    assert_eq!(app.pending(), 1);
    assert!(app.sync_due.is_some());
    app.sync_not_before = None;
    app.sync(&ctx, true);
    assert_eq!(app.sync_progress, (0, 1));
}

#[test]
fn queued_upload_permission_rechecks_exclusion_revision_removal_and_epoch() {
    let mut app = scheduled_workspace();
    app.library.add(&entry(1));
    let sent = app.library.entry(1).unwrap().revision;
    let permission = |app: &mut Workspace, epoch, revision| {
        let (reply, mut result) = tokio::sync::oneshot::channel();
        app.accept(Message::UploadRequested {
            epoch,
            id: 1,
            revision,
            reply,
        });
        result.try_recv().unwrap()
    };
    let epoch = app.epoch;
    app.sync_progress = (0, 1);
    assert!(permission(&mut app, epoch, sent));
    app.library.entry_mut(1).unwrap().set_sync_disabled(true);
    assert!(!permission(&mut app, epoch, sent));
    app.accept(Message::Uploaded {
        epoch,
        id: 1,
        revision: sent,
    });
    assert!(app.library.entry(1).unwrap().is_dirty());
    app.library.entry_mut(1).unwrap().set_sync_disabled(false);
    assert!(!permission(&mut app, epoch, sent));
    let current = app.library.entry(1).unwrap().revision;
    assert!(permission(&mut app, epoch, current));
    assert!(!permission(&mut app, epoch + 1, current));
    app.remove_local(1);
    assert!(!permission(&mut app, epoch, current));
}

#[test]
fn exclusion_and_pending_local_edits_survive_signout_and_restart() {
    let directory = TestDirectory::new();
    let mut app = boot_with_account(&directory.0);
    app.library.add(&entry(1)).set_sync_disabled(true);
    app.library.entry_mut(1).unwrap().notes = "Keep this local".into();
    app.changed();
    app.disconnect();
    drop(app);
    let restored = boot_with_account(&directory.0);
    let entry = restored.library.entry(1).unwrap();
    assert!(entry.sync_disabled && entry.is_dirty());
    assert_eq!(entry.notes, "Keep this local");
    assert_eq!(restored.pending(), 0);
    assert!(restored.client.is_none());
}

#[test]
fn backup_exclusion_preserves_local_decisions_and_owner_rules() {
    let directory = TestDirectory::new();
    let path = directory.0.join("excluded-backup.json");
    let mut backup = Library::default();
    backup.bind_owner(7).unwrap();
    backup.add(&entry(1)).set_sync_disabled(true);
    backup.add(&entry(2)).set_sync_disabled(true);
    write_backup(&path, &backup).unwrap();
    let mut app = scheduled_workspace();
    app.restore_account(saved_profile(7)).unwrap();
    app.library.add(&entry(1));
    assert_eq!(app.merge_import(read_backup(&path).unwrap()).unwrap(), 1);
    assert!(!app.library.entry(1).unwrap().sync_disabled);
    assert!(app.library.entry(2).unwrap().sync_disabled);
    assert_eq!(app.pending(), 1);
    backup.owner_id = Some(8);
    assert!(app.merge_import(backup).is_err());
}

#[test]
fn directly_added_entry_can_open_its_editor_at_the_button() {
    let mut app = scheduled_workspace();
    let anchor = egui::Rect::from_min_size(egui::pos2(850.0, 100.0), vec2(160.0, 38.0));
    app.add_direct(&entry(1), false);
    assert!(!app.collection.is_editing());
    app.collection.edit_at(1, anchor);
    assert!(app.collection.is_editing());
    assert!(app.library.entry(1).is_some());
    let ctx = egui::Context::default();
    ctx.global_style_mut(|style| style.spacing.default_area_size.y = 2000.0);
    for _ in 0..3 {
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(1560.0, 1000.0),
                )),
                ..Default::default()
            },
            |ctx| {
                app.collection.editor(ctx, &mut app.library);
            },
        );
    }
    let rect = ctx
        .memory(|memory| memory.area_rect(egui::Id::unique("collection-editor")))
        .unwrap();
    assert!(
        (rect.left() - anchor.left()).abs() < 2.0,
        "first add lost its anchor: {rect:?}"
    );
    assert!(
        (rect.top() - anchor.bottom() - 8.0).abs() < 2.0,
        "first add shifted after sizing: {rect:?}"
    );
}

#[test]
fn successful_sign_in_queues_initial_sync_even_without_after_edit_sync() {
    let mut app = scheduled_workspace();
    app.library.add(&entry(1));
    app.auto_sync = false;
    verified_sign_in(&mut app, saved_profile(7));
    assert!(!app.auto_sync);
    assert_eq!(app.sync_requested, Some(true));
    assert!(app.sync_due.unwrap() <= Instant::now());
    let ctx = egui::Context::default();
    app.poll(&ctx);
    assert!(app.account_busy);
    assert_eq!(app.sync_progress, (0, 1));
    assert!(app.account_task.is_some());
    assert!(app.sync_due.is_none());
    app.poll(&ctx);
    assert_eq!(app.runtime.metrics().num_alive_tasks(), 1);
    app.disconnect();
    assert!(app.periodic_sync_due.is_none());
}

#[test]
fn periodic_pull_preserves_pending_edits_and_reschedules_after_completion_or_failure() {
    for result in [Ok(Vec::new()), Err("offline".into())] {
        let mut app = scheduled_workspace();
        let before = Instant::now();
        app.restore_account(saved_profile(7)).unwrap();
        assert!(app.periodic_sync_due.unwrap() >= before + PERIODIC_SYNC_INTERVAL);
        app.auto_sync = false;
        app.library.add(&entry(1));
        assert_eq!(app.pending(), 1);
        app.periodic_sync_due = Some(Instant::now() - Duration::from_secs(1));
        let ctx = egui::Context::default();
        app.poll(&ctx);
        assert!(app.account_busy);
        assert_eq!(app.sync_progress, (0, 0));
        app.poll(&ctx);
        assert_eq!(app.runtime.metrics().num_alive_tasks(), 1);
        // The current-thread runtime never drives the mock-token request.
        app.account_task.take().unwrap().abort();
        let before = Instant::now();
        app.accept(Message::Synced {
            epoch: app.epoch,
            result,
        });
        assert!(!app.account_busy);
        assert_eq!(app.pending(), 1);
        assert!(app.periodic_sync_due.unwrap() >= before + PERIODIC_SYNC_INTERVAL);
        assert!(app.sync_due.is_none());
        app.disconnect();
        assert!(app.periodic_sync_due.is_none());
    }
}

#[test]
fn periodic_modes_and_runtime_switches_preserve_other_requests() {
    let mut app = scheduled_workspace();
    app.restore_account(saved_profile(7)).unwrap();
    app.auto_sync = false;
    app.library.add(&entry(1));
    let ctx = egui::Context::default();

    app.set_periodic_action(PeriodicAction::Nothing);
    assert!(app.periodic_sync_due.is_none());
    app.poll(&ctx);
    assert!(!app.account_busy);

    app.set_periodic_action(PeriodicAction::Sync);
    app.periodic_sync_due = Some(Instant::now() - Duration::from_secs(1));
    app.poll(&ctx);
    assert!(app.account_busy);
    assert_eq!(app.sync_progress, (0, 1));
    app.account_task.take().unwrap().abort();
    app.sync_requested = Some(true);
    app.sync_due = Some(Instant::now());
    app.set_periodic_action(PeriodicAction::Nothing);
    app.accept(Message::Synced {
        epoch: app.epoch,
        result: Ok(Vec::new()),
    });
    assert!(app.periodic_sync_due.is_none());
    assert_eq!(app.sync_requested, Some(true));
    assert!(app.sync_due.is_some());
    assert_eq!(app.pending(), 1);
    app.set_periodic_action(PeriodicAction::Pull);
    assert!(app.periodic_sync_due.is_some());
    app.disconnect();
    assert!(app.periodic_sync_due.is_none());
}

#[test]
fn periodic_mode_merges_late_settings_and_cancels_cooldown_work() {
    let mut app = scheduled_workspace();
    app.restore_account(saved_profile(7)).unwrap();
    app.set_periodic_action(PeriodicAction::Sync);
    app.accept(Message::SettingsLoaded(Ok(Some(Settings {
        periodic_action: PeriodicAction::Nothing,
        ..Default::default()
    }))));
    assert_eq!(app.periodic_action(), PeriodicAction::Sync);
    app.sync_not_before = Some(Instant::now() + Duration::from_secs(30));
    app.periodic_sync_due = Some(Instant::now() - Duration::from_secs(1));
    app.poll(&egui::Context::default());
    app.set_periodic_action(PeriodicAction::Nothing);
    assert!(app.periodic_sync_due.is_none());
    assert!(app.sync_requested.is_none());
    app.disconnect();
}

#[test]
fn periodic_sync_obeys_cooldown_and_does_not_overlap_an_active_sync() {
    let mut app = scheduled_workspace();
    app.restore_account(saved_profile(7)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    app.sync_not_before = Some(deadline);
    app.periodic_sync_due = Some(Instant::now() - Duration::from_secs(1));
    let ctx = egui::Context::default();
    app.poll(&ctx);
    assert!(!app.account_busy);
    assert!(app.account_task.is_none());
    assert_eq!(app.periodic_sync_due, Some(deadline));
    assert_eq!(app.sync_due, None);
    assert_eq!(app.sync_requested, None);
    app.account_busy = true;
    app.periodic_sync_due = Some(Instant::now() - Duration::from_secs(1));
    app.poll(&ctx);
    assert!(app.account_task.is_none());
    assert_eq!(app.sync_due, None);
    app.disconnect();
    assert!(app.periodic_sync_due.is_none());
}

#[test]
fn scheduled_sync_notification_is_deduplicated_until_the_queue_is_cleared() {
    let mut app = workspace();
    let due = Instant::now() + Duration::from_secs(3);
    app.schedule_sync(due);
    app.schedule_sync(due + Duration::from_secs(10));
    assert_eq!(app.notification_unread_count(), 1);
    app.sync_due = None;
    app.schedule_sync(due);
    assert_eq!(app.notification_unread_count(), 2);
}

#[test]
fn repeated_sync_requests_coalesce_without_bypassing_cooldown() {
    let mut app = workspace();
    app.ready = true;
    app.restore_account(saved_profile(7)).unwrap();
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(30);
    app.sync_not_before = Some(deadline);
    for push in [false, false, true, false, true] {
        app.sync(&ctx, push);
        assert!(!app.account_busy);
        assert!(app.account_task.is_none());
        assert_eq!(app.sync_due, Some(deadline));
        assert_eq!(
            app.notification_unread_count(),
            1,
            "rescheduling must not duplicate notifications"
        );
    }
    assert_eq!(
        app.sync_requested,
        Some(true),
        "A pull must not downgrade a queued upload"
    );
    app.poll(&ctx);
    assert!(app.account_task.is_none());
    assert_eq!(app.sync_requested, Some(true));
    app.disconnect();
    assert!(app.sync_due.is_none());
    assert!(app.sync_not_before.is_none());
    assert!(app.sync_requested.is_none());
}

#[test]
fn combined_sync_merges_anime_and_manga_without_overwriting_pending_or_excluded_progress() {
    let mut app = scheduled_workspace();
    let manga = |id| AnimePage {
        id,
        media_type: Some(zanui::backend::cache::MediaKind::Manga),
        title: format!("Manga {id}"),
        chapters: Some(80),
        volumes: Some(10),
        ..Default::default()
    };
    for id in [2, 3] {
        let local = app.library.add(&manga(id));
        local.status = ListStatus::Watching;
        local.progress = 24;
        local.volume_progress = 3;
        local.last_watched_at = Some(42);
        if id == 3 {
            local.sync_fields = SyncFields::NONE;
            local.set_sync_disabled(true);
        } else {
            local.sync_fields |= SyncFields::PROGRESS | SyncFields::VOLUME_PROGRESS;
        }
    }
    let before = app.library.clone();
    let mut remote = vec![Entry::from_page(&entry(1))];
    for id in 2..=4 {
        let mut incoming = Entry::from_page(&manga(id));
        incoming.status = ListStatus::Watching;
        incoming.progress = 40;
        incoming.volume_progress = 5;
        remote.push(incoming);
    }
    app.account_busy = true;
    app.accept(Message::Synced {
        epoch: app.epoch,
        result: Ok(remote),
    });
    assert!(!app.account_busy);
    assert!(!app.library.entry(1).unwrap().is_manga());
    let imported = app.library.entry(4).unwrap();
    assert!(imported.is_manga());
    assert_eq!(imported.progress_total(), Some(80));
    assert_eq!(imported.progress, 40);
    assert_eq!(imported.volume_progress, 5);
    for id in [2, 3] {
        assert_eq!(
            serde_json::to_value(app.library.entry(id)).unwrap(),
            serde_json::to_value(before.entry(id)).unwrap()
        );
    }
    assert_eq!(app.pending(), 1);
    assert!(app.account_error.is_none());
}

#[test]
fn pull_with_removed_captures_snapshot_and_preserves_pending_edits() {
    let mut app = scheduled_workspace();
    app.restore_account(saved_profile(7)).unwrap();
    for id in 1..=4 {
        app.library.add(&entry(id));
    }
    let local = app.library.entry_mut(4).unwrap();
    local.progress = 5;
    local.mark_dirty(SyncFields::PROGRESS);
    let pending = local.clone();
    app.remove_local(1);
    app.remove_local(2);
    let snapshot = app.library.removed.clone();
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(30);
    app.sync_not_before = Some(deadline);
    app.sync_with_removed(&ctx, false);
    assert_eq!(app.restore_requested, Some(snapshot.clone()));
    assert_eq!(app.sync_requested, Some(false));
    assert_eq!(app.sync_due, Some(deadline));
    assert!(!app.account_busy);
    app.add_direct(&entry(2), false);
    app.remove_local(2);
    app.remove_local(3);
    app.sync_not_before = None;
    app.sync_due = Some(Instant::now());
    app.poll(&ctx);
    assert_eq!(app.restore_in_flight, snapshot);
    assert_eq!(app.sync_progress, (0, 0), "Pull must not queue uploads");
    app.account_task.take().unwrap().abort();
    app.accept(Message::Synced {
        epoch: app.epoch,
        result: Ok((1..=4).map(|id| Entry::from_page(&entry(id))).collect()),
    });
    assert!(app.library.entry(1).is_some());
    for id in [2, 3] {
        assert!(app.library.is_removed(id));
        assert!(app.library.entry(id).is_none());
    }
    let local = app.library.entry(4).unwrap();
    assert_eq!(local.progress, pending.progress);
    assert_eq!(local.revision, pending.revision);
    assert!(local.pending_sync());
    assert!(app.restore_in_flight.is_empty());
    assert!(app.restore_requested.is_none());
}

#[test]
fn restore_actions_require_ready_authenticated_account_and_preserve_queued_push() {
    for push in [false, true] {
        let mut app = scheduled_workspace();
        let ctx = egui::Context::default();
        app.sync_with_removed(&ctx, push);
        assert!(app.restore_requested.is_none());
        app.restore_account(saved_profile(7)).unwrap();
        app.ready = false;
        app.sync_with_removed(&ctx, push);
        assert!(app.restore_requested.is_none());
        assert!(app.account_task.is_none());
        app.ready = true;
        let viewer = app.viewer.take();
        app.sync_with_removed(&ctx, push);
        assert!(app.restore_requested.is_none());
        app.viewer = viewer;
        app.account_busy = true;
        app.sync_requested = Some(true);
        app.sync_with_removed(&ctx, push);
        assert_eq!(app.sync_requested, Some(true));
        assert!(app.restore_requested.is_some());
        assert!(app.account_task.is_none());
    }
}

#[test]
fn sync_completion_and_failure_delay_subsequent_automatic_edits() {
    for result in [Ok(Vec::new()), Err("Network unavailable".into())] {
        let mut app = workspace();
        app.ready = true;
        app.restore_account(saved_profile(7)).unwrap();
        app.auto_sync = true;
        app.library.add(&entry(1));
        let before = Instant::now();
        app.accept(Message::Synced {
            epoch: app.epoch,
            result,
        });
        let deadline = app.sync_not_before.unwrap();
        assert!(deadline >= before + Duration::from_secs(3));
        for _ in 0..5 {
            app.changed();
            assert!(app.sync_due.is_some_and(|due| due >= deadline));
        }
        assert!(app.account_task.is_none());
    }
}

#[test]
fn sync_removals_win_in_flight_and_explicit_restore_is_one_shot() {
    let mut app = scheduled_workspace();
    app.restore_account(saved_profile(7)).unwrap();
    let ctx = egui::Context::default();
    app.library.add(&entry(1));
    app.sync(&ctx, false);
    app.remove_local(1);
    app.account_task.take().unwrap().abort();
    app.accept(Message::Synced {
        epoch: app.epoch,
        result: Ok(vec![Entry::from_page(&entry(1))]),
    });
    assert!(app.library.is_removed(1));
    assert!(app.library.entry(1).is_none());

    // The restore snapshot is captured at the click, not after the cooldown.
    app.sync_with_removed(&ctx, true);
    assert!(!app.account_busy);
    assert!(app.restore_requested.is_some());
    app.add_direct(&entry(1), false);
    app.remove_local(1);
    app.library.add(&entry(2));
    app.remove_local(2);
    app.sync_not_before = None;
    app.sync_due = Some(Instant::now());
    app.poll(&ctx);
    app.account_task.take().unwrap().abort();
    app.accept(Message::Synced {
        epoch: app.epoch,
        result: Ok(vec![
            Entry::from_page(&entry(1)),
            Entry::from_page(&entry(2)),
        ]),
    });
    assert!(app.library.is_removed(1));
    assert!(app.library.is_removed(2));
    assert!(app.restore_in_flight.is_empty());
    assert!(app.restore_requested.is_none());

    app.sync_not_before = None;
    app.sync_with_removed(&ctx, true);
    app.account_task.take().unwrap().abort();
    app.accept(Message::Synced {
        epoch: app.epoch,
        result: Ok(vec![Entry::from_page(&entry(1))]),
    });
    assert!(app.library.entry(1).is_some());
    assert!(!app.library.is_removed(1));
    assert!(app.library.is_removed(2));
    app.sync_not_before = None;
    app.sync(&ctx, false);
    assert!(app.restore_in_flight.is_empty());
    app.account_task.take().unwrap().abort();
    app.accept(Message::Synced {
        epoch: app.epoch,
        result: Ok(vec![Entry::from_page(&entry(2))]),
    });
    assert!(app.library.is_removed(2));
}

#[test]
fn explicit_restore_failure_and_signout_keep_removals_and_account_isolation() {
    let mut app = scheduled_workspace();
    app.restore_account(saved_profile(7)).unwrap();
    app.library.add(&entry(1));
    app.remove_local(1);
    let ctx = egui::Context::default();
    app.sync_with_removed(&ctx, true);
    app.account_task.take().unwrap().abort();
    app.accept(Message::Synced {
        epoch: app.epoch,
        result: Err("offline".into()),
    });
    assert!(app.library.is_removed(1));
    assert!(app.restore_in_flight.is_empty());
    app.sync_with_removed(&ctx, true);
    assert!(app.restore_requested.is_some());
    let old_epoch = app.epoch;
    app.disconnect();
    assert!(app.restore_requested.is_none());
    assert!(app.restore_in_flight.is_empty());
    app.accept(Message::Synced {
        epoch: old_epoch,
        result: Ok(vec![Entry::from_page(&entry(1))]),
    });
    assert!(app.library.is_removed(1));
    assert!(app.restore_account(saved_profile(8)).is_err());
    assert_eq!(app.library.owner_id, Some(7));
}

#[test]
fn compact_sync_menu_exposes_one_shot_restore() {
    let mut app = scheduled_workspace();
    app.restore_account(saved_profile(7)).unwrap();
    app.library.add(&entry(1));
    app.remove_local(1);
    let settings = app.current_settings();
    let ctx = egui::Context::default();
    let render = |app: &mut Workspace, events| {
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(400.0, 250.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        ui.horizontal(|ui| app.sync_bar(ui));
                    });
                })
            },
        )
    };
    let click = |app: &mut Workspace, label: &str| {
        let output = render(app, vec![]);
        let pointer = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing sync control: {label}"));
        for pressed in [true, false] {
            render(
                app,
                vec![
                    egui::Event::PointerMoved(pointer),
                    egui::Event::PointerButton {
                        pos: pointer,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    };
    click(&mut app, "▾");
    click(&mut app, "Sync with Removed");
    assert!(app.account_busy);
    assert_eq!(app.restore_in_flight, app.library.removed);
    assert_eq!(app.current_settings(), settings);
    app.disconnect();
}

#[test]
fn signed_out_account_cards_align_at_desktop_width() {
    fn rects(shape: &egui::Shape, out: &mut Vec<egui::Rect>) {
        match shape {
            egui::Shape::Rect(rect) if rect.fill == crate::frontend::SURFACE() => {
                out.push(rect.rect)
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    rects(shape, out);
                }
            }
            _ => {}
        }
    }
    let mut app = scheduled_workspace();
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let mut images = Images::new(app.runtime.clone());
    images.set_paused(true);
    let output = crate::frontend::tests::run_pass(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(1100.0, 1800.0),
            )),
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| app.account(ui, &mut images));
            });
        },
    );
    let mut panels = Vec::new();
    for shape in &output.shapes {
        rects(&shape.shape, &mut panels);
    }
    let center = |label: &str| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap()
    };
    let find_panel = |pos| {
        panels
            .iter()
            .filter(|rect| rect.contains(pos))
            .min_by(|a, b| a.area().total_cmp(&b.area()))
            .unwrap()
    };
    let connect = find_panel(center("Connect to AniList"));
    let help = find_panel(center("How sign-in works"));
    assert!(
        (connect.bottom() - help.bottom()).abs() <= 2.0,
        "Cards should align: {connect:?} {help:?}"
    );
}

#[test]
fn account_sync_and_help_cards_align_at_desktop_width() {
    fn rects(shape: &egui::Shape, result: &mut Vec<egui::Rect>) {
        match shape {
            egui::Shape::Rect(rect) if rect.fill == crate::frontend::SURFACE() => {
                result.push(rect.rect)
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    rects(shape, result);
                }
            }
            _ => {}
        }
    }
    let mut app = scheduled_workspace();
    app.restore_account(saved_profile(7)).unwrap();
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let mut images = Images::new(app.runtime.clone());
    images.set_paused(true);
    let output = crate::frontend::tests::run_pass(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(1100.0, 1800.0),
            )),
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| app.account(ui, &mut images));
            });
        },
    );
    let mut panels = Vec::new();
    for shape in &output.shapes {
        rects(&shape.shape, &mut panels);
    }
    let text_center = |label: &str| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap()
    };
    let sync = text_center("List synchronization");
    let help = text_center("How sync works");
    let sync_panel = panels
        .iter()
        .filter(|rect| rect.contains(sync))
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("Missing sync panel");
    let help_panel = panels
        .iter()
        .filter(|rect| rect.contains(help))
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("Missing help panel");
    assert!(
        (sync_panel.bottom() - help_panel.bottom()).abs() <= 2.0,
        "Sync and help cards should align: {sync_panel:?} {help_panel:?}"
    );
}

#[test]
fn account_profile_banner_and_storage_indicator_fit_and_show_actual_state() {
    let mut app = scheduled_workspace();
    app.restore_account(saved_profile(7)).unwrap();
    app.viewer.as_mut().unwrap().banner = "https://example.invalid/banner.jpg".into();
    let ctx = egui::Context::default();
    let mut images = Images::new(app.runtime.clone());
    images.set_paused(true);
    for (pending, remembered, expected) in [
        (true, false, "Saving"),
        (false, true, "Remembered on this device"),
        (false, false, "Storage unavailable"),
    ] {
        app.account_storage_pending = pending;
        app.account_remembered = remembered;
        for width in [320.0, 1100.0] {
            let output = crate::frontend::tests::run_pass(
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
                            app.account(ui, &mut images);
                            assert!(
                                ui.min_rect().right() <= right + 1.0,
                                "Account overflow at {width}px"
                            );
                        });
                    });
                },
            );
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == expected)), "Missing storage state: {expected}; width={width}");
        }
    }
}

#[test]
fn signed_out_account_authorizes_in_browser_without_connecting() {
    let mut app = scheduled_workspace();
    let ctx = egui::Context::default();
    let mut images = Images::new(app.runtime.clone());
    images.set_paused(true);
    let mut render = |events| {
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(1100.0, 1600.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |ui| app.account(ui, &mut images));
                });
            },
        )
    };
    let output = render(vec![]);
    let pointer = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == "Authorize in browser ↗" => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("Missing browser authorization button");
    render(vec![
        egui::Event::PointerMoved(pointer),
        egui::Event::PointerButton {
            pos: pointer,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    let output = render(vec![egui::Event::PointerButton {
        pos: pointer,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    assert!(output.platform_output.commands.iter().any(|command| matches!(command, egui::OutputCommand::OpenUrl(url) if url.url == "https://anilist.co/api/v2/oauth/authorize?client_id=54801&response_type=token")));
    assert_eq!(app.client_id, "54801");
    assert!(!app.account_busy);
    assert!(app.client.is_none());
}

#[test]
fn library_sync_menu_restore_buttons_dispatch_sync_and_pull() {
    for (label, push) in [("Sync with Removed", true), ("Pull with Removed", false)] {
        let mut app = scheduled_workspace();
        app.restore_account(saved_profile(7)).unwrap();
        app.library.add(&entry(1));
        app.library.add(&entry(2));
        app.remove_local(1);
        let ctx = egui::Context::default();
        ctx.style_mut_of(egui::Theme::Dark, |style| style.animation_time = 0.0);
        ctx.style_mut_of(egui::Theme::Light, |style| style.animation_time = 0.0);
        let render = |app: &mut Workspace, events| {
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(900.0, 1600.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        egui::CentralPanel::default().show(ui, |ui| app.sync_bar(ui));
                    })
                },
            )
        };
        let output = render(&mut app, vec![]);
        let expand = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == "▾" => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("Missing sync menu");
        for pressed in [true, false] {
            render(
                &mut app,
                vec![
                    egui::Event::PointerMoved(expand),
                    egui::Event::PointerButton {
                        pos: expand,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        let output = render(&mut app, vec![]);
        let pointer = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing sync menu control: {label}"));
        for pressed in [true, false] {
            render(
                &mut app,
                vec![
                    egui::Event::PointerMoved(pointer),
                    egui::Event::PointerButton {
                        pos: pointer,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        assert!(app.account_busy, "{label} must start a request");
        assert_eq!(app.restore_in_flight, app.library.removed);
        assert_eq!(app.sync_progress.1, usize::from(push));
        app.disconnect();
    }
}

#[test]
fn explicit_restore_does_not_undo_removals_while_in_flight() {
    let mut app = scheduled_workspace();
    app.restore_account(saved_profile(7)).unwrap();
    for id in [1, 2, 3] {
        app.library.add(&entry(id));
    }
    app.remove_local(1);
    app.remove_local(2);
    let ctx = egui::Context::default();
    app.sync_with_removed(&ctx, true);
    app.add_direct(&entry(2), false);
    app.remove_local(2);
    app.remove_local(3);
    app.account_task.take().unwrap().abort();
    app.accept(Message::Synced {
        epoch: app.epoch,
        result: Ok((1..=3).map(|id| Entry::from_page(&entry(id))).collect()),
    });
    assert!(app.library.entry(1).is_some());
    for id in [2, 3] {
        assert!(app.library.entry(id).is_none());
        assert!(app.library.is_removed(id));
    }
}

#[test]
fn removal_writer_drains_on_signout_and_restart() {
    let directory = TestDirectory::new();
    let mut app = boot_with_account(&directory.0);
    verified_sign_in(&mut app, saved_profile(7));
    app.add_direct(&entry(1), false);
    app.remove_local(1);
    let stamps = app.library.removed.clone();
    app.disconnect();
    drop(app);
    let mut restarted = boot_with_account(&directory.0);
    assert_eq!(restarted.library.removed, stamps);
    assert_eq!(restarted.library.owner_id, Some(7));
    assert!(restarted.viewer.is_none());
    restarted
        .library
        .merge_remote(vec![Entry::from_page(&entry(1))]);
    assert!(restarted.library.entry(1).is_none());
    assert!(restarted.restore_account(saved_profile(8)).is_err());
}

#[test]
fn backup_removals_merge_without_overriding_local_decisions() {
    let mut app = scheduled_workspace();
    app.library.bind_owner(7).unwrap();
    app.library.add(&entry(1));
    app.remove_local(1);
    app.library.add(&entry(2));
    let mut backup = Library::default();
    backup.bind_owner(7).unwrap();
    backup.add(&entry(1));
    for id in [2, 3] {
        backup.add(&entry(id));
        backup.remove(id as u32);
    }
    let directory = TestDirectory::new();
    let path = directory.0.join("removed-backup.json");
    write_backup(&path, &backup).unwrap();
    assert_eq!(app.merge_import(read_backup(&path).unwrap()).unwrap(), 0);
    assert!(app.library.is_removed(1));
    assert!(app.library.entry(2).is_some());
    assert!(!app.library.is_removed(2));
    assert!(app.library.is_removed(3));
    app.library.to_json().unwrap();
    backup.owner_id = Some(8);
    assert!(app.merge_import(backup).is_err());
}

#[test]
fn redirect_tokens_are_decoded_and_missing_fragments_rejected() {
    assert_eq!(
        access_token("https://example.test/callback#access_token=abc%2Bdef&token_type=Bearer")
            .unwrap(),
        "abc+def"
    );
    assert_eq!(access_token(" Bearer abc ").unwrap(), "Bearer abc");
    assert!(access_token("https://example.test/?access_token=abc").is_err());
    assert!(access_token("").is_err());
}

#[test]
fn logout_invalidates_old_login_and_upload_messages() {
    let mut app = workspace();
    app.ready = true;
    let revision = app.library.add(&entry(1)).revision;
    app.disconnect();
    app.accept(Message::Uploaded {
        epoch: 0,
        id: 1,
        revision,
    });
    assert!(app.library.entry(1).unwrap().is_dirty());
    app.accept(Message::Synced {
        epoch: 0,
        result: Ok(Vec::new()),
    });
    assert!(app.library.last_synced.is_none());
}

#[test]
fn upload_acknowledgement_does_not_clear_newer_local_edit() {
    let mut app = workspace();
    app.ready = true;
    let old = app.library.add(&entry(1)).revision;
    app.library
        .entry_mut(1)
        .unwrap()
        .mark_dirty(SyncFields::PROGRESS);
    app.accept(Message::Uploaded {
        epoch: 0,
        id: 1,
        revision: old,
    });
    assert_eq!(
        app.library.entry(1).unwrap().sync_fields,
        SyncFields::STATUS | SyncFields::PROGRESS
    );
}

#[test]
fn imports_are_non_destructive_and_reject_cross_account_data() {
    let mut app = workspace();
    app.library.bind_owner(4).unwrap();
    app.library.add(&entry(1)).progress = 4;
    let mut backup = Library::default();
    backup.bind_owner(5).unwrap();
    backup.add(&entry(2));
    assert!(app.merge_import(backup.clone()).is_err());
    assert_eq!(app.library.entries.len(), 1);
    backup.owner_id = Some(4);
    backup.add(&entry(1)).progress = 9;
    assert_eq!(app.merge_import(backup).unwrap(), 1);
    assert_eq!(app.library.entry(1).unwrap().progress, 4);
    assert!(app.library.entry(2).unwrap().is_dirty());
}

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("zanui-workspace-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn saved_profile(id: u32) -> SavedAccount {
    SavedAccount {
        access_token: "test-access-token".into(),
        client_id: "12345".into(),
        viewer: Viewer {
            id,
            name: "Test profile".into(),
            avatar: String::new(),
            banner: String::new(),
            site_url: "https://anilist.co/user/test".into(),
            anime_count: 42,
            episodes_watched: 120,
            minutes_watched: 2880,
            mean_score: 80.0,
        },
    }
}

fn boot_with_account(directory: &std::path::Path) -> Workspace {
    boot_with_account_store(directory, account_store)
}

fn boot_with_account_store(
    directory: &std::path::Path,
    credentials: impl FnOnce(PathBuf) -> AccountStore + Send + 'static,
) -> Workspace {
    let store = LibraryStore::at(directory.join("library.rkyv"));
    let mut app = Workspace::new(Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    ));
    app.initialize_with_credentials(&egui::Context::default(), move || Ok(store), credentials);
    for _ in 0..3 {
        app.accept(app.receiver.recv_timeout(Duration::from_secs(2)).unwrap());
    }
    while app.settings_pending {
        app.accept(app.receiver.recv_timeout(Duration::from_secs(2)).unwrap());
    }
    app
}

#[test]
fn restored_profile_refresh_starts_in_poll_without_scheduling_sync() {
    let mut app = scheduled_workspace();
    app.restore_account(saved_profile(7)).unwrap();
    assert!(app.profile_refresh_pending);
    assert!(app.profile_refresh_available());
    app.poll(&egui::Context::default());
    assert!(app.profile_refresh_busy());
    assert!(!app.profile_refresh_available());
    assert!(!app.profile_refresh_pending);
    assert!(app.sync_due.is_none());
    assert!(app.sync_requested.is_none());
    app.disconnect();
    assert!(!app.profile_refresh_busy());
}

#[test]
fn profile_refresh_validates_owner_and_epoch_and_preserves_stale_profile_on_error() {
    let mut app = scheduled_workspace();
    app.restore_account(saved_profile(7)).unwrap();
    app.profile_refresh_pending = false;
    app.profile_busy = true;
    let epoch = app.epoch;
    let mut updated = saved_profile(7).viewer;
    updated.name = "Updated".into();
    app.accept(Message::ProfileRefreshed {
        epoch: epoch + 1,
        owner: 7,
        result: Ok(updated.clone()),
    });
    assert!(app.profile_busy);
    assert_eq!(app.viewer.as_ref().unwrap().name, "Test profile");
    app.accept(Message::ProfileRefreshed {
        epoch,
        owner: 7,
        result: Ok(saved_profile(8).viewer),
    });
    assert!(!app.profile_busy);
    assert!(app.account_needs_verification);
    assert!(app.account_error.is_some());
    assert_eq!(app.viewer.as_ref().unwrap().name, "Test profile");
    app.profile_busy = true;
    app.accept(Message::ProfileRefreshed {
        epoch,
        owner: 7,
        result: Err("Request timed out".into()),
    });
    assert_eq!(app.viewer.as_ref().unwrap().name, "Test profile");
    assert!(app.account_needs_verification);
    app.profile_busy = true;
    app.accept(Message::ProfileRefreshed {
        epoch,
        owner: 7,
        result: Ok(updated),
    });
    assert_eq!(app.viewer.as_ref().unwrap().name, "Updated");
    assert!(!app.account_needs_verification);
    assert!(app.account_error.is_none());
    assert!(app.sync_due.is_none());
    assert!(!app.account_storage_pending);
}

fn verified_sign_in(app: &mut Workspace, profile: SavedAccount) {
    app.client_id = profile.client_id;
    app.accept(Message::Connected {
        epoch: app.epoch,
        result: Ok((
            AccountClient::new(&profile.access_token).unwrap(),
            profile.viewer,
            profile.access_token,
        )),
    });
}

#[test]
fn welcome_choice_is_saved_and_not_shown_after_restart() {
    let directory = TestDirectory::new();
    let mut app = boot_with_account(&directory.0);
    assert!(app.needs_welcome());
    assert!(!app.startup_loading());
    app.enable_hentai = true;
    app.title_language = TitleLanguage::English;
    app.finish_welcome();
    assert!(!app.needs_welcome());
    assert!(app.client.is_none());
    assert!(app.account_task.is_none());
    assert!(app.sync_due.is_none());
    drop(app);
    let saved = SettingsStore::at(directory.0.join("settings.rkyv"))
        .load()
        .unwrap();
    assert!(saved.onboarding_complete);
    assert!(saved.enable_hentai);
    assert_eq!(saved.title_language, TitleLanguage::English);
    let restored = boot_with_account(&directory.0);
    assert!(!restored.needs_welcome());
    assert!(restored.enable_hentai);
    assert_eq!(restored.title_language, TitleLanguage::English);
    assert!(restored.client.is_none());
}

#[test]
fn welcome_sign_in_stays_in_setup_until_user_continues() {
    let directory = TestDirectory::new();
    let mut app = boot_with_account(&directory.0);
    assert!(app.needs_welcome());
    verified_sign_in(&mut app, saved_profile(7));
    assert!(app.viewer.is_some());
    assert!(
        app.needs_welcome(),
        "successful sign-in must not skip preference setup"
    );
    let ctx = egui::Context::default();
    let output = crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
        ctx.root_ui(|ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                app.welcome_sign_in(ui);
                app.welcome_finish_button(ui);
            })
        });
    });
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Text(text) if text.galley.job.text == "Continue to ZanUI")));
    app.finish_welcome();
    assert!(!app.needs_welcome());
}

#[test]
fn motion_preference_updates_context_and_survives_theme_changes() {
    use zanui::backend::settings::MotionPreference;
    let mut app = scheduled_workspace();
    let ctx = egui::Context::default();
    app.motion = MotionPreference::Reduced;
    app.apply_motion(&ctx);
    assert!(crate::frontend::widgets::reduced_motion(&ctx));
    assert_eq!(ctx.global_style().animation_time, 0.0);
    app.apply_theme(&ctx);
    assert_eq!(ctx.global_style().animation_time, 0.0);
    app.motion = MotionPreference::Full;
    app.apply_motion(&ctx);
    assert!(!crate::frontend::widgets::reduced_motion(&ctx));
    assert_eq!(ctx.global_style().animation_time, 0.16);
}

#[test]
fn settings_without_onboarding_flag_keep_welcome_and_saved_preferences() {
    let directory = TestDirectory::new();
    SettingsStore::at(directory.0.join("settings.rkyv"))
        .save(&Settings {
            interface_scale: 1.25,
            ..Default::default()
        })
        .unwrap();
    let app = boot_with_account(&directory.0);
    assert!(app.needs_welcome());
    assert_eq!(app.scale, 1.25);
}

#[test]
fn settings_survive_restart_and_sign_out_without_starting_sync() {
    let directory = TestDirectory::new();
    let mut app = boot_with_account(&directory.0);
    verified_sign_in(&mut app, saved_profile(7));
    app.accept(Message::CacheLimitChanged {
        gib: 8050.0 / 1024.0,
        result: Ok(()),
    });
    app.scale = 1.25;
    app.ui_language = UiLanguage::Japanese;
    app.title_language = TitleLanguage::English;
    app.motion = zanui::backend::settings::MotionPreference::Reduced;
    app.default_add_mode = zanui::backend::settings::DefaultAddMode::WithoutSync;
    app.show_frame_times = true;
    app.glass_home_page = true;
    app.use_spotlight_banner_for_home_background = true;
    app.show_glass_background_accent_tint = false;
    app.custom_theme = true;
    app.theme_palette.accent = [180, 140, 255, 255];
    app.favorite_studios.insert(2);
    app.favorite_characters.insert(42);
    let preset = zanui::backend::settings::DiscoverPreset {
        name: "Fantasy manga".into(),
        manga: true,
        genre: "Fantasy".into(),
        ..Default::default()
    };
    app.discover_presets.push(preset.clone());
    app.continue_watching_sort = ContinueWatchingSort::Trending;
    app.enable_hentai = true;
    app.auto_sync = true;
    app.backup_path = "/tmp/zanui-backup.json".into();
    app.persist_settings_if_changed();
    app.disconnect();
    assert!(app.auto_sync);
    drop(app);
    let store = SettingsStore::at(directory.0.join("settings.rkyv"));
    let saved = store.load().unwrap();
    assert_eq!(saved.cache_size_gib, 8050.0 / 1024.0);
    assert_eq!(
        saved.motion,
        zanui::backend::settings::MotionPreference::Reduced
    );
    assert_eq!(
        saved.default_add_mode,
        zanui::backend::settings::DefaultAddMode::WithoutSync
    );
    assert_eq!(saved.interface_scale, 1.25);
    assert_eq!(saved.ui_language, UiLanguage::Japanese);
    assert_eq!(saved.title_language, TitleLanguage::English);
    assert!(saved.show_frame_times);
    assert!(saved.glass_home_page);
    assert!(saved.use_spotlight_banner_for_home_background);
    assert!(!saved.show_glass_background_accent_tint);
    assert!(saved.custom_theme);
    assert_eq!(saved.theme_palette.accent, [180, 140, 255, 255]);
    assert!(saved.favorite_studios.contains(&2));
    assert!(saved.favorite_characters.contains(&42));
    assert_eq!(
        saved.discover_presets.as_slice(),
        std::slice::from_ref(&preset)
    );
    assert_eq!(saved.continue_watching_sort, ContinueWatchingSort::Trending);
    assert!(saved.enable_hentai && saved.sync_after_edits);
    assert_eq!(saved.anilist_client_id, "12345");
    let bytes = std::fs::read(store.path()).unwrap();
    assert!(
        !bytes
            .windows(b"test-access-token".len())
            .any(|part| part == b"test-access-token")
    );
    let restored = boot_with_account(&directory.0);
    assert_eq!(restored.ui_language, UiLanguage::Japanese);
    assert_eq!(
        restored.motion,
        zanui::backend::settings::MotionPreference::Reduced
    );
    assert_eq!(
        restored.default_add_mode,
        zanui::backend::settings::DefaultAddMode::WithoutSync
    );
    assert_eq!(restored.cache_size_gib, 8050.0 / 1024.0);
    assert_eq!(restored.cache_size_draft_gib, 8050.0 / 1024.0);
    assert_eq!(restored.scale, 1.25);
    assert_eq!(restored.title_language, TitleLanguage::English);
    assert!(restored.show_frame_times);
    assert!(restored.glass_home_page);
    assert!(restored.use_spotlight_banner_for_home_background);
    assert!(!restored.show_glass_background_accent_tint);
    assert!(restored.custom_theme);
    assert_eq!(restored.theme_palette.accent, [180, 140, 255, 255]);
    assert!(restored.favorite_studios.contains(&2));
    assert!(restored.favorite_characters.contains(&42));
    assert_eq!(restored.discover_presets, vec![preset]);
    assert_eq!(
        restored.continue_watching_sort,
        ContinueWatchingSort::Trending
    );
    assert!(restored.enable_hentai && restored.auto_sync);
    assert_eq!(restored.backup_path, "/tmp/zanui-backup.json");
    assert!(restored.sync_due.is_none());
    assert!(restored.account_task.is_none());
    assert!(restored.client.is_none());
    assert_eq!(restored.runtime.metrics().num_alive_tasks(), 0);
}

#[test]
fn filter_presets_use_separate_archives_and_survive_restart() {
    use zanui::backend::settings::{DiscoverPreset, SearchPreset};

    let directory = TestDirectory::new();
    let path = directory.0.join("settings.rkyv");
    let discover_path = directory.0.join("discover-presets.rkyv");
    let search_path = directory.0.join("search-presets.rkyv");
    let discover = DiscoverPreset {
        name: "Fantasy manga".into(),
        manga: true,
        genre: "Fantasy".into(),
        ..Default::default()
    };
    let search = SearchPreset {
        name: "Shortlist".into(),
        minimum_score: 80,
        ..Default::default()
    };
    let settings = Settings {
        discover_presets: vec![discover.clone()],
        search_presets: vec![search.clone()],
        interface_scale: 1.25,
        ..Default::default()
    };
    SettingsStore::at(path.clone()).save(&settings).unwrap();
    let mut app = boot_with_account(&directory.0);
    assert_eq!(
        app.discover_presets.as_slice(),
        std::slice::from_ref(&discover)
    );
    assert_eq!(app.search_presets.as_slice(), std::slice::from_ref(&search));
    assert_eq!(app.scale, 1.25);
    let main = std::fs::read(&path).unwrap();
    assert!(discover_path.is_file());
    assert!(search_path.is_file());
    app.discover_presets.clear();
    app.persist_settings_if_changed();
    drop(app);
    assert_eq!(std::fs::read(&path).unwrap(), main);
    let app = boot_with_account(&directory.0);
    assert!(app.discover_presets.is_empty());
    assert_eq!(app.search_presets, vec![search]);
}

#[test]
fn save_keeps_existing_files_when_a_preset_archive_is_invalid() {
    let directory = TestDirectory::new();
    let path = directory.0.join("settings.rkyv");
    let search_path = directory.0.join("search-presets.rkyv");
    let store = SettingsStore::at(path.clone());
    store.save(&Settings::default()).unwrap();
    let previous = std::fs::read(&path).unwrap();
    std::fs::write(&search_path, b"invalid archive").unwrap();
    assert!(
        store
            .load_existing()
            .unwrap_err()
            .contains("search-presets.rkyv")
    );
    assert!(
        store
            .save(&Settings {
                interface_scale: 1.25,
                ..Default::default()
            })
            .is_err()
    );
    assert_eq!(std::fs::read(path).unwrap(), previous);
    assert_eq!(std::fs::read(search_path).unwrap(), b"invalid archive");
}

#[test]
fn corrupt_settings_do_not_block_login_or_get_overwritten() {
    let directory = TestDirectory::new();
    let path = directory.0.join("settings.rkyv");
    std::fs::write(&path, "broken settings").unwrap();
    let mut app = boot_with_account(&directory.0);
    assert!(app.ready);
    assert!(app.settings_error.is_some());
    verified_sign_in(&mut app, saved_profile(7));
    app.enable_hentai = true;
    drop(app);
    assert_eq!(std::fs::read_to_string(path).unwrap(), "broken settings");
    assert!(
        account_store(directory.0.join("account.rkyv"))
            .load()
            .unwrap()
            .is_some()
    );
}

#[test]
fn infinite_cache_limit_survives_restart_and_can_be_changed_back() {
    use zanui::backend::settings::{INFINITE_CACHE_BYTES, INFINITE_CACHE_SIZE_GIB};

    let directory = TestDirectory::new();
    let mut app = boot_with_account(&directory.0);
    app.accept(Message::CacheLimitChanged {
        gib: INFINITE_CACHE_SIZE_GIB,
        result: Ok(()),
    });
    assert_eq!(app.cache_limit_bytes, Some(INFINITE_CACHE_BYTES));
    drop(app);

    let mut app = boot_with_account(&directory.0);
    assert_eq!(
        app.current_settings().cache_size_gib,
        INFINITE_CACHE_SIZE_GIB
    );
    assert_eq!(app.cache_size_draft_gib, INFINITE_CACHE_SIZE_GIB);
    app.accept(Message::CacheLimitChanged {
        gib: 100.0,
        result: Ok(()),
    });
    assert_eq!(app.cache_limit_bytes, Some(100 * 1024 * 1024 * 1024));
}

#[test]
fn failed_cache_limit_does_not_change_the_saved_preference() {
    let mut app = workspace();
    app.cache_size_draft_gib = 1.0;
    app.cache_limit_busy = true;
    app.cache_limit_bytes = Some(5 * 1024 * 1024 * 1024);
    let before = app.current_settings();
    app.accept(Message::CacheLimitChanged {
        gib: 1.0,
        result: Err("File exceeds selected limit".into()),
    });
    assert!(!app.cache_limit_busy);
    assert_eq!(app.current_settings(), before);
    assert_eq!(app.cache_limit_bytes, Some(5 * 1024 * 1024 * 1024));
    assert!(app.cache_limit_error.is_some());
    app.accept(Message::CacheLimitChanged {
        gib: 8.0,
        result: Ok(()),
    });
    assert_eq!(app.current_settings().cache_size_gib, 8.0);
    assert_eq!(app.cache_limit_bytes, Some(8 * 1024 * 1024 * 1024));
    assert!(app.cache_limit_error.is_none());
}

#[test]
fn late_settings_load_preserves_early_edits_and_restores_other_fields() {
    let mut app = workspace();
    app.auto_sync = false;
    app.favorite_characters.insert(42);
    app.persist_settings_if_changed();
    app.accept(Message::SettingsLoaded(Ok(Some(Settings {
        interface_scale: 1.2,
        enable_hentai: true,
        favorite_characters: [7].into_iter().collect(),
        ..Default::default()
    }))));
    assert!(!app.auto_sync);
    assert_eq!(app.scale, 1.2);
    assert_eq!(app.favorite_characters, [42].into_iter().collect());
    assert!(app.enable_hentai);
    assert!(app.sync_due.is_none());
}

#[test]
fn verified_profile_and_login_survive_restart_without_network_or_sync() {
    let directory = TestDirectory::new();
    let mut app = boot_with_account(&directory.0);
    assert!(app.viewer.is_none());
    verified_sign_in(&mut app, saved_profile(7));
    assert_eq!(app.viewer.as_ref().unwrap().id, 7);
    drop(app);
    let store = account_store(directory.0.join("account.rkyv"));
    let saved = store.load().unwrap().unwrap();
    assert_eq!(saved.access_token, "test-access-token");
    assert_eq!(saved.viewer.anime_count, 42);
    assert_eq!(saved.client_id, "12345");
    let restored = boot_with_account(&directory.0);
    assert_eq!(restored.viewer.as_ref().unwrap().id, 7);
    assert!(restored.client.is_some());
    assert_eq!(restored.client_id, "12345");
    assert!(restored.account_remembered);
    assert!(restored.account_needs_verification);
    assert!(restored.token.is_empty());
    assert!(restored.auto_sync);
    assert!(restored.account_task.is_none());
    assert_eq!(restored.runtime.metrics().num_alive_tasks(), 0);
    assert!(
        !restored
            .library
            .to_json()
            .unwrap()
            .contains("test-access-token")
    );
}

#[test]
fn sign_out_drains_after_queued_saves_and_late_login_cannot_restore_it() {
    let directory = TestDirectory::new();
    let mut app = boot_with_account(&directory.0);
    app.library.add(&entry(1)).progress = 4;
    verified_sign_in(&mut app, saved_profile(7));
    let old_epoch = app.epoch;
    app.disconnect();
    let profile = saved_profile(7);
    app.accept(Message::Connected {
        epoch: old_epoch,
        result: Ok((
            AccountClient::new(&profile.access_token).unwrap(),
            profile.viewer.clone(),
            profile.access_token.clone(),
        )),
    });
    app.accept(Message::AccountLoaded {
        epoch: old_epoch,
        result: Ok(Some(profile)),
    });
    assert!(app.viewer.is_none() && app.client.is_none());
    drop(app);
    assert!(
        account_store(directory.0.join("account.rkyv"))
            .load()
            .unwrap()
            .is_none()
    );
    let restarted = boot_with_account(&directory.0);
    assert!(restarted.viewer.is_none() && restarted.client.is_none());
    assert_eq!(restarted.library.owner_id, Some(7));
    assert_eq!(restarted.library.entry(1).unwrap().progress, 4);
}

#[test]
fn corrupt_account_does_not_block_the_library_and_signing_in_repairs_it() {
    let directory = TestDirectory::new();
    std::fs::write(directory.0.join("account.rkyv"), "not an account archive").unwrap();
    let mut app = boot_with_account(&directory.0);
    assert!(app.ready);
    assert!(app.account_storage_error.is_some());
    assert!(app.client.is_none());
    verified_sign_in(&mut app, saved_profile(7));
    drop(app);
    assert_eq!(
        account_store(directory.0.join("account.rkyv"))
            .load()
            .unwrap()
            .unwrap()
            .viewer
            .id,
        7
    );
}

#[test]
fn saved_account_must_match_the_library_owner() {
    let directory = TestDirectory::new();
    let mut library = Library::default();
    library.bind_owner(1).unwrap();
    LibraryStore::at(directory.0.join("library.rkyv"))
        .save(&library)
        .unwrap();
    account_store(directory.0.join("account.rkyv"))
        .save(&saved_profile(2))
        .unwrap();
    let app = boot_with_account(&directory.0);
    assert!(app.ready);
    assert_eq!(app.library.owner_id, Some(1));
    assert!(app.viewer.is_none() && app.client.is_none());
    assert!(app.account_storage_error.is_some());
}

#[test]
fn saved_sign_in_can_be_forgotten_even_if_the_library_is_corrupt() {
    let directory = TestDirectory::new();
    let path = directory.0.join("library.rkyv");
    std::fs::write(&path, "corrupt library").unwrap();
    let account_store = account_store(directory.0.join("account.rkyv"));
    account_store.save(&saved_profile(7)).unwrap();
    let mut app = boot_with_account(&directory.0);
    assert!(!app.ready);
    app.disconnect();
    drop(app);
    assert!(account_store.load().unwrap().is_none());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "corrupt library");
}

#[test]
fn saving_status_and_failures_do_not_claim_the_profile_is_remembered() {
    let directory = TestDirectory::new();
    let mut app = boot_with_account(&directory.0);
    verified_sign_in(&mut app, saved_profile(7));
    assert!(app.account_storage_pending);
    assert!(!app.account_remembered);
    app.accept(Message::AccountStored {
        epoch: app.epoch,
        forget: false,
        result: Err("test write failure".into()),
    });
    assert!(!app.account_storage_pending);
    assert!(!app.account_remembered);
    assert!(
        app.account_storage_error
            .as_deref()
            .unwrap()
            .contains("secure storage")
    );
}

#[test]
fn unavailable_keyring_keeps_signin_usable_without_plaintext_fallback() {
    let directory = TestDirectory::new();
    let backend = Arc::new(TestCredentials::default());
    backend.1.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut app = boot_with_account_store(&directory.0, move |path| {
        AccountStore::with_backend(path, backend)
    });
    verified_sign_in(&mut app, saved_profile(7));
    while app.account_storage_pending {
        app.accept(app.receiver.recv_timeout(Duration::from_secs(2)).unwrap());
    }
    assert_eq!(app.viewer.as_ref().unwrap().id, 7);
    assert!(app.client.is_some());
    assert!(!app.account_remembered);
    assert!(
        app.account_storage_error
            .as_deref()
            .unwrap()
            .contains("Unlock")
    );
    assert!(!directory.0.join("account.rkyv").exists());
    drop(app);
    for file in std::fs::read_dir(&directory.0).unwrap() {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        let token = b"test-access-token";
        assert!(!bytes.windows(token.len()).any(|part| part == token));
    }
}

#[test]
fn restored_identity_is_not_marked_verified_on_a_failed_sync() {
    let directory = TestDirectory::new();
    account_store(directory.0.join("account.rkyv"))
        .save(&saved_profile(7))
        .unwrap();
    let mut app = boot_with_account(&directory.0);
    assert!(app.account_needs_verification);
    app.accept(Message::Synced {
        epoch: app.epoch,
        result: Err("identity verification failed".into()),
    });
    assert!(app.account_needs_verification);
    app.accept(Message::Synced {
        epoch: app.epoch,
        result: Ok(Vec::new()),
    });
    assert!(!app.account_needs_verification);
}

#[test]
fn sign_out_reports_when_the_saved_file_cannot_be_removed() {
    let directory = TestDirectory::new();
    std::fs::create_dir(directory.0.join("account.rkyv")).unwrap();
    let mut app = boot_with_account(&directory.0);
    app.disconnect();
    app.accept(app.receiver.recv_timeout(Duration::from_secs(2)).unwrap());
    assert!(app.viewer.is_none() && app.client.is_none());
    assert!(
        app.account_storage_error
            .as_deref()
            .unwrap()
            .contains("Could not remove saved sign-in")
    );
}

#[test]
fn shutdown_drains_ordered_library_saves() {
    let directory = TestDirectory::new();
    let path = directory.0.join("library.rkyv");
    let store = LibraryStore::at(path);
    let writer_store = store.clone();
    let mut app = workspace();
    let ctx = egui::Context::default();
    app.initialize_with_credentials(&ctx, move || Ok(writer_store), account_store);
    app.accept(app.receiver.recv_timeout(Duration::from_secs(2)).unwrap());
    assert!(app.ready);
    app.library.add(&entry(1)).progress = 2;
    app.changed();
    app.library.entry_mut(1).unwrap().progress = 7;
    app.changed();
    drop(app);
    assert_eq!(store.load().unwrap().entry(1).unwrap().progress, 7);
}

#[test]
fn corrupt_library_is_not_replaced_on_startup() {
    let directory = TestDirectory::new();
    let path = directory.0.join("library.rkyv");
    std::fs::write(&path, "broken user data").unwrap();
    let store = LibraryStore::at(path.clone());
    let mut app = workspace();
    app.initialize_with_credentials(&egui::Context::default(), move || Ok(store), account_store);
    app.accept(app.receiver.recv_timeout(Duration::from_secs(2)).unwrap());
    assert!(!app.ready);
    assert!(app.load_error.is_some());
    app.add_direct(&entry(1), false);
    drop(app);
    assert_eq!(std::fs::read_to_string(path).unwrap(), "broken user data");
}

#[test]
fn backup_roundtrip_is_pending_private_and_never_overwrites() {
    let directory = TestDirectory::new();
    let path = directory.0.join("backup.json");
    let mut library = Library::default();
    library.add(&entry(1)).sync_fields = SyncFields::NONE;
    write_backup(&path, &library).unwrap();
    assert!(read_backup(&path).unwrap().entry(1).unwrap().is_dirty());
    assert!(write_backup(&path, &Library::default()).is_err());
    assert_eq!(read_backup(&path).unwrap().entries.len(), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

fn render_workspace_views(app: &mut Workspace) {
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let mut images = Images::new(app.runtime.clone());
    let before = app.library.to_json().unwrap();
    let token = app.token.clone();
    let auto_sync = app.auto_sync;
    let sync_due = app.sync_due;
    let revision = app.revision;
    for width in [320.0, 640.0, 1100.0] {
        for screen in [
            "account",
            "settings",
            "continue watching",
            "continue reading",
            "sync bar",
        ] {
            let output = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(width, 2400.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            let right = ui.max_rect().right();
                            match screen {
                                "account" => app.account(ui, &mut images),
                                "settings" => assert!(app.settings(ui, None).is_none()),
                                "continue watching" => {
                                    assert!(app.continue_watching(ui, &mut images).is_none());
                                }
                                "continue reading" => {
                                    assert!(app.continue_reading(ui, &mut images).is_none());
                                }
                                "sync bar" => app.sync_bar(ui),
                                _ => unreachable!(),
                            }
                            assert!(
                                ui.min_rect().right() <= right + 1.0,
                                "{screen} overflow at {width}px: {:?}",
                                ui.min_rect(),
                            );
                        })
                    });
                },
            );
            assert!(!output.shapes.is_empty());
            assert!(output.platform_output.commands.is_empty());
        }
    }
    assert_eq!(app.library.to_json().unwrap(), before);
    assert_eq!(app.token, token);
    assert_eq!(app.auto_sync, auto_sync);
    assert_eq!(app.sync_due, sync_due);
    assert_eq!(app.revision, revision);
    assert!(!app.initialized);
    assert!(app.writes.is_none() && app.writer.is_none());
    assert!(app.account_task.is_none());
    assert!(app.receiver.try_recv().is_err());
    assert_eq!(app.runtime.metrics().num_alive_tasks(), 0);
}

#[test]
fn account_and_settings_render_without_network_or_disk_access() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap(),
    );
    let mut app = Workspace::new(runtime);
    app.ready = true;
    app.token = "not-a-real-token".into();
    render_workspace_views(&mut app);
}

#[test]
fn settings_and_profile_labels_are_not_selectable() {
    let mut app = scheduled_workspace();
    app.restore_account(saved_profile(7)).unwrap();
    app.settings_pending = true;
    let mut images = Images::new(app.runtime.clone());
    images.set_paused(true);

    for (settings, label) in [(true, "Saving settings…"), (false, "Test profile")] {
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        let mut render = |events| {
            crate::frontend::tests::run_ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(1100.0, 1800.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.style_mut().interaction.selectable_labels = true;
                    ui.label("Selectable outside the page");
                    if settings {
                        app.settings(ui, None);
                    } else {
                        app.account(ui, &mut images);
                    }
                    assert!(ui.style().interaction.selectable_labels);
                },
            )
        };
        let output = render(vec![]);
        let text_position = |label| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .expect("visible label")
        };
        for (label, cursor) in [
            (label, egui::CursorIcon::Default),
            ("Selectable outside the page", egui::CursorIcon::Text),
        ] {
            let output = render(vec![egui::Event::PointerMoved(text_position(label))]);
            assert_eq!(output.platform_output.cursor_icon, cursor, "{label}");
        }
    }
}

#[test]
fn interface_language_switch_updates_settings_labels() {
    let mut app = workspace();
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    for (language, expected) in [
        (UiLanguage::English, "Interface language"),
        (UiLanguage::Turkish, "Arayüz dili"),
        (UiLanguage::Japanese, "表示言語"),
    ] {
        app.ui_language = language;
        let output = crate::frontend::tests::run_ui(&ctx, Default::default(), |ui| {
            crate::frontend::i18n::with_language(app.ui_language, || app.settings(ui, None));
        });
        assert!(
            output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == expected)
            }),
            "missing {expected}"
        );
    }
    assert_eq!(crate::frontend::i18n::language(), UiLanguage::English);
}

#[test]
fn settings_appearance_controls_share_the_interface_panel() {
    let mut app = workspace();
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let output = crate::frontend::tests::run_pass(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(1100.0, 1800.0),
            )),
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    app.settings(ui, None);
                });
            });
        },
    );
    let panels: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect) if rect.fill == crate::frontend::SURFACE() => Some(rect.rect),
            _ => None,
        })
        .collect();
    let panel_for = |label: &str| {
        let center = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        *panels
            .iter()
            .filter(|rect| rect.contains(center))
            .min_by(|a, b| a.area().total_cmp(&b.area()))
            .unwrap()
    };
    for (left, right) in [("Theme", "Motion"), ("Page appearance", "Interface scale")] {
        let left = panel_for(left);
        let right = panel_for(right);
        assert_eq!(left, right, "Related controls should share a panel");
    }
}

#[test]
fn settings_categories_fit_small_screens_without_starting_io() {
    use zanui::backend::manga_plugins::{InstalledPlugin, PluginManifest};

    let mut app = workspace();
    app.ready = true;
    app.accept(Message::MangaPlugins(manga_plugins::Update::Finished(Ok(
        vec![
            InstalledPlugin {
                id: "example".into(),
                trusted: true,
                fingerprint: Some([7; 32]),
                manifest: Ok(PluginManifest {
                    id: "example".into(),
                    name: "Example Provider".into(),
                    version: "1.2.3".into(),
                    api_version: 1,
                    catalog_host: None,
                    api_key: false,
                    title_ratings: false,
                }),
            },
            InstalledPlugin {
                id: "broken".into(),
                trusted: false,
                fingerprint: None,
                manifest: Err("Invalid WASM".into()),
            },
        ],
    ))));
    let ctx = egui::Context::default();
    super::super::configure_style(&ctx);
    let before = app.current_settings();
    for custom in [false, true] {
        app.custom_theme = custom;
        for width in [320.0, 640.0, 1280.0] {
            for category in 0usize..=6 {
                let output = crate::frontend::tests::run_pass(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(width, 2400.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                let right = ui.max_rect().right();
                                let id = ui.make_persistent_id("settings-category");
                                ui.data_mut(|data| data.insert_temp(id, category));
                                assert!(app.settings(ui, None).is_none());
                                assert!(
                                    ui.min_rect().right() <= right + 1.0,
                                    "settings category {category} overflow at {width}: {:?}",
                                    ui.min_rect()
                                );
                            });
                        });
                    },
                );
                assert!(output.platform_output.commands.is_empty());
                let has_label = |label: &str| {
                    output.shapes.iter().any(|shape| {
                        matches!(&shape.shape,
                            egui::Shape::Text(text) if text.galley.text() == label)
                    })
                };
                assert!(has_label("Advanced"));
                assert!(!has_label("Data & help"));
                assert!(!has_label("GPU Presentation"));

                assert_eq!(has_label("Show frame timing overlay"), category == 3);
                assert_eq!(has_label("Library backups"), category == 3);
                assert_eq!(has_label("Notification preferences"), category == 5);
                for label in [
                    "Installed plugins",
                    "Example Provider",
                    "ID: example",
                    "Version: 1.2.3",
                    "Invalid plugin: Invalid WASM",
                    "ID: broken",
                    "Remove plugin",
                ] {
                    assert_eq!(
                        has_label(label),
                        category == 6,
                        "missing or unexpected {label}"
                    );
                }
                if category == 0 {
                    let has_color_labels = output.shapes.iter().any(|shape| {
                        matches!(&shape.shape,
                    egui::Shape::Text(text) if text.galley.text() == "Cards & surfaces")
                    });
                    assert_eq!(
                        has_color_labels, custom,
                        "palette editor must be hidden when disabled"
                    );
                }
            }
        }
    }
    app.custom_theme = false;
    assert_eq!(app.current_settings(), before);
    assert!(!app.initialized);
    assert!(app.writes.is_none());
    assert_eq!(app.runtime.metrics().num_alive_tasks(), 0);
}

#[test]
fn cancelling_native_file_dialogs_preserves_paths_palettes_and_library() {
    let mut app = workspace();
    app.backup_path = "previous-backup.json".into();
    app.theme_files.path = "previous-theme.json".into();
    let settings = app.current_settings();
    let library = app.library.to_json().unwrap();
    app.backup_busy = true;
    app.theme_files.busy = true;
    app.accept(Message::BackupDialogCancelled);
    app.accept(Message::ThemeDialogCancelled);
    assert!(!app.backup_busy && !app.theme_files.busy);
    assert!(app.backup_notice.is_none() && app.theme_files.notice.is_none());
    assert_eq!(app.current_settings(), settings);
    assert_eq!(app.library.to_json().unwrap(), library);
    assert_eq!(app.theme_files.path, "previous-theme.json");
    app.accept(Message::BackupPathSelected("selected-backup.json".into()));
    app.accept(Message::ThemePathSelected("selected-theme.json".into()));
    assert_eq!(app.backup_path, "selected-backup.json");
    assert_eq!(app.theme_files.path, "selected-theme.json");
    assert_eq!(app.runtime.metrics().num_alive_tasks(), 0);
}

#[test]
fn theme_import_applies_only_successful_palettes_and_keeps_export_state_separate() {
    let mut app = workspace();
    let before = app.current_settings();
    app.theme_files.busy = true;
    app.accept(Message::ThemeImported(Err("Invalid JSON".into())));
    assert!(!app.theme_files.busy);
    assert_eq!(app.current_settings(), before);
    assert!(
        app.theme_files
            .notice
            .as_ref()
            .unwrap()
            .contains("not changed")
    );
    let mut imported = ThemePalette::light();
    imported.logo = [90, 160, 200, 180];
    app.accept(Message::ThemeImported(Ok(imported)));
    assert!(app.custom_theme);
    assert_eq!(app.theme_palette, imported);
    let after = app.current_settings();
    app.theme_files.busy = true;
    app.accept(Message::ThemeExported(Ok(())));
    assert!(!app.theme_files.busy);
    assert_eq!(app.current_settings(), after);
    assert!(
        app.theme_files
            .notice
            .as_ref()
            .unwrap()
            .contains("exported")
    );
}

#[test]
fn system_theme_tracks_os_changes_but_explicit_choices_stay_fixed() {
    let mut app = workspace();
    let ctx = egui::Context::default();
    assert_eq!(app.theme_mode, ThemeMode::System);
    for (mode, os, expected_dark) in [
        (ThemeMode::System, egui::Theme::Light, false),
        (ThemeMode::System, egui::Theme::Dark, true),
        (ThemeMode::Light, egui::Theme::Dark, false),
        (ThemeMode::Dark, egui::Theme::Light, true),
    ] {
        app.theme_mode = mode;
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                system_theme: Some(os),
                ..Default::default()
            },
            |ctx| {
                app.poll(ctx);
            },
        );
        assert_eq!(ctx.global_style().visuals.dark_mode, expected_dark);
        let palette = app.applied_theme;
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                system_theme: Some(os),
                ..Default::default()
            },
            |ctx| {
                app.poll(ctx);
            },
        );
        assert_eq!(app.applied_theme, palette);
    }
    assert_eq!(app.runtime.metrics().num_alive_tasks(), 0);
    super::super::configure_style(&ctx);
}

#[test]
fn saved_custom_theme_applies_on_startup_and_can_be_disabled_without_losing_colors() {
    let directory = TestDirectory::new();
    let mut settings = Settings::default();
    settings.custom_theme = true;
    settings.theme_mode = ThemeMode::Light;
    settings.theme_palette.accent = [180, 140, 255, 255];
    settings.theme_palette.logo = [90, 200, 170, 180];
    SettingsStore::at(directory.0.join("settings.rkyv"))
        .save(&settings)
        .unwrap();
    let mut app = boot_with_account(&directory.0);
    let ctx = egui::Context::default();
    app.poll(&ctx);
    let accent = egui::Color32::from_rgb(180, 140, 255);
    assert_eq!(crate::frontend::theme::ACCENT(), accent);
    assert_eq!(ctx.global_style().visuals.hyperlink_color, accent);
    assert_eq!(
        crate::frontend::theme::LOGO(),
        egui::Color32::from_rgba_unmultiplied(90, 200, 170, 180)
    );
    app.custom_theme = false;
    app.apply_theme(&ctx);
    assert_eq!(
        crate::frontend::theme::ACCENT(),
        egui::Color32::from_rgb(20, 112, 86)
    );
    assert!(!ctx.global_style().visuals.dark_mode);
    assert_eq!(app.theme_palette.accent, [180, 140, 255, 255]);
    app.persist_settings_if_changed();
    drop(app);
    let restored = boot_with_account(&directory.0);
    assert!(!restored.custom_theme);
    assert_eq!(restored.theme_mode, ThemeMode::Light);
    assert_eq!(restored.theme_palette.logo, [90, 200, 170, 180]);
    assert_eq!(restored.theme_palette.accent, [180, 140, 255, 255]);
    super::super::configure_style(&ctx);
}

#[test]
fn signed_in_account_and_compact_shelves_render_without_starting_io() {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap(),
    );
    let mut app = Workspace::new(runtime);
    app.ready = true;
    app.client = Some(AccountClient::new("not-a-real-token").unwrap());
    app.viewer = Some(Viewer {
        id: 42,
        name: "An AniList viewer with a deliberately long display name".into(),
        avatar: String::new(),
        banner: String::new(),
        site_url: "https://anilist.co/user/42".into(),
        anime_count: 128,
        episodes_watched: 1420,
        minutes_watched: 34080,
        mean_score: 82.5,
    });
    app.library.bind_owner(42).unwrap();
    app.library.last_synced = Some(now());
    for id in 1..=3 {
        let local = app.library.add(&entry(id));
        local.title =
            "A very long anime title and subtitle that must stay within its own card ".repeat(4);
        local.status = if id == 2 {
            ListStatus::Repeating
        } else {
            ListStatus::Watching
        };
        local.progress = if id == 3 { 12 } else { 5 };
        if id == 2 {
            local.episodes = None;
        }
    }
    let manga = app.library.add(&AnimePage {
        id: 100,
        media_type: Some(zanui::backend::cache::MediaKind::Manga),
        title: "A manga with chapter and volume progress".into(),
        chapters: Some(80),
        volumes: Some(10),
        ..Default::default()
    });
    manga.status = ListStatus::Watching;
    manga.progress = 24;
    manga.volume_progress = 3;
    app.auto_sync = true;
    app.sync_due = Some(Instant::now() - Duration::from_secs(1));
    app.cache_bytes = Some(128 * 1024 * 1024);
    app.account_notice = "Local edits stay pending until you choose to sync with AniList.".into();
    app.account_error = Some("A long test-only sync error explaining that unsent changes remain safely in the local library.".into());
    for busy in [false, true] {
        app.account_busy = busy;
        app.backup_busy = busy;
        app.cache_loading = busy;
        app.sync_progress = (1, 3);
        render_workspace_views(&mut app);
        assert_eq!(app.account_busy, busy);
        assert_eq!(app.backup_busy, busy);
        assert_eq!(app.cache_loading, busy);
        assert!(app.client.is_some() && app.viewer.is_some());
    }
}

#[test]
fn shortcuts_capture_conflict_cancel_and_settings_load_race() {
    use zanui::backend::shortcuts::Action;
    let mut app = workspace();
    let ctx = egui::Context::default();
    app.shortcut_capture = Some(Action::Home);
    let key = |key, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    crate::frontend::tests::run_pass(
        &ctx,
        egui::RawInput {
            events: vec![key(egui::Key::Num2, egui::Modifiers::ALT)],
            ..Default::default()
        },
        |ctx| {
            assert!(app.capture_shortcut(ctx));
            assert!(ctx.input(|i| i.events.is_empty()));
        },
    );
    assert!(app.shortcut_error.as_ref().unwrap().contains("Discover"));
    assert_eq!(app.shortcut_capture, Some(Action::Home));
    crate::frontend::tests::run_pass(
        &ctx,
        egui::RawInput {
            events: vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
            ..Default::default()
        },
        |ctx| {
            assert!(app.capture_shortcut(ctx));
        },
    );
    assert_eq!(app.shortcut_capture, None);
    app.shortcuts.set(Action::Home, None).unwrap();
    app.persist_settings_if_changed();
    let mut saved = Settings::default();
    saved.shortcuts.set(Action::Discover, None).unwrap();
    app.accept(Message::SettingsLoaded(Ok(Some(saved))));
    assert!(app.shortcuts.get(Action::Home).is_none());
    let roundtrip: Settings = rkyv::from_bytes::<Settings, rkyv::rancor::Error>(
        &rkyv::to_bytes::<rkyv::rancor::Error>(&app.current_settings()).unwrap(),
    )
    .unwrap();
    assert_eq!(roundtrip.shortcuts, app.shortcuts);
}

#[test]
fn shortcut_capture_accepts_modified_tab() {
    use zanui::backend::shortcuts::Action;
    let mut app = workspace();
    app.shortcuts.set(Action::NextPage, None).unwrap();
    app.shortcut_capture = Some(Action::NextPage);
    let ctx = egui::Context::default();
    crate::frontend::tests::run_pass(
        &ctx,
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }],
            ..Default::default()
        },
        |ctx| {
            assert!(app.capture_shortcut(ctx));
        },
    );
    assert_eq!(app.shortcut_capture, None);
    assert_eq!(
        app.shortcuts.get(Action::NextPage),
        Some(&Action::NextPage.default_binding())
    );
}

#[test]
fn shortcuts_controls_fit_compact_light_and_dark() {
    let mut app = workspace();
    let ctx = egui::Context::default();
    for visuals in [egui::Visuals::light(), egui::Visuals::dark()] {
        ctx.set_visuals(visuals);
        for width in [320.0, 640.0] {
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(width, 2400.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            let right = ui.max_rect().right();
                            let category_id = ui.make_persistent_id("settings-category");
                            ui.data_mut(|data| data.insert_temp(category_id, 4usize));
                            app.settings(ui, None);
                            assert_eq!(
                                ui.data_mut(|data| data.get_temp::<usize>(category_id)),
                                Some(4)
                            );
                            assert!(ui.min_rect().right() <= right + 1.0);
                        });
                    });
                },
            );
        }
    }
}

#[test]
fn shortcut_rows_align_and_binding_click_starts_capture() {
    use zanui::backend::shortcuts::Action;
    let mut app = workspace();
    let ctx = egui::Context::default();
    for visuals in [egui::Visuals::light(), egui::Visuals::dark()] {
        ctx.set_visuals(visuals);
        for width in [320.0, 640.0] {
            app.shortcut_capture = None;
            let mut frame = |events| {
                crate::frontend::tests::run_ui(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(width, 2400.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        app.shortcut_settings(ui);
                    },
                )
                .shapes
            };
            let shapes = frame(Vec::new());
            let text_rect = |label: &str| {
                shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == label => {
                            Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                        }
                        _ => None,
                    })
                    .unwrap()
            };
            let binding = text_rect(&Action::FocusSearch.default_binding().label());
            let clear = text_rect("Clear");
            let reset = text_rect("Reset");
            let label = text_rect(Action::FocusSearch.label());
            assert!((binding.center().y - clear.center().y).abs() < 1.0);
            assert!((binding.center().y - reset.center().y).abs() < 1.0);
            for text in [binding, clear, reset] {
                let button = shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Rect(rect) if rect.rect.contains(text.center()) => {
                            Some(rect.rect)
                        }
                        _ => None,
                    })
                    .min_by(|a, b| a.area().total_cmp(&b.area()))
                    .unwrap();
                assert!((button.height() - 32.0).abs() < 1.0);
            }
            if width > 600.0 {
                assert!(
                    (label.center().y - binding.center().y).abs() < 1.0,
                    "label={label:?}, binding={binding:?}"
                );
                assert!(reset.right() > width - 40.0);
            } else {
                assert!(label.bottom() < binding.top());
            }
            for pressed in [true, false] {
                frame(vec![
                    egui::Event::PointerMoved(binding.center()),
                    egui::Event::PointerButton {
                        pos: binding.center(),
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
            assert_eq!(app.shortcut_capture, Some(Action::FocusSearch));
        }
    }
}

#[test]
fn synchronous_shortcut_reset_conflict_notifies_once_per_attempt() {
    use zanui::backend::shortcuts::Action;
    let mut app = workspace();
    app.shortcuts.set(Action::Home, None).unwrap();
    app.shortcuts
        .set(Action::Discover, Some(Action::Home.default_binding()))
        .unwrap();
    app.reset_shortcut(Action::Home);
    assert!(app.shortcut_error.is_some());
    assert_eq!(app.notification_unread_count(), 1);
    app.reset_shortcut(Action::Home);
    assert_eq!(app.notification_unread_count(), 2);
    app.shortcuts.set(Action::Discover, None).unwrap();
    app.reset_shortcut(Action::Home);
    assert!(app.shortcut_error.is_none());
    assert_eq!(app.notification_unread_count(), 2);
}

#[test]
fn settings_backup_and_theme_error_notifications_do_not_include_successes() {
    let mut app = workspace();
    app.queue_settings();
    assert!(app.settings_error.is_some());
    assert_eq!(app.notification_unread_count(), 1);
    // Viewing the existing error is not another failure.
    let ctx = egui::Context::default();
    for _ in 0..3 {
        crate::frontend::tests::run_pass(&ctx, egui::RawInput::default(), |ctx| {
            ctx.root_ui(|ui| {
                app.settings(ui, None);
            });
        });
    }
    assert_eq!(app.notification_unread_count(), 1);
    app.accept(Message::ThemeImported(Ok(Default::default())));
    app.accept(Message::ThemeExported(Ok(())));
    app.accept(Message::Exported(Ok(())));
    assert_eq!(app.notification_unread_count(), 1);
    app.accept(Message::ThemeImported(Err("invalid theme".into())));
    app.accept(Message::ThemeExported(Err("theme write failed".into())));
    app.accept(Message::Imported(Err("invalid backup".into())));
    app.accept(Message::Exported(Err("backup write failed".into())));
    assert_eq!(app.notification_unread_count(), 5);
}

#[test]
fn ui_errors_notify_and_stale_results_do_not() {
    let mut app = workspace();
    app.accept(Message::Loaded(Err("disk failed".into())));
    assert_eq!(app.notification_unread_count(), 1);
    app.accept(Message::Connected {
        epoch: app.epoch + 1,
        result: Err("stale".into()),
    });
    assert_eq!(app.notification_unread_count(), 1);
    app.accept(Message::CacheSize(Err("cache failed".into())));
    assert_eq!(app.notification_unread_count(), 2);
}

#[test]
fn import_requires_a_valid_checksum() {
    let directory = TestDirectory::new();
    let path = directory.0.join("backup.json");
    let library = Library {
        owner_id: Some(7),
        ..Default::default()
    };
    let json = library.to_json().unwrap();
    std::fs::write(&path, &json).unwrap();
    assert!(read_backup(&path).is_err());
    std::fs::remove_file(&path).unwrap();
    write_backup(&path, &library).unwrap();
    assert_eq!(read_backup(&path).unwrap().owner_id, Some(7));
    let modified = std::fs::read_to_string(&path)
        .unwrap()
        .replace("\"owner_id\": 7", "\"owner_id\": 8");
    std::fs::write(&path, modified).unwrap();
    assert!(
        read_backup(&path)
            .unwrap_err()
            .contains("checksum mismatch")
    );
}
