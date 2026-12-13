use crate::yoru_frontend::theme;
use std::{
    cell::RefCell,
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
    widgets::{Button, ButtonStyle, DropdownHandle, ScrollArea},
};
use zanui::backend::{cache::MediaKind, settings::Settings};

use super::{
    Context, PageTarget, Route, action, feed, heading,
    home::{panel, space},
    label, replace, slot, wrapped,
};
use crate::yoru_frontend::{CLEAR, chrome::page_inset, modal};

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

#[derive(Clone)]
pub(super) struct Criteria {
    kind: MediaKind,
    order: Order,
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
        let sort = match self.order {
            Order::Relevance if !query.is_empty() => MediaSort::SearchMatch,
            Order::Trending => MediaSort::TrendingDesc,
            Order::TopRated => MediaSort::ScoreDesc,
            Order::Newest => MediaSort::StartDateDesc,
            _ => MediaSort::PopularityDesc,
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
}

impl BrowserState {
    fn new(criteria: Criteria) -> Self {
        Self {
            draft: criteria.clone(),
            year_input: String::new(),
            applied: criteria,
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

pub(super) fn search(ui: &mut Ui, cx: &Context, query: &str, media: Option<MediaKind>) {
    let query = query.trim();
    if query.is_empty() {
        return;
    }
    {
        let state = state_for(cx, Mode::Search);
        let mut state = state.borrow_mut();
        if let Some(media) = media.filter(|&media| state.applied.kind != media) {
            *state = BrowserState::new(Criteria::feed(media, Order::Relevance, false));
        }
        state.draft.query = query.to_owned();
        state.applied.query = query.to_owned();
    }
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
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, mode: Mode) {
    let state = state_for(cx, mode);
    let allowed = cx.settings.borrow().enable_hentai;
    {
        let mut state = state.borrow_mut();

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
    scroll.add(ui, |ui| {
        let view = Browser {
            context: cx.clipped_to(scroll.root),
            mode,
            state,
            scroll: scroll.root,
            form: slot(ui),
            validation: slot(ui),
            results_header: slot(ui),
            results: slot(ui),
        };
        view.build_form(ui);
        view.load(ui, false);
        cx.refresh_action(ui, move |ui| {
            ui.set_scroll(view.scroll, Vec2::ZERO);
            view.load(ui, true);
        });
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
                    .map_or("Browse", |(label, _)| *label);
                heading(
                    ui,
                    &format!(
                        "{chart} {}",
                        if criteria.kind == MediaKind::Manga {
                            "manga"
                        } else {
                            "anime"
                        }
                    ),
                );
            } else {
                heading(ui, "Search results");
            }
        });
        feed::mount(
            ui,
            &self.context,
            self.results,
            self.scroll,
            PageTarget::Media(criteria),
            refresh,
        );
    }

    fn submit(&self, ui: &mut Ui) {
        let parsed = parse_year(&self.state.borrow().year_input);
        let Some(year) = parsed else {
            replace(ui, self.validation, |ui| {
                label(ui, "Enter a four-digit year or leave it blank.")
            });
            return;
        };
        let conflicts = {
            let state = self.state.borrow();
            state.draft.order == Order::Upcoming && state.draft.status.is_some()
        };
        if conflicts {
            replace(ui, self.validation, |ui| {
                wrapped(
                    ui,
                    "The Upcoming chart only shows upcoming titles. Set release status to Any status, or choose a different chart.",
                );
            });
            return;
        }
        let allowed = self.context.settings.borrow().enable_hentai;
        {
            let mut state = self.state.borrow_mut();
            state.draft.year = year;
            state.draft.normalize_adult(allowed);
            state.applied = state.draft.clone();
        }
        ui.clear_children(self.validation);
        ui.set_scroll(self.scroll, Vec2::ZERO);
        self.load(ui, false);
    }

    fn build_form(&self, ui: &mut Ui) {
        let (draft, year_input) = {
            let state = self.state.borrow();
            (state.draft.clone(), state.year_input.clone())
        };
        let adult_allowed = self.context.settings.borrow().enable_hentai;
        replace(ui, self.form, |ui| {
            if self.mode == Mode::Discover {
                self.discover_hero(ui, &draft);
                space(ui, 10.0);
            }
            filter_panel(ui, 16.0, theme::alpha(theme::surface(), 100), |ui| {
                if self.mode == Mode::Search {
                    theme::text("Find your next favorite")
                        .font_size(18.0)
                        .bold()
                        .build(ui);
                    self.field(
                        ui,
                        "Title",
                        "e.g. Frieren",
                        &draft.query,
                        250.0,
                        |s, text| s.draft.query = text,
                    );
                }
                ui.grid(
                    GridLayout::new(Size::Fill, Size::Auto)
                        .min_cell(158.0)
                        .gap(9.0),
                    |ui| {
                        let kind = choice(
                            ui,
                            "Media",
                            [("Anime", MediaKind::Anime), ("Manga", MediaKind::Manga)],
                            draft.kind,
                        );
                        if self.mode == Mode::Search {
                            self.select(
                                ui,
                                "Sort by",
                                SEARCH_ORDERS.iter().copied(),
                                draft.order,
                                |s, v| s.order = v,
                            );
                        }
                        let genres = std::iter::once(("Any genre", None)).chain(
                            GENRES
                                .iter()
                                .copied()
                                .filter(|genre| adult_allowed || *genre != "Hentai")
                                .map(|genre| (genre, Some(genre))),
                        );
                        self.select(ui, "Genre", genres, draft.genre, |s, v| s.genre = v);

                        let format = choice(
                            ui,
                            "Format",
                            formats(draft.kind).iter().copied(),
                            draft.format,
                        );
                        let state = self.state.clone();
                        format.set_on_change(move |_, index| {
                            let mut state = state.borrow_mut();
                            state.draft.format = formats(state.draft.kind)
                                .get(index)
                                .and_then(|(_, format)| *format);
                        });
                        let season = self.select(
                            ui,
                            "Anime season",
                            SEASONS.iter().copied(),
                            draft.season,
                            |s, v| s.season = v,
                        );
                        if draft.kind == MediaKind::Manga {
                            season.set_options(ui, [SEASONS[0].0]);
                            season.set_selected(ui, Some(0));
                        }
                        let state = self.state.clone();
                        kind.set_on_change(move |ui, index| {
                            let kind = if index == 0 {
                                MediaKind::Anime
                            } else {
                                MediaKind::Manga
                            };
                            {
                                let mut state = state.borrow_mut();
                                state.draft.kind = kind;
                                state.draft.format = None;
                                state.draft.season = None;
                            }
                            format.set_options(ui, formats(kind).iter().map(|(label, _)| *label));
                            format.set_selected(ui, Some(0));
                            let choices = if kind == MediaKind::Anime {
                                SEASONS
                            } else {
                                &SEASONS[..1]
                            };
                            season.set_options(ui, choices.iter().map(|(label, _)| *label));
                            season.set_selected(ui, Some(0));
                        });
                        let statuses = match self.mode {
                            Mode::Discover => DISCOVER_STATUSES,
                            Mode::Search => SEARCH_STATUSES,
                        };
                        self.select(
                            ui,
                            "Release status",
                            statuses.iter().copied(),
                            draft.status,
                            |s, v| s.status = v,
                        );
                        self.field(
                            ui,
                            "Release year",
                            "e.g. 2024",
                            &year_input,
                            148.0,
                            |s, text| s.year_input = text,
                        );
                        self.select(
                            ui,
                            "Minimum score",
                            [
                                ("Any score", 0),
                                ("60%", 60),
                                ("70%", 70),
                                ("80%", 80),
                                ("90%", 90),
                            ],
                            draft.minimum_score,
                            |s, v| s.minimum_score = v,
                        );
                        if self.mode == Mode::Search {
                            self.field(
                                ui,
                                "AniList tag",
                                "e.g. Time Skip",
                                &draft.tag,
                                148.0,
                                |s, text| s.draft.tag = text,
                            );
                        }
                    },
                );
                if adult_allowed {
                    let state = self.state.clone();
                    theme::checkbox("Include adult titles", 180.0)
                        .checked(draft.include_adult)
                        .on_change(move |_, checked| {
                            state.borrow_mut().draft.include_adult = checked
                        })
                        .build(ui);
                }
                super::row(ui, |ui| {
                    let view = self.clone();
                    let title = if self.mode == Mode::Search {
                        "Search"
                    } else {
                        "Apply filters"
                    };
                    modal::primary(title, 126.0)
                        .on_click(move |ui| view.submit(ui))
                        .build(ui);
                    let view = self.clone();
                    action(ui, "Reset filters", 126.0, move |ui| {
                        *view.state.borrow_mut() = BrowserState::new(Criteria::for_mode(view.mode));
                        view.build_form(ui);
                        view.submit(ui);
                    });
                });
            });
        });
    }

    fn discover_hero(&self, ui: &mut Ui, draft: &Criteria) {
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
                    for &(name, order) in DISCOVER_ORDERS {
                        let active = draft.order == order;
                        let view = self.clone();
                        Button::new(name, 90.0, 34.0)
                            .style(ButtonStyle {
                                background: if active {
                                    theme::surface().lerp(theme::accent(), 0.16)
                                } else {
                                    CLEAR
                                },
                                text: if active {
                                    theme::accent()
                                } else {
                                    theme::muted()
                                },
                                border_color: if active {
                                    theme::alpha(theme::accent(), 130)
                                } else {
                                    theme::border()
                                },
                                ..theme::button()
                            })
                            .on_click(move |ui| {
                                if !active {
                                    {
                                        let mut state = view.state.borrow_mut();
                                        state.draft.order = order;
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
        );
    }

    fn select<T: Copy + PartialEq + 'static>(
        &self,
        ui: &mut Ui,
        name: &str,
        options: impl IntoIterator<Item = (&'static str, T)>,
        selected: T,
        apply: impl Fn(&mut Criteria, T) + 'static,
    ) -> DropdownHandle {
        let options = options.into_iter().collect::<Vec<_>>();
        let handle = choice(ui, name, options.iter().copied(), selected);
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
    options: impl IntoIterator<Item = (&'static str, T)>,
    selected: T,
) -> DropdownHandle {
    let (names, values): (Vec<_>, Vec<_>) = options.into_iter().unzip();
    let selected = values
        .iter()
        .position(|value| *value == selected)
        .unwrap_or(0);
    let mut handle = None;
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(3.0),
        |ui| {
            label(ui, name);
            handle = Some(theme::dropdown(names, 148.0).selected(selected).build(ui));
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

fn filter_panel(ui: &mut Ui, inset: f32, fill: yoru::utils::Color, content: impl FnOnce(&mut Ui)) {
    let root = ui.frame(panel(Size::Fill, Size::Auto, fill));
    ui.child_of(root, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto)
                .padding(inset)
                .gap(10.0),
            content,
        );
    });
}

fn discover_copy(order: Order, kind: MediaKind) -> (&'static str, &'static str) {
    match order {
        Order::Trending => (
            "In the conversation",
            if kind == MediaKind::Manga {
                "The manga everyone is talking about. Find the story that draws you in."
            } else {
                "The anime everyone is talking about. Find the story that draws you in."
            },
        ),
        Order::Popular => (
            "Worth the obsession",
            "Big worlds. Unforgettable characters. Explore the all-time favorites.",
        ),
        Order::TopRated => (
            "Stories that stay with you",
            "Explore the highest-rated titles and find a story worth remembering.",
        ),
        Order::Upcoming => ("On the horizon", "Your next obsession is on its way."),
        Order::Newest => ("Fresh arrivals", "Explore the newest releases."),
        Order::Relevance => ("Discover", "Find your next favorite."),
    }
}

const DISCOVER_ORDERS: &[(&str, Order)] = &[
    ("Trending", Order::Trending),
    ("Popular", Order::Popular),
    ("Top rated", Order::TopRated),
    ("Upcoming", Order::Upcoming),
    ("Newest", Order::Newest),
];
const SEARCH_ORDERS: &[(&str, Order)] = &[
    ("Relevance", Order::Relevance),
    ("Trending", Order::Trending),
    ("Popular", Order::Popular),
    ("Top rated", Order::TopRated),
    ("Newest", Order::Newest),
];
const DISCOVER_STATUSES: &[(&str, Option<MediaStatus>)] = &[
    ("Any status", None),
    ("Releasing", Some(MediaStatus::Releasing)),
    ("Finished", Some(MediaStatus::Finished)),
    ("Hiatus", Some(MediaStatus::Hiatus)),
    ("Cancelled", Some(MediaStatus::Cancelled)),
];
const SEARCH_STATUSES: &[(&str, Option<MediaStatus>)] = &[
    ("Any status", None),
    ("Releasing", Some(MediaStatus::Releasing)),
    ("Finished", Some(MediaStatus::Finished)),
    ("Hiatus", Some(MediaStatus::Hiatus)),
    ("Cancelled", Some(MediaStatus::Cancelled)),
    ("Upcoming", Some(MediaStatus::NotYetReleased)),
];
const SEASONS: &[(&str, Option<MediaSeason>)] = &[
    ("Any season", None),
    ("Winter", Some(MediaSeason::Winter)),
    ("Spring", Some(MediaSeason::Spring)),
    ("Summer", Some(MediaSeason::Summer)),
    ("Fall", Some(MediaSeason::Fall)),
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

fn formats(kind: MediaKind) -> &'static [(&'static str, Option<MediaFormat>)] {
    match kind {
        MediaKind::Anime => &[
            ("Any format", None),
            ("TV series", Some(MediaFormat::Tv)),
            ("TV short", Some(MediaFormat::TvShort)),
            ("Movie", Some(MediaFormat::Movie)),
            ("Special", Some(MediaFormat::Special)),
            ("OVA", Some(MediaFormat::Ova)),
            ("ONA", Some(MediaFormat::Ona)),
            ("Music", Some(MediaFormat::Music)),
        ],
        MediaKind::Manga => &[
            ("Any format", None),
            ("Manga", Some(MediaFormat::Manga)),
            ("Novel", Some(MediaFormat::Novel)),
            ("One-shot", Some(MediaFormat::OneShot)),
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
