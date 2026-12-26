//! Named Quick Switcher destinations and their mounted-page actions.
use std::{collections::HashMap, rc::Rc};

use yoru::{
    NodeId, Ui,
    layout::StackLayout,
    utils::{Size, Vec2},
};
use zanui::backend::{
    cache::MediaKind,
    settings::{HomeSection, UiLanguage},
};

use super::{Context, Route, catalog::browser, chrome, i18n::tr};

macro_rules! destinations {
    ($($id:ident => ($route:expr, $label:literal, $alias:literal)),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub(super) enum Jump { $($id),+ }
        impl Jump {
            const ALL: &[Self] = &[$(Self::$id),+];
            fn page(self) -> Option<Route> {
                match self { $(Self::$id => $route),+ }
            }
            fn key(self) -> &'static str {
                match self { $(Self::$id => $label),+ }
            }
            fn aliases(self) -> &'static str {
                match self { $(Self::$id => $alias),+ }
            }
        }
    };
}

destinations! {
    Spotlight => (Some(Route::Home), "in_the_spotlight", "spotlight"),
    ContinueWatching => (Some(Route::Home), "quick_switcher_continue_watching", "continue watching"),
    ContinueReading => (Some(Route::Home), "continue_reading", "continue reading"),
    UpNext => (Some(Route::Home), "up_next", "up next"),
    Trending => (Some(Route::Home), "feed_trending", "trending"),
    Popular => (Some(Route::Home), "feed_popular", "popular"),
    Upcoming => (Some(Route::Home), "feed_upcoming", "upcoming"),
    HomeRecommendations => (Some(Route::Home), "recommended_for_you", "recommendations"),
    AiringCalendar => (Some(Route::Home), "week_heading", "schedule airing calendar"),
    DiscoverFilters => (Some(Route::Discover), "filters", "discover filters saved filters presets"),
    SearchFilters => (Some(Route::Search), "filters", "search filters"),
    RecentSearches => (Some(Route::Search), "recent_searches", "search history recent searches"),
    MyLists => (Some(Route::Library), "my_lists", "my lists custom lists"),
    DetailStory => (None, "the_story", "synopsis description"),
    DetailRelations => (None, "prequels_sequels", "relations related titles franchise"),
    DetailRecommendations => (None, "you_might_also_like", "recommendations"),
    Appearance => (Some(Route::Settings), "appearance", "theme language interface"),
    Content => (Some(Route::Settings), "content", "content preferences"),
    MangaProviders => (Some(Route::Settings), "manga_providers", "manga providers"),
    Shortcuts => (Some(Route::Settings), "shortcuts", "keyboard shortcuts hotkeys keybindings"),
    Notifications => (Some(Route::Settings), "notifications", "notification preferences"),
    StorageNetwork => (Some(Route::Settings), "storage_network", "cache storage network updates version"),
    Advanced => (Some(Route::Settings), "advanced", "backups diagnostics legal terms privacy policy"),
}

impl Jump {
    pub(super) fn icon(self) -> Route {
        self.page().unwrap_or(Route::Discover)
    }

    fn route(self, current: Route) -> Option<Route> {
        self.page()
            .or_else(|| matches!(current, Route::Detail(_)).then_some(current))
    }

    /// The part of Home that has to be shown for this jump to lead anywhere.
    fn home_section(self) -> Option<HomeSection> {
        Some(match self {
            Self::Spotlight => HomeSection::Spotlight,
            Self::ContinueWatching | Self::ContinueReading | Self::UpNext => HomeSection::Continue,
            Self::Trending => HomeSection::Trending,
            Self::Popular => HomeSection::Popular,
            Self::Upcoming => HomeSection::Upcoming,
            Self::HomeRecommendations => HomeSection::Recommended,
            Self::AiringCalendar => HomeSection::Calendar,
            _ => return None,
        })
    }

    fn media(self) -> Option<MediaKind> {
        match self {
            Self::ContinueWatching | Self::HomeRecommendations => Some(MediaKind::Anime),
            Self::ContinueReading => Some(MediaKind::Manga),
            _ => None,
        }
    }

    pub(super) fn activate(self, ui: &mut Ui, cx: &Context) {
        let changed_media = self
            .media()
            .is_some_and(|media| cx.home.borrow_mut().set_media(media));
        let current = cx.navigation.borrow().current();
        let Some(route) = self.route(current) else {
            return;
        };
        if current != route {
            cx.navigate(ui, route);
        } else if changed_media {
            cx.mount(ui);
        }
        if self == Self::RecentSearches {
            if let Some(bar) = &cx.navigation.borrow().topbar {
                bar.show_recent(ui);
            }
            return;
        }
        let callback = {
            let mut mounted = cx.jumps.borrow_mut();
            mounted.pending = None;
            mounted.targets.get(&self).cloned()
        };
        if let Some(callback) = callback {
            if callback(ui, cx) {
                return;
            }
        }
        // Library-backed sections mount after their async read completes.
        cx.jumps.borrow_mut().pending = Some(self);
    }
}

pub(super) fn matching(
    cx: &Context,
    query: &str,
    has_anime: bool,
    has_manga: bool,
    has_library: bool,
    has_recommendations: bool,
) -> Vec<(Jump, String)> {
    let has_recent = !browser::recent_searches(cx).is_empty();
    let current = cx.navigation.borrow().current();
    let mounted = cx.jumps.borrow();
    let layout = cx.settings.borrow().home_layout;
    let mut rows: Vec<_> = Jump::ALL
        .iter()
        .copied()
        .filter(|jump| {
            jump.home_section()
                .is_none_or(|section| layout.shows(section))
        })
        .filter(|jump| match jump {
            Jump::ContinueWatching => has_anime,
            Jump::ContinueReading => has_manga,
            Jump::UpNext => has_library,
            Jump::RecentSearches => has_recent,
            Jump::HomeRecommendations => has_recommendations,
            Jump::DetailStory | Jump::DetailRelations | Jump::DetailRecommendations => {
                mounted.targets.contains_key(jump)
            }
            _ => true,
        })
        .filter_map(|jump| {
            let route = jump.route(current)?;
            let page = chrome::route_label(route);
            let label = tr(jump.key());
            let english_page = super::PAGES
                .iter()
                .find(|(page, _)| *page == route)
                .map_or("Details", |(_, name)| *name);
            matches(
                query,
                jump.aliases(),
                page,
                label,
                english_page,
                super::i18n::translate(UiLanguage::English, jump.key()),
            )
            .then(|| (jump, format!("{page} › {label}")))
        })
        .collect();
    rows.sort_by_key(|(jump, _)| jump.route(current) != Some(current));
    rows
}

fn matches(
    query: &str,
    aliases: &str,
    page: &str,
    label: &str,
    english_page: &str,
    english_label: &str,
) -> bool {
    !query.is_empty()
        && (aliases.contains(query)
            || [(page, label), (english_page, english_label)]
                .into_iter()
                .any(|(page, label)| {
                    let label = label.to_lowercase();
                    label.contains(query)
                        || (query.contains(' ')
                            && format!("{} {label}", page.to_lowercase()).contains(query))
                }))
}

type Target = Rc<dyn Fn(&mut Ui, &Context) -> bool>;

#[derive(Default)]
pub(super) struct Mounted {
    targets: HashMap<Jump, Target>,
    pending: Option<Jump>,
}

impl Mounted {
    pub(super) fn remove(&mut self, jump: Jump) {
        self.targets.remove(&jump);
        if self.pending == Some(jump) {
            self.pending = None;
        }
    }
}

pub(super) fn register(
    ui: &mut Ui,
    cx: &Context,
    jump: Jump,
    scope: NodeId,
    action: impl Fn(&mut Ui, &Context) + 'static,
) {
    let callback: Target = Rc::new(move |ui, cx| {
        if ui.root_of(scope).is_none() {
            return false;
        }
        action(ui, cx);
        true
    });
    let pending = {
        let mut mounted = cx.jumps.borrow_mut();
        mounted.targets.insert(jump, callback.clone());
        if mounted.pending == Some(jump) {
            mounted.pending.take()
        } else {
            None
        }
    };
    if pending.is_some() {
        callback(ui, cx);
    }
}

/// Off-screen nodes keep their old screen coordinates in this Yoru revision.
/// Instead, measure the preceding children of a start-aligned vertical stack.
#[derive(Clone)]
pub(super) struct Anchor {
    scroll: NodeId,
    prefix: Vec<(NodeId, f32)>,
    inset: f32,
}

impl Anchor {
    pub(super) fn viewport(&self) -> NodeId {
        self.scroll
    }

    pub(super) fn sections(self, gap: f32) -> Sections {
        Sections { next: self, gap }
    }

    pub(super) fn offset(&self, ui: &mut Ui) -> Option<f32> {
        self.prefix
            .iter()
            .try_fold(self.inset, |offset, &(node, gap)| {
                Some(offset + ui.wanted_size(node)?.y() + gap)
            })
    }

    pub(super) fn reveal(&self, ui: &mut Ui) {
        let anchor = self.clone();
        super::page_scroll::stop(ui);
        // A jump can mount a new page. Measure width-dependent content after layout,
        // and request a pass explicitly in case the page was already mounted.
        super::motion::after_layout(ui, self.scroll, move |ui, scroll| {
            if let Some(offset) = anchor.offset(ui) {
                ui.set_scroll(scroll, Vec2::new(0.0, offset.max(0.0)));
            }
        });
        ui.relayout();
    }
}

pub(super) struct Sections {
    next: Anchor,
    gap: f32,
}

impl Sections {
    pub(super) fn new(scroll: NodeId, gap: f32, inset: f32) -> Self {
        Self {
            next: Anchor {
                scroll,
                prefix: Vec::new(),
                inset,
            },
            gap,
        }
    }

    pub(super) fn next(&self) -> Anchor {
        self.next.clone()
    }

    pub(super) fn track(&mut self, node: NodeId) -> NodeId {
        self.next.prefix.push((node, self.gap));
        node
    }

    pub(super) fn block<T>(
        &mut self,
        ui: &mut Ui,
        inner_gap: f32,
        build: impl FnOnce(&mut Ui) -> T,
    ) -> T {
        let mut value = None;
        self.track(ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(inner_gap),
            |ui| value = Some(build(ui)),
        ));
        value.expect("section mounted")
    }

    pub(super) fn mark(&self, ui: &mut Ui, cx: &Context, jump: Jump) {
        let anchor = self.next();
        register(ui, cx, jump, anchor.scroll, move |ui, _| anchor.reveal(ui));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jumps_match_localized_labels_english_breadcrumbs_and_aliases() {
        let find = |query| {
            matches(
                query,
                "theme language interface",
                "設定",
                "外観",
                "Settings",
                "Appearance",
            )
        };
        assert!(find("外観"));
        assert!(find("settings appearance"));
        assert!(find("theme"));
        assert!(!find("settings"));
        assert!(!find(""));
    }
}
