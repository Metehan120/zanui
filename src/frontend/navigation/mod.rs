use crate::frontend::i18n::tr;
use std::{sync::Arc, time::Instant};

use eframe::egui;
use zanui::backend::cache::AnimePage;

use super::{Detail, List, Listing, View, Zanui, characters, data::Request, studios};

const HISTORY_LIMIT: usize = 64;

/// Sidebar order; details are not separate pages in the cycle.
pub(super) const PAGE_ORDER: [View; 10] = [
    View::Home,
    View::Discover,
    View::Search,
    View::Characters,
    View::Studios,
    View::Library,
    View::ManualLibrary,
    View::Statistics,
    View::Account,
    View::Settings,
];

fn cycle_page(view: View, origin: View, previous: bool) -> View {
    let base = if view == View::Detail { origin } else { view };
    let index = PAGE_ORDER
        .iter()
        .position(|page| *page == base)
        .unwrap_or(0);
    let offset = if previous { PAGE_ORDER.len() - 1 } else { 1 };
    PAGE_ORDER[(index + offset) % PAGE_ORDER.len()]
}

pub(super) struct Location {
    view: View,
    key: String,
    detail: Option<DetailState>,
    manual_entry: Option<u32>,
    characters: Option<characters::NavigationState>,
    studios: Option<studios::NavigationState>,
    listing: Option<(List, ListingState)>,
}

struct DetailState {
    page: Arc<AnimePage>,
    refreshed_at: Option<Instant>,
    loading: bool,
    error: Option<String>,
}

struct ListingState {
    items: Vec<Arc<AnimePage>>,
    preview_base: Option<Vec<Arc<AnimePage>>>,
    request: Option<Request>,
    refreshed_at: Option<Instant>,
    page: i32,
    has_next_page: bool,
    loading: bool,
    replace_pending: bool,
    failed_page: Option<i32>,
    error: Option<String>,
}

pub(super) fn label(view: View) -> &'static str {
    match view {
        View::Home => tr!(home),
        View::Discover => tr!(discover),
        View::Search => tr!(search),
        View::Detail => tr!(title_details),

        View::Library => tr!(my_library),
        View::ManualLibrary => tr!(manual_library),
        View::Characters => tr!(characters),
        View::Studios => tr!(studios),
        View::Statistics => tr!(statistics),
        View::Account => tr!(account_sync),
        View::Settings => tr!(settings),
    }
}

impl Zanui {
    pub(super) fn open(&mut self, ctx: &egui::Context, page: Arc<AnimePage>) {
        if self.refreshing_cache {
            return;
        }
        if super::preview::click(ctx) {
            super::preview::queue(ctx, super::preview::Target::Anime(page));
            return;
        }
        self.open_full(ctx, page);
    }

    pub(super) fn open_full(&mut self, ctx: &egui::Context, page: Arc<AnimePage>) {
        if self.refreshing_cache {
            return;
        }
        if self.view != View::Detail
            || self
                .detail
                .as_ref()
                .is_none_or(|detail| detail.page.id != page.id)
        {
            self.remember_location(self.location());
        }
        self.load_detail(ctx, page);
        if let Some(detail) = &self.detail {
            self.recently_viewed.record(&detail.page);
        }
    }

    pub(super) fn follow_markdown_link(
        &mut self,
        ctx: &egui::Context,
        target: super::markdown::Target,
    ) {
        if self.refreshing_cache {
            return;
        }
        match target {
            super::markdown::Target::Anime(id) | super::markdown::Target::Manga(id) => {
                let manga = matches!(target, super::markdown::Target::Manga(_));
                let (kind, name, path) = if manga {
                    (zanui::backend::cache::MediaKind::Manga, "Manga", "manga")
                } else {
                    (zanui::backend::cache::MediaKind::Anime, "Anime", "anime")
                };
                if self.view == View::Detail
                    && self
                        .detail
                        .as_ref()
                        .is_some_and(|detail| detail.page.id == id as usize)
                {
                    return;
                }
                let page = self
                    .listings
                    .values()
                    .flat_map(|listing| &listing.items)
                    .find(|page| page.id == id as usize)
                    .cloned()
                    .unwrap_or_else(|| {
                        Arc::new(AnimePage {
                            id: id as usize,
                            title: format!("{name} {id}"),
                            media_type: Some(kind),
                            url: format!("https://anilist.co/{path}/{id}"),
                            ..Default::default()
                        })
                    });
                self.open(ctx, page);
            }
            super::markdown::Target::Character(id) => {
                if super::preview::click(ctx) {
                    super::preview::queue(
                        ctx,
                        super::preview::Target::Character(Arc::new(
                            zanui::backend::community::Character {
                                id,
                                name: format!("Character {id}"),
                                ..Default::default()
                            },
                        )),
                    );
                    return;
                }
                if self.view == View::Characters
                    && self.characters.scroll_key() == format!("character-{id}")
                {
                    return;
                }
                self.remember_location(self.location());
                self.characters.open_id(ctx, id);
                self.view = View::Characters;
            }
        }
        ctx.request_repaint();
    }

    pub(super) fn breadcrumbs(&self) -> Vec<(View, Option<usize>)> {
        if self.view == View::Home {
            return vec![(View::Home, None)];
        }
        let home = self
            .history
            .iter()
            .rposition(|location| location.view == View::Home);
        let mut path = vec![(View::Home, home)];
        for (index, location) in self
            .history
            .iter()
            .enumerate()
            .skip(home.map_or(0, |index| index + 1))
        {
            if location.view == View::Home {
                continue;
            }
            if path.last().is_some_and(|(view, _)| *view == location.view) {
                path.pop();
            }
            path.push((location.view, Some(index)));
        }
        if path.last().is_some_and(|(view, _)| *view == self.view) {
            path.pop();
        }
        path.push((self.view, None));
        if path.len() > 4 {
            path.drain(1..path.len() - 3);
        }
        path
    }

    pub(super) fn jump_to_breadcrumb(
        &mut self,
        ctx: &egui::Context,
        view: View,
        index: Option<usize>,
    ) {
        if let Some(index) = index.filter(|&index| index < self.history.len()) {
            while self.history.len() > index {
                self.go_back(ctx);
            }
        } else {
            self.navigate(ctx, view);
        }
    }

    // Scroll and history keys also track filters and tabs; entrances only track actual pages.
    pub(super) fn page_transition_key(&self) -> (View, Option<usize>) {
        let detail_id = match self.view {
            View::Detail => self.detail.as_ref().map(|detail| detail.page.id),
            View::ManualLibrary => self.manual_library.detail_id().map(|id| id as usize),
            View::Characters => self.characters.detail_id().map(|id| id as usize),
            View::Studios => self.studios.detail_id().map(|id| id as usize),
            _ => None,
        };
        (self.view, detail_id)
    }

    pub(super) fn navigation_key(&self) -> String {
        match self.view {
            View::Detail => format!(
                "anime:{}",
                self.detail.as_ref().map_or(0, |detail| detail.page.id)
            ),
            View::ManualLibrary => self
                .manual_library
                .detail_id()
                .map_or_else(|| "ManualLibrary".into(), |id| format!("manual-title:{id}")),
            View::Characters => format!("characters:{}", self.characters.scroll_key()),
            View::Studios => format!("studios:{}", self.studios.scroll_key()),

            View::Library if self.workspace.collection.is_up_next() => "library:up-next".into(),
            View::Library if self.workspace.collection.is_my_lists() => "library:my-lists".into(),
            View::Search => format!("search:{:?}", self.listings[&List::Search].request),
            View::Discover => format!("discover:{:?}", self.listings[&List::Discover].request),
            _ => format!("{:?}", self.view),
        }
    }

    pub(super) fn location(&self) -> Location {
        let list = match self.view {
            View::Search => Some(List::Search),
            View::Discover => Some(List::Discover),
            _ => None,
        };
        let listing = list.map(|list| {
            let state = &self.listings[&list];
            (
                list,
                ListingState {
                    items: state.items.clone(),
                    preview_base: state.preview_base.clone(),
                    request: state.request.clone(),
                    refreshed_at: state.refreshed_at,
                    page: state.page,
                    has_next_page: state.has_next_page,
                    loading: state.loading,
                    replace_pending: state.replace_pending,
                    failed_page: state.failed_page,
                    error: state.error.clone(),
                },
            )
        });
        let key = self.navigation_key();
        Location {
            view: self.view,
            key,
            manual_entry: if self.view == View::ManualLibrary {
                self.manual_library.detail_id()
            } else {
                None
            },
            detail: (self.view == View::Detail)
                .then(|| {
                    self.detail.as_ref().map(|detail| DetailState {
                        page: Arc::clone(&detail.page),
                        refreshed_at: detail.refreshed_at,
                        loading: detail.loading,
                        error: detail.error.clone(),
                    })
                })
                .flatten(),
            characters: (self.view == View::Characters).then(|| self.characters.snapshot()),
            studios: (self.view == View::Studios).then(|| self.studios.snapshot()),
            listing,
        }
    }

    pub(super) fn remember_location(&mut self, location: Location) {
        self.forward_history.clear();
        self.push_back_location(location);
    }

    fn push_back_location(&mut self, location: Location) {
        if self
            .history
            .last()
            .is_some_and(|previous| previous.key == location.key)
        {
            return;
        }
        if self.history.len() == HISTORY_LIMIT {
            self.history.remove(0);
        }
        self.history.push(location);
    }

    pub(super) fn visit(&mut self, view: View) {
        if self.view != view {
            self.remember_location(self.location());
            self.view = view;
        }
    }

    pub(super) fn navigation_origin(&self) -> View {
        self.history
            .iter()
            .rev()
            .find(|location| location.view != View::Detail)
            .map_or(View::Home, |location| location.view)
    }

    pub(super) fn go_back(&mut self, ctx: &egui::Context) {
        let Some(location) = self.history.pop() else {
            return;
        };
        self.forward_history.push(self.location());
        self.restore_location(ctx, location);
    }

    pub(super) fn go_forward(&mut self, ctx: &egui::Context) {
        let Some(location) = self.forward_history.pop() else {
            return;
        };
        self.push_back_location(self.location());
        self.restore_location(ctx, location);
    }

    fn restore_location(&mut self, ctx: &egui::Context, location: Location) {
        self.view = location.view;
        self.manual_library.set_detail(location.manual_entry);
        if let Some(saved) = location.detail {
            if let Some(detail) = &mut self.detail
                && let Some(task) = detail.task.take()
            {
                task.abort();
            }
            self.detail_generation += 1;
            let resume = saved.loading;
            let page = Arc::clone(&saved.page);
            self.detail = Some(Detail {
                page: saved.page,
                refreshed_at: saved.refreshed_at,
                generation: self.detail_generation,
                loading: false,
                error: saved.error,
                task: None,
            });
            self.detail_loading_since = None;
            if resume && !self.refreshing_cache {
                self.load_detail(ctx, page);
            }
        }
        if let Some(saved) = location.characters {
            self.characters.restore(ctx, saved, !self.refreshing_cache);
        }
        if let Some(saved) = location.studios {
            self.studios.restore(ctx, saved, !self.refreshing_cache);
        }
        if let Some((list, saved)) = location.listing {
            let request = saved
                .request
                .clone()
                .map(|request| request.adult_allowed(self.workspace.enable_hentai));
            let restricted = request != saved.request;
            let state = self.listings.get_mut(&list).unwrap();
            if let Some(task) = state.task.take() {
                task.abort();
            }
            let generation = state.generation + 1;
            *state = Listing {
                items: if restricted { vec![] } else { saved.items },
                preview_base: if restricted { None } else { saved.preview_base },
                request: request.clone(),
                refreshed_at: if restricted { None } else { saved.refreshed_at },
                reveal: None,
                generation,
                page: if restricted { 0 } else { saved.page },
                has_next_page: !restricted && saved.has_next_page,
                loading: false,
                replace_pending: saved.replace_pending,
                failed_page: saved.failed_page,
                error: saved.error,
                task: None,
            };
            if let Some(request) = request {
                match &request {
                    Request::Search(spec) => {
                        self.query = spec.query.clone();
                        self.submitted_query = spec.query.clone();
                        self.search_filters = spec.clone();
                        self.search_filters.query.clear();
                    }
                    Request::Browse {
                        feed,
                        filters,
                        genre,
                        season,
                        year,
                        include_adult,
                    } => {
                        self.feed = *feed;
                        self.discover_filters = filters.clone();
                        self.genre = genre.clone().unwrap_or_default();
                        self.season = *season;
                        self.filter_year = year.is_some();
                        if let Some(year) = year {
                            self.year = *year;
                        }
                        self.include_adult = *include_adult;
                    }
                    _ => {}
                }
                if !self.refreshing_cache && (restricted || saved.loading) {
                    if restricted {
                        self.load(ctx, list, request, false);
                    } else if saved.replace_pending {
                        self.refresh_list(ctx, list, request);
                    } else {
                        self.load(ctx, list, request, true);
                    }
                }
            }
        }
        super::widgets::finish_page_transition(ctx, self.page_transition_key());
        ctx.request_repaint();
    }
}

impl Zanui {
    pub(super) fn open_manual_entry(&mut self, id: Option<u32>) {
        if self.view == View::ManualLibrary && self.manual_library.detail_id() != id {
            self.remember_location(self.location());
            self.manual_library.set_detail(id);
        }
    }

    pub(super) fn navigate(&mut self, ctx: &egui::Context, view: View) {
        // Switching pages already records the origin in `visit`. Only a
        // same-page browse can add a second kind of history entry here.
        let previous = (self.view == view && !self.refreshing_cache)
            .then(|| {
                self.browser_route(view)
                    .map(|route| (self.location(), route))
            })
            .flatten();
        let same_page = self.view == view;
        self.visit(view);
        if view == View::ManualLibrary {
            if same_page {
                self.open_manual_entry(None);
            } else {
                self.manual_library.set_detail(None);
            }
        }
        match view {
            View::Discover if self.listings[&List::Discover].request.is_none() => {
                self.discover(ctx)
            }
            View::Search if self.listings[&List::Search].request.is_none() => self.search(ctx),
            View::Characters if !self.refreshing_cache => self.characters.browse(ctx),
            View::Studios if !self.refreshing_cache => self.studios.browse(ctx),
            View::Settings => self.workspace.inspect_cache(ctx),
            _ => {}
        }
        if let Some((origin, route)) = previous
            && self.browser_route(view).as_ref() != Some(&route)
        {
            self.remember_location(origin);
        }
    }

    pub(super) fn browser_route(&self, view: View) -> Option<String> {
        match view {
            View::Characters => Some(self.characters.scroll_key()),
            View::Studios => Some(self.studios.scroll_key()),
            _ => None,
        }
    }

    pub(super) fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.reader.is_open() || self.manual_reader.is_open() || self.quick_switcher.is_some() {
            return;
        }
        if self.preview.is_open() {
            self.preview.handle_escape(ctx);
            return;
        }
        if self.detail_artwork_open()
            || self
                .standalone_artwork
                .as_ref()
                .is_some_and(|(view, _)| *view == self.view)
            || self.workspace.capture_shortcut(ctx)
        {
            return;
        }
        if egui::Popup::is_any_open(ctx) {
            return;
        }
        use zanui::backend::shortcuts::Action;
        if let Some(action) = self
            .workspace
            .shortcuts
            .consume(ctx, ctx.egui_wants_keyboard_input())
        {
            match action {
                Action::QuickSwitcher => {
                    if !self.workspace.collection.is_editing() {
                        self.quick_switcher = Some(Default::default());
                    }
                }
                Action::FocusSearch => {
                    ctx.memory_mut(|memory| memory.request_focus(egui::Id::unique("anime-search")))
                }
                Action::Refresh => {
                    if !self.workspace.collection.is_editing() {
                        self.refresh_visible_view(ctx);
                    }
                }
                Action::NextPage | Action::PreviousPage => {
                    let view = cycle_page(
                        self.view,
                        self.navigation_origin(),
                        action == Action::PreviousPage,
                    );
                    self.navigate(ctx, view);
                }
                Action::Back | Action::Forward => {
                    if !self.workspace.collection.is_editing() {
                        if action == Action::Back {
                            self.go_back(ctx);
                        } else {
                            self.go_forward(ctx);
                        }
                    }
                }
                action => {
                    let view = match action {
                        Action::Home => View::Home,
                        Action::Discover => View::Discover,
                        Action::Library => View::Library,
                        Action::Characters => View::Characters,
                        Action::Statistics => View::Statistics,
                        Action::Account => View::Account,
                        Action::Search => View::Search,
                        Action::Studios => View::Studios,
                        Action::Settings => View::Settings,
                        _ => unreachable!(),
                    };
                    self.navigate(ctx, view);
                }
            }
            return;
        }
        if !self.workspace.collection.is_editing()
            && (matches!(self.view, View::Detail | View::Characters | View::Studios)
                && !ctx.egui_wants_keyboard_input()
                && ctx
                    .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)))
        {
            self.go_back(ctx);
        }
    }
}

#[cfg(test)]
mod tests;
