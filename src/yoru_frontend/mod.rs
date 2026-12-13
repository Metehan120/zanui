//! ZanUI's native retained frontend. Page subtrees own their event handlers;
//! the shell, shared backend settings, and async dispatcher live for the window.
mod artwork;
mod calendar;
mod catalog;
mod chrome;
mod modal;
mod motion;
mod people;
mod reader;
mod theme;
mod topbar;
mod workspace;

use std::{
    cell::RefCell,
    error::Error,
    future::Future,
    rc::{Rc, Weak},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use tokio::{runtime::Runtime, sync::oneshot};
use yoru::{
    App, NodeId, Ui, Waker,
    input::{ElementState, Key, NamedKey},
    layout::StackLayout,
    raw_elements::frame::Frame,
    utils::{Color, Size},
    widgets::{Button, ScrollArea},
};
use zanui::backend::{
    cache::storage::APP_STORAGE,
    rate_limit::set_request_interval,
    settings::{Settings, SettingsStore, cache_size_bytes},
};

use theme::{accent, background, muted, rail};
const CLEAR: Color = Color::rgba(0, 0, 0, 0);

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
    Statistics,
    Account,
    Settings,
    Detail(u32),
    Reader(u32),
    ManualReader(u32),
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
    settings: Rc<RefCell<Settings>>,
    waker: Waker,
    pending: Weak<RefCell<Vec<Pending>>>,
    navigation: Rc<RefCell<Navigation>>,
    home: Rc<RefCell<catalog::HomeState>>,
    artwork: Rc<RefCell<artwork::Artwork>>,
    modals: modal::Host,
    clips: Vec<NodeId>,
}

struct Navigation {
    parent: NodeId,
    rail: NodeId,
    tabs: Vec<chrome::Tab>,
    topbar: Option<topbar::TopBar>,
    history: Vec<Route>,
    cursor: usize,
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
        if self.history.len() == 100 {
            self.history.remove(0);
        }
        self.history.push(route);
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

struct Pending {
    scope: NodeId,
    poll: Box<dyn FnMut(&mut Ui) -> bool>,
}

impl Context {
    fn navigate(&self, ui: &mut Ui, route: Route) {
        if self.navigation.borrow_mut().push(route) {
            self.mount(ui);
        }
    }

    fn back(&self, ui: &mut Ui) {
        if self.navigation.borrow_mut().step(-1) {
            self.mount(ui);
        }
    }

    fn forward(&self, ui: &mut Ui) {
        if self.navigation.borrow_mut().step(1) {
            self.mount(ui);
        }
    }

    fn jump(&self, ui: &mut Ui, index: usize) {
        {
            let mut nav = self.navigation.borrow_mut();
            if index >= nav.cursor {
                return;
            }
            nav.cursor = index;
        }
        self.mount(ui);
    }

    fn refresh_action(&self, ui: &mut Ui, callback: impl FnMut(&mut Ui) + 'static) {
        let refresh = self
            .navigation
            .borrow()
            .topbar
            .as_ref()
            .map(|bar| bar.refresh);
        if let Some(refresh) = refresh {
            ui.clear_children(refresh);
            ui.child_of(refresh, |ui| {
                topbar::button("↻ Refresh", 86.0)
                    .on_click(callback)
                    .build(ui);
            });
        }
    }

    fn mount(&self, ui: &mut Ui) {
        self.modals.close(ui);
        let (route, parent) = {
            let nav = self.navigation.borrow();
            let route = nav.current();
            if let Some(bar) = &nav.topbar {
                bar.update(ui, self, &nav);
            }
            let width = rail_width(ui.window_size().x());
            style_rail(ui, nav.rail, route, width);
            (route, nav.parent)
        };
        self.style_tabs(ui);
        ui.clear_children(parent);
        if let Some(pending) = self.pending.upgrade() {
            pending
                .borrow_mut()
                .retain(|job| ui.root_of(job.scope).is_some());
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
            Route::Calendar => calendar::mount(ui, &cx, page),
            Route::Characters | Route::Studios => people::mount(ui, &cx, page, &route),
            Route::Reader(_) | Route::ManualReader(_) => {
                reader::mount(ui, &cx, page, &route);
                return;
            }
            _ => workspace::mount(ui, &cx, page, &route),
        }
        motion::page(ui, page, &cx.settings);
    }

    fn style_tabs(&self, ui: &mut Ui) {
        let nav = self.navigation.borrow();
        let mut route = nav.current();
        if matches!(route, Route::Detail(_))
            && let Some(origin) = nav.history[..nav.cursor]
                .iter()
                .rev()
                .find(|route| !matches!(route, Route::Detail(_)))
        {
            route = *origin;
        }
        for tab in &nav.tabs {
            tab.select(ui, route);
        }
    }

    fn clipped_to(&self, clip: NodeId) -> Self {
        let mut cx = self.clone();
        cx.clips.push(clip);
        cx
    }

    fn artwork(&self, ui: &mut Ui, url: &str, width: f32, height: f32) -> NodeId {
        self.artwork
            .borrow_mut()
            .add(ui, url, width, height, &self.clips)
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
        let (send, mut receive) = oneshot::channel();
        let waker = self.waker.clone();
        // A panic drops the sender and still wakes the event loop.
        self.runtime.spawn(async move {
            struct WakeOnDrop(Waker);
            impl Drop for WakeOnDrop {
                fn drop(&mut self) {
                    self.0.request_redraw();
                }
            }
            let _wake = WakeOnDrop(waker);
            let _ = send.send(future.await);
        });
        let mut apply = Some(apply);
        pending.borrow_mut().push(Pending {
            scope,
            poll: Box::new(move |ui| match receive.try_recv() {
                Ok(result) => {
                    if let Some(apply) = apply.take() {
                        apply(ui, result);
                    }
                    true
                }
                Err(oneshot::error::TryRecvError::Closed) => true,
                Err(oneshot::error::TryRecvError::Empty) => false,
            }),
        });
    }
}

pub(super) fn run(runtime: Arc<Runtime>) -> Result<(), Box<dyn Error>> {
    let (settings, notice) = match SettingsStore::open().and_then(|store| store.load()) {
        Ok(settings) => (settings, None),
        Err(error) => (
            Settings::default(),
            Some(format!("Could not read settings: {error}")),
        ),
    };
    set_request_interval(Duration::from_millis(settings.request_interval_ms));
    let size = cache_size_bytes(settings.cache_size_gib);
    runtime.spawn_blocking(move || {
        if let Err(error) = APP_STORAGE.set_max_cache_bytes(size) {
            log::warn!("Could not apply cache limit: {error}");
        }
    });
    let mut app = App::new()
        .set_app_title("ZanUI — Yoru")
        .set_app_id("zanui")
        .set_window_size(1280.0, 900.0)
        .set_min_window_size(960.0, 700.0);
    let waker = app.waker();
    let system_light = Arc::new(AtomicBool::new(false));
    #[cfg(target_os = "linux")]
    let _theme_monitor =
        theme::portal::Monitor::start(&runtime, system_light.clone(), waker.clone());
    app.setup(move |ui| setup(ui, runtime, settings, notice, waker, system_light));
    app.run()
}

fn setup(
    ui: &mut Ui,
    runtime: Arc<Runtime>,
    settings: Settings,
    notice: Option<String>,
    waker: Waker,
    system_light: Arc<AtomicBool>,
) {
    theme::apply(theme::resolve(
        &settings,
        system_light.load(Ordering::Relaxed),
    ));
    ui.load_font(include_bytes!("../../font/ZanUIFallback-Regular.otf").to_vec());
    let pending = Rc::new(RefCell::new(Vec::<Pending>::new()));
    let artwork = Rc::new(RefCell::new(artwork::Artwork::new(
        runtime.clone(),
        waker.clone(),
    )));
    let settings = Rc::new(RefCell::new(settings));
    let motion_settings = settings.clone();
    let redraw = artwork.clone();
    let jobs = pending.clone();
    ui.add_on_draw(move |ui| {
        // Apply without holding the queue borrow: a completion can enqueue another task.
        let batch = std::mem::take(&mut *jobs.borrow_mut());
        for mut job in batch {
            if ui.root_of(job.scope).is_some() && !(job.poll)(ui) {
                jobs.borrow_mut().push(job);
            }
        }
        redraw.borrow_mut().update(ui, &motion_settings);
    });

    let root = ui.frame(Frame::new(Size::Fill, Size::Fill, background()));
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
                settings,
                waker,
                artwork,
                home: Default::default(),
                modals: modal::Host::new(root),
                pending: Rc::downgrade(&pending),
                clips: Vec::new(),
                navigation: Rc::new(RefCell::new(Navigation {
                    parent,
                    rail: rail_root,
                    tabs: Vec::new(),
                    topbar: None,
                    history: vec![Route::Home],
                    cursor: 0,
                })),
            };
            let bar = topbar::TopBar::build(ui, &cx, bar_root);
            cx.navigation.borrow_mut().topbar = Some(bar);
            build_rail(ui, &cx, rail_root, width);
            let resize = cx.clone();
            let mut last_width = width;
            ui.on_resize(move |ui, size| {
                let width = rail_width(size.x());
                if width == last_width {
                    return;
                }
                last_width = width;
                style_rail(ui, rail_root, resize.navigation.borrow().current(), width);
                ui.clear_children(rail_root);
                build_rail(ui, &resize, rail_root, width);
                resize.style_tabs(ui);
            });
            let theme_context = cx.clone();
            ui.add_on_draw(move |ui| {
                // Don't disrupt an open dialog or an active reader to follow a desktop change.
                let route = theme_context.navigation.borrow().current();
                if theme_context.modals.is_open()
                    || matches!(route, Route::Reader(_) | Route::ManualReader(_))
                {
                    return;
                }
                #[cfg(target_os = "linux")]
                let is_light = system_light.load(Ordering::Relaxed);
                #[cfg(not(target_os = "linux"))]
                // SAFETY: only reads the OS preference; Yoru still owns the window.
                let is_light = unsafe { ui.raw_window() }.and_then(|window| window.theme())
                    == Some(yoru::winit::window::Theme::Light);
                if !theme::apply(theme::resolve(&theme_context.settings.borrow(), is_light)) {
                    return;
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
                build_rail(
                    ui,
                    &theme_context,
                    rail_root,
                    rail_width(ui.window_size().x()),
                );
                let bar = topbar::TopBar::build(ui, &theme_context, bar_root);
                theme_context.navigation.borrow_mut().topbar = Some(bar);
                theme_context.mount(ui);
            });
            let keys = cx.clone();
            ui.on_keyboard_event(move |ui, event| {
                if event.state != ElementState::Pressed {
                    return;
                }
                if keys.modals.is_open() {
                    if !event.repeat && event.logical_key == Key::Named(NamedKey::Escape) {
                        keys.modals.cancel(ui);
                    }
                    return;
                }
                if !ui.shortcut() {
                    return;
                }
                match &event.logical_key {
                    Key::Character(key) if key.eq_ignore_ascii_case("k") => {
                        let route = keys.navigation.borrow().current();
                        if matches!(route, Route::Reader(_) | Route::ManualReader(_)) {
                            keys.navigate(ui, Route::Search);
                        }
                        if let Some(bar) = keys.navigation.borrow().topbar.as_ref() {
                            ui.focus(bar.search.root);
                        }
                    }
                    Key::Character(key) if key == "[" => keys.back(ui),
                    Key::Character(key) if key == "]" => keys.forward(ui),
                    _ => (),
                }
            });
            cx.mount(ui);
        });
    });
}

fn rail_width(window: f32) -> f32 {
    if window < 1100.0 { 176.0 } else { 208.0 }
}

fn style_rail(ui: &mut Ui, rail: NodeId, route: Route, width: f32) {
    if let Some(mut frame) = ui.frame_mut(rail) {
        let visible = !matches!(route, Route::Reader(_) | Route::ManualReader(_));
        frame.visible = visible;
        frame.geometry.width = Size::Px(if visible { width } else { 0.0 });
    }
}

fn build_rail(ui: &mut Ui, cx: &Context, root: NodeId, width: f32) {
    use yoru::layout::Align;
    cx.navigation.borrow_mut().tabs.clear();
    ui.child_of(root, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Fill)
                .padding(16.0)
                .gap(8.0),
            |ui| {
                ui.stack(
                    StackLayout::horizontal(Size::Fill, Size::Px(60.0))
                        .gap(8.0)
                        .align(Align::Center),
                    |ui| {
                        let logo = theme::logo();
                        let badge =
                            ui.frame(Frame::new(Size::Px(32.0), Size::Px(32.0), logo).radius(9));
                        ui.child_of(badge, |ui| {
                            theme::text("Z")
                                .font_size(22.0)
                                .height(Size::Fill)
                                .centered(true)
                                .color(theme::on_color(logo))
                                .selectable(false)
                                .build(ui);
                        });
                        column(ui, |ui| {
                            theme::text("ZANUI").font_size(20.0).bold().build(ui);
                            quiet(ui, "A little more anime");
                        });
                    },
                );
                let width = width - 32.0;
                let tab = |ui: &mut Ui, route, name| {
                    let tab = chrome::Tab::build(ui, cx, route, name, width);
                    cx.navigation.borrow_mut().tabs.push(tab);
                };
                ScrollArea::new(Size::Fill, Size::Fill)
                    .gap(4.0)
                    .build(ui, |ui| {
                        quiet(ui, "EXPLORE");
                        for (route, name) in [
                            (Route::Home, "Home"),
                            (Route::Discover, "Discover"),
                            (Route::Search, "Search"),
                            (Route::Calendar, "Airing Calendar"),
                            (Route::Characters, "Characters"),
                            (Route::Studios, "Studios"),
                        ] {
                            tab(ui, route, name);
                        }
                        ui.frame(Frame::new(Size::Fill, Size::Px(8.0), CLEAR));
                        quiet(ui, "YOUR COLLECTION");
                        for (route, name) in [
                            (Route::Library, "My Library"),
                            (Route::ManualLibrary, "Manual Library"),
                            (Route::Statistics, "Statistics"),
                        ] {
                            tab(ui, route, name);
                        }
                    });
                ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));
                tab(ui, Route::Settings, "Settings");
                tab(ui, Route::Account, "Account & Sync");
                quiet(ui, "DATA & ARTWORK BY ANILIST");
            },
        );
    });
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
    Button::new(title, width, 34.0).style(theme::button())
}

fn label(ui: &mut Ui, text: &str) {
    theme::text(text).color(muted()).build(ui);
}

fn heading(ui: &mut Ui, text: &str) {
    theme::text(text).font_size(24.0).bold().build(ui);
}

fn row(ui: &mut Ui, f: impl FnOnce(&mut Ui)) {
    ui.stack(StackLayout::horizontal(Size::Fill, Size::Auto).gap(8.0), f);
}

fn column(ui: &mut Ui, f: impl FnOnce(&mut Ui)) {
    ui.stack(StackLayout::vertical(Size::Fill, Size::Auto).gap(6.0), f);
}

pub(super) fn instance_warning(ui: &mut Ui) {
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Fill)
            .padding(14.0)
            .gap(8.0),
        |ui| {
            label(ui, "ZanUI is already using this profile.");
            action(ui, "OK", 72.0, |ui| ui.close());
        },
    );
}
