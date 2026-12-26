//! Deferred entry editor and normalized, explicitly applied drafts.

mod view;

use crate::frontend::{
    i18n::tr,
    widgets::progress_stepper::{Step, StepButton},
};
use eframe::egui::{self, RichText};
use zanui::backend::library::{Entry, Library, ListStatus, SyncFields};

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
        let mut fields = SyncFields::NONE;
        for (changed, field) in [
            (next.status != entry.status, SyncFields::STATUS),
            (next.progress != entry.progress, SyncFields::PROGRESS),
            (
                next.volume_progress != entry.volume_progress,
                SyncFields::VOLUME_PROGRESS,
            ),
            (
                next.score.to_bits() != entry.score.to_bits(),
                SyncFields::SCORE,
            ),
            (next.notes != entry.notes, SyncFields::NOTES),
        ] {
            if changed {
                fields |= field;
            }
        }
        if self.sync_disabled != self.original.sync_disabled {
            next.set_sync_disabled(self.sync_disabled);
        }
        let changed = !fields.is_empty()
            || next.favorite != entry.favorite
            || next.sync_disabled != entry.sync_disabled;
        if changed {
            if !fields.is_empty() {
                next.mark_dirty(fields);
            }
            *entry = next;
        }
        changed
    }
}

fn progress_step_labels(manga: bool) -> (&'static str, &'static str) {
    if manga {
        (tr!(editor_chapter_decrement), tr!(editor_chapter_increment))
    } else {
        (tr!(editor_episode_decrement), tr!(editor_episode_increment))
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
        let (decrement, increment) = progress_step_labels(manga);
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

        let width = (ctx.content_rect().width() - 64.0).clamp(160.0, 460.0);
        let id = egui::Id::unique(if entry.is_manual() {
            "manual-collection-editor"
        } else {
            "collection-editor"
        });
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
        match opening_at {
            Some(anchor) if !editor.positioned => {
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
            Some(_) => {}
            None => area = area.anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO),
        }
        let modal = egui::Modal::new(id)
            .area(area)
            .backdrop_color(egui::Color32::TRANSPARENT)
            .frame(editor_frame(glass))
            .show(ctx, |ui| {
                if glass {
                    widgets::match_background(ui);
                }
                let sizing_pass = ui.is_sizing_pass();
                ui.set_width(width);
                let cancel = view::header(ui);
                ui.separator();
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .id_salt("collection-editor-body")
                    .scroll_source(egui::scroll_area::ScrollSource::ALL)
                    .max_height((ctx.content_rect().height() - 200.0).max(80.0))
                    .show(ui, |ui| view::body(ui, entry, draft));
                (sizing_pass, cancel, view::footer(ui, entry.is_manual()))
            });
        let (sizing_pass, cancel, ref actions) = modal.inner;
        if !sizing_pass {
            editor.positioned = true;
        }
        // The first sizing pass may not yet register this as the top modal.
        let escape = !modal.any_popup_open
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        if cancel || escape || modal.should_close() {
            return self.finish_editor(library, false);
        }
        if actions.remove {
            self.removal_requested = Some(editor.id);
            return self.finish_editor(library, false);
        }
        actions.apply && self.finish_editor(library, true)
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
mod tests;
