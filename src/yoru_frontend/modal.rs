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
    widgets::{ButtonStyle, DropdownHandle, ScrollArea, ScrollAreaHandle},
};

use zanui::backend::settings::{MotionPreference, Settings};

use crate::yoru_frontend::controls::Button;

use super::{CLEAR, accent, motion};

const WIDTH: f32 = 460.0;
const MARGIN: f32 = 12.0;
const DANGER: Color = Color::rgb(245, 115, 115);
/// Where a fitted panel waits, laid out but out of sight, until it has been measured.
const PARKED: Vec2 = Vec2::new(-20000.0, -20000.0);
const SCRIM: Color = Color::rgba(0, 0, 0, 96);

#[derive(Clone, Copy)]
enum Presentation {
    Standard,
    /// A standard dialog whose height follows its content, up to the requested size.
    Fitted,
    Menu,
    CommandPalette,
    /// A full-page panel with its own header, used by the welcome flow.
    Page,
}

impl Presentation {
    fn position(self, window: Vec2, anchor: Option<Area>, size: Vec2) -> Area {
        let mut area = placement(window, anchor, size);
        if matches!(self, Self::CommandPalette) {
            area.pos = Vec2::new(area.pos.x(), area.pos.y().min(96.0).max(MARGIN));
        }
        area
    }
}

#[derive(Clone)]
pub(super) struct Host {
    root: NodeId,
    active: Rc<RefCell<Option<Dialog>>>,
    settings: Option<Rc<RefCell<Settings>>>,
}

#[derive(Clone)]
pub(super) struct Dialog {
    root: NodeId,
    pub(super) body: ScrollAreaHandle,
    pub(super) footer: NodeId,
    pub(super) leading: Option<NodeId>,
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
            settings: None,
        }
    }

    pub(super) fn with_settings(mut self, settings: Rc<RefCell<Settings>>) -> Self {
        self.settings = Some(settings);
        self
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

    /// A standard dialog with its own width, for content that needs side-by-side layout.
    pub(super) fn show_wide(
        &self,
        ui: &mut Ui,
        title: &str,
        width: f32,
        preferred_height: f32,
    ) -> Dialog {
        self.present(
            ui,
            None,
            title,
            Vec2::new(width, preferred_height),
            Presentation::Fitted,
        )
    }

    pub(super) fn show(
        &self,
        ui: &mut Ui,
        anchor: Option<Area>,
        title: &str,
        preferred_height: f32,
    ) -> Dialog {
        self.present(
            ui,
            anchor,
            title,
            Vec2::new(WIDTH, preferred_height),
            Presentation::Standard,
        )
    }

    /// A large, borderless-chrome panel over the whole window. Its header goes in `leading`.
    pub(super) fn page(&self, ui: &mut Ui, width: f32, height: f32) -> Dialog {
        self.present(ui, None, "", Vec2::new(width, height), Presentation::Page)
    }

    pub(super) fn popover(&self, ui: &mut Ui, anchor: Area, title: &str, size: Vec2) -> Dialog {
        self.present(ui, Some(anchor), title, size, Presentation::Standard)
    }

    pub(super) fn menu(&self, ui: &mut Ui, anchor: Area, size: Vec2) -> Dialog {
        self.present(ui, Some(anchor), "", size, Presentation::Menu)
    }

    pub(super) fn command_palette(&self, ui: &mut Ui, title: &str) -> (Dialog, NodeId) {
        let dialog = self.present(
            ui,
            None,
            title,
            Vec2::new(552.0, 560.0),
            Presentation::CommandPalette,
        );
        let leading = dialog
            .leading
            .expect("command palette has a fixed search row");
        (dialog, leading)
    }

    fn present(
        &self,
        ui: &mut Ui,
        anchor: Option<Area>,
        title: &str,
        size: Vec2,
        presentation: Presentation,
    ) -> Dialog {
        self.close(ui);
        ui.blur();
        let mut window = ui.window_size();
        // Before the first frame there is no window size yet; lay out for a typical desktop.
        if window.x() < 1.0 || window.y() < 1.0 {
            window = Vec2::new(1280.0, 800.0);
        }
        let area = presentation.position(window, anchor, size);
        let palette = matches!(presentation, Presentation::CommandPalette);
        let menu = matches!(presentation, Presentation::Menu);
        let page = matches!(presentation, Presentation::Page);
        let fit = !palette && !page;
        // The setup page swaps steps in place, so it never fades or slides in.
        let animate = !page
            && !self
            .settings
            .as_ref()
            .is_some_and(|settings| settings.borrow().motion == MotionPreference::Reduced);
        let scrim = if page {
            theme::background()
        } else if anchor.is_some() {
            CLEAR
        } else {
            SCRIM
        };
        let progress = Rc::new(Cell::new(if animate { 0.0 } else { 1.0 }));
        let mut dialog = None;
        ui.child_of(self.root, |ui| {
            let mut backdrop =
                Frame::new(Size::Fill, Size::Fill, if animate { CLEAR } else { scrim })
                    .block_input(true);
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
                        opaque_surface(),
                    )
                    .at(if fit {
                        PARKED
                    } else {
                        entrance_position(area, window, progress.get())
                    })
                    .radius(if menu {
                        8
                    } else if page {
                        24
                    } else if anchor.is_some() {
                        12
                    } else {
                        16
                    })
                    .border(1.0, theme::border())
                    .shadow(Vec2::new(0.0, 6.0), 20.0, Color::rgba(0, 0, 0, 48))
                    .block_input(true),
                );
                ui.child_of(panel, |ui| {
                    ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Fill)
                            .padding(if menu {
                                8.0
                            } else if page {
                                28.0
                            } else {
                                16.0
                            })
                            .gap(if menu { 0.0 } else { 10.0 }),
                        |ui| {
                            if !menu && !page {
                                ui.stack(
                                    StackLayout::horizontal(Size::Fill, Size::Auto)
                                        .align(Align::Center)
                                        .gap(12.0),
                                    |ui| {
                                        theme::text(title)
                                            .font_size(19.0)
                                            .width(Size::Fill)
                                            .max_lines(1)
                                            .ellipsis()
                                            .selectable(false)
                                            .build(ui);
                                        let host = self.clone();
                                        Button::new(
                                            if palette { "Esc" } else { "×" },
                                            if palette { 40.0 } else { 28.0 },
                                            30.0,
                                        )
                                        .style(if palette {
                                            theme::button()
                                        } else {
                                            close_style()
                                        })
                                        .on_click(move |ui| host.cancel(ui))
                                        .build(ui);
                                    },
                                );
                            }
                            let leading = if palette || page {
                                Some(
                                    ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |_| {}),
                                )
                            } else {
                                if !menu {
                                    divider(ui);
                                }
                                None
                            };
                            let body = ScrollArea::new(Size::Fill, Size::Fill)
                                .padding(Padding {
                                    right: if palette {
                                        4.0
                                    } else if menu || fit {
                                        0.0
                                    } else {
                                        12.0
                                    },
                                    ..Padding::ZERO
                                })
                                .gap(if palette || menu { 4.0 } else { 8.0 })
                                .scroll_bar(true)
                                .build(ui, |_| {});
                            if !menu {
                                divider(ui);
                            }
                            let footer = ui.stack(
                                StackLayout::vertical(Size::Fill, Size::Auto).gap(7.0),
                                |_| {},
                            );
                            dialog = Some(Dialog {
                                root,
                                body,
                                footer,
                                leading,
                                field_width: (area.size.x()
                                    - if page {
                                        68.0
                                    } else if palette {
                                        32.0
                                    } else {
                                        44.0
                                    })
                                    .max(1.0),
                                busy: Rc::default(),
                                dropdown: Rc::default(),
                            });
                        },
                    );
                });
                let mut last = (window, progress.get());
                let fitted = Rc::new(Cell::new(size.y()));
                let mut settled = !fit;
                let mut placed = !fit;
                let mut frames = 0_u8;
                let body_node = dialog.as_ref().map(|dialog: &Dialog| dialog.body.root);
                if animate {
                    motion::modal(
                        ui,
                        panel,
                        root,
                        scrim,
                        progress.clone(),
                        self.settings.clone(),
                    );
                }
                ui.on_update(panel, move |ui, id| {
                    if fit
                        && let Some(body) = body_node
                        && let Some(frame) = ui.frame_mut(body)
                    {
                        let geometry = frame.geometry;
                        drop(frame);
                        let viewport = geometry.size.y();
                        if viewport > 0.0 && geometry.content.y() > 0.0 {
                            let want = (fitted.get() - viewport + geometry.content.y())
                                .clamp(1.0, if menu { ui.window_size().y() * 0.9 } else { size.y() });
                            if (want - fitted.get()).abs() > 0.5 {
                                fitted.set(want);
                                last.0 = Vec2::ZERO;
                            } else {
                                settled = true;
                            }
                        }
                    }
                    // Stay hidden until the first measurement so the panel never flashes at full size.
                    frames = frames.saturating_add(1);
                    if !settled && frames > 4 {
                        settled = true;
                    }
                    // A hidden frame is never laid out, so the panel waits off-screen instead.
                    if settled && !placed {
                        placed = true;
                        last.0 = Vec2::ZERO;
                    }
                    if !placed {
                        return;
                    }
                    let next = (ui.window_size(), progress.get());
                    if last == next {
                        return;
                    }
                    last = next;
                    let (window, progress) = next;
                    let area = presentation.position(window, anchor, Vec2::new(size.x(), fitted.get()));
                    if let Some(mut panel) = ui.frame_mut(id) {
                        panel.geometry.offset = entrance_position(area, window, progress);
                        panel.geometry.set_px(area.size.x(), area.size.y());
                    }
                });
            });
        });
        let dialog = dialog.expect("modal host exists");
        *self.active.borrow_mut() = Some(dialog.clone());
        dialog
    }
}

fn entrance_position(area: Area, window: Vec2, progress: f32) -> Vec2 {
    area.pos + motion::modal_offset(progress, window.y() - area.end().y() - MARGIN)
}

fn placement(window: Vec2, anchor: Option<Area>, size: Vec2) -> Area {
    let width = size.x().min((window.x() - MARGIN * 2.0).max(1.0));
    let height = size.y().min((window.y() - MARGIN * 2.0).max(1.0));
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

pub(super) fn opaque_surface() -> Color {
    let [r, g, b, _] = theme::surface().get_color();
    let byte = |value: f32| (value * 255.0).round() as u8;
    Color::rgb(byte(r), byte(g), byte(b))
}

pub(super) fn close_style() -> ButtonStyle {
    ButtonStyle {
        background: CLEAR,
        hover: theme::alpha(theme::accent(), 25),
        text: theme::muted(),
        border_width: 0.0,
        font_size: 21.0,
        ..theme::button()
    }
}

fn divider(ui: &mut Ui) {
    ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));
}

pub(super) fn primary(text: &str, width: f32) -> Button {
    Button::new(text, width, theme::ACTION_HEIGHT)
        .style(primary_style())
        .without_press_ink()
}

pub(super) fn primary_style() -> ButtonStyle {
    let color = accent();
    ButtonStyle {
        background: color,
        hover: color.lerp(theme::foreground(), 0.15),
        text: theme::on_color(color),
        border_color: color,
        ..theme::button()
    }
}

pub(super) fn danger(text: &str, width: f32) -> Button {
    Button::new(text, width, theme::ACTION_HEIGHT).style(danger_style(13.0))
}

fn danger_style(font_size: f32) -> ButtonStyle {
    ButtonStyle {
        background: theme::button().background,
        hover: theme::button().hover,
        text: DANGER,
        border_color: DANGER,
        border_width: 1.0,
        radius: theme::CONTROL_RADIUS,
        font_size,
        ..ButtonStyle::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_palette_sits_near_the_top_but_remains_inside_a_short_window() {
        let size = Vec2::new(552.0, 560.0);
        let desktop = Presentation::CommandPalette.position(Vec2::new(1568.0, 900.0), None, size);
        assert_eq!(desktop.pos, Vec2::new(508.0, 96.0));
        let compact = Presentation::CommandPalette.position(Vec2::new(500.0, 400.0), None, size);
        assert_eq!(compact.pos, Vec2::new(MARGIN, MARGIN));
        assert_eq!(compact.end(), Vec2::new(500.0 - MARGIN, 400.0 - MARGIN));
    }

    #[test]
    fn placement_opens_below_or_above_the_trigger_when_it_fits() {
        let window = Vec2::new(1000.0, 700.0);
        let anchor = |y| Area::new(Vec2::new(200.0, y), Vec2::new(70.0, 34.0));
        assert_eq!(
            placement(window, Some(anchor(100.0)), Vec2::new(WIDTH, 300.0)).pos,
            Vec2::new(200.0, 142.0)
        );
        assert_eq!(
            placement(window, Some(anchor(550.0)), Vec2::new(WIDTH, 300.0)).pos,
            Vec2::new(200.0, 242.0)
        );
    }

    #[test]
    fn tall_dialog_stays_inside_the_window() {
        let window = Vec2::new(1000.0, 700.0);
        let anchor = Area::new(Vec2::new(960.0, 650.0), Vec2::new(30.0, 34.0));
        let area = placement(window, Some(anchor), Vec2::new(WIDTH, 900.0));
        assert_eq!(area.size.y(), 676.0);
        assert!(area.pos.x() >= MARGIN && area.pos.y() >= MARGIN);
        assert!(area.end().x() <= window.x() - MARGIN && area.end().y() <= window.y() - MARGIN);
    }
}
