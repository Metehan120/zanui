use crate::yoru_frontend::cancel;
use crate::yoru_frontend::i18n::tr;
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
};

use yoru::{NodeId, Ui, layout::GridLayout, raw_elements::frame::Frame, utils::Size};
use zanui::backend::cache::SearchPage;

use super::{
    Context, PageTarget, Update, cards, hidden_genres, hide_slot, label, optional_slot, replace,
    show_slot,
};
use crate::yoru_frontend::{CLEAR, failure, page};

pub(super) mod rail;

use rail::Rail;

/// Between the recommendations on a title's page.
const DETAIL_GAP: f32 = 12.0;

const PREFETCH_DISTANCE: f32 = 320.0;
const PLACEHOLDER_ROWS: usize = 3;

#[derive(Clone)]
enum Surface {
    Grid(NodeId),
    Rail(Rail),
}

/// One retained grid per query. Only the in-flight page can be replaced by a fresher result.
#[derive(Clone)]
struct Feed {
    cx: Context,
    target: PageTarget,
    surface: Surface,
    summary: NodeId,
    status: NodeId,
    seen: Rc<RefCell<HashSet<usize>>>,
    next: Rc<Cell<Option<i32>>>,
    preview: Rc<RefCell<Option<PagePreview>>>,
    placeholders: Rc<RefCell<Vec<NodeId>>>,
    first_load: Rc<Cell<bool>>,
}

struct PagePreview {
    fetched_at: u64,
    has_next: bool,
    cards: Vec<(usize, NodeId)>,
}

pub(super) fn mount(
    ui: &mut Ui,
    cx: &Context,
    root: NodeId,
    scroll: NodeId,
    target: PageTarget,
    refresh: bool,
) -> Rc<Cell<bool>> {
    let first_load = Rc::new(Cell::new(false));
    replace(ui, root, |ui| {
        let watcher = ui.frame(Frame::new(Size::Fill, Size::Px(0.0), CLEAR));
        let summary = optional_slot(ui);
        let (cx, surface) = if matches!(target, PageTarget::Recommendations { .. }) {
            let rail = Rail::mount(ui, cx, 0.0, DETAIL_GAP, false);
            (rail.context(cx), Surface::Rail(rail))
        } else {
            let grid = ui.grid(
                GridLayout::new(Size::Fill, Size::Auto)
                    .min_cell(cards::min_width())
                    .gap(cards::GAP),
                |_| {},
            );
            (cx.clone(), Surface::Grid(grid))
        };
        let feed = Feed {
            cx,
            target,
            summary,
            surface,
            status: optional_slot(ui),
            seen: Rc::default(),
            next: Rc::default(),
            preview: Rc::default(),
            placeholders: Rc::default(),
            first_load: first_load.clone(),
        };
        let view = feed.clone();
        ui.on_update(watcher, move |ui, _| {
            let Some(page) = view.next.get() else {
                return;
            };
            let vertical_end = |ui: &mut Ui| {
                ui.frame_mut(scroll).is_some_and(|frame| {
                    let g = frame.geometry;
                    near_end(g.content.y(), g.scroll.y(), g.size.y())
                })
            };
            let ready = match &view.surface {
                Surface::Rail(rail) if !view.seen.borrow().is_empty() => {
                    !view.cx.modals.is_open() && rail.metrics(ui).is_some_and(|g| g.near_end())
                }
                Surface::Rail(_) => !view.cx.modals.is_open() && vertical_end(ui),
                Surface::Grid(_) => vertical_end(ui),
            };
            if ready {
                view.next.set(None);
                view.load(ui, page, false);
            }
        });
        feed.load(ui, 1, refresh);
    });
    first_load
}

fn near_end(content: f32, scroll: f32, viewport: f32) -> bool {
    viewport > 0.0 && content - scroll - viewport <= PREFETCH_DISTANCE
}

impl Feed {
    fn load(&self, ui: &mut Ui, page: i32, refresh: bool) {
        if page == 1 {
            self.first_load.set(true);
        }
        if page == 1 {
            hide_slot(ui, self.status);
            self.show_placeholders(ui);
        } else {
            show_slot(ui, self.status, |ui| label(ui, tr("loading_more")));
        }
        let feed = self.clone();
        self.target.load(
            ui,
            &self.cx,
            self.status,
            page,
            refresh,
            move |ui, update| match update {
                Update::Preview(data) => {
                    feed.remove_preview(ui);
                    let cards = feed.append(ui, &data);
                    *feed.preview.borrow_mut() = Some(PagePreview {
                        fetched_at: data.fetched_at,
                        has_next: data.has_next_page,
                        cards,
                    });
                    feed.summary(ui, data.has_next_page);
                    hide_slot(ui, feed.status);
                }
                Update::Finished(Ok(data)) => {
                    feed.first_load.set(false);
                    let same = !refresh
                        && feed
                            .preview
                            .borrow()
                            .as_ref()
                            .is_some_and(|p| p.fetched_at == data.fetched_at);
                    if same {
                        feed.preview.borrow_mut().take();
                    } else {
                        feed.remove_preview(ui);
                        feed.append(ui, &data);
                    }
                    feed.finish(ui, page, data.has_next_page);
                }
                Update::Finished(Err(error)) => {
                    feed.first_load.set(false);
                    if cancel::is(&error) {
                        // What was saved is as good as loaded then.
                        let saved = feed.preview.borrow_mut().take();
                        if let Some(saved) = saved {
                            feed.finish(ui, page, saved.has_next);
                            return;
                        }
                    }
                    if feed.preview.borrow().is_some() {
                        feed.cx.notifications.push_event(
                            ui,
                            crate::yoru_frontend::notifications::Event::BackgroundMetadataError,
                            "AniList",
                            failure::reason(&error),
                        );
                    }
                    feed.failed(ui, page, refresh, &error);
                }
            },
        );
    }

    fn show_placeholders(&self, ui: &mut Ui) {
        self.remove_placeholders(ui);
        let cards = match &self.surface {
            Surface::Grid(grid) => {
                let window = ui.window_size().x();
                let mut cards = Vec::new();
                ui.child_of(*grid, |ui| {
                    cards = cards::placeholders(
                        ui,
                        &self.cx,
                        cards::grid_columns(window) * PLACEHOLDER_ROWS,
                        Size::Fill,
                        cards::initial_grid_width(window),
                        |_| true,
                    );
                });
                cards
            }
            Surface::Rail(rail) => rail.placeholders(ui, &self.cx),
        };
        *self.placeholders.borrow_mut() = cards;
    }

    fn remove_placeholders(&self, ui: &mut Ui) {
        for card in self.placeholders.take() {
            ui.remove_element(card);
        }
    }

    fn remove_preview(&self, ui: &mut Ui) {
        let preview = self.preview.borrow_mut().take();
        if let Some(preview) = preview {
            let mut seen = self.seen.borrow_mut();
            for (id, node) in preview.cards {
                seen.remove(&id);
                ui.remove_element(node);
            }
        }
    }

    fn append(&self, ui: &mut Ui, data: &SearchPage) -> Vec<(usize, NodeId)> {
        self.remove_placeholders(ui);
        let allow_adult = self.cx.settings.borrow().enable_hentai;
        // AniList leaves them out of everything else itself.
        let hidden = match self.target {
            PageTarget::Recommendations { .. } => hidden_genres::of(&self.cx.settings.borrow()),
            _ => Vec::new(),
        };
        let (parent, size, width) = match &self.surface {
            Surface::Grid(grid) => (
                *grid,
                Size::Fill,
                cards::initial_grid_width(ui.window_size().x()),
            ),
            Surface::Rail(rail) => {
                let width = cards::shelf_width();
                (rail.viewport.content, Size::Px(width), width)
            }
        };
        let mut added = Vec::new();
        let mut seen = self.seen.borrow_mut();
        ui.child_of(parent, |ui| {
            for page in &data.items {
                if (allow_adult || page.is_adult != Some(true))
                    && !hidden_genres::hides(&hidden, page)
                    && seen.insert(page.id)
                {
                    added.push((page.id, cards::mount(ui, &self.cx, page, size, width)));
                }
            }
        });
        if let Surface::Rail(rail) = &self.surface {
            rail.set_height(
                ui,
                if seen.is_empty() {
                    0.0
                } else {
                    cards::height(width)
                },
            );
            rail.settle(ui);
        }
        added
    }

    fn summary(&self, ui: &mut Ui, has_next: bool) {
        if matches!(self.surface, Surface::Rail(_)) {
            return;
        }
        let count = self.seen.borrow().len();
        if count == 0 {
            hide_slot(ui, self.summary);
            return;
        }
        show_slot(ui, self.summary, |ui| {
            let tail = if has_next {
                tr("more_titles_available")
            } else {
                ""
            };
            super::super::quiet(
                ui,
                &format!(
                    "{}{tail}",
                    tr("titles_loaded").replace("{}", &count.to_string())
                ),
            );
        });
    }

    fn finish(&self, ui: &mut Ui, page: i32, has_next: bool) {
        self.summary(ui, has_next);
        hide_slot(ui, self.status);
        if let Some(page) = page.checked_add(1).filter(|_| has_next) {
            let next = self.next.clone();
            // Check the scroll extent once the appended cards have been laid out.
            crate::yoru_frontend::motion::after_layout(ui, self.status, move |ui, status| {
                next.set(Some(page));
                ui.repaint(status);
            });
        } else if self.seen.borrow().is_empty() {
            show_slot(ui, self.status, |ui| {
                if matches!(self.surface, Surface::Rail(_)) {
                    label(ui, tr("no_recommendations_available_for_this_title_yet"));
                } else {
                    page::empty(
                        ui,
                        yoru::utils::Icon::Search,
                        tr("no_matches_this_time"),
                        tr("try_another_title_or_loosen_your_filters"),
                        |_| {},
                    );
                }
            });
        }
    }

    fn failed(&self, ui: &mut Ui, page: i32, refresh: bool, error: &str) {
        self.remove_placeholders(ui);
        if let Surface::Rail(rail) = &self.surface
            && self.seen.borrow().is_empty()
        {
            rail.set_height(ui, 0.0);
        }
        show_slot(ui, self.status, |ui| {
            let message = if page == 1 {
                tr("could_not_load_titles")
            } else {
                tr("could_not_load_more_titles")
            };
            let feed = self.clone();
            let retry = move |ui: &mut Ui| feed.load(ui, page, refresh);
            if page == 1 && matches!(self.surface, Surface::Grid(_)) {
                failure::page(ui, message, error, |ui| failure::retry(ui, true, retry));
            } else {
                failure::note(ui, message, error, |ui| failure::retry(ui, false, retry));
            }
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
