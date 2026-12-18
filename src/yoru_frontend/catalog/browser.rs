use crate::yoru_frontend::i18n::{genre_name, tr};
use crate::yoru_frontend::theme;
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use anilist_moe::{
    endpoints::media::FetchMediaOptions,
    enums::media::{MediaFormat, MediaSeason, MediaSort, MediaStatus, MediaType},
};
use yoru::{
    NodeId, Ui,
    layout::{GridLayout, StackLayout},
    utils::{Size, Vec2},
    widgets::{DropdownHandle, ScrollArea},
};
use zanui::backend::{cache::MediaKind, settings::Settings};

use crate::yoru_frontend::controls::Button;

use super::{
    Context, PageTarget, Route, action, feed, heading,
    home::{panel, space},
    label, replace, slot, wrapped,
};
use crate::yoru_frontend::{chrome::page_inset, modal};

mod history;
mod presets;

pub(in crate::yoru_frontend) use history::{clear_history, recent_searches, restore_search};

thread_local! {
    /// Width of one filter cell, set before the form is built.
    static CELL_WIDTH: Cell<f32> = const { Cell::new(148.0) };
    /// The Search page's filters stay folded away until asked for, as in the egui frontend.
    static FILTERS_OPEN: Cell<bool> = const { Cell::new(false) };
}

/// Filter columns and cell width, from the same breakpoints as the egui search form.
fn filter_layout(window: f32) -> (usize, f32) {
    let available =
        window - crate::yoru_frontend::rail_width(window) - 2.0 * page_inset(window) - 34.0;
    let columns = if available >= 860.0 {
        4
    } else if available >= 620.0 {
        3
    } else if available >= 380.0 {
        2
    } else {
        1
    };
    (
        columns,
        ((available - 12.0 * (columns - 1) as f32) / columns as f32).max(1.0),
    )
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

struct BrowserState {
    draft: Criteria,
    year_input: String,
    applied: Criteria,
    recent: Vec<Criteria>,
    restore_requested: bool,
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
            restore_requested: false,
        }
    }
}

struct Session {
    owner: Weak<RefCell<Settings>>,
    discover: Rc<RefCell<BrowserState>>,
    search: Rc<RefCell<BrowserState>>,
}

thread_local! {
    // Keep filter data across shell remounts, not Ui nodes or Context.
    static SESSIONS: RefCell<Vec<Session>> = const { RefCell::new(Vec::new()) };
}

fn state_for(cx: &Context, mode: Mode) -> Rc<RefCell<BrowserState>> {
    let owner = Rc::downgrade(&cx.settings);
    SESSIONS.with_borrow_mut(|sessions| {
        sessions.retain(|session| session.owner.strong_count() > 0);
        let index = sessions
            .iter()
            .position(|session| session.owner.ptr_eq(&owner))
            .unwrap_or_else(|| {
                let index = sessions.len();
                sessions.push(Session {
                    owner,
                    discover: Rc::new(RefCell::new(BrowserState::new(Criteria::for_mode(
                        Mode::Discover,
                    )))),
                    search: Rc::new(RefCell::new(BrowserState::new(Criteria::for_mode(
                        Mode::Search,
                    )))),
                });
                index
            });
        match mode {
            Mode::Discover => sessions[index].discover.clone(),
            Mode::Search => sessions[index].search.clone(),
        }
    })
}

pub(in crate::yoru_frontend) fn search_media(cx: &Context, route: Route) -> MediaKind {
    match route {
        Route::Home => cx.home.borrow().media(),
        Route::Discover => state_for(cx, Mode::Discover).borrow().draft.kind,
        _ => state_for(cx, Mode::Search).borrow().draft.kind,
    }
}

pub(in crate::yoru_frontend) fn title_scope(cx: &Context) -> (MediaKind, bool) {
    let route = cx.navigation.borrow().current();
    let kind = search_media(cx, route);
    let state = state_for(cx, Mode::Search);
    let state = state.borrow();
    let allowed = kind == state.draft.kind
        && cx.settings.borrow().enable_hentai
        && (state.draft.include_adult || state.draft.genre == Some("Hentai"));
    (kind, allowed)
}

pub(super) fn search(ui: &mut Ui, cx: &Context, query: &str, media: Option<MediaKind>) {
    {
        let state = state_for(cx, Mode::Search);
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
    *state_for(cx, Mode::Discover).borrow_mut() = BrowserState::new(criteria);
    cx.navigate(ui, Route::Discover);
}

#[derive(Clone)]
struct Browser {
    context: Context,
    mode: Mode,
    state: Rc<RefCell<BrowserState>>,
    scroll: NodeId,
    form: NodeId,
    validation: NodeId,
    results_header: NodeId,
    results: NodeId,
    loading: Rc<RefCell<Rc<Cell<bool>>>>,
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, mode: Mode) {
    let state = state_for(cx, mode);
    let allowed = cx.settings.borrow().enable_hentai;
    {
        let mut state = state.borrow_mut();
        state.restore_requested = false;
        state.draft.normalize_adult(allowed);
        state.applied.normalize_adult(allowed);
    }
    let scroll = ScrollArea::new(Size::Fill, Size::Fill)
        .gap(12.0)
        .padding(yoru::layout::Padding {
            top: 28.0,
            bottom: 24.0,
            left: page_inset(ui.window_size().x()),
            right: page_inset(ui.window_size().x()),
        })
        .scroll_bar(true)
        .build(ui, |_| {});
    crate::yoru_frontend::drag_scroll::vertical(scroll.root);
    scroll.add(ui, |ui| {
        let view = Browser {
            context: cx.clipped_to(scroll.root),
            mode,
            state,
            scroll: scroll.root,
            form: slot(ui),
            validation: super::optional_slot(ui),
            results_header: slot(ui),
            results: slot(ui),
            loading: Rc::default(),
        };
        view.build_form(ui);
        if parse_year(&view.state.borrow().year_input).is_none() {
            view.invalid_year(ui);
        }
        view.load(ui, false);
        let form = view.clone();
        let layout = Cell::new(filter_layout(ui.window_size().x()));
        ui.on_update(scroll.root, move |ui, _| {
            let restore = std::mem::take(&mut form.state.borrow_mut().restore_requested);
            let next = filter_layout(ui.window_size().x());
            let (columns, width) = layout.get();
            let resized = next.0 != columns || (next.1 - width).abs() > 6.0;
            if resized {
                layout.set(next);
            }
            if restore {
                super::hide_slot(ui, form.validation);
                ui.set_scroll(form.scroll, Vec2::ZERO);
            }
            if restore || resized {
                form.build_form(ui);
            }
        });
        let loading = view.loading.clone();
        cx.refresh_action(
            ui,
            move || loading.borrow().get(),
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
        replace(ui, self.results_header, |ui| {
            if self.mode == Mode::Discover {
                let chart = DISCOVER_ORDERS
                    .iter()
                    .find(|(_, order)| *order == criteria.order)
                    .map_or(tr("browse_heading_fallback"), |(key, _)| tr(key));
                heading(
                    ui,
                    &format!(
                        "{chart} {}",
                        if criteria.kind == MediaKind::Manga {
                            tr("media_manga")
                        } else {
                            tr("media_anime")
                        }
                    ),
                );
            } else {
                heading(ui, tr("browse_search_results"));
            }
        });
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

    fn submit(&self, ui: &mut Ui) {
        let parsed = parse_year(&self.state.borrow().year_input);
        let Some(year) = parsed else {
            self.invalid_year(ui);
            return;
        };
        let conflicts = {
            let state = self.state.borrow();
            state.draft.order == Order::Upcoming && state.draft.status.is_some()
        };
        if conflicts {
            super::show_slot(ui, self.validation, |ui| {
                wrapped(ui, tr("browse_upcoming_conflict"));
            });
            return;
        }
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
        let (draft, year_input) = {
            let state = self.state.borrow();
            (state.draft.clone(), state.year_input.clone())
        };
        self.mount_media(ui, draft.kind);
        let adult_allowed = self.context.settings.borrow().enable_hentai;
        let (columns, cell) = filter_layout(ui.window_size().x());
        CELL_WIDTH.set(cell);
        replace(ui, self.form, |ui| {
            use crate::yoru_frontend::jumps::{Jump, Sections};
            // `form` is the viewport's first child; its own stack uses an 8 px gap.
            let mut sections = Sections::new(self.scroll, 8.0, 28.0 - 12.0);
            if self.mode == Mode::Discover {
                sections.track(self.discover_hero(ui, &draft));
                sections.track(space(ui, 10.0));
            }
            sections.mark(
                ui,
                &self.context,
                if self.mode == Mode::Discover {
                    Jump::DiscoverFilters
                } else {
                    Jump::SearchFilters
                },
            );
            filter_panel(ui, 16.0, theme::alpha(theme::surface(), 100), |ui| {
                let search_mode = self.mode == Mode::Search;
                if search_mode {
                    theme::text(tr("browse_find_favorite_heading"))
                        .font_size(18.0)
                        .bold()
                        .build(ui);
                    super::row(ui, |ui| {
                        let state = self.state.clone();
                        let view = self.clone();
                        let input = theme::input(
                            (cell * columns as f32 + 12.0 * (columns - 1) as f32 - 108.0)
                                .max(120.0),
                        )
                        .placeholder(tr("browse_search_placeholder"))
                        .on_change(move |_, text| state.borrow_mut().draft.query = text.to_owned())
                        .on_submit(move |ui, _| view.submit(ui))
                        .build(ui);
                        input.set_text(ui, &draft.query);
                        let view = self.clone();
                        modal::primary(tr("search"), 100.0)
                            .on_click(move |ui| view.submit(ui))
                            .build(ui);
                    });
                    let toggle = Button::new(&filters_caption(FILTERS_OPEN.get()), 100.0, 32.0)
                        .style(theme::segment(FILTERS_OPEN.get()))
                        .build(ui);
                    let body = ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Auto)
                            .gap(10.0)
                            .visible(FILTERS_OPEN.get()),
                        |_| {},
                    );
                    toggle.set_on_click(ui, move |ui| {
                        let open = !FILTERS_OPEN.get();
                        FILTERS_OPEN.set(open);
                        toggle.set_text(ui, &filters_caption(open));
                        toggle.set_style(ui, theme::segment(open));
                        if let Some(mut stack) = ui.stack_mut(body) {
                            stack.visible = open;
                        }
                    });
                    ui.child_of(body, |ui| {
                        self.filters(ui, &draft, &year_input, columns, adult_allowed)
                    });
                } else {
                    self.filters(ui, &draft, &year_input, columns, adult_allowed);
                }
            });
        });
    }

    fn mount_media(&self, ui: &mut Ui, selected: MediaKind) {
        let nav = self.context.navigation.borrow();
        if let Some(bar) = &nav.topbar {
            let view = self.clone();
            bar.set_media(ui, &nav, Some(selected), false, move |ui, kind| {
                if let Some(kind) = kind {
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
                ui.grid(
                    GridLayout::new(Size::Fill, Size::Auto)
                        .min_cell(126.0)
                        .gap(8.0),
                    |ui| {
                        if self.mode == Mode::Discover {
                            let view = self.clone();
                            modal::primary(tr("browse_apply_filters"), 126.0)
                                .on_click(move |ui| view.submit(ui))
                                .build(ui);
                        }
                        let view = self.clone();
                        action(ui, tr("reset_filters"), 126.0, move |ui| {
                            let query = view.state.borrow().draft.query.clone();
                            let mut fresh = Criteria::for_mode(view.mode);
                            fresh.query = query;
                            view.state.borrow_mut().set_draft(fresh);
                            view.build_form(ui);
                            view.submit(ui);
                        });
                        if self.mode == Mode::Search {
                            let view = self.clone();
                            action(ui, tr("clear_all"), 126.0, move |ui| {
                                view.state
                                    .borrow_mut()
                                    .set_draft(Criteria::for_mode(view.mode));
                                view.build_form(ui);
                                view.submit(ui);
                            });
                        }
                        let view = self.clone();
                        action(ui, tr("discover_saved_filters"), 126.0, move |ui| {
                            view.saved_filters(ui)
                        });
                    },
                );
            }
        }
    }

    fn discover_hero(&self, ui: &mut Ui, draft: &Criteria) -> NodeId {
        let (title, subtitle) = discover_copy(draft.order, draft.kind);
        filter_panel(
            ui,
            28.0,
            theme::alpha(theme::surface().lerp(theme::accent(), 0.035), 120),
            |ui| {
                theme::text(title)
                    .font_size(32.0)
                    .selectable(false)
                    .build(ui);
                label(ui, subtitle);
                space(ui, 9.0);
                super::row(ui, |ui| {
                    for &(key, order) in DISCOVER_ORDERS {
                        let name = tr(key);
                        let active = draft.order == order;
                        let view = self.clone();
                        Button::new(name, 90.0, 34.0)
                            .style(theme::segment(active))
                            .on_click(move |ui| {
                                if !active {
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
                });
            },
        )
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
                    .on_submit(move |ui, _| view.submit(ui))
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

fn filter_panel(
    ui: &mut Ui,
    inset: f32,
    fill: yoru::utils::Color,
    content: impl FnOnce(&mut Ui),
) -> NodeId {
    let root = ui.frame(panel(Size::Fill, Size::Auto, fill));
    ui.child_of(root, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto)
                .padding(inset)
                .gap(10.0),
            content,
        );
    });
    root
}

fn discover_copy(order: Order, kind: MediaKind) -> (&'static str, &'static str) {
    match order {
        Order::Trending => (
            tr("in_the_conversation"),
            if kind == MediaKind::Manga {
                tr("the_manga_everyone_is_talking_about_find")
            } else {
                tr("the_anime_everyone_is_talking_about_find")
            },
        ),
        Order::Popular => (
            tr("worth_the_obsession"),
            tr("big_worlds_unforgettable_characters_explore_the_all"),
        ),
        Order::TopRated => (
            tr("stories_that_stay_with_you"),
            tr("browse_top_rated_blurb"),
        ),
        Order::Upcoming => (
            tr("on_the_horizon"),
            tr("home_your_next_obsession_is_on_its_way"),
        ),
        Order::Newest => (tr("browse_fresh_arrivals"), tr("browse_newest_blurb")),
        Order::Relevance => (tr("discover"), tr("find_your_next_favorite")),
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
const GENRES: &[&str] = &[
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

fn filters_caption(open: bool) -> String {
    format!("{} {}", tr("filters"), if open { "▾" } else { "▸" })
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
