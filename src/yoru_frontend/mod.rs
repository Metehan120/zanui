//! ZanUI's native retained frontend. Page subtrees own their event handlers;
//! the shell, shared backend settings, and async dispatcher live for the window.
mod app_icon;
mod artwork;
mod artwork_accent;
mod calendar;
mod catalog;
mod chrome;
mod controls;
mod drag_scroll;
mod fonts;
mod i18n;
mod jumps;
mod markdown;
mod mascot;
mod modal;
mod motion;
mod notifications;
mod page;
mod page_scroll;
mod parts;
mod people;
mod policies;
mod reader;
mod shortcuts;
mod sidebar;
mod skeleton;
mod switcher;
mod theme;
mod topbar;
mod updates;
mod welcome;
mod workspace;

use crate::yoru_frontend::i18n::tr;
use std::{
    any::Any,
    cell::RefCell,
    collections::HashMap,
    error::Error,
    future::Future,
    rc::{Rc, Weak},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use controls::Button;
use tokio::runtime::Runtime;
use yoru::{
    Mailbox, NodeId, Ui, Waker,
    layout::StackLayout,
    raw_elements::frame::Frame,
    states::{SharedState, StateId},
    utils::{Color, Size},
};
use zanui::backend::{
    cache::storage::APP_STORAGE,
    library::LibraryStore,
    rate_limit::set_request_interval,
    settings::{Look, Settings, SettingsStore, cache_size_bytes},
};

use theme::{accent, background, muted, rail};

const WINDOW_SIZE: (f32, f32) = (1440.0, 810.0);
const MIN_WINDOW_SIZE: (f32, f32) = (960.0, 700.0);
const CLEAR: Color = Color::TRANSPARENT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Home,
    Discover,
    Search,
    Calendar,
    Library,
    ManualLibrary,
    Characters,
    Studios,
    Studio(u32),
    Statistics,
    Account,
    Settings,
    Detail(u32),
    ManualDetail(u32),
    Reader(u32),
    ManualReader(u32),
}

impl Route {
    /// Pages of one title, which belong to the page they were opened from.
    fn is_title(self) -> bool {
        matches!(self, Self::Detail(_) | Self::ManualDetail(_))
    }

    fn is_reader(self) -> bool {
        matches!(self, Self::Reader(_) | Self::ManualReader(_))
    }
}

const PAGES: [(Route, &str); 11] = [
    (Route::Home, "Home"),
    (Route::Discover, "Discover"),
    (Route::Search, "Search"),
    (Route::Calendar, "Airing Calendar"),
    (Route::Library, "Library"),
    (Route::ManualLibrary, "Manual Library"),
    (Route::Characters, "Characters"),
    (Route::Studios, "Studios"),
    (Route::Statistics, "Statistics"),
    (Route::Account, "Account"),
    (Route::Settings, "Settings"),
];

#[derive(Clone)]
struct Context {
    runtime: Arc<Runtime>,
    settings: SharedState<Settings>,
    waker: Waker,
    pending: Weak<RefCell<PendingJobs>>,
    completions: Mailbox<Completion>,
    navigation: SharedState<Navigation>,
    home: SharedState<catalog::HomeState>,
    artwork: SharedState<artwork::Artwork>,
    modals: modal::Host,
    notifications: notifications::Notifications,
    shortcut_capture: shortcuts::CaptureSlot,
    jumps: SharedState<jumps::Mounted>,
    recent: SharedState<Vec<zanui::backend::cache::AnimePage>>,
    browser: catalog::browser::Session,
    calendar_selection: SharedState<Option<calendar::Selection>>,
    clips: Vec<NodeId>,
}

struct Refresh {
    busy: Box<dyn Fn() -> bool>,
    callback: RefCell<Box<dyn FnMut(&mut Ui)>>,
}

impl Refresh {
    fn invoke(&self, ui: &mut Ui) {
        if !(self.busy)() {
            self.callback.borrow_mut()(ui);
        }
    }
}

struct Navigation {
    parent: NodeId,
    rail: NodeId,
    tabs: Vec<chrome::Tab>,
    topbar: Option<topbar::TopBar>,
    refresh: Option<Weak<Refresh>>,
    history: Vec<Route>,
    /// What to show again on each page of `history`.
    places: Vec<Place>,
    cursor: usize,
    reader_state: Option<StateId>,
}

/// How a page was left.
#[derive(Default)]
struct Place {
    scroll: f32,
    /// What only that page knows, such as its filters. See `Context::kept`.
    kept: Option<Rc<dyn Any>>,
}

impl Navigation {
    fn current(&self) -> Route {
        self.history[self.cursor]
    }

    fn push(&mut self, route: Route) -> bool {
        if self.history[self.cursor] == route {
            return false;
        }
        self.history.truncate(self.cursor + 1);
        self.places.truncate(self.cursor + 1);
        if self.history.len() == 100 {
            self.history.remove(0);
            self.places.remove(0);
        }
        self.history.push(route);
        self.places.push(Place::default());
        self.cursor = self.history.len() - 1;
        true
    }

    fn step(&mut self, offset: isize) -> bool {
        let Some(next) = self.cursor.checked_add_signed(offset) else {
            return false;
        };
        if next >= self.history.len() {
            return false;
        }
        self.cursor = next;
        true
    }
}

type TaskOutput = Box<dyn Any + Send>;
type ApplyTask = Box<dyn FnOnce(&mut Ui, TaskOutput)>;
type Completion = (u64, Option<TaskOutput>);

#[derive(Default)]
struct PendingJobs {
    next: u64,
    callbacks: HashMap<u64, (NodeId, ApplyTask)>,
}

struct ReportTask {
    mailbox: Mailbox<Completion>,
    id: u64,
    output: Option<TaskOutput>,
}

impl Drop for ReportTask {
    fn drop(&mut self) {
        // Even a panicked or cancelled future must release its UI callback.
        let _ = self.mailbox.send((self.id, self.output.take()));
    }
}

impl Context {
    fn navigate(&self, ui: &mut Ui, route: Route) {
        self.leave(ui);
        if self.navigation.borrow_mut().push(route) {
            self.mount(ui);
        }
    }

    fn back(&self, ui: &mut Ui) {
        self.leave(ui);
        if self.navigation.borrow_mut().step(-1) {
            self.return_to(ui);
        }
    }

    fn forward(&self, ui: &mut Ui) {
        self.leave(ui);
        if self.navigation.borrow_mut().step(1) {
            self.return_to(ui);
        }
    }

    fn jump(&self, ui: &mut Ui, index: usize) {
        self.leave(ui);
        {
            let mut nav = self.navigation.borrow_mut();
            if index >= nav.cursor {
                return;
            }
            nav.cursor = index;
        }
        self.return_to(ui);
    }

    /// Notes where the current page is scrolled to.
    fn leave(&self, ui: &mut Ui) {
        if let Some(viewport) = drag_scroll::page(ui) {
            let mut nav = self.navigation.borrow_mut();
            let cursor = nav.cursor;
            nav.places[cursor].scroll = page_scroll::position(ui, viewport);
        }
    }

    /// Mounts a page of the history, where it was left unless Settings say otherwise.
    fn return_to(&self, ui: &mut Ui) {
        if self.settings.borrow().look.back_to_top {
            self.mount(ui);
        } else {
            self.mount_again(ui);
        }
    }

    /// Mounts the current page where it was left.
    fn mount_again(&self, ui: &mut Ui) {
        self.mount(ui);
        let (route, scroll) = {
            let nav = self.navigation.borrow();
            (nav.current(), nav.places[nav.cursor].scroll)
        };
        if !route.is_reader()
            && let Some(viewport) = drag_scroll::page(ui)
        {
            page_scroll::restore(ui, viewport, scroll);
        }
    }

    /// State of the current page that is still there when the reader comes back to it.
    fn kept<T: Default + 'static>(&self) -> Rc<T> {
        let mut nav = self.navigation.borrow_mut();
        let cursor = nav.cursor;
        let kept = &mut nav.places[cursor].kept;
        if let Some(state) = kept.clone().and_then(|kept| kept.downcast::<T>().ok()) {
            return state;
        }
        let state = Rc::<T>::default();
        *kept = Some(state.clone());
        state
    }

    fn refresh_action(
        &self,
        ui: &mut Ui,
        busy: impl Fn() -> bool + 'static,
        callback: impl FnMut(&mut Ui) + 'static,
    ) {
        let mut nav = self.navigation.borrow_mut();
        let refresh: Rc<Refresh> = Rc::new(Refresh {
            busy: Box::new(busy),
            callback: RefCell::new(Box::new(callback)),
        });
        nav.refresh = Some(Rc::downgrade(&refresh));
        if let Some(bar) = &nav.topbar {
            bar.set_refresh(ui, self, &nav, refresh);
        }
    }

    fn clear_refresh_action(&self, ui: &mut Ui) {
        let mut nav = self.navigation.borrow_mut();
        if nav.refresh.take().is_some()
            && let Some(bar) = &nav.topbar
        {
            bar.clear_refresh(ui, &nav);
        }
    }

    fn refresh(&self, ui: &mut Ui) {
        let callback = self
            .navigation
            .borrow()
            .refresh
            .as_ref()
            .and_then(Weak::upgrade);
        if let Some(callback) = callback {
            page_scroll::stop(ui);
            callback.invoke(ui);
        }
    }

    fn mount(&self, ui: &mut Ui) {
        // A fling from the previous page must not carry over into this one.
        drag_scroll::stop_coasting(ui);
        page_scroll::stop(ui);
        shortcuts::capture_slot(ui, self.shortcut_capture).take();
        self.navigation.borrow_mut().refresh = None;
        {
            let nav = self.navigation.borrow();
            if let Some(bar) = &nav.topbar {
                bar.clear_sync(ui, &nav);
            }
        }
        self.modals.close(ui);
        *self.jumps.borrow_mut() = Default::default();
        let (route, parent) = {
            let nav = self.navigation.borrow();
            let route = nav.current();
            theme::set_glass_controls(control_glass(route, &self.settings.borrow()));
            theme::set_page_accent(self.page_accent(route));
            if let Some(bar) = &nav.topbar {
                bar.update(ui, self, &nav);
            }
            let width = rail_width(ui.window_size().x());
            style_rail(ui, nav.rail, route, width);
            (route, nav.parent)
        };
        self.style_tabs(ui);

        ui.clear_children(parent);
        // The reader cache must not stay in the arena after its subtree goes away.
        let reader_state = self.navigation.borrow_mut().reader_state.take();
        if let Some(id) = reader_state {
            ui.remove_state(id);
        }
        drag_scroll::prune(ui);
        if let Some(pending) = self.pending.upgrade() {
            pending
                .borrow_mut()
                .callbacks
                .retain(|_, (scope, _)| ui.root_of(*scope).is_some());
        }
        let mut cx = self.clone();
        cx.clips.clear();

        let mut page = parent;
        ui.child_of(parent, |ui| {
            page = ui.frame(Frame::new(Size::Fill, Size::Fill, CLEAR));
        });
        match route {
            Route::Home | Route::Discover | Route::Search | Route::Detail(_) => {
                catalog::mount(ui, &cx, page, &route);
            }
            Route::Calendar => calendar::mount(ui, &cx, page, true),
            Route::Characters | Route::Studios | Route::Studio(_) => {
                people::mount(ui, &cx, page, &route)
            }
            Route::Reader(_) | Route::ManualReader(_) => {
                let state = reader::mount(ui, &cx, page, &route);
                self.navigation.borrow_mut().reader_state = state;
                return;
            }
            _ => workspace::mount(ui, &cx, page, &route),
        }
        motion::page(ui, page, &cx.settings);
    }

    /// The color a title's page takes from its poster, once that is known.
    fn page_accent(&self, route: Route) -> Option<[u8; 3]> {
        match route {
            Route::Detail(id) if self.settings.borrow().look.artwork_accent => {
                artwork_accent::of_title(id)
            }
            _ => None,
        }
    }

    fn style_tabs(&self, ui: &mut Ui) {
        let nav = self.navigation.borrow();
        let mut route = nav.current();
        if route.is_title()
            && let Some(origin) = nav.history[..nav.cursor]
                .iter()
                .rev()
                .find(|route| !route.is_title())
        {
            route = *origin;
        }
        if matches!(route, Route::Studio(_)) {
            route = Route::Studios;
        }
        for tab in &nav.tabs {
            tab.select(ui, route);
        }
    }

    fn clipped_to(&self, clip: NodeId) -> Self {
        let mut cx = self.clone();
        // Twice would count its scrolling twice.
        if !cx.clips.contains(&clip) {
            cx.clips.push(clip);
        }
        cx
    }

    fn artwork(&self, ui: &mut Ui, url: &str, width: f32, height: f32) -> NodeId {
        self.artwork
            .borrow_mut()
            .add(ui, url, width, height, &self.clips)
    }

    fn local_artwork(
        &self,
        ui: &mut Ui,
        path: std::path::PathBuf,
        width: f32,
        height: f32,
    ) -> NodeId {
        self.artwork
            .borrow_mut()
            .add_file(ui, path, width, height, &self.clips)
    }

    fn task<T: Send + 'static>(
        &self,
        _ui: &mut Ui,
        scope: NodeId,
        future: impl Future<Output = T> + Send + 'static,
        apply: impl FnOnce(&mut Ui, T) + 'static,
    ) {
        let Some(pending) = self.pending.upgrade() else {
            return;
        };
        let mut pending = pending.borrow_mut();
        let id = pending.next;
        pending.next += 1;
        pending.callbacks.insert(
            id,
            (
                scope,
                Box::new(move |ui, output| {
                    apply(ui, *output.downcast::<T>().expect("task result type"));
                }),
            ),
        );
        let mut report = ReportTask {
            mailbox: self.completions.clone(),
            id,
            output: None,
        };
        self.runtime.spawn(async move {
            report.output = Some(Box::new(future.await));
            drop(report);
        });
    }
}

pub(super) fn run(
    runtime: Arc<Runtime>,
    started: std::time::Instant,
) -> Result<(), Box<dyn Error>> {
    let (settings, notice) = match SettingsStore::open().and_then(|store| store.load()) {
        Ok(settings) => (settings, None),
        Err(error) => (
            Settings::default(),
            Some(tr("set_read_failed").replace("{error}", &error.to_string())),
        ),
    };
    set_request_interval(Duration::from_millis(settings.request_interval_ms));
    let size = cache_size_bytes(settings.cache_size_gib);
    runtime.spawn_blocking(move || {
        if let Err(error) = APP_STORAGE.set_max_cache_bytes(size) {
            log::warn!("Could not apply cache limit: {error}");
        }
    });
    #[cfg(not(feature = "yoru-debug"))]
    let app = yoru::App::new();
    #[cfg(feature = "yoru-debug")]
    let app = yoru::DebugApp::debug();

    let mut app = app
        .set_app_title("ZanUI — Yoru")
        .set_app_id("zanui")
        .set_window_size(WINDOW_SIZE.0, WINDOW_SIZE.1)
        .set_min_window_size(WINDOW_SIZE.0, WINDOW_SIZE.1);

    let waker = app.waker();
    let system_light = Arc::new(AtomicBool::new(false));
    #[cfg(target_os = "linux")]
    let _theme_monitor =
        theme::portal::Monitor::start(&runtime, system_light.clone(), waker.clone());
    app.setup(move |ui| {
        let setup_started = std::time::Instant::now();
        app_icon::install(ui);
        allow_smaller_window(ui);
        let log_runtime = runtime.clone();
        setup(ui, runtime, settings, notice, waker, system_light);
        log_startup(&log_runtime, started, setup_started);
    });
    let result = app.run();
    if let Err(error) = APP_STORAGE.close() {
        log::warn!("Could not close the cache: {error}");
    }
    result
}

/// Some desktops, like COSMIC, shrink a window as it opens, but not below its minimum size. So the
/// window opens with its full size as the minimum, and this lowers that once it's up.
fn allow_smaller_window(ui: &mut Ui) {
    const OPENING: Duration = Duration::from_secs(1);
    let hook = Rc::new(std::cell::Cell::new(None));
    let remove = hook.clone();
    let mut opened = None;
    hook.set(Some(ui.add_on_draw(move |ui| {
        let opened = *opened.get_or_insert_with(std::time::Instant::now);
        if opened.elapsed() < OPENING {
            return;
        }
        // SAFETY: only changes size limits, and Yoru follows the size through the resize event.
        let Some(window) = (unsafe { ui.raw_window() }) else {
            return;
        };
        let size = |(width, height)| yoru::winit::dpi::LogicalSize::<f32>::new(width, height);
        window.set_min_surface_size(Some(size(MIN_WINDOW_SIZE).into()));
        let screen = window
            .current_monitor()
            .and_then(|monitor| monitor.current_video_mode())
            .map(|mode| mode.size().to_logical::<f32>(window.scale_factor()));
        // On a small screen, leave room for panels and the title bar.
        if let Some(screen) = screen
            && !window.is_maximized()
            && (screen.width < WINDOW_SIZE.0 || screen.height < WINDOW_SIZE.1)
        {
            let fit = (
                WINDOW_SIZE.0.min(screen.width * 0.9).max(MIN_WINDOW_SIZE.0),
                WINDOW_SIZE
                    .1
                    .min(screen.height * 0.85)
                    .max(MIN_WINDOW_SIZE.1),
            );
            let _ = window.request_surface_size(size(fit).into());
        }
        if let Some(hook) = remove.take() {
            ui.remove_on_draw(hook);
        }
    })));
}

// Appends one line per launch to <local data>/profiling/startup_time.log.
fn log_startup(runtime: &Runtime, started: std::time::Instant, setup_started: std::time::Instant) {
    let finished = std::time::Instant::now();
    let unix_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let ms =
        |a: std::time::Instant, b: std::time::Instant| b.duration_since(a).as_secs_f64() * 1000.0;
    let record = format!(
        "frontend=yoru unix_ms={unix_ms} total_ms={:.3} pre_setup_ms={:.3} setup_ms={:.3}\n",
        ms(started, finished),
        ms(started, setup_started),
        ms(setup_started, finished),
    );
    runtime.spawn_blocking(move || {
        use std::io::Write;
        let Some(dirs) = directories::ProjectDirs::from("dev", "zanui", "ZanUI") else {
            log::warn!("Could not write startup timing: data directory unavailable");
            return;
        };
        let directory = dirs.data_local_dir().join("profiling");
        let result = std::fs::create_dir_all(&directory).and_then(|_| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(directory.join("startup_time.log"))?
                .write_all(record.as_bytes())
        });
        if let Err(error) = result {
            log::warn!("Could not write startup timing: {error}");
        }
    });
}

// The setting is relative to the display's own scale, which the override replaces.
pub(super) fn apply_interface_scale(ui: &mut Ui, scale: f32) {
    ui.set_scale_factor(ui.display_scale_factor() * scale);
}

fn setup(
    ui: &mut Ui,
    runtime: Arc<Runtime>,
    settings: Settings,
    notice: Option<String>,
    waker: Waker,
    system_light: Arc<AtomicBool>,
) {
    theme::set_system_light(system_light.load(Ordering::Relaxed));
    theme::apply(theme::resolve(&settings, theme::system_light()));
    ui.set_scroll_bar_color(theme::scroll_bar());
    apply_interface_scale(ui, settings.interface_scale);
    ui.load_font(include_bytes!("../../font/ZanUIFallback-Regular.otf").to_vec());
    apply_look(ui, &settings.look);
    markdown::set_spoilers(settings.look.spoilers);
    i18n::apply(settings.ui_language);
    controls::set_motion(settings.motion);
    theme::set_glass_controls(settings.onboarding_complete && settings.glass_home_page);
    let start = sidebar::route(settings.look.start_page);
    let settings = ui.add_state(settings);
    let artwork = artwork::Artwork::install(ui, runtime.clone(), settings.clone());
    let motion_settings = settings.clone();
    ui.add_on_draw(move |_| controls::set_motion(motion_settings.borrow().motion));

    let pending = Rc::new(RefCell::new(PendingJobs::default()));
    let jobs = pending.clone();
    let task_settings = settings.clone();
    let completions = ui.on_message(move |ui, (id, output): Completion| {
        let callback = jobs.borrow_mut().callbacks.remove(&id);
        if let (Some((scope, apply)), Some(output)) = (callback, output)
            && ui.root_of(scope).is_some()
        {
            controls::set_motion(task_settings.borrow().motion);
            apply(ui, output);
        }
    });
    // Pages only load the library themselves if they show it.
    let library_waker = waker.clone();
    let library = workspace::submit_library(runtime.handle(), || LibraryStore::open()?.load());
    runtime.spawn(async move {
        let _ = library.await;
        library_waker.request_redraw();
    });
    let laid_out = artwork.clone();
    ui.add_on_layout(move |ui| laid_out.borrow_mut().update_visibility(ui));

    let root = ui.frame(Frame::new(Size::Fill, Size::Fill, background()));
    ui.on_update(root, |ui, _| catalog::refresh_library_marks(ui));
    let width = rail_width(ui.window_size().x());
    ui.child_of(root, |ui| {
        ui.stack(StackLayout::horizontal(Size::Fill, Size::Fill), |ui| {
            let rail_root = ui.frame(Frame::new(Size::Px(width), Size::Fill, rail()));
            let main = ui.frame(Frame::new(Size::Fill, Size::Fill, CLEAR).clip(true));
            let mut parent = main;
            let mut bar_root = main;
            ui.child_of(main, |ui| {
                ui.stack(StackLayout::vertical(Size::Fill, Size::Fill), |ui| {
                    if let Some(notice) = &notice {
                        label(ui, notice);
                    }
                    bar_root = ui.frame(
                        Frame::new(Size::Fill, Size::Px(topbar::HEIGHT), background()).clip(true),
                    );
                    parent = ui.frame(Frame::new(Size::Fill, Size::Fill, CLEAR).clip(true));
                });
            });
            let cx = Context {
                runtime,
                settings: settings.clone(),
                waker,
                artwork,
                home: ui.add_state(catalog::HomeState::default()),
                browser: catalog::browser::Session::new(ui),
                calendar_selection: ui.add_state(None::<calendar::Selection>),
                modals: modal::Host::new(ui, root),
                notifications: notifications::Notifications::new(ui, settings),
                shortcut_capture: ui.add_state(None::<shortcuts::Capture>).id,
                jumps: ui.add_state(jumps::Mounted::default()),
                recent: ui.add_state(Vec::new()),
                pending: Rc::downgrade(&pending),
                completions,
                clips: Vec::new(),

                navigation: ui.add_state(Navigation {
                    parent,
                    rail: rail_root,
                    tabs: Vec::new(),
                    topbar: None,
                    refresh: None,
                    history: vec![start],
                    places: vec![Place::default()],
                    cursor: 0,
                    reader_state: None,
                }),
            };
            let modals = cx.modals.clone();
            drag_scroll::install(ui, move || modals.is_open());
            page_scroll::install(ui);
            workspace::sync::start(ui, &cx);
            if let Some(notice) = &notice {
                cx.notifications.push_as(
                    ui,
                    notifications::Kind::Problem,
                    tr("settings"),
                    notice.as_str(),
                );
            }
            let bar = topbar::TopBar::build(ui, &cx, bar_root);
            cx.navigation.borrow_mut().topbar = Some(bar);
            sidebar::build(ui, &cx, rail_root);
            sidebar::install(ui, &cx);
            let profile_context = cx.clone();
            cx.task(
                ui,
                rail_root,
                workspace::account_viewer(),
                move |ui, viewer| {
                    if let Some(viewer) = viewer {
                        chrome::set_profile(
                            ui,
                            &profile_context,
                            Some(workspace::account_profile(&viewer)),
                        );
                    }
                },
            );
            let resize = cx.clone();
            let mut last_width = width;
            ui.on_resize(move |ui, size| {
                {
                    let navigation = resize.navigation.borrow();
                    if let Some(bar) = &navigation.topbar {
                        bar.resize(ui, size.x(), &navigation);
                    }
                }
                let width = rail_width(size.x());
                if width == last_width {
                    return;
                }
                last_width = width;
                style_rail(ui, rail_root, resize.navigation.borrow().current(), width);
                ui.clear_children(rail_root);
                sidebar::build(ui, &resize, rail_root);
                resize.style_tabs(ui);
            });
            let theme_context = cx.clone();
            ui.add_on_draw(move |ui| {
                #[cfg(target_os = "linux")]
                let is_light = system_light.load(Ordering::Relaxed);
                #[cfg(not(target_os = "linux"))]
                // SAFETY: only reads the OS preference; Yoru still owns the window.
                let is_light = unsafe { ui.raw_window() }.and_then(|window| window.theme())
                    == Some(yoru::winit::window::Theme::Light);
                theme::set_system_light(is_light);
                // Don't disrupt an open dialog or an active reader to follow a desktop change.
                let route = theme_context.navigation.borrow().current();
                if theme_context.modals.is_open() || route.is_reader() {
                    return;
                }
                let settings = theme_context.settings.borrow();
                let palette_changed = theme::apply(theme::resolve(&settings, is_light));
                let language_changed = i18n::apply(settings.ui_language);
                let control_surface_changed =
                    theme::set_glass_controls(control_glass(route, &settings));
                let look_changed = apply_look(ui, &settings.look);
                drop(settings);
                let page_changed = theme::set_page_accent(theme_context.page_accent(route));
                if !palette_changed
                    && !language_changed
                    && !control_surface_changed
                    && !look_changed
                {
                    // The poster was only now loaded, or the setting changed.
                    if page_changed {
                        theme_context.leave(ui);
                        theme_context.mount_again(ui);
                    }
                    return;
                }
                if palette_changed {
                    ui.set_scroll_bar_color(theme::scroll_bar());
                }
                for (node, color) in [
                    (root, background()),
                    (rail_root, rail()),
                    (bar_root, background()),
                ] {
                    if let Some(mut frame) = ui.frame_mut(node) {
                        frame.borrow_mut_style().color = color;
                    }
                }
                ui.clear_children(rail_root);
                ui.clear_children(bar_root);
                sidebar::build(ui, &theme_context, rail_root);
                let bar = topbar::TopBar::build(ui, &theme_context, bar_root);
                theme_context.navigation.borrow_mut().topbar = Some(bar);
                theme_context.leave(ui);
                theme_context.mount_again(ui);
            });
            shortcuts::install(ui, &cx);
            if !welcome::show(ui, &cx) {
                cx.mount(ui);
                // The first check waits for the next start if the Privacy Policy just changed.
                if !policies::notify(ui, &cx, zanui::policies::BUILT_IN.clone()) {
                    updates::start(ui, &cx);
                }
            }
        });
    });
}

/// Applies everything of the look that needs the window drawn again. True if any of it changed.
fn apply_look(ui: &mut Ui, look: &Look) -> bool {
    thread_local! {
        static APPLIED: RefCell<Look> = RefCell::default();
    }
    APPLIED.with_borrow_mut(|applied| {
        if applied.font != look.font {
            ui.set_default_font(fonts::family(&look.font));
        } else if applied.corners == look.corners
            && applied.poster_size == look.poster_size
            && applied.sidebar == look.sidebar
            && applied.hidden_pages == look.hidden_pages
        {
            return false;
        }
        theme::set_corners(look.corners);
        catalog::set_poster_size(look.poster_size);
        sidebar::set_mode(look.sidebar);
        *applied = look.clone();
        true
    })
}

fn rail_width(window: f32) -> f32 {
    sidebar::width(window)
}

fn style_rail(ui: &mut Ui, rail: NodeId, route: Route, width: f32) {
    if let Some(mut frame) = ui.frame_mut(rail) {
        frame.visible = !route.is_reader();
        frame.geometry.width = Size::Px(width);
    }
}

fn quiet(ui: &mut Ui, title: &str) {
    theme::text(title)
        .font_size(11.0)
        .color(muted())
        .selectable(false)
        .build(ui);
}

fn action(ui: &mut Ui, title: &str, width: f32, callback: impl FnMut(&mut Ui) + 'static) {
    action_button(title, width).on_click(callback).build(ui);
}

fn action_button(title: &str, width: f32) -> Button {
    Button::new(title, width, theme::ACTION_HEIGHT)
}

fn control_glass(route: Route, settings: &Settings) -> bool {
    match route {
        Route::Reader(_) | Route::ManualReader(_) => false,
        Route::Detail(_) => true,
        _ => settings.onboarding_complete && settings.glass_home_page,
    }
}

fn label(ui: &mut Ui, text: &str) {
    theme::text(text).color(muted()).build(ui);
}

fn heading(ui: &mut Ui, text: &str) {
    theme::text(text).font_size(page::HEADING).bold().build(ui);
}

fn row(ui: &mut Ui, f: impl FnOnce(&mut Ui)) {
    ui.stack(StackLayout::horizontal(Size::Fill, Size::Auto).gap(8.0), f);
}

fn column(ui: &mut Ui, f: impl FnOnce(&mut Ui)) {
    ui.stack(StackLayout::vertical(Size::Fill, Size::Auto).gap(6.0), f);
}

pub(super) fn instance_warning(ui: &mut Ui) {
    app_icon::install(ui);
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Fill)
            .padding(14.0)
            .gap(8.0),
        |ui| {
            label(ui, tr("app_profile_in_use"));
            action(ui, tr("ok"), 72.0, |ui| ui.close());
        },
    );
}
