//! Blocks that hold the place of content that is still loading.

use std::{cell::Cell, f32::consts::TAU, rc::Rc, time::Duration};

use yoru::{
    NodeId, Ui,
    raw_elements::frame::Frame,
    states::SharedState,
    utils::{Color, Ease, Size},
};
use zanui::backend::settings::{MotionPreference, Settings};

use super::theme;

const PULSE: Duration = Duration::from_millis(1600);

#[derive(Default)]
pub(super) struct Skeleton(Vec<NodeId>);

impl Skeleton {
    pub(super) fn block(&mut self, ui: &mut Ui, width: Size, height: f32, radius: u32) {
        self.0.push(
            ui.frame(Frame::new(width, Size::Px(height), tint(0.0)).radius(theme::radius(radius))),
        );
    }

    /// Pulses the blocks together while `on_screen`, until `node` is removed.
    pub(super) fn pulse(
        self,
        ui: &mut Ui,
        node: NodeId,
        settings: &SharedState<Settings>,
        on_screen: impl Fn(&mut Ui) -> bool + 'static,
    ) {
        let blocks: Rc<[NodeId]> = self.0.into();
        let settings = settings.clone();
        let pulsing = Rc::new(Cell::new(false));
        // Yoru runs updates after the animations of a frame, so the next pulse follows at once.
        crate::yoru_frontend::page::watch(ui, node, move |ui, node| {
            if pulsing.get()
                || settings.borrow().motion == MotionPreference::Reduced
                || !on_screen(ui)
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
}

/// Starts and ends a pulse at its faintest, so that pulses join up.
fn tint(progress: f32) -> Color {
    let wave = 0.5 - 0.5 * (progress * TAU).cos();
    theme::alpha(theme::foreground(), (16.0 + 16.0 * wave).round() as u8)
}
