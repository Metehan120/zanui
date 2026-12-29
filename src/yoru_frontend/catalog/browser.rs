use crate::yoru_frontend::i18n::{genre_name, tr};
use crate::yoru_frontend::theme;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use anilist_moe::{
    endpoints::media::FetchMediaOptions,
    enums::media::{MediaFormat, MediaSeason, MediaSort, MediaStatus, MediaType},
};
use yoru::{
    NodeId, Ui,
    layout::{Align, GridLayout, StackLayout},
    states::SharedState,
    utils::{Icon, Size, Vec2},
    widgets::{DropdownHandle, ScrollArea},
};
use zanui::backend::{cache::MediaKind, settings::Settings};

use crate::yoru_frontend::controls::Button;

use super::{Context, PageTarget, Route, action, feed, label, replace, slot, wrapped};
use crate::yoru_frontend::{
    chrome::page_inset,
    jumps::{self, Jump},
    modal::{self, Dialog},
    page,
};

mod history;
mod presets;

pub(in crate::yoru_frontend) use history::{clear_history, recent_searches, restore_search};

thread_local! {
    /// Width of one filter cell, set before the form is built.
    static CELL_WIDTH: Cell<f32> = const { Cell::new(148.0) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Discover,
    Search,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Order {
    Relevance,
    Trending,
    Popular,
    TopRated,
    Upcoming,
    Newest,
}

impl Order {
    fn sort(self) -> MediaSort {
        match self {
            Self::Relevance => MediaSort::SearchMatch,
            Self::Trending => MediaSort::TrendingDesc,
            Self::TopRated => MediaSort::ScoreDesc,
            Self::Newest => MediaSort::StartDateDesc,
            Self::Popular | Self::Upcoming => MediaSort::PopularityDesc,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::yoru_frontend) struct Criteria {
    kind: MediaKind,
    order: Order,
    sort: Option<MediaSort>,
    query: String,
    tag: String,
    year: Option<i32>,
    genre: Option<&'static str>,
    format: Option<MediaFormat>,
    status: Option<MediaStatus>,
    season: Option<MediaSeason>,
    minimum_score: i32,
    include_adult: bool,
}

impl Criteria {
    pub(super) fn feed(kind: MediaKind, order: Order, include_adult: bool) -> Self {
        Self {
            kind,
            order,
            sort: None,
            include_adult,
            query: String::new(),
            tag: String::new(),
            year: None,
            genre: None,
            format: None,
            status: None,
            season: None,
            minimum_score: 0,
        }
    }

    fn for_mode(mode: Mode) -> Self {
        let order = match mode {
            Mode::Discover => Order::Trending,
            Mode::Search => Order::Relevance,
        };
        Self::feed(MediaKind::Anime, order, false)
    }

    fn set_media(&mut self, kind: MediaKind) {
        if self.kind != kind {
            self.kind = kind;
            self.format = None;
            self.season = None;
        }
    }

    fn normalize_adult(&mut self, allowed: bool) {
        if !allowed {
            self.include_adult = false;
            if self.genre == Some("Hentai") {
                self.genre = None;
            }
        }
    }

    pub(super) fn options(&self, page: i32) -> FetchMediaOptions<'static> {
        let query = self.query.trim();
        let tag = self.tag.trim();
        let anime = self.kind == MediaKind::Anime;
        let sort = match self.sort.unwrap_or_else(|| self.order.sort()) {
            MediaSort::SearchMatch if query.is_empty() => MediaSort::PopularityDesc,
            MediaSort::EpisodesDesc if !anime => MediaSort::ChaptersDesc,
            sort => sort,
        };
        let include_adult = self.include_adult || self.genre == Some("Hentai");
        FetchMediaOptions {
            search: (!query.is_empty()).then(|| query.to_owned().into()),
            tag: (!tag.is_empty()).then(|| tag.to_owned().into()),
            media_type: Some(if anime {
                MediaType::Anime
            } else {
                MediaType::Manga
            }),
            sort: Some(vec![sort].into()),
            format: self.format,
            status: if self.order == Order::Upcoming {
                Some(MediaStatus::NotYetReleased)
            } else {
                self.status
            },
            genre: self.genre.map(Into::into),
            season: if anime { self.season } else { None },
            season_year: if anime { self.year } else { None },
            start_date_like: self
                .year
                .filter(|_| !anime)
                .map(|year| format!("{year}%").into()),
            average_score_greater: (self.minimum_score > 0).then_some(self.minimum_score - 1),
            is_adult: (!include_adult).then_some(false),
            page: Some(page),
            per_page: Some(24),
            ..Default::default()
        }
    }
}

impl Criteria {
    /// `options` without the hidden genres, unless a title is searched for or that genre asked for.
    pub(super) fn options_without(
        &self,
        page: i32,
        hidden: &[&'static str],
    ) -> FetchMediaOptions<'static> {
        let mut options = self.options(page);
        if options.search.is_none() {
            let hidden: Vec<_> = hidden
                .iter()
                .copied()
                .filter(|genre| self.genre != Some(*genre))
                .collect();
            options.genre_not_in = (!hidden.is_empty()).then(|| hidden.into());
        }
        options
    }
}

struct BrowserState {
    draft: Criteria,
    year_input: String,
    applied: Criteria,
    recent: Vec<Criteria>,
}

impl BrowserState {
    fn new(criteria: Criteria) -> Self {
        Self {
            draft: criteria.clone(),
            year_input: criteria
                .year
                .map_or_else(String::new, |year| year.to_string()),
            applied: criteria,
            recent: Vec::new(),
        }
    }
}

#[derive(Clone)]
pub(in crate::yoru_frontend) struct Session {
    discover: SharedState<BrowserState>,
    search: SharedState<BrowserState>,
}

impl Session {
    pub(in crate::yoru_frontend) fn new(ui: &mut Ui) -> Self {
        Self {
            discover: ui.add_state(BrowserState::new(Criteria::for_mode(Mode::Discover))),
            search: ui.add_state(BrowserState::new(Criteria::for_mode(Mode::Search))),
        }
    }

    fn state(&self, mode: Mode) -> &SharedState<BrowserState> {
        match mode {
            Mode::Discover => &self.discover,
            Mode::Search => &self.search,
        }
    }
}

pub(in crate::yoru_frontend) fn search_media(cx: &Context, route: Route) -> MediaKind {
    match route {
        Route::Home => cx.home.borrow().media(),
        Route::Discover => cx.browser.state(Mode::Discover).borrow().draft.kind,
        _ => cx.browser.state(Mode::Search).borrow().draft.kind,
    }
}

pub(in crate::yoru_frontend) fn title_scope(cx: &Context) -> (MediaKind, bool) {
    let route = cx.navigation.borrow().current();
    let kind = search_media(cx, route);
    let state = cx.browser.state(Mode::Search);
    let state = state.borrow();
    let allowed = kind == state.draft.kind
        && cx.settings.borrow().enable_hentai
        && (state.draft.include_adult || state.draft.genre == Some("Hentai"));
    (kind, allowed)
}

pub(super) fn search(ui: &mut Ui, cx: &Context, query: &str, media: Option<MediaKind>) {
    {
        let state = cx.browser.state(Mode::Search);
        let mut state = state.borrow_mut();
        let kind = media.unwrap_or(state.draft.kind);
        if kind != state.draft.kind {
            state.set_draft(Criteria::feed(kind, Order::Relevance, false));
        }
        state.draft.query = query.trim().into();
        if let Some(year) = parse_year(&state.year_input) {
            state.draft.year = year;
            state.apply_search(cx.settings.borrow().enable_hentai);
        }
    }
    show_search(ui, cx);
}

fn show_search(ui: &mut Ui, cx: &Context) {
    ui.blur();
    let already_searching = cx.navigation.borrow().current() == Route::Search;
    if already_searching {
        cx.mount(ui);
    } else {
        cx.navigate(ui, Route::Search);
    }
}

pub(super) fn open_discover(ui: &mut Ui, cx: &Context, kind: MediaKind, order: Order) {
    let criteria = Criteria::feed(kind, order, cx.settings.borrow().enable_hentai);
    *cx.browser.state(Mode::Discover).borrow_mut() = BrowserState::new(criteria);
    cx.navigate(ui, Route::Discover);
}

#[derive(Clone)]
struct Browser {
    context: Context,
    mode: Mode,
    state: SharedState<BrowserState>,
    scroll: NodeId,
    bar: NodeId,
    chips: NodeId,
    /// The button that opens the filters.
    toggle: Rc<Cell<Option<NodeId>>>,
    /// The filters while they are open, and the place in them for messages.
    popup: Rc<RefCell<Option<(Dialog, NodeId)>>>,
    validation: NodeId,
    results: NodeId,
    loading: Rc<RefCell<Rc<Cell<bool>>>>,
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, mode: Mode) {
    let state = cx.browser.state(mode).clone();
    let allowed = cx.settings.borrow().enable_hentai;
    {
        let mut state = state.borrow_mut();
        state.draft.normalize_adult(allowed);
        state.applied.normalize_adult(allowed);
    }
    ui.stack(StackLayout::vertical(Size::Fill, Size::Fill), |ui| {
        mount_page(ui, cx, mode, state)
    });
}

fn mount_page(ui: &mut Ui, cx: &Context, mode: Mode, state: SharedState<BrowserState>) {
    let head = page::head(ui);
    let mut parts = None;
    ui.child_of(head, |ui| {
        parts = Some((slot(ui), super::optional_slot(ui)))
    });
    let (bar, chips) = parts.expect("browser head mounted");
    let inset = page_inset(ui.window_size().x());
    let scroll = ScrollArea::new(Size::Fill, Size::Fill)
        .gap(page::GAP)
        .padding(yoru::layout::Padding {
            top: page::GAP,
            bottom: page::BOTTOM,
            left: inset,
            right: inset,
        })
        .scroll_bar(true)
        .build(ui, |_| {});
    page::follow_inset(ui, scroll.content);
    crate::yoru_frontend::drag_scroll::vertical(scroll.root);
    scroll.add(ui, |ui| {
        let view = Browser {
            context: cx.clipped_to(scroll.root),
            mode,
            state,
            scroll: scroll.root,
            bar,
            chips,
            toggle: Rc::default(),
            popup: Rc::default(),
            validation: super::optional_slot(ui),
            results: slot(ui),
            loading: Rc::default(),
        };
        let opened = view.clone();
        let jump = match mode {
            Mode::Discover => Jump::DiscoverFilters,
            Mode::Search => Jump::SearchFilters,
        };
        // The context has the jumps, so they must not keep it.
        let (state, loading) = (opened.state, opened.loading);
        let (toggle, popup) = (opened.toggle, opened.popup);
        jumps::register(ui, &view.context, jump, scroll.root, move |ui, cx| {
            let view = Browser {
                context: cx.clone(),
                mode,
                state: state.clone(),
                scroll: opened.scroll,
                bar,
                chips,
                toggle: toggle.clone(),
                popup: popup.clone(),
                validation: opened.validation,
                results: opened.results,
                loading: loading.clone(),
            };
            // The button may not have its place yet.
            crate::yoru_frontend::motion::after_layout(ui, view.scroll, move |ui, _| {
                view.open_filters(ui)
            });
        });
        view.build_form(ui);
        if parse_year(&view.state.borrow().year_input).is_none() {
            view.invalid_year(ui);
        }
        view.load(ui, false);
        let form = view.clone();
        let last = Cell::new(ui.window_size().x());
        ui.on_update(scroll.root, move |ui, _| {
            let width = ui.window_size().x();
            let resized = last.replace(width) != width;
            if resized {
                form.build_form(ui);
            }
        });
        let loading = view.loading.clone();
        cx.refresh_action(
            ui,
            move || crate::yoru_frontend::Work::loading(loading.borrow().get()),
            move |ui| {
                ui.set_scroll(view.scroll, Vec2::ZERO);
                view.load(ui, true);
            },
        );
    });
}

impl Browser {
    fn load(&self, ui: &mut Ui, refresh: bool) {
        let criteria = self.state.borrow().applied.clone();
        if self.mode == Mode::Search {
            self.top_bar(ui, &criteria);
        }
        self.show_chips(ui, &criteria);
        let loading = feed::mount(
            ui,
            &self.context,
            self.results,
            self.scroll,
            PageTarget::Media(criteria),
            refresh,
        );
        self.loading.replace(loading);
    }

    fn invalid_year(&self, ui: &mut Ui) {
        super::show_slot(ui, self.validation, |ui| label(ui, tr("browse_year_hint")));
    }

    /// The title to search for is typed in the top bar.
    fn read_search(&self) {
        if self.mode == Mode::Search
            && let Some(bar) = &self.context.navigation.borrow().topbar
        {
            self.state.borrow_mut().draft.query = bar.search.text().trim().to_owned();
        }
    }

    /// What is wrong with the filters as they are set.
    fn problem(&self) -> Option<&'static str> {
        let state = self.state.borrow();
        if parse_year(&state.year_input).is_none() {
            Some(tr("browse_year_hint"))
        } else if state.draft.order == Order::Upcoming && state.draft.status.is_some() {
            Some(tr("browse_upcoming_conflict"))
        } else {
            None
        }
    }

    /// Searches with the filters of the popover and closes it, unless something is wrong.
    fn apply(&self, ui: &mut Ui) {
        if let Some(problem) = self.problem() {
            let notice = self.popup.borrow().as_ref().map(|(_, notice)| *notice);
            if let Some(notice) = notice {
                replace(ui, notice, |ui| wrapped(ui, problem));
            }
            return;
        }
        self.read_search();
        self.close_filters(ui);
        self.submit(ui);
    }

    fn close_filters(&self, ui: &mut Ui) {
        if self.popup.borrow_mut().take().is_some() {
            self.context.modals.close(ui);
        }
    }

    fn open_filters(&self, ui: &mut Ui) {
        let Some(anchor) = self
            .toggle
            .get()
            .and_then(|id| ui.frame_mut(id))
            .map(|frame| frame.geometry.area())
        else {
            return;
        };
        let (draft, year_input) = {
            let state = self.state.borrow();
            (state.draft.clone(), state.year_input.clone())
        };
        let window = ui.window_size();
        let size = Vec2::new(
            (window.x() - 32.0).min(560.0),
            (window.y() - 32.0).min(560.0),
        );
        let dialog = self.context.modals.popover(ui, anchor, tr("filters"), size);
        let columns = if dialog.field_width >= 400.0 { 2 } else { 1 };
        CELL_WIDTH.set((dialog.field_width - 12.0 * (columns - 1) as f32) / columns as f32);
        let mut notice = dialog.footer;
        ui.child_of(dialog.footer, |ui| notice = slot(ui));
        self.popup.replace(Some((dialog.clone(), notice)));
        let adult_allowed = self.context.settings.borrow().enable_hentai;
        dialog.body.add(ui, |ui| {
            self.filters(ui, &draft, &year_input, columns, adult_allowed)
        });
        ui.child_of(dialog.footer, |ui| self.filter_actions(ui));
    }

    /// Forgets what was set in the popover but not applied.
    fn discard(&self) {
        let mut state = self.state.borrow_mut();
        let applied = state.applied.clone();
        state.set_draft(applied);
    }

    fn submit(&self, ui: &mut Ui) {
        if let Some(problem) = self.problem() {
            super::show_slot(ui, self.validation, |ui| wrapped(ui, problem));
            return;
        }
        let year = parse_year(&self.state.borrow().year_input).flatten();
        let allowed = self.context.settings.borrow().enable_hentai;
        {
            let mut state = self.state.borrow_mut();
            state.draft.year = year;
            if self.mode == Mode::Search {
                state.apply_search(allowed);
                if let Some(bar) = &self.context.navigation.borrow().topbar {
                    bar.search.set_text(ui, &state.draft.query);
                }
            } else {
                state.draft.normalize_adult(allowed);
                state.applied = state.draft.clone();
            }
        }
        super::hide_slot(ui, self.validation);
        ui.set_scroll(self.scroll, Vec2::ZERO);
        self.load(ui, false);
    }

    fn build_form(&self, ui: &mut Ui) {
        let draft = self.state.borrow().draft.clone();
        self.mount_media(ui, draft.kind);
        self.top_bar(ui, &draft);
    }

    /// The title, what to look for, and the button that shows the filters below it.
    fn top_bar(&self, ui: &mut Ui, draft: &Criteria) {
        let window = ui.window_size().x();
        let width = window - crate::yoru_frontend::rail_width(window) - 2.0 * page_inset(window);
        let wide = width >= 860.0;
        let toggle = |ui: &mut Ui| {
            let view = self.clone();
            let button = Button::new(tr("filters"), 100.0, 34.0)
                .icon(Icon::ChevronDown)
                .style(theme::button())
                .on_click(move |ui| view.open_filters(ui))
                .build(ui);
            self.toggle.set(Some(button.root));
        };
        let line = || {
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .align(Align::Center)
                .gap(8.0)
        };
        replace(ui, self.bar, |ui| {
            if self.mode == Mode::Search {
                let query = draft.query.trim();
                let about = if query.is_empty() {
                    tr("browse_find_favorite_heading").to_owned()
                } else {
                    tr("results_for_search").replace("{search}", query)
                };
                ui.stack(line(), |ui| {
                    page::title(ui, tr("search"), &about);
                    toggle(ui);
                });
                return;
            }
            let chart = DISCOVER_ORDERS
                .iter()
                .find(|(_, order)| *order == draft.order)
                .map_or(tr("browse_heading_fallback"), |(key, _)| tr(key));
            let media = if draft.kind == MediaKind::Manga {
                tr("media_manga")
            } else {
                tr("media_anime")
            };
            let about = discover_about(draft.order, draft.kind);
            let orders = |ui: &mut Ui| {
                let each = ((width - 108.0) / DISCOVER_ORDERS.len() as f32 - 8.0).clamp(56.0, 90.0);
                for &(key, order) in DISCOVER_ORDERS {
                    let active = draft.order == order;
                    let view = self.clone();
                    Button::new(tr(key), each, 34.0)
                        .style(theme::segment(active))
                        .on_click(move |ui| {
                            if !active {
                                view.discard();
                                {
                                    let mut state = view.state.borrow_mut();
                                    state.draft.order = order;
                                    state.draft.sort = None;
                                    state.draft.status = None;
                                }
                                view.build_form(ui);
                                view.submit(ui);
                            }
                        })
                        .build(ui);
                }
                toggle(ui);
            };
            ui.stack(line(), |ui| {
                page::title(ui, &format!("{chart} {media}"), about);
                if wide {
                    orders(ui);
                }
            });
            if !wide {
                ui.stack(line(), orders);
            }
        });
    }

    /// The filters that the results were asked for with, each of which can be taken back.
    fn show_chips(&self, ui: &mut Ui, applied: &Criteria) {
        fn name<T: PartialEq>(table: &[(&'static str, T)], value: &T) -> Option<String> {
            let (key, _) = table.iter().find(|(_, other)| other == value)?;
            Some(tr(key).to_owned())
        }
        let mut chips: Vec<(Option<String>, fn(&mut Criteria))> = Vec::new();
        if applied.sort.is_some() {
            chips.push((name(SORTS, &applied.sort), |c| c.sort = None));
        }
        if let Some(genre) = applied.genre {
            chips.push((Some(genre_name(genre).to_string()), |c| c.genre = None));
        }
        if applied.format.is_some() {
            let format = name(formats(applied.kind), &applied.format);
            chips.push((format, |c| c.format = None));
        }
        if applied.season.is_some() {
            chips.push((name(SEASONS, &applied.season), |c| c.season = None));
        }
        if applied.status.is_some() {
            chips.push((name(STATUSES, &applied.status), |c| c.status = None));
        }
        if let Some(year) = applied.year {
            chips.push((Some(year.to_string()), |c| c.year = None));
        }
        if applied.minimum_score > 0 {
            let score = format!("≥ {}%", applied.minimum_score);
            chips.push((Some(score), |c| c.minimum_score = 0));
        }
        if !applied.tag.trim().is_empty() {
            chips.push((Some(applied.tag.trim().to_owned()), |c| c.tag.clear()));
        }
        if chips.is_empty() {
            return super::hide_slot(ui, self.chips);
        }
        let window = ui.window_size().x();
        let width = window - crate::yoru_frontend::rail_width(window) - 2.0 * page_inset(window);
        let chips = chips
            .into_iter()
            .map(|(name, clear)| {
                let view = self.clone();
                let undo: Box<dyn FnMut(&mut Ui)> = Box::new(move |ui| {
                    {
                        let mut state = view.state.borrow_mut();
                        let mut criteria = state.applied.clone();
                        clear(&mut criteria);
                        state.set_draft(criteria);
                    }
                    view.build_form(ui);
                    view.submit(ui);
                });
                (name.unwrap_or_else(|| tr("filters").to_owned()), undo)
            })
            .collect();
        super::show_slot(ui, self.chips, |ui| page::chips(ui, width, chips));
    }

    fn mount_media(&self, ui: &mut Ui, selected: MediaKind) {
        let nav = self.context.navigation.borrow();
        if let Some(bar) = &nav.topbar {
            let view = self.clone();
            bar.set_media(ui, &nav, Some(selected), false, move |ui, kind| {
                if let Some(kind) = kind {
                    if view.mode == Mode::Discover {
                        view.discard();
                    }
                    view.state.borrow_mut().draft.set_media(kind);
                    view.build_form(ui);
                    view.submit(ui);
                }
            });
            bar.set_search_media(ui, selected);
        }
    }

    fn filters(
        &self,
        ui: &mut Ui,
        draft: &Criteria,
        year_input: &str,
        columns: usize,
        adult_allowed: bool,
    ) {
        let draft = draft.clone();
        let year_input = year_input.to_owned();
        {
            {
                ui.grid(
                    GridLayout::new(Size::Fill, Size::Auto)
                        .columns(columns)
                        .gap(12.0),
                    |ui| {
                        let default_sort = match self.mode {
                            Mode::Discover => tr("browse_chart_default"),
                            Mode::Search => tr("browse_relevance"),
                        };
                        if draft.order != Order::Newest {
                            self.select(
                                ui,
                                tr("sort_by"),
                                std::iter::once((default_sort, None)).chain(labelled(SORTS)),
                                draft.sort,
                                |s, v| s.sort = v,
                            );
                        }
                        let genres = std::iter::once((tr("browse_any_genre"), None)).chain(
                            GENRES
                                .iter()
                                .copied()
                                .filter(|genre| adult_allowed || *genre != "Hentai")
                                .map(|genre| (genre_name(genre), Some(genre))),
                        );
                        self.select(ui, tr("genre"), genres, draft.genre, |s, v| s.genre = v);

                        self.select(
                            ui,
                            tr("format"),
                            labelled(formats(draft.kind)),
                            draft.format,
                            |s, v| s.format = v,
                        );
                        if draft.kind == MediaKind::Anime {
                            self.select(
                                ui,
                                tr("browse_anime_season"),
                                labelled(SEASONS),
                                draft.season,
                                |s, v| s.season = v,
                            );
                        }
                        self.select(
                            ui,
                            tr("browse_release_status"),
                            labelled(STATUSES),
                            draft.status,
                            |s, v| s.status = v,
                        );
                        self.field(
                            ui,
                            tr("browse_release_year"),
                            tr("browse_year_placeholder"),
                            &year_input,
                            CELL_WIDTH.get(),
                            |s, text| s.year_input = text,
                        );
                        let mut scores = vec![0, 60, 70, 80, 90];
                        if let Err(index) = scores.binary_search(&draft.minimum_score) {
                            scores.insert(index, draft.minimum_score);
                        }
                        self.select(
                            ui,
                            tr("minimum_score"),
                            scores.into_iter().map(|score| {
                                let text = if score == 0 {
                                    tr("browse_any_score").into()
                                } else {
                                    format!("{score}%")
                                };
                                (text, score)
                            }),
                            draft.minimum_score,
                            |s, v| s.minimum_score = v,
                        );
                        if self.mode == Mode::Search {
                            self.field(
                                ui,
                                tr("browse_anilist_tag"),
                                tr("browse_tag_placeholder"),
                                &draft.tag,
                                CELL_WIDTH.get(),
                                |s, text| s.draft.tag = text,
                            );
                        }
                    },
                );
                if adult_allowed {
                    let state = self.state.clone();
                    theme::checkbox(tr("browse_include_adult"), 180.0)
                        .checked(draft.include_adult)
                        .on_change(move |_, checked| {
                            state.borrow_mut().draft.include_adult = checked
                        })
                        .build(ui);
                }
            }
        }
    }

    fn filter_actions(&self, ui: &mut Ui) {
        ui.grid(
            GridLayout::new(Size::Fill, Size::Auto)
                .min_cell(112.0)
                .gap(8.0),
            |ui| {
                let view = self.clone();
                modal::primary(tr("browse_apply_filters"), 112.0)
                    .on_click(move |ui| view.apply(ui))
                    .build(ui);
                let view = self.clone();
                action(ui, tr("reset_filters"), 112.0, move |ui| {
                    let mut fresh = Criteria::for_mode(view.mode);
                    fresh.query = view.state.borrow().draft.query.clone();
                    view.start_over(ui, fresh);
                });
                if self.mode == Mode::Search {
                    let view = self.clone();
                    action(ui, tr("clear_all"), 112.0, move |ui| {
                        view.start_over(ui, Criteria::for_mode(view.mode));
                    });
                }
                let view = self.clone();
                action(ui, tr("discover_saved_filters"), 112.0, move |ui| {
                    view.saved_filters(ui)
                });
            },
        );
    }

    fn start_over(&self, ui: &mut Ui, criteria: Criteria) {
        self.state.borrow_mut().set_draft(criteria);
        self.close_filters(ui);
        self.build_form(ui);
        self.submit(ui);
    }

    fn select<T: Copy + PartialEq + 'static>(
        &self,
        ui: &mut Ui,
        name: &str,
        options: impl IntoIterator<Item = (impl Into<String>, T)>,
        selected: T,
        apply: impl Fn(&mut Criteria, T) + 'static,
    ) -> DropdownHandle {
        let options: Vec<(String, T)> = options
            .into_iter()
            .map(|(label, value)| (label.into(), value))
            .collect();
        let handle = choice(
            ui,
            name,
            options
                .iter()
                .map(|(label, value)| (label.as_str(), *value)),
            selected,
        );
        if let Some((dialog, _)) = &*self.popup.borrow() {
            dialog.track_dropdown(&handle);
        }
        let state = self.state.clone();
        handle.set_on_change(move |_, index| {
            if let Some((_, value)) = options.get(index) {
                apply(&mut state.borrow_mut().draft, *value);
            }
        });
        handle
    }

    fn field(
        &self,
        ui: &mut Ui,
        name: &str,
        placeholder: &str,
        value: &str,
        width: f32,
        apply: impl Fn(&mut BrowserState, String) + 'static,
    ) {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(3.0),
            |ui| {
                label(ui, name);
                let state = self.state.clone();
                let view = self.clone();
                let input = theme::input(width)
                    .placeholder(placeholder)
                    .on_change(move |_, text| apply(&mut state.borrow_mut(), text.to_owned()))
                    .on_submit(move |ui, _| view.apply(ui))
                    .build(ui);
                input.set_text(ui, value);
            },
        );
    }
}

fn choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    name: &str,
    options: impl IntoIterator<Item = (impl Into<String>, T)>,
    selected: T,
) -> DropdownHandle {
    let (names, values): (Vec<String>, Vec<_>) = options
        .into_iter()
        .map(|(label, value)| (label.into(), value))
        .unzip();
    let selected = values
        .iter()
        .position(|value| *value == selected)
        .unwrap_or(0);
    let mut handle = None;
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(3.0),
        |ui| {
            label(ui, name);
            handle = Some(
                theme::dropdown(names, CELL_WIDTH.get())
                    .selected(selected)
                    .build(ui),
            );
        },
    );
    handle.expect("the stack builds its controls synchronously")
}

fn parse_year(input: &str) -> Option<Option<i32>> {
    let input = input.trim();
    if input.is_empty() {
        return Some(None);
    }
    input
        .parse::<i32>()
        .ok()
        .filter(|year| input.len() == 4 && (1000..=9999).contains(year))
        .map(Some)
}

fn discover_about(order: Order, kind: MediaKind) -> &'static str {
    match order {
        Order::Trending if kind == MediaKind::Manga => tr("the_manga_everyone_is_talking_about"),
        Order::Trending => tr("the_anime_everyone_is_talking_about"),
        Order::Popular => tr("big_worlds_unforgettable_characters_explore_the_all"),
        Order::TopRated => tr("browse_top_rated_blurb"),
        Order::Upcoming => tr("home_your_next_obsession_is_on_its_way"),
        Order::Newest => tr("browse_newest_blurb"),
        Order::Relevance => tr("find_your_next_favorite"),
    }
}

const DISCOVER_ORDERS: &[(&str, Order)] = &[
    ("feed_trending", Order::Trending),
    ("feed_popular", Order::Popular),
    ("feed_top_rated", Order::TopRated),
    ("browse_upcoming", Order::Upcoming),
    ("browse_newest", Order::Newest),
];
const SORTS: &[(&str, Option<MediaSort>)] = &[
    ("feed_popular", Some(MediaSort::PopularityDesc)),
    ("feed_top_rated", Some(MediaSort::ScoreDesc)),
    ("feed_trending", Some(MediaSort::TrendingDesc)),
    ("browse_most_favorites", Some(MediaSort::FavouritesDesc)),
    ("browse_newest", Some(MediaSort::StartDateDesc)),
    ("browse_oldest", Some(MediaSort::StartDate)),
    ("title", Some(MediaSort::TitleRomaji)),
    ("most_episodes_chapters", Some(MediaSort::EpisodesDesc)),
];
const STATUSES: &[(&str, Option<MediaStatus>)] = &[
    ("browse_any_status", None),
    ("browse_releasing", Some(MediaStatus::Releasing)),
    ("finished", Some(MediaStatus::Finished)),
    ("browse_hiatus", Some(MediaStatus::Hiatus)),
    ("cancelled", Some(MediaStatus::Cancelled)),
    ("browse_upcoming", Some(MediaStatus::NotYetReleased)),
];
const SEASONS: &[(&str, Option<MediaSeason>)] = &[
    ("browse_any_season", None),
    ("winter", Some(MediaSeason::Winter)),
    ("spring", Some(MediaSeason::Spring)),
    ("summer", Some(MediaSeason::Summer)),
    ("fall", Some(MediaSeason::Fall)),
];
pub(super) const GENRES: &[&str] = &[
    "Action",
    "Adventure",
    "Comedy",
    "Drama",
    "Ecchi",
    "Fantasy",
    "Hentai",
    "Horror",
    "Mahou Shoujo",
    "Mecha",
    "Music",
    "Mystery",
    "Psychological",
    "Romance",
    "Sci-Fi",
    "Slice of Life",
    "Sports",
    "Supernatural",
    "Thriller",
];

/// Table labels are language keys; resolve them where they are displayed.
fn labelled<T: Copy>(
    table: &'static [(&'static str, T)],
) -> impl Iterator<Item = (&'static str, T)> {
    table.iter().map(|&(key, value)| (tr(key), value))
}

fn formats(kind: MediaKind) -> &'static [(&'static str, Option<MediaFormat>)] {
    match kind {
        MediaKind::Anime => &[
            ("browse_any_format", None),
            ("tv_series", Some(MediaFormat::Tv)),
            ("tv_short", Some(MediaFormat::TvShort)),
            ("movie", Some(MediaFormat::Movie)),
            ("special", Some(MediaFormat::Special)),
            ("browse_ova", Some(MediaFormat::Ova)),
            ("browse_ona", Some(MediaFormat::Ona)),
            ("music", Some(MediaFormat::Music)),
        ],
        MediaKind::Manga => &[
            ("browse_any_format", None),
            ("manga", Some(MediaFormat::Manga)),
            ("novel", Some(MediaFormat::Novel)),
            ("one_shot", Some(MediaFormat::OneShot)),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_uses_popularity_without_a_title_and_relevance_with_one() {
        let mut criteria = Criteria::for_mode(Mode::Search);
        assert_eq!(
            criteria.options(1).sort.as_deref(),
            Some(&[MediaSort::PopularityDesc][..])
        );
        criteria.query = "  Frieren  ".into();
        let options = criteria.options(2);
        assert_eq!(options.search.as_deref(), Some("Frieren"));
        assert_eq!(options.sort.as_deref(), Some(&[MediaSort::SearchMatch][..]));
        assert_eq!(options.page, Some(2));
    }

    #[test]
    fn hidden_genres_leave_searches_by_title_and_their_own_filter_alone() {
        let mut criteria = Criteria::for_mode(Mode::Search);
        let hidden = |criteria: &Criteria| {
            let options = criteria.options_without(1, &["Horror", "Ecchi"]);
            options.genre_not_in.map(|genres| genres.into_owned())
        };
        assert_eq!(hidden(&criteria), Some(vec!["Horror", "Ecchi"]));
        criteria.genre = Some("Horror");
        assert_eq!(hidden(&criteria), Some(vec!["Ecchi"]));
        criteria.query = "Another".into();
        assert_eq!(hidden(&criteria), None);
        criteria.query.clear();
        assert_eq!(criteria.options_without(1, &[]).genre_not_in, None);
    }

    #[test]
    fn switching_media_clears_format_and_season_but_keeps_the_query() {
        let mut criteria = Criteria::for_mode(Mode::Search);
        criteria.query = "Frieren".into();
        criteria.year = Some(2025);
        criteria.format = Some(MediaFormat::Tv);
        criteria.season = Some(MediaSeason::Fall);

        criteria.set_media(MediaKind::Manga);

        let options = criteria.options(1);
        assert_eq!(options.media_type, Some(MediaType::Manga));
        assert_eq!(options.search.as_deref(), Some("Frieren"));
        assert_eq!(options.start_date_like.as_deref(), Some("2025%"));
        assert_eq!(options.format, None);
        assert_eq!(criteria.season, None);
    }

    #[test]
    fn manga_year_filters_publication_prefix_not_anime_season() {
        let mut criteria = Criteria::feed(MediaKind::Manga, Order::Upcoming, false);
        criteria.year = Some(2025);
        criteria.season = Some(MediaSeason::Fall);
        let options = criteria.options(1);
        assert_eq!(options.start_date_like.as_deref(), Some("2025%"));
        assert_eq!(options.season, None);
        assert_eq!(options.season_year, None);
        assert_eq!(options.status, Some(MediaStatus::NotYetReleased));
    }

    #[test]
    fn disabled_adult_setting_clears_adult_only_filters() {
        let mut criteria = Criteria::feed(MediaKind::Anime, Order::Popular, true);
        criteria.genre = Some("Hentai");
        criteria.normalize_adult(false);
        let options = criteria.options(1);
        assert_eq!(options.is_adult, Some(false));
        assert_eq!(options.genre, None);
    }

    #[test]
    fn year_is_optional_but_a_nonempty_year_must_have_four_digits() {
        assert_eq!(parse_year("  "), Some(None));
        assert_eq!(parse_year(" 2024 "), Some(Some(2024)));
        assert_eq!(parse_year("+999"), None);
        assert_eq!(parse_year("2024?"), None);
    }
}
