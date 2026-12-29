//! The sizes and parts that all pages share, so that they line up with each other.

use yoru::{
    NodeId, Ui,
    layout::{Align, Padding, StackLayout},
    raw_elements::frame::Frame,
    utils::{Icon, Size, TextAlign, Vec2},
};

use super::{catalog::styled_text_block, controls, theme};

/// Small, since the top bar has space of its own below it.
pub(super) const TOP: f32 = 4.0;
pub(super) const BOTTOM: f32 = 28.0;
/// Between cards, and between a header and what it is about.
pub(super) const GAP: f32 = 16.0;
/// Between the parts of a page.
pub(super) const SECTION: f32 = 36.0;
/// The text size of the heading of a part.
pub(super) const HEADING: f32 = 20.0;
const HEAD_GAP: f32 = 10.0;

/// A card on a page.
pub(super) fn card(width: Size, height: Size) -> Frame {
    Frame::new(width, height, theme::card_fill())
        .radius(theme::radius(12))
        .border(theme::border_width(), theme::border())
}

/// A row or a box inside a dialog.
pub(super) fn inner(width: Size, height: Size) -> Frame {
    Frame::new(width, height, theme::surface())
        .radius(theme::radius(8))
        .border(theme::border_width(), theme::border())
}

/// Something that floats above the page, like a menu or a notification.
pub(super) fn floating(kind: theme::Floating, width: Size, height: Size) -> Frame {
    let (fill, glass) = theme::floating(kind);
    let mut frame = Frame::new(width, height, fill)
        .radius(theme::radius(12))
        .border(theme::border_width(), theme::border())
        .shadow(Vec2::new(0.0, 6.0), 20.0, theme::shadow())
        .block_input(true);
    frame.backdrop = glass.map(Box::new);
    frame
}

/// The name of a page and a line about it. Returns where the line is, for `set_about`.
pub(super) fn title(ui: &mut Ui, title: &str, about: &str) -> NodeId {
    let mut line = None;
    ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |ui| {
        styled_text_block(ui, title, 24.0, |text| text.bold().selectable(false));
        let slot = ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |_| {});
        set_about(ui, slot, about);
        line = Some(slot);
    });
    line.expect("page title mounted")
}

pub(super) fn set_about(ui: &mut Ui, line: NodeId, about: &str) {
    ui.clear_children(line);
    ui.child_of(line, |ui| {
        theme::text(about)
            .font_size(14.0)
            .color(theme::muted())
            .width(Size::Fill)
            .height(Size::Auto)
            .selectable(false)
            .build(ui);
    });
}

/// Keeps the sides of a page's content where the width of the window puts them.
pub(super) fn follow_inset(ui: &mut Ui, content: NodeId) {
    ui.on_update(content, |ui, content| {
        let inset = super::chrome::page_inset(ui.window_size().x());
        if let Some(mut content) = ui.stack_mut(content)
            && content.padding.left != inset
        {
            content.padding.left = inset;
            content.padding.right = inset;
        }
    });
}

pub(super) fn section(ui: &mut Ui, text: &str, width: Size) {
    theme::text(text)
        .font_size(HEADING)
        .bold()
        .width(width)
        .max_lines(1)
        .ellipsis()
        .selectable(false)
        .build(ui);
}

/// The part of a page that stays put while the rest scrolls below it.
pub(super) fn head(ui: &mut Ui) -> NodeId {
    head_with_frame(ui).1
}

/// `head`, after the node to hide all of it with.
pub(super) fn head_with_frame(ui: &mut Ui) -> (NodeId, NodeId) {
    let inset = super::chrome::page_inset(ui.window_size().x());
    let mut head = None;
    let whole = ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |ui| {
        head = Some(
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto)
                    .padding(Padding {
                        top: TOP,
                        bottom: HEAD_GAP,
                        left: inset,
                        right: inset,
                    })
                    .gap(HEAD_GAP),
                |_| {},
            ),
        );
        ui.frame(Frame::new(
            Size::Fill,
            Size::Px(1.0),
            theme::alpha(theme::border(), 150),
        ));
    });
    let head = head.expect("page head mounted");
    follow_inset(ui, head);
    (whole, head)
}

/// Says that there is nothing here and why, with a way on below it if `more` adds one.
pub(super) fn empty(ui: &mut Ui, icon: Icon, title: &str, about: &str, more: impl FnOnce(&mut Ui)) {
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto)
            .align(Align::Center)
            .padding(Padding::symmetric(16.0, 56.0))
            .gap(10.0),
        |ui| {
            theme::icon(icon, 34.0, theme::muted()).build(ui);
            theme::text(title)
                .bold()
                .font_size(18.0)
                .width(Size::Fill)
                .height(Size::Auto)
                .align(TextAlign::Center)
                .selectable(false)
                .build(ui);
            theme::text(about)
                .color(theme::muted())
                .width(Size::Fill)
                .height(Size::Auto)
                .align(TextAlign::Center)
                .selectable(false)
                .build(ui);
            more(ui);
        },
    );
}

/// A small button for something that is set, which takes it back.
fn chip(ui: &mut Ui, text: &str) -> controls::Button {
    let width = chip_width(ui, text);
    controls::Button::new(text, width, 28.0).style(yoru::widgets::ButtonStyle {
        background: theme::alpha(theme::accent(), 24),
        hover: theme::alpha(theme::accent(), 48),
        text: theme::accent(),
        border_width: 0.0,
        radius: theme::radius(14),
        font_size: 12.0,
        ..theme::button()
    })
}

fn chip_width(ui: &mut Ui, text: &str) -> f32 {
    ui.text_width(text, 12.0, yoru::utils::Font::Default)
        .unwrap_or(8.0 * text.chars().count() as f32)
        .ceil()
        + 26.0
}

/// What is set, each with what takes it back, in as many rows as they need.
pub(super) fn chips(ui: &mut Ui, width: f32, chips: Vec<(String, Box<dyn FnMut(&mut Ui)>)>) {
    let mut rows: Vec<Vec<_>> = Vec::new();
    let mut used = f32::INFINITY;
    for (text, clear) in chips {
        let text = format!("{text}  ×");
        let own = chip_width(ui, &text) + 8.0;
        if used + own > width + 8.0 {
            rows.push(Vec::new());
            used = 0.0;
        }
        used += own;
        rows.last_mut().expect("just added").push((text, clear));
    }
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
        |ui| {
            for row in rows {
                super::row(ui, |ui| {
                    for (text, clear) in row {
                        chip(ui, &text).on_click(clear).build(ui);
                    }
                });
            }
        },
    );
}
