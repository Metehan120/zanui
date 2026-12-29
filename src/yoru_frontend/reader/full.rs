//! Fullscreen: a clean page, with controls that slide in from the edges of the window.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use yoru::{
    NodeId, TaskId, Ui,
    layout::{Align, StackLayout},
    raw_elements::frame::{Frame, Shadow},
    utils::{Color, Cursor, Ease, Icon, Size, Vec2},
    widgets::{Panel, SliderHandle, SliderStyle, Text},
};
use zanui::backend::settings::Backdrop;

use super::{
    Active, CLEAR, DirectionHint, Land, Notes, Reader, Request, State,
    side::{self, Body},
    theme, tr,
};
use crate::yoru_frontend::{action_button, controls, modal, motion, workspace::backdrop_label};

/// Where the cursor is before it was ever seen.
pub(super) const NOWHERE: Vec2 = Vec2::splat(-1.0);

/// How long the cursor rests before it hides.
const REST: Duration = Duration::from_secs(2);
/// The same over the controls. The mouse may have left for another monitor.
const LONG_REST: Duration = Duration::from_secs(10);
const SLIDE: Duration = Duration::from_millis(170);
const NUMBER_STAYS: Duration = Duration::from_millis(1100);
const NUMBER_FADE: Duration = Duration::from_millis(300);
const TIPS_STAY: Duration = Duration::from_secs(9);

const MARGIN: f32 = 12.0;
/// How close to an edge the mouse brings out its controls, and how far off they stay.
const EDGE: f32 = 14.0;
const SLACK: f32 = 28.0;
const BAR_HEIGHT: f32 = 56.0;
const BAR_WIDTH: f32 = 860.0;
const CHAPTER_WIDTH: f32 = 130.0;
const COUNT_WIDTH: f32 = 72.0;
const NEXT: Vec2 = Vec2::new(260.0, 64.0);
const NOTICE_WIDTH: f32 = 440.0;
const TIPS: Vec2 = Vec2::new(420.0, 226.0);
const NUMBER: Vec2 = Vec2::new(200.0, 24.0);

/// A press that moves less than this, and is let go this soon, is a click.
const CLICK_SLOP: f32 = 4.0;
const CLICK_TIME: Duration = Duration::from_millis(400);

/// Something that slides between a place outside the window and one inside.
struct Slide {
    node: NodeId,
    /// Outside, inside.
    places: Cell<[Vec2; 2]>,
    amount: Cell<f32>,
    open: Cell<bool>,
    task: Cell<Option<TaskId>>,
}

impl Slide {
    fn new(node: NodeId, ui: &mut Ui, layer: u16) -> Rc<Self> {
        if let Some(mut frame) = ui.frame_mut(node) {
            frame.visible = false;
            frame.geometry.layer = layer;
            // Clicks beside its buttons must not reach the page.
            frame.blocks_input = true;
            frame.style.shadow = Some(Shadow {
                offset: Vec2::new(0.0, 4.0),
                blur: 24.0,
                color: Color::rgba(0, 0, 0, 110),
            });
        }
        Rc::new(Self {
            node,
            places: Cell::new([Vec2::ZERO; 2]),
            amount: Cell::new(0.0),
            open: Cell::new(false),
            task: Cell::new(None),
        })
    }

    fn place(&self, ui: &mut Ui, outside: Vec2, inside: Vec2) {
        self.places.set([outside, inside]);
        self.draw(ui, self.amount.get());
    }

    fn draw(&self, ui: &mut Ui, amount: f32) {
        self.amount.set(amount);
        let [outside, inside] = self.places.get();
        if let Some(mut frame) = ui.frame_mut(self.node) {
            frame.visible = amount > 0.0;
            frame.geometry.offset = outside + (inside - outside) * amount;
        }
    }

    fn aim(self: &Rc<Self>, ui: &mut Ui, open: bool, instant: bool) {
        if self.open.replace(open) == open && !instant {
            return;
        }
        if let Some(task) = self.task.take() {
            ui.cancel(task);
        }
        let (from, to) = (self.amount.get(), if open { 1.0 } else { 0.0 });
        if from == to {
            return;
        }
        if instant || controls::reduced_motion() {
            self.draw(ui, to);
            return;
        }
        let slide = self.clone();
        self.task.set(Some(ui.animate(
            self.node,
            SLIDE,
            Ease::Linear,
            move |ui, _, t| slide.draw(ui, from + (to - from) * motion::smoothstep(t)),
        )));
    }

    fn covers(&self, ui: &mut Ui, point: Vec2) -> bool {
        covers(ui, self.node, point)
    }
}

fn covers(ui: &mut Ui, node: NodeId, point: Vec2) -> bool {
    ui.frame_mut(node)
        .is_some_and(|frame| frame.visible && frame.geometry.area().contains(point))
}

pub(super) struct Full {
    side: Rc<Slide>,
    bar: Rc<Slide>,
    /// The chapter after this one, offered on its last page.
    next: Rc<Slide>,
    /// Explains the controls once.
    tips: Rc<Slide>,
    tips_content: NodeId,
    next_title: NodeId,
    notice: NodeId,
    number_frame: NodeId,
    number_task: Cell<Option<TaskId>>,
    window: Cell<Vec2>,
    /// What the page marks were last drawn for.
    shown: RefCell<String>,
    pub(super) body: Body,
    pub(super) notes: Notes,
    pub(super) chapter: NodeId,
    pub(super) count: NodeId,
    pub(super) slider: SliderHandle,
    pub(super) number: NodeId,
}

impl Full {
    /// Whether something at the point belongs to the controls rather than the page.
    pub(super) fn covers(&self, ui: &mut Ui, point: Vec2) -> bool {
        [&self.side, &self.bar, &self.next, &self.tips]
            .into_iter()
            .any(|slide| slide.covers(ui, point))
            || covers(ui, self.notice, point)
    }

    fn place(&self, ui: &mut Ui, window: Vec2, rtl: bool) {
        self.window.set(window);
        if let Some(mut side) = ui.frame_mut(self.side.node) {
            side.geometry.height = Size::Px((window.y() - 2.0 * MARGIN).max(0.0));
        }
        self.side.place(
            ui,
            Vec2::new(-side::WIDTH - 2.0 * SLACK, MARGIN),
            Vec2::splat(MARGIN),
        );

        let bar = bar_width(window);
        if let Some(mut frame) = ui.frame_mut(self.bar.node) {
            frame.geometry.width = Size::Px(bar);
        }
        let fixed = 3.0 * side::ICON + CHAPTER_WIDTH + COUNT_WIDTH + 5.0 * 10.0 + 18.0;
        let knob = SliderStyle::default().knob_size;
        self.slider.set_width(ui, (bar - fixed - knob).max(60.0));
        let x = (window.x() - bar) * 0.5;
        self.bar.place(
            ui,
            Vec2::new(x, window.y() + SLACK),
            Vec2::new(x, window.y() - MARGIN - BAR_HEIGHT),
        );

        // In the corner that the reading direction leads to, above the bar if they would meet.
        let lift = if x < NEXT.x() + 2.0 * MARGIN {
            BAR_HEIGHT + MARGIN
        } else {
            0.0
        };
        let y = window.y() - MARGIN - lift - NEXT.y();
        let (outside, inside) = if rtl {
            (-NEXT.x() - SLACK, MARGIN)
        } else {
            (window.x() + SLACK, window.x() - MARGIN - NEXT.x())
        };
        self.next
            .place(ui, Vec2::new(outside, y), Vec2::new(inside, y));

        let x = (window.x() - TIPS.x()) * 0.5;
        self.tips
            .place(ui, Vec2::new(x, -TIPS.y() - SLACK), Vec2::new(x, 72.0));

        for (node, at) in [
            (
                self.notice,
                Vec2::new((window.x() - NOTICE_WIDTH) * 0.5, MARGIN),
            ),
            // Where the bar hides it.
            (
                self.number_frame,
                Vec2::new(
                    (window.x() - NUMBER.x()) * 0.5,
                    window.y() - MARGIN - 8.0 - NUMBER.y(),
                ),
            ),
        ] {
            if let Some(mut frame) = ui.frame_mut(node) {
                frame.geometry.offset = at;
            }
        }
    }

    fn set_number_alpha(&self, ui: &mut Ui, alpha: f32) {
        if let Some(mut frame) = ui.frame_mut(self.number_frame) {
            frame.visible = alpha > 0.0;
        }
        let alpha = (255.0 * alpha) as u8;
        if let Some(mut text) = ui.text_mut(self.number) {
            text.style.color = Color::rgba(255, 255, 255, alpha);
            text.style.outline_color = Color::rgba(0, 0, 0, alpha);
        }
    }

    fn stop_number(&self, ui: &mut Ui) {
        if let Some(task) = self.number_task.take() {
            ui.cancel(task);
        }
    }

    /// Shows the page number, for a moment unless it is there to `stay`.
    fn show_number(self: &Rc<Self>, ui: &mut Ui, stay: bool) {
        self.stop_number(ui);
        self.set_number_alpha(ui, 1.0);
        if stay {
            return;
        }
        let full = self.clone();
        let wait = ui.after(self.number_frame, NUMBER_STAYS, move |ui, node| {
            full.number_task.take();
            if controls::reduced_motion() {
                full.set_number_alpha(ui, 0.0);
                return;
            }
            let fading = full.clone();
            full.number_task.set(Some(ui.animate(
                node,
                NUMBER_FADE,
                Ease::Linear,
                move |ui, _, t| fading.set_number_alpha(ui, 1.0 - t),
            )));
        });
        self.number_task.set(Some(wait));
    }
}

fn bar_width(window: Vec2) -> f32 {
    BAR_WIDTH.min(window.x() - 2.0 * MARGIN)
}

/// Whether the side panel and the bar are wanted with the mouse here. Open ones let it stray a
/// little before they close.
fn reach(cursor: Vec2, window: Vec2, side_open: bool, bar_open: bool) -> (bool, bool) {
    let (x, y) = (cursor.x(), cursor.y());
    if x < 0.0 || y < 0.0 {
        return (false, false);
    }
    let side = x <= EDGE || (side_open && x <= MARGIN + side::WIDTH + SLACK);
    let near_bar = y >= window.y() - MARGIN - BAR_HEIGHT - SLACK
        && (x - window.x() * 0.5).abs() <= bar_width(window) * 0.5 + SLACK;
    let bar = !side && (y >= window.y() - EDGE || (bar_open && near_bar));
    (side, bar)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Zone {
    Left,
    Middle,
    Right,
}

fn zone(x: f32, width: f32) -> Zone {
    if x < width / 3.0 {
        Zone::Left
    } else if x > width * 2.0 / 3.0 {
        Zone::Right
    } else {
        Zone::Middle
    }
}

pub(super) fn checkbox(
    ui: &mut Ui,
    width: f32,
    caption: &str,
    hint: &str,
    on: bool,
    change: impl FnMut(&mut Ui, bool) + 'static,
) {
    let check = theme::checkbox(caption, width)
        .checked(on)
        .on_change(change)
        .build(ui);
    theme::tooltip(hint).attach(ui, check.root);
}

impl State {
    fn webtoon(&self) -> bool {
        self.preferences.webtoon_manga.contains(&self.media.key)
    }

    /// The name of the chapter that follows the open one, if it can be opened.
    fn next_chapter(&self) -> Option<String> {
        match self.active.as_ref()? {
            Active::Local { chapter, .. } => {
                let chapters = &self.manga.as_ref()?.chapters;
                let (next, _) = chapters.range(chapter.checked_add(1)?..).next()?;
                Some(tr("rd_chapter_n").replace("{chapter}", &next.to_string()))
            }
            Active::Online(release) => match release.adjacent(true)? {
                Request::Resolve(_, _, _, chapter) => Some(chapter.label),
                _ => None,
            },
        }
    }
}

impl Reader {
    pub(super) fn fullscreen(&self) -> bool {
        self.0.borrow().transients.borrow().fullscreen.is_some()
    }

    fn full(&self) -> Rc<Full> {
        self.0.borrow().nodes.as_ref().unwrap().full.clone()
    }

    /// Builds the fullscreen controls, all hidden, over what the reader has already.
    pub(super) fn build_full(&self, ui: &mut Ui, hints: &mut Vec<DirectionHint>) -> Rc<Full> {
        let (side, body) = self.full_panel(ui, hints, true);

        let mut parts = None;
        let bar = Panel::new(Size::Px(BAR_WIDTH), Size::Px(BAR_HEIGHT), theme::surface())
            .radius(theme::radius(12))
            .border(theme::border_width(), theme::border())
            .build(ui, |ui| {
                ui.stack(
                    StackLayout::horizontal(Size::Fill, Size::Fill)
                        .padding(9.0)
                        .gap(10.0)
                        .align(Align::Center),
                    |ui| parts = Some(self.bar_body(ui, hints)),
                );
            });
        let (chapter, slider, count) = parts.expect("reader bar");

        let mut next_title = bar;
        let mut frame = Frame::new(Size::Px(NEXT.x()), Size::Px(NEXT.y()), theme::surface())
            .radius(theme::radius(12))
            .border(theme::border_width(), theme::border());
        frame.cursor = Some(Cursor::Click);
        frame.set_on_hover(|_, (mut style, _)| style.border_color = theme::accent());
        frame.set_on_leave(|_, (mut style, _)| style.border_color = theme::border());
        let r = self.clone();
        frame.set_on_click(move |ui, _| r.step_chapter(ui, true, Land::Saved));
        let next = ui.frame(frame);
        ui.child_of(next, |ui| {
            ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Fill)
                    .padding(12.0)
                    .gap(12.0)
                    .align(Align::Center),
                |ui| {
                    ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Auto).gap(3.0),
                        |ui| {
                            theme::text(tr("reader_full_next"))
                                .font_size(11.0)
                                .color(theme::muted())
                                .selectable(false)
                                .build(ui);
                            next_title = theme::text("")
                                .bold()
                                .font_size(14.0)
                                .width(Size::Fill)
                                .max_lines(1)
                                .ellipsis()
                                .selectable(false)
                                .build(ui);
                        },
                    );
                    theme::icon(Icon::SkipForward, 18.0, theme::accent()).build(ui);
                },
            );
        });

        let mut notes = None;
        let notice = Panel::new(Size::Px(NOTICE_WIDTH), Size::Auto, theme::surface())
            .radius(theme::radius(12))
            .border(theme::border_width(), theme::border())
            .build(ui, |ui| {
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto)
                        .padding(12.0)
                        .gap(8.0),
                    |ui| notes = Some(self.notes(ui)),
                );
            });
        if let Some(mut frame) = ui.frame_mut(notice) {
            frame.visible = false;
            frame.geometry.layer = 24;
            frame.blocks_input = true;
        }

        let mut tips_content = notice;
        let tips = Panel::new(Size::Px(TIPS.x()), Size::Px(TIPS.y()), theme::surface())
            .radius(theme::radius(12))
            .border(theme::border_width(), theme::border())
            .build(ui, |ui| {
                tips_content = ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Fill)
                        .padding(20.0)
                        .gap(13.0),
                    |_| {},
                );
            });

        // The page image sits several nested frames deep, so this goes well above it.
        let mut frame = Frame::new(Size::Px(NUMBER.x()), Size::Px(NUMBER.y()), CLEAR);
        frame.visible = false;
        frame.geometry.layer = 10;
        let number_frame = ui.frame(frame);
        let mut number = number_frame;
        ui.child_of(number_frame, |ui| {
            // White with a black outline reads over any page and backdrop.
            number = theme::text("")
                .width(Size::Fill)
                .height(Size::Fill)
                .centered(true)
                .color(Color::WHITE)
                .outline(1.0, Color::BLACK)
                .bold()
                .font_size(15.0)
                .selectable(false)
                .build(ui);
        });

        Rc::new(Full {
            next: Slide::new(next, ui, 16),
            bar: Slide::new(bar, ui, 32),
            side: Slide::new(side, ui, 44),
            tips: Slide::new(tips, ui, 60),
            tips_content,
            next_title,
            notice,
            number_frame,
            number_task: Cell::new(None),
            window: Cell::new(Vec2::ZERO),
            shown: RefCell::default(),
            body,
            notes: notes.expect("fullscreen notes"),
            chapter,
            count,
            slider,
            number,
        })
    }

    fn bar_body(
        &self,
        ui: &mut Ui,
        hints: &mut Vec<DirectionHint>,
    ) -> (NodeId, SliderHandle, NodeId) {
        let mut step = |ui: &mut Ui, icon, right| {
            hints.push(DirectionHint {
                tooltip: self.icon(ui, icon, "", move |r, ui| {
                    let forward = r.forward(right);
                    r.step_chapter(ui, forward, Land::Saved);
                }),
                right,
                chapter: true,
            });
        };
        step(ui, Icon::SkipBack, false);
        let chapter = theme::text(tr("no_chapter_selected"))
            .bold()
            .font_size(13.0)
            .width(Size::Px(CHAPTER_WIDTH))
            .max_lines(1)
            .ellipsis()
            .selectable(false)
            .build(ui);
        let slider = self.page_slider(ui, 300.0);
        let count = theme::text("")
            .font_size(13.0)
            .color(theme::muted())
            .width(Size::Px(COUNT_WIDTH))
            .centered(true)
            .max_lines(1)
            .selectable(false)
            .build(ui);
        step(ui, Icon::SkipForward, true);
        self.icon(
            ui,
            Icon::Minimize,
            tr("exit_fullscreen"),
            Self::restore_fullscreen,
        );
        (chapter, slider, count)
    }

    /// The settings of fullscreen alone.
    pub(super) fn fullscreen_options(&self, ui: &mut Ui, column: f32) {
        let look = self.0.borrow().cx.settings.borrow().look.clone();
        let r = self.clone();
        checkbox(
            ui,
            column,
            tr("reader_full_click"),
            tr("reader_full_click_hint"),
            !look.reader_click_off,
            move |ui, on| r.change_look(ui, |look| look.reader_click_off = !on),
        );
        let r = self.clone();
        checkbox(
            ui,
            column,
            tr("reader_full_number"),
            tr("reader_full_number_hint"),
            look.reader_page_number,
            move |ui, on| r.change_look(ui, |look| look.reader_page_number = on),
        );
        theme::text(tr("reader_full_backdrop"))
            .font_size(11.0)
            .color(theme::muted())
            .selectable(false)
            .build(ui);
        let third = ((column - 16.0) / 3.0).floor();
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto).gap(8.0),
            |ui| {
                for &backdrop in Backdrop::ALL {
                    let r = self.clone();
                    let button = if backdrop == look.reader_backdrop {
                        modal::primary(backdrop_label(backdrop), third)
                    } else {
                        action_button(backdrop_label(backdrop), third)
                    };
                    button
                        .on_click(move |ui| {
                            r.change_look(ui, |look| look.reader_backdrop = backdrop);
                        })
                        .build(ui);
                }
            },
        );
    }

    /// Shows either the panel beside the page or the bare fullscreen page.
    pub(super) fn apply_mode(&self, ui: &mut Ui) {
        let (viewport, card, fullscreen) = {
            let s = self.0.borrow();
            let fullscreen = s.transients.borrow().fullscreen.is_some();
            let look = s.cx.settings.borrow().look.clone();
            let n = s.nodes.as_ref().unwrap();
            for (id, visible) in [
                (n.side_panel.full, !fullscreen && !look.reader_compact),
                (n.side_panel.rail, !fullscreen && look.reader_compact),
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
            let backdrop = fullscreen.then(|| match look.reader_backdrop {
                Backdrop::Black => Color::BLACK,
                Backdrop::Gray => Color::hex(0x1C1C20),
                Backdrop::Theme => theme::background(),
            });
            let view = s.view.as_ref().unwrap();
            view.set_backdrop(ui, backdrop);
            if let Some(mut root) = ui.frame_mut(n.root) {
                root.style.color = backdrop.unwrap_or(CLEAR);
            }
            (view.viewport, s.card, fullscreen)
        };
        motion::after_layout(ui, viewport, |ui, viewport| ui.repaint(viewport));
        self.draw_card(ui, card);
        if !fullscreen {
            ui.set_cursor(Cursor::Normal);
            let full = self.full();
            for slide in [&full.side, &full.bar, &full.next, &full.tips] {
                slide.aim(ui, false, true);
            }
        }
        self.steer(ui);
        self.wake(ui);
        self.status(ui);
        self.focus_view(ui);
    }

    pub(super) fn toggle_fullscreen(&self, ui: &mut Ui) {
        if self.fullscreen() {
            self.restore_fullscreen(ui);
            return;
        }
        let sources = {
            let s = self.0.borrow();
            // The sources need the window, and are busy.
            if s.source_panel && s.work {
                return;
            }
            s.source_panel
        };
        if sources {
            self.toggle_sources(ui);
        }
        // If the window is already fullscreen, stay in it (as egui does) and remember to leave
        // it that way when the reader closes.
        let previous = ui.is_fullscreen();
        let tips = {
            let mut s = self.0.borrow_mut();
            s.transients.borrow_mut().fullscreen = Some(previous);
            s.pinned = false;
            !s.cx.settings.borrow().look.reader_tips_seen
        };
        ui.set_fullscreen(true);
        self.apply_mode(ui);
        if tips {
            self.show_tips(ui);
        }
    }

    pub(super) fn restore_fullscreen(&self, ui: &mut Ui) {
        let previous = self.0.borrow().transients.borrow_mut().fullscreen.take();
        if let Some(previous) = previous {
            self.0.borrow_mut().pinned = false;
            ui.set_fullscreen(previous);
            self.apply_mode(ui);
        }
    }

    /// Keeps the controls open, or lets them go again.
    pub(super) fn pin(&self, ui: &mut Ui) {
        {
            let mut s = self.0.borrow_mut();
            s.pinned = !s.pinned;
            if !s.pinned {
                // Also when the mouse is on them.
                s.cursor = NOWHERE;
            }
        }
        self.steer(ui);
        self.wake(ui);
    }

    /// Opens and closes the controls for where the mouse is.
    pub(super) fn steer(&self, ui: &mut Ui) {
        let (full, cursor, pinned) = {
            let s = self.0.borrow();
            // A dragged slider may lead the mouse anywhere.
            if s.transients.borrow().fullscreen.is_none()
                || s.held
                || s.cx.modals.is_open()
                || s.asking.is_some()
            {
                return;
            }
            (s.nodes.as_ref().unwrap().full.clone(), s.cursor, s.pinned)
        };
        let (side, bar) = reach(
            cursor,
            ui.window_size(),
            full.side.open.get(),
            full.bar.open.get(),
        );
        full.side.aim(ui, pinned || side, false);
        full.bar.aim(ui, pinned || bar, false);
    }

    /// Notes that the mouse is in use, and restarts the countdown to hide it.
    pub(super) fn wake(&self, ui: &mut Ui) {
        let was_idle = {
            let mut s = self.0.borrow_mut();
            s.moved = Instant::now();
            std::mem::take(&mut s.idle)
        };
        if was_idle {
            ui.set_cursor(Cursor::Normal);
            self.show_notice(ui);
        }
        self.arm_idle(ui, REST);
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
        let (rested, cursor, modal, full) = {
            let mut s = self.0.borrow_mut();
            s.idle_timer = false;
            if s.transients.borrow().fullscreen.is_none() {
                return;
            }
            let full = s.nodes.as_ref().unwrap().full.clone();
            (s.moved.elapsed(), s.cursor, s.cx.modals.is_open(), full)
        };
        if rested < REST {
            self.arm_idle(ui, REST - rested);
            return;
        }
        let over = full.covers(ui, cursor);
        if modal || (over && rested < LONG_REST) {
            self.arm_idle(ui, REST);
            return;
        }
        {
            let mut s = self.0.borrow_mut();
            s.idle = true;
            if over {
                s.cursor = NOWHERE;
            }
        }
        ui.set_cursor(Cursor::Hidden);
        self.steer(ui);
        self.show_notice(ui);
    }

    /// Messages show while the mouse is in use.
    fn show_notice(&self, ui: &mut Ui) {
        let (notice, visible) = {
            let s = self.0.borrow();
            let on = s.transients.borrow().fullscreen.is_some();
            (
                s.nodes.as_ref().unwrap().full.notice,
                on && s.noted && !s.idle,
            )
        };
        if let Some(mut frame) = ui.frame_mut(notice)
            && frame.visible != visible
        {
            frame.visible = visible;
        }
    }

    /// Brings the marks on a fullscreen page up to date: the number and the next chapter.
    pub(super) fn refresh_full(&self, ui: &mut Ui) {
        self.show_notice(ui);
        let window = ui.window_size();
        let full = self.full();
        let (on, rtl, stay, next) = {
            let s = self.0.borrow();
            let on =
                s.transients.borrow().fullscreen.is_some() && s.gap.is_none() && s.active.is_some();
            let rtl = s.preferences.rtl;
            let stay = s.cx.settings.borrow().look.reader_page_number;
            let key = format!("{on}{rtl}{stay}{}", s.text_key);
            if full.window.get() == window && *full.shown.borrow() == key {
                return;
            }
            full.shown.replace(key);
            let count = s.active.as_ref().map_or(0, Active::count);
            let last = on && count > 0 && s.page + 1 == count;
            let next = if last { s.next_chapter() } else { None };
            (on && count > 0, rtl, stay, next)
        };
        full.place(ui, window, rtl);

        if on {
            full.show_number(ui, stay);
        } else {
            full.stop_number(ui);
            full.set_number_alpha(ui, 0.0);
        }
        if let Some(title) = &next {
            Text::set_text(ui, full.next_title, title);
        }
        full.next.aim(ui, next.is_some(), !on);
    }

    pub(super) fn press(&self, ui: &mut Ui, cursor: Vec2) {
        let full = self.full();
        // The first click only puts the explanation away.
        if full.tips.open.get() {
            full.tips.aim(ui, false, false);
            self.0.borrow_mut().held = true;
            return;
        }
        let covered = full.covers(ui, cursor);
        let mut s = self.0.borrow_mut();
        s.held = true;
        s.press = None;
        if covered
            || s.transients.borrow().fullscreen.is_none()
            || s.cx.modals.is_open()
            || s.source_panel
            || s.active.is_none()
            || s.card.is_some()
            || s.asking.is_some()
        {
            return;
        }
        let viewport = s.view.as_ref().unwrap().viewport;
        let on_bar = ui.frame_mut(viewport).is_some_and(|frame| {
            use yoru::layout::Axis;
            let g = frame.geometry;
            let near = |start: f32, end: f32, at: f32| at >= start - 4.0 && at <= end + 4.0;
            g.thumb(Axis::Horizontal)
                .is_some_and(|thumb| near(thumb.pos.y(), thumb.end().y(), cursor.y()))
                || g.thumb(Axis::Vertical)
                    .is_some_and(|thumb| near(thumb.pos.x(), thumb.end().x(), cursor.x()))
        });
        if !on_bar {
            s.press = Some((cursor, Instant::now()));
        }
    }

    pub(super) fn release(&self, ui: &mut Ui, cursor: Vec2) {
        let (press, webtoon, turns) = {
            let mut s = self.0.borrow_mut();
            s.held = false;
            let turns = !s.cx.settings.borrow().look.reader_click_off;
            (s.press.take(), s.webtoon(), turns)
        };
        if let Some((start, at)) = press
            && at.elapsed() <= CLICK_TIME
            && (cursor - start).abs().max_element() <= CLICK_SLOP
        {
            match zone(cursor.x(), ui.window_size().x()) {
                Zone::Middle => return self.pin(ui),
                side if turns && !webtoon => self.step_toward(ui, side == Zone::Right),
                _ => {}
            }
        }
        self.steer(ui);
    }

    /// Explains the controls, the first time only.
    fn show_tips(&self, ui: &mut Ui) {
        let full = self.full();
        let (webtoon, turns) = {
            let s = self.0.borrow();
            let turns = !s.cx.settings.borrow().look.reader_click_off;
            (s.webtoon(), turns)
        };
        ui.clear_children(full.tips_content);
        ui.child_of(full.tips_content, |ui| {
            theme::text(tr("reader_full_title"))
                .bold()
                .font_size(16.0)
                .selectable(false)
                .build(ui);
            for (icon, key, shown) in [
                (Icon::PanelLeft, "reader_full_tip_left", true),
                (Icon::List, "reader_full_tip_bottom", true),
                (
                    Icon::ChevronRight,
                    "reader_full_tip_sides",
                    turns && !webtoon,
                ),
                (Icon::Pin, "reader_full_tip_middle", true),
                (Icon::Minimize, "reader_full_tip_leave", true),
            ] {
                if !shown {
                    continue;
                }
                ui.stack(
                    StackLayout::horizontal(Size::Fill, Size::Auto)
                        .gap(12.0)
                        .align(Align::Center),
                    |ui| {
                        theme::icon(icon, 16.0, theme::accent()).build(ui);
                        theme::text(tr(key))
                            .font_size(13.0)
                            .width(Size::Fill)
                            .height(Size::Auto)
                            .selectable(false)
                            .build(ui);
                    },
                );
            }
        });
        full.tips.aim(ui, true, false);
        let tips = full.tips.clone();
        ui.after(full.tips.node, TIPS_STAY, move |ui, _| {
            tips.aim(ui, false, false);
        });
        self.change_look(ui, |look| look.reader_tips_seen = true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Vec2 = Vec2::new(1920.0, 1080.0);

    #[test]
    fn controls_open_at_their_edge_and_close_away_from_it() {
        let at = |x, y, side, bar| reach(Vec2::new(x, y), WINDOW, side, bar);
        assert_eq!(at(960.0, 500.0, false, false), (false, false));
        assert_eq!(at(0.0, 500.0, false, false), (true, false));
        // Over the open panel, and past it.
        assert_eq!(at(200.0, 500.0, true, false), (true, false));
        assert_eq!(at(200.0, 500.0, false, false), (false, false));
        assert_eq!(at(400.0, 500.0, true, false), (false, false));
        assert_eq!(at(960.0, 1079.0, false, false), (false, true));
        assert_eq!(at(960.0, 1030.0, false, true), (false, true));
        assert_eq!(at(960.0, 1030.0, false, false), (false, false));
        assert_eq!(at(1800.0, 1030.0, false, true), (false, false));
        // A corner belongs to the panel, and an unknown place to nothing.
        assert_eq!(at(3.0, 1079.0, false, false), (true, false));
        assert_eq!(reach(NOWHERE, WINDOW, true, true), (false, false));
    }

    #[test]
    fn a_page_has_three_click_zones() {
        assert_eq!(zone(10.0, 900.0), Zone::Left);
        assert_eq!(zone(450.0, 900.0), Zone::Middle);
        assert_eq!(zone(890.0, 900.0), Zone::Right);
    }
}
