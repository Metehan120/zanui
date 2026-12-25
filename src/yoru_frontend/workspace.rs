//! Native workspace screens using the same stores as the egui frontend.

use super::{Context, Route, action, column, heading, label, row};
use crate::yoru_frontend::i18n::tr;
use crate::yoru_frontend::{chrome::page_inset, theme};
use std::{collections::VecDeque, sync::Mutex};
use tokio::{runtime::Handle, sync::oneshot};
use yoru::{
    NodeId, Ui,
    layout::Padding,
    utils::{Size, Vec2},
    widgets::{ScrollArea, ScrollAreaHandle, TextInputHandle},
};
use zanui::backend::cache::AnimePage;

mod account;
pub(super) use account::{
    embedded_sign_in, profile_of as account_profile, saved_viewer as account_viewer,
};
mod backups;
mod library;
pub(super) use library::{ProgressStep, card};
mod palette;
mod settings;
mod statistics;
pub(super) mod sync;

const PAGE_TOP: f32 = 26.0;
const PAGE_GAP: f32 = 12.0;

/// Saves the settings that differ and applies them. False if none do.
pub(super) use settings::backdrop_label;

pub(super) fn save_settings(
    cx: &Context,
    before: &zanui::backend::settings::Settings,
    after: &zanui::backend::settings::Settings,
) -> Result<bool, String> {
    settings::commit(cx, before, after)
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, parent: NodeId, route: &Route) {
    if let &Route::ManualDetail(id) = route {
        return mount_in(ui, cx, parent, |ui, cx, area| {
            library::mount_manual_title(ui, cx, area, id);
        });
    }
    if *route == Route::Settings {
        return settings::mount(ui, cx, parent);
    }
    let mount_page: fn(&mut Ui, &Context, ScrollAreaHandle) = match route {
        Route::Library => |ui, cx, area| library::mount(ui, cx, area, library::Shelf::Catalog),
        Route::ManualLibrary => |ui, cx, area| library::mount(ui, cx, area, library::Shelf::Manual),
        Route::Statistics => statistics::mount,
        Route::Account => account::mount,
        _ => return,
    };
    mount_in(ui, cx, parent, mount_page);
}

fn mount_in(
    ui: &mut Ui,
    cx: &Context,
    parent: NodeId,
    mount_page: impl FnOnce(&mut Ui, &Context, ScrollAreaHandle),
) {
    ui.child_of(parent, |ui| {
        let inset = page_inset(ui.window_size().x());
        let area = ScrollArea::new(Size::Fill, Size::Fill)
            .padding(Padding {
                top: PAGE_TOP,
                bottom: 24.0,
                left: inset,
                right: inset,
            })
            .gap(PAGE_GAP)
            .scroll_bar(true)
            .build(ui, |_| {});
        crate::yoru_frontend::drag_scroll::vertical(area.root);
        mount_page(ui, &cx.clipped_to(area.root), area);
    });
}

/// Mounts the library action inside a detail page. The controls and their result
/// are scoped to the parent, but saves already submitted continue on navigation.
pub(super) fn mount_detail_add(
    ui: &mut Ui,
    cx: &Context,
    parent: NodeId,
    quick: NodeId,
    page: &AnimePage,
) {
    library::mount_detail_add(ui, cx, parent, quick, page);
}

fn screen(ui: &mut Ui, area: ScrollAreaHandle, title: &str, content: impl FnOnce(&mut Ui)) {
    area.clear(ui);
    area.scroll_to(ui, Vec2::ZERO);
    area.add(ui, |ui| {
        heading(ui, title);
        content(ui);
    });
}

const FIELD_WIDTH: f32 = 260.0;

fn input(ui: &mut Ui, caption: &str, value: &str, multiline: bool) -> TextInputHandle {
    label(ui, caption);
    let field = theme::input(FIELD_WIDTH).multiline(multiline).build(ui);
    if !value.is_empty() {
        field.set_text(ui, value);
    }
    field
}

type Job = Box<dyn FnOnce() + Send>;

struct Queue(Mutex<Option<VecDeque<Job>>>);

static LIBRARY_IO: Queue = Queue(Mutex::new(None));
static ACCOUNT_IO: Queue = Queue(Mutex::new(None));

/// Submit a library transaction without tying the write to a mounted workspace screen.
pub(super) fn submit_library<T: Send + 'static>(
    runtime: &Handle,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> oneshot::Receiver<Result<T, String>> {
    LIBRARY_IO.submit(runtime, work)
}

impl Queue {
    fn submit<T: Send + 'static>(
        &'static self,
        runtime: &Handle,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) -> oneshot::Receiver<Result<T, String>> {
        let (send, receive) = oneshot::channel();
        let job: Job = Box::new(move || {
            let _ = send.send(work());
        });
        let mut queue = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(queue) = queue.as_mut() {
            queue.push_back(job);
        } else {
            *queue = Some(VecDeque::from([job]));
            // The runtime owns the drain, not the route. Navigation can discard a
            // paint callback, but never a submitted write or its position in the queue.
            runtime.spawn_blocking(move || self.drain());
        }
        receive
    }

    fn drain(&self) {
        loop {
            let job = {
                let mut queue = self.0.lock().unwrap_or_else(|e| e.into_inner());
                match queue.as_mut().and_then(VecDeque::pop_front) {
                    Some(job) => job,
                    None => {
                        *queue = None;
                        return;
                    }
                }
            };
            // A failed job should not strand the ones queued behind it.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
        }
    }
}

pub(super) async fn completed<T>(
    result: oneshot::Receiver<Result<T, String>>,
) -> Result<T, String> {
    result.await.map_err(|_| tr("storage_stopped").to_owned())?
}

fn storage_task<T: Send + 'static>(
    queue: &'static Queue,
    ui: &mut Ui,
    cx: &Context,
    scope: NodeId,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
    apply: impl FnOnce(&mut Ui, Result<T, String>) + 'static,
) {
    let result = queue.submit(cx.runtime.handle(), work);
    cx.task(ui, scope, completed(result), apply);
}

/// Runs `body` and puts a status area under it. The area is hidden until it has a message, and a
/// hidden child takes no room and no gap, so the stack's gap is the only spacing.
pub(super) fn with_notice(ui: &mut Ui, body: impl FnOnce(&mut Ui, NodeId)) {
    ui.stack(
        yoru::layout::StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
        |ui| {
            let inner = ui.stack(
                yoru::layout::StackLayout::vertical(Size::Fill, Size::Auto),
                |_| {},
            );
            let notice = ui.stack(
                yoru::layout::StackLayout::vertical(Size::Fill, Size::Auto),
                |_| {},
            );
            if let Some(mut slot) = ui.stack_mut(notice) {
                slot.visible = false;
            }
            ui.child_of(inner, |ui| body(ui, notice));
        },
    );
}

/// Replaces the status area's content; an empty message hides it again.
pub(super) fn set_notice(ui: &mut Ui, notice: NodeId, message: &str) {
    ui.clear_children(notice);
    if let Some(mut slot) = ui.stack_mut(notice) {
        slot.visible = !message.is_empty();
    }
    if message.is_empty() {
        return;
    }
    ui.child_of(notice, |ui| {
        crate::yoru_frontend::catalog::styled_text_block(ui, message, 13.0, |text| {
            text.color(theme::muted())
        });
    });
}
