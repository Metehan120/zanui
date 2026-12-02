//! Deferred entry editor and normalized, explicitly applied drafts.

mod view;

use crate::frontend::{
    i18n::tr,
    widgets::progress_stepper::{Step, StepButton},
};
use eframe::egui::{self, RichText};
use zanui::backend::library::{Entry, Library, ListStatus};

use super::super::{MUTED, widgets};
use super::CollectionUi;

pub(super) struct Editor {
    id: u32,
    draft: Option<Draft>,
    anchor: Option<egui::Rect>,
    positioned: bool,
}

struct Draft {
    original: Entry,
    status: ListStatus,
    progress: u32,
    volume_progress: u32,
    score: f32,
    notes: String,
    favorite: bool,
    sync_disabled: bool,
}

impl Draft {
    fn new(entry: &Entry) -> Self {
        Self {
            original: entry.clone(),
            status: entry.status,
            progress: entry.progress,
            volume_progress: entry.volume_progress,
            score: entry.score,
            notes: entry.notes.clone(),
            favorite: entry.favorite,
            sync_disabled: entry.sync_disabled,
        }
    }

    fn choose_status(&mut self, status: ListStatus, total: Option<u32>) {
        self.status = status;
        // Opening or saving an already-completed entry must not rewrite progress.
        if status == ListStatus::Completed
            && let Some(total) = total.filter(|total| *total > 0)
        {
            self.progress = total;
        }
    }

    fn choose_media_status(&mut self, status: ListStatus, entry: &Entry) {
        self.choose_status(status, entry.progress_total());
        if entry.is_manga()
            && status == ListStatus::Completed
            && let Some(total) = entry.volumes.filter(|total| *total > 0)
        {
            self.volume_progress = total;
        }
    }

    fn advance_progress(&mut self, total: Option<u32>) {
        let total = total.filter(|total| *total > 0);
        let limit = total.unwrap_or(u32::MAX);
        if self.progress >= limit {
            return;
        }
        self.progress += 1;
        if total == Some(self.progress) {
            self.choose_status(ListStatus::Completed, total);
        }
    }

    fn apply(self, entry: &mut Entry) -> bool {
        // Sync can change the entry without changing its revision. Compare with
        // the opening snapshot to identify local edits, not with the live entry.
        let mut normalized = entry.clone();
        normalized.progress = self.progress;
        normalized.volume_progress = self.volume_progress;
        normalized.score = self.score;
        normalized.normalize();

        let mut next = entry.clone();
        if self.status != self.original.status {
            next.status = self.status;
        }
        if self.progress != self.original.progress {
            next.progress = normalized.progress;
        }
        if entry.is_manga() && self.volume_progress != self.original.volume_progress {
            next.volume_progress = normalized.volume_progress;
        }
        if self.score.to_bits() != self.original.score.to_bits() {
            next.score = normalized.score;
        }
        if self.notes != self.original.notes {
            next.notes = self.notes;
        }
        if self.favorite != self.original.favorite {
            next.favorite = self.favorite;
        }
        if next.progress > entry.progress
            || (entry.is_manga() && next.volume_progress > entry.volume_progress)
        {
            next.last_watched_at = Some(zanui::backend::cache::storage::now());
        }
        let synced_change = next.status != entry.status
            || next.progress != entry.progress
            || next.volume_progress != entry.volume_progress
            || next.score.to_bits() != entry.score.to_bits()
            || next.notes != entry.notes;
        if self.sync_disabled != self.original.sync_disabled {
            next.set_sync_disabled(self.sync_disabled);
        }
        let changed = synced_change
            || next.favorite != entry.favorite
            || next.sync_disabled != entry.sync_disabled;
        if changed {
            if synced_change {
                next.mark_dirty();
            }
            *entry = next;
        }
        changed
    }
}

fn editor_frame(glass: bool) -> egui::Frame {
    let mut frame = if glass {
        widgets::glass_panel()
    } else {
        widgets::panel()
    };
    frame.fill = super::super::theme::SURFACE().to_opaque();
    frame
}

#[cfg(test)]
#[test]
fn editor_fill_is_opaque_without_changing_chrome() {
    for (glass, original) in [(false, widgets::panel()), (true, widgets::glass_panel())] {
        let frame = editor_frame(glass);
        assert_eq!(frame.fill.a(), 255);
        assert_eq!(frame.fill, super::super::theme::SURFACE().to_opaque());
        assert_eq!(frame.stroke, original.stroke);
        assert_eq!(frame.corner_radius, original.corner_radius);
        assert_eq!(frame.inner_margin, original.inner_margin);
        assert_eq!(frame.shadow, original.shadow);
    }
}

fn editor_position(anchor: egui::Rect, size: egui::Vec2, bounds: egui::Rect) -> egui::Pos2 {
    let clamp = |position: egui::Pos2| {
        egui::pos2(
            position
                .x
                .clamp(bounds.left(), (bounds.right() - size.x).max(bounds.left())),
            position
                .y
                .clamp(bounds.top(), (bounds.bottom() - size.y).max(bounds.top())),
        )
    };
    let below = anchor.left_bottom() + egui::vec2(0.0, 8.0);
    let above = anchor.left_top() - egui::vec2(0.0, size.y + 8.0);
    for position in [below, above] {
        let position = egui::pos2(clamp(position).x, position.y);
        if bounds.contains_rect(egui::Rect::from_min_size(position, size)) {
            return position;
        }
    }
    for x in [anchor.right() + 8.0, anchor.left() - size.x - 8.0] {
        let position = egui::pos2(x, clamp(anchor.center() - size * 0.5).y);
        if bounds.contains_rect(egui::Rect::from_min_size(position, size)) {
            return position;
        }
    }
    clamp(below)
}

impl CollectionUi {
    /// The draft is loaded on the next global `editor` call, even outside this view.
    pub fn edit(&mut self, id: u32) {
        self.editing = Some(Editor {
            id,
            draft: None,
            anchor: None,
            positioned: false,
        });
    }

    pub fn edit_at(&mut self, id: u32, anchor: egui::Rect) {
        self.editing = Some(Editor {
            id,
            draft: None,
            anchor: Some(anchor),
            positioned: false,
        });
    }

    pub fn dismiss_on_outside_press(&mut self, ctx: &egui::Context) {
        if !self
            .editing
            .as_ref()
            .is_some_and(|editor| editor.positioned)
            || egui::Popup::is_any_open(ctx)
        {
            return;
        }
        let rect = ctx.memory(|memory| memory.area_rect(egui::Id::unique("collection-editor")));
        if ctx.input(|input| {
            input.pointer.any_pressed()
                && input
                    .pointer
                    .interact_pos()
                    .is_some_and(|pos| rect.is_some_and(|rect| !rect.contains(pos)))
        }) {
            self.editing = None;
        }
    }

    pub fn take_removal(&mut self) -> Option<u32> {
        self.removal_requested.take()
    }

    pub fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    /// Compact, immediately applied controls for media details.
    pub fn quick_controls(&mut self, ui: &mut egui::Ui, library: &mut Library, id: u32) -> bool {
        let Some(entry) = library.entry(id) else {
            return false;
        };
        let mut draft = Draft::new(entry);
        let total = entry.progress_total().filter(|total| *total > 0);
        let manga = entry.is_manga();
        let (decrement, increment) = if manga {
            (tr!(editor_chapter_decrement), tr!(editor_chapter_increment))
        } else {
            (tr!(editor_episode_decrement), tr!(editor_episode_increment))
        };
        ui.push_id(("quick-library-entry", id), |ui| {
            // Avoid overwriting an open editor's unapplied draft.
            ui.add_enabled_ui(!self.is_editing(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 4.0);
                    ui.label(RichText::new(tr!(your_rating)).size(12.0).color(MUTED()));
                    ui.add(
                        egui::DragValue::new(&mut draft.score)
                            .range(0.0..=10.0)
                            .speed(0.1)
                            .fixed_decimals(1)
                            .suffix(" / 10"),
                    )
                    .on_hover_text(tr!(drag_or_click_to_enter_your_rating));

                    ui.label(
                        RichText::new(match (manga, total) {
                            (true, Some(total)) => {
                                tr!(watch_chapters_read_total; draft.progress, total = total)
                            }
                            (true, None) => tr!(watch_chapters_read; draft.progress),
                            (false, Some(total)) => {
                                tr!(quick_editor_episode_total; draft.progress, total = total)
                            }
                            (false, None) => tr!(quick_editor_episodes; draft.progress),
                        })
                        .size(12.0)
                        .color(MUTED()),
                    );
                    if Step::Decrement
                        .show(
                            ui,
                            draft.progress,
                            total,
                            StepButton::Inline(egui::Button::new(decrement)),
                        )
                        .on_hover_text(tr!(remove_one_episode_or_chapter_changes_save))
                        .clicked()
                    {
                        draft.progress = draft.progress.saturating_sub(1);
                    }
                    if Step::Increment
                        .show(
                            ui,
                            draft.progress,
                            total,
                            StepButton::Inline(egui::Button::new(increment)),
                        )
                        .on_hover_text(match (manga, total) {
                            (true, Some(total)) => {
                                tr!(quick_editor_chapter_hint; draft.progress, total = total)
                            }
                            (true, None) => tr!(quick_editor_chapter_unknown; draft.progress),
                            (false, Some(total)) => {
                                tr!(quick_editor_episode_hint; draft.progress, total = total)
                            }
                            (false, None) => tr!(quick_editor_episode_unknown; draft.progress),
                        })
                        .clicked()
                    {
                        draft.advance_progress(total);
                    }
                });
            });
        });
        library
            .entry_mut(id)
            .is_some_and(|entry| draft.apply(entry))
    }

    /// Call after the central panel so the editor also works from media details.
    pub fn editor(&mut self, ctx: &egui::Context, library: &mut Library) -> bool {
        self.show_editor(ctx, library, false)
    }

    pub fn glass_editor(&mut self, ctx: &egui::Context, library: &mut Library) -> bool {
        self.show_editor(ctx, library, true)
    }

    fn show_editor(&mut self, ctx: &egui::Context, library: &mut Library, glass: bool) -> bool {
        let Some(editor) = self.editing.as_mut() else {
            return false;
        };
        let Some(entry) = library.entry(editor.id) else {
            self.editing = None;
            return false;
        };
        let opening_at = editor.anchor;
        let draft = editor.draft.get_or_insert_with(|| Draft::new(entry));

        let mut apply = false;
        let mut cancel = false;
        let mut remove = false;
        let mut sizing_pass = false;
        let width = (ctx.content_rect().width() - 64.0).clamp(160.0, 460.0);
        let id = egui::Id::unique("collection-editor");
        let mut area = egui::Area::new(id)
            .kind(egui::UiKind::Modal)
            .sense(egui::Sense::hover())
            .order(egui::Order::Foreground)
            .default_width(width)
            // Measure the expanded settings body against the viewport, rather
            // than egui's shorter default area, before centering the editor.
            .default_height((ctx.content_rect().height() - 16.0).max(80.0))
            .constrain_to(ctx.content_rect().shrink(8.0))
            .movable(false);
        if let Some(anchor) = opening_at {
            if !editor.positioned {
                // Keep the anchor through egui's hidden sizing pass, then stop
                // repositioning so scrolling the body cannot move the chrome.
                let size = ctx
                    .memory(|memory| memory.area_rect(id))
                    .map(|rect| rect.size());
                let position = size.map_or(anchor.left_bottom() + egui::vec2(0.0, 8.0), |size| {
                    editor_position(anchor, size, ctx.content_rect().shrink(8.0))
                });
                area = area.current_pos(position);
            }
        } else {
            area = area.anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO);
        }
        let modal = egui::Modal::new(id)
            .area(area)
            .backdrop_color(egui::Color32::TRANSPARENT)
            .frame(editor_frame(glass))
            .show(ctx, |ui| {
                if glass {
                    widgets::match_background(ui);
                }
                sizing_pass = ui.is_sizing_pass();
                ui.set_width(width);
                cancel = view::header(ui);
                ui.separator();
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .id_salt("collection-editor-body")
                    .scroll_source(egui::scroll_area::ScrollSource::ALL)
                    .max_height((ctx.content_rect().height() - 200.0).max(80.0))
                    .show(ui, |ui| view::body(ui, entry, draft));
                let actions = view::footer(ui);
                apply = actions.apply;
                remove = actions.remove;
            });
        if !sizing_pass {
            editor.positioned = true;
        }
        // The first sizing pass may not yet register this as the top modal.
        let escape = !modal.any_popup_open
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if cancel || escape || modal.should_close() {
            self.finish_editor(library, false)
        } else if remove {
            self.removal_requested = Some(editor.id);
            self.finish_editor(library, false);
            false
        } else if apply {
            self.finish_editor(library, true)
        } else {
            false
        }
    }

    fn finish_editor(&mut self, library: &mut Library, apply: bool) -> bool {
        let Some(editor) = self.editing.take() else {
            return false;
        };
        if apply
            && let Some(draft) = editor.draft
            && let Some(entry) = library.entry_mut(editor.id)
        {
            return draft.apply(entry);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::images::Images;
    use super::super::tests::{entry, library, manga_entry, render_editor};
    use super::*;
    use eframe::egui::vec2;
    use std::sync::Arc;

    #[test]
    fn anchored_editor_uses_above_or_side_space_when_below_does_not_fit() {
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1560.0, 1000.0));
        let size = vec2(500.0, 600.0);
        let low_button = egui::Rect::from_min_size(egui::pos2(500.0, 750.0), vec2(60.0, 32.0));
        let position = editor_position(low_button, size, bounds);
        assert_eq!(position.x, low_button.left());
        assert_eq!(position.y + size.y + 8.0, low_button.top());
        let middle_button = egui::Rect::from_min_size(egui::pos2(100.0, 450.0), vec2(60.0, 32.0));
        let position = editor_position(middle_button, size, bounds);
        assert_eq!(position.x, middle_button.right() + 8.0);
        assert!(bounds.contains_rect(egui::Rect::from_min_size(position, size)));
        let corner = egui::Rect::from_min_size(egui::pos2(1500.0, 950.0), vec2(60.0, 32.0));
        let position = editor_position(corner, size, bounds);
        assert!(bounds.contains_rect(egui::Rect::from_min_size(position, size)));
    }

    #[test]
    fn library_grid_and_list_edit_clicks_preserve_the_button_anchor() {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        for mode in [super::super::View::Grid, super::super::View::Table] {
            let ctx = egui::Context::default();
            super::super::super::configure_style(&ctx);
            let mut images = Images::new(Arc::clone(&runtime));
            images.set_paused(true);
            let mut library = library();
            let mut collection = CollectionUi {
                view: mode,
                ..Default::default()
            };
            let mut render = |events| {
                crate::frontend::tests::run_pass(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(1560.0, 1200.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                collection.show(ui, &mut library, &mut images);
                            });
                        });
                    },
                )
            };
            render(vec![]);
            let output = render(vec![]);
            let point = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "Edit" => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .expect("library Edit button");
            for pressed in [true, false] {
                render(vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
            let anchor = collection
                .editing
                .as_ref()
                .and_then(|editor| editor.anchor)
                .expect("clicked Edit button must anchor the editor");
            assert!(anchor.contains(point));
        }
    }

    #[test]
    fn close_button_stays_fixed_while_editor_body_scrolls() {
        let mut library = library();
        let mut collection = CollectionUi::default();
        collection.edit_at(
            1,
            egui::Rect::from_min_size(egui::pos2(10.0, 10.0), vec2(100.0, 20.0)),
        );
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let mut render = |events| {
            time += 0.1;
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(800.0, 420.0),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    collection.editor(ctx, &mut library);
                },
            )
        };
        render(vec![]);
        let before = render(vec![]);
        let position = |output: &egui::FullOutput, label: &str| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => Some(text.pos),
                _ => None,
            })
        };
        let close = position(&before, "×").unwrap();
        let apply = position(&before, "Apply changes").unwrap();
        let body = position(&before, "YOUR LIST, YOUR WAY").unwrap();
        let pointer = body + egui::vec2(20.0, 30.0);
        render(vec![
            egui::Event::PointerMoved(pointer),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -200.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let after = render(vec![]);
        for (label, before) in [("×", close), ("Apply changes", apply)] {
            let after = position(&after, label).expect("fixed editor control");
            assert!(
                (after.x - before.x).abs() <= 1.0 && (after.y - before.y).abs() <= 1.0,
                "{label} moved beyond pixel-rounding tolerance: {before:?} → {after:?}"
            );
        }
        assert_ne!(
            position(&after, "YOUR LIST, YOUR WAY"),
            Some(body),
            "body must actually scroll"
        );
    }

    #[test]
    fn left_close_button_discards_draft_and_cancel_button_is_absent() {
        let mut library = library();
        let before = library.to_json().unwrap();
        let mut collection = CollectionUi::default();
        collection.edit(1);
        let ctx = egui::Context::default();
        let _ = crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
            collection.editor(ctx, &mut library);
        });
        collection
            .editing
            .as_mut()
            .unwrap()
            .draft
            .as_mut()
            .unwrap()
            .notes = "Discard this draft".into();
        let mut render = |events| {
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    collection.editor(ctx, &mut library);
                },
            )
        };
        render(vec![]);
        let output = render(vec![]);
        let text_rect = |label: &str| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => {
                    Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                }
                _ => None,
            })
        };
        let close = text_rect("×").unwrap();
        let border = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect)
                    if rect.rect.width() < 60.0
                        && rect.stroke.width > 0.0
                        && rect.rect.contains(close.center()) =>
                {
                    Some(rect.rect)
                }
                _ => None,
            })
            .expect("close button border");
        assert!(
            (border.width() - border.height()).abs() < 0.1,
            "close button must be square: {border:?}"
        );
        assert!(close.right() < text_rect("Edit library entry").unwrap().left());
        assert!(text_rect("Cancel").is_none());
        let pointer = close.center();
        for pressed in [true, false] {
            render(vec![
                egui::Event::PointerMoved(pointer),
                egui::Event::PointerButton {
                    pos: pointer,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        assert!(!collection.is_editing());
        assert_eq!(library.to_json().unwrap(), before);
    }

    #[test]
    fn editor_opens_by_its_button_and_repositions_on_the_next_open() {
        let mut library = library();
        let mut collection = CollectionUi::default();
        let ctx = egui::Context::default();
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1560.0, 1000.0));
        ctx.global_style_mut(|style| style.spacing.default_area_size.y = 2000.0);
        for x in [850.0, 200.0] {
            let anchor = egui::Rect::from_min_size(egui::pos2(x, 100.0), egui::vec2(150.0, 32.0));
            collection.edit_at(1, anchor);
            for _ in 0..2 {
                let _ = crate::frontend::tests::run_pass(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(bounds),
                        ..Default::default()
                    },
                    |ctx| {
                        collection.editor(ctx, &mut library);
                    },
                );
            }
            let rect = ctx
                .memory(|memory| memory.area_rect(egui::Id::unique("collection-editor")))
                .unwrap();
            assert!(
                (rect.left() - x).abs() < 2.0,
                "editor did not open by its button: {rect:?}"
            );
            assert!((rect.top() - (anchor.bottom() + 8.0)).abs() < 2.0);
            assert!(bounds.contains_rect(rect));
            collection.finish_editor(&mut library, false);
        }
    }

    #[test]
    fn unanchored_editor_is_centered_on_its_first_open() {
        let mut library = library();
        let mut collection = CollectionUi::default();
        collection.edit(1);
        let ctx = egui::Context::default();
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1560.0, 1000.0));
        for _ in 0..3 {
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(bounds),
                    ..Default::default()
                },
                |ctx| {
                    collection.editor(ctx, &mut library);
                },
            );
        }
        let rect = ctx
            .memory(|memory| memory.area_rect(egui::Id::unique("collection-editor")))
            .unwrap();
        assert!(
            rect.center().distance(bounds.center()) < 2.0,
            "unanchored editor must not default to the sidebar: {rect:?}"
        );
        assert!(bounds.contains_rect(rect));
    }

    #[test]
    fn notes_only_editor_save_preserves_sync_updates_received_while_open() {
        let mut library = Library {
            entries: vec![manga_entry(1, "Manga")],
            ..Default::default()
        };
        let mut collection = CollectionUi::default();
        collection.edit(1);
        assert!(!render_editor(&mut collection, &mut library));
        let original_revision = library.entry(1).unwrap().revision;
        let current = library.entry_mut(1).unwrap();
        current.progress = 50;
        current.volume_progress = 5;
        current.status = ListStatus::Paused;
        current.score = 8.5;
        current.notes = "Remote notes".into();
        current.favorite = true;
        current.sync_disabled = true;
        current.last_watched_at = Some(42);
        assert_eq!(current.revision, original_revision);
        collection
            .editing
            .as_mut()
            .unwrap()
            .draft
            .as_mut()
            .unwrap()
            .notes = "Local notes".into();

        assert!(collection.finish_editor(&mut library, true));
        let saved = library.entry(1).unwrap();
        assert_eq!((saved.progress, saved.volume_progress), (50, 5));
        assert_eq!((saved.status, saved.score), (ListStatus::Paused, 8.5));
        assert!(saved.favorite && saved.sync_disabled);
        assert_eq!(saved.last_watched_at, Some(42));
        assert_eq!(saved.notes, "Local notes");
        assert_eq!(saved.revision, original_revision + 1);
        assert!(saved.dirty && !saved.pending_sync());
    }

    #[test]
    fn unchanged_or_reverted_drafts_preserve_same_revision_sync_updates_exactly() {
        for dirty in [false, true] {
            let mut current = manga_entry(1, "Manga");
            let mut draft = Draft::new(&current);
            // Returning to the original value is not a local edit to apply.
            draft.progress += 1;
            draft.progress -= 1;
            draft.notes = "Temporary local notes".into();
            draft.notes = current.notes.clone();
            current.progress = 60;
            current.volume_progress = 6;
            current.status = ListStatus::Completed;
            current.score = 9.0;
            current.notes = "Remote notes".into();
            current.favorite = true;
            current.sync_disabled = true;
            current.last_watched_at = Some(42);
            current.updated_at = 200;
            current.dirty = dirty;
            assert_eq!(current.revision, draft.original.revision);
            let before = serde_json::to_value(&current).unwrap();

            assert!(!draft.apply(&mut current));
            assert_eq!(serde_json::to_value(&current).unwrap(), before);
        }
    }

    #[test]
    fn edited_manga_progress_merges_per_field_and_normalizes_against_current_totals() {
        for (chapters, volumes, expected_chapters, expected_volumes, stamps, changed) in [
            (Some(999), None, 80, 8, true, true),
            (None, Some(999), 50, 9, true, true),
            (Some(999), Some(999), 80, 9, true, true),
            (Some(25), Some(4), 25, 4, false, true),
            (Some(50), Some(8), 50, 8, false, false),
        ] {
            let mut current = manga_entry(1, "Manga");
            let mut draft = Draft::new(&current);
            if let Some(chapters) = chapters {
                draft.progress = chapters;
            }
            if let Some(volumes) = volumes {
                draft.volume_progress = volumes;
            }
            // The remote merge preserves the revision but updates totals too.
            current.chapters = Some(80);
            current.volumes = Some(9);
            current.progress = 50;
            current.volume_progress = 8;
            current.last_watched_at = Some(42);
            current.notes = "Remote notes".into();
            let revision = current.revision;
            assert_eq!(revision, draft.original.revision);
            let before = zanui::backend::cache::storage::now();

            assert_eq!(draft.apply(&mut current), changed);
            assert_eq!(
                (current.progress, current.volume_progress),
                (expected_chapters, expected_volumes)
            );
            assert_eq!((current.chapters, current.volumes), (Some(80), Some(9)));
            assert_eq!(current.notes, "Remote notes");
            assert_eq!(current.revision, revision + u64::from(changed));
            assert_eq!(current.dirty, changed);
            if stamps {
                assert!(
                    (before..=zanui::backend::cache::storage::now())
                        .contains(&current.last_watched_at.unwrap())
                );
            } else {
                assert_eq!(current.last_watched_at, Some(42));
            }
        }
    }

    #[test]
    fn manga_drafts_normalize_chapters_and_volumes_and_stamp_only_increases() {
        for (chapters, volumes, expected_chapters, expected_volumes, stamps) in [
            (4, 1, 4, 1, true),
            (3, 2, 3, 2, true),
            (200, 200, 100, 10, true),
            (3, 1, 3, 1, false),
            (2, 0, 2, 0, false),
        ] {
            let mut saved = manga_entry(1, "Manga");
            saved.last_watched_at = Some(42);
            saved.sync_disabled = true;
            let mut draft = Draft::new(&saved);
            draft.progress = chapters;
            draft.volume_progress = volumes;
            let before = zanui::backend::cache::storage::now();
            let changed = draft.apply(&mut saved);
            assert_eq!(
                (saved.progress, saved.volume_progress),
                (expected_chapters, expected_volumes)
            );
            assert_eq!(changed, (chapters, volumes) != (3, 1));
            assert_eq!(saved.revision, 7 + u64::from(changed));
            assert_eq!(saved.dirty, changed);
            assert!(!saved.pending_sync());
            if stamps {
                assert!(
                    (before..=zanui::backend::cache::storage::now())
                        .contains(&saved.last_watched_at.unwrap())
                );
            } else {
                assert_eq!(saved.last_watched_at, Some(42));
            }
            assert!(!Draft::new(&saved).apply(&mut saved));
        }
        let mut saved = manga_entry(1, "Finished manga");
        saved.progress = 100;
        saved.volume_progress = 10;
        saved.last_watched_at = Some(42);
        let mut draft = Draft::new(&saved);
        draft.progress = u32::MAX;
        draft.volume_progress = u32::MAX;
        assert!(!draft.apply(&mut saved));
        assert_eq!(saved.last_watched_at, Some(42));
    }

    #[test]
    fn manga_completion_only_fills_known_totals_on_explicit_status_choice() {
        let mut saved = manga_entry(1, "Manga");
        saved.status = ListStatus::Completed;
        assert!(!Draft::new(&saved).apply(&mut saved));
        let mut draft = Draft::new(&saved);
        draft.notes = "Partial recorded history".into();
        assert!(draft.apply(&mut saved));
        assert_eq!((saved.progress, saved.volume_progress), (3, 1));
        let mut draft = Draft::new(&saved);
        draft.choose_media_status(ListStatus::Completed, &saved);
        assert_eq!((draft.progress, draft.volume_progress), (100, 10));
        assert!(draft.apply(&mut saved));
        assert!(saved.last_watched_at.is_some());
        saved.chapters = None;
        saved.volumes = None;
        let mut draft = Draft::new(&saved);
        draft.progress = 9;
        draft.volume_progress = 2;
        draft.choose_media_status(ListStatus::Completed, &saved);
        assert_eq!((draft.progress, draft.volume_progress), (9, 2));
        draft.status = ListStatus::Watching;
        draft.advance_progress(saved.progress_total());
        assert_eq!((draft.progress, draft.status), (10, ListStatus::Watching));
        saved.chapters = Some(11);
        draft.advance_progress(saved.progress_total());
        assert_eq!((draft.progress, draft.status), (11, ListStatus::Completed));
        assert_eq!(
            draft.volume_progress, 2,
            "chapter increments do not infer volumes"
        );
    }

    #[test]
    fn progress_appears_below_status_for_anime_and_manga() {
        let anime = library().entry(1).unwrap().clone();
        for (entry, progress_label) in [
            (anime, "Episodes watched"),
            (manga_entry(2, "Manga"), "Chapters read"),
        ] {
            let ctx = egui::Context::default();
            let mut draft = Draft::new(&entry);
            let output = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(800.0, 1200.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        egui::CentralPanel::default()
                            .show(ui, |ui| view::body(ui, &entry, &mut draft));
                    });
                },
            );
            let position = |label: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos),
                        _ => None,
                    })
                    .unwrap()
            };
            let status = position("Status");
            let progress = position(progress_label);
            assert!(progress.y > status.y && (progress.x - status.x).abs() < 2.0);
        }
    }

    #[test]
    fn manga_editor_volume_click_remains_a_draft_until_explicit_apply() {
        for width in [280.0, 800.0] {
            let ctx = egui::Context::default();
            let mut saved = manga_entry(1, "Manga");
            let before = serde_json::to_value(&saved).unwrap();
            let mut draft = Draft::new(&saved);
            let mut draw = |events| {
                crate::frontend::tests::run_pass(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(width, 1200.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                let right = ui.max_rect().right();
                                view::body(ui, &saved, &mut draft);
                                assert!(ui.min_rect().right() <= right + 1.0);
                            });
                        });
                    },
                )
            };
            let output = draw(vec![]);
            let labels: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.text()),
                    _ => None,
                })
                .collect();
            for label in ["Reading", "Chapters read", "Volumes read", "+1 chapter"] {
                assert!(labels.contains(&label), "missing {label} at {width}px");
            }
            let point = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "+1 volume" => {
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
            assert_eq!(draft.volume_progress, 2);
            assert_eq!(serde_json::to_value(&saved).unwrap(), before);
            assert!(draft.apply(&mut saved));
            assert_eq!(saved.volume_progress, 2);
            assert!(saved.last_watched_at.is_some());
        }
    }

    #[test]
    fn manga_quick_controls_hide_volumes_and_preserve_volume_progress() {
        let ctx = egui::Context::default();
        let mut collection = CollectionUi::default();
        let mut library = Library {
            entries: vec![manga_entry(1, "Manga")],
            ..Default::default()
        };
        let mut changed = false;
        let mut draw = |events| {
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            changed |= collection.quick_controls(ui, &mut library, 1);
                        });
                    });
                },
            )
        };
        let output = draw(vec![]);
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        assert!(labels.contains(&"3 / 100 chapters read"));
        assert!(
            !labels
                .iter()
                .any(|label| label.contains("episode") || label.to_lowercase().contains("volume"))
        );
        let point = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "+1 chapter" => {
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
        assert!(changed);
        let saved = library.entry(1).unwrap();
        assert_eq!(
            (saved.progress, saved.volume_progress, saved.revision),
            (4, 1, 8)
        );
        assert_eq!(saved.status, ListStatus::Watching);
        assert!(saved.last_watched_at.is_some() && saved.pending_sync());
    }

    #[test]
    fn final_episode_completes_the_entry_without_overflow_or_unknown_total_completion() {
        let mut saved = entry(1, "Test");
        saved.status = ListStatus::Watching;
        saved.progress = 10;
        saved.episodes = Some(12);
        let mut draft = Draft::new(&saved);
        draft.advance_progress(Some(12));
        assert_eq!((draft.progress, draft.status), (11, ListStatus::Watching));
        draft.advance_progress(Some(12));
        assert_eq!((draft.progress, draft.status), (12, ListStatus::Completed));
        draft.advance_progress(Some(12));
        assert_eq!(draft.progress, 12);
        assert!(draft.apply(&mut saved));
        assert_eq!(saved.status, ListStatus::Completed);
        assert!(saved.dirty);
        for total in [None, Some(0)] {
            let mut draft = Draft::new(&saved);
            draft.status = ListStatus::Watching;
            draft.progress = 11;
            draft.advance_progress(total);
            assert_eq!((draft.progress, draft.status), (12, ListStatus::Watching));
            draft.progress = u32::MAX;
            draft.advance_progress(total);
            assert_eq!(draft.progress, u32::MAX);
        }
    }

    #[test]
    fn quick_controls_render_without_changes_and_save_episode_increment() {
        let mut library = library();
        let mut collection = CollectionUi::default();
        let before = library.to_json().unwrap();
        let progress = library.entry(1).unwrap().progress;
        let revision = library.entry(1).unwrap().revision;
        let ctx = egui::Context::default();
        let output = crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    assert!(!collection.quick_controls(ui, &mut library, 1));
                });
            });
        });
        assert_eq!(library.to_json().unwrap(), before);
        let pointer = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == "+1 episode" => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        let mut changed = false;
        for pressed in [true, false] {
            let _ = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    events: vec![
                        egui::Event::PointerMoved(pointer),
                        egui::Event::PointerButton {
                            pos: pointer,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            changed |= collection.quick_controls(ui, &mut library, 1);
                        });
                    });
                },
            );
        }
        assert!(changed);
        let saved = library.entry(1).unwrap();
        assert_eq!(saved.progress, progress + 1);
        assert_eq!(saved.revision, revision + 1);
        assert!(saved.dirty);
    }

    #[test]
    fn quick_controls_decrement_preserves_status_and_watch_time_and_zero_is_noop() {
        let mut library = library();
        library.entry_mut(1).unwrap().status = ListStatus::Completed;
        library.entry_mut(1).unwrap().last_watched_at = Some(42);
        for progress in [1, 0] {
            library.entry_mut(1).unwrap().progress = progress;
            let mut collection = CollectionUi::default();
            let before = library.to_json().unwrap();
            let progress = library.entry(1).unwrap().progress;
            let revision = library.entry(1).unwrap().revision;
            let ctx = egui::Context::default();
            let output = crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        assert!(!collection.quick_controls(ui, &mut library, 1));
                    });
                });
            });
            assert_eq!(library.to_json().unwrap(), before);
            let pointer = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == "-1 episode" => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap();
            let mut changed = false;
            for pressed in [true, false] {
                let _ = crate::frontend::tests::run_pass(
                    &ctx,
                    egui::RawInput {
                        events: vec![
                            egui::Event::PointerMoved(pointer),
                            egui::Event::PointerButton {
                                pos: pointer,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                changed |= collection.quick_controls(ui, &mut library, 1);
                            });
                        });
                    },
                );
            }
            assert_eq!(changed, progress > 0);
            let saved = library.entry(1).unwrap();
            assert_eq!(saved.progress, progress.saturating_sub(1));
            assert_eq!(saved.status, ListStatus::Completed);
            assert_eq!(saved.last_watched_at, Some(42));
            assert_eq!(saved.revision, revision + u64::from(progress > 0));
            assert!(saved.dirty);
        }
    }

    #[test]
    fn draft_decrement_click_is_deferred_and_disabled_at_zero() {
        for progress in [1, 0] {
            let mut saved = entry(1, "Test");
            saved.progress = progress;
            saved.status = ListStatus::Completed;
            saved.last_watched_at = Some(42);
            let revision = saved.revision;
            let mut draft = Draft::new(&saved);
            let ctx = egui::Context::default();
            let mut render = |events| {
                crate::frontend::tests::run_pass(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(300.0, 900.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                view::body(ui, &saved, &mut draft);
                                assert!(ui.min_rect().right() <= ui.max_rect().right() + 1.0);
                            });
                        });
                    },
                )
            };
            let output = render(vec![]);
            let point = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "-1 episode" => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap();
            for pressed in [true, false] {
                render(vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
            assert_eq!(saved.progress, progress);
            assert_eq!(saved.revision, revision);
            assert_eq!(draft.progress, progress.saturating_sub(1));
            assert_eq!(draft.apply(&mut saved), progress > 0);
            assert_eq!(saved.status, ListStatus::Completed);
            assert_eq!(saved.last_watched_at, Some(42));
            assert_eq!(saved.revision, revision + u64::from(progress > 0));
        }
    }

    #[test]
    fn editor_cancel_and_missing_entry_never_modify_the_library() {
        let mut library = library();
        let before = library.to_json().unwrap();
        let mut collection = CollectionUi::default();
        collection.edit(1);
        assert!(!render_editor(&mut collection, &mut library));
        let draft = collection.editing.as_mut().unwrap().draft.as_mut().unwrap();
        draft.notes = "Discard me".into();
        draft.favorite = true;
        draft.choose_status(ListStatus::Completed, Some(12));
        assert!(!collection.finish_editor(&mut library, false));
        assert_eq!(library.to_json().unwrap(), before);
        collection.edit(999);
        assert!(!render_editor(&mut collection, &mut library));
        assert!(collection.editing.is_none());
        assert_eq!(library.to_json().unwrap(), before);
    }

    #[test]
    fn editor_applies_a_normalized_draft_once_and_noop_save_is_clean() {
        let mut library = library();
        let mut collection = CollectionUi::default();
        collection.edit(1);
        render_editor(&mut collection, &mut library);
        let draft = collection.editing.as_mut().unwrap().draft.as_mut().unwrap();
        draft.progress = 999;
        draft.score = 20.0;
        draft.notes = "Keep this".into();
        draft.favorite = true;
        assert!(collection.finish_editor(&mut library, true));
        let saved = library.entry(1).unwrap();
        assert_eq!((saved.progress, saved.score, saved.revision), (12, 10.0, 8));
        assert!(saved.dirty && saved.favorite);
        assert_eq!(saved.notes, "Keep this");
        collection.edit(1);
        render_editor(&mut collection, &mut library);
        assert!(!collection.finish_editor(&mut library, true));
        assert_eq!(library.entry(1).unwrap().revision, 8);
    }

    #[test]
    fn draft_stamps_only_normalized_episode_increases() {
        for previous_time in [None, Some(42)] {
            for (progress, expected_progress, stamps) in
                [(4, 4, true), (999, 12, true), (3, 3, false), (2, 2, false)]
            {
                let mut entry = entry(1, "Alpha");
                entry.last_watched_at = previous_time;
                let mut draft = Draft::new(&entry);
                draft.progress = progress;
                let before = zanui::backend::cache::storage::now();
                draft.apply(&mut entry);
                assert_eq!(entry.progress, expected_progress);
                if stamps {
                    assert!(
                        (before..=zanui::backend::cache::storage::now())
                            .contains(&entry.last_watched_at.unwrap())
                    );
                } else {
                    assert_eq!(entry.last_watched_at, previous_time);
                }
                let watched_at = entry.last_watched_at;
                assert!(!Draft::new(&entry).apply(&mut entry));
                assert_eq!(entry.last_watched_at, watched_at);
            }
        }
        let mut entry = entry(1, "Alpha");
        entry.progress = 12;
        entry.last_watched_at = Some(42);
        let mut draft = Draft::new(&entry);
        draft.progress = 999;
        assert!(!draft.apply(&mut entry));
        assert_eq!(entry.last_watched_at, Some(42));
    }

    #[test]
    fn non_progress_draft_edits_preserve_watch_time() {
        for previous_time in [None, Some(42)] {
            for edit in ["notes", "score", "favorite", "status"] {
                let mut entry = entry(1, "Alpha");
                entry.last_watched_at = previous_time;
                let mut draft = Draft::new(&entry);
                match edit {
                    "notes" => draft.notes = "Notes only".into(),
                    "score" => draft.score = 8.5,
                    "favorite" => draft.favorite = true,
                    "status" => draft.status = ListStatus::Paused,
                    _ => unreachable!(),
                }
                assert!(draft.apply(&mut entry));
                assert_eq!(entry.last_watched_at, previous_time);
            }
        }
    }

    #[test]
    fn compact_editor_exclusion_checkbox_is_explicitly_applied() {
        let mut entry = entry(1, "Alpha");
        let mut draft = Draft::new(&entry);
        let ctx = egui::Context::default();
        let mut render = |events| {
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(320.0, 1000.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        egui::CentralPanel::default()
                            .show(ui, |ui| view::body(ui, &entry, &mut draft));
                    });
                },
            )
        };
        let output = render(vec![]);
        let checkbox = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == "Exclude from sync" => {
                    Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                }
                _ => None,
            })
            .expect("compact editor must expose exclusion");
        assert!(checkbox.right() <= 320.0);
        for pressed in [true, false] {
            render(vec![
                egui::Event::PointerMoved(checkbox.center()),
                egui::Event::PointerButton {
                    pos: checkbox.center(),
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        assert!(draft.sync_disabled);
        assert!(
            !entry.sync_disabled,
            "checkbox must remain a draft until Apply"
        );
        assert!(draft.apply(&mut entry));
        assert!(entry.sync_disabled);
    }

    #[test]
    fn exclusion_draft_is_local_invalidates_old_uploads_and_preserves_pending_edits() {
        for dirty in [false, true] {
            let mut entry = entry(1, "Alpha");
            entry.dirty = dirty;
            let mut draft = Draft::new(&entry);
            draft.sync_disabled = true;
            assert!(draft.apply(&mut entry));
            assert!(entry.sync_disabled);
            assert_eq!(entry.dirty, dirty);
            assert_eq!(entry.revision, 8);
            assert_eq!(entry.updated_at, 100);
            assert!(!Draft::new(&entry).apply(&mut entry));
            let mut draft = Draft::new(&entry);
            draft.notes = "Pending local edit".into();
            assert!(draft.apply(&mut entry));
            assert!(entry.dirty && !entry.pending_sync());
            let mut draft = Draft::new(&entry);
            draft.sync_disabled = false;
            assert!(draft.apply(&mut entry));
            assert!(entry.pending_sync());
        }
    }

    #[test]
    fn favorite_only_save_is_local_and_preserves_pending_sync_tokens() {
        for dirty in [false, true] {
            let mut entry = entry(1, "Alpha");
            entry.dirty = dirty;
            let mut draft = Draft::new(&entry);
            draft.favorite = true;
            assert!(draft.apply(&mut entry));
            assert!(entry.favorite);
            assert_eq!(entry.dirty, dirty);
            assert_eq!(entry.revision, 7);
            assert_eq!(entry.updated_at, 100);
        }
    }

    #[test]
    fn completed_only_fills_progress_on_explicit_status_choice() {
        let mut entry = entry(1, "Alpha");
        entry.status = ListStatus::Completed;
        assert!(!Draft::new(&entry).apply(&mut entry));
        assert_eq!(entry.progress, 3);
        let mut draft = Draft::new(&entry);
        draft.notes = "A completed title with partial recorded progress".into();
        assert!(draft.apply(&mut entry));
        assert_eq!(entry.progress, 3);
        let mut draft = Draft::new(&entry);
        draft.choose_status(ListStatus::Completed, entry.episodes);
        assert_eq!(draft.progress, 12);
        assert!(draft.apply(&mut entry));
        assert_eq!(entry.progress, 12);
        let mut draft = Draft::new(&entry);
        draft.progress = 2;
        draft.choose_status(ListStatus::Completed, None);
        assert_eq!(draft.progress, 2);
    }
    #[test]
    fn show_defers_the_editor_and_escape_discards_the_draft() {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap(),
        );
        let mut images = Images::new(runtime);
        let mut library = library();
        let before = library.to_json().unwrap();
        let mut collection = CollectionUi::default();
        collection.edit(1);
        let ctx = egui::Context::default();
        let _ = crate::frontend::tests::run_pass(&ctx, egui::RawInput::default(), |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    collection.show(ui, &mut library, &mut images);
                });
            });
            assert!(collection.editing.as_ref().unwrap().draft.is_none());
            assert!(!collection.editor(ctx, &mut library));
        });
        collection
            .editing
            .as_mut()
            .unwrap()
            .draft
            .as_mut()
            .unwrap()
            .notes = "Unsaved".into();
        let _ = crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |_| {});
                });
                assert!(!collection.editor(ctx, &mut library));
            },
        );
        assert!(collection.editing.is_none());
        assert_eq!(library.to_json().unwrap(), before);
    }

    #[test]
    fn compact_editor_renders_long_titles_and_notes_without_mutation() {
        let mut library = library();
        library.entries[0].title = "A long anime title with a subtitle ".repeat(6);
        library.entries[0].notes = "Notes remain a draft until Apply is chosen. ".repeat(12);
        let before = library.to_json().unwrap();
        let mut collection = CollectionUi::default();
        collection.edit(1);
        let ctx = egui::Context::default();
        for width in [260.0, 320.0, 640.0] {
            let _ = crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(width, 900.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        egui::CentralPanel::default().show(ui, |_| {});
                    });
                    assert!(!collection.editor(ctx, &mut library));
                },
            );
        }
        assert!(!collection.finish_editor(&mut library, false));
        assert_eq!(library.to_json().unwrap(), before);
    }
}
