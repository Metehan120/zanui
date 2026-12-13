use crate::yoru_frontend::theme;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use yoru::{
    NodeId, Ui,
    layout::{Align, Padding, StackLayout},
    raw_elements::frame::Frame,
    utils::{Area, Color, Size, Vec2},
    widgets::{Button, ButtonStyle, DropdownHandle, ScrollArea, ScrollAreaHandle},
};

use super::{CLEAR, accent};

const WIDTH: f32 = 460.0;
const MARGIN: f32 = 12.0;
const DANGER: Color = Color::rgb(245, 115, 115);

#[derive(Clone)]
pub(super) struct Host {
    root: NodeId,
    active: Rc<RefCell<Option<Dialog>>>,
}

#[derive(Clone)]
pub(super) struct Dialog {
    root: NodeId,
    pub(super) body: ScrollAreaHandle,
    pub(super) footer: NodeId,
    pub(super) field_width: f32,
    pub(super) busy: Rc<Cell<bool>>,
    dropdown: Rc<RefCell<Option<DropdownHandle>>>,
}

impl Dialog {
    pub(super) fn track_dropdown(&self, dropdown: &DropdownHandle) {
        *self.dropdown.borrow_mut() = Some(dropdown.clone());
    }
}

impl Host {
    pub(super) fn new(root: NodeId) -> Self {
        Self {
            root,
            active: Rc::default(),
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.active.borrow().is_some()
    }

    pub(super) fn cancel(&self, ui: &mut Ui) {
        let can_close = self.active.borrow().as_ref().is_some_and(|dialog| {
            !dialog.busy.get()
                && !dialog
                    .dropdown
                    .borrow()
                    .as_ref()
                    .is_some_and(DropdownHandle::is_open)
        });
        if can_close {
            self.close(ui);
        }
    }

    pub(super) fn close(&self, ui: &mut Ui) {
        let dialog = self.active.borrow_mut().take();
        if let Some(dialog) = dialog {
            if let Some(dropdown) = dialog.dropdown.borrow_mut().take() {
                dropdown.close(ui);
            }
            ui.blur();
            ui.remove_element(dialog.root);
        }
    }

    pub(super) fn show(
        &self,
        ui: &mut Ui,
        anchor: Option<Area>,
        title: &str,
        preferred_height: f32,
    ) -> Dialog {
        self.close(ui);
        ui.blur();
        let window = ui.window_size();
        let area = placement(window, anchor, preferred_height);
        let mut dialog = None;
        ui.child_of(self.root, |ui| {
            let mut backdrop = Frame::new(Size::Fill, Size::Fill, CLEAR).block_input(true);
            // Above the page motion veil, below Yoru’s own dropdown popups.
            backdrop.geometry.layer = 96;
            let host = self.clone();
            backdrop.set_on_click(move |ui, _| host.cancel(ui));
            let root = ui.frame(backdrop);
            ui.child_of(root, |ui| {
                let panel = ui.frame(
                    Frame::new(
                        Size::Px(area.size.x()),
                        Size::Px(area.size.y()),
                        theme::alpha(theme::surface(), 242),
                    )
                    .at(area.pos)
                    .radius(16)
                    .border(1.0, theme::alpha(theme::foreground(), 28))
                    .shadow(Vec2::new(0.0, 8.0), 24.0, Color::rgba(0, 0, 0, 64))
                    .block_input(true),
                );
                ui.child_of(panel, |ui| {
                    ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Fill)
                            .padding(16.0)
                            .gap(10.0),
                        |ui| {
                            ui.stack(
                                StackLayout::horizontal(Size::Fill, Size::Auto)
                                    .align(Align::Center)
                                    .gap(12.0),
                                |ui| {
                                    let host = self.clone();
                                    Button::new("×", 28.0, 28.0)
                                        .style(danger_style(21.0))
                                        .on_click(move |ui| host.cancel(ui))
                                        .build(ui);
                                    theme::text(title)
                                        .font_size(20.0)
                                        .selectable(false)
                                        .build(ui);
                                },
                            );
                            divider(ui);
                            let body = ScrollArea::new(Size::Fill, Size::Fill)
                                .padding(Padding {
                                    right: 12.0,
                                    ..Padding::ZERO
                                })
                                .gap(8.0)
                                .scroll_bar(true)
                                .build(ui, |_| {});
                            divider(ui);
                            let footer = ui.stack(
                                StackLayout::vertical(Size::Fill, Size::Auto).gap(7.0),
                                |_| {},
                            );
                            dialog = Some(Dialog {
                                root,
                                body,
                                footer,
                                field_width: area.size.x() - 44.0,
                                busy: Rc::default(),
                                dropdown: Rc::default(),
                            });
                        },
                    );
                });
                let mut last_window = window;
                ui.on_update(panel, move |ui, id| {
                    let window = ui.window_size();
                    if last_window != window {
                        last_window = window;
                        let area = placement(window, anchor, preferred_height);
                        if let Some(mut panel) = ui.frame_mut(id) {
                            panel.geometry.offset = area.pos;
                            panel.geometry.set_px(area.size.x(), area.size.y());
                        }
                    }
                });
            });
        });
        let dialog = dialog.expect("modal host exists");
        *self.active.borrow_mut() = Some(dialog.clone());
        dialog
    }
}

fn placement(window: Vec2, anchor: Option<Area>, preferred_height: f32) -> Area {
    let width = WIDTH.min((window.x() - MARGIN * 2.0).max(1.0));
    let height = preferred_height.min((window.y() - MARGIN * 2.0).max(1.0));
    let right = (window.x() - width - MARGIN).max(MARGIN);
    let bottom = (window.y() - height - MARGIN).max(MARGIN);
    let size = Vec2::new(width, height);
    let Some(anchor) = anchor else {
        return Area::new((window - size) * 0.5, size);
    };
    let x = anchor.pos.x().clamp(MARGIN, right);
    let below = anchor.end().y() + 8.0;
    let above = anchor.pos.y() - height - 8.0;
    for y in [below, above] {
        if (MARGIN..=bottom).contains(&y) {
            return Area::new(Vec2::new(x, y), size);
        }
    }
    for x in [anchor.end().x() + 8.0, anchor.pos.x() - width - 8.0] {
        if (MARGIN..=right).contains(&x) {
            return Area::new(
                Vec2::new(
                    x,
                    (anchor.center().y() - height * 0.5).clamp(MARGIN, bottom),
                ),
                size,
            );
        }
    }
    Area::new(Vec2::new(x, below.clamp(MARGIN, bottom)), size)
}

fn divider(ui: &mut Ui) {
    ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));
}

pub(super) fn primary(text: &str, width: f32) -> Button {
    Button::new(text, width, 34.0).style(primary_style())
}

pub(super) fn primary_style() -> ButtonStyle {
    let color = accent();
    ButtonStyle {
        background: color,
        hover: color.lerp(theme::foreground(), 0.10),
        text: theme::on_color(color),
        border_color: color,
        ..theme::button()
    }
}

pub(super) fn danger(text: &str, width: f32) -> Button {
    Button::new(text, width, 34.0).style(danger_style(14.0))
}

fn danger_style(font_size: f32) -> ButtonStyle {
    ButtonStyle {
        background: theme::alpha(DANGER, 12),
        hover: theme::alpha(DANGER, 35),
        text: DANGER,
        border_color: theme::alpha(DANGER, 85),
        border_width: 1.0,
        radius: 7,
        font_size,
        ..ButtonStyle::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placement_opens_below_or_above_the_trigger_when_it_fits() {
        let window = Vec2::new(1000.0, 700.0);
        let anchor = |y| Area::new(Vec2::new(200.0, y), Vec2::new(70.0, 34.0));
        assert_eq!(
            placement(window, Some(anchor(100.0)), 300.0).pos,
            Vec2::new(200.0, 142.0)
        );
        assert_eq!(
            placement(window, Some(anchor(550.0)), 300.0).pos,
            Vec2::new(200.0, 242.0)
        );
    }

    #[test]
    fn tall_dialog_stays_inside_the_window() {
        let window = Vec2::new(1000.0, 700.0);
        let anchor = Area::new(Vec2::new(960.0, 650.0), Vec2::new(30.0, 34.0));
        let area = placement(window, Some(anchor), 900.0);
        assert_eq!(area.size.y(), 676.0);
        assert!(area.pos.x() >= MARGIN && area.pos.y() >= MARGIN);
        assert!(area.end().x() <= window.x() - MARGIN && area.end().y() <= window.y() - MARGIN);
    }
}
