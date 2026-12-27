use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use yoru::{
    NodeId, TaskId, Ui,
    raw_elements::frame::Frame,
    utils::{Color, Cursor, Ease, Font, Icon, Size},
    widgets::{
        Button as NativeButton, ButtonHandle as NativeHandle, ButtonStyle, Toggle, ToggleHandle,
        ToggleStyle,
    },
};
use zanui::backend::settings::MotionPreference;

use super::{modal, theme};

thread_local! {
    static REDUCED: Cell<bool> = const { Cell::new(false) };
    static PRESS: Cell<Option<(NodeId, TaskId)>> = const { Cell::new(None) };
}

pub(super) fn set_motion(preference: MotionPreference) {
    REDUCED.set(preference == MotionPreference::Reduced);
}

pub(super) fn reduced_motion() -> bool {
    REDUCED.get()
}

pub(super) struct Button {
    native: NativeButton,
    style: ButtonStyle,
    click: Option<Box<dyn FnMut(&mut Ui)>>,
    press_ink: bool,
    enabled: bool,
}

impl Button {
    pub(super) fn new(label: &str, width: f32, height: f32) -> Self {
        Self {
            native: NativeButton::new(label, width, height),
            style: theme::button(),
            click: None,
            press_ink: true,
            enabled: true,
        }
    }

    pub(super) fn style(mut self, style: ButtonStyle) -> Self {
        self.style = style;
        self
    }

    /// An icon before the label, or alone when the label is empty.
    pub(super) fn icon(mut self, icon: Icon) -> Self {
        self.native = self.native.icon(icon);
        self
    }

    pub(super) fn disabled(mut self) -> Self {
        self.enabled = false;
        self
    }

    pub(super) fn without_press_ink(mut self) -> Self {
        self.press_ink = false;
        self
    }

    pub(super) fn on_click(mut self, f: impl FnMut(&mut Ui) + 'static) -> Self {
        self.click = Some(Box::new(f));
        self
    }

    pub(super) fn build(self, ui: &mut Ui) -> ButtonHandle {
        let style = if self.enabled {
            self.style
        } else {
            theme::disabled_button(self.style)
        };
        let native = self.native.style(style).build(ui);
        let handle = ButtonHandle {
            root: native.root,
            native,
            press_ink: self.press_ink,
        };
        if self.enabled {
            install_hover(ui, handle.root, style);
            if let Some(click) = self.click {
                handle.set_on_click(ui, click);
            }
        } else {
            handle.change_cursor(ui, Cursor::Normal);
        }
        handle
    }
}

/// A low button as wide as its label.
pub(super) fn compact_button(
    ui: &mut Ui,
    label: &str,
    style: ButtonStyle,
    click: impl FnMut(&mut Ui) + 'static,
) {
    let width = ui
        .text_width(label, style.font_size, Font::Default)
        .unwrap_or(80.0)
        .ceil()
        + 24.0;
    Button::new(label, width, 28.0)
        .style(style)
        .on_click(click)
        .build(ui);
}

/// An on/off switch.
pub(super) fn switch(ui: &mut Ui, on: bool) -> ToggleHandle {
    let toggle = Toggle::new().on(on).style(switch_style());
    if REDUCED.get() {
        toggle
    } else {
        toggle.animated(Duration::from_millis(130))
    }
    .build(ui)
}

fn switch_style() -> ToggleStyle {
    ToggleStyle {
        off: theme::border().lerp(theme::muted(), 0.4),
        on: theme::accent(),
        width: 40.0,
        height: 22.0,
        knob_size: 16.0,
        ..ToggleStyle::default()
    }
}

/// Makes a switch red while it is off, for one that should stay on.
pub(super) fn warn_when_off(ui: &mut Ui, switch: &ToggleHandle) {
    switch.set_style(
        ui,
        ToggleStyle {
            off: modal::DANGER,
            ..switch_style()
        },
    );
}

/// A 38 px action with an icon before its label, as wide as the label needs.
pub(super) fn detail_action(
    ui: &mut Ui,
    label: &str,
    icon: Icon,
    emphasis: bool,
    enabled: bool,
) -> ButtonHandle {
    let width = ui
        .text_width(label, 13.0, Font::Default)
        .unwrap_or_else(|| label.chars().count() as f32 * 7.0)
        .ceil();
    let style = if emphasis {
        super::modal::primary_style()
    } else {
        theme::glass_button()
    };
    let button = Button::new(label, width + 52.0, theme::ACTION_HEIGHT)
        .icon(icon)
        .style(style);
    if enabled { button } else { button.disabled() }.build(ui)
}

#[derive(Clone, Copy)]
pub(super) struct ButtonHandle {
    pub(super) root: NodeId,
    native: NativeHandle,
    press_ink: bool,
}

impl ButtonHandle {
    pub(super) fn set_text(self, ui: &mut Ui, text: &str) {
        self.native.set_text(ui, text);
    }

    pub(super) fn set_style(self, ui: &mut Ui, style: ButtonStyle) {
        self.native.set_style(ui, style);
        install_hover(ui, self.root, style);
    }

    pub(super) fn set_size(self, ui: &mut Ui, width: f32, height: f32, style: ButtonStyle) {
        self.set_style(ui, style);
        self.native.set_size(ui, width, height, style);
    }

    pub(super) fn change_cursor(self, ui: &mut Ui, cursor: Cursor) {
        self.native.change_cursor(ui, cursor);
    }

    pub(super) fn set_on_click(self, ui: &mut Ui, f: impl FnMut(&mut Ui) + 'static) {
        let f = Rc::new(RefCell::new(f));
        self.native.set_on_click(ui, move |ui| {
            if ui
                .frame_mut(self.root)
                .is_some_and(|frame| frame.cursor == Some(Cursor::Normal))
            {
                return;
            }
            let f = f.clone();
            super::drag_scroll::click(ui, self.root, move |ui| {
                if self.press_ink {
                    press(ui, self.root);
                }
                f.borrow_mut()(ui);
            });
        });
    }
}

fn install_hover(ui: &mut Ui, root: NodeId, style: ButtonStyle) {
    let hover_border = hover_border(style);
    if let Some(mut frame) = ui.frame_mut(root) {
        frame.set_on_hover(move |ui, _| {
            if let Some(mut frame) = ui.frame_mut(root)
                && frame.cursor != Some(Cursor::Normal)
            {
                let state = frame.borrow_mut_style();
                state.color = style.hover;
                state.border_color = hover_border;
            }
        });
        frame.set_on_leave(move |_, (mut state, _)| {
            state.color = style.background;
            state.border_color = style.border_color;
        });
    }
}

fn hover_border(style: ButtonStyle) -> Color {
    if style.border_width > 0.0 && style.border_color == theme::border() {
        theme::alpha(theme::accent(), 166)
    } else {
        style.border_color
    }
}

fn press(ui: &mut Ui, root: NodeId) {
    if let Some((node, task)) = PRESS.take() {
        ui.cancel(task);
        ui.remove_element(node);
    }
    if REDUCED.get() {
        return;
    }
    let Some(frame) = ui.frame_mut(root) else {
        return;
    };
    let radius = frame.style.radius;
    let border = if frame.style.border_color == theme::border()
        || frame.style.border_color == hover_border(theme::button())
    {
        theme::accent()
    } else {
        frame.style.border_color
    };
    let stroke = frame.style.border;
    let ink = if stroke == 0.0 || border.get_color()[3] == 0.0 {
        theme::foreground()
    } else {
        border
    };
    let tint = theme::alpha(ink, 27);
    let mut node = root;
    ui.child_of(root, |ui| {
        let mut overlay = Frame::new(Size::Fill, Size::Fill, tint).border(stroke, border);
        overlay.style.radius = radius;
        node = ui.frame(overlay);
    });
    // Yoru frames cannot draw egui's clipped ripple polygon. Use bounded press ink
    // over the existing button instead of changing its size or adding a draw hook.
    let task = ui.animate(
        node,
        Duration::from_millis(200),
        Ease::Linear,
        move |ui, node, t| {
            if t >= 1.0 || REDUCED.get() {
                PRESS.take();
                ui.remove_element(node);
            } else if let Some(mut frame) = ui.frame_mut(node) {
                let alpha = ((1.0 - t) * 255.0).round() as u8;
                let style = frame.borrow_mut_style();
                style.color = theme::alpha(tint, alpha);
                style.border_color = theme::alpha(border, alpha);
            }
        },
    );
    PRESS.set(Some((node, task)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_buttons_get_an_accent_stroke_but_semantic_buttons_keep_theirs() {
        let default = theme::button();
        assert_eq!(hover_border(default), theme::alpha(theme::accent(), 166));
        let semantic = ButtonStyle {
            border_color: Color::rgb(245, 115, 115),
            ..default
        };
        assert_eq!(hover_border(semantic), semantic.border_color);
        let borderless = ButtonStyle {
            border_width: 0.0,
            ..default
        };
        assert_eq!(hover_border(borderless), default.border_color);
    }
}
