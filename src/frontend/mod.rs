//! Application state and lifecycle. Page rendering lives in the page modules;
//! requests, navigation, reusable widgets, and persistent workspace have separate owners.

mod anime_info;
mod cache_refresh;
mod card_menu;
mod characters;
mod collection;
mod data;
mod decode_pool;
mod detail;
mod discover;
mod filter_presets;

mod frame_times;
mod home;
mod i18n;
pub(crate) use i18n::DEFAULT_WINDOW_TITLE;
mod images;
mod jumps;
mod listing;
mod recommendations;
mod tonight;

mod markdown;
#[cfg(target_os = "linux")]
mod native_theme;
mod navigation;
mod page_merge;
mod preview;
mod quick_switcher;
mod reader;
mod relations;
mod request_timeout;
mod requests;
mod search;
mod shell;
mod startup_timing;
mod studios;
#[cfg(test)]
mod tests;
mod theme;
mod title_match;
mod week;
mod welcome;
mod widgets;
mod workspace;

use anilist_moe::enums::media::MediaSeason;
use cache_refresh::CACHE_REFRESH_COOLDOWN;
use data::{Feed, Request};
use eframe::egui;
use images::Images;
use std::{
    collections::HashMap,
    sync::{Arc, mpsc},
    time::Instant,
};
use theme::{ACCENT, BACKGROUND, BORDER, GOLD, MUTED, SURFACE, TEXT, configure_style};
use tokio::{runtime::Runtime, task::JoinHandle};
use widgets::{eyebrow, fact, primary};
use zanui::backend::cache::{AnimePage, SearchPage};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum View {
    Home,
    Discover,
    Search,
    Detail,

    Library,
    ManualLibrary,
    Characters,
    Studios,
    Statistics,
    Account,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum List {
    Trending,
    Popular,
    Upcoming,
    Discover,
    Search,
    Recommendations,
    Prequels,
    Sequels,
}

#[derive(Default)]
struct Listing {
    items: Vec<Arc<AnimePage>>,
    preview_base: Option<Vec<Arc<AnimePage>>>,
    refreshed_at: Option<Instant>,
    reveal: Option<(Instant, usize)>,
    failed_page: Option<i32>,
    replace_pending: bool,
    request: Option<Request>,
    generation: u64,
    page: i32,
    has_next_page: bool,
    loading: bool,
    error: Option<String>,
    task: Option<JoinHandle<()>>,
}

struct Detail {
    page: Arc<AnimePage>,
    refreshed_at: Option<Instant>,
    generation: u64,
    loading: bool,
    error: Option<String>,
    task: Option<JoinHandle<()>>,
}

enum Message {
    Spotlight {
        generation: u64,
        result: Result<AnimePage, String>,
    },
    CacheCleared(Result<(), String>),
    ArtworkSaved(Result<(), String>),
    CachedListing {
        list: List,
        generation: u64,
        page: i32,
        result: SearchPage,
    },
    CachedDetail {
        generation: u64,
        page: AnimePage,
    },
    Listing {
        list: List,
        generation: u64,
        page: i32,
        result: Result<SearchPage, String>,
    },
    Detail {
        generation: u64,
        result: Result<AnimePage, String>,
    },
    AnimeRefreshed {
        generation: u64,
        result: Result<AnimePage, String>,
    },
}

pub struct Zanui {
    #[cfg(target_os = "linux")]
    native_theme: Option<native_theme::Monitor>,
    runtime: Arc<Runtime>,
    sender: mpsc::Sender<Message>,
    receiver: mpsc::Receiver<Message>,
    images: Images,

    timeout_notice: request_timeout::TimeoutNotice,
    frame_times: frame_times::FrameTimes,
    startup_timing: Option<startup_timing::StartupTiming>,
    this_week: week::ThisWeek,
    preview: preview::Preview,
    quick_switcher: Option<quick_switcher::Switcher>,
    recently_viewed: quick_switcher::RecentlyViewed,
    disk_titles: title_match::DiskTitles,
    online_titles: title_match::OnlineTitles,
    disk_title_lookup: title_match::DiskLookup,
    reader: reader::Reader,
    manual_reader: reader::Reader,
    markdown: egui_commonmark::CommonMarkCache,
    workspace: workspace::Workspace,
    manual_library: collection::ManualLibrary,
    window_title_language: zanui::backend::settings::UiLanguage,
    characters: characters::CharacterBrowser,
    studios: studios::StudioBrowser,
    view: View,
    history: Vec<navigation::Location>,
    forward_history: Vec<navigation::Location>,
    listings: HashMap<List, Listing>,
    detail: Option<Detail>,
    detail_artwork: Option<(usize, detail::Artwork)>,
    standalone_artwork: Option<(View, detail::ArtworkImage)>,
    saving_detail_artwork: bool,
    spotlight: Option<Detail>,
    spotlight_slideshow: home::Slideshow,

    tonight_undo: Option<tonight::ProgressUndo>,
    recommendations: recommendations::Recommendations,
    detail_generation: u64,
    detail_loading_since: Option<Instant>,
    query: String,
    submitted_query: String,
    search_filters: data::SearchSpec,
    recent_searches: Vec<data::SearchSpec>,
    feed: Feed,
    discover_filters: data::BrowseFilters,
    genre: String,
    season: Option<MediaSeason>,
    year: i32,
    filter_year: bool,
    include_adult: bool,
    refreshing_cache: bool,
    cache_clear_scope: zanui::backend::cache::ClearScope,
    cache_refresh_ready_at: Option<Instant>,
    cache_reload_pending: bool,
    cache_refresh_error: Option<String>,
    cache_refresh_task: Option<JoinHandle<()>>,
}

impl Zanui {
    pub fn new(ctx: &egui::Context, runtime: Arc<Runtime>, startup_started: Instant) -> Self {
        let init_started = Instant::now();
        configure_style(ctx);
        let mut app = Self::empty(runtime);
        #[cfg(target_os = "linux")]
        {
            app.native_theme = Some(native_theme::Monitor::start(ctx.clone(), &app.runtime));
        }
        app.workspace.initialize(ctx);
        app.disk_titles.start();
        app.disk_titles.poll(ctx, &app.runtime);
        for (list, feed) in [
            (List::Trending, Feed::Trending),
            (List::Popular, Feed::Popular),
            (List::Upcoming, Feed::Upcoming),
        ] {
            app.load(ctx, list, Request::feed(feed), false);
        }
        app.startup_timing = Some(startup_timing::StartupTiming::new(
            startup_started,
            init_started,
        ));
        app
    }

    fn empty(runtime: Arc<Runtime>) -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            #[cfg(target_os = "linux")]
            native_theme: None,
            images: Images::new(Arc::clone(&runtime)),

            timeout_notice: request_timeout::TimeoutNotice::default(),
            frame_times: frame_times::FrameTimes::default(),
            startup_timing: None,
            this_week: week::ThisWeek::default(),
            preview: preview::Preview::new(Arc::clone(&runtime)),
            quick_switcher: None,
            recently_viewed: quick_switcher::RecentlyViewed::default(),
            disk_titles: title_match::DiskTitles::default(),
            online_titles: title_match::OnlineTitles::default(),
            disk_title_lookup: title_match::DiskLookup::default(),
            reader: reader::Reader::new(runtime.handle().clone()),
            manual_reader: reader::Reader::new_manual(runtime.handle().clone()),

            markdown: egui_commonmark::CommonMarkCache::default(),

            workspace: workspace::Workspace::new(Arc::clone(&runtime)),
            manual_library: Default::default(),
            window_title_language: Default::default(),
            characters: characters::CharacterBrowser::new(Arc::clone(&runtime)),
            studios: studios::StudioBrowser::new(Arc::clone(&runtime)),
            runtime,
            sender,
            receiver,
            view: View::Home,
            history: Vec::new(),
            forward_history: Vec::new(),
            listings: [
                List::Trending,
                List::Popular,
                List::Upcoming,
                List::Discover,
                List::Search,
                List::Recommendations,
                List::Prequels,
                List::Sequels,
            ]
            .into_iter()
            .map(|key| (key, Listing::default()))
            .collect(),
            detail: None,
            detail_artwork: None,
            standalone_artwork: None,
            saving_detail_artwork: false,
            spotlight: None,
            spotlight_slideshow: home::Slideshow::default(),

            tonight_undo: None,
            recommendations: recommendations::Recommendations::default(),
            detail_generation: 0,
            detail_loading_since: None,
            query: String::new(),
            submitted_query: String::new(),
            search_filters: data::SearchSpec::default(),
            recent_searches: Vec::new(),
            feed: Feed::Trending,
            discover_filters: Default::default(),
            genre: String::new(),
            season: None,
            year: 2026,
            filter_year: false,
            include_adult: false,
            refreshing_cache: false,
            cache_clear_scope: zanui::backend::cache::ClearScope::All,
            cache_refresh_ready_at: None,
            cache_reload_pending: false,
            cache_refresh_error: None,
            cache_refresh_task: None,
        }
    }
}

impl eframe::App for Zanui {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        i18n::with_language(self.workspace.ui_language, || self.poll(ctx));
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        zanui::backend::timing::set_enabled(self.workspace.show_frame_times);
        let started = Instant::now();
        i18n::with_language(self.workspace.ui_language, || self.draw(ui));

        if self.window_title_language != self.workspace.ui_language {
            self.window_title_language = self.workspace.ui_language;
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(
                i18n::window_title(self.window_title_language).to_owned(),
            ));
        }

        // Settings can load or be toggled during draw.
        zanui::backend::timing::set_enabled(self.workspace.show_frame_times);
        if self.workspace.show_frame_times {
            self.frame_times.record_pass(
                ctx.cumulative_frame_nr(),
                started,
                started.elapsed().as_secs_f64() * 1000.0,
                frame.info().cpu_usage,
            );
            self.frame_times.record_repaints(ctx);
            if i18n::with_language(self.workspace.ui_language, || self.frame_times.show(ctx)) {
                self.workspace.show_frame_times = false;
                zanui::backend::timing::set_enabled(false);
                self.frame_times.clear();
                self.workspace.persist_settings_if_changed();
                ctx.request_repaint();
            }
        } else {
            self.frame_times.clear();
        }
        if let Some(timing) = self.startup_timing.take() {
            timing.finish(started, &self.runtime);
        }
    }
}

impl Drop for Zanui {
    fn drop(&mut self) {
        if let Some(task) = self.cache_refresh_task.take() {
            task.abort();
        }
        if let Some(spotlight) = &mut self.spotlight
            && let Some(task) = spotlight.task.take()
        {
            task.abort();
        }
        for listing in self.listings.values_mut() {
            if let Some(task) = listing.task.take() {
                task.abort();
            }
        }
        if let Some(detail) = &mut self.detail
            && let Some(task) = detail.task.take()
        {
            task.abort();
        }
    }
}
