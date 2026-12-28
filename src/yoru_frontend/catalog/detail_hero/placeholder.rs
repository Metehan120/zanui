//! The outline of a title's page while nothing is known about the title yet.

use std::time::Duration;

use yoru::{
    NodeId, Ui,
    layout::{Axis, Padding, StackLayout},
    raw_elements::frame::Frame,
    utils::{Size, Vec2},
};

use super::{Context, Geometry, HERO_GAP, divider, page_width, replace, slot, spacer};
use crate::yoru_frontend::{CLEAR, background, skeleton::Skeleton, theme};

/// A saved title is there sooner, and an outline that only flashes up is worse than none.
const DELAY: Duration = Duration::from_millis(120);
const BUTTONS: [f32; 4] = [130.0, 122.0, 142.0, 114.0];
const BUTTON_GAP: f32 = 8.0;

pub(in crate::yoru_frontend::catalog) fn mount(ui: &mut Ui, cx: &Context) {
    let root = slot(ui);
    let cx = cx.clone();
    ui.after(root, DELAY, move |ui, root| {
        let mut last = None;
        ui.on_update(root, move |ui, root| {
            let width = page_width(ui);
            if last.replace(width) != Some(width) {
                replace(ui, root, |ui| outline(ui, &cx, width));
            }
        });
    });
}

fn outline(ui: &mut Ui, cx: &Context, width: f32) {
    let mut skeleton = Skeleton::default();
    let buttons = BUTTONS.iter().sum::<f32>() + BUTTON_GAP * (BUTTONS.len() - 1) as f32;
    let g = Geometry::new(width, true, buttons);
    let hero = ui.frame(Frame::new(Size::Fill, Size::Auto, CLEAR));
    ui.child_of(hero, |ui| {
        skeleton.block(ui, Size::Fill, g.banner, 12);
        // Like the banner itself, it fades into the page.
        ui.frame(
            Frame::new(Size::Fill, Size::Px(g.banner * 0.52), CLEAR)
                .at(Vec2::new(0.0, g.banner * 0.48))
                .gradient(background(), 180.0),
        );
        body(ui, &g, buttons, &mut skeleton);
    });
    story(ui, &g, &mut skeleton);
    skeleton.pulse(ui, hero, &cx.settings, |_| true);
}

fn body(ui: &mut Ui, g: &Geometry, buttons: f32, skeleton: &mut Skeleton) {
    let axis = |horizontal| {
        if horizontal {
            Axis::Horizontal
        } else {
            Axis::Vertical
        }
    };
    let mut layout = StackLayout::horizontal(Size::Px(g.width - 2.0 * g.inset), Size::Auto)
        .gap(if g.side_by_side { HERO_GAP } else { 16.0 });
    layout.axis = axis(g.side_by_side);
    layout.geometry.offset = Vec2::new(g.inset, g.cover_top());
    ui.stack(layout, |ui| {
        let height = g.cover * 1.42;
        // Solid, so that the banner does not show through.
        let cover = ui.frame(
            Frame::new(Size::Px(g.cover), Size::Px(height), background()).radius(theme::radius(10)),
        );
        ui.child_of(cover, |ui| skeleton.block(ui, Size::Fill, height, 10));

        let mut content = StackLayout::vertical(Size::Fill, Size::Auto)
            .gap(if g.tools.is_some() { HERO_GAP } else { 16.0 })
            .padding(Padding {
                top: g.heading_offset(),
                ..Padding::symmetric(0.0, 0.0)
            });
        content.axis = axis(g.tools.is_some());
        ui.stack(content, |ui| {
            ui.stack(
                StackLayout::vertical(Size::Px(g.facts), Size::Auto).gap(12.0),
                |ui| {
                    skeleton.block(ui, Size::Percent(62.0), g.title_size(), 6);
                    skeleton.block(ui, Size::Percent(34.0), 12.0, 3);
                    pills(ui, skeleton, &[70.0, 64.0, 96.0, 78.0], 28.0);
                    pills(ui, skeleton, &[82.0, 98.0, 66.0], 28.0);
                },
            );
            let room = g.tools.unwrap_or(g.facts);
            let fitting = if room >= buttons { BUTTONS.len() } else { 2 };
            pills(ui, skeleton, &BUTTONS[..fitting], 38.0);
        });
    });
}

fn story(ui: &mut Ui, g: &Geometry, skeleton: &mut Skeleton) {
    let column = |gap| StackLayout::vertical(Size::Fill, Size::Auto).gap(gap);
    ui.stack(
        column(0.0).padding(Padding {
            top: 4.0,
            ..Padding::symmetric(g.body_inset(), 0.0)
        }),
        |ui| {
            divider(ui);
            spacer(ui, 16.0);
            let width = (g.width - 2.0 * g.body_inset()).min(1220.0);
            ui.stack(
                StackLayout::vertical(Size::Px(width), Size::Auto).gap(12.0),
                |ui| {
                    skeleton.block(ui, Size::Px(120.0), 20.0, 4);
                    for percent in [96.0, 90.0, 94.0, 52.0] {
                        skeleton.block(ui, Size::Percent(percent), 12.0, 3);
                    }
                },
            );
        },
    );
}

/// Blocks beside each other, as buttons and badges are.
fn pills(ui: &mut Ui, skeleton: &mut Skeleton, widths: &[f32], height: f32) -> NodeId {
    ui.stack(
        StackLayout::horizontal(Size::Auto, Size::Auto).gap(BUTTON_GAP),
        |ui| {
            for &width in widths {
                skeleton.block(ui, Size::Px(width), height, 8);
            }
        },
    )
}
