//! The controls beside the page: a full panel, or a narrow rail of icons.

use yoru::{
    NodeId, Ui,
    layout::{Align, StackLayout},
    raw_elements::frame::Frame,
    utils::{Icon, Size},
    widgets::{Panel, ScrollArea, SliderHandle, TooltipHandle},
};

use zanui::backend::settings::{Backdrop, Look};

use super::{CLEAR, DirectionHint, Fit, Land, Reader, theme, tr};
use crate::yoru_frontend::{
    action_button,
    controls::{Button, ButtonHandle},
    workspace,
};

pub(super) const WIDTH: f32 = 256.0;
const PADDING: f32 = 12.0;
const COLUMN: f32 = WIDTH - 2.0 * PADDING;
const RAIL: f32 = 54.0;
pub(super) const ICON: f32 = 38.0;

pub(super) struct Side {
    pub(super) full: NodeId,
    pub(super) rail: NodeId,
    /// The page number in the rail.
    pub(super) count: NodeId,
    pub(super) body: Body,
}

/// What changes in a full panel. There is one beside the page and one over it in fullscreen.
pub(super) struct Body {
    pub(super) title: NodeId,
    pub(super) selector: ButtonHandle,
    pub(super) page_button: ButtonHandle,
    pub(super) slider: SliderHandle,
    options: NodeId,
    /// Only for local chapters.
    remove: NodeId,
}

/// What the view controls show. They are drawn again when it changes.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Shown {
    online: bool,
    rtl: bool,
    fit: Fit,
    webtoon: bool,
    backdrop: Backdrop,
    click_off: bool,
    page_number: bool,
}

fn caption(ui: &mut Ui, text: &str) {
    theme::text(text)
        .font_size(11.0)
        .color(theme::muted())
        .selectable(false)
        .build(ui);
}

fn divider(ui: &mut Ui) {
    ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));
}

fn pair(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    ui.stack(
        StackLayout::horizontal(Size::Fill, Size::Auto).gap(8.0),
        content,
    );
}

impl Reader {
    pub(super) fn side(&self, ui: &mut Ui, hints: &mut Vec<DirectionHint>) -> Side {
        let (full, body) = self.full_panel(ui, hints, false);
        let mut count = full;
        let rail = Panel::new(Size::Px(RAIL), Size::Fill, theme::surface())
            .radius(theme::radius(12))
            .border(theme::border_width(), theme::border())
            .build(ui, |ui| {
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Fill)
                        .padding((RAIL - ICON) / 2.0)
                        .gap(8.0),
                    |ui| count = self.rail_body(ui, hints),
                );
            });
        Side {
            full,
            rail,
            count,
            body,
        }
    }

    pub(super) fn full_panel(
        &self,
        ui: &mut Ui,
        hints: &mut Vec<DirectionHint>,
        fullscreen: bool,
    ) -> (NodeId, Body) {
        let mut body = None;
        let panel = Panel::new(Size::Px(WIDTH), Size::Fill, theme::surface())
            .radius(theme::radius(12))
            .border(theme::border_width(), theme::border())
            .build(ui, |ui| {
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Fill)
                        .padding(PADDING)
                        .gap(12.0),
                    |ui| body = Some(self.side_body(ui, hints, fullscreen)),
                );
            });
        (panel, body.expect("reader side panel"))
    }

    fn side_body(&self, ui: &mut Ui, hints: &mut Vec<DirectionHint>, fullscreen: bool) -> Body {
        let mut title = None;
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .gap(8.0)
                .align(Align::Center),
            |ui| {
                self.icon(ui, Icon::ArrowLeft, tr("back"), Self::back);
                ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |ui| {
                    title = Some(
                        theme::text(tr("read_manga"))
                            .bold()
                            .font_size(15.0)
                            .width(Size::Fill)
                            .height(Size::Auto)
                            .max_lines(2)
                            .ellipsis()
                            .build(ui),
                    );
                });
                if fullscreen {
                    self.icon(ui, Icon::Pin, tr("reader_full_pin"), Self::pin);
                } else {
                    self.icon(
                        ui,
                        Icon::PanelLeft,
                        tr("reader_side_hide"),
                        Self::toggle_side,
                    );
                }
            },
        );
        divider(ui);
        let mut body = None;
        ScrollArea::new(Size::Fill, Size::Fill)
            .gap(8.0)
            .build(ui, |ui| {
                let half = (COLUMN - 8.0) / 2.0;
                caption(ui, tr("reader_side_chapter"));
                let selector = self.chapter_selector(ui, COLUMN);
                pair(ui, |ui| {
                    for right in [false, true] {
                        hints.push(DirectionHint {
                            tooltip: self.chapter_step_button(ui, right, half),
                            right,
                            chapter: true,
                        });
                    }
                });
                let remove = ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |ui| {
                    self.button(
                        ui,
                        tr("remove_selected_chapter"),
                        COLUMN,
                        Self::remove_current,
                    );
                });
                ui.frame(Frame::new(Size::Fill, Size::Px(4.0), CLEAR));
                caption(ui, tr("reader_page_2"));
                let r = self.clone();
                let page_button = action_button(tr("reader_page_2"), COLUMN)
                    .on_click(move |ui| r.page_dialog(ui))
                    .build(ui);
                pair(ui, |ui| {
                    for (right, title) in [(false, tr("page")), (true, tr("reader_page"))] {
                        hints.push(DirectionHint {
                            tooltip: self
                                .hinted(ui, title, half, "", move |r, ui| r.step_toward(ui, right)),
                            right,
                            chapter: false,
                        });
                    }
                });
                let slider = self.page_slider(ui, COLUMN);
                ui.frame(Frame::new(Size::Fill, Size::Px(4.0), CLEAR));
                caption(ui, tr("reading_options"));
                let options = ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(10.0),
                    |_| {},
                );
                body = Some((selector, page_button, slider, options, remove));
            });
        theme::text(tr("reader_keys"))
            .font_size(11.0)
            .color(theme::muted())
            .width(Size::Fill)
            .height(Size::Auto)
            .selectable(false)
            .build(ui);
        divider(ui);
        if fullscreen {
            self.button(ui, tr("exit_fullscreen"), COLUMN, Self::restore_fullscreen);
            self.button(ui, tr("source"), COLUMN, Self::show_sources);
        } else {
            let _ = self.hinted(
                ui,
                tr("fullscreen"),
                COLUMN,
                tr("expand_reader_to_the_available_viewport"),
                Self::toggle_fullscreen,
            );
            self.button(ui, tr("source"), COLUMN, Self::toggle_sources);
        }
        let (selector, page_button, slider, options, remove) = body.expect("reader controls");
        Body {
            title: title.expect("reader title"),
            selector,
            page_button,
            slider,
            options,
            remove,
        }
    }

    fn rail_body(&self, ui: &mut Ui, hints: &mut Vec<DirectionHint>) -> NodeId {
        self.icon(ui, Icon::ArrowLeft, tr("back"), Self::back);
        self.icon(
            ui,
            Icon::PanelRight,
            tr("reader_side_show"),
            Self::toggle_side,
        );
        divider(ui);
        for (icon, right) in [(Icon::ChevronLeft, false), (Icon::ChevronRight, true)] {
            hints.push(DirectionHint {
                tooltip: self.icon(ui, icon, "", move |r, ui| r.step_toward(ui, right)),
                right,
                chapter: false,
            });
        }
        let count = theme::text("")
            .font_size(10.0)
            .color(theme::muted())
            .width(Size::Fill)
            .height(Size::Px(14.0))
            .centered(true)
            .max_lines(1)
            .selectable(false)
            .build(ui);
        for (icon, right) in [(Icon::SkipBack, false), (Icon::SkipForward, true)] {
            hints.push(DirectionHint {
                tooltip: self.icon(ui, icon, "", move |r, ui| {
                    let forward = r.forward(right);
                    r.step_chapter(ui, forward, Land::Saved);
                }),
                right,
                chapter: true,
            });
        }
        self.icon(ui, Icon::List, tr("select_chapter"), Self::chapter_dialog);
        ui.frame(Frame::new(Size::Fill, Size::Fill, CLEAR));
        self.icon(
            ui,
            Icon::Maximize,
            tr("fullscreen"),
            Self::toggle_fullscreen,
        );
        self.icon(ui, Icon::FolderOpen, tr("source"), Self::toggle_sources);
        count
    }

    pub(super) fn icon(
        &self,
        ui: &mut Ui,
        icon: Icon,
        hint: &str,
        f: impl Fn(&Self, &mut Ui) + 'static,
    ) -> TooltipHandle {
        let r = self.clone();
        let button = Button::new("", ICON, ICON)
            .icon(icon)
            .on_click(move |ui| f(&r, ui))
            .build(ui);
        theme::tooltip(hint).attach(ui, button.root)
    }

    /// Switches between the panel and the rail, and remembers it.
    pub(super) fn toggle_side(&self, ui: &mut Ui) {
        self.change_look(ui, |look| look.reader_compact = !look.reader_compact);
    }

    pub(super) fn change_look(&self, ui: &mut Ui, change: impl FnOnce(&mut Look)) {
        let cx = self.0.borrow().cx.clone();
        let before = cx.settings.borrow().clone();
        let mut after = before.clone();
        change(&mut after.look);
        if let Err(error) = workspace::save_settings(&cx, &before, &after) {
            self.0.borrow_mut().note = error;
        }
        self.apply_mode(ui);
    }

    /// Draws the view controls of the panels again if something else changed them.
    pub(super) fn refresh_side(&self, ui: &mut Ui) {
        let (online, [beside, over], remove) = {
            let mut s = self.0.borrow_mut();
            let look = s.cx.settings.borrow().look.clone();
            let shown = Shown {
                online: s.is_online(),
                rtl: s.preferences.rtl,
                fit: s.preferences.fit,
                webtoon: s.preferences.webtoon_manga.contains(&s.media.key),
                backdrop: look.reader_backdrop,
                click_off: look.reader_click_off,
                page_number: look.reader_page_number,
            };
            if s.side_shown == Some(shown) {
                return;
            }
            s.side_shown = Some(shown);
            let n = s.nodes.as_ref().unwrap();
            let bodies = [&n.side_panel.body, &n.full.body];
            (
                shown.online,
                bodies.map(|body| body.options),
                bodies.map(|body| body.remove),
            )
        };
        for node in remove {
            if let Some(mut stack) = ui.stack_mut(node) {
                stack.visible = !online;
            }
        }
        ui.clear_children(beside);
        ui.child_of(beside, |ui| self.view_controls(ui, COLUMN));
        ui.clear_children(over);
        ui.child_of(over, |ui| {
            self.view_controls(ui, COLUMN);
            divider(ui);
            self.fullscreen_options(ui, COLUMN);
        });
    }
}
