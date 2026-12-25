use yoru::{NodeId, Ui, layout::StackLayout, utils::Size};

use super::{COVER_RATIO, Context, INSET, METADATA_HEIGHT, TITLE_HEIGHT, shell, space};
use crate::yoru_frontend::skeleton::Skeleton;

const LINE: f32 = 10.0;

/// Fills a row with `count` cards that have no title yet. They pulse together while `on_screen`,
/// until they are removed.
pub(in crate::yoru_frontend::catalog) fn mount(
    ui: &mut Ui,
    cx: &Context,
    count: usize,
    width: Size,
    pixels: f32,
    on_screen: impl Fn(&mut Ui) -> bool + 'static,
) -> Vec<NodeId> {
    let mut skeleton = Skeleton::default();
    let cards: Vec<_> = (0..count)
        .map(|_| card(ui, cx, width, pixels, &mut skeleton))
        .collect();
    if let Some(&first) = cards.first() {
        skeleton.pulse(ui, first, &cx.settings, on_screen);
    }
    cards
}

fn card(ui: &mut Ui, cx: &Context, width: Size, pixels: f32, skeleton: &mut Skeleton) -> NodeId {
    let card = shell(ui, cx, width, pixels);
    let inner = pixels - INSET * 2.0;
    let mut block = |ui: &mut Ui, percent: f32, height: f32, radius: u32| {
        skeleton.block(ui, Size::Percent(percent), height, radius);
    };
    ui.child_of(card, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Fill).padding(INSET),
            |ui| {
                block(ui, 100.0, inner * COVER_RATIO, 7);
                space(ui, 14.0);
                block(ui, 90.0, LINE, 3);
                space(ui, TITLE_HEIGHT / 2.0 - LINE);
                block(ui, 60.0, LINE, 3);
                space(ui, TITLE_HEIGHT / 2.0 - LINE + 2.0);
                block(ui, 45.0, METADATA_HEIGHT / 2.0, 3);
            },
        );
    });
    card
}
