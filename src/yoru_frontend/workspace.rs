//! Native workspace screens using the backend stores.

use super::{Context, Route, action, column, heading, label, row};
use crate::yoru_frontend::i18n::tr;
use crate::yoru_frontend::{chrome::page_inset, page, theme};
use crossbeam_queue::SegQueue;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::{runtime::Handle, sync::oneshot};
use yoru::{
    NodeId, Ui,
    layout::{Padding, StackLayout},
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
pub(super) use palette::parse_color;
mod settings;
mod statistics;
pub(super) mod sync;

const PAGE_TOP: f32 = page::TOP;
const PAGE_GAP: f32 = page::GAP;

/// Saves the settings that differ and applies them. False if none do.
pub(super) use settings::backdrop_label;

/// A button as wide as its title.
pub(super) use library::Credits;

pub(super) fn fitted_button(ui: &mut Ui, title: &str, click: impl FnMut(&mut Ui) + 'static) {
    settings::button(ui, title, click);
}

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
    let shelf = match route {
        Route::Library => Some(library::Shelf::Catalog),
        Route::ManualLibrary => Some(library::Shelf::Manual),
        _ => None,
    };
    if let Some(shelf) = shelf {
        return ui.child_of(parent, |ui| {
            ui.stack(StackLayout::vertical(Size::Fill, Size::Fill), |ui| {
                let head = page::head(ui);
                // An empty status and its gap come first.
                let area = scroll_area(ui, 4.0);
                library::mount(ui, &cx.clipped_to(area.root), head, area, shelf);
            });
        });
    }
    let mount_page: fn(&mut Ui, &Context, ScrollAreaHandle) = match route {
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
        let area = scroll_area(ui, PAGE_TOP);
        mount_page(ui, &cx.clipped_to(area.root), area);
    });
}

fn scroll_area(ui: &mut Ui, top: f32) -> ScrollAreaHandle {
    let inset = page_inset(ui.window_size().x());
    let area = ScrollArea::new(Size::Fill, Size::Fill)
        .padding(Padding {
            top,
            bottom: page::BOTTOM,
            left: inset,
            right: inset,
        })
        .gap(PAGE_GAP)
        .scroll_bar(true)
        .build(ui, |_| {});
    page::follow_inset(ui, area.content);
    crate::yoru_frontend::drag_scroll::vertical(area.root);
    area
}

/// Mounts the library action inside a detail page. The controls and their result
/// are scoped to the parent, but saves already submitted continue on navigation.
pub(super) fn mount_detail_add(
    ui: &mut Ui,
    cx: &Context,
    parent: NodeId,
    quick: NodeId,
    credits: Credits,
    page: &AnimePage,
) {
    library::mount_detail_add(ui, cx, parent, quick, credits, page);
}

fn screen(ui: &mut Ui, area: ScrollAreaHandle, title: &str, content: impl FnOnce(&mut Ui)) {
    area.clear(ui);
    area.scroll_to(ui, Vec2::ZERO);
    area.add(ui, |ui| {
        page::title(ui, title, "");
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

/// Runs jobs one at a time, in the order they were submitted.
struct Queue {
    jobs: SegQueue<Job>,
    draining: AtomicBool,
}

static LIBRARY_IO: Queue = Queue::new();
static ACCOUNT_IO: Queue = Queue::new();

/// Submit a library transaction without tying the write to a mounted workspace screen.
pub(super) fn submit_library<T: Send + 'static>(
    runtime: &Handle,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> oneshot::Receiver<Result<T, String>> {
    LIBRARY_IO.submit(runtime, work)
}

impl Queue {
    const fn new() -> Self {
        Self {
            jobs: SegQueue::new(),
            draining: AtomicBool::new(false),
        }
    }

    fn submit<T: Send + 'static>(
        &'static self,
        runtime: &Handle,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) -> oneshot::Receiver<Result<T, String>> {
        let (send, receive) = oneshot::channel();
        self.jobs.push(Box::new(move || {
            let _ = send.send(work());
        }));
        // After the push, so that a drain about to stop finds the job.
        if !self.draining.swap(true, Ordering::AcqRel) {
            // The runtime owns the drain, not the route. Navigation can discard a
            // paint callback, but never a submitted write or its position in the queue.
            runtime.spawn_blocking(move || self.drain());
        }
        receive
    }

    fn drain(&self) {
        loop {
            while let Some(job) = self.jobs.pop() {
                // A failed job should not strand the ones queued behind it.
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
            }
            // A swap and not a store: it has to see the jobs of every `submit` that found
            // this drain still running. Those are ours, unless a newer drain took over.
            self.draining.swap(false, Ordering::AcqRel);
            if self.jobs.is_empty() || self.draining.swap(true, Ordering::AcqRel) {
                return;
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn queued_jobs_all_run_one_at_a_time_and_in_order() {
        const JOBS: usize = 500;
        static QUEUE: Queue = Queue::new();
        static SEEN: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());
        static BUSY: AtomicBool = AtomicBool::new(false);

        let submitters: Vec<_> = (0..4)
            .map(|submitter| {
                tokio::spawn(async move {
                    for job in 0..JOBS {
                        let done = QUEUE.submit(&Handle::current(), move || {
                            assert!(!BUSY.swap(true, Ordering::AcqRel));
                            SEEN.lock().unwrap().push((submitter, job));
                            BUSY.store(false, Ordering::Release);
                            Ok(())
                        });
                        // Waiting lets the drain stop, so that the next job has to restart it.
                        if job % 3 == 0 {
                            done.await.unwrap().unwrap();
                        }
                    }
                    let last = QUEUE.submit(&Handle::current(), || Ok(()));
                    last.await.unwrap().unwrap();
                })
            })
            .collect();
        for submitter in submitters {
            tokio::time::timeout(std::time::Duration::from_secs(20), submitter)
                .await
                .expect("a job was stranded")
                .unwrap();
        }
        let seen = SEEN.lock().unwrap();
        for submitter in 0..4 {
            let jobs = seen.iter().filter(|(from, _)| *from == submitter);
            assert!(jobs.map(|(_, job)| *job).eq(0..JOBS));
        }
    }

    #[tokio::test]
    async fn a_panicking_job_does_not_stop_the_queue() {
        static QUEUE: Queue = Queue::new();
        let failed = QUEUE.submit::<()>(&Handle::current(), || panic!("expected by this test"));
        let next = QUEUE.submit(&Handle::current(), || Ok(7));
        assert!(failed.await.is_err());
        assert_eq!(next.await.unwrap(), Ok(7));
    }
}
