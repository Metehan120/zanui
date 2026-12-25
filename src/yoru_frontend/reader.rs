//! Native, retained manga reader. The shell owns navigation; this module owns
//! the reader subtree, including its input and asynchronous completions.

use crate::yoru_frontend::theme;
mod discovery;
mod online;
mod pages;
mod progress;
mod recovery;
mod store;

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    future::Future,
    ops::Bound::{Excluded, Unbounded},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use tokio::sync::watch;
use yoru::{
    HookId, NodeId, Ui,
    input::{ElementState, Key, MouseButton, MouseKind, NamedKey},
    layout::{Axis, StackLayout},
    raw_elements::frame::Frame,
    states::{SharedState, StateId},
    utils::{Color, Icon, Size, Vec2},
    widgets::{
        DropdownHandle, Panel, ScrollAreaHandle, Slider, SliderHandle, SliderStyle, Text,
        TooltipHandle,
    },
};
use zanui::backend::{
    chapters::{ChapterDiscovery, ChapterManga},
    local_manga::{LocalManga, SourceKind},
};

use super::{Context, Route, action, heading, i18n::tr, label, row};
use crate::yoru_frontend::controls::ButtonHandle;
pub(super) use online::provider_preferences;
use online::{Browse, Buffer, Choice, Release, Request};
use pages::{Mode, Source, View};
use recovery::Recovery;
use store::{Fit, Media, Preference, Preferences, ProgressFailures, Save};

/// How far the page must be dragged sideways to turn it.
const SWIPE: f32 = 60.0;
const STEP_WIDTH: f32 = 86.0;
const PAGE_WIDTH: f32 = 120.0;
const CLEAR: Color = Color::TRANSPARENT;
/// How long the cursor rests before the fullscreen controls hide.
const IDLE_HIDE: Duration = Duration::from_secs(3);

pub(super) fn mount(ui: &mut Ui, cx: &Context, parent: NodeId, route: &Route) -> Option<StateId> {
    let (id, manual, online) = match route {
        Route::Reader(id) => (*id, false, false),
        Route::OnlineReader(id) => (*id, false, true),
        Route::ManualReader(id) => (*id, true, false),
        _ => return None,
    };
    let mut state = None;
    ui.child_of(parent, |ui| match Media::new(id, manual) {
        Ok(media) => state = Some(Reader::mount(ui, cx, media, id, online)),
        Err(error) => {
            heading(ui, tr("read_manga"));
            label(ui, &error);
            let cx = cx.clone();
            action(ui, tr("back"), 72.0, move |ui| cx.back(ui));
        }
    });
    state
}

/// A row that is as wide as its content, for panels that size themselves.
fn auto_row(ui: &mut Ui, f: impl FnOnce(&mut Ui)) {
    ui.stack(
        StackLayout::horizontal(Size::Auto, Size::Auto)
            .gap(8.0)
            .align(yoru::layout::Align::Center),
        f,
    );
}

fn toolbar(ui: &mut Ui, content: impl FnOnce(&mut Ui)) -> NodeId {
    Panel::new(Size::Fill, Size::Auto, theme::surface())
        .radius(theme::radius(12))
        .border(1.0, theme::border())
        .build(ui, |ui| {
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto)
                    .padding(10.0)
                    .gap(6.0),
                content,
            );
        })
}

#[derive(Clone)]
struct Reader(SharedState<State>);

struct State {
    cx: Context,
    media: Media,
    id: u32,
    start_online: bool,
    nodes: Option<Nodes>,
    view: Option<View>,
    manga: Option<ChapterManga>,
    preferences: Preferences,
    source_panel: bool,
    browse: Option<Browse>,
    provider_failure: Option<(Request, String)>,
    query: String,
    confirmation: Option<LinkEdit>,
    discovery: Option<Arc<ChapterDiscovery>>,
    discovery_conflicts: Arc<[String]>,
    link_number: String,
    active: Option<Active>,
    page: usize,
    jump: Option<usize>,
    failed: BTreeMap<usize, String>,
    flight: Option<Flight>,
    buffer: Buffer,
    serial: u64,
    marked: Option<usize>,
    activity: Option<progress::Activity>,
    work: bool,
    note: String,
    settings_read_error: Option<String>,
    recovery: Recovery,
    progress_failures: ProgressFailures,
    status: String,
    text_key: String,
    placeholder_state: u8,
    slider_key: (usize, usize),
    window: Vec2,
    placed: Vec2,
    fullscreen_controls: bool,
    /// The fullscreen overlay is hidden because the cursor has been resting.
    idle: bool,
    idle_timer: bool,
    moved: Instant,
    cursor: Vec2,
    /// The reading direction the button hints were last written for.
    hint_rtl: Option<bool>,
    swipe: Option<Swipe>,
    selector: Selector,
    options: Option<ScrollAreaHandle>,
    slider_hold: Option<std::time::Instant>,
    /// While Space or ↓ is held: when the last scroll step ran.
    autoscroll: Option<std::time::Instant>,
    transients: Rc<RefCell<Transients>>,
}

/// One destination in the chapter selector.
#[derive(Clone)]
enum Pick {
    Local(u32),
    Remote(Request),
}

/// The caption on the chapter buttons (windowed and fullscreen).
#[derive(Default)]
struct Selector {
    label: String,
}

struct Notes {
    status: NodeId,
    retry_progress: NodeId,
    retry_preferences: NodeId,
}

struct Placeholder {
    frame: NodeId,
    heading: NodeId,
    detail: NodeId,
    retry: NodeId,
}

#[derive(Default)]
struct Transients {
    sources: Option<DropdownHandle>,
    fullscreen: Option<bool>,
}

struct Nodes {
    root: NodeId,
    stack: NodeId,
    title: NodeId,
    header: NodeId,
    reading: NodeId,
    panel: NodeId,
    notes: Notes,
    fs_notes: Notes,
    placeholder: Placeholder,
    selectors: [ButtonHandle; 2],
    page_slider: SliderHandle,
    page_total: NodeId,
    page_buttons: [ButtonHandle; 2],
    /// The open chapter, in the fullscreen panel.
    position: NodeId,
    /// The fullscreen page counter at the bottom, which never hides.
    page_badge: NodeId,
    page_readout: NodeId,
    fs_panel: NodeId,
    fs_body: NodeId,
    fs_toggle: ButtonHandle,
    side: [NodeId; 2],
    steps: [NodeId; 2],
    direction_hints: Vec<DirectionHint>,
}

/// A mouse press on a manga page that may turn it.
struct Swipe {
    start: Vec2,
    /// Whether the page was already panned as far as it goes to each side.
    at_left: bool,
    at_right: bool,
}

/// The hint of a left or right button, whose meaning follows the reading direction.
struct DirectionHint {
    tooltip: TooltipHandle,
    right: bool,
    chapter: bool,
}

struct Flight {
    serial: u64,
    page: usize,
    _cancel: watch::Sender<()>,
}

#[derive(Clone)]
enum Active {
    Local { chapter: u32, source: LocalManga },
    Online(Release),
}

impl Active {
    fn count(&self) -> usize {
        match self {
            Self::Local { source, .. } => source.page_count,
            Self::Online(release) => release.pages.len(),
        }
    }

    fn source(&self) -> Source {
        match self {
            Self::Local { source, .. } => Source::Local(source.clone()),
            Self::Online(release) => Source::Remote(release.pages.clone()),
        }
    }

    fn title(&self) -> String {
        match self {
            Self::Local { chapter, .. } => {
                tr("rd_chapter_n").replace("{chapter}", &chapter.to_string())
            }
            Self::Online(release) => release.label.clone(),
        }
    }
}

#[derive(Clone)]
struct LinkEdit {
    chapter: u32,
    expected: Option<LocalManga>,
    selected: Option<(SourceKind, PathBuf)>,
}

impl Reader {
    fn mount(ui: &mut Ui, cx: &Context, media: Media, id: u32, online: bool) -> StateId {
        let reader = Self(ui.add_state(State {
            cx: cx.clone(),
            media,
            id,
            start_online: online,
            nodes: None,
            view: None,
            manga: None,
            preferences: Preferences::default(),
            source_panel: false,
            browse: None,
            provider_failure: None,
            query: String::new(),
            confirmation: None,
            discovery: None,
            discovery_conflicts: Arc::default(),
            link_number: "1".into(),
            active: None,
            page: 0,
            jump: None,
            failed: BTreeMap::new(),
            flight: None,
            buffer: Buffer::default(),
            serial: 0,
            marked: None,
            activity: None,
            work: false,
            note: String::new(),
            settings_read_error: None,
            recovery: Recovery::default(),
            progress_failures: ProgressFailures::default(),
            status: String::new(),
            text_key: String::new(),
            placeholder_state: u8::MAX,
            slider_key: (usize::MAX, 0),
            window: Vec2::ZERO,
            placed: Vec2::ZERO,
            fullscreen_controls: true,
            idle: false,
            idle_timer: false,
            moved: Instant::now(),
            cursor: Vec2::ZERO,
            hint_rtl: None,
            swipe: None,
            selector: Selector::default(),
            options: None,
            slider_hold: None,
            autoscroll: None,
            transients: Rc::new(RefCell::new(Transients::default())),
        }));
        let root = ui.frame(Frame::new(Size::Fill, Size::Fill, CLEAR));
        let (mut title, mut stack) = (root, root);
        let (mut header, mut reading, mut panel) = (root, root, root);
        let mut notes = None;
        let mut fs_notes = None;
        let mut placeholder = None;
        let mut selectors = None;
        let mut page = None;
        let (mut fs_panel, mut fs_body) = (root, root);
        let mut fs_toggle = None;
        let (mut side, mut steps) = ([root; 2], [root; 2]);
        let mut view = None;
        let mut page_button = None;
        let mut fs_page = None;
        let hints = RefCell::new(Vec::new());
        let hint = |tooltip, right, chapter| {
            hints.borrow_mut().push(DirectionHint {
                tooltip,
                right,
                chapter,
            })
        };
        ui.child_of(root, |ui| {
            stack = ui.stack(
                StackLayout::vertical(Size::Fill, Size::Fill)
                    .padding(12.0)
                    .gap(8.0),
                |ui| {
                    header = toolbar(ui, |ui| {
                        ui.stack(
                            StackLayout::horizontal(Size::Fill, Size::Auto)
                                .gap(8.0)
                                .align(yoru::layout::Align::Center),
                            |ui| {
                                reader.button(ui, tr("back"), 74.0, Self::back);
                                title = theme::text(tr("read_manga"))
                                    .bold()
                                    .font_size(20.0)
                                    .width(Size::Fill)
                                    .wrap(yoru::utils::Wrap::None)
                                    .ellipsis()
                                    .build(ui);
                                let _ = reader.hinted(
                                    ui,
                                    tr("fullscreen"),
                                    116.0,
                                    tr("expand_reader_to_the_available_viewport"),
                                    Self::toggle_fullscreen,
                                );
                                reader.options_button(ui);
                                reader.button(ui, tr("source"), 92.0, Self::toggle_sources);
                            },
                        );
                    });
                    notes = Some(reader.notes(ui));
                    panel = ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Auto)
                            .gap(7.0)
                            .visible(false),
                        |_| {},
                    );
                    let mut windowed = None;
                    let mut slider = None;
                    let mut total = root;
                    reading = toolbar(ui, |ui| {
                        theme::text(tr("reading"))
                            .font_size(10.0)
                            .color(theme::accent())
                            .selectable(false)
                            .build(ui);
                        // Chapter navigation, as in egui's Reading panel.
                        row(ui, |ui| {
                            hint(reader.chapter_step_button(ui, false), false, true);
                            windowed = Some(reader.chapter_selector(ui));
                            hint(reader.chapter_step_button(ui, true), true, true);
                            if !online {
                                reader.button(
                                    ui,
                                    tr("remove_selected_chapter"),
                                    150.0,
                                    Self::remove_current,
                                );
                            }
                            reader.webtoon_button(ui);
                        });
                        row(ui, |ui| {
                            let left = reader
                                .hinted(ui, tr("page"), 72.0, "", |r, ui| r.step_toward(ui, false));
                            hint(left, false, false);
                            let r = reader.clone();
                            page_button = Some(
                                super::action_button(tr("reader_page_2"), 120.0)
                                    .on_click(move |ui| r.page_dialog(ui))
                                    .build(ui),
                            );
                            let right = reader.hinted(ui, tr("reader_page"), 72.0, "", |r, ui| {
                                r.step_toward(ui, true)
                            });
                            hint(right, true, false);
                            let (handle, label_node) = reader.page_slider(ui);
                            slider = Some(handle);
                            total = label_node;
                        });
                    });
                    page = Some((slider.expect("page slider"), total));
                    // The page area: the viewer plus a centred message over it.
                    let holder = ui.frame(Frame::new(Size::Fill, Size::Fill, CLEAR));
                    ui.child_of(holder, |ui| {
                        let mut frame = View::frame();
                        let r = reader.clone();
                        frame.set_on_key(move |ui, _, key| r.key(ui, key));
                        let r = reader.clone();
                        view = Some(View::mount(ui, frame.visible(false), move |ui, delta| {
                            if !ui.ctrl() || !delta.is_finite() || delta == 0.0 {
                                return false;
                            }
                            r.zoom(ui, (-delta * 0.004).clamp(-1.0, 1.0).exp());
                            true
                        }));
                        crate::yoru_frontend::drag_scroll::vertical(
                            view.as_ref().expect("view").viewport,
                        );
                        placeholder = Some(reader.placeholder(ui));
                    });
                    selectors = Some(windowed.expect("windowed selector"));
                },
            );
            // Fullscreen: floating controls over a full-bleed page, as in egui.
            let mut fs_selector = None;
            let mut position = root;
            // A Panel sizes itself around its content, as the windowed toolbars do.
            fs_panel = Panel::new(Size::Auto, Size::Auto, theme::alpha(theme::surface(), 235))
                .radius(theme::radius(12))
                .border(1.0, theme::border())
                .build(ui, |ui| {
                    ui.stack(
                        StackLayout::vertical(Size::Auto, Size::Auto)
                            .padding(10.0)
                            .gap(6.0),
                        |ui| {
                            auto_row(ui, |ui| {
                                let toggle = super::action_button(tr("hide_controls"), 134.0)
                                    .on_click({
                                        let r = reader.clone();
                                        move |ui| r.toggle_controls(ui)
                                    })
                                    .build(ui);
                                theme::tooltip(tr("hide_the_toolbar_to_see_the_artwork"))
                                    .attach(ui, toggle.root);
                                fs_toggle = Some(toggle);
                                let _ = reader.hinted(
                                    ui,
                                    tr("exit_fullscreen"),
                                    134.0,
                                    tr("escape_exits_fullscreen"),
                                    Self::restore_fullscreen,
                                );
                                reader.options_button(ui);
                            });
                            fs_body = ui.stack(
                                StackLayout::vertical(Size::Auto, Size::Auto).gap(6.0),
                                |ui| {
                                    auto_row(ui, |ui| {
                                        position = theme::text(tr("no_chapter_selected"))
                                            .width(Size::Auto)
                                            .bold()
                                            .font_size(13.0)
                                            .selectable(false)
                                            .build(ui);
                                        fs_selector = Some(reader.chapter_selector(ui));
                                        let r = reader.clone();
                                        fs_page = Some(
                                            super::action_button(tr("reader_page_2"), 120.0)
                                                .on_click(move |ui| r.page_dialog(ui))
                                                .build(ui),
                                        );
                                    });
                                },
                            );
                            fs_notes = Some(reader.notes(ui));
                        },
                    );
                });
            if let Some(mut panel) = ui.frame_mut(fs_panel) {
                panel.geometry.offset = Vec2::new(12.0, 12.0);
                panel.geometry.layer = 4;
                panel.visible = false;
            }
            let glass = |ui: &mut Ui, icon: Icon, right: bool| {
                let mut frame = Frame::new(Size::Px(32.0), Size::Px(44.0), CLEAR);
                frame.geometry.layer = 3;
                frame.visible = false;
                let node = ui.frame(frame);
                ui.child_of(node, |ui| {
                    let r = reader.clone();
                    let button = crate::yoru_frontend::controls::Button::new("", 32.0, 44.0)
                        .icon(icon)
                        .style(theme::glass_button())
                        .on_click(move |ui| r.step_toward(ui, right))
                        .build(ui);
                    hint(theme::tooltip("").attach(ui, button.root), right, false);
                });
                node
            };
            side = [
                glass(ui, Icon::ChevronLeft, false),
                glass(ui, Icon::ChevronRight, true),
            ];
            let step = |ui: &mut Ui, right: bool| {
                let mut frame = Frame::new(Size::Auto, Size::Auto, CLEAR);
                frame.geometry.layer = 3;
                frame.visible = false;
                let node = ui.frame(frame);
                ui.child_of(node, |ui| {
                    hint(reader.chapter_step_button(ui, right), right, true)
                });
                node
            };
            steps = [step(ui, false), step(ui, true)];
            // White text with a black outline, so it reads over pages and the backdrop
            // alike. Nested frames stack upwards and the page image sits several deep,
            // hence the high layer.
            let mut badge = Frame::new(Size::Px(PAGE_WIDTH), Size::Px(24.0), CLEAR);
            badge.geometry.layer = 8;
            badge.visible = false;
            let page_badge = ui.frame(badge);
            let mut page_readout = page_badge;
            ui.child_of(page_badge, |ui| {
                ui.stack(
                    StackLayout::horizontal(Size::Fill, Size::Fill)
                        .align(yoru::layout::Align::Center)
                        .justify(yoru::layout::Justify::Center),
                    |ui| {
                        page_readout = theme::text("")
                            .width(Size::Auto)
                            .color(Color::rgba(255, 255, 255, 255))
                            .outline(1.0, Color::rgba(0, 0, 0, 255))
                            .bold()
                            .font_size(15.0)
                            .selectable(false)
                            .build(ui);
                    },
                );
            });
            let selector_pair = selectors.take().expect("selector");
            let fs_selector = fs_selector.expect("fullscreen selector");
            let (slider, total) = page.take().expect("page controls");
            let mut s = reader.0.borrow_mut();
            s.nodes = Some(Nodes {
                root,
                stack,
                title,
                header,
                reading,
                panel,
                notes: notes.take().expect("notes"),
                fs_notes: fs_notes.take().expect("fullscreen notes"),
                placeholder: placeholder.take().expect("placeholder"),
                selectors: [selector_pair, fs_selector],
                page_slider: slider,
                page_total: total,
                page_buttons: [
                    page_button.take().expect("page button"),
                    fs_page.take().expect("fullscreen page button"),
                ],
                position,
                page_badge,
                page_readout,
                fs_panel,
                fs_body,
                fs_toggle: fs_toggle.expect("fullscreen toggle"),
                side,
                steps,
                direction_hints: hints.take(),
            });
            s.view = view.take();
        });
        let r = reader.clone();
        ui.on_update(root, move |ui, _| r.tick(ui));
        // Esc works wherever focus is: it leaves fullscreen first, then closes the reader,
        // as in egui. An open dialog or menu gets the key first.
        let state_id = reader.0.id;
        let handle = Rc::new(Cell::new(None));
        let remove = handle.clone();
        handle.set(Some(ui.on_keyboard_event(move |ui, event| {
            let Some(state) = ui.shared_state::<State>(state_id) else {
                if let Some(id) = remove.take() {
                    ui.remove_event(id);
                }
                return;
            };
            if ui.root_of(root).is_none() {
                if let Some(id) = remove.take() {
                    ui.remove_event(id);
                }
                return;
            }
            let reader = Self(state);
            if matches!(
                event.logical_key,
                Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight)
            ) {
                reader.arrow(ui, event);
                return;
            }
            if matches!(&event.logical_key, Key::Character(text) if text.as_str() == " ") {
                reader.space(ui, event);
                return;
            }
            if event.logical_key == Key::Named(NamedKey::ArrowDown) {
                // Holding ↓ scrolls continuously.
                if event.state == ElementState::Released {
                    reader.0.borrow_mut().autoscroll = None;
                } else if !event.repeat
                    && !ui.shortcut()
                    && !reader.0.borrow().cx.modals.is_open()
                    && ui.focused().is_none_or(|node| {
                        reader
                            .0
                            .borrow()
                            .view
                            .as_ref()
                            .is_some_and(|v| v.viewport == node)
                            || ui.text_mut(node).is_none()
                    })
                {
                    reader.0.borrow_mut().autoscroll = Some(std::time::Instant::now());
                    reader.0.borrow().cx.waker.request_redraw();
                }
                return;
            }
            if event.state != ElementState::Pressed
                || event.repeat
                || event.logical_key != Key::Named(NamedKey::Escape)
            {
                return;
            }
            if reader.0.borrow().cx.modals.is_open() {
                return;
            }
            if reader.0.borrow().transients.borrow().fullscreen.is_some() {
                reader.restore_fullscreen(ui);
            } else {
                reader.back(ui);
            }
        })));
        // Moving or clicking the mouse brings the fullscreen controls back.
        let handle = Rc::new(Cell::new(None));
        let remove = handle.clone();
        handle.set(Some(ui.on_mouse_event(move |ui, event| {
            let Some(state) = ui
                .shared_state::<State>(state_id)
                .filter(|_| ui.root_of(root).is_some())
            else {
                if let Some(id) = remove.take() {
                    ui.remove_event(id);
                }
                return;
            };
            let used = match event.kind {
                MouseKind::Move => {
                    let mut s = state.borrow_mut();
                    std::mem::replace(&mut s.cursor, event.cursor) != event.cursor
                }
                MouseKind::Press(_) => true,
                _ => false,
            };
            let reader = Self(state);
            if used {
                reader.wake(ui);
            }
            match event.kind {
                MouseKind::Press(MouseButton::Left) => reader.swipe_start(ui, event.cursor),
                MouseKind::Release(MouseButton::Left) => reader.swipe_end(ui, event.cursor),
                _ => {}
            }
        })));
        // Dropdown overlays and fullscreen belong to the window rather than the
        // subtree. Dispose of them even when the shell navigates away directly.
        let transients = reader.0.borrow().transients.clone();
        let handle = Rc::new(Cell::<Option<HookId>>::new(None));
        let hook_id = handle.clone();
        let hook = ui.add_on_draw(move |ui| {
            if ui.root_of(root).is_some() {
                return;
            }
            let mut transients = transients.borrow_mut();
            for dropdown in [transients.sources.take()].into_iter().flatten() {
                dropdown.close(ui);
            }
            if let Some(previous) = transients.fullscreen.take() {
                ui.set_fullscreen(previous);
            }
            if let Some(id) = hook_id.take() {
                ui.remove_on_draw(id);
            }
        });
        handle.set(Some(hook));
        reader.open(ui);
        state_id
    }

    fn button(&self, ui: &mut Ui, title: &str, width: f32, f: impl Fn(&Self, &mut Ui) + 'static) {
        let r = self.clone();
        // Never clip a caption, whatever language it is in.
        let fitted = ui
            .text_width(title, 13.0, yoru::utils::Font::Default)
            .map_or(width, |text| width.max(text.ceil() + 30.0));
        action(ui, title, fitted, move |ui| f(&r, ui));
    }

    /// A status block: the note line plus retry/discard rows for failed saves.
    fn notes(&self, ui: &mut Ui) -> Notes {
        let status = theme::text("")
            .font_size(13.0)
            .color(theme::muted())
            .width(Size::Fill)
            .height(Size::Auto)
            .visible(false)
            .build(ui);
        let retry_progress = ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .gap(8.0)
                .visible(false),
            |ui| {
                self.button(ui, tr("retry_saving_progress"), 162.0, |r, ui| {
                    r.retry_saves(ui, true)
                });
                self.hinted(
                    ui,
                    tr("discard_unsaved_progress"),
                    190.0,
                    tr("the_listed_reading_positions_will_be_lost"),
                    |r, ui| r.discard_saves(ui, true),
                );
            },
        );
        let retry_preferences = ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .gap(8.0)
                .visible(false),
            |ui| {
                self.button(ui, tr("retry_saving_reader_settings"), 208.0, |r, ui| {
                    r.retry_saves(ui, false)
                });
                self.button(ui, tr("rd_discard_settings"), 190.0, |r, ui| {
                    r.discard_saves(ui, false)
                });
            },
        );
        Notes {
            status,
            retry_progress,
            retry_preferences,
        }
    }

    /// The centred message shown instead of a page: loading, no chapter, or a failed page.
    fn placeholder(&self, ui: &mut Ui) -> Placeholder {
        let mut frame = Frame::new(Size::Fill, Size::Fill, CLEAR);
        frame.geometry.layer = 2;
        let frame = ui.frame(frame);
        let (mut heading, mut detail, mut retry) = (frame, frame, frame);
        ui.child_of(frame, |ui| {
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Fill)
                    .align(yoru::layout::Align::Center)
                    .gap(8.0)
                    .padding(yoru::layout::Padding::symmetric(16.0, 24.0)),
                |ui| {
                    heading = theme::text("")
                        .bold()
                        .font_size(18.0)
                        .selectable(false)
                        .build(ui);
                    detail = theme::text("")
                        .font_size(13.0)
                        .color(theme::muted())
                        .selectable(false)
                        .build(ui);
                    retry = ui.stack(
                        StackLayout::horizontal(Size::Auto, Size::Auto).visible(false),
                        |ui| self.button(ui, tr("retry_page"), 100.0, Self::retry),
                    );
                },
            );
        });
        Placeholder {
            frame,
            heading,
            detail,
            retry,
        }
    }

    /// The left or right chapter button; right-to-left reading swaps what they open.
    fn chapter_step_button(&self, ui: &mut Ui, right: bool) -> TooltipHandle {
        let title = tr(if right {
            "reader_chapter_2"
        } else {
            "reader_chapter"
        });
        self.hinted(ui, title, STEP_WIDTH, "", move |r, ui| {
            let forward = r.forward(right);
            r.step_chapter(ui, forward, false)
        })
    }

    /// Whether the right (or left) side leads onwards in the reading direction.
    fn forward(&self, right: bool) -> bool {
        right != self.0.borrow().preferences.rtl
    }

    /// Turns one page towards the left or right side.
    fn step_toward(&self, ui: &mut Ui, right: bool) {
        let forward = self.forward(right);
        self.step(ui, forward);
    }

    /// Left and right arrows turn pages, and with Shift change chapter. In webtoon
    /// mode plain arrows never leave the chapter.
    fn arrow(&self, ui: &mut Ui, event: &yoru::input::KeyEvent) {
        if event.state != ElementState::Pressed || ui.shortcut() {
            return;
        }
        let webtoon = {
            let s = self.0.borrow();
            if s.cx.modals.is_open() || s.source_panel || s.active.is_none() {
                return;
            }
            s.preferences.webtoon_manga.contains(&s.media.key)
        };
        let right = event.logical_key == Key::Named(NamedKey::ArrowRight);
        let forward = self.forward(right);
        if ui.shift() {
            // A held key must not race through chapters.
            if !event.repeat {
                self.step_chapter(ui, forward, false);
            }
            return;
        }
        if webtoon {
            let s = self.0.borrow();
            let count = s.active.as_ref().map_or(0, Active::count);
            let inside = if forward {
                s.page + 1 < count
            } else {
                s.page > 0
            };
            if !inside {
                return;
            }
        }
        self.step(ui, forward);
    }

    /// Space moves on: the next page, or in webtoon mode the next screenful, and
    /// the next chapter once there is nothing left.
    fn space(&self, ui: &mut Ui, event: &yoru::input::KeyEvent) {
        if event.state != ElementState::Pressed || ui.shortcut() {
            return;
        }
        let webtoon = {
            let s = self.0.borrow();
            if s.cx.modals.is_open() || s.source_panel || s.active.is_none() {
                return;
            }
            s.preferences.webtoon_manga.contains(&s.media.key)
        };
        if !webtoon {
            self.step(ui, true);
            return;
        }
        let moved = self.0.borrow().view.as_ref().unwrap().scroll_by(ui, 0.9);
        if moved {
            self.tick(ui);
        } else if !event.repeat {
            self.step_chapter(ui, true, false);
        }
    }

    fn swipe_start(&self, ui: &mut Ui, cursor: Vec2) {
        let mut s = self.0.borrow_mut();
        s.swipe = None;
        if s.cx.modals.is_open()
            || s.source_panel
            || s.active.is_none()
            || s.preferences.webtoon_manga.contains(&s.media.key)
        {
            return;
        }
        let n = s.nodes.as_ref().unwrap();
        // The floating controls sit on top of the page.
        let covered = [n.fs_panel, n.side[0], n.side[1], n.steps[0], n.steps[1]]
            .into_iter()
            .any(|id| {
                ui.frame_mut(id)
                    .is_some_and(|f| f.visible && f.geometry.area().contains(cursor))
            });
        if covered {
            return;
        }
        let viewport = s.view.as_ref().unwrap().viewport;
        let scroll = ui.scroll_of(viewport).unwrap_or(Vec2::ZERO).x();
        let Some(frame) = ui.frame_mut(viewport) else {
            return;
        };
        let g = frame.geometry;
        // Dragging the scroll bar pans; it is not a swipe.
        let on_bar = g.thumb(Axis::Horizontal).is_some_and(|thumb| {
            cursor.y() >= thumb.pos.y() - 4.0 && cursor.y() <= thumb.end().y() + 4.0
        });
        if frame.visible && g.area().contains(cursor) && !on_bar {
            s.swipe = Some(Swipe {
                start: cursor,
                at_left: scroll <= 1.0,
                at_right: scroll >= g.content.x() - g.size.x() - 1.0,
            });
        }
    }

    /// Dragging a page aside turns it, pulling the next one in from the side the
    /// reading direction puts it on.
    fn swipe_end(&self, ui: &mut Ui, cursor: Vec2) {
        let Some(swipe) = self.0.borrow_mut().swipe.take() else {
            return;
        };
        let delta = cursor - swipe.start;
        if delta.x().abs() < SWIPE || delta.x().abs() < delta.y().abs() * 1.5 {
            return;
        }
        // Dragging leftwards brings in what is on the right.
        let right = delta.x() < 0.0;
        if if right { swipe.at_right } else { swipe.at_left } {
            self.step_toward(ui, right);
        }
    }

    /// Shows the fullscreen controls and restarts their idle countdown.
    fn wake(&self, ui: &mut Ui) {
        let was_idle = {
            let mut s = self.0.borrow_mut();
            s.moved = Instant::now();
            std::mem::take(&mut s.idle)
        };
        if was_idle {
            self.apply_overlays(ui);
        }
        self.arm_idle(ui, IDLE_HIDE);
    }

    fn arm_idle(&self, ui: &mut Ui, delay: Duration) {
        let root = {
            let mut s = self.0.borrow_mut();
            if s.idle_timer || s.transients.borrow().fullscreen.is_none() {
                return;
            }
            s.idle_timer = true;
            s.nodes.as_ref().unwrap().root
        };
        let state_id = self.0.id;
        ui.after(root, delay, move |ui, _| {
            if let Some(state) = ui.shared_state::<State>(state_id) {
                Self(state).idle_check(ui);
            }
        });
    }

    fn idle_check(&self, ui: &mut Ui) {
        let (rested, cursor, modal, controls) = {
            let mut s = self.0.borrow_mut();
            s.idle_timer = false;
            if s.transients.borrow().fullscreen.is_none() {
                return;
            }
            let n = s.nodes.as_ref().unwrap();
            (
                s.moved.elapsed(),
                s.cursor,
                s.cx.modals.is_open(),
                [n.fs_panel, n.side[0], n.side[1], n.steps[0], n.steps[1]],
            )
        };
        if rested < IDLE_HIDE {
            self.arm_idle(ui, IDLE_HIDE - rested);
            return;
        }
        // Keep them while a menu is open or the cursor rests on one of them.
        let busy = modal
            || controls.into_iter().any(|id| {
                ui.frame_mut(id)
                    .is_some_and(|f| f.visible && f.geometry.area().contains(cursor))
            });
        if busy {
            self.arm_idle(ui, IDLE_HIDE);
            return;
        }
        self.0.borrow_mut().idle = true;
        self.apply_overlays(ui);
    }

    /// Shows or hides the floating fullscreen controls.
    fn apply_overlays(&self, ui: &mut Ui) {
        let s = self.0.borrow();
        let shown = s.transients.borrow().fullscreen.is_some() && !s.idle;
        let webtoon = s.preferences.webtoon_manga.contains(&s.media.key);
        let n = s.nodes.as_ref().unwrap();
        for (id, visible) in [
            (n.fs_panel, shown),
            (n.side[0], shown && !webtoon),
            (n.side[1], shown && !webtoon),
            (n.steps[0], shown),
            (n.steps[1], shown),
        ] {
            if let Some(mut frame) = ui.frame_mut(id)
                && frame.visible != visible
            {
                frame.visible = visible;
            }
        }
    }

    /// The chapter button: shows the open chapter, and opens the chapter list.
    fn chapter_selector(&self, ui: &mut Ui) -> ButtonHandle {
        let reader = self.clone();
        super::action_button(tr("select_chapter"), 190.0)
            .on_click(move |ui| reader.chapter_dialog(ui))
            .build(ui)
    }

    /// Keeps the chapter buttons' captions on the open chapter.
    fn refresh_selector(&self, ui: &mut Ui) {
        let mut s = self.0.borrow_mut();
        let label = match &s.active {
            Some(Active::Local { chapter, .. }) => {
                tr("rd_chapter_n").replace("{chapter}", &chapter.to_string())
            }
            Some(active @ Active::Online(_)) => active.title(),
            None => tr("select_chapter").to_owned(),
        };
        if label != s.selector.label {
            for button in s.nodes.as_ref().unwrap().selectors {
                button.set_text(ui, &label);
            }
            s.selector.label = label;
        }
    }

    /// Every chapter with its destination, and the position of the open one.
    fn chapter_rows(&self) -> Vec<(String, Pick, bool)> {
        let s = self.0.borrow();
        let mut rows = Vec::new();
        match &s.active {
            Some(Active::Online(release)) => {
                if let Some(Browse::Chapters {
                    provider,
                    title,
                    chapters,
                }) = release.browse_back.as_deref()
                {
                    for chapter in chapters.iter() {
                        rows.push((
                            chapter.label.clone(),
                            Pick::Remote(Request::Resolve(
                                provider.clone(),
                                title.clone(),
                                chapters.clone(),
                                chapter.clone(),
                            )),
                            chapter.id == release.target.chapter_id,
                        ));
                    }
                }
            }
            active => {
                let current = match active {
                    Some(Active::Local { chapter, .. }) => Some(*chapter),
                    _ => None,
                };
                if let Some(manga) = &s.manga {
                    for (&n, entry) in &manga.chapters {
                        rows.push((
                            tr("rd_chapter_progress")
                                .replace("{n}", &n.to_string())
                                .replace("{page}", &(entry.page + 1).to_string())
                                .replace("{count}", &entry.page_count.to_string()),
                            Pick::Local(n),
                            current == Some(n),
                        ));
                    }
                }
            }
        }
        rows
    }

    fn open_pick(&self, ui: &mut Ui, pick: Pick) {
        match pick {
            Pick::Local(chapter) => self.local_chapter(ui, chapter, None),
            Pick::Remote(request) => {
                self.0.borrow_mut().source_panel = true;
                self.panel(ui);
                self.tick(ui);
                self.browse_task(ui, request);
            }
        }
    }

    /// The page list: a number box to jump straight to a page, then every page.
    fn page_dialog(&self, ui: &mut Ui) {
        let (count, current, host) = {
            let s = self.0.borrow();
            (
                s.active.as_ref().map_or(0, Active::count),
                s.page,
                s.cx.modals.clone(),
            )
        };
        if count == 0 {
            self.0.borrow_mut().note = tr("select_a_chapter_or_use_local_chapter").into();
            self.status(ui);
            return;
        }
        let dialog = host.show_wide(ui, tr("reader_page_2"), 420.0, 460.0);
        let reader = self.clone();
        dialog.body.add(ui, |ui| {
            let (r, input_host) = (reader.clone(), host.clone());
            theme::input(200.0)
                .placeholder(tr("reader_page_2"))
                .on_submit(move |ui, value| {
                    let page = value
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|p| p.checked_sub(1))
                        .filter(|&p| p < count);
                    if let Some(page) = page {
                        input_host.close(ui);
                        r.jump_to(ui, page);
                    }
                })
                .build(ui);
            for page in 0..count {
                let (reader, host) = (reader.clone(), host.clone());
                let caption = format!(
                    "{}{} {} / {count}",
                    if page == current { "▸ " } else { "" },
                    tr("reader_page_2"),
                    page + 1
                );
                super::action_button(&caption, 380.0)
                    .on_click(move |ui| {
                        host.close(ui);
                        reader.jump_to(ui, page);
                    })
                    .build(ui);
            }
        });
        ui.child_of(dialog.footer, |ui| {
            let host = host.clone();
            action(ui, tr("cancel"), 88.0, move |ui| host.close(ui));
        });
    }

    /// The chapter list: a number box to jump straight to a chapter, then every chapter.
    fn chapter_dialog(&self, ui: &mut Ui) {
        let rows = self.chapter_rows();
        let host = self.0.borrow().cx.modals.clone();
        if rows.is_empty() {
            self.0.borrow_mut().note = tr("select_a_chapter_or_use_local_chapter").into();
            self.status(ui);
            return;
        }
        let dialog = host.show_wide(ui, tr("select_chapter"), 420.0, 460.0);
        let reader = self.clone();
        let numbers: Rc<Vec<(u32, Pick)>> = Rc::new(
            rows.iter()
                .filter_map(|(_, pick, _)| match pick {
                    Pick::Local(n) => Some((*n, pick.clone())),
                    Pick::Remote(_) => None,
                })
                .collect(),
        );
        let positions: Rc<Vec<Pick>> =
            Rc::new(rows.iter().map(|(_, pick, _)| pick.clone()).collect());
        dialog.body.add(ui, |ui| {
            let (r, input_host, numbers, positions) = (
                reader.clone(),
                host.clone(),
                numbers.clone(),
                positions.clone(),
            );
            theme::input(200.0)
                .placeholder(tr("chapter"))
                .on_submit(move |ui, value| {
                    let Ok(number) = value.trim().parse::<u32>() else {
                        return;
                    };
                    // Local chapters are addressed by number, online ones by list position.
                    let pick = if numbers.is_empty() {
                        number
                            .checked_sub(1)
                            .and_then(|i| positions.get(i as usize))
                            .cloned()
                    } else {
                        numbers
                            .iter()
                            .find(|(n, _)| *n == number)
                            .map(|(_, p)| p.clone())
                    };
                    if let Some(pick) = pick {
                        input_host.close(ui);
                        r.open_pick(ui, pick);
                    }
                })
                .build(ui);
            for (caption, pick, current) in rows {
                let (reader, host) = (reader.clone(), host.clone());
                let caption = if current {
                    format!("▸ {caption}")
                } else {
                    caption
                };
                super::action_button(&caption, 380.0)
                    .on_click(move |ui| {
                        host.close(ui);
                        reader.open_pick(ui, pick.clone());
                    })
                    .build(ui);
            }
        });
        ui.child_of(dialog.footer, |ui| {
            let host = host.clone();
            action(ui, tr("cancel"), 88.0, move |ui| host.close(ui));
        });
    }

    /// The page slider with its "Page" caption and "N / total" readout.
    fn page_slider(&self, ui: &mut Ui) -> (SliderHandle, NodeId) {
        let reader = self.clone();
        let ticket = Rc::new(Cell::new(0u64));
        let slider = Slider::new(220.0)
            .style(SliderStyle {
                track: theme::border(),
                fill: theme::accent(),
                knob: theme::foreground(),
                ..SliderStyle::default()
            })
            .on_change(move |ui, fraction| {
                let count = reader.0.borrow().active.as_ref().map_or(0, Active::count);
                if count < 2 {
                    return;
                }
                let page = (fraction * (count - 1) as f32).round() as usize;
                reader.0.borrow_mut().slider_hold = Some(std::time::Instant::now());
                let id = ticket.get() + 1;
                ticket.set(id);
                let (reader, ticket) = (reader.clone(), ticket.clone());
                let anchor = reader.0.borrow().nodes.as_ref().unwrap().page_total;
                ui.after(
                    anchor,
                    std::time::Duration::from_millis(180),
                    move |ui, _| {
                        if ticket.get() == id {
                            reader.jump_to(ui, page);
                        }
                    },
                );
            })
            .build(ui);
        label(ui, tr("reader_page_2"));
        let total = theme::text("")
            .font_size(13.0)
            .color(theme::muted())
            .build(ui);
        (slider, total)
    }

    fn webtoon_button(&self, ui: &mut Ui) {
        let _ = self.hinted(
            ui,
            tr("webtoon"),
            96.0,
            tr("continuous_vertical_pages_within_the_current_chapter"),
            Self::toggle_webtoon,
        );
    }

    /// "Reading options": a popup anchored to its button, not a modal dialog.
    fn options_button(&self, ui: &mut Ui) {
        let r = self.clone();
        let button = super::action_button(tr("reading_options"), 150.0).build(ui);
        let root = button.root;
        button.set_on_click(ui, move |ui| {
            // In fullscreen the popup opens below the whole panel so it never covers its buttons.
            let target = {
                let s = r.0.borrow();
                if s.transients.borrow().fullscreen.is_some() {
                    s.nodes.as_ref().unwrap().fs_panel
                } else {
                    root
                }
            };
            let Some(anchor) = ui.frame_mut(target).map(|f| f.geometry.area()) else {
                return;
            };
            let host = r.0.borrow().cx.modals.clone();
            let height = if r.0.borrow().transients.borrow().fullscreen.is_some() {
                470.0
            } else {
                350.0
            };
            let dialog = host.menu(ui, anchor, Vec2::new(300.0, height));
            r.0.borrow_mut().options = Some(dialog.body);
            r.options_body(ui);
        });
    }

    fn options_body(&self, ui: &mut Ui) {
        // Everything sits on one 268 px column, so edges line up.
        const COLUMN: f32 = 268.0;
        let Some(body) = self.0.borrow().options else {
            return;
        };
        let (rtl, fit, zoom, online, fullscreen, webtoon) = {
            let s = self.0.borrow();
            (
                s.preferences.rtl,
                s.preferences.fit,
                s.preferences.zoom,
                matches!(s.active, Some(Active::Online(_))),
                s.transients.borrow().fullscreen.is_some(),
                s.preferences.webtoon_manga.contains(&s.media.key),
            )
        };
        body.clear(ui);
        let reader = self.clone();
        let divider = |ui: &mut Ui| {
            ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));
        };
        let checkbox =
            |ui: &mut Ui, caption: &str, hint: &str, on: bool, f: Box<dyn FnMut(&mut Ui, bool)>| {
                let check = theme::checkbox(caption, COLUMN)
                    .checked(on)
                    .on_change(f)
                    .build(ui);
                theme::tooltip(hint).attach(ui, check.root);
            };
        body.add(ui, |ui| {
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto)
                    .padding(12.0)
                    .gap(10.0),
                |ui| {
                    if fullscreen {
                        let r = reader.clone();
                        super::action_button(tr("close_reader"), COLUMN)
                            .on_click(move |ui| {
                                r.0.borrow().cx.modals.close(ui);
                                r.back(ui);
                            })
                            .build(ui);
                        divider(ui);
                        // Webtoon lives here in fullscreen instead of in the panel.
                        let r = reader.clone();
                        checkbox(
                            ui,
                            tr("webtoon"),
                            tr("continuous_vertical_pages_within_the_current_chapter"),
                            webtoon,
                            Box::new(move |ui, _| r.toggle_webtoon(ui)),
                        );
                        if online {
                            checkbox(
                                ui,
                                tr("online_reader_download_ahead"),
                                tr("online_reader_download_ahead_hint"),
                                provider_preferences::download_ahead(),
                                Box::new({
                                    let r = reader.clone();
                                    move |ui, enabled| {
                                        provider_preferences::set_download_ahead(enabled);
                                        r.tick(ui);
                                    }
                                }),
                            );
                        }
                    }
                    let r = reader.clone();
                    checkbox(
                        ui,
                        tr("right_to_left"),
                        tr("reader_direction_hint"),
                        rtl,
                        Box::new(move |ui, enabled| r.set_rtl(ui, enabled)),
                    );
                    divider(ui);
                    // Three equal buttons: 3 × 84 + 2 × 8 = 268.
                    ui.stack(
                        StackLayout::horizontal(Size::Fill, Size::Auto).gap(8.0),
                        |ui| {
                            for (value, caption) in [
                                (Fit::Width, tr("fit_width")),
                                (Fit::Page, tr("fit_page")),
                                (Fit::Zoom, tr("zoom")),
                            ] {
                                let r = reader.clone();
                                let button = if fit == value {
                                    crate::yoru_frontend::modal::primary(caption, 84.0)
                                } else {
                                    super::action_button(caption, 84.0)
                                };
                                button
                                    .on_click(move |ui| {
                                        r.fit(ui, value);
                                        r.options_body(ui);
                                    })
                                    .build(ui);
                            }
                        },
                    );
                    if fit == Fit::Zoom {
                        let r = reader.clone();
                        let ticket = Rc::new(Cell::new(0u64));
                        ui.stack(
                            StackLayout::horizontal(Size::Fill, Size::Auto)
                                .gap(10.0)
                                .align(yoru::layout::Align::Center),
                            |ui| {
                                let readout = theme::text(&format!("{zoom:.2}×"))
                                    .font_size(13.0)
                                    .width(Size::Px(44.0))
                                    .selectable(false)
                                    .build(ui);
                                Slider::new(COLUMN - 54.0)
                                    .value((zoom.clamp(0.1, 4.0) - 0.1) / 3.9)
                                    .style(SliderStyle {
                                        track: theme::border(),
                                        fill: theme::accent(),
                                        knob: theme::foreground(),
                                        ..SliderStyle::default()
                                    })
                                    .on_change(move |ui, fraction| {
                                        let value = 0.1 + fraction * 3.9;
                                        Text::set_text(ui, readout, &format!("{value:.2}×"));
                                        let id = ticket.get() + 1;
                                        ticket.set(id);
                                        let (r, ticket) = (r.clone(), ticket.clone());
                                        ui.after(
                                            readout,
                                            std::time::Duration::from_millis(250),
                                            move |ui, _| {
                                                if ticket.get() == id {
                                                    let current = r.0.borrow().preferences.zoom;
                                                    r.zoom(ui, value / current);
                                                }
                                            },
                                        );
                                    })
                                    .build(ui);
                            },
                        );
                    }
                    divider(ui);
                    for key in [
                        "reader_keys_hint",
                        "page_buttons_cross_chapters_chapter_buttons_resume",
                    ] {
                        theme::text(tr(key))
                            .font_size(12.0)
                            .color(theme::muted())
                            .width(Size::Px(COLUMN))
                            .height(Size::Auto)
                            .selectable(false)
                            .build(ui);
                    }
                },
            );
        });
    }

    fn toggle_controls(&self, ui: &mut Ui) {
        {
            let mut s = self.0.borrow_mut();
            s.fullscreen_controls = !s.fullscreen_controls;
        }
        self.apply_mode(ui);
    }

    /// Shows either the windowed toolbars or the fullscreen overlay.
    fn apply_mode(&self, ui: &mut Ui) {
        let s = self.0.borrow();
        let fullscreen = s.transients.borrow().fullscreen.is_some();
        let controls = s.fullscreen_controls;
        let shown = s.source_panel;
        let n = s.nodes.as_ref().unwrap();
        for (id, visible) in [
            (n.header, !fullscreen),
            (n.reading, !fullscreen),
            (n.fs_body, fullscreen && controls),
            (n.page_badge, fullscreen),
            (n.panel, shown && !fullscreen),
        ] {
            if let Some(mut frame) = ui.frame_mut(id) {
                frame.visible = visible;
            } else if let Some(mut stack) = ui.stack_mut(id) {
                stack.visible = visible;
            }
        }
        if let Some(mut stack) = ui.stack_mut(n.stack) {
            stack.padding = yoru::layout::Padding::all(if fullscreen { 0.0 } else { 12.0 });
        }
        n.fs_toggle.set_text(
            ui,
            if controls {
                tr("hide_controls")
            } else {
                tr("show_controls")
            },
        );
        let viewport = s.view.as_ref().unwrap().viewport;
        drop(s);
        super::motion::after_layout(ui, viewport, |ui, viewport| ui.repaint(viewport));
        self.apply_overlays(ui);
        self.wake(ui);
        self.focus_view(ui);
    }

    /// Like `button`, with the hover hint egui shows on the same control.
    fn hinted(
        &self,
        ui: &mut Ui,
        title: &str,
        width: f32,
        hint: &str,
        f: impl Fn(&Self, &mut Ui) + 'static,
    ) -> TooltipHandle {
        let r = self.clone();
        let fitted = ui
            .text_width(title, 13.0, yoru::utils::Font::Default)
            .map_or(width, |text| width.max(text.ceil() + 30.0));
        let button = super::action_button(title, fitted)
            .on_click(move |ui| f(&r, ui))
            .build(ui);
        theme::tooltip(hint).attach(ui, button.root)
    }

    fn task<T: Send + 'static>(
        &self,
        ui: &mut Ui,
        future: impl Future<Output = T> + Send + 'static,
        apply: impl FnOnce(&Self, &mut Ui, T) + 'static,
    ) {
        let (cx, scope) = {
            let s = self.0.borrow();
            (s.cx.clone(), s.nodes.as_ref().unwrap().root)
        };
        let state_id = self.0.id;
        cx.task(ui, scope, future, move |ui, result| {
            if let Some(r) = ui.shared_state::<State>(state_id)
                && ui.root_of(scope).is_some()
            {
                apply(&Self(r), ui, result);
            }
        });
    }

    fn work<T: Send + 'static>(
        &self,
        ui: &mut Ui,
        caption: &str,
        task: impl Future<Output = Result<T, String>> + Send + 'static,
        apply: impl FnOnce(&Self, &mut Ui, T) + 'static,
    ) {
        {
            let mut s = self.0.borrow_mut();
            if s.work {
                return;
            }
            s.work = true;
            s.note = caption.to_owned();
        }
        self.status(ui);
        self.task(ui, task, move |r, ui, result| {
            {
                let mut s = r.0.borrow_mut();
                s.work = false;
                s.note.clear();
            }
            match result {
                Ok(result) => apply(r, ui, result),
                Err(error) => r.0.borrow_mut().note = error,
            }
            r.status(ui);
        });
    }

    fn open(&self, ui: &mut Ui) {
        let (media, id, online) = {
            let s = self.0.borrow();
            (s.media, s.id, s.start_online)
        };
        self.work(
            ui,
            tr("waiting_to_open_this_title"),
            store::open(media, id),
            move |r, ui, (manga, preferences)| {
                let wanted = {
                    let mut s = r.0.borrow_mut();
                    match preferences {
                        Ok(preferences) => s.preferences = preferences,
                        Err(error) => {
                            s.settings_read_error = Some(
                                tr("rd_settings_load_failed")
                                    .replace("{error}", &error.to_string()),
                            )
                        }
                    }
                    s.query = manga.title.clone();
                    let nodes = s.nodes.as_ref().unwrap();
                    Text::set_text(ui, nodes.title, &manga.title);
                    s.preferences.last_chapters.get(&s.media.key).copied()
                };
                if online {
                    let mut s = r.0.borrow_mut();
                    let request = s
                        .preferences
                        .online_resume
                        .get(&media.key)
                        .cloned()
                        .map_or(Request::Providers, |saved| {
                            Request::Resume(saved, provider_preferences::all_ages_only())
                        });
                    s.manga = Some(manga);
                    s.source_panel = true;
                    drop(s);
                    r.browse_task(ui, request);
                } else {
                    r.set_local(ui, manga, wanted);
                }
            },
        );
    }

    fn set_local(&self, ui: &mut Ui, manga: ChapterManga, wanted: Option<u32>) {
        let chapter = wanted
            .filter(|chapter| manga.chapters.contains_key(chapter))
            .or_else(|| manga.chapters.keys().next().copied());
        self.0.borrow_mut().manga = Some(manga);
        if let Some(chapter) = chapter {
            self.local_chapter(ui, chapter, None);
        } else {
            self.set_active(ui, None, 0);
            self.0.borrow_mut().source_panel = true;
        }
        self.panel(ui);
    }

    fn local_chapter(&self, ui: &mut Ui, chapter: u32, page: Option<usize>) {
        let source = self
            .0
            .borrow()
            .manga
            .as_ref()
            .and_then(|m| m.chapters.get(&chapter))
            .cloned();
        if let Some(source) = source {
            let page = page.unwrap_or(source.page);
            self.0.borrow_mut().link_number = chapter.to_string();
            self.set_active(ui, Some(Active::Local { chapter, source }), page);
        }
    }

    fn set_active(&self, ui: &mut Ui, active: Option<Active>, page: usize) {
        {
            let mut s = self.0.borrow_mut();
            s.active = active;
            s.page = page;
            s.jump = Some(page);
            s.marked = None;
            s.activity = None;
            s.flight = None;
            s.buffer.reset();
            s.failed.clear();
            s.source_panel = false;
            s.confirmation = None;
            s.view.as_mut().unwrap().clear(ui);
        }
        self.panel(ui);
        self.apply_mode(ui);
        self.tick(ui);
        self.focus_view(ui);
    }

    fn focus_view(&self, ui: &mut Ui) {
        let s = self.0.borrow();
        if !s.source_panel && s.active.is_some() {
            ui.focus(s.view.as_ref().unwrap().viewport);
        }
    }

    /// One step of the held-key scroll: 600 px/s, like egui.
    fn autoscroll_step(&self, ui: &mut Ui) {
        let mut s = self.0.borrow_mut();
        let Some(last) = s.autoscroll else {
            return;
        };
        if s.source_panel || s.active.is_none() || s.cx.modals.is_open() {
            s.autoscroll = None;
            return;
        }
        let now = std::time::Instant::now();
        let step = 600.0 * now.duration_since(last).as_secs_f32().clamp(0.0, 0.05);
        s.autoscroll = Some(now);
        s.view.as_ref().unwrap().scroll_pixels(ui, step);
        s.cx.waker.request_redraw();
    }

    fn tick(&self, ui: &mut Ui) {
        self.autoscroll_step(ui);
        let save;
        let request;
        let activity;
        {
            let mut s = self.0.borrow_mut();
            let mut view = s.view.take().unwrap();
            let viewport = view.viewport;
            let window = ui.window_size();
            let reading = !s.source_panel && s.active.is_some();
            let was_visible = ui.frame_mut(viewport).is_some_and(|f| f.visible);
            if was_visible != reading {
                if let Some(mut f) = ui.frame_mut(viewport) {
                    f.visible = reading;
                }
                if !reading {
                    view.park(ui, s.page);
                    if ui.focused() == Some(viewport) {
                        ui.blur();
                    }
                }
            }
            if s.window != window || was_visible != reading {
                s.window = window;
                // on_update runs before layout. Repaint once more after layout to pick up the
                // measured width after resize or when revealing the viewer.
                super::motion::after_layout(ui, viewport, |ui, viewport| ui.repaint(viewport));
            }
            if !reading {
                s.flight = None;
                s.buffer.reset();
                s.view = Some(view);
                drop(s);
                self.status(ui);
                return;
            }
            // A hidden viewport can still have its old size until the next layout.
            if !was_visible {
                s.view = Some(view);
                drop(s);
                self.status(ui);
                return;
            }
            let mode = Mode {
                fit: s.preferences.fit,
                zoom: s.preferences.zoom,
                webtoon: s.preferences.webtoon_manga.contains(&s.media.key),
            };
            let count = s.active.as_ref().unwrap().count();
            if let Some(page) = view.refresh(ui, mode, count, s.jump) {
                s.page = page;
                s.jump = None;
            }
            let page = s.page;
            activity = match (s.active.as_ref(), view.activity(ui)) {
                (Some(Active::Local { chapter, .. }), Some(finished))
                    if s.id <= i32::MAX as u32 =>
                {
                    let next = progress::Activity {
                        chapter: *chapter,
                        finished,
                    };
                    if s.activity.is_some_and(|old| {
                        old.chapter == next.chapter && (old.finished || !finished)
                    }) {
                        None
                    } else {
                        s.activity = Some(next);
                        Some((next, s.id, s.cx.clone(), s.nodes.as_ref().unwrap().root))
                    }
                }
                _ => None,
            };
            save = if view.has(page) && s.marked != Some(page) {
                s.marked = Some(page);
                s.record(page)
            } else {
                None
            };
            let missing = view.missing(&s.failed);
            if s.flight.as_ref().is_some_and(|flight| {
                !view.wants(flight.page)
                    || (missing.is_some() && !view.visible.contains(&flight.page))
            }) {
                s.flight = None;
            }
            request = if s.flight.is_none() {
                missing
                    .or_else(|| view.ahead_wanted(&s.failed))
                    .or_else(|| view.behind_wanted(&s.failed))
                    .map(|page| {
                        s.serial = s.serial.wrapping_add(1);
                        let (send, recv) = watch::channel(());
                        s.flight = Some(Flight {
                            serial: s.serial,
                            page,
                            _cancel: send,
                        });
                        let max_edge = ui
                            .gpu()
                            .map(|(device, _)| device.limits().max_texture_dimension_2d)
                            .unwrap_or(4096);
                        (
                            s.serial,
                            page,
                            s.active.as_ref().unwrap().source(),
                            mode.webtoon,
                            max_edge,
                            recv,
                        )
                    })
            } else {
                None
            };
            let ready = s.flight.is_none() && view.has(page);
            let State {
                active,
                buffer,
                cx,
                failed,
                ..
            } = &mut *s;
            // Only an active, host-approved release can fetch pages in the background.
            if let Some(Active::Online(release)) = active {
                buffer.schedule(
                    cx.runtime.handle(),
                    &cx.waker,
                    &release.pages,
                    page,
                    ready,
                    |target| !view.has(target) && !failed.contains_key(&target),
                );
            }
            s.view = Some(view);
        }
        if let Some(save) = save {
            self.save(ui, save);
        }
        if let Some((activity, id, cx, scope)) = activity {
            let reader = self.clone();
            let write =
                super::workspace::submit_library(cx.runtime.handle(), move || activity.write(id));
            cx.task(
                ui,
                scope,
                super::workspace::completed(write),
                move |ui, result| {
                    if let Err(error) = result {
                        reader.0.borrow_mut().note =
                            tr("rd_progress_update_failed").replace("{error}", &error.to_string());
                        reader.status(ui);
                    }
                },
            );
        }
        if let Some((serial, page, source, webtoon, max_edge, cancel)) = request {
            self.task(
                ui,
                pages::decode(source, page, webtoon, max_edge, cancel),
                move |r, ui, result| {
                    // A scroll may have changed after the last draw. Check eligibility
                    // before uploading; outdated work must not repopulate the viewer.
                    r.tick(ui);
                    {
                        let mut s = r.0.borrow_mut();
                        if !s
                            .flight
                            .as_ref()
                            .is_some_and(|flight| flight.serial == serial)
                        {
                            return;
                        }
                        s.flight = None;
                        let result = result.and_then(|image| match image {
                            Some(image) => s.view.as_mut().unwrap().install(ui, page, image),
                            None => Ok(()),
                        });
                        if let Err(error) = result {
                            s.failed.insert(page, error);
                            s.view.as_mut().unwrap().invalidate();
                        }
                    }
                    r.tick(ui);
                },
            );
        }
        self.status(ui);
    }

    fn status(&self, ui: &mut Ui) {
        self.refresh_selector(ui);
        let mut s = self.0.borrow_mut();
        let mut status = s.note.clone();
        if !s.source_panel {
            let error = s.failed.get_key_value(&s.page).or_else(|| {
                let visible = &s.view.as_ref().unwrap().visible;
                s.failed.range(visible.clone()).next()
            });
            if let Some((page, error)) = error {
                if !status.is_empty() {
                    status.push('\n');
                }
                status.push_str(
                    &tr("rd_page_error")
                        .replace("{page}", &(page + 1).to_string())
                        .replace("{error}", &error.to_string()),
                );
            }
        }
        let mut append = |message: &str| {
            if !status.is_empty() {
                status.push('\n');
            }
            status.push_str(message);
        };
        if let Some(error) = &s.settings_read_error {
            append(error);
        }
        let (mut progress, mut preferences) = (false, false);
        for (index, (target, save, error)) in s.recovery.errors().enumerate() {
            progress |= target.is_progress();
            preferences |= !target.is_progress();
            if index < 2 {
                append(
                    &tr("rd_save_failed")
                        .replace("{what}", &save.description())
                        .replace("{error}", &error.to_string()),
                );
            } else if index == 2 {
                append(tr("rd_more_unsaved"));
            }
        }
        // Status lines and retry rows, in both the windowed and fullscreen blocks.
        let nodes = s.nodes.as_ref().unwrap();
        let blocks = [
            (
                nodes.notes.status,
                nodes.notes.retry_progress,
                nodes.notes.retry_preferences,
            ),
            (
                nodes.fs_notes.status,
                nodes.fs_notes.retry_progress,
                nodes.fs_notes.retry_preferences,
            ),
        ];
        for (_, retry_progress, retry_preferences) in blocks {
            for (id, visible) in [(retry_progress, progress), (retry_preferences, preferences)] {
                if let Some(mut stack) = ui.stack_mut(id)
                    && stack.visible != visible
                {
                    stack.visible = visible;
                }
            }
        }
        let status_changed = status != s.status;
        for (id, _, _) in blocks {
            if status_changed {
                Text::set_text(ui, id, &status);
            }
            if let Some(mut text) = ui.text_mut(id)
                && text.visible == status.is_empty()
            {
                text.visible = !status.is_empty();
            }
        }
        let announce = status_changed && !status.is_empty();
        if status_changed {
            s.status = status;
        }

        let rtl = s.preferences.rtl;
        if s.hint_rtl != Some(rtl) {
            s.hint_rtl = Some(rtl);
            for hint in &s.nodes.as_ref().unwrap().direction_hints {
                let key = match (hint.right != rtl, hint.chapter) {
                    (true, false) => "next_page",
                    (false, false) => "previous_page",
                    (true, true) => "open_the_next_chapter_at_its_saved",
                    (false, true) => "open_the_previous_chapter_at_its_saved",
                };
                hint.tooltip.set_text(ui, tr(key));
            }
        }

        // The page counters beside the slider and on the page buttons.
        let count = s.active.as_ref().map_or(0, Active::count);
        let position = s
            .active
            .as_ref()
            .map_or_else(|| tr("no_chapter_selected").to_owned(), Active::title);
        let total = if count > 0 {
            format!("{} / {count}", s.page + 1)
        } else {
            String::new()
        };
        let key = format!("{position}\u{1}{total}");
        if key != s.text_key {
            let n = s.nodes.as_ref().unwrap();
            Text::set_text(ui, n.position, &position);
            Text::set_text(ui, n.page_total, &total);
            let caption = if total.is_empty() {
                tr("reader_page_2").to_owned()
            } else {
                format!("{} {total}", tr("reader_page_2"))
            };
            for button in n.page_buttons {
                button.set_text(ui, &caption);
            }
            Text::set_text(ui, n.page_readout, &caption);
            s.text_key = key;
        }
        let held = s
            .slider_hold
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(500));
        if !held && s.slider_key != (s.page, count) {
            let fraction = if count > 1 {
                s.page as f32 / (count - 1) as f32
            } else {
                0.0
            };
            s.nodes
                .as_ref()
                .unwrap()
                .page_slider
                .set_value(ui, fraction);
            s.slider_key = (s.page, count);
        }

        // What replaces the page: loading, "no chapter yet", or a failed page.
        let reading = !s.source_panel && s.active.is_some();
        let ready = reading && s.view.as_ref().is_some_and(|view| view.has(s.page));
        let state = if s.source_panel || ready {
            0
        } else if reading {
            if s.failed.contains_key(&s.page) && s.flight.is_none() {
                3
            } else {
                1
            }
        } else if s.work || s.flight.is_some() {
            1
        } else if s.active.is_none() {
            2
        } else {
            0
        };
        if state != s.placeholder_state {
            s.placeholder_state = state;
            let online = s.start_online;
            let (heading, detail) = match state {
                1 => (
                    tr("loading_page"),
                    if online {
                        ""
                    } else {
                        tr("preparing_your_local_chapter")
                    },
                ),
                2 => (
                    tr("your_next_chapter_awaits"),
                    if online {
                        tr("select_a_chapter_to_begin")
                    } else {
                        tr("select_a_chapter_or_use_local_chapter")
                    },
                ),
                3 => (tr("page_unavailable"), tr("try_loading_this_page_again")),
                _ => ("", ""),
            };
            let p = &s.nodes.as_ref().unwrap().placeholder;
            if let Some(mut frame) = ui.frame_mut(p.frame) {
                frame.visible = state != 0;
            }
            Text::set_text(ui, p.heading, heading);
            Text::set_text(ui, p.detail, detail);
            for (id, visible) in [
                (p.heading, !heading.is_empty()),
                (p.detail, !detail.is_empty()),
            ] {
                if let Some(mut text) = ui.text_mut(id) {
                    text.visible = visible;
                }
            }
            if let Some(mut stack) = ui.stack_mut(p.retry) {
                stack.visible = state == 3;
            }
        }

        // Overlay controls follow the window's corners.
        let window = ui.window_size();
        if s.placed != window {
            s.placed = window;
            let n = s.nodes.as_ref().unwrap();
            // The right button grows with its caption, as `hinted` sizes it.
            let right_width = ui
                .text_width(tr("reader_chapter_2"), 13.0, yoru::utils::Font::Default)
                .map_or(STEP_WIDTH, |text| STEP_WIDTH.max(text.ceil() + 30.0));
            let bottom = window.y() - 12.0 - theme::ACTION_HEIGHT;
            for (id, at) in [
                (n.side[0], Vec2::new(12.0, window.y() * 0.5 - 22.0)),
                (
                    n.side[1],
                    Vec2::new(window.x() - 44.0, window.y() * 0.5 - 22.0),
                ),
                (n.steps[0], Vec2::new(12.0, bottom)),
                (
                    n.steps[1],
                    Vec2::new(window.x() - 12.0 - right_width, bottom),
                ),
                (
                    n.page_badge,
                    Vec2::new((window.x() - PAGE_WIDTH) * 0.5, window.y() - 36.0),
                ),
            ] {
                if let Some(mut frame) = ui.frame_mut(id) {
                    frame.geometry.offset = at;
                }
            }
        }
        drop(s);
        // A new message must not arrive inside hidden controls.
        if announce {
            self.wake(ui);
        }
    }

    fn save(&self, ui: &mut Ui, save: Save) {
        let (result, target, serial) = {
            let mut s = self.0.borrow_mut();
            let (target, serial) = s.recovery.start(save.clone());
            let result = store::queue(&s.cx.runtime, s.media, save, s.progress_failures.clone());
            (result, target, serial)
        };
        self.task(ui, result, move |r, ui, result| {
            let result = result.unwrap_or_else(|_| Err(tr("rd_worker_stopped").into()));
            r.0.borrow_mut().recovery.finish(target, serial, result);
            r.status(ui);
        });
    }

    fn discard_saves(&self, ui: &mut Ui, progress: bool) {
        self.0.borrow_mut().recovery.discard(progress);
        self.status(ui);
    }

    fn retry_saves(&self, ui: &mut Ui, progress: bool) {
        let saves = self.0.borrow().recovery.retry(progress);
        for mut save in saves {
            {
                let s = self.0.borrow();
                save.keep_current_bookmark(&s.preferences, s.media);
            }
            self.save(ui, save);
        }
        self.status(ui);
    }

    fn set_rtl(&self, ui: &mut Ui, enabled: bool) {
        let mut s = self.0.borrow_mut();
        if s.manga.is_none() {
            return;
        }
        s.preferences.rtl = enabled;
        drop(s);
        self.save(ui, Save::Preference(Preference::Rtl(enabled)));
        self.status(ui);
        self.focus_view(ui);
    }

    fn fit(&self, ui: &mut Ui, fit: Fit) {
        let mut s = self.0.borrow_mut();
        if s.manga.is_none() || s.preferences.fit == fit {
            return;
        }
        s.preferences.fit = fit;
        drop(s);
        self.save(ui, Save::Preference(Preference::Fit(fit)));
        self.tick(ui);
    }

    fn zoom(&self, ui: &mut Ui, factor: f32) {
        let (zoom, fit) = {
            let mut s = self.0.borrow_mut();
            if s.active.is_none() || s.source_panel {
                return;
            }
            let fit = (s.preferences.fit != Fit::Zoom).then_some(Fit::Zoom);
            let start = if fit.is_some() {
                s.view
                    .as_ref()
                    .and_then(|view| view.displayed_scale(s.page))
                    .unwrap_or(s.preferences.zoom)
            } else {
                s.preferences.zoom
            };
            let zoom = (start * factor).clamp(0.1, 4.0);
            if fit.is_none() && zoom == s.preferences.zoom {
                return;
            }
            s.preferences.zoom = zoom;
            if let Some(fit) = fit {
                s.preferences.fit = fit;
            }
            (s.preferences.zoom, fit)
        };
        if let Some(fit) = fit {
            self.save(ui, Save::Preference(Preference::Fit(fit)));
        }
        self.save(ui, Save::Preference(Preference::Zoom(zoom)));
        self.tick(ui);
        self.focus_view(ui);
    }

    fn toggle_webtoon(&self, ui: &mut Ui) {
        let enabled = {
            let mut s = self.0.borrow_mut();
            if s.manga.is_none() {
                return;
            }
            let key = s.media.key;
            let enabled = if s.preferences.webtoon_manga.remove(&key) {
                false
            } else {
                s.preferences.webtoon_manga.insert(key);
                true
            };
            let page = s.page;
            s.jump = Some(page);
            s.view.as_mut().unwrap().park(ui, page);
            enabled
        };
        self.save(ui, Save::Preference(Preference::Webtoon(enabled)));
        self.apply_mode(ui);
        self.tick(ui);
    }

    fn retry(&self, ui: &mut Ui) {
        if self.0.borrow().manga.is_none() {
            self.open(ui);
            return;
        }
        let mut s = self.0.borrow_mut();
        let page = s.page;
        if s.failed.remove(&page).is_none() {
            let visible = s.view.as_ref().unwrap().visible.clone();
            if let Some(page) = s.failed.range(visible).next().map(|(&page, _)| page) {
                s.failed.remove(&page);
            }
        }
        s.buffer.reset();
        s.view.as_mut().unwrap().invalidate();
        drop(s);
        self.tick(ui);
    }

    fn jump_to(&self, ui: &mut Ui, page: usize) {
        {
            let mut s = self.0.borrow_mut();
            if s.source_panel {
                return;
            }
            s.jump = Some(page);
            if !s.work {
                s.note.clear();
            }
        }
        self.tick(ui);
        self.focus_view(ui);
    }

    fn step(&self, ui: &mut Ui, forward: bool) {
        let (page, active) = {
            let s = self.0.borrow();
            if s.source_panel {
                return;
            }
            (s.page, s.active.clone())
        };
        let Some(active) = active else {
            return;
        };
        let next = if forward {
            (page + 1 < active.count()).then_some(page + 1)
        } else {
            page.checked_sub(1)
        };
        if let Some(next) = next {
            self.jump_to(ui, next);
            return;
        }
        self.step_chapter(ui, forward, !forward);
    }

    // Moves to the neighbouring chapter; `at_end` lands on its last page.
    fn step_chapter(&self, ui: &mut Ui, forward: bool, at_end: bool) {
        let active = {
            let s = self.0.borrow();
            if s.source_panel {
                return;
            }
            s.active.clone()
        };
        match active {
            Some(Active::Local { chapter, .. }) => {
                let next = self
                    .0
                    .borrow()
                    .manga
                    .as_ref()
                    .and_then(|manga| {
                        let chapters = &manga.chapters;
                        if forward {
                            chapters.range((Excluded(chapter), Unbounded)).next()
                        } else {
                            chapters.range((Unbounded, Excluded(chapter))).next_back()
                        }
                    })
                    .map(|(&chapter, source)| {
                        (
                            chapter,
                            if at_end {
                                source.page_count.saturating_sub(1)
                            } else {
                                0
                            },
                        )
                    });
                if let Some((chapter, page)) = next {
                    self.local_chapter(ui, chapter, Some(page));
                }
            }
            Some(Active::Online(release)) => {
                if let Some(request) = release.adjacent(forward) {
                    self.online_step(ui, release, request, at_end);
                }
            }
            None => {}
        }
    }

    /// Resolves the neighbouring online chapter and opens it straight away when it
    /// only needs image hosts the open chapter was already allowed to use.
    fn online_step(&self, ui: &mut Ui, current: Release, request: Request, at_end: bool) {
        let caption = request.caption();
        self.work(ui, caption, request.run(), move |r, ui, browse| {
            {
                let s = r.0.borrow();
                // The reader has moved elsewhere while this was resolving.
                if s.source_panel
                    || !matches!(&s.active, Some(Active::Online(open)) if open.key == current.key)
                {
                    return;
                }
            }
            match browse {
                Browse::Approve(next) if next.pages.hosts().is_subset(current.pages.hosts()) => {
                    r.0.borrow_mut().browse = next.browse_back.as_deref().cloned();
                    let page = if at_end { next.pages.len() - 1 } else { 0 };
                    r.set_active(ui, Some(Active::Online(next)), page);
                }
                other => {
                    // The approval prompt lives in the windowed source panel.
                    r.restore_fullscreen(ui);
                    r.0.borrow_mut().source_panel = true;
                    r.browse(ui, Some(other));
                    r.tick(ui);
                }
            }
        });
    }

    fn key(&self, ui: &mut Ui, event: &yoru::input::KeyEvent) {
        if event.state != ElementState::Pressed || ui.shortcut() {
            return;
        }
        match &event.logical_key {
            key if matches!(key, Key::Named(NamedKey::PageDown | NamedKey::PageUp)) => {
                let forward = event.logical_key != Key::Named(NamedKey::PageUp) && !ui.shift();
                let moved = self
                    .0
                    .borrow()
                    .view
                    .as_ref()
                    .unwrap()
                    .scroll_by(ui, if forward { 0.9 } else { -0.9 });
                if moved {
                    self.tick(ui);
                } else {
                    self.step(ui, forward);
                }
            }
            Key::Named(NamedKey::ArrowUp) => {
                if self.0.borrow().view.as_ref().unwrap().scroll_by(ui, -0.12) {
                    self.tick(ui);
                }
            }
            Key::Character(key)
                if key.eq_ignore_ascii_case("h") && !event.repeat && ui.is_fullscreen() =>
            {
                self.toggle_controls(ui);
            }
            Key::Named(NamedKey::F11) if !event.repeat => self.toggle_fullscreen(ui),
            _ => {}
        }
    }

    fn toggle_fullscreen(&self, ui: &mut Ui) {
        let transients = self.0.borrow().transients.clone();
        let previous = ui.is_fullscreen();
        let target = {
            let mut transients = transients.borrow_mut();
            if let Some(restore) = transients.fullscreen.take() {
                restore
            } else {
                // If the window is already fullscreen, stay in it (as egui does) and
                // remember to leave it that way when the reader closes.
                transients.fullscreen = Some(previous);
                true
            }
        };
        ui.set_fullscreen(target);
        self.0.borrow_mut().fullscreen_controls = true;
        self.apply_mode(ui);
    }

    fn restore_fullscreen(&self, ui: &mut Ui) {
        let previous = self.0.borrow().transients.borrow_mut().fullscreen.take();
        if let Some(previous) = previous {
            ui.set_fullscreen(previous);
            self.0.borrow_mut().fullscreen_controls = true;
            self.apply_mode(ui);
        }
    }

    fn back(&self, ui: &mut Ui) {
        self.restore_fullscreen(ui);
        let cx = self.0.borrow().cx.clone();
        cx.back(ui);
    }

    fn toggle_sources(&self, ui: &mut Ui) {
        {
            let mut s = self.0.borrow_mut();
            if s.manga.is_none() || s.work {
                return;
            }
            s.source_panel = !s.source_panel;
            s.confirmation = None;
            s.note.clear();
        }
        self.panel(ui);
        self.tick(ui);
        self.focus_view(ui);
    }

    fn panel(&self, ui: &mut Ui) {
        let (panel, shown, browser, confirm, discovery) = {
            let s = self.0.borrow();
            if let Some(dropdown) = s.transients.borrow_mut().sources.take() {
                dropdown.close(ui);
            }
            (
                s.nodes.as_ref().unwrap().panel,
                s.source_panel,
                s.browse.clone(),
                s.confirmation.clone(),
                s.discovery.clone(),
            )
        };
        ui.clear_children(panel);
        if let Some(mut stack) = ui.stack_mut(panel) {
            stack.visible = shown && !self.0.borrow().transients.borrow().fullscreen.is_some();
        }
        if !shown {
            return;
        }
        ui.child_of(panel, |ui| {
            toolbar(ui, |ui| self.panel_body(ui, confirm, browser, discovery));
        });
    }

    fn panel_body(
        &self,
        ui: &mut Ui,
        confirm: Option<LinkEdit>,
        browser: Option<Browse>,
        discovery: Option<Arc<ChapterDiscovery>>,
    ) {
        {
            if let Some(edit) = confirm {
                heading(
                    ui,
                    if edit.selected.is_some() {
                        tr("rd_replace_link")
                    } else {
                        tr("rd_unlink")
                    },
                );
                label(
                    ui,
                    &tr("rd_unlink_body").replace("{chapter}", &edit.chapter.to_string()),
                );
                row(ui, |ui| {
                    self.button(ui, tr("rd_confirm"), 90.0, move |r, ui| {
                        r.edit_link(ui, edit.clone())
                    });
                    self.button(ui, tr("cancel"), 82.0, |r, ui| {
                        r.0.borrow_mut().confirmation = None;
                        r.panel(ui);
                    });
                });
            } else if let Some(browser) = browser {
                self.provider_panel(ui, browser);
            } else if let Some(scan) = discovery {
                self.discovery_panel(ui, &scan);
            } else {
                self.local_panel(ui);
            }
        }
    }

    fn local_panel(&self, ui: &mut Ui) {
        let (chapters, number, resume, conflicts) = {
            let s = self.0.borrow();
            (
                s.manga
                    .as_ref()
                    .map(|m| m.chapters.keys().copied().collect::<Vec<_>>())
                    .unwrap_or_default(),
                s.link_number.clone(),
                s.preferences.online_resume.get(&s.media.key).cloned(),
                s.discovery_conflicts.clone(),
            )
        };
        heading(ui, tr("local_chapter_setup"));
        label(ui, tr("rd_folder_help"));
        self.button(ui, tr("discover_chapters"), 164.0, Self::pick_discovery);
        if !conflicts.is_empty() {
            discovery::conflicts_panel(ui, &conflicts);
        }
        if chapters.is_empty() {
            label(ui, tr("reader_supported_chapter_sources"));
        } else {
            let state_id = self.0.id;
            let dropdown = theme::dropdown(
                chapters
                    .iter()
                    .map(|chapter| tr("rd_chapter_n").replace("{chapter}", &chapter.to_string())),
                240.0,
            )
            .placeholder(tr("select_chapter"))
            .on_change(move |ui, index| {
                if let Some(r) = ui.shared_state::<State>(state_id) {
                    let reader = Self(r);
                    reader.reset_source_choice(ui);
                    let busy = reader.0.borrow().work;
                    if !busy {
                        reader.local_chapter(ui, chapters[index], None);
                    }
                }
            })
            .build(ui);
            self.0.borrow().transients.borrow_mut().sources = Some(dropdown);
        }
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .align(yoru::layout::Align::Center)
                .gap(8.0),
            |ui| {
                theme::text(tr("chapter"))
                    .width(Size::Auto)
                    .selectable(false)
                    .color(theme::muted())
                    .build(ui);
                let r = self.clone();
                let input = theme::input(84.0)
                    .on_change(move |_, value| r.0.borrow_mut().link_number = value.into())
                    .build(ui);
                input.set_text(ui, &number);
                self.button(ui, tr("associate_folder"), 101.0, |r, ui| {
                    r.pick_link(ui, SourceKind::Folder)
                });
                self.button(ui, tr("associate_cbz_zip"), 117.0, |r, ui| {
                    r.pick_link(ui, SourceKind::Cbz)
                });
            },
        );
        row(ui, |ui| {
            self.button(ui, tr("remove_selected_chapter"), 80.0, Self::unlink);
            self.button(ui, tr("reload_chapters"), 112.0, Self::reload);
        });
        if let Some(saved) = resume {
            row(ui, |ui| {
                self.button(ui, tr("resume_reading"), 134.0, move |r, ui| {
                    r.browse_task(
                        ui,
                        Request::Resume(saved.clone(), provider_preferences::all_ages_only()),
                    )
                });
            });
        }
    }

    fn link_target(&self, ui: &mut Ui) -> Option<(u32, Option<LocalManga>)> {
        let mut s = self.0.borrow_mut();
        if s.work {
            return None;
        }
        let chapter = s.link_number.trim().parse::<u32>();
        if let (Ok(chapter), Some(manga)) = (chapter, s.manga.as_ref()) {
            Some((chapter, manga.chapters.get(&chapter).cloned()))
        } else {
            s.note = tr("enter_a_non_negative_whole_chapter_number").into();
            drop(s);
            self.status(ui);
            None
        }
    }

    fn pick_link(&self, ui: &mut Ui, kind: SourceKind) {
        let Some((chapter, expected)) = self.link_target(ui) else {
            return;
        };
        self.work(
            ui,
            tr("manga_plugins_picking"),
            async move {
                let dialog = rfd::AsyncFileDialog::new();
                let file = match kind {
                    SourceKind::Folder => {
                        dialog
                            .set_title(tr("select_a_chapter_image_folder"))
                            .pick_folder()
                            .await
                    }
                    SourceKind::Cbz => {
                        dialog
                            .set_title(tr("select_a_chapter_cbz_or_zip_file"))
                            .add_filter("CBZ/ZIP", &["cbz", "zip"])
                            .pick_file()
                            .await
                    }
                };
                Ok(file.map(|file| (kind, file.path().to_path_buf())))
            },
            move |r, ui, selected| {
                if selected.is_none() {
                    return;
                }
                let edit = LinkEdit {
                    chapter,
                    expected,
                    selected,
                };
                if edit.expected.is_some() {
                    r.0.borrow_mut().confirmation = Some(edit);
                    r.panel(ui);
                } else {
                    r.edit_link(ui, edit);
                }
            },
        );
    }

    /// egui's "Remove selected chapter": confirm unlinking the chapter now open.
    fn remove_current(&self, ui: &mut Ui) {
        if self.0.borrow().active.is_none() {
            return;
        }
        self.0.borrow_mut().source_panel = true;
        self.unlink(ui);
    }

    fn unlink(&self, ui: &mut Ui) {
        let Some((chapter, expected)) = self.link_target(ui) else {
            return;
        };
        if expected.is_none() {
            self.0.borrow_mut().note =
                tr("rd_not_linked").replace("{chapter}", &chapter.to_string());
            self.status(ui);
            return;
        }
        self.0.borrow_mut().confirmation = Some(LinkEdit {
            chapter,
            expected,
            selected: None,
        });
        self.panel(ui);
    }

    fn edit_link(&self, ui: &mut Ui, edit: LinkEdit) {
        let (media, title, total) = {
            let s = self.0.borrow();
            if s.work {
                return;
            }
            let Some(manga) = s.manga.as_ref() else {
                return;
            };
            (s.media, manga.title.clone(), manga.total)
        };
        let chapter = edit.chapter;
        let linked = edit.selected.is_some();
        self.work(
            ui,
            tr("rd_updating_links"),
            store::ordered(move || {
                let store = media.store()?;
                store
                    .update(|collection| {
                        let existing = collection
                            .entries
                            .get(&media.key)
                            .and_then(|m| m.chapters.get(&chapter));
                        if existing != edit.expected.as_ref() {
                            return Err(tr("rd_link_changed").into());
                        }
                        if let Some((kind, path)) = &edit.selected {
                            if !collection.entries.contains_key(&media.key) {
                                collection.register(media.key, title, total)?;
                            }
                            collection.associate_chapter(media.key, chapter, *kind, path)?;
                        } else if let Some(manga) = collection.entries.get_mut(&media.key) {
                            manga.chapters.remove(&chapter);
                        }
                        Ok(())
                    })
                    .map_err(|e| e.to_string())?;
                media.load()?.ok_or_else(|| tr("rd_manga_missing").into())
            }),
            move |r, ui, manga| {
                r.set_local(ui, manga, linked.then_some(chapter));
                r.0.borrow_mut().note = tr(if linked { "rd_linked" } else { "rd_unlinked" })
                    .replace("{chapter}", &chapter.to_string());
            },
        );
    }

    fn reload(&self, ui: &mut Ui) {
        let (media, wanted) = {
            let s = self.0.borrow();
            (
                s.media,
                s.preferences.last_chapters.get(&s.media.key).copied(),
            )
        };
        self.work(
            ui,
            tr("refreshing_this_view"),
            store::ordered(move || media.load()),
            move |r, ui, manga| {
                if let Some(manga) = manga {
                    r.set_local(ui, manga, wanted);
                } else {
                    if let Some(manga) = r.0.borrow_mut().manga.as_mut() {
                        manga.chapters.clear();
                    }
                    r.set_active(ui, None, 0);
                    r.0.borrow_mut().source_panel = true;
                    r.panel(ui);
                }
            },
        );
    }

    fn browse_task(&self, ui: &mut Ui, request: Request) {
        let caption = request.caption();
        let retained = request.clone();
        self.work(
            ui,
            caption,
            async move { Ok(request.run().await) },
            move |r, ui, result| match result {
                Ok(browse) => {
                    r.0.borrow_mut().provider_failure = None;
                    r.browse(ui, Some(browse));
                }
                Err(error) => {
                    {
                        let mut s = r.0.borrow_mut();
                        s.note = error.clone();
                        s.provider_failure = Some((retained, error));
                    }
                    r.panel(ui);
                }
            },
        );
    }

    // Offers a retry for the last failed provider request.
    fn retry_row(&self, ui: &mut Ui) {
        if self.0.borrow().provider_failure.is_none() {
            return;
        }
        row(ui, |ui| {
            self.button(ui, tr("retry"), 96.0, |r, ui| {
                let request =
                    r.0.borrow()
                        .provider_failure
                        .as_ref()
                        .map(|(q, _)| q.clone());
                if let Some(request) = request {
                    r.browse_task(ui, request);
                }
            });
            self.button(ui, tr("rd_dismiss"), 96.0, |r, ui| {
                r.0.borrow_mut().provider_failure = None;
                r.panel(ui);
            });
        });
    }

    fn browse(&self, ui: &mut Ui, browse: Option<Browse>) {
        let mut s = self.0.borrow_mut();
        if s.work {
            return;
        }
        s.browse = browse;
        drop(s);
        self.panel(ui);
    }

    fn provider_panel(&self, ui: &mut Ui, browse: Browse) {
        heading(ui, tr("read_online_manga"));
        self.retry_row(ui);
        row(ui, |ui| {
            self.button(ui, tr("local_chapter_setup"), 119.0, |r, ui| {
                r.browse(ui, None)
            });
            self.button(ui, tr("online_reader_pick_provider"), 96.0, |r, ui| {
                r.browse_task(ui, Request::Providers)
            });
            let release = match &self.0.borrow().active {
                Some(Active::Online(release)) => release.browse_back.as_deref().cloned(),
                _ => None,
            };
            if let Some(release) = release {
                self.button(ui, tr("rd_current_releases"), 138.0, move |r, ui| {
                    r.browse(ui, Some(release.clone()))
                });
            }
        });
        match browse {
            Browse::Providers(providers) => {
                if providers.is_empty() {
                    label(ui, tr("rd_no_providers"));
                } else {
                    self.choice(
                        ui,
                        tr("online_reader_pick_provider"),
                        providers,
                        |r, ui, provider| r.browse(ui, Some(Browse::Search(provider))),
                    );
                }
            }
            Browse::Search(provider) => {
                let filter = if provider_preferences::all_ages_only() {
                    tr("rd_filter_all_ages")
                } else {
                    tr("rd_filter_all_ages_teen")
                };
                label(
                    ui,
                    &tr("rd_search_in")
                        .replace("{provider}", &provider.label)
                        .replace("{filter}", filter),
                );
                row(ui, |ui| {
                    let title = self
                        .0
                        .borrow()
                        .manga
                        .as_ref()
                        .map(|m| m.title.clone())
                        .unwrap_or_default();
                    let r = self.clone();
                    let p = provider.clone();
                    let input = theme::input(240.0)
                        .placeholder(tr("online_reader_search_hint"))
                        .on_submit(move |ui, query| r.search(ui, p.clone(), query))
                        .build(ui);
                    input.set_text(ui, &title);
                    self.button(ui, tr("search"), 82.0, move |r, ui| {
                        r.search(ui, provider.clone(), &input.text())
                    });
                });
            }
            Browse::Titles { provider, titles } => {
                let p = provider.clone();
                self.button(ui, tr("search"), 108.0, move |r, ui| {
                    r.browse(ui, Some(Browse::Search(p.clone())))
                });
                if titles.is_empty() {
                    label(ui, tr("online_reader_no_titles"));
                } else {
                    self.choice(
                        ui,
                        tr("online_reader_pick_title"),
                        titles,
                        move |r, ui, title| {
                            r.browse_task(ui, Request::Releases(provider.clone(), title))
                        },
                    );
                }
            }
            Browse::Chapters {
                provider,
                title,
                chapters,
            } => {
                label(ui, &title.label);
                if chapters.is_empty() {
                    label(ui, tr("online_reader_no_chapters"));
                } else {
                    let list = chapters.clone();
                    self.choice(
                        ui,
                        tr("online_reader_pick_chapter"),
                        chapters,
                        move |r, ui, chapter| {
                            r.browse_task(
                                ui,
                                Request::Resolve(
                                    provider.clone(),
                                    title.clone(),
                                    list.clone(),
                                    chapter,
                                ),
                            );
                        },
                    );
                }
            }
            Browse::Approve(release) => {
                label(
                    ui,
                    &tr("rd_release_summary")
                        .replace("{title}", &release.target.title)
                        .replace("{label}", &release.label)
                        .replace("{count}", &release.pages.len().to_string()),
                );
                let hosts = release
                    .pages
                    .hosts()
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                super::catalog::wrapped(ui, &format!("Allow page image requests to: {hosts}"));
                row(ui, |ui| {
                    let back = release.browse_back.as_deref().cloned();
                    self.button(ui, tr("rd_allow_and_read"), 132.0, move |r, ui| {
                        r.approve(ui, release.clone())
                    });
                    self.button(ui, tr("cancel"), 80.0, move |r, ui| {
                        r.browse(ui, back.clone())
                    });
                });
            }
        }
    }

    fn choice(
        &self,
        ui: &mut Ui,
        placeholder: &str,
        choices: Arc<[Choice]>,
        apply: impl Fn(&Self, &mut Ui, Choice) + 'static,
    ) {
        let state_id = self.0.id;
        let dropdown = theme::dropdown(choices.iter().map(|choice| &choice.label).cloned(), 290.0)
            .placeholder(placeholder)
            .on_change(move |ui, i| {
                if let (Some(r), Some(choice)) =
                    (ui.shared_state::<State>(state_id), choices.get(i))
                {
                    let reader = Self(r);
                    reader.reset_source_choice(ui);
                    apply(&reader, ui, choice.clone());
                }
            })
            .build(ui);
        self.0.borrow().transients.borrow_mut().sources = Some(dropdown);
    }

    fn reset_source_choice(&self, ui: &mut Ui) {
        let state = self.0.borrow();
        if let Some(dropdown) = &state.transients.borrow().sources {
            dropdown.set_selected(ui, None);
        }
    }

    fn search(&self, ui: &mut Ui, provider: Choice, query: &str) {
        let query = query.trim();
        if query.is_empty() || query.chars().count() > 256 || query.chars().any(char::is_control) {
            self.0.borrow_mut().note = tr("rd_title_length").into();
            self.status(ui);
            return;
        }
        self.browse_task(
            ui,
            Request::Search(
                provider,
                query.into(),
                provider_preferences::all_ages_only(),
            ),
        );
    }

    fn approve(&self, ui: &mut Ui, release: Release) {
        let page = {
            let mut s = self.0.borrow_mut();
            if s.work {
                return;
            }
            s.browse = release.browse_back.as_deref().cloned();
            s.preferences
                .online_positions
                .get(&release.key)
                .copied()
                .unwrap_or(0)
                .min(release.pages.len() - 1)
        };
        self.set_active(ui, Some(Active::Online(release)), page);
    }
}

impl State {
    fn record(&mut self, page: usize) -> Option<Save> {
        match self.active.as_ref()? {
            Active::Local { chapter, source } => {
                if let Some(entry) = self
                    .manga
                    .as_mut()
                    .and_then(|m| m.chapters.get_mut(chapter))
                {
                    entry.page = page;
                }
                self.preferences
                    .last_chapters
                    .insert(self.media.key, *chapter);
                Some(Save::Local {
                    chapter: *chapter,
                    source: source.clone(),
                    page,
                    remember: true,
                })
            }
            Active::Online(release) => {
                self.preferences
                    .online_positions
                    .insert(release.key.clone(), page);
                self.preferences
                    .online_resume
                    .insert(self.media.key, release.target.clone());
                Some(Save::Online {
                    key: release.key.clone(),
                    target: release.target.clone(),
                    page,
                    remember: true,
                })
            }
        }
    }
}
