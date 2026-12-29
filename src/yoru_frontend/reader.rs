//! Native, retained manga reader. The shell owns navigation; this module owns
//! the reader subtree, including its input and asynchronous completions.

use crate::yoru_frontend::theme;
mod card;
mod discovery;
mod full;
mod online;
mod pages;
mod picker;
mod progress;
mod recovery;
mod side;
mod sources;
mod store;

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    future::Future,
    ops::Bound::{Excluded, Unbounded},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Instant,
};

use tokio::sync::watch;
use yoru::{
    HookId, NodeId, Ui,
    input::{ElementState, Key, MouseButton, MouseKind, NamedKey},
    layout::{Axis, StackLayout},
    raw_elements::frame::Frame,
    states::{SharedState, StateId},
    utils::{Color, Cursor, Size, Vec2},
    widgets::{Panel, PopoverHandle, Slider, SliderHandle, SliderStyle, Text, TooltipHandle},
};
use zanui::backend::{
    chapters::{ChapterDiscovery, ChapterManga},
    local_manga::{LocalManga, SourceKind},
};

use super::{Context, Route, action, heading, i18n::tr, label, row};
use crate::yoru_frontend::controls::ButtonHandle;
use card::{Card, Gap};
use full::Full;
pub(super) use online::provider_preferences;
use online::{Browse, Buffer, Choice, Release, Request};
use pages::{Mode, Source, View};
use picker::ChapterRow;
use recovery::Recovery;
use side::{Shown, Side};
use store::{Fit, Media, Preference, Preferences, ProgressFailures, Save};

/// How far the page must be dragged sideways to turn it.
const SWIPE: f32 = 60.0;
const CLEAR: Color = Color::TRANSPARENT;

pub(super) fn mount(ui: &mut Ui, cx: &Context, parent: NodeId, route: &Route) -> Option<StateId> {
    let (id, manual) = match route {
        Route::Reader(id) => (*id, false),
        Route::ManualReader(id) => (*id, true),
        _ => return None,
    };
    let mut state = None;
    ui.child_of(parent, |ui| match Media::new(id, manual) {
        Ok(media) => state = Some(Reader::mount(ui, cx, media, id)),
        Err(error) => {
            heading(ui, tr("read_manga"));
            label(ui, &error);
            let cx = cx.clone();
            action(ui, tr("back"), 72.0, move |ui| cx.back(ui));
        }
    });
    state
}

fn toolbar(ui: &mut Ui, content: impl FnOnce(&mut Ui)) -> NodeId {
    Panel::new(Size::Fill, Size::Auto, theme::surface())
        .radius(theme::radius(12))
        .border(theme::border_width(), theme::border())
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
    /// Whether this title was last read online, so that it opens there again.
    start_online: bool,
    nodes: Option<Nodes>,
    view: Option<View>,
    manga: Option<ChapterManga>,
    preferences: Preferences,
    source_panel: bool,
    sources: Option<sources::Open>,
    browse: Option<Browse>,
    provider_failure: Option<(Request, String)>,
    query: String,
    /// Asks before a link is replaced or removed.
    asking: Option<PopoverHandle>,
    /// The button that was used last, for what opens below it.
    anchor: Option<NodeId>,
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
    card: Option<Card>,
    /// Shown in place of the open chapter, or without one.
    gap: Option<Gap>,
    /// The files of the open chapter are gone.
    source_gone: bool,
    side_shown: Option<Shown>,
    slider_key: (usize, usize),
    window: Vec2,
    /// The fullscreen controls stay without the mouse at an edge.
    pinned: bool,
    /// The left mouse button is down.
    held: bool,
    /// A press on a fullscreen page that may be a click.
    press: Option<(Vec2, Instant)>,
    /// There is a message or a failed save to show.
    noted: bool,
    /// The cursor is hidden because it has been resting.
    idle: bool,
    idle_timer: bool,
    moved: Instant,
    cursor: Vec2,
    /// The reading direction the button hints were last written for.
    hint_rtl: Option<bool>,
    swipe: Option<Swipe>,
    selector: Selector,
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
    content: NodeId,
}

#[derive(Default)]
struct Transients {
    fullscreen: Option<bool>,
}

struct Nodes {
    root: NodeId,
    stack: NodeId,
    side_panel: Side,
    notes: Notes,
    placeholder: Placeholder,
    full: Rc<Full>,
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

/// The page a neighbouring chapter opens on.
#[derive(Clone, Copy)]
enum Land {
    /// Reading on, page by page.
    Start,
    /// Turning back into it.
    End,
    /// Where it was left, for a jump between chapters.
    Saved,
}

#[derive(Clone)]
struct LinkEdit {
    chapter: u32,
    expected: Option<LocalManga>,
    selected: Option<(SourceKind, PathBuf)>,
}

impl Reader {
    fn mount(ui: &mut Ui, cx: &Context, media: Media, id: u32) -> StateId {
        let reader = Self(ui.add_state(State {
            cx: cx.clone(),
            media,
            id,
            start_online: false,
            nodes: None,
            view: None,
            manga: None,
            preferences: Preferences::default(),
            source_panel: false,
            sources: None,
            browse: None,
            provider_failure: None,
            query: String::new(),
            asking: None,
            anchor: None,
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
            card: None,
            gap: None,
            source_gone: false,
            side_shown: None,
            slider_key: (usize::MAX, 0),
            window: Vec2::ZERO,
            pinned: false,
            held: false,
            press: None,
            noted: false,
            idle: false,
            idle_timer: false,
            moved: Instant::now(),
            cursor: full::NOWHERE,
            hint_rtl: None,
            swipe: None,
            selector: Selector::default(),
            slider_hold: None,
            autoscroll: None,
            transients: Rc::new(RefCell::new(Transients::default())),
        }));
        let root = ui.frame(Frame::new(Size::Fill, Size::Fill, CLEAR));
        let mut stack = root;
        let mut side_panel = None;
        let mut notes = None;
        let mut placeholder = None;
        let mut full = None;
        let mut view = None;
        let hints = RefCell::new(Vec::new());
        ui.child_of(root, |ui| {
            stack = ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Fill)
                    .padding(12.0)
                    .gap(12.0),
                |ui| {
                    side_panel = Some(reader.side(ui, &mut hints.borrow_mut()));
                    ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Fill).gap(8.0),
                        |ui| {
                            notes = Some(reader.notes(ui));
                            // The page area: the viewer plus a centred message over it.
                            let holder = ui.frame(Frame::new(Size::Fill, Size::Fill, CLEAR));
                            ui.child_of(holder, |ui| {
                                let mut frame = View::frame();
                                let r = reader.clone();
                                frame.set_on_key(move |ui, _, key| r.key(ui, key));
                                let r = reader.clone();
                                view = Some(View::mount(
                                    ui,
                                    frame.visible(false),
                                    move |ui, delta| {
                                        if !ui.ctrl() || !delta.is_finite() || delta == 0.0 {
                                            return false;
                                        }
                                        r.zoom(ui, (-delta * 0.004).clamp(-1.0, 1.0).exp());
                                        true
                                    },
                                ));
                                crate::yoru_frontend::drag_scroll::vertical(
                                    view.as_ref().expect("view").viewport,
                                );
                                placeholder = Some(reader.placeholder(ui));
                            });
                        },
                    );
                },
            );
            full = Some(reader.build_full(ui, &mut hints.borrow_mut()));
            let side_panel = side_panel.take().expect("side panel");
            let mut s = reader.0.borrow_mut();
            s.nodes = Some(Nodes {
                root,
                stack,
                notes: notes.take().expect("notes"),
                placeholder: placeholder.take().expect("placeholder"),
                side_panel,
                full: full.take().expect("fullscreen controls"),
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
            if reader.0.borrow().cx.modals.is_open() || reader.0.borrow().asking.is_some() {
                return;
            }
            if reader.0.borrow().transients.borrow().fullscreen.is_some() {
                reader.restore_fullscreen(ui);
            } else {
                reader.back(ui);
            }
        })));
        // The mouse brings out the fullscreen controls, turns pages and pans.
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
                MouseKind::Press(MouseButton::Left) => {
                    reader.press(ui, event.cursor);
                    reader.swipe_start(ui, event.cursor);
                }
                MouseKind::Release(MouseButton::Left) => {
                    reader.swipe_end(ui, event.cursor);
                    reader.release(ui, event.cursor);
                }
                MouseKind::Move => reader.steer(ui),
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
            if let Some(previous) = transients.fullscreen.take() {
                ui.set_fullscreen(previous);
                ui.set_cursor(Cursor::Normal);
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
        let button = super::action_button(title, fitted).build(ui);
        let root = button.root;
        button.set_on_click(ui, move |ui| {
            r.0.borrow_mut().anchor = Some(root);
            f(&r, ui);
        });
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

    /// The left or right chapter button; right-to-left reading swaps what they open.
    fn chapter_step_button(&self, ui: &mut Ui, right: bool, width: f32) -> TooltipHandle {
        let title = tr(if right {
            "reader_chapter_2"
        } else {
            "reader_chapter"
        });
        self.hinted(ui, title, width, "", move |r, ui| {
            let forward = r.forward(right);
            r.step_chapter(ui, forward, Land::Saved)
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
                self.step_chapter(ui, forward, Land::Saved);
            }
            return;
        }
        if webtoon && self.0.borrow().gap.is_none() {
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
        if !webtoon || self.0.borrow().gap.is_some() {
            self.step(ui, true);
            return;
        }
        let moved = self.0.borrow().view.as_ref().unwrap().scroll_by(ui, 0.9);
        if moved {
            self.tick(ui);
        } else if !event.repeat {
            self.step_chapter(ui, true, Land::Start);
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
        if n.full.covers(ui, cursor) {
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

    /// The chapter button: shows the open chapter, and opens the chapter list.
    fn chapter_selector(&self, ui: &mut Ui, width: f32) -> ButtonHandle {
        let reader = self.clone();
        super::action_button(tr("select_chapter"), width)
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
            let n = s.nodes.as_ref().unwrap();
            for button in [n.side_panel.body.selector, n.full.body.selector] {
                button.set_text(ui, &label);
            }
            s.selector.label = label;
        }
    }

    /// Every chapter with its destination, and the position of the open one.
    fn chapter_rows(&self) -> Vec<ChapterRow> {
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
                        rows.push(ChapterRow {
                            name: chapter.label.clone(),
                            detail: String::new(),
                            pick: Pick::Remote(Request::Resolve(
                                provider.clone(),
                                title.clone(),
                                chapters.clone(),
                                chapter.clone(),
                            )),
                            current: chapter.id == release.target.chapter_id,
                        });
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
                        let detail = if entry.page > 0 {
                            format!("{} / {}", entry.page + 1, entry.page_count)
                        } else {
                            String::new()
                        };
                        rows.push(ChapterRow {
                            name: tr("rd_chapter_n").replace("{chapter}", &n.to_string()),
                            detail,
                            pick: Pick::Local(n),
                            current: current == Some(n),
                        });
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

    fn page_slider(&self, ui: &mut Ui, width: f32) -> SliderHandle {
        let reader = self.clone();
        let ticket = Rc::new(Cell::new(0u64));
        // The width given to a slider is its track; the whole is a knob wider.
        Slider::new(width - SliderStyle::default().knob_size)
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
                let anchor = reader.0.borrow().nodes.as_ref().unwrap().root;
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
            .build(ui)
    }

    /// The settings of the page view, on a column of the given width.
    fn view_controls(&self, ui: &mut Ui, column: f32) {
        let (rtl, fit, zoom, online, webtoon) = {
            let s = self.0.borrow();
            (
                s.preferences.rtl,
                s.preferences.fit,
                s.preferences.zoom,
                s.is_online(),
                s.preferences.webtoon_manga.contains(&s.media.key),
            )
        };
        let checkbox =
            |ui: &mut Ui, caption: &str, hint: &str, on: bool, f: Box<dyn FnMut(&mut Ui, bool)>| {
                full::checkbox(ui, column, caption, hint, on, f);
            };
        let divider = |ui: &mut Ui| {
            ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));
        };
        {
            let r = self.clone();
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
                        let r = self.clone();
                        move |ui, enabled| {
                            provider_preferences::set_download_ahead(enabled);
                            r.tick(ui);
                        }
                    }),
                );
            }
        }
        let r = self.clone();
        checkbox(
            ui,
            tr("right_to_left"),
            tr("reader_direction_hint"),
            rtl,
            Box::new(move |ui, enabled| r.set_rtl(ui, enabled)),
        );
        divider(ui);
        let third = ((column - 16.0) / 3.0).floor();
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto).gap(8.0),
            |ui| {
                for (value, caption) in [
                    (Fit::Width, tr("fit_width")),
                    (Fit::Page, tr("fit_page")),
                    (Fit::Zoom, tr("zoom")),
                ] {
                    let r = self.clone();
                    let button = if fit == value {
                        crate::yoru_frontend::modal::primary(caption, third)
                    } else {
                        super::action_button(caption, third)
                    };
                    button
                        .on_click(move |ui| {
                            r.fit(ui, value);
                            r.status(ui);
                        })
                        .build(ui);
                }
            },
        );
        if fit == Fit::Zoom {
            let r = self.clone();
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
                    Slider::new(column - 54.0)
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
        let (media, id) = {
            let s = self.0.borrow();
            (s.media, s.id)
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
                    for body in [&nodes.side_panel.body, &nodes.full.body] {
                        Text::set_text(ui, body.title, &manga.title);
                    }
                    s.preferences.last_chapters.get(&s.media.key).copied()
                };
                let online = {
                    let s = r.0.borrow();
                    let linked = !manga.chapters.is_empty();
                    s.preferences.last_read_online(media, linked).cloned()
                };
                if let Some(saved) = online {
                    let mut s = r.0.borrow_mut();
                    let filter = provider_preferences::title_filter(&s.cx.settings.borrow());
                    let request = Request::Resume(saved, filter);
                    s.start_online = true;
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
        let missing = wanted
            .filter(|chapter| !manga.chapters.contains_key(chapter) && !manga.chapters.is_empty());
        let chapter = wanted
            .filter(|chapter| manga.chapters.contains_key(chapter))
            .or_else(|| manga.chapters.keys().next().copied());
        {
            let mut s = self.0.borrow_mut();
            s.manga = Some(manga);
            s.start_online = false;
        }
        if let Some(chapter) = missing {
            self.set_active(ui, None, 0);
            self.open_gap(ui, chapter);
        } else if let Some(chapter) = chapter {
            self.local_chapter(ui, chapter, None);
        } else {
            self.set_active(ui, None, 0);
        }
        self.panel(ui);
    }

    /// Offers to link a chapter in place of the page.
    fn open_gap(&self, ui: &mut Ui, chapter: u32) {
        {
            let mut s = self.0.borrow_mut();
            s.gap = Some(Gap::Unlinked(chapter));
            s.link_number = chapter.to_string();
        }
        self.tick(ui);
    }

    /// Opens the sources dialog.
    fn show_sources(&self, ui: &mut Ui) {
        {
            let mut s = self.0.borrow_mut();
            s.source_panel = true;
        }
        self.panel(ui);
        self.tick(ui);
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
            s.gap = None;
            s.source_gone = false;
            s.source_panel = false;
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
        if s.source_panel || s.active.is_none() || s.gap.is_some() || s.cx.modals.is_open() {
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
        self.follow_sources(ui);
        self.autoscroll_step(ui);
        let save;
        let request;
        let activity;
        {
            let mut s = self.0.borrow_mut();
            let mut view = s.view.take().unwrap();
            let viewport = view.viewport;
            let window = ui.window_size();
            let reading = s.active.is_some() && s.gap.is_none();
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
            let reading = match &s.active {
                Some(Active::Local { chapter, .. }) => Some((*chapter, false)),
                Some(Active::Online(release))
                    if !s.cx.settings.borrow().look.online_progress_off =>
                {
                    // Without a number, it only counts as having started.
                    Some((release.number.unwrap_or(0), true))
                }
                _ => None,
            };
            activity = match (reading, view.activity(ui)) {
                (Some((chapter, online)), Some(finished)) if s.id <= i32::MAX as u32 => {
                    let next = progress::Activity {
                        chapter,
                        finished,
                        online,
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
                            s.source_gone = matches!(
                                &s.active,
                                Some(Active::Local { source, .. }) if !source.path.exists()
                            );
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
        // A chapter whose files are gone says so in place of the page.
        if !s.source_gone {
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
                nodes.full.notes.status,
                nodes.full.notes.retry_progress,
                nodes.full.notes.retry_preferences,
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
        let noted = !status.is_empty() || progress || preferences;
        if status_changed {
            if let Some(open) = &s.sources {
                open.set_note(ui, &status);
            }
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
            Text::set_text(ui, n.full.chapter, &position);
            Text::set_text(ui, n.full.count, &total);
            Text::set_text(ui, n.side_panel.count, &total.replace(' ', ""));
            let caption = if total.is_empty() {
                tr("reader_page_2").to_owned()
            } else {
                format!("{} {total}", tr("reader_page_2"))
            };
            for button in [n.side_panel.body.page_button, n.full.body.page_button] {
                button.set_text(ui, &caption);
            }
            Text::set_text(ui, n.full.number, &caption);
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
            let n = s.nodes.as_ref().unwrap();
            for slider in [
                &n.side_panel.body.slider,
                &n.full.body.slider,
                &n.full.slider,
            ] {
                slider.set_value(ui, fraction);
            }
            s.slider_key = (s.page, count);
        }

        // What replaces the page: loading, a failed page, or a chapter to link.
        let card = s.card();
        let card_changed = card != s.card;
        s.card = card;

        s.noted = noted;
        drop(s);
        if card_changed {
            self.draw_card(ui, card);
        }
        self.refresh_side(ui);
        // A new message must be seen even if the mouse rests.
        if announce {
            self.wake(ui);
        }
        self.refresh_full(ui);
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
        if std::mem::take(&mut s.source_gone) {
            s.failed.clear();
        } else if s.failed.remove(&page).is_none() {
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
            s.gap = None;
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
        if self.leave_gap(ui, forward) {
            return;
        }
        let next = if forward {
            (page + 1 < active.count()).then_some(page + 1)
        } else {
            page.checked_sub(1)
        };
        if let Some(next) = next {
            self.jump_to(ui, next);
            return;
        }
        self.step_chapter(ui, forward, if forward { Land::Start } else { Land::End });
    }

    /// While something stands in for the page, going back returns to it and there is nothing
    /// further on. False if the page is shown.
    fn leave_gap(&self, ui: &mut Ui, forward: bool) -> bool {
        let (gap, page) = {
            let s = self.0.borrow();
            (s.gap, s.page)
        };
        if gap.is_none() {
            return false;
        }
        if !forward {
            self.jump_to(ui, page);
        }
        true
    }

    // Moves to the neighbouring chapter.
    fn step_chapter(&self, ui: &mut Ui, forward: bool, land: Land) {
        let active = {
            let s = self.0.borrow();
            if s.source_panel {
                return;
            }
            s.active.clone()
        };
        if active.is_none() || self.leave_gap(ui, forward) {
            return;
        }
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
                            match land {
                                Land::Start => Some(0),
                                Land::End => Some(source.page_count.saturating_sub(1)),
                                Land::Saved => None,
                            },
                        )
                    });
                if let Some((chapter, page)) = next {
                    self.local_chapter(ui, chapter, page);
                } else if forward {
                    let gap = {
                        let s = self.0.borrow();
                        card::after(chapter, s.manga.as_ref().and_then(|manga| manga.total))
                    };
                    match gap {
                        Gap::Unlinked(next) => self.open_gap(ui, next),
                        Gap::End => {
                            self.0.borrow_mut().gap = Some(gap);
                            self.tick(ui);
                        }
                    }
                }
            }
            Some(Active::Online(release)) => {
                if let Some(request) = release.adjacent(forward) {
                    self.online_step(ui, release, request, land);
                }
            }
            None => {}
        }
    }

    /// Resolves the neighbouring online chapter and opens it straight away when it
    /// only needs image hosts the open chapter was already allowed to use.
    fn online_step(&self, ui: &mut Ui, current: Release, request: Request, land: Land) {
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
                    let last = next.pages.len() - 1;
                    let page = match land {
                        Land::Start => 0,
                        Land::End => last,
                        Land::Saved => r.0.borrow().saved_page(&next),
                    };
                    r.set_active(ui, Some(Active::Online(next)), page);
                }
                other => {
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
                let moved = self.0.borrow().gap.is_none()
                    && self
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
            Key::Character(key) if key.eq_ignore_ascii_case("h") && !event.repeat => {
                if self.fullscreen() {
                    self.pin(ui);
                } else {
                    self.toggle_side(ui);
                }
            }
            Key::Named(NamedKey::F11) if !event.repeat => self.toggle_fullscreen(ui),
            _ => {}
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
            s.note.clear();
        }
        self.panel(ui);
        self.tick(ui);
        self.focus_view(ui);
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
        if let Some((chapter, expected)) = self.link_target(ui) {
            self.pick_source(ui, chapter, expected, kind, true);
        }
    }

    /// Links a chapter that has no usable link, so there is nothing to confirm.
    fn link_chapter(&self, ui: &mut Ui, chapter: u32, kind: SourceKind) {
        let expected = {
            let s = self.0.borrow();
            let Some(manga) = &s.manga else { return };
            manga.chapters.get(&chapter).cloned()
        };
        self.pick_source(ui, chapter, expected, kind, false);
    }

    fn pick_source(
        &self,
        ui: &mut Ui,
        chapter: u32,
        expected: Option<LocalManga>,
        kind: SourceKind,
        confirm: bool,
    ) {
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
                let confirm = confirm && expected.is_some();
                let edit = LinkEdit {
                    chapter,
                    expected,
                    selected,
                };
                if confirm {
                    r.ask(ui, edit);
                } else {
                    r.edit_link(ui, edit);
                }
            },
        );
    }

    /// egui's "Remove selected chapter": confirm unlinking the chapter now open.
    fn remove_current(&self, ui: &mut Ui) {
        let chapter = match &self.0.borrow().active {
            Some(Active::Local { chapter, .. }) => *chapter,
            _ => return,
        };
        self.0.borrow_mut().link_number = chapter.to_string();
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
        self.ask(
            ui,
            LinkEdit {
                chapter,
                expected,
                selected: None,
            },
        );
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

    fn search(&self, ui: &mut Ui, provider: Choice, query: &str) {
        let query = query.trim();
        if query.is_empty() || query.chars().count() > 256 || query.chars().any(char::is_control) {
            self.0.borrow_mut().note = tr("rd_title_length").into();
            self.status(ui);
            return;
        }
        let filter = provider_preferences::title_filter(&self.0.borrow().cx.settings.borrow());
        self.browse_task(ui, Request::Search(provider, query.into(), filter));
    }

    fn approve(&self, ui: &mut Ui, release: Release) {
        let page = {
            let mut s = self.0.borrow_mut();
            if s.work {
                return;
            }
            s.browse = release.browse_back.as_deref().cloned();
            s.saved_page(&release)
        };
        self.set_active(ui, Some(Active::Online(release)), page);
    }
}

impl State {
    /// Whether the reader is, or is about to be, on an online chapter.
    fn is_online(&self) -> bool {
        match &self.active {
            Some(active) => matches!(active, Active::Online(_)),
            None => self.start_online,
        }
    }

    /// Where an online chapter was left.
    fn saved_page(&self, release: &Release) -> usize {
        let saved = self.preferences.online_positions.get(&release.key);
        saved.copied().unwrap_or(0).min(release.pages.len() - 1)
    }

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
                self.preferences.read_locally(self.media, *chapter);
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
