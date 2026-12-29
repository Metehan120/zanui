use crate::yoru_frontend::theme::{self, Floating};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use yoru::{
    HookId, NodeId, Ui,
    layout::{Align, Padding, StackLayout},
    raw_elements::frame::Frame,
    states::SharedState,
    utils::{Area, Backdrop, Color, Font, Icon, Size, Vec2},
    widgets::{
        ButtonStyle, DropdownHandle, Menu, MenuHandle, MenuStyle, Modal, ModalHandle, ModalStyle,
        ScrollArea, ScrollAreaHandle,
    },
};

use crate::yoru_frontend::controls::Button;

use super::{CLEAR, accent, catalog::styled_text_block, i18n::tr};

const WIDTH: f32 = 460.0;
const MARGIN: f32 = 12.0;
/// Where a fitted panel waits, laid out but out of sight, until it has been measured.
const PARKED: Vec2 = Vec2::new(-20000.0, -20000.0);
/// Keeps content clear of the scrollbar, which Yoru draws over the last 8 px.
const GUTTER: f32 = 12.0;
// Above page motion, below the dropdowns that dialogs can open.
const LAYER: u16 = 96;
/// Above everything in a dialog, where each nested frame is a layer higher than its parent.
const OVER: u16 = LAYER + 84;

#[derive(Clone, Copy)]
enum Presentation {
    Standard,
    /// A standard dialog whose height follows its content, up to the requested size.
    Fitted,
    Menu,
    /// A panel that draws its own header, in `leading`, and has no lines.
    Panel,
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
    active: SharedState<Option<Dialog>>,
    choices: SharedState<Option<MenuHandle>>,
}

#[derive(Clone)]
pub(super) struct Dialog {
    surface: Surface,
    layout: Option<HookId>,
    pub(super) body: ScrollAreaHandle,
    pub(super) footer: NodeId,
    pub(super) leading: Option<NodeId>,
    pub(super) field_width: f32,
    pub(super) busy: Rc<Cell<bool>>,
    dropdowns: Rc<RefCell<Vec<DropdownHandle>>>,
}

#[derive(Clone)]
enum Surface {
    Native(ModalHandle),
    Positioned(NodeId),
}

impl Surface {
    fn root(&self) -> NodeId {
        match self {
            Self::Native(handle) => handle.root,
            Self::Positioned(root) => *root,
        }
    }

    fn remove(self, ui: &mut Ui) {
        match self {
            Self::Native(handle) => handle.remove(ui),
            Self::Positioned(root) => {
                ui.remove_element(root);
            }
        }
    }
}

impl Dialog {
    pub(super) fn track_dropdown(&self, dropdown: &DropdownHandle) {
        self.dropdowns.borrow_mut().push(dropdown.clone());
    }
}

impl Host {
    pub(super) fn new(ui: &mut Ui, root: NodeId) -> Self {
        Self {
            root,
            active: ui.add_state(None::<Dialog>),
            choices: ui.add_state(None::<MenuHandle>),
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.active.borrow().is_some()
            || self
                .choices
                .borrow()
                .as_ref()
                .is_some_and(MenuHandle::is_open)
    }

    pub(super) fn cancel(&self, ui: &mut Ui) {
        if self
            .choices
            .borrow()
            .as_ref()
            .is_some_and(MenuHandle::is_open)
        {
            self.close(ui);
            return;
        }
        let can_close = self.active.borrow().as_ref().is_some_and(|dialog| {
            !dialog.busy.get()
                && !dialog
                    .dropdowns
                    .borrow()
                    .iter()
                    .any(DropdownHandle::is_open)
        });
        if can_close {
            self.close(ui);
        }
    }

    pub(super) fn close(&self, ui: &mut Ui) {
        if let Some(menu) = self.choices.borrow_mut().take() {
            menu.close(ui);
        }
        let dialog = self.active.borrow_mut().take();
        if let Some(dialog) = dialog {
            for dropdown in dialog.dropdowns.take() {
                dropdown.close(ui);
            }
            if let Some(layout) = dialog.layout {
                ui.remove_on_layout(layout);
            }
            ui.blur();
            dialog.surface.remove(ui);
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

    /// A native menu for plain choices. Custom content still uses `menu`.
    pub(super) fn choose<const N: usize>(
        &self,
        ui: &mut Ui,
        anchor: NodeId,
        width: f32,
        labels: [&str; N],
        select: impl FnMut(&mut Ui, usize) + 'static,
    ) {
        self.choose_from(ui, anchor, None, width, labels, select);
    }

    pub(super) fn choose_at<'a>(
        &self,
        ui: &mut Ui,
        anchor: NodeId,
        point: Vec2,
        width: f32,
        labels: impl IntoIterator<Item = &'a str>,
        select: impl FnMut(&mut Ui, usize) + 'static,
    ) {
        self.choose_from(ui, anchor, Some(point), width, labels, select);
    }

    fn choose_from<'a>(
        &self,
        ui: &mut Ui,
        anchor: NodeId,
        point: Option<Vec2>,
        width: f32,
        labels: impl IntoIterator<Item = &'a str>,
        select: impl FnMut(&mut Ui, usize) + 'static,
    ) {
        self.close(ui);
        ui.blur();
        let (fill, glass) = theme::floating(Floating::Menu);
        let mut menu = labels
            .into_iter()
            .fold(Menu::new(width.min(ui.window_size().x())), Menu::item)
            .style(MenuStyle {
                background: fill,
                hover: theme::control_hover(),
                text: theme::foreground(),
                border_color: theme::border(),
                font_size: 14.0,
                item_height: 38.0,
                ..MenuStyle::default()
            })
            .on_select(select);
        if let Some(glass) = glass {
            menu = menu.backdrop(glass);
        }
        let menu = menu.build();
        if let Some(point) = point {
            menu.open_at(ui, point);
        } else {
            menu.open_below(ui, anchor);
        }
        if !menu.is_open() {
            return;
        }
        *self.choices.borrow_mut() = Some(menu.clone());
        // The native menu owns a separate root and closes itself on outside clicks.
        let choices = self.choices.id;
        let hook = Rc::new(Cell::new(None));
        let remove = hook.clone();
        hook.set(Some(ui.add_on_draw(move |ui| {
            if menu.is_open() && ui.root_of(anchor).is_some() {
                return;
            }
            menu.close(ui);
            if let Some(active) = ui.shared_state::<Option<MenuHandle>>(choices) {
                let mut active = active.borrow_mut();
                if active.as_ref().is_some_and(|menu| !menu.is_open()) {
                    active.take();
                }
            }
            if let Some(hook) = remove.take() {
                ui.remove_on_draw(hook);
            }
        })));
    }

    pub(super) fn menu(&self, ui: &mut Ui, anchor: Area, size: Vec2) -> Dialog {
        self.present(ui, Some(anchor), "", size, Presentation::Menu)
    }

    /// A popover without the usual title row and footer. Its header goes in `leading`.
    pub(super) fn panel(&self, ui: &mut Ui, anchor: Area, size: Vec2) -> Dialog {
        self.present(ui, Some(anchor), "", size, Presentation::Panel)
    }

    /// A dialog without the usual title row and lines. Its header goes in `leading`.
    pub(super) fn card(&self, ui: &mut Ui, size: Vec2) -> Dialog {
        self.present(ui, None, "", size, Presentation::Panel)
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
        let window = ui.window_size();
        let area = presentation.position(window, anchor, size);
        let palette = matches!(presentation, Presentation::CommandPalette);
        let menu = matches!(presentation, Presentation::Menu);
        let page = matches!(presentation, Presentation::Page);
        let panel_only = matches!(presentation, Presentation::Panel);
        let fit = !palette && !page;

        let scrim = if page {
            theme::background()
        } else if anchor.is_some() {
            CLEAR
        } else {
            theme::dim()
        };
        let native = anchor.is_none() && !palette;
        let width = Size::Px(area.size.x());
        let height = Size::Px(area.size.y());
        let radius = theme::radius(if page {
            24
        } else if menu || anchor.is_some() {
            12
        } else {
            16
        });
        let shadow = theme::shadow();
        let (fill, glass) = if page {
            // It is over nothing but the background.
            (opaque_surface(), None)
        } else if menu || anchor.is_some() {
            theme::floating(Floating::Menu)
        } else {
            theme::floating(Floating::Dialog)
        };
        let (surface, panel) = if native {
            let modal = Modal::new(width, height)
                .style(ModalStyle {
                    backdrop: scrim,
                    card: fill,
                    border_color: theme::border(),
                    border_width: theme::border_width(),
                    radius,
                    shadow,
                })
                .layer(LAYER)
                .open(true)
                // The host must be able to veto dismissal for busy dialogs and open dropdowns.
                .close_on_backdrop(false)
                .close_on_escape(false)
                .build(ui, |_| {});
            let card = modal.card;
            (Surface::Native(modal), card)
        } else {
            // Native Modal centers its card; anchored panels and the palette need custom placement.
            let mut backdrop = Frame::new(Size::Fill, Size::Fill, scrim).block_input(true);
            backdrop.geometry.layer = LAYER;
            let mut nodes = None;
            ui.child_of(self.root, |ui| {
                let root = ui.frame(backdrop);
                ui.child_of(root, |ui| {
                    let panel = ui.frame(
                        Frame::new(width, height, fill)
                            .at(if fit { PARKED } else { area.pos })
                            .radius(radius)
                            .border(theme::border_width(), theme::border())
                            .shadow(Vec2::new(0.0, 6.0), 20.0, shadow)
                            .block_input(true),
                    );
                    nodes = Some((Surface::Positioned(root), panel));
                });
            });
            nodes.expect("modal host exists")
        };
        set_glass(ui, panel, glass);
        let root = surface.root();
        let host = self.clone();
        if let Some(mut backdrop) = ui.frame_mut(root) {
            backdrop.set_on_click(move |ui, _| host.cancel(ui));
        }
        let mut dialog = None;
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
                    if !menu && !page && !panel_only {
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
                                if palette {
                                    Button::new("Esc", 40.0, 30.0).style(theme::button())
                                } else {
                                    Button::new("", 28.0, 30.0)
                                        .icon(Icon::X)
                                        .style(close_style())
                                }
                                .on_click(move |ui| host.cancel(ui))
                                .build(ui);
                            },
                        );
                    }
                    let leading = if palette || page || panel_only {
                        Some(ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |_| {}))
                    } else {
                        if !menu {
                            divider(ui);
                        }
                        None
                    };
                    let body = ScrollArea::new(Size::Fill, Size::Fill)
                        .padding(Padding {
                            // Fitted panels get theirs once they turn out to scroll.
                            right: if fit { 0.0 } else { GUTTER },
                            ..Padding::ZERO
                        })
                        .gap(if palette || menu { 4.0 } else { 8.0 })
                        .scroll_bar(true)
                        .build(ui, |_| {});
                    if !menu && !panel_only {
                        divider(ui);
                    }
                    let footer = ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Auto).gap(7.0),
                        |_| {},
                    );
                    dialog = Some(Dialog {
                        surface: surface.clone(),
                        layout: None,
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
                        dropdowns: Rc::default(),
                    });
                },
            );
        });
        let mut dialog = dialog.expect("modal card exists");
        let body = dialog.body.root;
        let content = dialog.body.content;
        let mut fitted = size.y();
        let mut gutter = !fit;
        dialog.layout = Some(ui.add_on_layout(move |ui| {
            let window = ui.window_size();
            let measured = if fit {
                ui.frame_mut(body).map(|body| body.geometry)
            } else {
                None
            };
            let Some(mut panel) = ui.frame_mut(panel) else {
                return;
            };
            let mut needed = 0.0;
            if let Some(body) = measured
                && body.size.y() > 0.0
                && body.content.y() > 0.0
            {
                let max = if menu { window.y() * 0.9 } else { size.y() };
                needed = panel.geometry.size.y() - body.size.y() + body.content.y();
                let want = needed.clamp(1.0, max.max(1.0));
                if (want - fitted).abs() > 0.5 {
                    fitted = want;
                }
            }
            let area = presentation.position(window, anchor, Vec2::new(size.x(), fitted));
            // Only dirty layout when dimensions or placement really change.
            if panel.geometry.width != Size::Px(area.size.x())
                || panel.geometry.height != Size::Px(area.size.y())
            {
                panel.geometry.set_px(area.size.x(), area.size.y());
            }
            if !native && panel.geometry.offset != area.pos {
                panel.geometry.offset = area.pos;
            }
            drop(panel);
            // Never taken back: the narrower content could fit again and flip between the two.
            if !gutter && needed > area.size.y() + 0.5 {
                gutter = true;
                if let Some(mut content) = ui.stack_mut(content) {
                    content.padding.right = GUTTER;
                }
            }
        }));
        *self.active.borrow_mut() = Some(dialog.clone());
        dialog
    }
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

/// A question over a dialog that has to stay, such as the welcome flow. It has a root of its own,
/// as `Host` shows one dialog at a time. `confirmed` is only called for `yes`.
pub(super) fn ask_over(
    ui: &mut Ui,
    title: &str,
    body: &str,
    yes: &str,
    mut confirmed: impl FnMut(&mut Ui) + 'static,
) {
    let width = 440.0_f32.min((ui.window_size().x() - MARGIN * 2.0).max(1.0));
    let (fill, glass) = theme::floating(Floating::Dialog);
    let modal = Modal::new(Size::Px(width), Size::Auto)
        .style(ModalStyle {
            backdrop: theme::dim(),
            card: fill,
            border_color: theme::border(),
            border_width: theme::border_width(),
            radius: theme::radius(16),
            shadow: theme::shadow(),
        })
        .layer(OVER)
        .open(true)
        .build(ui, |_| {});
    set_glass(ui, modal.card, glass);
    let dismissed = modal.clone();
    modal.set_on_close(move |ui| dismissed.remove(ui));
    ui.child_of(modal.card, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto)
                .padding(16.0)
                .gap(12.0),
            |ui| {
                theme::text(title)
                    .font_size(19.0)
                    .width(Size::Fill)
                    .selectable(false)
                    .build(ui);
                divider(ui);
                styled_text_block(ui, body, 14.0, |text| text.selectable(false));
                divider(ui);
                ui.stack(
                    StackLayout::horizontal(Size::Fill, Size::Auto).gap(8.0),
                    |ui| {
                        let cancelled = modal.clone();
                        cancel(ui, move |ui| cancelled.remove(ui));
                        let width = ui.text_width(yes, 13.0, Font::Default).unwrap_or(120.0) + 32.0;
                        let modal = modal.clone();
                        primary(yes, width)
                            .on_click(move |ui| {
                                modal.remove(ui);
                                confirmed(ui);
                            })
                            .build(ui);
                    },
                );
            },
        );
    });
}

fn set_glass(ui: &mut Ui, panel: NodeId, glass: Option<Backdrop>) {
    if let Some(mut panel) = ui.frame_mut(panel) {
        panel.backdrop = glass.map(Box::new);
    }
}

fn opaque_surface() -> Color {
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
        font_size: 14.0,
        ..theme::button()
    }
}

fn divider(ui: &mut Ui) {
    ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));
}

/// The way out of a question, as tall as the `primary` or `danger` button beside it.
pub(super) fn cancel(ui: &mut Ui, click: impl FnMut(&mut Ui) + 'static) {
    let label = tr("cancel");
    let width = ui.text_width(label, 13.0, Font::Default).unwrap_or(56.0);
    Button::new(label, width.ceil() + 32.0, theme::ACTION_HEIGHT)
        .style(theme::raised_button())
        .on_click(click)
        .build(ui);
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
        text: theme::danger(),
        border_color: theme::danger(),
        border_width: theme::border_width(),
        radius: theme::control_radius(),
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
