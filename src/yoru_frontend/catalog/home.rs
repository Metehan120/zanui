use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use yoru::{
    NodeId, TaskId, Ui,
    layout::{Align, Padding, StackLayout},
    raw_elements::frame::Frame,
    utils::{Color, Cursor, Size, Vec2},
    widgets::{Button, ButtonStyle, ScrollArea, ScrollAreaHandle},
};
use zanui::backend::{
    cache::{AnimePage, MediaKind, SearchPage},
    settings::MotionPreference,
};

use super::{
    Context, PageTarget, Route, Update, browser, cache_first, detail, format_name, kind_name,
    label, media_id, poster, replace, slot, title, wrapped,
};
use crate::yoru_frontend::{CLEAR, modal, motion, rail_width, theme};

const SPOTLIGHT_LIMIT: usize = 5;
const SLIDE_INTERVAL: Duration = Duration::from_secs(8);
const CARD_WIDTH: f32 = 188.0;
const CARD_GAP: f32 = 12.0;
const CARD_HEIGHT: f32 = super::cards::height(CARD_WIDTH);

pub(in crate::yoru_frontend) struct HomeState {
    media: MediaKind,
    offsets: [[f32; 3]; 2],
}

impl Default for HomeState {
    fn default() -> Self {
        Self {
            media: MediaKind::Anime,
            offsets: [[0.0; 3]; 2],
        }
    }
}

impl HomeState {
    pub(in crate::yoru_frontend) fn media(&self) -> MediaKind {
        self.media
    }
}

pub(in crate::yoru_frontend) fn media_buttons(ui: &mut Ui, cx: &Context) {
    let current = cx.home.borrow().media;
    for (name, media) in [("Anime", MediaKind::Anime), ("Manga", MediaKind::Manga)] {
        let active = current == media;
        let cx = cx.clone();
        Button::new(name, 56.0, 34.0)
            .style(if active {
                ButtonStyle {
                    background: theme::surface().lerp(theme::accent(), 0.13),
                    border_color: theme::surface().lerp(theme::accent(), 0.31),
                    text: theme::accent(),
                    ..theme::button()
                }
            } else {
                ButtonStyle {
                    background: CLEAR,
                    border_width: 0.0,
                    text: theme::muted(),
                    ..theme::button()
                }
            })
            .on_click(move |ui| {
                if cx.home.borrow().media != media {
                    cx.home.borrow_mut().media = media;
                    cx.mount(ui);
                }
            })
            .build(ui);
    }
}

fn inset(window_width: f32) -> f32 {
    if window_width < 1100.0 { 20.0 } else { 32.0 }
}

pub(super) fn mount(ui: &mut Ui, cx: &Context) {
    let (glass, tint, include_adult) = {
        let settings = cx.settings.borrow();
        (
            settings.glass_home_page,
            settings.show_glass_background_accent_tint,
            settings.enable_hentai,
        )
    };
    let width = ui.window_size().x();
    let pad = inset(width);
    let kind = cx.home.borrow().media;
    let mut backdrop = Frame::new(Size::Fill, Size::Fill, theme::background());
    if glass && tint {
        backdrop = backdrop.gradient(theme::background().lerp(theme::accent(), 0.06), 36.0);
    }
    let backdrop = ui.frame(backdrop);
    ui.child_of(backdrop, |ui| {
        let scroll = ScrollArea::new(Size::Fill, Size::Fill)
            .padding(Padding {
                top: 30.0,
                right: pad,
                bottom: 28.0,
                left: pad,
            })
            .gap(0.0)
            .scroll_bar(true)
            .build(ui, |_| {});
        let cx = cx.clipped_to(scroll.root);
        scroll.add(ui, |ui| {
            let spotlight = Spotlight::mount(ui, &cx, scroll.root, kind);
            space(ui, 48.0);
            let shelves = [
                (
                    browser::Order::Trending,
                    "In the conversation",
                    if kind == MediaKind::Manga {
                        "The manga everyone is talking about."
                    } else {
                        "The anime everyone is talking about."
                    },
                ),
                (
                    browser::Order::Popular,
                    "Worth the obsession",
                    "Big worlds. Unforgettable characters. All-time favorites.",
                ),
                (
                    browser::Order::Upcoming,
                    "On the horizon",
                    "Your next obsession is on its way.",
                ),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (order, heading, subtitle))| {
                let target = PageTarget::Media(browser::Criteria::feed(kind, order, include_adult));
                let featured = (index == 0).then(|| spotlight.clone());
                let shelf = Shelf::mount(
                    ui,
                    &cx,
                    (usize::from(kind == MediaKind::Manga), index),
                    heading,
                    subtitle,
                    target,
                    featured,
                    move |ui, cx| {
                        browser::open_discover(ui, cx, kind, order);
                    },
                );
                space(ui, 44.0);
                shelf.load(ui, false);
                shelf
            })
            .collect::<Vec<_>>();
            cx.refresh_action(ui, move |ui| {
                for shelf in &shelves {
                    shelf.load(ui, true);
                }
            });
        });
    });
}

#[derive(Clone)]
struct Shelf {
    cx: Context,
    scroll: ScrollAreaHandle,
    status: NodeId,
    target: PageTarget,
    loaded_at: Rc<Cell<Option<u64>>>,
    busy: Rc<Cell<bool>>,
    offset_key: (usize, usize),
    spotlight: Option<Spotlight>,
}

impl Shelf {
    #[allow(clippy::too_many_arguments)]
    fn mount(
        ui: &mut Ui,
        cx: &Context,
        offset_key: (usize, usize),
        title: &str,
        subtitle: &str,
        target: PageTarget,
        spotlight: Option<Spotlight>,
        view_all: impl FnMut(&mut Ui, &Context) + 'static,
    ) -> Self {
        let mut arrows = None;
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .gap(8.0)
                .align(Align::Center),
            |ui| {
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(5.0),
                    |ui| {
                        theme::text(title)
                            .font_size(23.0)
                            .selectable(false)
                            .build(ui);
                        label(ui, subtitle);
                    },
                );
                arrows = Some([shelf_button(ui, "‹"), shelf_button(ui, "›")]);
                let cx = cx.clone();
                let mut view_all = view_all;
                Button::new("View all", 70.0, 36.0)
                    .style(link_style())
                    .on_click(move |ui| view_all(ui, &cx))
                    .build(ui);
            },
        );
        space(ui, 20.0);
        let scroll = ScrollArea::new(Size::Fill, Size::Px(CARD_HEIGHT))
            .horizontal(true)
            .scroll_bar(true)
            .gap(CARD_GAP)
            .build(ui, |_| {});
        let status = slot(ui);
        let shelf = Self {
            cx: cx.clipped_to(scroll.root),
            scroll,
            status,
            target,
            loaded_at: Rc::default(),
            busy: Rc::default(),
            offset_key,
            spotlight,
        };
        let [previous, next] = arrows.expect("shelf header was mounted");
        for (button, direction) in [(previous, -1.0), (next, 1.0)] {
            button.set_on_click(ui, move |ui| {
                if let Some((offset, viewport, extent)) = shelf_geometry(ui, scroll) {
                    let x = page_scroll(offset, viewport, extent, direction);
                    if x != offset {
                        scroll.scroll_to(ui, Vec2::new(x, 0.0));
                    }
                }
            });
        }
        let current = shelf.clone();
        let mut last = (false, false);
        ui.on_update(scroll.root, move |ui, _| {
            let Some((offset, viewport, extent)) = shelf_geometry(ui, scroll) else {
                return;
            };
            if current.loaded_at.get().is_some() && extent > 0.0 {
                let stored = &mut current.cx.home.borrow_mut().offsets[offset_key.0][offset_key.1];
                *stored = offset;
            }
            let state = (offset > 1.0, offset < (extent - viewport).max(0.0) - 1.0);
            if state != last {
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
                last = state;
            }
        });
        scroll.add(ui, |ui| {
            for _ in 0..6 {
                ui.frame(panel(
                    Size::Px(CARD_WIDTH),
                    Size::Px(CARD_HEIGHT),
                    theme::alpha(theme::surface(), 120),
                ));
            }
        });
        shelf
    }

    fn load(&self, ui: &mut Ui, refresh: bool) {
        if self.busy.replace(true) {
            return;
        }
        ui.clear_children(self.status);
        let shelf = self.clone();
        cache_first(
            ui,
            &self.cx,
            self.status,
            self.target.clone().cached(1),
            self.target.clone().fetch(1, refresh),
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
                    if shelf.loaded_at.get().is_none() {
                        shelf.scroll.clear(ui);
                        shelf.show_cards(ui, false);
                    }
                    replace(ui, shelf.status, |ui| {
                        wrapped(ui, &format!("Couldn’t reach AniList: {error}"));
                        let shelf = shelf.clone();
                        super::action(ui, "Try again", 92.0, move |ui| shelf.load(ui, refresh));
                    });
                }
            },
        );
    }

    fn install(&self, ui: &mut Ui, data: SearchPage) {
        self.loaded_at.set(Some(data.fetched_at));
        let adult = self.cx.settings.borrow().enable_hentai;
        let items: Vec<_> = data
            .items
            .into_iter()
            .filter(|page| (adult || page.is_adult != Some(true)) && media_id(page.id).is_some())
            .collect();
        let offset = self.cx.home.borrow().offsets[self.offset_key.0][self.offset_key.1];
        self.scroll.clear(ui);
        self.show_cards(ui, !items.is_empty());
        self.scroll.add(ui, |ui| {
            for page in &items {
                super::cards::mount(ui, &self.cx, page, Size::Px(CARD_WIDTH), CARD_WIDTH);
            }
        });
        self.scroll.scroll_to(ui, Vec2::new(offset, 0.0));
        replace(ui, self.status, |ui| {
            if items.is_empty() {
                label(ui, "No titles found.");
            }
        });
        if let Some(spotlight) = &self.spotlight {
            spotlight.install(ui, items.into_iter().take(SPOTLIGHT_LIMIT).collect());
        }
    }

    fn show_cards(&self, ui: &mut Ui, visible: bool) {
        if let Some(mut frame) = ui.frame_mut(self.scroll.root) {
            frame.visible = visible;
            frame.geometry.height = Size::Px(if visible { CARD_HEIGHT } else { 0.0 });
        }
    }
}

fn shelf_geometry(ui: &mut Ui, shelf: ScrollAreaHandle) -> Option<(f32, f32, f32)> {
    let g = ui.frame_mut(shelf.root)?.geometry;
    (g.size.x() > 0.0).then_some((g.scroll.x(), g.size.x(), g.content.x()))
}

fn page_scroll(offset: f32, viewport: f32, extent: f32, direction: f32) -> f32 {
    let step = CARD_WIDTH + CARD_GAP;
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
    ButtonStyle {
        background: CLEAR,
        hover: if enabled { theme::surface() } else { CLEAR },
        text: if enabled {
            theme::foreground()
        } else {
            theme::alpha(theme::muted(), 115)
        },
        border_color: theme::alpha(theme::border(), if enabled { 255 } else { 128 }),
        font_size: 22.0,
        ..theme::button()
    }
}

fn shelf_button(ui: &mut Ui, text: &str) -> yoru::widgets::ButtonHandle {
    let button = Button::new(text, 36.0, 36.0)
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
    state: Rc<RefCell<Slides>>,
}

#[derive(Default)]
struct Slides {
    items: Vec<AnimePage>,
    active: usize,
    hovered: bool,
    timer: Option<TaskId>,
}

impl Spotlight {
    fn mount(ui: &mut Ui, cx: &Context, scroll: NodeId, media: MediaKind) -> Self {
        let root = ui.frame(panel(Size::Fill, Size::Auto, panel_fill(cx)));
        let view = Self {
            cx: cx.clone(),
            root,
            scroll,
            media,
            state: Rc::default(),
        };
        let enter = view.clone();
        let leave = view.clone();
        if let Some(mut frame) = ui.frame_mut(root) {
            frame.set_on_hover(move |ui, _| {
                enter.state.borrow_mut().hovered = true;
                enter.sync_timer(ui);
            });
            frame.set_on_leave(move |ui, _| {
                leave.state.borrow_mut().hovered = false;
                leave.sync_timer(ui);
            });
        }
        let timer = view.clone();
        ui.on_update(scroll, move |ui, _| timer.sync_timer(ui));
        view.paint(ui);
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
        self.paint(ui);
        self.sync_timer(ui);
    }

    fn select(&self, ui: &mut Ui, index: usize) {
        if index >= self.state.borrow().items.len() {
            return;
        }
        let changed = self.state.borrow().active != index;
        self.state.borrow_mut().active = index;
        self.cancel_timer(ui);
        if changed {
            self.paint(ui);
        }
        self.sync_timer(ui);
    }

    fn cancel_timer(&self, ui: &mut Ui) {
        if let Some(timer) = self.state.borrow_mut().timer.take() {
            ui.cancel(timer);
        }
    }

    fn sync_timer(&self, ui: &mut Ui) {
        let eligible = {
            let state = self.state.borrow();
            state.items.len() > 1 && !state.hovered
        };
        let offset = ui.scroll_of(self.scroll).unwrap_or(Vec2::ZERO).y();
        let height = ui
            .frame_mut(self.root)
            .map_or(0.0, |frame| frame.geometry.size.y());
        // The spotlight is the first child, 30px below the top of the viewport.
        if !eligible
            || height <= 0.0
            || offset >= height + 30.0
            || self.cx.settings.borrow().motion == MotionPreference::Reduced
        {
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
                    view.select(ui, index);
                }));
        }
    }

    fn paint(&self, ui: &mut Ui) {
        let state = self.state.borrow();
        let Some(page) = state.items.get(state.active) else {
            replace(ui, self.root, |ui| welcome(ui, &self.cx, self.media));
            return;
        };
        let window = ui.window_size().x();
        let width = window - rail_width(window) - 2.0 * inset(window) - 32.0;
        let cover = (width * 0.20).clamp(120.0, 160.0);

        replace(ui, self.root, |ui| {
            ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Auto)
                    .padding(16.0)
                    .gap(20.0),
                |ui| {
                    let art = poster(ui, &self.cx, &page.image, cover, cover * 1.42);
                    if let Some(mut frame) = ui.frame_mut(art) {
                        frame.style.radius = yoru::utils::Corners::all(10.0);
                    }
                    motion::poster_hover(ui, art, &self.cx.settings);
                    if let Some(id) = media_id(page.id) {
                        open_on_click(ui, art, &self.cx, id);
                    }
                    ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
                        |ui| {
                            self.header(ui, state.active, state.items.len());
                            spotlight_copy(ui, &self.cx, page);
                        },
                    );
                },
            );
        });
    }

    fn header(&self, ui: &mut Ui, active: usize, count: usize) {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Px(28.0))
                .align(Align::Center)
                .gap(2.0),
            |ui| {
                eyebrow(ui, "IN THE SPOTLIGHT");
                if count < 2 {
                    return;
                }
                let style = ButtonStyle {
                    font_size: 20.0,
                    ..link_style()
                };
                let view = self.clone();
                Button::new("‹", 28.0, 28.0)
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
                Button::new("›", 28.0, 28.0)
                    .style(style)
                    .on_click(move |ui| view.select(ui, (active + 1) % count))
                    .build(ui);
            },
        );
    }
}

fn spotlight_copy(ui: &mut Ui, cx: &Context, page: &AnimePage) {
    let name = title(page, cx.settings.borrow().title_language);
    theme::text(name)
        .font_size(28.0)
        .max_lines(2)
        .selectable(false)
        .build(ui);
    ui.stack(
        StackLayout::horizontal(Size::Fill, Size::Px(32.0))
            .gap(14.0)
            .align(Align::Center),
        |ui| {
            if let Some(score) = page.average_score {
                let badge = ui.frame(
                    Frame::new(
                        Size::Px(58.0),
                        Size::Px(32.0),
                        theme::alpha(theme::gold(), 28),
                    )
                    .radius(6)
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
            if page.media_type == Some(MediaKind::Manga) {
                if let Some(chapters) = page.chapters {
                    meta.push(format!("{chapters} chapters"));
                }
            } else if let Some(episodes) = page.episodes {
                meta.push(format!("{episodes} episodes"));
            }
            label(ui, &meta.join("  ·  "));
        },
    );
    let summary = detail::description(&page.description);
    let summary = if summary.is_empty() {
        "A new world is waiting. Find your next favorite."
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
        let cx = cx.clone();
        modal::primary(
            if page.media_type == Some(MediaKind::Manga) {
                "›  Explore this manga"
            } else {
                "›  Explore this anime"
            },
            160.0,
        )
        .on_click(move |ui| cx.navigate(ui, Route::Detail(id)))
        .build(ui);
    }
}

fn welcome(ui: &mut Ui, cx: &Context, media: MediaKind) {
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto)
            .padding(28.0)
            .gap(14.0),
        |ui| {
            eyebrow(ui, "WELCOME TO YOUR NEXT OBSESSION");
            theme::text("Great stories start here.")
                .font_size(36.0)
                .selectable(false)
                .build(ui);
            label(
                ui,
                "Discover what’s trending, find an old favorite, or fall into something new.",
            );
            let cx = cx.clone();
            modal::primary("Explore the catalog", 162.0)
                .on_click(move |ui| {
                    browser::open_discover(ui, &cx, media, browser::Order::Trending)
                })
                .build(ui);
        },
    );
}

fn eyebrow(ui: &mut Ui, text: &str) {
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
        .radius(12)
        .border(1.0, theme::border())
}

pub(super) fn space(ui: &mut Ui, height: f32) {
    ui.frame(Frame::new(Size::Fill, Size::Px(height), CLEAR));
}

pub(super) fn open_on_click(ui: &mut Ui, node: NodeId, cx: &Context, id: u32) {
    let cx = cx.clone();
    if let Some(mut frame) = ui.frame_mut(node) {
        frame.set_on_click(move |ui, _| cx.navigate(ui, Route::Detail(id)));
    }
    ui.change_cursor(node, Cursor::Click);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shelf_arrows_move_whole_cards_and_clamp_at_either_end() {
        assert_eq!(page_scroll(0.0, 620.0, 2000.0, 1.0), 600.0);
        assert_eq!(page_scroll(1300.0, 620.0, 2000.0, 1.0), 1380.0);
        assert_eq!(page_scroll(10.0, 620.0, 2000.0, -1.0), 0.0);
        assert_eq!(page_scroll(0.0, 620.0, 200.0, 1.0), 0.0);
    }
}
