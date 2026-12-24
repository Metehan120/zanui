use std::{cell::Cell, f32::consts::TAU, rc::Rc, time::Duration};

use yoru::{
    NodeId, Ui,
    layout::StackLayout,
    raw_elements::frame::Frame,
    utils::{Color, Ease, Size},
};
use zanui::backend::settings::MotionPreference;

use super::{COVER_RATIO, Context, INSET, METADATA_HEIGHT, TITLE_HEIGHT, shell, space};
use crate::yoru_frontend::theme;

const PULSE: Duration = Duration::from_millis(1600);
const LINE: f32 = 10.0;

/// Fills a row with `count` cards that have no title yet. They pulse together while `on_screen`,
/// until they are removed.
pub(in crate::yoru_frontend::catalog) fn mount(
    ui: &mut Ui,
    cx: &Context,
    count: usize,
    width: f32,
    on_screen: impl Fn(&mut Ui) -> bool + 'static,
) {
    let mut blocks = Vec::new();
    let mut first = None;
    for _ in 0..count {
        let card = card(ui, cx, width, &mut blocks);
        first.get_or_insert(card);
    }
    let Some(first) = first else {
        return;
    };
    let blocks: Rc<[NodeId]> = blocks.into();
    let settings = cx.settings.clone();
    let pulsing = Rc::new(Cell::new(false));
    // Yoru runs updates after the animations of a frame, so the next pulse follows at once.
    ui.on_update(first, move |ui, node| {
        if pulsing.get() || settings.borrow().motion == MotionPreference::Reduced || !on_screen(ui)
        {
            return;
        }
        pulsing.set(true);
        let pulsing = pulsing.clone();
        let blocks = blocks.clone();
        ui.animate(node, PULSE, Ease::Linear, move |ui, _, t| {
            let color = tint(t);
            for &block in blocks.iter() {
                if let Some(mut frame) = ui.frame_mut(block) {
                    frame.style.color = color;
                }
            }
            pulsing.set(t < 1.0);
        });
    });
}

fn card(ui: &mut Ui, cx: &Context, width: f32, blocks: &mut Vec<NodeId>) -> NodeId {
    let card = shell(ui, cx, Size::Px(width), width);
    let inner = width - INSET * 2.0;
    let mut block = |ui: &mut Ui, width: f32, height: f32, radius: u32| {
        blocks.push(
            ui.frame(Frame::new(Size::Px(width), Size::Px(height), tint(0.0)).radius(radius)),
        );
    };
    ui.child_of(card, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Fill).padding(INSET),
            |ui| {
                block(ui, inner, inner * COVER_RATIO, 7);
                space(ui, 14.0);
                block(ui, inner * 0.9, LINE, 3);
                space(ui, TITLE_HEIGHT / 2.0 - LINE);
                block(ui, inner * 0.6, LINE, 3);
                space(ui, TITLE_HEIGHT / 2.0 - LINE + 2.0);
                block(ui, inner * 0.45, METADATA_HEIGHT / 2.0, 3);
            },
        );
    });
    card
}

/// Starts and ends a pulse at its faintest, so that pulses join up.
fn tint(progress: f32) -> Color {
    let wave = 0.5 - 0.5 * (progress * TAU).cos();
    theme::alpha(theme::foreground(), (16.0 + 16.0 * wave).round() as u8)
}
