use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use yoru::{
    NodeId, TaskId, Ui,
    raw_elements::frame::Frame,
    utils::{Color, Ease, Size, Vec2},
};
use zanui::backend::settings::{MotionPreference, Settings};

const PAGE_FADE: Duration = Duration::from_millis(170);
const RAIL_TINT: Duration = Duration::from_millis(130);
const COVER_FADE: Duration = Duration::from_millis(180);
const HOVER: Duration = Duration::from_millis(160);
const MODAL_ENTER: Duration = Duration::from_millis(160);

use super::theme;

pub(super) fn page(ui: &mut Ui, parent: NodeId, settings: &Rc<RefCell<Settings>>) {
    veil(
        ui,
        parent,
        settings,
        theme::alpha(theme::background(), 105),
        0,
        64,
        PAGE_FADE,
    );
}

pub(super) fn cover(ui: &mut Ui, parent: NodeId, settings: &Rc<RefCell<Settings>>) {
    veil(ui, parent, settings, theme::surface(), 7, 0, COVER_FADE);
}

fn veil(
    ui: &mut Ui,
    parent: NodeId,
    settings: &Rc<RefCell<Settings>>,
    color: Color,
    radius: u32,
    layer: u16,
    duration: Duration,
) {
    if settings.borrow().motion == MotionPreference::Reduced {
        return;
    }
    let mut node = None;
    ui.child_of(parent, |ui| {
        let mut overlay = Frame::new(Size::Fill, Size::Fill, color).radius(radius);
        overlay.geometry.layer = layer;
        node = Some(ui.frame(overlay));
    });
    let Some(node) = node else { return };
    let settings = Rc::clone(settings);
    let clear = transparent(color);
    // A passive overlay leaves text, textures, layout, and hit targets alone.
    // Its animation disappears with its owner if the user navigates again.
    ui.animate(node, duration, Ease::Linear, move |ui, node, t| {
        if t >= 1.0 || settings.borrow().motion == MotionPreference::Reduced {
            ui.remove_element(node);
        } else if let Some(mut frame) = ui.frame_mut(node) {
            frame.borrow_mut_style().color = color.lerp(clear, smoothstep(t));
        }
    });
}

pub(super) fn rail_tint(
    ui: &mut Ui,
    node: NodeId,
    task: &Cell<Option<TaskId>>,
    from: Color,
    to: Color,
    reduced: bool,
) -> bool {
    if let Some(old) = task.take() {
        ui.cancel(old);
    }
    if reduced || from == to {
        return false;
    }
    let (from, to) = if from == super::CLEAR {
        (transparent(to), to)
    } else if to == super::CLEAR {
        (from, transparent(from))
    } else {
        (from, to)
    };
    task.set(Some(ui.animate(
        node,
        RAIL_TINT,
        Ease::Linear,
        move |ui, node, t| {
            if let Some(mut frame) = ui.frame_mut(node) {
                frame.borrow_mut_style().color = from.lerp(to, smoothstep(t));
            }
        },
    )));
    true
}

pub(super) fn poster_hover(ui: &mut Ui, node: NodeId, settings: &Rc<RefCell<Settings>>) {
    let Some(mut frame) = ui.frame_mut(node) else {
        return;
    };
    let accent = theme::alpha(theme::accent(), 140);
    let resting = if frame.style.border > 0.0 {
        frame.style.border_color
    } else {
        transparent(accent)
    };
    frame.style.border = frame.style.border.max(1.0);
    frame.style.border_color = resting;
    let task = Rc::new(Cell::new(None));
    let settings = Rc::clone(settings);
    let transition = move |ui: &mut Ui, from: Color, to: Color| {
        if let Some(old) = task.take() {
            ui.cancel(old);
        }
        if settings.borrow().motion == MotionPreference::Reduced {
            return false;
        }
        let settings = Rc::clone(&settings);
        task.set(Some(ui.animate(
            node,
            HOVER,
            Ease::Linear,
            move |ui, node, t| {
                if let Some(mut frame) = ui.frame_mut(node) {
                    let t = if settings.borrow().motion == MotionPreference::Reduced {
                        1.0
                    } else {
                        t
                    };
                    frame.borrow_mut_style().border_color = from.lerp(to, smoothstep(t));
                }
            },
        )));
        true
    };
    let enter = transition.clone();
    frame.set_on_hover(move |ui, (mut style, _)| {
        if !enter(ui, style.border_color, accent) {
            style.border_color = accent;
        }
    });
    frame.set_on_leave(move |ui, (mut style, _)| {
        if !transition(ui, style.border_color, resting) {
            style.border_color = resting;
        }
    });
}

pub(super) fn modal(
    ui: &mut Ui,
    panel: NodeId,
    backdrop: NodeId,
    scrim: Color,
    progress: Rc<Cell<f32>>,
    settings: Option<Rc<RefCell<Settings>>>,
) {
    // Geometry is resolved by the panel's update callback, which also handles resize.
    ui.animate(panel, MODAL_ENTER, Ease::Linear, move |ui, _, t| {
        let reduced = settings
            .as_ref()
            .is_some_and(|settings| settings.borrow().motion == MotionPreference::Reduced);
        let t = if reduced { 1.0 } else { smoothstep(t) };
        progress.set(t);
        if scrim != super::CLEAR
            && let Some(mut frame) = ui.frame_mut(backdrop)
        {
            frame.borrow_mut_style().color = transparent(scrim).lerp(scrim, t);
        }
    });
}

pub(super) fn modal_offset(progress: f32, room_below: f32) -> Vec2 {
    Vec2::new(0.0, room_below.clamp(0.0, 16.0) * (1.0 - progress))
}

fn transparent(color: Color) -> Color {
    let [r, g, b, _] = color.get_color();
    let channel = |value: f32| (255.0 * value).round() as u8;
    Color::rgba(channel(r), channel(g), channel(b), 0)
}

fn smoothstep(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modal_entrance_respects_viewport_and_settles_at_placement() {
        assert_eq!(modal_offset(0.0, 48.0), Vec2::new(0.0, 16.0));
        assert_eq!(modal_offset(0.5, 6.0), Vec2::new(0.0, 3.0));
        assert_eq!(modal_offset(0.0, -1.0), Vec2::ZERO);
        assert_eq!(modal_offset(1.0, 48.0), Vec2::ZERO);
    }

    #[test]
    fn fades_change_only_alpha_and_settle_at_the_endpoints() {
        let solid = theme::surface().get_color();
        let clear = transparent(theme::surface());
        assert_eq!(
            theme::surface().lerp(clear, smoothstep(0.0)).get_color(),
            solid
        );
        assert_eq!(
            theme::surface().lerp(clear, smoothstep(0.5)).get_color(),
            [solid[0], solid[1], solid[2], 0.5]
        );
        assert_eq!(
            theme::surface().lerp(clear, smoothstep(1.0)).get_color(),
            [solid[0], solid[1], solid[2], 0.0]
        );
    }
}
