use crate::yoru_frontend::i18n::tr;
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
    time::Duration,
};

use yoru::{
    NodeId, TaskId, Ui,
    layout::{Align, Padding, StackLayout},
    raw_elements::frame::Frame,
    utils::{Color, Cursor, Ease, Icon, Size, Vec2},
    widgets::{ButtonStyle, ScrollArea},
};
use zanui::backend::{
    cache::{AnimePage, MediaKind, SearchPage},
    settings::{ContinueWatchingSort, HomeSection, MotionPreference},
};

use crate::yoru_frontend::controls::{Button, ButtonHandle};

use super::{
    Context, PageTarget, Route, Update, browser, detail, format_name, home_library, home_picks,
    image_url, kind_name, label, media_id, poster, replace, slot, title, wrapped,
};
use crate::yoru_frontend::{
    CLEAR, calendar,
    jumps::{Anchor, Jump, Sections},
    modal, motion, page, rail_width, theme, topbar,
};

use super::cards::shelf_width;
use super::feed::rail::{POSTER_GAP, Rail};

const SPOTLIGHT_LIMIT: usize = 5;
const SLIDE_INTERVAL: Duration = Duration::from_secs(8);
const SLIDE_MOTION: Duration = Duration::from_millis(400);
const SHELF_MOTION: Duration = Duration::from_millis(220);
/// The gap between the parts of a `slot`.
pub(super) const SLOT_GAP: f32 = 8.0;
/// The narrowest and widest cover in the spotlight.
const COVER: (f32, f32) = (146.0, 180.0);
const CALENDAR_HEIGHT: f32 = 860.0;
/// Enough to fill the row of a 4K window; the rest is clipped.
const PLACEHOLDERS: usize = 20;

pub(in crate::yoru_frontend) struct HomeState {
    media: MediaKind,
    offsets: [[f32; 3]; 2],
    pub(super) continue_sort: Option<(ContinueWatchingSort, ContinueWatchingSort)>,
    tracking_input: bool,
    spotlight: Option<NodeId>,
    pointer: Option<Vec2>,
    window_focused: bool,
}

impl Default for HomeState {
    fn default() -> Self {
        Self {
            media: MediaKind::Anime,
            offsets: [[0.0; 3]; 2],
            continue_sort: None,
            tracking_input: false,
            spotlight: None,
            pointer: None,
            window_focused: true,
        }
    }
}

impl HomeState {
    pub(in crate::yoru_frontend) fn media(&self) -> MediaKind {
        self.media
    }

    pub(in crate::yoru_frontend) fn set_media(&mut self, media: MediaKind) -> bool {
        std::mem::replace(&mut self.media, media) != media
    }

    fn track_spotlight(ui: &mut Ui, cx: &Context, root: NodeId) {
        let first = {
            let mut home = cx.home.borrow_mut();
            home.spotlight = Some(root);
            !std::mem::replace(&mut home.tracking_input, true)
        };
        if !first {
            return;
        }
        // Yoru sends Hover to the topmost hoverable child, not its ancestors.
        // Track the pointer against the panel itself, including its nested controls.
        let home = cx.home.clone();
        ui.on_mouse_event(move |ui, event| {
            let mut home = home.borrow_mut();
            let previous = home.pointer.replace(event.cursor);
            if let Some(node) = home.spotlight
                && ui.frame_mut(node).is_some_and(|frame| {
                    let g = frame.geometry;
                    previous.is_some_and(|p| g.contains(p)) != g.contains(event.cursor)
                })
            {
                ui.repaint(node);
            }
        });
        let home = cx.home.clone();
        ui.on_window_focus(move |ui, focused| {
            let mut home = home.borrow_mut();
            home.window_focused = focused;
            if !focused {
                home.pointer = None;
            }
            if let Some(node) = home.spotlight {
                ui.repaint(node);
            }
        });
    }
}

fn inset(window_width: f32) -> f32 {
    super::super::chrome::page_inset(window_width)
}

pub(super) fn home_width(window: f32) -> f32 {
    (window - rail_width(window) - 2.0 * inset(window)).max(1.0)
}

pub(super) fn mount(ui: &mut Ui, cx: &Context) {
    let (glass, artwork, include_adult) = {
        let settings = cx.settings.borrow();
        (
            settings.glass_home_page,
            settings.use_spotlight_banner_for_home_background,
            settings.enable_hentai,
        )
    };
    let width = ui.window_size().x();
    let pad = inset(width);
    let kind = cx.home.borrow().media;
    let background = theme::background();
    let mut backdrop = Frame::new(Size::Fill, Size::Fill, background);
    if let Some(edge) = topbar::home_accent_edge(&cx.settings.borrow()) {
        backdrop = backdrop.gradient(edge, 90.0);
    }
    let backdrop = ui.frame(backdrop);
    ui.child_of(backdrop, |ui| {
        if glass {
            ui.frame(
                Frame::new(Size::Fill, Size::Fill, theme::alpha(background, 0))
                    .gradient(background.lerp(theme::surface(), 0.45), 180.0),
            );
        }
        let artwork = (glass && artwork)
            .then(|| ui.frame(Frame::new(Size::Fill, Size::Fill, CLEAR).clip(true)));
        let first = cx.settings.borrow().home_layout.visible().next();
        let scroll = ScrollArea::new(Size::Fill, Size::Fill)
            .padding(Padding {
                // The library brings its own space, also at the top.
                top: if first == Some(HomeSection::Continue) {
                    0.0
                } else {
                    page::TOP
                },
                right: pad,
                bottom: page::BOTTOM,
                left: pad,
            })
            .gap(0.0)
            .scroll_bar(true)
            .build(ui, |_| {});
        crate::yoru_frontend::drag_scroll::vertical(scroll.root);
        if glass && let Some(mut frame) = ui.frame_mut(scroll.root) {
            frame.geometry.layer = 1;
        }
        ui.on_update(scroll.root, move |ui, _| {
            let padding = inset(ui.window_size().x());
            if let Some(mut content) = ui.stack_mut(scroll.content)
                && content.padding.left != padding
            {
                content.padding.left = padding;
                content.padding.right = padding;
            }
        });
        let base = cx.clone();
        let cx = cx.clipped_to(scroll.root);
        scroll.add(ui, |ui| {
            let layout = cx.settings.borrow().home_layout;
            let mut sections = Sections::new(scroll.root, 0.0, 0.0);
            let mut spotlight = None;
            let mut activity = None;
            let mut recommendations = None;
            let mut shelves = Vec::new();
            let mut above = None;
            for section in layout.visible() {
                // The recommendations are anime only.
                if section == HomeSection::Recommended && kind != MediaKind::Anime {
                    continue;
                }
                if let Some(above) = above.replace(section) {
                    sections.track(space(ui, section_gap(above, section)));
                }
                match section {
                    HomeSection::Spotlight => {
                        sections.mark(ui, &cx, Jump::Spotlight);
                        let background = artwork.map(|node| (base.clone(), node));
                        spotlight = Some(sections.block(ui, 0.0, |ui| {
                            Spotlight::mount(ui, &cx, scroll.root, kind, background)
                        }));
                    }
                    HomeSection::Continue => {
                        let anchor = sections.next();
                        activity = Some((sections.track(slot(ui)), anchor));
                    }
                    HomeSection::Trending | HomeSection::Popular | HomeSection::Upcoming => {
                        let (index, order, jump, heading, subtitle) = shelf_details(section, kind);
                        sections.mark(ui, &cx, jump);
                        let shelf = sections.block(ui, 0.0, |ui| {
                            Shelf::mount(
                                ui,
                                &cx,
                                (usize::from(kind == MediaKind::Manga), index),
                                heading,
                                subtitle,
                                feed(kind, order, include_adult),
                                move |ui, cx| browser::open_discover(ui, cx, kind, order),
                            )
                        });
                        shelves.push((section, shelf));
                    }
                    HomeSection::Recommended => {
                        sections.mark(ui, &cx, Jump::HomeRecommendations);
                        recommendations = Some(sections.track(slot(ui)));
                    }
                    HomeSection::Calendar => {
                        sections.mark(ui, &cx, Jump::AiringCalendar);
                        let anchor = sections.next();
                        sections.track(mount_calendar(ui, &cx, scroll.root, anchor));
                    }
                }
            }
            if above.is_none() {
                label(ui, tr("home_layout_empty"));
            }

            // The spotlight shows the first trending titles. Without that shelf it loads them itself.
            let mut own_feed = None;
            if let Some(spotlight) = spotlight {
                match shelves
                    .iter_mut()
                    .find(|(section, _)| *section == HomeSection::Trending)
                {
                    Some((_, shelf)) => shelf.spotlight = Some(spotlight),
                    None => {
                        own_feed = Some(SpotlightFeed {
                            target: feed(kind, browser::Order::Trending, include_adult),
                            busy: Rc::default(),
                            spotlight,
                        });
                    }
                }
            }
            let shelves: Vec<_> = shelves.into_iter().map(|(_, shelf)| shelf).collect();
            for shelf in &shelves {
                shelf.load(ui, false);
            }
            if let Some(feed) = &own_feed {
                feed.load(ui, false);
            }
            let reload_library = (activity.is_some() || recommendations.is_some())
                .then(|| load_library(ui, &cx, kind, activity, recommendations));
            let loading = shelves
                .iter()
                .map(|shelf| shelf.busy.clone())
                .chain(own_feed.iter().map(|feed| feed.busy.clone()))
                .collect::<Vec<_>>();
            cx.refresh_action(
                ui,
                move || loading.iter().any(|busy| busy.get()),
                move |ui| {
                    if let Some(reload) = &reload_library {
                        reload(ui);
                    }
                    for shelf in &shelves {
                        shelf.load(ui, true);
                    }
                    if let Some(feed) = &own_feed {
                        feed.load(ui, true);
                    }
                },
            );
        });
    });
}

fn feed(kind: MediaKind, order: browser::Order, include_adult: bool) -> PageTarget {
    PageTarget::Media(browser::Criteria::feed(kind, order, include_adult))
}

/// The library and recommendation sections stay empty without titles, so the library brings the
/// space above it and the recommendations the space below.
fn section_gap(above: HomeSection, below: HomeSection) -> f32 {
    match (above, below) {
        (_, HomeSection::Continue) | (HomeSection::Recommended, _) => 0.0,
        // An empty slot for the queue follows the cards.
        (HomeSection::Continue, _) => page::SECTION - SLOT_GAP,
        _ => page::SECTION,
    }
}

/// The saved offset, order, jump, heading and subtitle of a shelf.
fn shelf_details(
    section: HomeSection,
    kind: MediaKind,
) -> (usize, browser::Order, Jump, &'static str, &'static str) {
    match section {
        HomeSection::Popular => (
            1,
            browser::Order::Popular,
            Jump::Popular,
            tr("worth_the_obsession"),
            tr("big_worlds_unforgettable_characters_all_time_favorites"),
        ),
        HomeSection::Upcoming => (
            2,
            browser::Order::Upcoming,
            Jump::Upcoming,
            tr("on_the_horizon"),
            tr("home_your_next_obsession_is_on_its_way"),
        ),
        _ => (
            0,
            browser::Order::Trending,
            Jump::Trending,
            tr("in_the_conversation"),
            if kind == MediaKind::Manga {
                tr("the_manga_everyone_is_talking_about")
            } else {
                tr("the_anime_everyone_is_talking_about")
            },
        ),
    }
}

/// Loads the library into its sections, again after every edit. Returns what reloads it.
fn load_library(
    ui: &mut Ui,
    cx: &Context,
    kind: MediaKind,
    activity: Option<(NodeId, Anchor)>,
    recommendations: Option<NodeId>,
) -> Rc<dyn Fn(&mut Ui)> {
    let request = slot(ui);
    let context = cx.clone();
    let reload: Rc<dyn Fn(&mut Ui)> = Rc::new(move |ui| {
        replace(ui, request, |ui| {
            let generation = slot(ui);
            let cx = context.clone();
            let activity = activity.clone();
            home_library::load(ui, &context, generation, move |ui, result| match result {
                Ok(library) => {
                    let library = Rc::new(library);
                    if let Some((node, anchor)) = activity {
                        home_library::mount(ui, &cx, node, kind, Rc::clone(&library), anchor);
                    }
                    if let Some(node) = recommendations {
                        ui.clear_children(node);
                        home_picks::mount(ui, &cx, node, &library);
                    }
                }
                Err(error) => {
                    if let Some(node) = recommendations {
                        ui.clear_children(node);
                    }
                    if let Some(node) = activity.map(|(node, _)| node).or(recommendations) {
                        replace(ui, node, |ui| {
                            space(ui, home_library::SPACE_ABOVE);
                            wrapped(
                                ui,
                                &tr("home_library_load_failed")
                                    .replace("{error}", &error.to_string()),
                            );
                        });
                    }
                }
            });
        });
    });
    reload(ui);
    let follow = reload.clone();
    let mut edits = crate::yoru_frontend::workspace::card::edits();
    crate::yoru_frontend::page::watch(ui, request, move |ui, _| {
        if edits != crate::yoru_frontend::workspace::card::edits() {
            edits = crate::yoru_frontend::workspace::card::edits();
            follow(ui);
        }
    });
    reload
}

/// The calendar loads once it is about to be seen.
fn mount_calendar(ui: &mut Ui, cx: &Context, scroll: NodeId, anchor: Anchor) -> NodeId {
    let month = ui.frame(panel(Size::Fill, Size::Px(CALENDAR_HEIGHT), panel_fill(cx)).clip(true));
    let cx = cx.clipped_to(month);
    let mut mounted = false;
    ui.on_update(month, move |ui, node| {
        if mounted {
            return;
        }
        let Some(end) = ui.frame_mut(scroll).and_then(|frame| {
            let g = frame.geometry;
            (g.size.y() > 0.0).then_some(g.scroll.y() + g.size.y())
        }) else {
            return;
        };
        if anchor.offset(ui).is_some_and(|top| top + page::TOP < end) {
            mounted = true;
            calendar::mount(ui, &cx, node, false);
        }
    });
    month
}

/// Fills the spotlight while the shelf that normally does is hidden.
#[derive(Clone)]
struct SpotlightFeed {
    target: PageTarget,
    busy: Rc<Cell<bool>>,
    spotlight: Spotlight,
}

impl SpotlightFeed {
    fn load(&self, ui: &mut Ui, refresh: bool) {
        if self.busy.replace(true) {
            return;
        }
        let feed = self.clone();
        let cx = &self.spotlight.cx;
        self.target.load(
            ui,
            cx,
            self.spotlight.root,
            1,
            refresh,
            move |ui, update| {
                let page = match update {
                    Update::Preview(page) => page,
                    Update::Finished(result) => {
                        feed.busy.set(false);
                        match result {
                            Ok(page) => page,
                            Err(error) => {
                                feed.spotlight.cx.notifications.push_event(
                                    ui,
                                    crate::yoru_frontend::notifications::Event::BackgroundMetadataError,
                                    "AniList",
                                    error,
                                );
                                return;
                            }
                        }
                    }
                };
                let adult = feed.spotlight.cx.settings.borrow().enable_hentai;
                let items = page
                    .items
                    .into_iter()
                    .filter(|page| shelf_title_visible(page, adult))
                    .take(SPOTLIGHT_LIMIT)
                    .collect();
                feed.spotlight.install(ui, items);
            },
        );
    }
}

#[derive(Clone)]
struct Shelf {
    cx: Context,
    rail: Rail,
    status: NodeId,
    target: PageTarget,
    loaded_at: Rc<Cell<Option<u64>>>,
    busy: Rc<Cell<bool>>,
    next_page: Rc<Cell<Option<i32>>>,
    seen: Rc<RefCell<HashSet<usize>>>,
    preview: Rc<RefCell<Option<ShelfPreview>>>,
    offset_key: (usize, usize),
    spotlight: Option<Spotlight>,
}

struct ShelfPreview {
    fetched_at: u64,
    cards: Vec<(usize, NodeId)>,
}

impl Shelf {
    fn mount(
        ui: &mut Ui,
        cx: &Context,
        offset_key: (usize, usize),
        title: &str,
        subtitle: &str,
        target: PageTarget,
        view_all: impl FnMut(&mut Ui, &Context) + 'static,
    ) -> Self {
        let mut arrows = None;
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .align(Align::Center)
                .gap(8.0),
            |ui| {
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(2.0),
                    |ui| {
                        section_title(ui, title, Size::Fill);
                        theme::text(subtitle)
                            .color(theme::muted())
                            .max_lines(1)
                            .ellipsis()
                            .selectable(false)
                            .build(ui);
                    },
                );
                arrows = Some(self::arrows(ui));
                let cx = cx.clone();
                let mut view_all = view_all;
                Button::new(tr("view_all"), 70.0, 36.0)
                    .style(link_style())
                    .on_click(move |ui| view_all(ui, &cx))
                    .build(ui);
            },
        );
        space(ui, page::GAP);
        let fades = !cx.settings.borrow().glass_home_page;
        let rail = Rail::mount(
            ui,
            cx,
            super::cards::height(shelf_width()),
            POSTER_GAP,
            fades,
        );
        let scroll = rail.viewport;
        let status = slot(ui);
        let shelf = Self {
            cx: rail.context(cx),
            rail: rail.clone(),
            status,
            target,
            loaded_at: Rc::default(),
            busy: Rc::default(),
            next_page: Rc::default(),
            seen: Rc::default(),
            preview: Rc::default(),
            offset_key,
            spotlight: None,
        };
        let mut arrows = follow(
            ui,
            cx,
            &rail,
            arrows.expect("shelf header was mounted"),
            shelf_width() + POSTER_GAP,
        );
        let current = shelf.clone();
        ui.on_update(scroll.root, move |ui, _| {
            let metrics = rail.metrics(ui);
            if let Some(g) = metrics
                && current.loaded_at.get().is_some()
                && g.extent > 0.0
            {
                current.cx.home.borrow_mut().offsets[offset_key.0][offset_key.1] = g.offset;
            }
            arrows(ui, current.loaded_at.get().is_some());
            if metrics.is_some_and(|g| g.near_end())
                && !current.busy.get()
                && !current.cx.modals.is_open()
                && let Some(page) = current.next_page.take()
            {
                current.load_more(ui, page);
            }
        });
        scroll.add(ui, |ui| {
            let rail = shelf.rail.clone();
            super::cards::placeholders(
                ui,
                &shelf.cx,
                PLACEHOLDERS,
                Size::Px(shelf_width()),
                shelf_width(),
                move |ui| rail.metrics(ui).is_some(),
            );
        });
        shelf
    }

    fn load(&self, ui: &mut Ui, refresh: bool) {
        if self.busy.replace(true) {
            return;
        }
        ui.clear_children(self.status);
        let shelf = self.clone();
        self.target.load(
            ui,
            &self.cx,
            self.status,
            1,
            refresh,
            move |ui, update| match update {
                Update::Preview(data) if shelf.loaded_at.get().is_none() => shelf.install(ui, data),
                Update::Preview(_) => (),
                Update::Finished(Ok(data)) => {
                    shelf.busy.set(false);
                    if refresh || shelf.loaded_at.get() != Some(data.fetched_at) {
                        shelf.install(ui, data);
                    }
                }
                Update::Finished(Err(error)) => {
                    shelf.busy.set(false);
                    shelf.cx.notifications.push_event(
                        ui,
                        crate::yoru_frontend::notifications::Event::BackgroundMetadataError,
                        "AniList",
                        error.to_string(),
                    );
                    if shelf.loaded_at.get().is_none() {
                        shelf.rail.viewport.clear(ui);
                        shelf.rail.set_height(ui, 0.0);
                    }
                    replace(ui, shelf.status, |ui| {
                        wrapped(
                            ui,
                            &tr("anilist_unreachable").replace("{error}", &error.to_string()),
                        );
                        let shelf = shelf.clone();
                        super::action(ui, tr("try_again"), 92.0, move |ui| shelf.load(ui, refresh));
                    });
                }
            },
        );
    }

    fn load_more(&self, ui: &mut Ui, page: i32) {
        if self.busy.replace(true) {
            return;
        }
        replace(ui, self.status, |ui| label(ui, tr("loading_more")));
        let shelf = self.clone();
        self.target.load(
            ui,
            &self.cx,
            self.status,
            page,
            false,
            move |ui, update| match update {
                Update::Preview(data) => {
                    shelf.remove_preview(ui);
                    let cards = shelf.append(ui, &data.items);
                    *shelf.preview.borrow_mut() = Some(ShelfPreview {
                        fetched_at: data.fetched_at,
                        cards,
                    });
                    ui.clear_children(shelf.status);
                }
                Update::Finished(Ok(data)) => {
                    shelf.busy.set(false);
                    let same = shelf
                        .preview
                        .borrow()
                        .as_ref()
                        .is_some_and(|p| p.fetched_at == data.fetched_at);
                    if same {
                        shelf.preview.borrow_mut().take();
                    } else {
                        shelf.remove_preview(ui);
                        shelf.append(ui, &data.items);
                    }
                    replace(ui, shelf.status, |ui| {
                        if !data.has_next_page && shelf.seen.borrow().is_empty() {
                            shelf.rail.set_height(ui, 0.0);
                            label(ui, tr("no_titles_found"));
                        }
                    });
                    shelf
                        .next_page
                        .set(page.checked_add(1).filter(|_| data.has_next_page));
                }
                Update::Finished(Err(error)) => {
                    shelf.busy.set(false);
                    replace(ui, shelf.status, |ui| {
                        wrapped(
                            ui,
                            &format!("{}: {error}", tr("could_not_load_more_titles")),
                        );
                        let shelf = shelf.clone();
                        super::action(ui, tr("try_again"), 92.0, move |ui| {
                            shelf.load_more(ui, page)
                        });
                    });
                }
            },
        );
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

    fn append(&self, ui: &mut Ui, items: &[AnimePage]) -> Vec<(usize, NodeId)> {
        let adult = self.cx.settings.borrow().enable_hentai;
        let mut seen = self.seen.borrow_mut();
        let mut added = Vec::new();
        self.rail.viewport.add(ui, |ui| {
            for page in items {
                if shelf_title_visible(page, adult) && seen.insert(page.id) {
                    let node = super::cards::mount(
                        ui,
                        &self.cx,
                        page,
                        Size::Px(shelf_width()),
                        shelf_width(),
                    );
                    added.push((page.id, node));
                }
            }
        });
        self.rail.settle(ui);
        added
    }

    fn install(&self, ui: &mut Ui, data: SearchPage) {
        self.loaded_at.set(Some(data.fetched_at));
        self.preview.borrow_mut().take();
        let adult = self.cx.settings.borrow().enable_hentai;
        let items: Vec<_> = data
            .items
            .into_iter()
            .filter(|page| shelf_title_visible(page, adult))
            .collect();
        let offset = self.cx.home.borrow().offsets[self.offset_key.0][self.offset_key.1];
        self.rail.viewport.clear(ui);
        self.seen.borrow_mut().clear();
        self.rail.set_height(
            ui,
            if items.is_empty() && !data.has_next_page {
                0.0
            } else {
                super::cards::height(shelf_width())
            },
        );
        self.append(ui, &items);
        self.next_page.set(data.has_next_page.then_some(2));
        self.rail.restore(ui, offset);
        replace(ui, self.status, |ui| {
            if items.is_empty() && !data.has_next_page {
                label(ui, tr("no_titles_found"));
            }
        });
        if let Some(spotlight) = &self.spotlight {
            spotlight.install(ui, items.into_iter().take(SPOTLIGHT_LIMIT).collect());
        }
    }
}

fn shelf_title_visible(page: &AnimePage, adult: bool) -> bool {
    (adult || page.is_adult != Some(true)) && media_id(page.id).is_some()
}

/// The two buttons that move a row of cards.
pub(super) fn arrows(ui: &mut Ui) -> [ButtonHandle; 2] {
    [Icon::ChevronLeft, Icon::ChevronRight].map(|icon| shelf_button(ui, icon))
}

/// Lets the arrows move this rail, `step` being a card and the gap after it. The returned
/// function shows which way there is more, and is to be called on every update.
pub(super) fn follow(
    ui: &mut Ui,
    cx: &Context,
    rail: &Rail,
    [previous, next]: [ButtonHandle; 2],
    step: f32,
) -> impl FnMut(&mut Ui, bool) + 'static {
    let scroll = rail.viewport;
    let movement = Rc::new(Cell::new(None));
    for (button, direction) in [(previous, -1.0), (next, 1.0)] {
        let settings = cx.settings.clone();
        let movement = movement.clone();
        let rail = rail.clone();
        button.set_on_click(ui, move |ui| {
            if let Some(g) = rail.metrics(ui) {
                let offset = g.offset;
                let x = page_scroll(offset, g.width, g.extent, step, direction);
                if x == offset {
                    return;
                }
                if let Some(id) = movement.take() {
                    ui.cancel(id);
                }
                if settings.borrow().motion == MotionPreference::Reduced {
                    scroll.scroll_to(ui, Vec2::new(x, 0.0));
                    return;
                }
                let movement = movement.clone();
                let settings = settings.clone();
                let mut last = offset;
                let task = ui.animate(scroll.root, SHELF_MOTION, Ease::Out, {
                    let movement = movement.clone();
                    let rail = rail.clone();
                    move |ui, _, t| {
                        // A wheel/drag or resized viewport takes precedence over the animation.
                        if rail.is_panning() || (scroll.scroll(ui).x() - last).abs() > 1.0 {
                            if let Some(id) = movement.take() {
                                ui.cancel(id);
                            }
                            return;
                        }
                        let t = if settings.borrow().motion == MotionPreference::Reduced {
                            1.0
                        } else {
                            t
                        };
                        last = offset + (x - offset) * t;
                        scroll.scroll_to(ui, Vec2::new(last, 0.0));
                        if t >= 1.0 {
                            if let Some(id) = movement.take() {
                                ui.cancel(id);
                            }
                        }
                    }
                });
                movement.set(Some(task));
            }
        });
    }
    let rail = rail.clone();
    let mut last = None;
    move |ui, loaded| {
        let state = rail
            .metrics(ui)
            .filter(|_| loaded)
            .map_or((false, false), |g| {
                (g.offset > 1.0, g.offset < g.max_offset() - 1.0)
            });
        if last.replace(state) == Some(state) {
            return;
        }
        for (button, enabled) in [(previous, state.0), (next, state.1)] {
            button.set_style(ui, arrow_style(enabled));
            button.change_cursor(
                ui,
                if enabled {
                    Cursor::Click
                } else {
                    Cursor::Normal
                },
            );
        }
    }
}

fn page_scroll(offset: f32, viewport: f32, extent: f32, step: f32, direction: f32) -> f32 {
    let cards = (viewport / step).floor().max(1.0);
    (offset + cards * step * direction).clamp(0.0, (extent - viewport).max(0.0))
}

fn link_style() -> ButtonStyle {
    ButtonStyle {
        background: CLEAR,
        border_width: 0.0,
        text: theme::accent(),
        ..theme::button()
    }
}

fn arrow_style(enabled: bool) -> ButtonStyle {
    let style = ButtonStyle {
        font_size: 15.0,
        ..theme::button()
    };
    if enabled {
        style
    } else {
        theme::disabled_button(style)
    }
}

fn shelf_button(ui: &mut Ui, icon: Icon) -> ButtonHandle {
    let button = Button::new("", 36.0, 36.0)
        .icon(icon)
        .style(arrow_style(false))
        .build(ui);
    button.change_cursor(ui, Cursor::Normal);
    button
}

#[derive(Clone)]
struct Spotlight {
    cx: Context,
    root: NodeId,
    scroll: NodeId,
    media: MediaKind,
    background: Option<(Context, NodeId)>,
    state: Rc<RefCell<Slides>>,
}

#[derive(Default)]
struct Slides {
    items: Vec<AnimePage>,
    active: usize,
    timer: Option<TaskId>,
    backdrop_url: Option<String>,
}

impl Spotlight {
    fn mount(
        ui: &mut Ui,
        cx: &Context,
        scroll: NodeId,
        media: MediaKind,
        background: Option<(Context, NodeId)>,
    ) -> Self {
        let root = ui.frame(spotlight_panel(cx));
        let view = Self {
            cx: cx.clone(),
            root,
            scroll,
            media,
            background,
            state: Rc::default(),
        };
        HomeState::track_spotlight(ui, cx, root);
        let timer = view.clone();
        let mut width = home_width(ui.window_size().x());
        ui.on_update(root, move |ui, _| {
            timer.sync_timer(ui);
            let new_width = home_width(ui.window_size().x());
            if (new_width - width).abs() >= 1.0 && !timer.state.borrow().items.is_empty() {
                width = new_width;
                timer.paint(ui, None);
            }
        });
        view.paint(ui, None);
        view
    }

    fn install(&self, ui: &mut Ui, items: Vec<AnimePage>) {
        {
            let mut state = self.state.borrow_mut();
            let current = state.items.get(state.active).map(|page| page.id);
            state.active = items
                .iter()
                .position(|page| Some(page.id) == current)
                .unwrap_or(0);
            state.items = items;
        }
        self.paint_background(ui);
        self.paint(ui, None);
        self.sync_timer(ui);
    }

    fn paint_background(&self, ui: &mut Ui) {
        let Some((cx, root)) = &self.background else {
            return;
        };
        let mut state = self.state.borrow_mut();
        let url = state
            .items
            .first()
            .and_then(|page| {
                page.banner
                    .as_ref()
                    .and_then(image_url)
                    .or_else(|| image_url(&page.image))
            })
            .map(str::to_owned);
        if state.backdrop_url == url {
            return;
        }
        state.backdrop_url = url.clone();
        drop(state);
        replace(ui, *root, |ui| {
            let Some(url) = url else {
                return;
            };
            let size = ui.window_size();
            let art = cx.artwork(ui, &url, size.x(), size.y());
            if let Some(mut frame) = ui.frame_mut(art) {
                frame.geometry.width = Size::Fill;
                frame.geometry.height = Size::Fill;
                frame.style.radius = yoru::utils::Corners::all(0.0);
            }
            let background = theme::background();
            let opacity = if theme::on_color(background) == Color::rgb(255, 255, 255) {
                250
            } else {
                235
            };
            let wash = theme::alpha(background, opacity);
            let edge = theme::alpha(background.lerp(theme::surface(), 0.45), opacity);
            let mut overlay = Frame::new(Size::Fill, Size::Fill, wash).gradient(edge, 135.0);
            overlay.geometry.layer = 1;
            ui.frame(overlay);
        });
    }

    fn select(&self, ui: &mut Ui, index: usize) {
        if index >= self.state.borrow().items.len() {
            return;
        }
        let (old, count) = {
            let mut state = self.state.borrow_mut();
            let old = state.active;
            state.active = index;
            (old, state.items.len())
        };
        self.cancel_timer(ui);
        if old != index {
            self.paint(ui, Some(slide_direction(old, index, count)));
        }
        self.sync_timer(ui);
    }

    fn cancel_timer(&self, ui: &mut Ui) {
        if let Some(timer) = self.state.borrow_mut().timer.take() {
            ui.cancel(timer);
        }
    }

    fn can_advance(&self, ui: &mut Ui) -> bool {
        let home = self.cx.home.borrow();
        if !home.window_focused
            || self.state.borrow().items.len() < 2
            || self.cx.modals.is_open()
            || self.cx.settings.borrow().motion == MotionPreference::Reduced
        {
            return false;
        }
        let Some(hero) = ui.frame_mut(self.root).map(|frame| frame.geometry) else {
            return false;
        };
        let Some(view) = ui.frame_mut(self.scroll).map(|frame| frame.geometry) else {
            return false;
        };
        view.scroll.y() < hero.size.y() + page::TOP
            && hero.size.y() > 0.0
            && !home
                .pointer
                .is_some_and(|p| hero.contains(p) && view.contains(p))
    }

    fn sync_timer(&self, ui: &mut Ui) {
        if !self.can_advance(ui) {
            self.cancel_timer(ui);
        } else if self.state.borrow().timer.is_none() {
            let view = self.clone();
            self.state.borrow_mut().timer =
                Some(ui.after(self.root, SLIDE_INTERVAL, move |ui, _| {
                    let index = {
                        let mut state = view.state.borrow_mut();
                        state.timer = None;
                        (state.active + 1) % state.items.len().max(1)
                    };
                    if view.can_advance(ui) {
                        view.select(ui, index);
                    }
                }));
        }
    }

    fn paint(&self, ui: &mut Ui, direction: Option<f32>) {
        let state = self.state.borrow();
        let Some(page) = state.items.get(state.active) else {
            replace(ui, self.root, |ui| welcome(ui, &self.cx, self.media));
            return;
        };
        let width = (home_width(ui.window_size().x()) - 2.0 * page::GAP).max(1.0);
        // Until the text beside it is laid out and gives its height.
        let cover = COVER.0;
        let wide = width >= 560.0;
        let available = if wide { width - COVER.1 - 20.0 } else { width };
        let copy_width = available.min(920.0);
        let direction =
            direction.filter(|_| self.cx.settings.borrow().motion != MotionPreference::Reduced);

        replace(ui, self.root, |ui| {
            ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Auto)
                    .padding(page::GAP)
                    .gap(20.0),
                |ui| {
                    let mut picture = None;
                    if wide {
                        let art_slot =
                            ui.frame(Frame::new(Size::Px(cover), Size::Px(cover * 1.42), CLEAR));
                        ui.child_of(art_slot, |ui| {
                            let art = poster(ui, &self.cx, &page.image, cover, cover * 1.42);
                            if let Some(mut frame) = ui.frame_mut(art) {
                                frame.style.radius = yoru::utils::Corners::from(theme::radius(10));
                                frame.style.border = 1.0;
                                frame.style.border_color = theme::border();
                            }
                            picture = Some((art_slot, art));
                            motion::poster_hover(ui, art, &self.cx.settings);
                            if let Some(id) = media_id(page.id) {
                                open_on_click(ui, art, &self.cx, id);
                            }
                            if let Some(direction) = direction {
                                self.slide_in(ui, art, direction);
                            }
                        });
                    }
                    let text = ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
                        |ui| {
                            self.header(ui, available, state.active, state.items.len());
                            let copy = Size::Px(copy_width);
                            let body_slot = ui.frame(Frame::new(copy, Size::Auto, CLEAR));
                            ui.child_of(body_slot, |ui| {
                                let body = ui.frame(Frame::new(copy, Size::Auto, CLEAR));
                                ui.child_of(body, |ui| {
                                    ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |ui| {
                                        spotlight_copy(ui, &self.cx, page, self.media)
                                    });
                                });
                                if let Some(direction) = direction {
                                    self.slide_in(ui, body, direction);
                                }
                            });
                        },
                    );
                    let Some((art_slot, art)) = picture else {
                        return;
                    };
                    let mut last = 0.0;
                    page::watch(ui, text, move |ui, text| {
                        let Some(height) = ui.wanted_size(text).map(|size| size.y()) else {
                            return;
                        };
                        if height < 1.0 || (height - last).abs() < 0.5 {
                            return;
                        }
                        last = height;
                        let width = (height / 1.42).clamp(COVER.0, COVER.1);
                        for node in [art_slot, art] {
                            if let Some(mut frame) = ui.frame_mut(node) {
                                frame.geometry.width = Size::Px(width);
                                frame.geometry.height = Size::Px(height);
                            }
                        }
                    });
                },
            );
        });
    }

    fn slide_in(&self, ui: &mut Ui, node: NodeId, direction: f32) {
        let offset = move |progress: f32| Vec2::new(24.0 * direction * remaining(progress), 0.0);
        if let Some(mut frame) = ui.frame_mut(node) {
            frame.geometry.offset = offset(0.0);
        }
        // Yoru does not expose subtree opacity. Use a passive wash that dissolves
        // over the entering content and leaves the carousel controls stationary.
        let fade = panel_fill(&self.cx);
        let mut overlay = None;
        ui.child_of(node, |ui| {
            let mut frame = Frame::new(Size::Fill, Size::Fill, theme::alpha(fade, 156));
            frame.geometry.layer = 64;
            overlay = Some(ui.frame(frame));
        });
        let settings = self.cx.settings.clone();
        ui.animate(node, SLIDE_MOTION, Ease::Linear, move |ui, id, t| {
            let t = if settings.borrow().motion == MotionPreference::Reduced {
                1.0
            } else {
                t
            };
            if let Some(mut frame) = ui.frame_mut(id) {
                frame.geometry.offset = offset(t);
            }
            if let Some(overlay) = overlay {
                if t >= 1.0 {
                    ui.remove_element(overlay);
                } else if let Some(mut frame) = ui.frame_mut(overlay) {
                    frame.borrow_mut_style().color =
                        theme::alpha(fade, (156.0 * remaining(t)).round() as u8);
                }
            }
        });
    }

    fn header(&self, ui: &mut Ui, width: f32, active: usize, count: usize) {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Px(28.0))
                .align(Align::Center)
                .gap(2.0),
            |ui| {
                if count < 2 || width >= 360.0 {
                    eyebrow(ui, tr("in_the_spotlight"));
                } else {
                    space(ui, 0.0);
                }
                if count < 2 {
                    return;
                }
                let style = ButtonStyle {
                    font_size: 14.0,
                    text: theme::muted(),
                    ..link_style()
                };
                let view = self.clone();
                Button::new("", 28.0, 28.0)
                    .icon(Icon::ChevronLeft)
                    .style(style)
                    .on_click(move |ui| view.select(ui, (active + count - 1) % count))
                    .build(ui);
                for index in 0..count {
                    let dot = index == active;
                    let view = self.clone();
                    let mut hit = Frame::new(Size::Px(22.0), Size::Px(28.0), CLEAR);
                    hit.set_on_click(move |ui, _| view.select(ui, index));
                    let hit = ui.frame(hit);
                    ui.change_cursor(hit, Cursor::Click);
                    ui.child_of(hit, |ui| {
                        let width = if dot { 20.0 } else { 6.0 };
                        let color = if dot {
                            theme::accent()
                        } else {
                            theme::alpha(theme::muted(), 140)
                        };
                        ui.frame(
                            Frame::new(Size::Px(width), Size::Px(6.0), color)
                                .at(Vec2::new((22.0 - width) / 2.0, 11.0))
                                .radius(3),
                        );
                    });
                }
                let view = self.clone();
                Button::new("", 28.0, 28.0)
                    .icon(Icon::ChevronRight)
                    .style(style)
                    .on_click(move |ui| view.select(ui, (active + 1) % count))
                    .build(ui);
            },
        );
    }
}

fn slide_direction(old: usize, new: usize, count: usize) -> f32 {
    if (new + count - old) % count <= count / 2 {
        1.0
    } else {
        -1.0
    }
}

fn remaining(progress: f32) -> f32 {
    1.0 - progress * progress * (3.0 - 2.0 * progress)
}

fn spotlight_copy(ui: &mut Ui, cx: &Context, page: &AnimePage, media: MediaKind) {
    let name = title(page, cx.settings.borrow().title_language);
    theme::text(name)
        .font_size(28.0)
        .width(Size::Fill)
        .height(Size::Auto)
        .max_lines(2)
        .selectable(false)
        .build(ui);
    space(ui, 8.0);
    ui.stack(
        StackLayout::horizontal(Size::Fill, Size::Px(32.0))
            .gap(20.0)
            .align(Align::Center),
        |ui| {
            if let Some(score) = page.average_score {
                let badge = ui.frame(
                    Frame::new(
                        Size::Px(58.0),
                        Size::Px(32.0),
                        theme::alpha(theme::gold(), 28),
                    )
                    .radius(theme::radius(6))
                    .border(1.0, theme::alpha(theme::gold(), 65)),
                );
                ui.child_of(badge, |ui| {
                    theme::text(&format!("{:.1} / 10", score as f32 / 10.0))
                        .font_size(11.0)
                        .color(theme::gold())
                        .centered(true)
                        .at(Vec2::new(0.0, 9.0))
                        .selectable(false)
                        .build(ui);
                });
            }
            let mut meta = vec![
                page.format
                    .map_or_else(|| kind_name(page), format_name)
                    .to_owned(),
            ];
            if let Some(year) = page.season_year {
                meta.push(year.to_string());
            }
            if page.media_type.unwrap_or(media) == MediaKind::Manga {
                if let Some(chapters) = page.chapters {
                    meta.push(tr("meta_chapters").replace("{count}", &chapters.to_string()));
                }
            } else if let Some(episodes) = page.episodes {
                meta.push(tr("meta_episodes").replace("{count}", &episodes.to_string()));
            }
            label(ui, &meta.join("  ·  "));
        },
    );
    space(ui, 10.0);
    let summary = detail::description(&page.description);
    let summary = if summary.is_empty() {
        tr("a_new_world_is_waiting_find_your")
    } else {
        &summary
    };
    theme::text(summary)
        .color(theme::muted())
        .max_lines(2)
        .height(Size::Px(38.0))
        .selectable(false)
        .build(ui);
    if let Some(id) = media_id(page.id) {
        space(ui, 10.0);
        let cx = cx.clone();
        modal::primary(
            &format!(
                "›  {}",
                if page.media_type.unwrap_or(media) == MediaKind::Manga {
                    tr("explore_this_manga")
                } else {
                    tr("explore_this_anime")
                }
            ),
            160.0,
        )
        .on_click(move |ui| cx.navigate(ui, Route::Detail(id)))
        .build(ui);
    }
}

fn welcome(ui: &mut Ui, cx: &Context, media: MediaKind) {
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).padding(24.0),
        |ui| {
            eyebrow(ui, tr("welcome_to_your_next_obsession"));
            space(ui, 14.0);
            theme::text(tr("great_stories_start_here"))
                .font_size(28.0)
                .bold()
                .selectable(false)
                .build(ui);
            space(ui, 8.0);
            label(ui, tr("discover_what_s_trending_find_an_old"));
            space(ui, 16.0);
            let cx = cx.clone();
            modal::primary(tr("explore_the_catalog"), 162.0)
                .on_click(move |ui| {
                    browser::open_discover(ui, &cx, media, browser::Order::Trending)
                })
                .build(ui);
        },
    );
}

pub(super) fn section_title(ui: &mut Ui, text: &str, width: Size) {
    page::section(ui, text, width);
}

fn spotlight_panel(cx: &Context) -> Frame {
    let glass = cx.settings.borrow().glass_home_page;
    panel(Size::Fill, Size::Auto, panel_fill(cx))
        .radius(theme::radius(if glass { 12 } else { 16 }))
        .border(1.0, theme::border())
        .clip(true)
}

pub(super) fn eyebrow(ui: &mut Ui, text: &str) {
    theme::text(text)
        .font_size(10.0)
        .color(theme::accent())
        .selectable(false)
        .build(ui);
}

pub(super) fn panel_fill(cx: &Context) -> Color {
    let glass = cx.settings.borrow().glass_home_page;
    theme::alpha(
        if glass {
            theme::rail()
        } else {
            theme::surface()
        },
        if glass { 170 } else { 190 },
    )
}

pub(super) fn panel(width: Size, height: Size, fill: Color) -> Frame {
    Frame::new(width, height, fill)
        .radius(theme::radius(12))
        .border(1.0, theme::border())
}

pub(super) fn space(ui: &mut Ui, height: f32) -> NodeId {
    ui.frame(Frame::new(Size::Fill, Size::Px(height), CLEAR))
}

pub(super) fn open_on_click(ui: &mut Ui, node: NodeId, cx: &Context, id: u32) {
    let cx = cx.clone();
    if let Some(mut frame) = ui.frame_mut(node) {
        frame.set_on_click(move |ui, _| {
            let cx = cx.clone();
            crate::yoru_frontend::drag_scroll::click(ui, node, move |ui| {
                cx.navigate(ui, Route::Detail(id))
            });
        });
    }
    ui.change_cursor(node, Cursor::Click);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slide_motion_takes_the_shorter_direction_and_settles() {
        assert_eq!(slide_direction(4, 0, 5), 1.0);
        assert_eq!(slide_direction(0, 4, 5), -1.0);
        assert_eq!(remaining(0.0), 1.0);
        assert_eq!(remaining(0.5), 0.5);
        assert_eq!(remaining(1.0), 0.0);
    }

    #[test]
    fn shelf_arrows_move_whole_cards_and_clamp_at_either_end() {
        assert_eq!(page_scroll(0.0, 620.0, 2000.0, 204.0, 1.0), 612.0);
        assert_eq!(page_scroll(1300.0, 620.0, 2000.0, 204.0, 1.0), 1380.0);
        assert_eq!(page_scroll(10.0, 620.0, 2000.0, 204.0, -1.0), 0.0);
        assert_eq!(page_scroll(0.0, 620.0, 200.0, 204.0, 1.0), 0.0);
    }
}
