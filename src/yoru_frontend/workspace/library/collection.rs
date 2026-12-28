use super::share_row;
use crate::yoru_frontend::action_button;
use std::{
    cell::{Cell, RefCell},
    cmp::Reverse,
    rc::Rc,
};

use yoru::{
    NodeId, Ui,
    layout::{Align, GridLayout, StackLayout},
    raw_elements::frame::Frame,
    utils::{Cursor, Font, Icon, Size, TextAlign},
    widgets::{Text, TextInputHandle},
};
use zanui::backend::{
    cache::MediaKind,
    library::{Entry, Library, ListStatus},
    settings::TitleLanguage,
};

use super::{
    CARD_GAP, Screen, Shelf, Skeleton, caption, columns_for, count, edit_button, editor,
    entry_title, indicator, manual::Artwork, optional_total, page_width, panel, progress_unit,
    recorded, search::TitleQuery, status_color, status_label,
};
use crate::yoru_frontend::{
    Context, Route, action,
    catalog::{self, styled_text_block},
    controls::Button,
    drag_scroll,
    i18n::tr,
    jumps::{self, Jump},
    label, modal, motion, page, row, theme,
    workspace::{LIBRARY_IO, input, storage_task},
};

const PAGE_SIZE: usize = 12;
const TABLE_MIN: f32 = 780.0;
/// From this width the filters are beside the title.
const ONE_ROW: f32 = 860.0;

#[derive(Default)]
pub(super) struct Filters {
    query: String,
    kind: Option<MediaKind>,
    status: Option<ListStatus>,
    sort: Sort,
    favorites: bool,
    view: View,
    page: usize,
    /// The Up Next tab is open, which none of the others apply to but `kind`.
    up_next: bool,
}

impl Filters {
    fn clear(&mut self) {
        self.query.clear();
        self.kind = None;
        self.status = None;
        self.favorites = false;
        self.page = 0;
        self.up_next = false;
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum View {
    #[default]
    Grid,
    List,
}

const VIEWS: [(View, &str); 2] = [(View::Grid, "grid"), (View::List, "list")];

#[derive(Clone, Copy, Default)]
enum Sort {
    #[default]
    Title,
    Recent,
    Score,
    Progress,
    Volumes,
}

impl Sort {
    const ALL: [Self; 5] = [
        Self::Title,
        Self::Recent,
        Self::Score,
        Self::Progress,
        Self::Volumes,
    ];

    fn key(self, entry: &Entry) -> u64 {
        match self {
            Self::Title => 0,
            Self::Recent => entry.updated_at,
            Self::Score => u64::from(score(entry).to_bits()),
            Self::Progress => u64::from(recorded(entry.progress, entry.progress_total())),
            Self::Volumes => u64::from(if entry.is_manga() {
                recorded(entry.volume_progress, entry.volumes)
            } else {
                0
            }),
        }
    }
}

pub(super) struct Results {
    root: NodeId,
    tabs: NodeId,
    tools: NodeId,
    query: TextInputHandle,
    /// Below the title of the page.
    count: NodeId,
    pub(super) notice: NodeId,
    entries: RefCell<Vec<Entry>>,
    language: TitleLanguage,
    pub(super) saving: Cell<bool>,
    /// The grid or list that new cards are appended to as the reader scrolls.
    container: Cell<Option<NodeId>>,
}

impl Results {
    pub(super) fn replace_entries(&self, mut entries: Vec<Entry>) {
        entries.sort_by_cached_key(|entry| {
            (
                entry_title(entry, self.language).to_lowercase(),
                entry.media_id,
            )
        });
        self.entries.replace(entries);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Status(Option<ListStatus>),
    UpNext,
    MyLists,
}

impl Screen {
    pub(super) fn list(&self, ui: &mut Ui, library: Library, notice: &str) {
        let language = self.cx.settings.borrow().title_language;
        let width = page_width(ui);
        let mut toolbar = None;
        let head = |ui: &mut Ui| {
            let mut tools = None;
            let mut line = None;
            let mut filters = |ui: &mut Ui| {
                let query = theme::input(self.search_width(ui, width))
                    .placeholder(tr("search_your_library_by_title"))
                    .build(ui);
                query.set_text(ui, &self.filters.borrow().query);
                let slot = ui.stack(
                    StackLayout::horizontal(Size::Auto, Size::Auto).gap(8.0),
                    |_| {},
                );
                tools = Some((query, slot));
            };
            let bar = |ui: &mut Ui, body: &mut dyn FnMut(&mut Ui)| {
                ui.stack(
                    StackLayout::horizontal(Size::Fill, Size::Auto)
                        .align(Align::Center)
                        .gap(8.0),
                    body,
                );
            };
            bar(ui, &mut |ui| {
                line = Some(self.page_title(ui));
                if width >= ONE_ROW {
                    filters(ui);
                }
                if self.shelf == Shelf::Manual {
                    let screen = self.clone();
                    let title = tr("add_manually");
                    modal::primary(title, button_width(ui, title))
                        .on_click(move |ui| screen.create(ui))
                        .build(ui);
                }
            });
            if width < ONE_ROW {
                bar(ui, &mut filters);
            }
            let (query, tools) = tools.expect("library filters mounted");
            toolbar = Some((
                editor::status_slot(ui),
                query,
                tools,
                line.expect("library title mounted"),
            ));
        };
        let mut body = None;
        self.show(ui, head, |ui, status| {
            if !notice.is_empty() {
                editor::message(ui, status, notice);
            }
            body = Some((
                status,
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(page::GAP),
                    |_| {},
                ),
            ));
        });
        let (Some((tabs, query, tools, count)), Some((notice, root))) = (toolbar, body) else {
            return;
        };
        let scope = self.area.content;
        ui.child_of(scope, |ui| {
            let results = Rc::new(Results {
                root,
                tabs,
                tools,
                query,
                count,
                notice,
                entries: RefCell::default(),
                language,
                saving: Cell::default(),
                container: Cell::default(),
            });
            results.replace_entries(library.entries);
            let screen = self.clone();
            let list = Rc::downgrade(&results);
            results.query.set_on_change(move |ui, text| {
                if let Some(list) = list.upgrade() {
                    let mut filters = screen.filters.borrow_mut();
                    filters.query = text.to_owned();
                    filters.page = 0;
                    let left_up_next = std::mem::take(&mut filters.up_next);
                    drop(filters);
                    if left_up_next {
                        screen.tabs(ui, &list, page_width(ui));
                        screen.tools(ui, &list, page_width(ui));
                    }
                    screen.results(ui, &list);
                }
            });
            self.mount_media(ui, &results);
            self.tabs(ui, &results, width);
            self.tools(ui, &results, width);
            self.results(ui, &results);
            if self.shelf == Shelf::Catalog {
                self.register_up_next(ui, &results);
            }
            let screen = self.clone();
            let mut last_width = width;
            ui.on_update(results.root, move |ui: &mut _, _| {
                let width = page_width(ui);
                if width != last_width {
                    let moved = (width >= ONE_ROW) != (last_width >= ONE_ROW);
                    last_width = width;
                    if moved {
                        // The search box goes to another row.
                        let screen = screen.clone();
                        return motion::after_layout(ui, screen.area.root, move |ui, _| {
                            screen.load(ui)
                        });
                    }
                    let search = screen.search_width(ui, width);
                    results.query.set_width(ui, search);
                    screen.tabs(ui, &results, width);
                    screen.tools(ui, &results, width);
                    // Up Next fits itself, and drawing it again would lose its Undo.
                    if !screen.filters.borrow().up_next {
                        screen.results(ui, &results);
                    }
                }
            });
        });
    }

    fn tabs(&self, ui: &mut Ui, results: &Rc<Results>, width: f32) {
        let (kind, selected) = {
            let filters = self.filters.borrow();
            let tab = if filters.up_next {
                Tab::UpNext
            } else {
                Tab::Status(filters.status)
            };
            (filters.kind, tab)
        };
        ui.clear_children(results.tabs);
        ui.child_of(results.tabs, |ui| {
            tab_rows(
                ui,
                self.shelf,
                status_counts(&results.entries.borrow(), kind),
                kind,
                selected,
                width,
                |tab| {
                    let screen = self.clone();
                    let results = results.clone();
                    move |ui: &mut Ui| match tab {
                        Tab::Status(status) => {
                            let mut filters = screen.filters.borrow_mut();
                            filters.status = status;
                            filters.up_next = false;
                            drop(filters);
                            screen.tools(ui, &results, page_width(ui));
                            screen.filter_changed(ui, &results);
                        }
                        Tab::MyLists => screen.open_my_lists(ui),
                        Tab::UpNext => screen.open_up_next(ui, &results),
                    }
                },
            );
        });
    }

    pub(super) fn list_tabs(
        &self,
        ui: &mut Ui,
        library: &Library,
        saving: impl Fn() -> bool + Clone + 'static,
    ) {
        let root = editor::status_slot(ui);
        let screen = self.clone();
        let kind = self.filters.borrow().kind;
        let counts = status_counts(&library.entries, kind);
        let draw = move |ui: &mut Ui, width| {
            ui.clear_children(root);
            ui.child_of(root, |ui| {
                tab_rows(ui, screen.shelf, counts, kind, Tab::MyLists, width, |tab| {
                    let screen = screen.clone();
                    let saving = saving.clone();
                    move |ui: &mut Ui| {
                        if saving() {
                            return;
                        }
                        match tab {
                            Tab::Status(status) => {
                                let mut filters = screen.filters.borrow_mut();
                                filters.status = status;
                                filters.up_next = false;
                                filters.page = 0;
                                drop(filters);
                                screen.load(ui);
                            }
                            Tab::MyLists => {}
                            Tab::UpNext => {
                                let mut filters = screen.filters.borrow_mut();
                                filters.query.clear();
                                filters.up_next = true;
                                drop(filters);
                                screen.load(ui);
                            }
                        }
                    }
                });
            });
        };
        let mut width = page_width(ui);
        draw(ui, width);
        ui.on_update(root, move |ui: &mut _, _| {
            let next = page_width(ui);
            if next != width {
                width = next;
                draw(ui, width);
            }
        });
    }

    fn open_up_next(&self, ui: &mut Ui, results: &Rc<Results>) {
        self.filters.borrow_mut().query.clear();
        results.query.set_text(ui, "");
        self.filters.borrow_mut().up_next = true;
        self.area.scroll_to(ui, yoru::utils::Vec2::ZERO);
        self.tools(ui, results, page_width(ui));
        self.filter_changed(ui, results);
    }

    /// Lets Quick Switcher open the tab.
    fn register_up_next(&self, ui: &mut Ui, results: &Rc<Results>) {
        let (head, area, shelf) = (self.head, self.area, self.shelf);
        let (filters, results) = (Rc::downgrade(&self.filters), Rc::downgrade(results));
        let loading = self.loading.clone();
        jumps::register(ui, &self.cx, Jump::UpNext, area.root, move |ui, cx| {
            let Some(filters) = filters.upgrade() else {
                return;
            };
            let screen = Screen {
                cx: cx.clipped_to(area.root),
                head,
                area,
                shelf,
                filters,
                loading: loading.clone(),
            };
            match results.upgrade() {
                Some(results) => screen.open_up_next(ui, &results),
                // The custom lists are open instead.
                None => {
                    let mut filters = screen.filters.borrow_mut();
                    filters.query.clear();
                    filters.up_next = true;
                    drop(filters);
                    screen.load(ui);
                }
            }
        });
    }

    fn mount_media(&self, ui: &mut Ui, results: &Rc<Results>) {
        let nav = self.cx.navigation.borrow();
        if let Some(bar) = &nav.topbar {
            let selected = self.filters.borrow().kind;
            let screen = self.clone();
            let results = Rc::downgrade(results);
            bar.set_media(ui, &nav, selected, true, move |ui, kind| {
                if let Some(results) = results.upgrade() {
                    screen.filters.borrow_mut().kind = kind;
                    screen.mount_media(ui, &results);
                    screen.filter_changed(ui, &results);
                }
            });
        }
    }

    fn tools(&self, ui: &mut Ui, results: &Rc<Results>, width: f32) {
        let filters = self.filters.borrow();
        let (sort, view) = (
            if filters.favorites {
                5
            } else {
                filters.sort as usize
            },
            filters.view,
        );
        drop(filters);
        let sort_width = sort_width(width);
        let switches = VIEWS.map(|(view, label)| (view, tr(label)));
        let view_widths = switches.map(|(_, label)| button_width(ui, label));
        let sorting = |ui: &mut Ui| {
            let dropdown = theme::dropdown(
                [
                    tr("title_a_z"),
                    tr("recently_updated"),
                    tr("highest_score"),
                    tr("most_episodes_chapters"),
                    tr("most_volumes_read"),
                    tr("favorites_only"),
                ],
                sort_width,
            )
            .selected(sort)
            .build(ui);
            let screen = self.clone();
            let list = results.clone();
            dropdown.set_on_change(move |ui, index| {
                let mut filters = screen.filters.borrow_mut();
                filters.favorites = index == Sort::ALL.len();
                if let Some(&sort) = Sort::ALL.get(index) {
                    filters.sort = sort;
                }
                drop(filters);
                screen.filter_changed(ui, &list);
            });
        };
        let layout = |ui: &mut Ui| {
            for ((choice, name), width) in switches.into_iter().zip(view_widths) {
                let screen = self.clone();
                let results = results.clone();
                let button = segment(name, width, view == choice);
                if view == choice {
                    button.build(ui);
                } else {
                    button
                        .on_click(move |ui| {
                            screen.filters.borrow_mut().view = choice;
                            screen.tools(ui, &results, page_width(ui));
                            screen.results(ui, &results);
                        })
                        .build(ui);
                }
            }
        };
        ui.clear_children(results.tools);
        if self.filters.borrow().up_next {
            return;
        }
        ui.child_of(results.tools, |ui| {
            sorting(ui);
            layout(ui);
        });
    }

    /// What the sort and view buttons leave for the search box, up to a readable length.
    fn search_width(&self, ui: &mut Ui, width: f32) -> f32 {
        if width >= ONE_ROW {
            return (width * 0.24).clamp(200.0, 320.0);
        }
        let views: f32 = VIEWS
            .iter()
            .map(|(_, label)| button_width(ui, tr(label)) + 8.0)
            .sum();
        (width - sort_width(width) - views - 8.0).clamp(90.0, 520.0)
    }

    /// The filters that are set, each of which can be taken back.
    fn chips(&self, ui: &mut Ui, results: &Rc<Results>) {
        let mut chips: Vec<(String, fn(&mut Filters))> = Vec::new();
        {
            let filters = self.filters.borrow();
            let query = filters.query.trim();
            if !query.is_empty() {
                let short: String = query.chars().take(24).collect();
                chips.push((format!("“{short}”"), |filters| filters.query.clear()));
            }
            if let Some(kind) = filters.kind {
                let name = match kind {
                    MediaKind::Anime => tr("anime"),
                    MediaKind::Manga => tr("manga"),
                };
                chips.push((name.into(), |filters| filters.kind = None));
            }
            if let Some(status) = filters.status {
                let name = status_label(status, filters.kind);
                chips.push((name.into(), |filters| filters.status = None));
            }
            if filters.favorites {
                chips.push((tr("favorites_only").into(), |filters| {
                    filters.favorites = false
                }));
            }
        }
        if chips.is_empty() {
            return;
        }
        let chips = chips
            .into_iter()
            .map(|(name, clear)| {
                let screen = self.clone();
                let results = results.clone();
                let undo: Box<dyn FnMut(&mut Ui)> = Box::new(move |ui| {
                    clear(&mut screen.filters.borrow_mut());
                    screen.changed(ui, &results);
                });
                (name, undo)
            })
            .collect();
        page::chips(ui, page_width(ui), chips);
    }

    fn reset(&self, ui: &mut Ui, results: &Rc<Results>) {
        self.filters.borrow_mut().clear();
        self.changed(ui, results);
    }

    /// Shows filters that were changed from elsewhere than their own controls.
    fn changed(&self, ui: &mut Ui, results: &Rc<Results>) {
        self.mount_media(ui, results);
        let query = self.filters.borrow().query.clone();
        results.query.set_text(ui, &query);
        self.tools(ui, results, page_width(ui));
        self.filter_changed(ui, results);
    }

    fn filter_changed(&self, ui: &mut Ui, results: &Rc<Results>) {
        self.filters.borrow_mut().page = 0;
        self.tabs(ui, results, page_width(ui));
        self.results(ui, results);
    }

    pub(super) fn results(&self, ui: &mut Ui, results: &Rc<Results>) {
        let entries = results.entries.borrow();
        let (kind, up_next) = {
            let filters = self.filters.borrow();
            (filters.kind, filters.up_next)
        };
        if up_next && !entries.is_empty() {
            drop(entries);
            page::set_about(ui, results.count, tr("up_next_about"));
            ui.clear_children(results.root);
            let list = Rc::downgrade(results);
            return ui.child_of(results.root, |ui| {
                catalog::up_next::mount(ui, &self.cx, kind, move |library| {
                    if let Some(list) = list.upgrade() {
                        list.replace_entries(library.entries.clone());
                    }
                });
            });
        }
        let (matching, page, view) = {
            let mut filters = self.filters.borrow_mut();
            let matching = matching_entries(&entries, &filters);
            let pages = matching.len().div_ceil(PAGE_SIZE);
            filters.page = filters.page.min(pages.saturating_sub(1));
            (matching, filters.page, filters.view)
        };
        let width = page_width(ui);
        if !entries.is_empty() {
            let count = tr("lib_titles_of")
                .replace("{shown}", &matching.len().to_string())
                .replace("{total}", &entries.len().to_string());
            page::set_about(ui, results.count, &count);
        }
        ui.clear_children(results.root);
        ui.child_of(results.root, |ui| {
            if matching.is_empty() {
                if entries.is_empty() {
                    let (icon, about) = if self.shelf == Shelf::Manual {
                        (Icon::Plus, tr("manual_library_description"))
                    } else {
                        (Icon::Heart, tr("open_an_anime_or_manga_and_add"))
                    };
                    page::empty(ui, icon, tr("a_new_collection_starts_here"), about, |ui| {
                        let screen = self.clone();
                        let title = if self.shelf == Shelf::Manual {
                            tr("add_manually")
                        } else {
                            tr("explore_the_catalog")
                        };
                        modal::primary(title, button_width(ui, title))
                            .on_click(move |ui| match screen.shelf {
                                Shelf::Manual => screen.create(ui),
                                Shelf::Catalog => screen.cx.navigate(ui, Route::Discover),
                            })
                            .build(ui);
                    });
                } else {
                    page::empty(
                        ui,
                        Icon::Search,
                        tr("no_titles_match_these_filters"),
                        tr("try_another_title_media_kind_or_status"),
                        |ui| {
                            let screen = self.clone();
                            let results = results.clone();
                            let title = tr("reset_filters");
                            modal::primary(title, button_width(ui, title))
                                .on_click(move |ui| screen.reset(ui, &results))
                                .build(ui);
                        },
                    );
                }
                return;
            }
            self.chips(ui, results);
            let shown = ((page + 1) * PAGE_SIZE).min(matching.len());
            let page_entries = matching.into_iter().take(shown);
            match view {
                View::Grid => {
                    let columns = columns_for(width, 230.0, 6);
                    let grid = ui.grid(
                        GridLayout::new(Size::Fill, Size::Auto)
                            .columns(columns)
                            .min_cell(230.0)
                            .gap(CARD_GAP),
                        |_| {},
                    );
                    results.container.set(Some(grid));
                    ui.child_of(grid, |ui| {
                        for entry in page_entries {
                            self.grid_card(ui, entry, grid_cover_width(width, columns), results);
                        }
                    });
                }
                View::List => {
                    if width >= TABLE_MIN {
                        table_heading(ui);
                    }
                    let list = ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
                        |_| {},
                    );
                    results.container.set(Some(list));
                    ui.child_of(list, |ui| {
                        for entry in page_entries {
                            self.list_row(ui, entry, width, results);
                        }
                    });
                }
            }
            // Append the next batch when the reader nears the end of what is shown.
            let watcher = ui.frame(Frame::new(
                Size::Fill,
                Size::Px(0.0),
                crate::yoru_frontend::CLEAR,
            ));
            let (screen, results) = (self.clone(), results.clone());
            ui.on_update(watcher, move |ui, _| screen.append_more(ui, &results));
        });
    }

    fn append_more(&self, ui: &mut Ui, results: &Rc<Results>) {
        let Some(container) = results.container.get() else {
            return;
        };
        let near_end = ui.frame_mut(self.area.root).is_some_and(|frame| {
            let g = frame.geometry;
            g.size.y() > 0.0 && g.content.y() - g.scroll.y() - g.size.y() <= 600.0
        });
        if !near_end {
            return;
        }
        let entries = results.entries.borrow();
        let (start, end, view) = {
            let mut filters = self.filters.borrow_mut();
            let total = matching_entries(&entries, &filters).len();
            let start = ((filters.page + 1) * PAGE_SIZE).min(total);
            let end = (start + PAGE_SIZE).min(total);
            if start >= end {
                return;
            }
            filters.page += 1;
            (start, end, filters.view)
        };
        let matching = matching_entries(&entries, &self.filters.borrow());
        let width = page_width(ui);
        ui.child_of(container, |ui| {
            for &entry in &matching[start..end] {
                match view {
                    View::Grid => self.grid_card(
                        ui,
                        entry,
                        grid_cover_width(width, columns_for(width, 230.0, 6)),
                        results,
                    ),
                    View::List => self.list_row(ui, entry, width, results),
                }
            }
        });
    }

    fn grid_card(&self, ui: &mut Ui, entry: &Entry, width: f32, results: &Rc<Results>) {
        panel(ui, |ui| {
            // The cover follows the real cell width, so it never depends on a guessed page width.
            let cover = self.cover(ui, entry, width, (width * 1.3).min(300.0));
            if let Some(mut frame) = ui.frame_mut(cover) {
                frame.geometry.width = Size::Fill;
            }
            ui.on_update(cover, |ui, id| {
                let Some(mut frame) = ui.frame_mut(id) else {
                    return;
                };
                let wanted = (frame.geometry.size.x() * 1.3).min(300.0);
                if wanted > 1.0 && (frame.geometry.height != Size::Px(wanted)) {
                    frame.geometry.height = Size::Px(wanted);
                }
            });
            self.title_lines(ui, entry, results.language, 2);
            self.status_and_score(ui, entry);
            self.progress(ui, entry);
            self.flags(ui, entry);
            self.actions(ui, entry, results, true);
        });
    }

    fn list_row(&self, ui: &mut Ui, entry: &Entry, width: f32, results: &Rc<Results>) {
        panel(ui, |ui| {
            if width >= TABLE_MIN {
                table(ui, 0.0, |ui| {
                    ui.stack(
                        StackLayout::horizontal(Size::Fill, Size::Auto)
                            .gap(12.0)
                            .align(Align::Center),
                        |ui| {
                            self.cover(ui, entry, 84.0, 120.0);
                            ui.stack(
                                StackLayout::vertical(Size::Fill, Size::Auto).gap(4.0),
                                |ui| {
                                    self.title(ui, entry, results.language);
                                    self.flags(ui, entry);
                                },
                            );
                        },
                    );
                    cell(ui, COLUMN_WIDTHS[0], |ui| status(ui, entry));
                    cell(ui, COLUMN_WIDTHS[1], |ui| self.progress(ui, entry));
                    cell(ui, COLUMN_WIDTHS[2], |ui| score_label(ui, entry, false));
                    cell(ui, COLUMN_WIDTHS[3], |ui| {
                        self.actions(ui, entry, results, false)
                    });
                });
            } else {
                ui.stack(
                    StackLayout::horizontal(Size::Fill, Size::Auto).gap(12.0),
                    |ui| {
                        if width >= 315.0 {
                            self.cover(ui, entry, 72.0, 103.0);
                        }
                        ui.stack(
                            StackLayout::vertical(Size::Fill, Size::Auto).gap(6.0),
                            |ui| {
                                self.title(ui, entry, results.language);
                                self.status_and_score(ui, entry);
                                self.progress(ui, entry);
                                self.flags(ui, entry);
                                self.actions(ui, entry, results, false);
                            },
                        );
                    },
                );
            }
        });
    }

    fn cover(&self, ui: &mut Ui, entry: &Entry, width: f32, height: f32) -> NodeId {
        let poster = (self.shelf == Shelf::Manual)
            .then(|| Artwork::Poster.existing(entry.media_id))
            .flatten();
        let cover = if let Some(poster) = poster {
            self.cx.local_artwork(ui, poster, width, height)
        } else if self.shelf == Shelf::Catalog && entry.image.starts_with("https://") {
            self.cx.artwork(ui, &entry.image, width, height)
        } else {
            let cover = ui.frame(
                Frame::new(Size::Px(width), Size::Px(height), theme::rail())
                    .radius(theme::radius(7))
                    .border(theme::border_width(), theme::border()),
            );
            ui.child_of(cover, |ui| {
                theme::text(tr("no_cover"))
                    .font_size(12.0)
                    .color(theme::muted())
                    .height(Size::Fill)
                    .centered(true)
                    .selectable(false)
                    .build(ui);
            });
            cover
        };
        motion::poster_hover(ui, cover, &self.cx.settings);
        self.open_detail(ui, cover, entry.media_id);
        cover
    }

    fn title(&self, ui: &mut Ui, entry: &Entry, language: TitleLanguage) {
        let text = entry_title(entry, language);
        let hit = ui.frame(Frame::new(
            Size::Fill,
            Size::Auto,
            crate::yoru_frontend::CLEAR,
        ));
        ui.child_of(hit, |ui| {
            styled_text_block(ui, text, 17.0, |text| text.bold().selectable(false));
        });
        self.open_detail(ui, hit, entry.media_id);
    }

    /// A fixed-height title so cards in one grid row line up, however long the name is.
    fn title_lines(&self, ui: &mut Ui, entry: &Entry, language: TitleLanguage, lines: usize) {
        let text = entry_title(entry, language);
        let hit = ui.frame(Frame::new(
            Size::Fill,
            Size::Px(17.0 * 1.4 * lines as f32),
            crate::yoru_frontend::CLEAR,
        ));
        ui.child_of(hit, |ui| {
            theme::text(text)
                .font_size(17.0)
                .bold()
                .max_lines(lines as u16)
                .ellipsis()
                .height(Size::Px(17.0 * 1.4 * lines as f32))
                .selectable(false)
                .build(ui);
        });
        self.open_detail(ui, hit, entry.media_id);
    }

    fn open_detail(&self, ui: &mut Ui, node: NodeId, id: u32) {
        let cx = self.cx.clone();
        let route = self.shelf.title_route(id);
        if let Some(mut frame) = ui.frame_mut(node) {
            frame.set_on_click(move |ui, _| {
                let cx = cx.clone();
                drag_scroll::click(ui, node, move |ui| cx.navigate(ui, route));
            });
        }
        ui.change_cursor(node, Cursor::Click);
    }

    pub(super) fn status_and_score(&self, ui: &mut Ui, entry: &Entry) {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto).gap(4.0),
            |ui| {
                status(ui, entry);
                score_label(ui, entry, true);
            },
        );
    }

    pub(super) fn progress(&self, ui: &mut Ui, entry: &Entry) {
        let total = entry.progress_total().filter(|&total| total > 0);
        body_caption(
            ui,
            &format!("{} {}", count(entry.progress, total), progress_unit(entry)),
        );
        if entry.is_manga() && (entry.volume_progress > 0 || entry.volumes.is_some()) {
            body_caption(
                ui,
                &tr("lib_volumes_read")
                    .replace("{count}", &count(entry.volume_progress, entry.volumes)),
            );
        }
        indicator(
            ui,
            total.map_or(0.0, |total| entry.progress as f32 / total as f32),
            status_color(entry.status),
        );
    }

    fn flags(&self, ui: &mut Ui, entry: &Entry) {
        let sync = if self.shelf == Shelf::Catalog && entry.sync_disabled {
            Some(tr("excluded_from_sync"))
        } else if entry.pending_sync() {
            Some(tr("collection_pending_sync"))
        } else {
            None
        };
        if let Some(sync) = sync {
            body_caption(ui, sync);
        }
        if entry.favorite {
            caption(ui, tr("favorite"));
        }
    }

    fn actions(&self, ui: &mut Ui, entry: &Entry, results: &Rc<Results>, wide: bool) {
        self.progress_controls(ui, entry, results, wide);
        row(ui, |ui| {
            let id = entry.media_id;
            let shelf = self.shelf;
            let editor = editor::Editor {
                cx: self.cx.clone(),
                shelf,
                saved: Rc::new({
                    let screen = self.clone();
                    move |ui, library, notice| {
                        let position = screen.area.scroll(ui);
                        screen.list(ui, library, notice);
                        screen.area.scroll_to(ui, position);
                    }
                }),
            };
            let cx = self.cx.clone();
            let button = action_button(tr("details"), 65.0)
                .on_click(move |ui| cx.navigate(ui, shelf.title_route(id)))
                .build(ui);
            share_row(ui, button.root, wide);
            edit_button(ui, editor, entry, tr("edit"), 59.0, wide);
            if entry.is_manga() {
                let cx = self.cx.clone();
                let button = action_button(tr("read_manga"), 52.0)
                    .on_click(move |ui| {
                        cx.navigate(
                            ui,
                            match shelf {
                                Shelf::Catalog => Route::Reader(id),
                                Shelf::Manual => Route::ManualReader(id),
                            },
                        )
                    })
                    .build(ui);
                share_row(ui, button.root, wide);
            }
        });
    }

    fn create(&self, ui: &mut Ui) {
        let dialog = self.cx.modals.show(ui, None, tr("add_manually"), 380.0);
        let width = dialog.field_width;
        dialog.body.add(ui, |ui| {
            let name = input(ui, tr("title"), "", false);
            name.set_width(ui, width);
            name.focus(ui);
            let kind = theme::dropdown([tr("anime"), tr("collection_manga")], width)
                .selected(0)
                .build(ui);
            dialog.track_dropdown(&kind);
            let total_label = theme::text(tr("manual_episodes")).build(ui);
            let total = theme::input(width).build(ui);
            let volume_slot = editor::status_slot(ui);
            let volume = Rc::new(RefCell::new(None::<TextInputHandle>));
            let volume_draft = Rc::new(RefCell::new(String::new()));
            let field = volume.clone();
            kind.set_on_change(move |ui, index| {
                let manga = index == 1;
                Text::set_text(
                    ui,
                    total_label,
                    tr(if manga {
                        "manual_chapters"
                    } else {
                        "manual_episodes"
                    }),
                );
                if let Some(previous) = field.borrow_mut().take() {
                    *volume_draft.borrow_mut() = previous.text();
                }
                ui.clear_children(volume_slot);
                if manga {
                    ui.child_of(volume_slot, |ui| {
                        label(ui, tr("manual_volumes"));
                        let input = theme::input(width).build(ui);
                        input.set_text(ui, &volume_draft.borrow());
                        *field.borrow_mut() = Some(input);
                    });
                }
            });
            let notice = editor::status_slot(ui);
            ui.child_of(dialog.footer, |ui| {
                row(ui, |ui| {
                    let screen = self.clone();
                    let busy = dialog.busy.clone();
                    let add = tr("add_manually");
                    modal::primary(add, button_width(ui, add))
                        .on_click(move |ui| {
                            if busy.get() {
                                return;
                            }
                            let title = name.text();
                            if title.trim().is_empty() {
                                editor::message(ui, notice, tr("lib_enter_title"));
                                return;
                            }
                            let manga = kind.selected() == Some(1);
                            let totals = optional_total(
                                &total.text(),
                                tr(if manga {
                                    "manual_chapters"
                                } else {
                                    "manual_episodes"
                                }),
                            )
                            .and_then(|total| {
                                let volumes = volume.borrow().as_ref().map_or_else(
                                    || Ok(None),
                                    |field| optional_total(&field.text(), tr("manual_volumes")),
                                )?;
                                Ok((total, volumes))
                            });
                            let (total, volumes) = match totals {
                                Ok(totals) => totals,
                                Err(error) => {
                                    editor::message(ui, notice, &error);
                                    return;
                                }
                            };
                            busy.set(true);
                            editor::message(ui, notice, tr("lib_saving"));
                            let screen = screen.clone();
                            let busy = busy.clone();
                            storage_task(
                                &LIBRARY_IO,
                                ui,
                                &screen.cx.clone(),
                                notice,
                                move || {
                                    Shelf::Manual.update(|library| {
                                        library
                                            .add_manual(
                                                &title,
                                                if manga {
                                                    MediaKind::Manga
                                                } else {
                                                    MediaKind::Anime
                                                },
                                                total,
                                                volumes,
                                            )
                                            .map(|id| (true, id))
                                    })
                                },
                                move |ui, result| {
                                    busy.set(false);
                                    match result {
                                        // Its page is where artwork and a description go.
                                        Ok((_, id)) => {
                                            screen.cx.modals.close(ui);
                                            screen.cx.navigate(ui, Route::ManualDetail(id));
                                        }
                                        Err(error) => editor::message(ui, notice, &error),
                                    }
                                },
                            );
                        })
                        .build(ui);
                    let host = self.cx.modals.clone();
                    let cancel = tr("cancel");
                    let cancel_width = button_width(ui, cancel);
                    action(ui, cancel, cancel_width, move |ui| host.cancel(ui));
                });
            });
        });
    }
}

/// Two rows of empty cards, while the library is read.
pub(super) fn placeholders(ui: &mut Ui, cx: &Context) {
    let columns = columns_for(page_width(ui), 230.0, 6);
    let height = (grid_cover_width(page_width(ui), columns) * 1.3).min(300.0);
    let mut skeleton = Skeleton::default();
    let grid = ui.grid(
        GridLayout::new(Size::Fill, Size::Auto)
            .columns(columns)
            .min_cell(230.0)
            .gap(CARD_GAP),
        |ui| {
            for _ in 0..columns * 2 {
                panel(ui, |ui| {
                    skeleton.block(ui, Size::Fill, height, 7);
                    for percent in [85.0, 50.0, 35.0] {
                        skeleton.block(ui, Size::Percent(percent), 12.0, 3);
                    }
                });
            }
        },
    );
    skeleton.pulse(ui, grid, &cx.settings, |_| true);
}

fn tab_rows<F: FnMut(&mut Ui) + 'static>(
    ui: &mut Ui,
    shelf: Shelf,
    counts: [usize; ListStatus::ALL.len()],
    kind: Option<MediaKind>,
    selected: Tab,
    width: f32,
    mut callback: impl FnMut(Tab) -> F,
) {
    let mut tabs = vec![(
        Tab::Status(None),
        format!("{}  {}", tr("lib_tab_all"), counts.iter().sum::<usize>()),
    )];
    if shelf == Shelf::Catalog {
        tabs.push((Tab::UpNext, tr("up_next").into()));
    }
    tabs.push((Tab::MyLists, tr("collection_my_lists").into()));
    tabs.extend(
        ListStatus::ALL
            .into_iter()
            .zip(counts)
            .map(|(status, count)| {
                (
                    Tab::Status(Some(status)),
                    format!("{}  {count}", status_label(status, kind)),
                )
            }),
    );
    let tabs: Vec<_> = tabs
        .into_iter()
        .map(|(tab, label)| {
            let button = button_width(ui, &label).min(width);
            (tab, label, button)
        })
        .collect();
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
        |ui| {
            let mut rest = tabs.as_slice();
            while !rest.is_empty() {
                let mut used = 0.0;
                let count = rest
                    .iter()
                    .take_while(|(_, _, button)| {
                        used += button + 8.0;
                        used <= width + 8.0
                    })
                    .count()
                    .max(1);
                let (line, tail) = rest.split_at(count);
                rest = tail;
                row(ui, |ui| {
                    for &(tab, ref label, width) in line {
                        let button = segment(label, width, tab == selected);
                        if tab == selected {
                            button.build(ui);
                        } else {
                            button.on_click(callback(tab)).build(ui);
                        }
                    }
                });
            }
        },
    );
}

fn matching_entries<'a>(entries: &'a [Entry], filters: &Filters) -> Vec<&'a Entry> {
    let mut entries: Vec<_> = entries
        .iter()
        .filter(|entry| {
            filters.kind.is_none_or(|kind| kind == entry.media_kind)
                && filters.status.is_none_or(|status| status == entry.status)
                && (!filters.favorites || entry.favorite)
        })
        .collect();
    entries.sort_by_cached_key(|entry| Reverse(filters.sort.key(entry)));
    TitleQuery::new(&filters.query).ranked(entries.into_iter())
}

fn status_counts(entries: &[Entry], kind: Option<MediaKind>) -> [usize; ListStatus::ALL.len()] {
    let mut counts = [0; ListStatus::ALL.len()];
    for entry in entries
        .iter()
        .filter(|entry| kind.is_none_or(|kind| kind == entry.media_kind))
    {
        if let Some(i) = ListStatus::ALL
            .iter()
            .position(|&status| status == entry.status)
        {
            counts[i] += 1;
        }
    }
    counts
}

pub(super) fn button_width(ui: &mut Ui, label: &str) -> f32 {
    ui.text_width(label, 13.0, Font::Default)
        .unwrap_or_else(|| label.chars().count() as f32 * 8.0)
        .ceil()
        + 24.0
}

fn segment(label: &str, width: f32, selected: bool) -> Button {
    Button::new(label, width, 32.0).style(theme::segment(selected))
}

fn sort_width(width: f32) -> f32 {
    (width * 0.3).clamp(110.0, 200.0)
}

fn body_caption(ui: &mut Ui, text: &str) {
    styled_text_block(ui, text, 12.0, |text| {
        text.color(theme::muted()).selectable(false)
    });
}

fn status(ui: &mut Ui, entry: &Entry) {
    theme::text(status_label(entry.status, Some(entry.media_kind)))
        .font_size(12.0)
        .color(status_color(entry.status))
        .selectable(false)
        .build(ui);
}

fn score(entry: &Entry) -> f32 {
    if entry.score > 0.0 && entry.score <= 10.0 {
        entry.score
    } else {
        0.0
    }
}

fn score_label(ui: &mut Ui, entry: &Entry, with_scale: bool) {
    let score = score(entry);
    let text = match (score > 0.0, with_scale) {
        (true, true) => format!("{score:.1} / 10"),
        (true, false) => format!("{score:.1}"),
        (false, true) => tr("unrated").into(),
        (false, false) => "—".into(),
    };
    let text = theme::text(&text)
        .font_size(12.0)
        .color(if score > 0.0 {
            theme::gold()
        } else {
            theme::muted()
        })
        .selectable(false);
    let text = if with_scale {
        text.width(Size::Px(70.0)).align(TextAlign::Right)
    } else {
        text
    };
    text.build(ui);
}

const COLUMN_WIDTHS: [f32; 4] = [100.0, 130.0, 55.0, 192.0];

fn table(ui: &mut Ui, padding: f32, body: impl FnOnce(&mut Ui)) {
    ui.stack(
        StackLayout::horizontal(Size::Fill, Size::Auto)
            .padding(yoru::layout::Padding::symmetric(padding, 0.0))
            .gap(16.0)
            .align(Align::Center),
        body,
    );
}

fn cell(ui: &mut Ui, width: f32, body: impl FnOnce(&mut Ui)) {
    ui.stack(
        StackLayout::vertical(Size::Px(width), Size::Auto).gap(4.0),
        body,
    );
}

fn table_heading(ui: &mut Ui) {
    let header = |ui: &mut Ui, key| {
        theme::text(tr(key))
            .font_size(10.0)
            .color(theme::muted())
            .bold()
            .selectable(false)
            .build(ui);
    };
    table(ui, 12.0, |ui| {
        ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |ui| {
            header(ui, "title")
        });
        for (width, key) in
            COLUMN_WIDTHS
                .into_iter()
                .zip(["collection_status", "progress", "score", "quick_edit"])
        {
            cell(ui, width, |ui| header(ui, key));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::cache::AnimePage;

    #[test]
    fn counts_follow_media_while_matching_also_uses_status_favorites_search_and_sort() {
        let title = |id, name: &str, kind| {
            Entry::from_page(&AnimePage {
                id,
                title: name.into(),
                media_type: Some(kind),
                ..Default::default()
            })
        };
        let mut entries = [
            title(1, "Alpha", MediaKind::Manga),
            title(2, "Beta", MediaKind::Manga),
            title(3, "Gamma", MediaKind::Anime),
            title(4, "Theta", MediaKind::Manga),
        ];
        for entry in &mut entries[..3] {
            entry.status = ListStatus::Completed;
            entry.title_english = Some("Shared alias".into());
            entry.favorite = true;
        }
        entries[1].score = 9.0;
        entries[1].favorite = false;
        entries[3].status = ListStatus::Planned;
        let mut filters = Filters {
            kind: Some(MediaKind::Manga),
            status: Some(ListStatus::Completed),
            sort: Sort::Score,
            query: "shared alias".into(),
            ..Filters::default()
        };
        assert_eq!(
            status_counts(&entries, filters.kind).iter().sum::<usize>(),
            3
        );
        assert_eq!(
            matching_entries(&entries, &filters)
                .into_iter()
                .map(|entry| entry.media_id)
                .collect::<Vec<_>>(),
            [2, 1]
        );
        filters.favorites = true;
        assert_eq!(matching_entries(&entries, &filters)[0].media_id, 1);
        assert_eq!(matching_entries(&entries, &filters).len(), 1);
        filters.page = 5;
        filters.view = View::List;
        filters.clear();
        assert_eq!(matching_entries(&entries, &filters).len(), 4);
        assert_eq!(filters.page, 0);
        assert!(filters.view == View::List);
    }

    #[test]
    fn poster_grid_caps_columns_at_six() {
        assert_eq!(columns_for(475.0, 230.0, 6), 1);
        assert_eq!(columns_for(476.0, 230.0, 6), 2);
        assert_eq!(columns_for(2400.0, 230.0, 6), 6);
    }
}

fn grid_cover_width(width: f32, columns: usize) -> f32 {
    ((width - CARD_GAP * (columns - 1) as f32) / columns as f32 - 2.0 * page::GAP).max(1.0)
}
