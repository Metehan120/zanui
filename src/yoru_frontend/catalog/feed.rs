use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
    time::Duration,
};

use yoru::{NodeId, Ui, layout::GridLayout, raw_elements::frame::Frame, utils::Size};
use zanui::backend::cache::SearchPage;

use super::{
    Context, PageTarget, Update, action, cache_first, cards, label, replace, slot, wrapped,
};
use crate::yoru_frontend::CLEAR;

const PREFETCH_DISTANCE: f32 = 320.0;

/// One retained grid per query. Only the in-flight page can be replaced by a fresher result.
#[derive(Clone)]
struct Feed {
    cx: Context,
    target: PageTarget,
    grid: NodeId,
    summary: NodeId,
    status: NodeId,
    seen: Rc<RefCell<HashSet<usize>>>,
    next: Rc<Cell<Option<i32>>>,
}

pub(super) fn mount(
    ui: &mut Ui,
    cx: &Context,
    root: NodeId,
    scroll: NodeId,
    target: PageTarget,
    refresh: bool,
) {
    replace(ui, root, |ui| {
        let watcher = ui.frame(Frame::new(Size::Fill, Size::Px(0.0), CLEAR));
        let feed = Feed {
            cx: cx.clone(),
            target,
            summary: slot(ui),
            grid: ui.grid(
                GridLayout::new(Size::Fill, Size::Auto)
                    .min_cell(cards::MIN_WIDTH)
                    .gap(cards::GAP),
                |_| {},
            ),
            status: slot(ui),
            seen: Rc::default(),
            next: Rc::default(),
        };
        let view = feed.clone();
        ui.on_update(watcher, move |ui, _| {
            let Some(page) = view.next.get() else {
                return;
            };
            let near_end = ui.frame_mut(scroll).is_some_and(|frame| {
                let g = frame.geometry;
                near_end(g.content.y(), g.scroll.y(), g.size.y())
            });
            if near_end {
                view.next.set(None);
                view.load(ui, page, false);
            }
        });
        feed.load(ui, 1, refresh);
    });
}

fn near_end(content: f32, scroll: f32, viewport: f32) -> bool {
    viewport > 0.0 && content - scroll - viewport <= PREFETCH_DISTANCE
}

impl Feed {
    fn load(&self, ui: &mut Ui, page: i32, refresh: bool) {
        replace(ui, self.status, |ui| {
            label(
                ui,
                if page == 1 {
                    "Loading titles…"
                } else {
                    "Loading more…"
                },
            )
        });
        let feed = self.clone();
        let mut preview = None;
        cache_first(
            ui,
            &self.cx,
            self.status,
            self.target.clone().cached(page),
            self.target.clone().fetch(page, refresh),
            move |ui, update| match update {
                Update::Preview(data) => {
                    preview = Some((data.fetched_at, data.has_next_page, feed.append(ui, &data)));
                    feed.summary(ui, data.has_next_page);
                }
                Update::Finished(Ok(data)) => {
                    match preview.take() {
                        Some((at, _, _)) if at == data.fetched_at && !refresh => (),
                        old => {
                            if let Some((_, _, cards)) = old {
                                let mut seen = feed.seen.borrow_mut();
                                for (id, node) in cards {
                                    seen.remove(&id);
                                    ui.remove_element(node);
                                }
                            }
                            feed.append(ui, &data);
                        }
                    }
                    feed.finish(ui, page, data.has_next_page);
                }
                Update::Finished(Err(error)) => {
                    if let Some((_, has_next, _)) = preview.take() {
                        feed.finish(ui, page, has_next);
                        if !has_next && feed.seen.borrow().is_empty() {
                            feed.failed(ui, page, refresh, &error);
                        }
                    } else {
                        feed.failed(ui, page, refresh, &error);
                    }
                }
            },
        );
    }

    fn append(&self, ui: &mut Ui, data: &SearchPage) -> Vec<(usize, NodeId)> {
        let allow_adult = self.cx.settings.borrow().enable_hentai;
        let width = cards::initial_grid_width(ui.window_size().x());
        let mut added = Vec::new();
        let mut seen = self.seen.borrow_mut();
        ui.child_of(self.grid, |ui| {
            for page in &data.items {
                if (allow_adult || page.is_adult != Some(true)) && seen.insert(page.id) {
                    added.push((page.id, cards::mount(ui, &self.cx, page, Size::Fill, width)));
                }
            }
        });
        added
    }

    fn summary(&self, ui: &mut Ui, has_next: bool) {
        let count = self.seen.borrow().len();
        replace(ui, self.summary, |ui| {
            if count > 0 {
                let tail = if has_next { " · more available" } else { "" };
                super::super::quiet(ui, &format!("{count} titles loaded{tail}"));
            }
        });
    }

    fn finish(&self, ui: &mut Ui, page: i32, has_next: bool) {
        self.summary(ui, has_next);
        ui.clear_children(self.status);
        if let Some(page) = page.checked_add(1).filter(|_| has_next) {
            let next = self.next.clone();
            // Hooks run before layout. Check the scroll extent only after the appended cards lay out.
            ui.after(self.status, Duration::from_millis(16), move |ui, id| {
                next.set(Some(page));
                ui.repaint(id);
            });
        } else if self.seen.borrow().is_empty() {
            ui.child_of(self.status, |ui| label(ui, "No titles found."));
        }
    }

    fn failed(&self, ui: &mut Ui, page: i32, refresh: bool, error: &str) {
        replace(ui, self.status, |ui| {
            let message = if page == 1 {
                "Could not load titles"
            } else {
                "Could not load more titles"
            };
            wrapped(ui, &format!("{message}: {error}"));
            let feed = self.clone();
            action(ui, "Retry", 84.0, move |ui| feed.load(ui, page, refresh));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefetch_requires_layout_and_runs_only_near_the_current_end() {
        assert!(!near_end(0.0, 0.0, 0.0));
        assert!(!near_end(1700.0, 500.0, 700.0));
        assert!(near_end(1700.0, 700.0, 700.0));
        assert!(!near_end(2700.0, 700.0, 700.0));
        assert!(near_end(350.0, 0.0, 700.0));
    }
}
