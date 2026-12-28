mod popup;
pub(super) mod suggest;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use yoru::{
    NodeId, Ui,
    layout::{Align, Padding, StackLayout},
    raw_elements::frame::{Frame, Gradient},
    utils::{Color, Cursor, Direction, Font, Icon, Size, Vec2, Wrap},
    widgets::{
        ButtonStyle, Spinner, SpinnerStyle, Text, TextInputHandle, TextInputStyle, TooltipHandle,
    },
};
use zanui::backend::{
    cache::MediaKind,
    settings::{MotionPreference, Settings},
};

use crate::yoru_frontend::controls::{Button, ButtonHandle};

use super::{
    CLEAR, Context, Navigation, Refresh, Route, Work, catalog, chrome, i18n::tr, rail_width, theme,
};
use theme::muted;

pub(super) const HEIGHT: f32 = 72.0;
const MEDIA_BUTTON_WIDTH: f32 = 61.0;
const MEDIA_GAP: f32 = 10.0;
const CONTROL_HEIGHT: f32 = theme::ACTION_HEIGHT;
const REFRESH_WIDTH: f32 = 100.0;
const GAP: f32 = 8.0;
/// How long a page loads before Refresh becomes Cancel. A double click doesn't cancel either.
const SETTLE: Duration = Duration::from_millis(300);
const HOME_GAP: f32 = 10.0;

#[derive(Clone, Copy)]
struct RefreshView {
    button: NodeId,
    icon: NodeId,
    label: NodeId,
}

pub(super) struct TopBar {
    root: NodeId,
    row: NodeId,
    back: ButtonHandle,
    forward: ButtonHandle,
    path: NodeId,
    current: NodeId,
    media: NodeId,
    media_width: Cell<f32>,
    recent: ButtonHandle,
    submit: ButtonHandle,
    hints: RefCell<Vec<TooltipHandle>>,
    submit_width: f32,
    refresh: NodeId,
    sync: NodeId,
    sync_width: Cell<f32>,
    refresh_view: Cell<Option<RefreshView>>,
    /// Whether Refresh shows Cancel instead.
    cancelling: Rc<Cell<bool>>,
    pub(super) search: TextInputHandle,
    popup: popup::Popup,
}

impl TopBar {
    pub(super) fn show_recent(&self, ui: &mut Ui) {
        self.popup.dismiss(ui);
        self.popup.recent(ui);
    }

    pub(super) fn build(ui: &mut Ui, cx: &Context, root: NodeId) -> Self {
        if let Some(mut frame) = ui.frame_mut(root) {
            frame.style.color = theme::background();
        }
        let mut bar = None;
        ui.child_of(root, |ui| {
            let row = ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Fill)
                    .gap(GAP)
                    .align(Align::Center),
                |ui| {
                    let nav = cx.clone();
                    let back = control("", CONTROL_HEIGHT)
                        .icon(Icon::ArrowLeft)
                        .on_click(move |ui| nav.back(ui))
                        .build(ui);
                    let nav = cx.clone();
                    let forward = control("", CONTROL_HEIGHT)
                        .icon(Icon::ArrowRight)
                        .on_click(move |ui| nav.forward(ui))
                        .build(ui);

                    let refresh = ui.stack(StackLayout::horizontal(Size::Auto, Size::Auto), |_| {});
                    let sync = ui.stack(
                        StackLayout::horizontal(Size::Auto, Size::Auto)
                            .gap(4.0)
                            .align(Align::Center)
                            .visible(false),
                        |_| {},
                    );
                    let mut trail = None;
                    ui.stack(
                        StackLayout::horizontal(Size::Fill, Size::Auto).align(Align::Center),
                        |ui| {
                            let path = ui.stack(breadcrumb_row(Size::Auto), |_| {});
                            let current = theme::text("")
                                .font_size(13.0)
                                .bold()
                                .width(Size::Fill)
                                .wrap(Wrap::None)
                                .ellipsis()
                                .selectable(false)
                                .build(ui);
                            trail = Some((path, current));
                        },
                    );
                    let (path, current) = trail.expect("breadcrumb contents exist");
                    let media = ui.stack(
                        StackLayout::horizontal(Size::Auto, Size::Auto)
                            .gap(MEDIA_GAP)
                            .visible(false)
                            .align(Align::Center),
                        |_| {},
                    );
                    let popup = popup::Popup::default();
                    let (keys, keys_context) = (popup.clone(), cx.clone());
                    let (nav, chosen) = (cx.clone(), popup.clone());
                    let search = theme::input(164.0)
                        .style(search_style(false))
                        .on_key(move |ui, _, event| keys.key(ui, &keys_context, event))
                        .on_submit(move |ui, query| {
                            let title = chosen.accept(ui, &nav, query);
                            catalog::search(ui, &nav, title.as_deref().unwrap_or(query));
                        })
                        .build(ui);
                    popup.attach(ui, cx, &search);
                    let toggle = popup.clone();
                    let recent = Button::new("", CONTROL_HEIGHT, CONTROL_HEIGHT)
                        .icon(Icon::History)
                        .style(theme::button())
                        .on_click(move |ui| toggle.recent(ui))
                        .build(ui);
                    let nav = cx.clone();
                    let field = search.clone();
                    let submit_width = control_width(ui, tr("search"));
                    let submit = control(tr("search"), submit_width)
                        .on_click(move |ui| catalog::search(ui, &nav, &field.text()))
                        .build(ui);
                    bar = Some(Self {
                        root,
                        row: root,
                        back,
                        forward,
                        path,
                        current,
                        media,
                        media_width: Cell::new(0.0),
                        recent,
                        submit,
                        hints: RefCell::default(),
                        submit_width,
                        refresh,
                        sync,
                        sync_width: Cell::new(0.0),
                        refresh_view: Cell::new(None),
                        cancelling: Rc::default(),
                        search,
                        popup,
                    });
                },
            );
            bar.as_mut().expect("top bar contents exist").row = row;
            super::motion::loading_bar(ui, cx);
        });
        bar.expect("top bar frame exists")
    }

    // Resize in place so layout changes do not reset the search field or popup.
    pub(super) fn resize(&self, ui: &mut Ui, window: f32, nav: &Navigation) {
        let compact = is_compact(window);
        let home = nav.current() == Route::Home;
        let gap = if home { HOME_GAP } else { GAP };
        let inset = chrome::page_inset(window);
        if let Some(mut row) = ui.stack_mut(self.row) {
            row.padding = Padding::symmetric(inset, 0.0);
            row.gap = gap;
        }
        let mut hints = self.hints.borrow_mut();
        for tooltip in hints.drain(..) {
            tooltip.hide(ui);
        }
        let mut history_width = 0.0;
        for (button, enabled, label) in [
            (self.back, history_enabled(nav, false), tr("go_back")),
            (self.forward, history_enabled(nav, true), tr("go_forward")),
        ] {
            if let Some(mut frame) = ui.frame_mut(button.root) {
                frame.visible = !compact;
            }
            if compact {
                continue;
            }
            // The icon and the gap after it.
            let width = control_width(ui, label) + 24.0 + if home { 8.0 } else { 0.0 };
            button.set_size(ui, width, CONTROL_HEIGHT, history_style(enabled));
            button.set_text(ui, label);
            button.change_cursor(
                ui,
                if enabled {
                    Cursor::Click
                } else {
                    Cursor::Normal
                },
            );
            history_width += width;
        }

        self.submit.set_style(ui, theme::button());
        self.recent.set_style(ui, theme::button());
        // Changing a native button's style replaces its hover callbacks. Reattach
        // these after styling so navigation and resize keep the tooltip behavior.
        for (button, key) in [
            (self.back, "go_back"),
            (self.forward, "go_forward"),
            (self.recent, "recent_searches"),
        ] {
            hints.push(
                theme::tooltip(tr(key))
                    .side(Direction::Down)
                    .attach(ui, button.root),
            );
        }

        let refresh_label = tr(if self.cancelling.get() {
            "cancel"
        } else {
            "refresh"
        });
        if let Some(view) = self.refresh_view.get() {
            hints.push(
                theme::tooltip(refresh_label)
                    .side(Direction::Down)
                    .attach(ui, view.button),
            );
        }

        let media_width = self.media_width.get();
        let show_refresh = nav.refresh.is_some();
        let refresh_width = if !show_refresh {
            0.0
        } else if compact {
            CONTROL_HEIGHT
        } else {
            REFRESH_WIDTH
        };
        if let Some(mut refresh) = ui.stack_mut(self.refresh) {
            refresh.visible = show_refresh;
        }
        if let Some(view) = self.refresh_view.get() {
            let label_width = (control_width(ui, refresh_label) - 24.0).min(REFRESH_WIDTH - 38.0);
            let label_left = (REFRESH_WIDTH - 21.0 - label_width) * 0.5;
            if let Some(mut button) = ui.frame_mut(view.button) {
                button.geometry.width = Size::Px(refresh_width);
            }
            if let Some(mut icon) = ui.frame_mut(view.icon) {
                let left = if compact {
                    (CONTROL_HEIGHT - 16.0) * 0.5
                } else {
                    label_left
                };
                icon.geometry.offset = Vec2::new(left, (CONTROL_HEIGHT - 16.0) * 0.5);
            }
            if let Some(mut label) = ui.text_mut(view.label) {
                label.visible = !compact;
                label.geometry.width = Size::Px(label_width);
                label.geometry.offset = Vec2::new(label_left + 21.0, (CONTROL_HEIGHT - 18.0) * 0.5);
            }
            Text::set_text(ui, view.label, refresh_label);
        }
        // Breadcrumbs, search, recent and submit always contribute three gaps.
        let sync_width = self.sync_width.get();
        if let Some(mut sync) = ui.stack_mut(self.sync) {
            sync.visible = sync_width > 0.0;
        }
        let gaps = 3
            + if compact { 0 } else { 2 }
            + u8::from(media_width > 0.0)
            + u8::from(show_refresh)
            + u8::from(sync_width > 0.0);
        let available = window
            - rail_width(window)
            - 2.0 * inset
            - f32::from(gaps) * gap
            - history_width
            - media_width
            - CONTROL_HEIGHT
            - self.submit_width
            - refresh_width
            - sync_width;
        let breadcrumb_width = if home || compact { 68.0 } else { 130.0 };
        let search_width =
            (available - breadcrumb_width).clamp(48.0, if compact { 240.0 } else { 340.0 });
        self.search.set_width(ui, search_width);
        if let Some(mut path) = ui.stack_mut(self.path) {
            let show = available - search_width > 210.0;
            path.visible = show;
        }
    }

    pub(super) fn set_refresh(
        &self,
        ui: &mut Ui,
        cx: &Context,
        nav: &Navigation,
        refresh: Rc<Refresh>,
    ) {
        ui.clear_children(self.refresh);
        ui.child_of(self.refresh, |ui| {
            self.cancelling.set(false);
            // When the page started or stopped loading.
            let changed = Rc::new(Cell::new(None::<Instant>));
            let settled =
                |changed: Option<Instant>| changed.is_none_or(|at| at.elapsed() >= SETTLE);
            let (callback, since) = (refresh.clone(), changed.clone());
            let cancelling = self.cancelling.clone();
            let button = control("", REFRESH_WIDTH)
                .on_click(move |ui| {
                    if !settled(since.get()) {
                        // Meant for what the button did a moment ago.
                    } else if cancelling.get() {
                        callback.cancel();
                    } else {
                        callback.invoke(ui);
                    }
                })
                .build(ui);
            let mut icons = None;
            ui.child_of(button.root, |ui| {
                let icon = ui.frame(Frame::new(Size::Px(16.0), Size::Px(16.0), CLEAR));
                ui.child_of(icon, |ui| {
                    let arrow = theme::icon(Icon::RefreshCw, 16.0, theme::foreground()).build(ui);
                    // Stands in for the spinner under Reduced Motion.
                    let still = theme::icon(Icon::LoaderCircle, 16.0, theme::muted())
                        .visible(false)
                        .build(ui);
                    let spinner = Spinner::new(14.0)
                        .at(Vec2::splat(1.0))
                        .visible(false)
                        .style(SpinnerStyle {
                            color: theme::muted(),
                            thickness: 1.5,
                            ..SpinnerStyle::default()
                        })
                        .build(ui);
                    // Only an icon fits in a narrow window, so it has to say what it does.
                    let cross = theme::icon(Icon::X, 16.0, theme::foreground())
                        .visible(false)
                        .build(ui);
                    icons = Some((arrow, still, cross, spinner));
                });
                let label_node = theme::text(tr("refresh"))
                    .font_size(13.0)
                    .height(Size::Px(18.0))
                    .wrap(Wrap::None)
                    .ellipsis()
                    .selectable(false)
                    .build(ui);
                self.refresh_view.set(Some(RefreshView {
                    button: button.root,
                    icon,
                    label: label_node,
                }));
            });
            let (arrow, still, cross, spinner) = icons.expect("refresh button owns its icons");
            let cx = cx.clone();
            let mut was_busy = false;
            let mut shown = (false, false, false, false);
            ui.on_update(button.root, move |ui, _| {
                let work = (refresh.work)();
                let busy = !matches!(work, Work::Idle);
                if busy != was_busy {
                    was_busy = busy;
                    changed.set(Some(Instant::now()));
                    if busy {
                        // Most pages are there before this, and never show Cancel.
                        let waker = cx.waker.clone();
                        ui.after(button.root, SETTLE, move |_, _| waker.request_redraw());
                    }
                }
                let cancel = matches!(work, Work::Cancellable(_)) && settled(changed.get());
                let reduced = cx.settings.borrow().motion == MotionPreference::Reduced;
                let window = ui.window_size().x();
                let now = (busy, cancel, reduced, is_compact(window));
                if shown == now {
                    return;
                }
                let relabel = shown.1 != cancel;
                shown = now;
                if relabel {
                    let nav = cx.navigation.borrow();
                    if let Some(bar) = &nav.topbar {
                        bar.cancelling.set(cancel);
                        bar.resize(ui, window, &nav);
                    }
                }
                let cross_shown = cancel && is_compact(window);
                button.change_cursor(
                    ui,
                    if busy && !cancel {
                        Cursor::Normal
                    } else {
                        Cursor::Click
                    },
                );
                for (icon, visible) in [
                    (arrow, !busy),
                    (still, busy && reduced && !cross_shown),
                    (cross, cross_shown),
                ] {
                    if let Some(mut icon) = ui.text_mut(icon) {
                        icon.visible = visible;
                    }
                }
                Spinner::set_visible(ui, spinner, busy && !reduced && !cross_shown);
            });
        });
        self.resize(ui, ui.window_size().x(), nav);
    }

    /// Fills the slot beside Refresh. `build` returns the width it used.
    pub(super) fn set_sync(
        &self,
        ui: &mut Ui,
        nav: &Navigation,
        build: impl FnOnce(&mut Ui) -> f32,
    ) {
        ui.clear_children(self.sync);
        let mut width = 0.0;
        ui.child_of(self.sync, |ui| width = build(ui));
        self.sync_width.set(width);
        self.resize(ui, ui.window_size().x(), nav);
    }

    pub(super) fn clear_sync(&self, ui: &mut Ui, nav: &Navigation) {
        if self.sync_width.replace(0.0) > 0.0 {
            ui.clear_children(self.sync);
            self.resize(ui, ui.window_size().x(), nav);
        }
    }

    pub(super) fn clear_refresh(&self, ui: &mut Ui, nav: &Navigation) {
        self.remove_refresh(ui);
        self.resize(ui, ui.window_size().x(), nav);
    }

    fn remove_refresh(&self, ui: &mut Ui) {
        self.refresh_view.set(None);
        ui.clear_children(self.refresh);
    }

    pub(super) fn set_media(
        &self,
        ui: &mut Ui,
        nav: &Navigation,
        selected: Option<MediaKind>,
        include_all: bool,
        change: impl Fn(&mut Ui, Option<MediaKind>) + Clone + 'static,
    ) {
        let previous_width = self.media_width.get();
        self.mount_media(ui, selected, include_all, change);
        if self.media_width.get() != previous_width {
            self.resize(ui, ui.window_size().x(), nav);
        }
    }

    pub(super) fn clear_media(&self, ui: &mut Ui, nav: &Navigation) {
        if self.media_width.get() > 0.0 {
            self.remove_media(ui);
            self.resize(ui, ui.window_size().x(), nav);
        }
    }

    fn remove_media(&self, ui: &mut Ui) {
        ui.clear_children(self.media);
        if let Some(mut row) = ui.stack_mut(self.media) {
            row.visible = false;
        }
        self.media_width.set(0.0);
    }

    fn mount_media(
        &self,
        ui: &mut Ui,
        selected: Option<MediaKind>,
        include_all: bool,
        change: impl Fn(&mut Ui, Option<MediaKind>) + Clone + 'static,
    ) {
        ui.clear_children(self.media);
        if let Some(mut row) = ui.stack_mut(self.media) {
            row.visible = true;
        }
        let mut total = 0.0;
        ui.child_of(self.media, |ui| {
            for (kind, name) in [
                (None, tr("all_media")),
                (Some(MediaKind::Anime), tr("anime")),
                (Some(MediaKind::Manga), tr("manga")),
            ] {
                if kind.is_none() && !include_all {
                    continue;
                }
                let active = selected == kind;
                let width = control_width(ui, name).max(MEDIA_BUTTON_WIDTH);
                total += width + if total > 0.0 { MEDIA_GAP } else { 0.0 };
                let mut button = Button::new(name, width, 34.0).style(theme::segment(active));
                if !active {
                    let change = change.clone();
                    button = button.on_click(move |ui| change(ui, kind));
                }
                button.build(ui);
            }
        });
        self.media_width.set(total);
    }

    pub(super) fn set_search_media(&self, ui: &mut Ui, media: MediaKind) {
        self.search.set_placeholder(ui, &search_placeholder(media));
    }

    pub(super) fn update(&self, ui: &mut Ui, cx: &Context, nav: &Navigation) {
        self.popup.dismiss(ui);
        let route = nav.current();
        let visible = !matches!(route, Route::Reader(_) | Route::ManualReader(_));
        let home = route == Route::Home;
        let (glass_home, solid, home_edge) = if home {
            let settings = cx.settings.borrow();
            let glass = settings.glass_home_page;
            let solid = !glass && settings.look.solid_top_bar;
            (glass, solid, home_accent_edge(&settings))
        } else {
            (false, false, None)
        };
        if let Some(mut frame) = ui.frame_mut(self.root) {
            frame.visible = visible;
            let style = frame.borrow_mut_style();
            style.color = if solid {
                theme::rail()
            } else {
                theme::background()
            };
            style.gradient = home_edge.map(|to| Gradient { to, angle: 90.0 });
        }
        self.remove_refresh(ui);
        self.remove_media(ui);
        if !visible {
            return;
        }
        self.search.set_style(ui, search_style(glass_home));
        let media = catalog::browser::search_media(cx, route);
        if home {
            let cx = cx.clone();
            self.mount_media(ui, Some(media), false, move |ui, kind| {
                let Some(kind) = kind else { return };
                if cx.home.borrow_mut().set_media(kind) {
                    cx.mount(ui);
                }
            });
        }
        self.set_search_media(ui, media);
        ui.clear_children(self.path);
        ui.child_of(self.path, |ui| {
            if route != Route::Home {
                let home = cx.clone();
                link(ui, Route::Home, move |ui| home.navigate(ui, Route::Home));
                separator(ui);
                if route.is_title()
                    && let Some(index) = nav.history[..nav.cursor]
                        .iter()
                        .rposition(|route| !route.is_title())
                    && nav.history[index] != Route::Home
                {
                    let cx = cx.clone();
                    link(ui, nav.history[index], move |ui| cx.jump(ui, index));
                    separator(ui);
                }
            }
        });
        Text::set_text(ui, self.current, chrome::route_label(route));
        self.resize(ui, ui.window_size().x(), nav);
    }
}

// The two separately clipped Home regions use the same horizontal gradient at their seam.
pub(super) fn home_accent_edge(settings: &Settings) -> Option<Color> {
    (settings.glass_home_page
        && settings.show_glass_background_accent_tint
        && !settings.use_spotlight_banner_for_home_background)
        .then(|| theme::background().lerp(theme::accent(), 0.09))
}

fn search_style(glass_home: bool) -> TextInputStyle {
    let mut style = theme::input_style();
    style.height = 36.0;
    style.font_size = 13.0;
    // The top bar outlives a page whose artwork gives it another accent.
    style.focus = theme::app_accent();
    if glass_home {
        style.background = theme::alpha(theme::rail(), 85);
    }
    style
}

fn search_placeholder(media: MediaKind) -> String {
    let noun = tr(if media == MediaKind::Manga {
        "media_manga"
    } else {
        "media_anime"
    });
    tr("shell_search").replace("{}", noun)
}

fn breadcrumb_row(width: Size) -> StackLayout {
    StackLayout::horizontal(width, Size::Auto)
        .gap(4.0)
        .align(Align::Center)
}

fn separator(ui: &mut Ui) {
    theme::icon(Icon::ChevronRight, 12.0, theme::muted()).build(ui);
}

fn link(ui: &mut Ui, route: Route, click: impl FnMut(&mut Ui) + 'static) {
    theme::text(chrome::route_label(route))
        .font_size(12.0)
        .color(theme::app_accent())
        .width(Size::Auto)
        .change_cursor(Cursor::Click)
        .on_click(click)
        .selectable(false)
        .build(ui);
}

fn is_compact(window: f32) -> bool {
    window < 1100.0
}

fn control_width(ui: &mut Ui, text: &str) -> f32 {
    let width = ui
        .text_width(text, 13.0, Font::Default)
        .unwrap_or(text.chars().count() as f32 * 9.0);
    (width.ceil() + 24.0).max(CONTROL_HEIGHT)
}

fn control(text: &str, width: f32) -> Button {
    Button::new(text, width, CONTROL_HEIGHT).style(theme::button())
}

fn history_enabled(nav: &Navigation, forward: bool) -> bool {
    if forward {
        nav.cursor + 1 < nav.history.len()
    } else {
        nav.cursor > 0
    }
}

fn history_style(enabled: bool) -> ButtonStyle {
    let style = theme::button();
    if enabled {
        style
    } else {
        theme::disabled_button(style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::yoru_frontend::i18n;
    use zanui::backend::settings::UiLanguage;

    #[test]
    fn home_accent_tint_yields_to_banner_art_and_solid_home() {
        let mut settings = Settings {
            glass_home_page: true,
            show_glass_background_accent_tint: true,
            use_spotlight_banner_for_home_background: false,
            ..Settings::default()
        };
        assert_eq!(
            home_accent_edge(&settings),
            Some(theme::background().lerp(theme::accent(), 0.09))
        );
        assert_eq!(
            search_style(true).background,
            theme::alpha(theme::rail(), 85)
        );
        assert_eq!(search_style(false).background, theme::rail());
        settings.use_spotlight_banner_for_home_background = true;
        assert_eq!(home_accent_edge(&settings), None);
        settings.use_spotlight_banner_for_home_background = false;
        settings.glass_home_page = false;
        assert_eq!(home_accent_edge(&settings), None);
        settings.glass_home_page = true;
        settings.show_glass_background_accent_tint = false;
        assert_eq!(home_accent_edge(&settings), None);
    }

    #[test]
    fn placeholder_uses_the_search_template_and_media_noun() {
        assert_eq!(search_placeholder(MediaKind::Anime), "Search anime…");
        i18n::apply(UiLanguage::Turkish);
        assert_eq!(search_placeholder(MediaKind::Manga), "manga ara…");
        i18n::apply(UiLanguage::Japanese);
        assert_eq!(search_placeholder(MediaKind::Anime), "アニメを検索…");
    }
}
