//! Blocks that hold the place of content that is still loading.

use std::{cell::Cell, f32::consts::TAU, rc::Rc, time::Duration};

use yoru::{
    NodeId, Ui,
    raw_elements::frame::{Frame, Gradient},
    states::SharedState,
    utils::{Color, Ease, Size},
};
use zanui::backend::settings::{MotionPreference, Settings};

use super::theme;

const PULSE: Duration = Duration::from_millis(1800);
/// How far apart two waves of light are.
const WAVE: f32 = 2200.0;

#[derive(Default)]
pub(super) struct Skeleton(Vec<NodeId>);

impl Skeleton {
    pub(super) fn block(&mut self, ui: &mut Ui, width: Size, height: f32, radius: u32) {
        self.0.push(
            ui.frame(Frame::new(width, Size::Px(height), tint(0.0)).radius(theme::radius(radius))),
        );
    }

    /// Moves a soft light over the blocks while `on_screen`, until `node` is removed.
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
        ui.on_update(node, move |ui, node| {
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
                for &block in blocks.iter() {
                    let Some(area) = ui.area(block) else {
                        continue;
                    };
                    // By their place in the window, so that one light crosses all of them.
                    let start = area.pos.x() + area.pos.y() * 0.4;
                    let light = |x: f32| tint(t - x / WAVE);
                    if let Some(mut frame) = ui.frame_mut(block) {
                        let style = frame.borrow_mut_style();
                        style.color = light(start);
                        style.gradient = Some(Gradient {
                            to: light(start + area.size.x()),
                            angle: 90.0,
                        });
                    }
                }
                pulsing.set(t < 1.0);
            });
        });
    }
}

/// The same at both ends of a pulse, so that pulses join up.
fn tint(progress: f32) -> Color {
    let wave = 0.5 - 0.5 * (progress * TAU).cos();
    theme::alpha(
        theme::foreground(),
        (14.0 + 20.0 * wave * wave).round() as u8,
    )
}
