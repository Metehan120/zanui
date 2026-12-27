//! Native character and studio discovery backed by AniList's shared catalog cache.

use crate::yoru_frontend::cancel;
use crate::yoru_frontend::theme;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
    time::Duration,
};

use pulldown_cmark::{Event, Parser, TagEnd};
use yoru::{
    NodeId, Ui,
    layout::{Align, Axis, GridLayout, StackLayout},
    raw_elements::frame::Frame,
    utils::{Cursor, Icon, Size, Vec2},
    widgets::{ButtonStyle, ScrollArea, ScrollAreaHandle, Text, TextInputHandle},
};
use zanui::backend::{
    cache::{AnimePage, MediaKind},
    community::{self, Character, CharacterMedia, CharacterPage},
    settings::{Settings, SettingsStore},
    studios::{self, StudioAnimeSort, StudioCatalog, StudioPage},
};

use crate::yoru_frontend::controls::{Button, ButtonHandle};

use super::{
    CLEAR, Context, Route, action, action_button, failure, heading,
    i18n::{fill, tr},
    label, markdown, motion, page,
    parts::{self, Update},
    row,
    skeleton::Skeleton,
};

const APPEARANCES_PER_PAGE: usize = 20;
const GRID_GAP: f32 = page::GAP;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(70);

#[derive(Clone, Copy)]
enum Kind {
    Characters,
    Studios,
}

impl Kind {
    fn favorites(self, settings: &Settings) -> &BTreeSet<u32> {
        match self {
            Self::Characters => &settings.favorite_characters,
            Self::Studios => &settings.favorite_studios,
        }
    }

    fn favorites_mut(self, settings: &mut Settings) -> &mut BTreeSet<u32> {
        match self {
            Self::Characters => &mut settings.favorite_characters,
            Self::Studios => &mut settings.favorite_studios,
        }
    }
}

#[derive(Clone)]
struct Listing {
    source: Source,
    page: u32,
}

#[derive(Clone)]
enum Source {
    Search(String),
    Favorites,
    Cast(u32),
}

#[derive(Clone)]
enum Request {
    List(Listing),
    Character(u32),
    Studio(StudioListing),
}

#[derive(Clone, Copy)]
struct StudioListing {
    id: u32,
    page: u32,
    sort: StudioAnimeSort,
}

impl StudioListing {
    fn new(id: u32) -> Self {
        Self {
            id,
            page: 1,
            sort: StudioAnimeSort::default(),
        }
    }

    fn sorted(self, sort: StudioAnimeSort) -> Self {
        Self {
            sort,
            page: 1,
            ..self
        }
    }
}

enum Data {
    Characters(Listing, CharacterPage),
    Studios(Listing, StudioPage),
    Character(Character),
    Studio(StudioCatalog, StudioListing),
}

impl Request {
    async fn fetch(
        self,
        kind: Kind,
        favorites: Vec<u32>,
        include_adult: bool,
        force: bool,
        on_part: impl Fn(Data) + Send + Sync,
    ) -> Result<Data, String> {
        match self {
            Self::List(
                list @ Listing {
                    source: Source::Cast(id),
                    page,
                },
            ) => {
                let credits = if force {
                    community::refresh_media_characters(id, page).await?
                } else {
                    community::media_characters(id, page).await?
                };
                Ok(Data::Characters(list, credits))
            }
            Self::List(list) => match kind {
                Kind::Characters => {
                    let page = match &list.source {
                        Source::Search(query) if force => {
                            community::refresh_characters(query, list.page).await?
                        }
                        Source::Search(query) => community::characters(query, list.page).await?,
                        Source::Cast(_) => unreachable!(),
                        Source::Favorites if favorites.is_empty() => CharacterPage::default(),
                        Source::Favorites => {
                            community::favorite_characters(&favorites, list.page, force).await?
                        }
                    };
                    Ok(Data::Characters(list, page))
                }
                Kind::Studios => {
                    let page = match &list.source {
                        Source::Search(query) if force => {
                            studios::refresh_studios(query, list.page).await?
                        }
                        Source::Search(query) => studios::search_studios(query, list.page).await?,
                        Source::Cast(_) => unreachable!(),
                        Source::Favorites if favorites.is_empty() => StudioPage::default(),
                        Source::Favorites => {
                            studios::favorite_studios(&favorites, list.page, force).await?
                        }
                    };
                    Ok(Data::Studios(list, page))
                }
            },
            Self::Character(id) if force => {
                community::refresh_character(id).await.map(Data::Character)
            }
            Self::Character(id) => {
                let part = |character: &Character| on_part(Data::Character(character.clone()));
                community::character(id, part).await.map(Data::Character)
            }
            Self::Studio(listing) => {
                let StudioListing { id, page, sort } = listing;
                let catalog = if force {
                    studios::refresh_studio_catalog(id, page as i32, include_adult, sort).await?
                } else {
                    studios::studio_catalog(id, page as i32, include_adult, sort).await?
                };
                Ok(Data::Studio(catalog, listing))
            }
        }
    }
}

#[derive(Clone)]
struct Browser {
    cx: Context,
    kind: Kind,
    scroll: ScrollAreaHandle,
    listing: Rc<RefCell<Listing>>,
    visit: Rc<Visit>,
    /// Page title block above the toolbar; absent inside the cast modal.
    header: Option<NodeId>,
    /// The search below it.
    toolbar: Option<NodeId>,
    /// All of the above, which a character's page hides.
    head: Option<NodeId>,
    favorites_tab: Rc<Cell<Option<ButtonHandle>>>,
    feed: Rc<RefCell<Feed>>,
}

/// What the page shows, to show it again when the reader comes back from a title.
#[derive(Default)]
struct Visit {
    listing: RefCell<Option<Listing>>,
    /// The character or studio opened from the list.
    detail: RefCell<Option<Request>>,
    list_scroll: Cell<f32>,
}

/// The growing grid on screen and the request that appends its next page.
#[derive(Default)]
struct Feed {
    scope: Option<NodeId>,
    grid: Option<NodeId>,
    status: Option<NodeId>,
    next: Option<Request>,
    loading: bool,
    /// The first page is loading, or being refreshed.
    busy: bool,
    /// It was refreshed, so the pages after it are too.
    fresh: bool,
}

/// The titles a character is in, which may still be loading.
#[derive(Clone, Default)]
struct Appearances {
    media: Rc<RefCell<Vec<CharacterMedia>>>,
    title: Rc<Cell<Option<NodeId>>>,
    status: Rc<Cell<Option<NodeId>>>,
}

impl Appearances {
    fn set(&self, ui: &mut Ui, media: Vec<CharacterMedia>, more: bool) {
        let total = media.len();
        *self.media.borrow_mut() = media;
        let title = match total {
            0 => tr("related_titles").to_owned(),
            _ => format!(
                "{}  ·  {total}{}",
                tr("related_titles"),
                if more { "+" } else { "" }
            ),
        };
        refill(ui, &self.title, |ui| page::section(ui, &title, Size::Fill));
        refill(ui, &self.status, |ui| {
            if more {
                label(ui, tr("loading_more"));
            } else if total == 0 {
                label(ui, tr("no_related_titles_yet"));
            }
        });
    }

    fn fail(&self, ui: &mut Ui, error: &str, retry: impl Fn(&mut Ui) + 'static) {
        refill(ui, &self.status, |ui| {
            failure::note(ui, tr("could_not_load_more_titles"), error, |ui| {
                failure::retry(ui, false, retry)
            });
        });
    }
}

fn refill(ui: &mut Ui, slot: &Cell<Option<NodeId>>, content: impl FnOnce(&mut Ui)) {
    if let Some(slot) = slot.get()
        && ui.clear_children(slot)
    {
        ui.child_of(slot, content);
    }
}

/// Start fetching before the reader reaches the last card.
const PREFETCH_DISTANCE: f32 = 600.0;

thread_local! {
    /// A title whose cast the Characters page should open with, set by the cast dialog.
    static CAST_PAGE: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}

pub(super) fn open_cast(ui: &mut Ui, cx: &Context, id: u32) {
    let title = tr("meet_the_characters");
    let window = ui.window_size();
    let dialog = cx.modals.show_wide(
        ui,
        title,
        (window.x() * 0.8).clamp(480.0, 980.0),
        window.y() * 0.9,
    );
    let scroll = dialog.body;
    let page = cx.clone();
    ui.child_of(dialog.footer, |ui| {
        super::action(ui, tr("open_characters_page"), 190.0, move |ui| {
            CAST_PAGE.set(Some(id));
            page.modals.close(ui);
            page.navigate(ui, Route::Characters);
        });
    });
    // Modals are siblings of the catalog scroll area, not clipped by it.
    let mut cx = cx.clone();
    cx.clips.clear();
    let listing = Listing {
        source: Source::Cast(id),
        page: 1,
    };
    let browser = Browser {
        cx: cx.clipped_to(scroll.root),
        kind: Kind::Characters,
        scroll,
        listing: Rc::new(RefCell::new(listing.clone())),
        visit: Rc::default(),
        header: None,
        toolbar: None,
        head: None,
        favorites_tab: Rc::default(),
        feed: Rc::default(),
    };
    browser.load(ui, Request::List(listing));
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, parent: NodeId, route: &Route) {
    let (kind, studio) = match *route {
        Route::Characters => (Kind::Characters, None),
        Route::Studios => (Kind::Studios, None),
        Route::Studio(id) => (Kind::Studios, Some(id)),
        _ => return,
    };
    ui.child_of(parent, |ui| {
        let inset = super::chrome::page_inset(ui.window_size().x());
        ui.stack(StackLayout::vertical(Size::Fill, Size::Fill), |ui| {
            let (whole, head) = page::head_with_frame(ui);
            let mut header = head;
            let mut toolbar = head;
            ui.child_of(head, |ui| {
                header = ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |_| {});
                toolbar = ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(10.0),
                    |_| {},
                );
            });
            let scroll = ScrollArea::new(Size::Fill, Size::Fill)
                .scroll_bar(true)
                .padding(yoru::layout::Padding {
                    top: page::GAP,
                    bottom: page::BOTTOM,
                    left: inset,
                    right: inset,
                })
                .build(ui, |_| {});
            page::follow_inset(ui, scroll.content);
            crate::yoru_frontend::drag_scroll::vertical(scroll.root);
            let cast = if matches!(kind, Kind::Characters) && studio.is_none() {
                CAST_PAGE.take()
            } else {
                None
            };
            let visit: Rc<Visit> = cx.kept();
            let listing = Listing {
                source: cast.map_or_else(|| Source::Search(String::new()), Source::Cast),
                page: 1,
            };
            let listing = visit.listing.borrow().clone().unwrap_or(listing);
            let detail = visit.detail.borrow().clone();
            let browser = Browser {
                cx: cx.clipped_to(scroll.root),
                kind,
                scroll,
                listing: Rc::new(RefCell::new(listing.clone())),
                visit,
                header: Some(header),
                toolbar: Some(toolbar),
                head: Some(whole),
                favorites_tab: Rc::default(),
                feed: Rc::default(),
            };
            browser.build_toolbar(ui, toolbar);
            let request = detail
                .or_else(|| studio.map(|id| Request::Studio(StudioListing::new(id))))
                .unwrap_or(Request::List(listing));
            browser.load(ui, request);
            let feed = browser.feed.clone();
            cx.refresh_action(
                ui,
                move || super::Work::loading(feed.borrow().busy),
                move |ui| browser.refresh(ui),
            );
        });
    });
}

/// The search field takes the toolbar's width minus the Search and Clear buttons.
fn input_width(ui: &Ui, tab: bool) -> f32 {
    let window = ui.window_size().x();
    let page = window - super::rail_width(window) - 2.0 * super::chrome::page_inset(window);
    // Two buttons, the favorites tab and the gaps around them.
    (page - (78.0 + 72.0) - 2.0 * 8.0 - if tab { 218.0 } else { 0.0 }).max(120.0)
}

impl Browser {
    fn set_header(&self, ui: &mut Ui, title: &str, subtitle: &str) {
        let Some(header) = self.header else { return };
        ui.clear_children(header);
        ui.child_of(header, |ui| {
            page::title(ui, title, subtitle);
        });
    }

    fn list_title(&self, list: &Listing) -> (String, String) {
        let favorites = self.kind.favorites(&self.cx.settings.borrow()).len();
        let characters = matches!(self.kind, Kind::Characters);
        match (&list.source, characters) {
            (Source::Cast(_), _) => (tr("characters_cast").to_owned(), String::new()),
            (Source::Search(query), true) if query.is_empty() => (
                tr("popular_characters").to_owned(),
                tr("discover_the_faces_behind_your_favorite_stories").to_owned(),
            ),
            (Source::Search(query), true) => (
                tr("character_search").to_owned(),
                tr("results_for_search").replace("{search}", query),
            ),
            (Source::Favorites, true) => (
                tr("favorite_characters").to_owned(),
                fill(tr("saved_locally"), &[&favorites.to_string()]),
            ),
            (source, false) => (
                match source {
                    Source::Favorites => tr("favorite_studios"),
                    Source::Search(query) if query.is_empty() => tr("popular_studios"),
                    _ => tr("studio_search"),
                }
                .to_owned(),
                tr("find_the_animation_studios_and_producers_behind").to_owned(),
            ),
        }
    }

    fn list_header(&self, ui: &mut Ui, list: &Listing) {
        let (title, subtitle) = self.list_title(list);
        self.show_toolbar(ui, true);
        self.set_header(ui, &title, &subtitle);
    }

    /// The search is for the lists, not for the page of one character or studio.
    fn show_toolbar(&self, ui: &mut Ui, visible: bool) {
        if let Some(mut toolbar) = self.toolbar.and_then(|id| ui.stack_mut(id)) {
            toolbar.visible = visible;
        }
        self.show_head(ui, true);
    }

    fn show_head(&self, ui: &mut Ui, visible: bool) {
        if let Some(mut head) = self.head.and_then(|id| ui.stack_mut(id)) {
            head.visible = visible;
        }
    }

    /// The way back to the list, before the name if the page doesn't show it itself.
    fn detail_header(&self, ui: &mut Ui, name: Option<(&str, &str)>) {
        let Some(header) = self.header else { return };
        self.show_toolbar(ui, false);
        ui.clear_children(header);
        ui.child_of(header, |ui| {
            ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Auto)
                    .align(Align::Center)
                    .gap(12.0),
                |ui| {
                    self.back(ui);
                    if let Some((name, about)) = name {
                        page::title(ui, name, about);
                    }
                },
            );
        });
    }

    fn mark_favorites_tab(&self, ui: &mut Ui, favorites: bool) {
        if let Some(tab) = self.favorites_tab.get() {
            tab.set_style(ui, theme::segment(favorites));
        }
    }

    fn build_toolbar(&self, ui: &mut Ui, toolbar: NodeId) {
        let kind = self.kind;
        let favorites = kind.favorites(&self.cx.settings.borrow()).len();
        let studios = matches!(kind, Kind::Studios);
        let line = || {
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .align(Align::Center)
                .gap(8.0)
        };
        ui.child_of(toolbar, |ui| {
            let placeholder = if studios {
                tr("studio_name_e_g_kyoto_animation")
            } else {
                tr("search_all_characters")
            };
            let submit = self.clone();
            let mut search = None;
            ui.stack(line(), |ui| {
                let field = theme::input(input_width(ui, !studios))
                    .placeholder(placeholder)
                    .on_submit(move |ui, query| submit.search(ui, query))
                    .build(ui);
                if let Source::Search(query) = &self.listing.borrow().source {
                    field.set_text(ui, query);
                }
                search = Some(field.clone());
                let (page, input) = (self.clone(), field.clone());
                action(ui, tr("search"), 78.0, move |ui| {
                    page.search(ui, &input.text())
                });
                let (page, input) = (self.clone(), field.clone());
                action(ui, tr("clear"), 72.0, move |ui| {
                    input.set_text(ui, "");
                    page.search(ui, "");
                });
                if !studios {
                    self.favorites_toggle(ui, field, favorites);
                }
            });
            let search = search.expect("toolbar row builds the search field");
            let (field, last) = (search.clone(), Cell::new(0.0_f32));
            ui.on_update(toolbar, move |ui, _| {
                let width = input_width(ui, !studios);
                if (width - last.replace(width)).abs() > 0.5 {
                    field.set_width(ui, width);
                }
            });
            if studios {
                ui.stack(line(), |ui| {
                    theme::text(tr("text_try"))
                        .width(Size::Auto)
                        .selectable(false)
                        .color(theme::muted())
                        .build(ui);
                    for name in ["Kyoto Animation", "MAPPA", "ufotable", "WIT Studio"] {
                        let (page, input) = (self.clone(), search.clone());
                        Button::new(name, 8.0 * name.len() as f32 + 24.0, 28.0)
                            .style(ButtonStyle {
                                background: theme::alpha(theme::accent(), 18),
                                hover: theme::alpha(theme::accent(), 34),
                                text: theme::accent(),
                                border_width: 0.0,
                                radius: theme::radius(6),
                                font_size: 12.0,
                                ..theme::button()
                            })
                            .on_click(move |ui| {
                                input.set_text(ui, name);
                                page.search(ui, name);
                            })
                            .build(ui);
                    }
                    self.favorites_toggle(ui, search.clone(), favorites);
                });
            }
        });
    }

    fn favorites_toggle(&self, ui: &mut Ui, field: TextInputHandle, favorites: usize) {
        let (page, input) = (self.clone(), field);
        let selected = matches!(self.listing.borrow().source, Source::Favorites);
        let tab = Button::new(
            &fill(tr("filter_by_favorites"), &[&favorites.to_string()]),
            210.0,
            34.0,
        )
        .style(theme::segment(selected))
        .on_click(move |ui| {
            input.set_text(ui, "");
            let favorites = matches!(page.listing.borrow().source, Source::Favorites);
            page.load(
                ui,
                Request::List(Listing {
                    source: if favorites {
                        Source::Search(String::new())
                    } else {
                        Source::Favorites
                    },
                    page: 1,
                }),
            );
        })
        .build(ui);
        self.favorites_tab.set(Some(tab));
    }

    fn screen(&self, ui: &mut Ui, draw: impl FnOnce(&mut Ui)) -> NodeId {
        self.scroll.clear(ui);
        self.scroll.scroll_to(ui, Vec2::ZERO);
        let mut scope = None;
        self.scroll.add(ui, |ui| {
            scope = Some(ui.stack(StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0), draw));
        });
        scope.expect("scroll area builds a screen")
    }

    fn search(&self, ui: &mut Ui, query: &str) {
        self.load(
            ui,
            Request::List(Listing {
                source: Source::Search(query.trim().to_owned()),
                page: 1,
            }),
        );
    }

    fn load(&self, ui: &mut Ui, request: Request) {
        if let Request::List(list) = &request {
            self.visit.listing.replace(Some(list.clone()));
            self.visit.detail.replace(None);
            *self.listing.borrow_mut() = list.clone();
            self.list_header(ui, list);
            self.mark_favorites_tab(ui, matches!(list.source, Source::Favorites));
        } else {
            let from_list = self.visit.detail.replace(Some(request.clone())).is_none();
            // Without a list on screen, there is no position to keep.
            if from_list && self.feed.borrow().scope.is_some() {
                let scroll = super::page_scroll::position(ui, self.scroll.root);
                self.visit.list_scroll.set(scroll);
            }
            self.detail_header(ui, None);
            self.show_head(ui, !matches!(request, Request::Character(_)));
        }
        let mut stop = cancel::PAGE.listen();
        let (favorites, include_adult) = self.fetch_args(&request);
        let scope = self.screen(ui, |ui| {
            if matches!(&request, Request::Character(_)) {
                self.back(ui);
            }
            placeholders(ui, &self.cx, self.kind, &request);
        });
        *self.feed.borrow_mut() = Feed {
            scope: Some(scope),
            busy: true,
            ..Feed::default()
        };
        let kind = self.kind;
        let pending = request.clone();
        let browser = self.clone();
        // A character that is on screen while the rest of its titles load.
        let mut open: Option<Appearances> = None;
        parts::load(
            ui,
            &self.cx,
            scope,
            move |parts| async move {
                let on_part = |data| parts.show(data);
                let fetch = pending.fetch(kind, favorites, include_adult, false, on_part);
                stop.guard(async {
                    tokio::time::timeout(REQUEST_TIMEOUT, fetch)
                        .await
                        .map_err(|_| tr("anilist_took_too_long").to_owned())?
                })
                .await
            },
            move |ui, update| {
                let (result, more) = match update {
                    Update::Preview(data) => (Ok(data), true),
                    Update::Finished(result) => (result, false),
                };
                browser.feed.borrow_mut().busy = more;
                if let Some(open) = &open {
                    match result {
                        Ok(Data::Character(character)) => open.set(ui, character.media, more),
                        Ok(_) => (),
                        Err(error) => {
                            let retry = browser.clone();
                            let failed = request.clone();
                            open.fail(ui, &error, move |ui| retry.load(ui, failed.clone()));
                        }
                    }
                    return;
                }
                // A new search, page, or detail replaces this request's node.
                if !ui.clear_children(scope) {
                    return;
                }
                ui.child_of(scope, |ui| match result {
                    Ok(data) => open = browser.draw(ui, data, more),
                    Err(error) => {
                        failure::page(ui, tr("anilist_load_failed"), &error, |ui| {
                            let retry = browser.clone();
                            let failed = request.clone();
                            failure::retry(ui, true, move |ui| retry.load(ui, failed.clone()));
                            if matches!(&request, Request::Character(_)) {
                                browser.back(ui);
                            }
                        });
                    }
                });
            },
        );
    }

    fn draw(&self, ui: &mut Ui, data: Data, more: bool) -> Option<Appearances> {
        match data {
            Data::Characters(list, page) => self.characters(ui, list, page),
            Data::Studios(list, page) => self.studios(ui, list, page),
            Data::Studio(catalog, page) => self.studio(ui, catalog, page),
            Data::Character(character) => return Some(self.character(ui, character, more)),
        }
        None
    }

    /// Asks AniList again. What is on screen stays until the answer is there.
    fn refresh(&self, ui: &mut Ui) {
        let Some(scope) = self.feed.borrow().scope else {
            return;
        };
        let detail = self.visit.detail.borrow().clone();
        let is_list = detail.is_none();
        let request = detail.unwrap_or_else(|| Request::List(self.listing.borrow().clone()));
        self.feed.borrow_mut().busy = true;
        let mut stop = cancel::PAGE.listen();
        let (favorites, include_adult) = self.fetch_args(&request);
        let kind = self.kind;
        let browser = self.clone();
        self.cx.task(
            ui,
            scope,
            async move {
                let fetch = request.fetch(kind, favorites, include_adult, true, |_| ());
                stop.guard(async {
                    tokio::time::timeout(REQUEST_TIMEOUT, fetch)
                        .await
                        .map_err(|_| tr("anilist_took_too_long").to_owned())?
                })
                .await
            },
            move |ui, result| {
                let data = match result {
                    Ok(data) => data,
                    Err(error) => {
                        browser.feed.borrow_mut().busy = false;
                        if cancel::is(&error) {
                            return;
                        }
                        let title = tr("detail_refresh_failed");
                        let reason = failure::reason(&error);
                        browser.cx.notifications.push(ui, title, reason);
                        return;
                    }
                };
                let root = browser.scroll.root;
                let scroll = super::page_scroll::position(ui, root);
                // A new screen also drops a next page that is still loading for the old one.
                let scope = browser.screen(ui, |_| {});
                *browser.feed.borrow_mut() = Feed {
                    scope: Some(scope),
                    fresh: true,
                    ..Feed::default()
                };
                ui.child_of(scope, |ui| {
                    browser.draw(ui, data, false);
                });
                // A list starts over with its first page.
                if !is_list {
                    super::page_scroll::restore(ui, root, scroll);
                }
            },
        );
    }

    fn fetch_args(&self, request: &Request) -> (Vec<u32>, bool) {
        let settings = self.cx.settings.borrow();
        let favorites = if matches!(
            request,
            Request::List(Listing {
                source: Source::Favorites,
                ..
            })
        ) {
            self.kind.favorites(&settings).iter().copied().collect()
        } else {
            Vec::new()
        };
        (favorites, settings.enable_hentai)
    }

    fn near_end(&self, ui: &mut Ui) -> bool {
        ui.frame_mut(self.scroll.root).is_some_and(|frame| {
            let g = frame.geometry;
            g.size.y() > 0.0 && g.content.y() - g.scroll.y() - g.size.y() <= PREFETCH_DISTANCE
        })
    }

    /// Place the status line and the watcher that asks for more when the reader nears the end.
    fn begin_feed(&self, ui: &mut Ui, grid: NodeId, next: Option<Request>) {
        let status = ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(6.0),
            |_| {},
        );
        let watcher = ui.frame(Frame::new(Size::Fill, Size::Px(0.0), CLEAR));
        {
            let mut feed = self.feed.borrow_mut();
            feed.grid = Some(grid);
            feed.status = Some(status);
            feed.next = next;
        }
        let browser = self.clone();
        ui.on_update(watcher, move |ui, _| {
            let ready = {
                let feed = browser.feed.borrow();
                !feed.loading && feed.next.is_some()
            };
            if ready && browser.near_end(ui) {
                let request = browser.feed.borrow_mut().next.take();
                if let Some(request) = request {
                    browser.load_more(ui, request);
                }
            }
        });
    }

    fn load_more(&self, ui: &mut Ui, request: Request) {
        let (scope, status, fresh) = {
            let mut feed = self.feed.borrow_mut();
            feed.loading = true;
            (feed.scope, feed.status, feed.fresh)
        };
        let (Some(scope), Some(status)) = (scope, status) else {
            return;
        };
        ui.clear_children(status);
        ui.child_of(status, |ui| label(ui, tr("loading_more")));
        let (favorites, include_adult) = self.fetch_args(&request);
        let kind = self.kind;
        let pending = request.clone();
        let browser = self.clone();
        self.cx.task(
            ui,
            scope,
            async move {
                tokio::time::timeout(
                    REQUEST_TIMEOUT,
                    pending.fetch(kind, favorites, include_adult, fresh, |_| ()),
                )
                .await
                .map_err(|_| tr("anilist_took_too_long").to_owned())?
            },
            move |ui, result| {
                ui.clear_children(status);
                browser.feed.borrow_mut().loading = false;
                match result {
                    Ok(data) => browser.append(ui, data),
                    Err(error) => {
                        let retry = browser.clone();
                        ui.child_of(status, |ui| {
                            failure::note(ui, tr("anilist_load_failed"), &error, |ui| {
                                failure::retry(ui, false, move |ui| {
                                    retry.load_more(ui, request.clone())
                                })
                            });
                        });
                    }
                }
            },
        );
    }

    fn append(&self, ui: &mut Ui, data: Data) {
        let Some(grid) = self.feed.borrow().grid else {
            return;
        };
        let next = match data {
            Data::Characters(list, page) => {
                ui.child_of(grid, |ui| self.character_cards(ui, page.items));
                next_list(list, page.has_next_page)
            }
            Data::Studios(list, page) => {
                ui.child_of(grid, |ui| self.studio_cards(ui, page.items));
                next_list(list, page.has_next_page)
            }
            Data::Studio(catalog, listing) => {
                ui.child_of(grid, |ui| self.anime_cards(ui, &catalog.page.items));
                (catalog.page.has_next_page && listing.page < i32::MAX as u32).then(|| {
                    Request::Studio(StudioListing {
                        page: listing.page + 1,
                        ..listing
                    })
                })
            }
            Data::Character(_) => None,
        };
        self.feed.borrow_mut().next = next;
    }

    fn back(&self, ui: &mut Ui) {
        let browser = self.clone();
        let (title, _) = self.list_title(&self.listing.borrow());
        let width = ui
            .text_width(&title, 13.0, yoru::utils::Font::Default)
            .unwrap_or(8.0 * title.chars().count() as f32)
            .ceil();
        Button::new(&title, width + 52.0, theme::ACTION_HEIGHT)
            .icon(Icon::ArrowLeft)
            .style(
                if self.head.is_some() && matches!(self.kind, Kind::Studios) {
                    theme::button()
                } else {
                    theme::segment(false)
                },
            )
            .on_click(move |ui| {
                let list = browser.listing.borrow().clone();
                browser.load(ui, Request::List(list));
                let scroll = browser.visit.list_scroll.take();
                if !browser.cx.settings.borrow().look.back_to_top {
                    super::page_scroll::restore(ui, browser.scroll.root, scroll);
                }
            })
            .build(ui);
    }

    fn list_heading(&self, ui: &mut Ui, list: &Listing, empty: bool) {
        if !empty {
            return;
        }
        let (title, message) = match (&list.source, self.kind) {
            (Source::Favorites, Kind::Characters) if list.page == 1 => (
                tr("no_favorite_characters_to_show"),
                tr("save_characters_with_the_heart_on_a"),
            ),
            (Source::Favorites, Kind::Studios) if list.page == 1 => (
                tr("no_favorite_studios_yet"),
                tr("turn_off_filter_by_favorites_and_use"),
            ),
            (Source::Cast(_), _) if list.page == 1 => (
                tr("no_characters_found"),
                tr("no_cast_is_available_for_this_title"),
            ),
            (_, Kind::Characters) => (
                tr("no_characters_found"),
                tr("try_another_name_or_browse_popular_characters"),
            ),
            (_, Kind::Studios) => (
                tr("no_studios_found"),
                tr("try_a_shorter_name_check_the_spelling"),
            ),
        };
        let icon = if matches!(list.source, Source::Favorites) {
            Icon::Heart
        } else {
            Icon::Search
        };
        page::empty(ui, icon, title, message, |ui| {
            let browser = self.clone();
            let all = Listing {
                source: Source::Search(String::new()),
                page: 1,
            };
            let name = match self.kind {
                Kind::Characters => tr("popular_characters"),
                Kind::Studios => tr("popular_studios"),
            };
            action(ui, name, 170.0, move |ui| {
                browser.load(ui, Request::List(all.clone()))
            });
        });
    }

    fn character_cards(&self, ui: &mut Ui, items: Vec<Character>) {
        for character in items {
            let browser = self.clone();
            self.item(
                ui,
                &character.name,
                &character.native_name,
                Some(&character.image),
                Some(character.favourites),
                character.id,
                move |ui| browser.load(ui, Request::Character(character.id)),
            );
        }
    }

    fn studio_cards(&self, ui: &mut Ui, items: Vec<studios::Studio>) {
        for studio in items {
            let browser = self.clone();
            self.item(
                ui,
                &studio.name,
                studio_kind(studio.is_animation_studio),
                None,
                Some(studio.favourites),
                studio.id,
                move |ui| {
                    browser.load(ui, Request::Studio(StudioListing::new(studio.id)));
                },
            );
        }
    }

    fn anime_cards(&self, ui: &mut Ui, items: &[AnimePage]) {
        let language = self.cx.settings.borrow().title_language;
        for entry in items {
            let title = language.select(
                &entry.title,
                entry.title_english.as_deref(),
                entry.title_romaji.as_deref(),
                entry.title_native.as_deref(),
            );
            let image = entry.image.as_deref().unwrap_or_default();
            if let Ok(id) = u32::try_from(entry.id) {
                self.title_item(ui, id, title, tr("anime"), image);
            }
        }
    }

    fn media_cards(&self, ui: &mut Ui, items: &[CharacterMedia]) {
        let language = self.cx.settings.borrow().title_language;
        for entry in items {
            let title = language.select(
                &entry.title,
                entry.title_english.as_deref(),
                entry.title_romaji.as_deref(),
                entry.title_native.as_deref(),
            );
            let kind = match entry.media_type {
                Some(MediaKind::Anime) => tr("anime"),
                Some(MediaKind::Manga) => tr("manga"),
                None => "",
            };
            self.title_item(ui, entry.id, title, kind, &entry.image);
        }
    }

    fn characters(&self, ui: &mut Ui, list: Listing, page: CharacterPage) {
        self.list_heading(ui, &list, page.items.is_empty());
        let grid = grid(ui, 186.0);
        ui.child_of(grid, |ui| self.character_cards(ui, page.items));
        self.begin_feed(ui, grid, next_list(list, page.has_next_page));
    }

    fn studios(&self, ui: &mut Ui, list: Listing, page: StudioPage) {
        self.list_heading(ui, &list, page.items.is_empty());
        if !page.items.is_empty()
            && matches!(&list.source, Source::Search(query) if query.is_empty())
        {
            let count = page.items.len().to_string();
            theme::text(&tr("count_studios_to_explore").replace("{count}", &count))
                .font_size(12.0)
                .color(theme::muted())
                .build(ui);
        }
        let grid = grid(ui, 340.0);
        ui.child_of(grid, |ui| self.studio_cards(ui, page.items));
        self.begin_feed(ui, grid, next_list(list, page.has_next_page));
    }

    fn character(&self, ui: &mut Ui, mut character: Character, more: bool) -> Appearances {
        self.show_head(ui, false);
        self.back(ui);
        let media = std::mem::take(&mut character.media);
        let appearances = Appearances::default();
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(page::SECTION - 8.0),
            |ui| {
                self.character_hero(ui, &character);
                self.related(ui, &appearances);
            },
        );
        appearances.set(ui, media, more);
        appearances
    }

    /// The portrait, with the name, what is known and what can be done beside it.
    fn character_hero(&self, ui: &mut Ui, character: &Character) {
        let mut axis = hero_axis(ui);
        let mut size = portrait_size(ui);
        let mut picture = None;
        let body = ui.stack(hero_layout(axis), |ui| {
            let image = character.image.trim();
            let (width, height) = portrait_size(ui);
            let portrait = self.cx.artwork(ui, image, width, height);
            picture = Some(portrait);
            if let Some(mut frame) = ui.frame_mut(portrait) {
                frame.style.radius = theme::radius(10).into();
            }
            // Another dialog would replace the one with the cast.
            if self.header.is_some() {
                super::catalog::portrait(ui, &self.cx, portrait, image, character.id);
            }
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto).gap(page::GAP),
                |ui| {
                    ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Auto).gap(4.0),
                        |ui| {
                            super::catalog::styled_text_block(
                                ui,
                                &markdown::short(&character.name),
                                28.0,
                                Text::bold,
                            );
                            if character.native_name != character.name
                                && !character.native_name.is_empty()
                            {
                                theme::text(&markdown::short(&character.native_name))
                                    .font_size(15.0)
                                    .color(theme::muted())
                                    .build(ui);
                            }
                            favorite_count(ui, character.favourites);
                        },
                    );
                    facts(ui, character);
                    self.character_actions(ui, character.id);
                    self.about(ui, &character.description);
                },
            );
        });
        ui.on_update(body, move |ui, id| {
            let wanted = portrait_size(ui);
            if size != wanted
                && let Some(mut frame) = picture.and_then(|id| ui.frame_mut(id))
            {
                frame.geometry.width = Size::Px(wanted.0);
                frame.geometry.height = Size::Px(wanted.1);
                size = wanted;
            }
            let next = hero_axis(ui);
            if axis != next
                && let Some(mut stack) = ui.stack_mut(id)
            {
                stack.axis = next;
                axis = next;
            }
        });
    }

    fn character_actions(&self, ui: &mut Ui, id: u32) {
        row(ui, |ui| {
            let cx = self.cx.clone();
            let link = action_button(tr("view_on_anilist"), 148.0).build(ui);
            self.favorite(ui, id);
            let notice = ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |_| {});
            link.set_on_click(ui, move |ui| {
                let url = format!("https://anilist.co/character/{id}");
                super::catalog::open_link(ui, &cx, notice, url);
            });
        });
    }

    fn about(&self, ui: &mut Ui, description: &str) {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
            |ui| {
                page::section(ui, tr("about"), Size::Fill);
                markdown::with_spoilers(ui, description, None, biography);
            },
        );
    }

    fn related(&self, ui: &mut Ui, appearances: &Appearances) {
        let slot = |ui: &mut Ui| {
            Some(ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto).gap(6.0),
                |_| {},
            ))
        };
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(page::GAP),
            |ui| {
                appearances.title.set(slot(ui));
                let grid = grid(ui, 186.0);
                let watcher = ui.frame(Frame::new(Size::Fill, Size::Px(0.0), CLEAR));
                appearances.status.set(slot(ui));
                let browser = self.clone();
                let media = appearances.media.clone();
                let mut shown = 0;
                ui.on_update(watcher, move |ui, _| {
                    let media = media.borrow();
                    if shown >= media.len() || (shown > 0 && !browser.near_end(ui)) {
                        return;
                    }
                    let end = (shown + APPEARANCES_PER_PAGE).min(media.len());
                    ui.child_of(grid, |ui| browser.media_cards(ui, &media[shown..end]));
                    shown = end;
                });
            },
        );
    }

    fn studio(&self, ui: &mut Ui, catalog: StudioCatalog, listing: StudioListing) {
        let studio = catalog.studio;
        let page = listing.page;
        let about = fill(
            tr("studios_favourites"),
            &[
                studio_kind(studio.is_animation_studio),
                &studio.favourites.to_string(),
            ],
        );
        self.detail_header(ui, Some((&studio.name, &about)));
        heading(ui, tr("studio_main_credits"));
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .align(Align::Center)
                .gap(8.0),
            |ui| {
                self.favorite(ui, studio.id);
                theme::text(tr("studios_sort_by"))
                    .width(Size::Auto)
                    .selectable(false)
                    .color(theme::muted())
                    .build(ui);
                let browser = self.clone();
                let sorts = StudioAnimeSort::ALL;
                let selected = sorts
                    .iter()
                    .position(|&sort| sort == listing.sort)
                    .unwrap_or(0);
                theme::dropdown(sorts.map(StudioAnimeSort::label), 146.0)
                    .selected(selected)
                    .on_change(move |ui, index| {
                        if let Some(&sort) = sorts.get(index).filter(|&&sort| sort != listing.sort)
                        {
                            browser.load(ui, Request::Studio(listing.sorted(sort)));
                        }
                    })
                    .build(ui);
            },
        );
        if catalog.page.items.is_empty() {
            label(ui, tr("no_matching_titles_on_this_page_there"));
        }
        let next = (catalog.page.has_next_page && page < i32::MAX as u32).then(|| {
            Request::Studio(StudioListing {
                page: page + 1,
                ..listing
            })
        });
        let grid = grid(ui, 176.0);
        ui.child_of(grid, |ui| self.anime_cards(ui, &catalog.page.items));
        self.begin_feed(ui, grid, next);
    }

    fn title_item(&self, ui: &mut Ui, id: u32, title: &str, kind: &str, image: &str) {
        let cx = self.cx.clone();
        self.item(ui, title, kind, Some(image), None, 0, move |ui| {
            cx.navigate(ui, Route::Detail(id));
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn item(
        &self,
        ui: &mut Ui,
        title: &str,
        subtitle: &str,
        image: Option<&str>,
        count: Option<u32>,
        favorite_id: u32,
        open: impl Fn(&mut Ui) + 'static,
    ) {
        let mut shell = page::card(Size::Fill, Size::Auto);
        let open = Rc::new(open);
        let click = Rc::clone(&open);
        shell.cursor = Some(Cursor::Click);
        let card = ui.frame(shell.clip(true));
        if let Some(mut shell) = ui.frame_mut(card) {
            shell.set_on_click(move |ui, _| {
                let click = click.clone();
                super::drag_scroll::click(ui, card, move |ui| click(ui));
            });
        }
        ui.child_of(card, |ui| {
            motion::poster_hover_overlay(
                ui,
                Frame::new(Size::Fill, Size::Fill, CLEAR).radius(theme::radius(12)),
                &self.cx.settings,
            );
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto)
                    .padding(page::GAP)
                    .gap(6.0),
                |ui| {
                    if let Some(image) = image {
                        let poster = self.cx.artwork(ui, image.trim(), 160.0, 216.0);
                        if let Some(mut frame) = ui.frame_mut(poster) {
                            frame.geometry.width = Size::Fill;
                            frame.style.radius = theme::radius(10).into();
                        }
                        theme::text(title)
                            .bold()
                            .height(Size::Px(22.0))
                            .max_lines(1)
                            .ellipsis()
                            .selectable(false)
                            .build(ui);
                        let subtitle = if subtitle == title { "" } else { subtitle };
                        theme::text(subtitle)
                            .font_size(12.0)
                            .color(theme::muted())
                            .max_lines(1)
                            .ellipsis()
                            .selectable(false)
                            .build(ui);
                    } else {
                        ui.stack(
                            StackLayout::horizontal(Size::Fill, Size::Auto)
                                .align(Align::Center)
                                .gap(12.0),
                            |ui| {
                                let badge = ui.frame(
                                    Frame::new(
                                        Size::Px(40.0),
                                        Size::Px(40.0),
                                        theme::alpha(theme::accent(), 26),
                                    )
                                    .radius(theme::radius(10)),
                                );
                                ui.child_of(badge, |ui| {
                                    ui.stack(
                                        StackLayout::vertical(Size::Fill, Size::Fill).padding(10.0),
                                        |ui| {
                                            let initial = title
                                                .chars()
                                                .next()
                                                .map(String::from)
                                                .unwrap_or_default();
                                            theme::text(&initial)
                                                .bold()
                                                .font_size(18.0)
                                                .color(theme::accent())
                                                .selectable(false)
                                                .build(ui);
                                        },
                                    );
                                });
                                ui.stack(
                                    StackLayout::vertical(Size::Fill, Size::Auto).gap(2.0),
                                    |ui| {
                                        theme::text(title)
                                            .bold()
                                            .font_size(16.0)
                                            .max_lines(1)
                                            .height(Size::Px(22.0))
                                            .ellipsis()
                                            .selectable(false)
                                            .build(ui);
                                        theme::text(subtitle)
                                            .font_size(12.0)
                                            .color(theme::muted())
                                            .max_lines(1)
                                            .ellipsis()
                                            .selectable(false)
                                            .build(ui);
                                    },
                                );
                            },
                        );
                    }
                    if let Some(count) = count {
                        ui.stack(
                            StackLayout::horizontal(Size::Fill, Size::Auto).align(Align::Center),
                            |ui| {
                                let text = fill(tr("favourites"), &[&count.to_string()]);
                                theme::text(&text)
                                    .font_size(11.0)
                                    .color(if image.is_some() {
                                        theme::gold()
                                    } else {
                                        theme::muted()
                                    })
                                    .selectable(false)
                                    .build(ui);
                                if favorite_id != 0 {
                                    self.heart(ui, favorite_id);
                                }
                            },
                        );
                    }
                },
            );
        });
    }

    fn heart(&self, ui: &mut Ui, id: u32) {
        let kind = self.kind;
        let style = |saved: bool| ButtonStyle {
            background: if saved {
                theme::alpha(theme::gold(), 28)
            } else {
                CLEAR
            },
            hover: theme::alpha(theme::gold(), 30),
            text: if saved { theme::gold() } else { theme::muted() },
            border_color: if saved {
                theme::alpha(theme::gold(), 110)
            } else {
                theme::border()
            },
            border_width: 1.0,
            radius: theme::radius(8),
            font_size: 15.0,
            ..theme::button()
        };
        let glyph = |saved: bool| if saved { "♥" } else { "♡" };
        let saved = kind.favorites(&self.cx.settings.borrow()).contains(&id);
        let button = Button::new(glyph(saved), 32.0, 28.0)
            .style(style(saved))
            .build(ui);
        let browser = self.clone();
        button.set_on_click(ui, move |ui| {
            if let Ok(saved) = browser.toggle_favorite(id) {
                button.set_text(ui, glyph(saved));
                button.set_style(ui, style(saved));
            }
        });
    }

    /// Flip one saved ID on disk and in memory, returning its new state.
    fn toggle_favorite(&self, id: u32) -> Result<bool, String> {
        let kind = self.kind;
        let saved = !kind.favorites(&self.cx.settings.borrow()).contains(&id);
        // Update only this ID, keeping settings written by other screens.
        SettingsStore::open()?.update(|disk| {
            set_favorite(kind.favorites_mut(disk), id, saved);
            Ok(())
        })?;
        set_favorite(
            kind.favorites_mut(&mut self.cx.settings.borrow_mut()),
            id,
            saved,
        );
        let mut listing = self.listing.borrow_mut();
        if matches!(&listing.source, Source::Favorites) {
            listing.page = 1;
        }
        Ok(saved)
    }

    fn favorite(&self, ui: &mut Ui, id: u32) {
        let kind = self.kind;
        let saved = kind.favorites(&self.cx.settings.borrow()).contains(&id);
        let (mut button, mut status) = (None, None);
        ui.stack(
            StackLayout::horizontal(Size::Auto, Size::Auto)
                .align(Align::Center)
                .gap(10.0),
            |ui| {
                button = Some(
                    Button::new(favorite_action(saved), 184.0, theme::ACTION_HEIGHT)
                        .icon(Icon::Heart)
                        .style(theme::button())
                        .build(ui),
                );
                status = Some(
                    theme::text("")
                        .width(Size::Auto)
                        .selectable(false)
                        .color(theme::muted())
                        .build(ui),
                );
            },
        );
        let (button, status) = (
            button.expect("row builds button"),
            status.expect("row builds status"),
        );
        let browser = self.clone();
        button.set_on_click(ui, move |ui| match browser.toggle_favorite(id) {
            Ok(saved) => {
                button.set_text(ui, favorite_action(saved));
                Text::set_text(
                    ui,
                    status,
                    if saved {
                        tr("favorite_saved_locally")
                    } else {
                        tr("favorite_removed")
                    },
                );
            }
            Err(error) => Text::set_text(
                ui,
                status,
                &tr("favorite_save_failed").replace("{error}", &error.to_string()),
            ),
        });
    }
}

fn biography(ui: &mut Ui, raw: &str) {
    if let Some(source) = markdown::source(raw, false) {
        markdown::widget(&source, theme::foreground()).build(ui);
    } else {
        super::catalog::wrapped(ui, tr("no_description_available_yet"));
    }
}

/// Stands in for the page a request will fill, with cards where its cards will be.
fn placeholders(ui: &mut Ui, cx: &Context, kind: Kind, request: &Request) {
    let mut skeleton = Skeleton::default();
    let block = &mut skeleton;
    let line = |block: &mut Skeleton, ui: &mut Ui, percent| {
        block.block(ui, Size::Percent(percent), 12.0, 3);
    };
    let root = match (request, kind) {
        (Request::Character(_), _) => ui.stack(hero_layout(hero_axis(ui)), |ui| {
            let (width, height) = portrait_size(ui);
            block.block(ui, Size::Px(width), height, 10);
            super::column(ui, |ui| {
                block.block(ui, Size::Percent(45.0), 24.0, 4);
                line(block, ui, 30.0);
                line(block, ui, 20.0);
            });
        }),
        (Request::Studio(_), _) | (_, Kind::Characters) => {
            let minimum = if matches!(request, Request::Studio(_)) {
                176.0
            } else {
                186.0
            };
            let grid = grid(ui, minimum);
            for _ in 0..placeholder_count(ui, minimum) {
                card_placeholder(ui, grid, page::GAP, |ui| {
                    block.block(ui, Size::Fill, 216.0, 10);
                    line(block, ui, 80.0);
                    line(block, ui, 50.0);
                    line(block, ui, 35.0);
                });
            }
            grid
        }
        (_, Kind::Studios) => {
            let grid = grid(ui, 340.0);
            for _ in 0..placeholder_count(ui, 340.0) {
                card_placeholder(ui, grid, 16.0, |ui| {
                    row(ui, |ui| {
                        block.block(ui, Size::Px(40.0), 40.0, 10);
                        super::column(ui, |ui| {
                            line(block, ui, 60.0);
                            line(block, ui, 35.0);
                        });
                    });
                    line(block, ui, 25.0);
                });
            }
            grid
        }
    };
    skeleton.pulse(ui, root, &cx.settings, |_| true);
}

fn card_placeholder(ui: &mut Ui, grid: NodeId, padding: f32, body: impl FnOnce(&mut Ui)) {
    ui.child_of(grid, |ui| {
        let card = ui.frame(page::card(Size::Fill, Size::Auto));
        ui.child_of(card, |ui| {
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto)
                    .padding(padding)
                    .gap(10.0),
                body,
            );
        });
    });
}

/// Enough cards for two rows of a grid with cells of at least `minimum`.
fn placeholder_count(ui: &Ui, minimum: f32) -> usize {
    let window = ui.window_size().x();
    let width = window - super::rail_width(window) - 2.0 * super::chrome::page_inset(window);
    ((width + GRID_GAP) / (minimum + GRID_GAP)).max(1.0) as usize * 2
}

fn grid(ui: &mut Ui, minimum: f32) -> NodeId {
    ui.grid(
        GridLayout::new(Size::Fill, Size::Auto)
            .min_cell(minimum)
            .gap(GRID_GAP),
        |_| {},
    )
}

fn next_list(list: Listing, has_next_page: bool) -> Option<Request> {
    (has_next_page && list.page < i32::MAX as u32).then(|| {
        Request::List(Listing {
            page: list.page + 1,
            ..list
        })
    })
}

/// The width and height of the portrait on a character's page. Smaller in a narrow window, to leave
/// room for the buttons beside it.
fn portrait_size(ui: &Ui) -> (f32, f32) {
    let width = ui.window_size().x();
    if width - super::rail_width(width) >= 700.0 {
        (220.0, 312.0)
    } else {
        (130.0, 185.0)
    }
}

fn hero_layout(axis: Axis) -> StackLayout {
    StackLayout::new(axis, Size::Fill, Size::Auto).gap(24.0)
}

fn hero_axis(ui: &Ui) -> Axis {
    let width = ui.window_size().x();
    if width - super::rail_width(width) >= 550.0 {
        Axis::Horizontal
    } else {
        Axis::Vertical
    }
}

/// What is known about a character, each with a small name above it.
fn facts(ui: &mut Ui, character: &Character) {
    let known: Vec<_> = [
        (tr("gender"), &character.gender),
        (tr("age"), &character.age),
        (tr("blood_type"), &character.blood_type),
    ]
    .into_iter()
    .filter(|(_, value)| !value.trim().is_empty())
    .collect();
    if known.is_empty() {
        return;
    }
    ui.stack(
        StackLayout::horizontal(Size::Fill, Size::Auto).gap(28.0),
        |ui| {
            for (name, value) in known {
                ui.stack(
                    StackLayout::vertical(Size::Auto, Size::Auto).gap(2.0),
                    |ui| {
                        theme::text(name)
                            .font_size(10.0)
                            .width(Size::Auto)
                            .color(theme::muted())
                            .selectable(false)
                            .build(ui);
                        theme::text(&markdown::short(value.trim()))
                            .bold()
                            .width(Size::Auto)
                            .build(ui);
                    },
                );
            }
        },
    );
}

fn favorite_count(ui: &mut Ui, count: u32) {
    theme::text(&tr("anilist_favorites_count").replace("{count}", &count.to_string()))
        .font_size(12.0)
        .color(theme::gold())
        .build(ui);
}

fn studio_kind(animation: bool) -> &'static str {
    if animation {
        tr("animation_studio")
    } else {
        tr("producer")
    }
}

fn set_favorite(ids: &mut BTreeSet<u32>, id: u32, saved: bool) {
    if saved {
        ids.insert(id);
    } else {
        ids.remove(&id);
    }
}

fn favorite_action(saved: bool) -> &'static str {
    if saved {
        tr("remove_local_favorite")
    } else {
        tr("save_local_favorite")
    }
}

pub(super) fn description(source: &str) -> String {
    let safe = markdown::hide_spoilers(source);
    let mut plain = String::new();
    for event in Parser::new(&safe) {
        match event {
            Event::Text(text) | Event::Code(text) => plain.push_str(&text),
            Event::SoftBreak | Event::HardBreak => plain.push('\n'),
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item) => {
                plain.push_str("\n\n")
            }
            Event::Html(tag) | Event::InlineHtml(tag)
                if ["<br>", "<br/>", "<br />"]
                    .iter()
                    .any(|br| tag.trim().eq_ignore_ascii_case(br)) =>
            {
                plain.push('\n')
            }
            _ => {}
        }
    }
    plain.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::{StudioAnimeSort, StudioListing, description};

    #[test]
    fn changing_studio_sort_keeps_the_studio_and_resets_page() {
        let old = StudioListing {
            page: 3,
            ..StudioListing::new(42)
        };
        let new = old.sorted(StudioAnimeSort::Newest);
        assert_eq!(new.id, 42);
        assert_eq!(new.page, 1);
        assert_eq!(new.sort, StudioAnimeSort::Newest);
    }

    #[test]
    fn plain_staff_description_hides_spoilers() {
        assert_eq!(
            description("**名前**<br>~!outer ~!inner!~ secret!~ Visible\n\n~!unfinished"),
            "名前\n[Spoiler hidden] Visible\n\n[Spoiler hidden]"
        );
    }
}
