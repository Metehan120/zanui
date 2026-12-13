use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use yoru::{
    NodeId, Ui,
    input::{MouseButton, MouseEvent, MouseKind},
    layout::Axis,
    utils::{Bounds, Vec2},
};

const SLOP: f32 = 4.0;
type Clip = Rc<Cell<Option<Bounds>>>;
type Click = (NodeId, Box<dyn FnOnce(&mut Ui)>);

struct Viewport {
    node: NodeId,
    axis: Axis,
    clip: Option<Clip>,
}

#[derive(Clone, Copy)]
struct Target {
    node: NodeId,
    bounds: Bounds,
    surface: f32,
}

#[derive(Clone, Copy, Default)]
struct Targets {
    horizontal: Option<Target>,
    vertical: Option<Target>,
}

impl Targets {
    fn covers(self, point: Vec2) -> bool {
        [self.horizontal, self.vertical]
            .into_iter()
            .flatten()
            .any(|target| target.bounds.contains(point))
    }
}

#[derive(Clone, Copy)]
enum Gesture {
    Pending(Vec2),
    Dragging(Axis, Vec2),
}

impl Gesture {
    fn step(&mut self, pointer: Vec2) -> Option<(Axis, f32)> {
        let (axis, delta) = match *self {
            Self::Pending(start) => {
                let delta = pointer - start;
                if delta.abs().max_element() <= SLOP {
                    return None;
                }
                let axis = if delta.x().abs() > delta.y().abs() {
                    Axis::Horizontal
                } else {
                    Axis::Vertical
                };
                (axis, delta)
            }
            Self::Dragging(axis, last) => (axis, pointer - last),
        };
        *self = Self::Dragging(axis, pointer);
        Some((axis, delta_for(axis, delta)))
    }

    fn is_click(self, end: Vec2) -> bool {
        matches!(self, Self::Pending(start) if (end - start).abs().max_element() <= SLOP)
    }
}

struct Press {
    targets: Targets,
    gesture: Gesture,
    click: Option<Click>,
}

thread_local! {
    static VIEWPORTS: RefCell<Vec<Viewport>> = const { RefCell::new(Vec::new()) };
    static PRESS: RefCell<Option<Press>> = const { RefCell::new(None) };
}

pub(super) fn vertical(node: NodeId) {
    register(node, Axis::Vertical, None);
}

pub(super) fn horizontal(node: NodeId, clip: Option<Clip>) {
    register(node, Axis::Horizontal, clip);
}

fn register(node: NodeId, axis: Axis, clip: Option<Clip>) {
    VIEWPORTS.with_borrow_mut(|ports| ports.push(Viewport { node, axis, clip }));
}

pub(super) fn prune(ui: &Ui) {
    VIEWPORTS.with_borrow_mut(|ports| ports.retain(|view| ui.root_of(view.node).is_some()));
}

pub(super) fn install(ui: &mut Ui, modal_open: impl Fn() -> bool + 'static) {
    ui.on_mouse_event(move |ui, event| {
        if modal_open() {
            cancel();
        } else {
            mouse(ui, event);
        }
    });
    ui.on_window_focus(|_, focused| {
        if !focused {
            cancel();
        }
    });
}

fn cancel() {
    PRESS.with_borrow_mut(|p| *p = None);
}

fn mouse(ui: &mut Ui, event: &MouseEvent) {
    match event.kind {
        MouseKind::Press(MouseButton::Left) => {
            let targets = targets_at(ui, event.cursor);
            PRESS.with_borrow_mut(|press| {
                *press = targets.map(|targets| Press {
                    targets,
                    gesture: Gesture::Pending(event.cursor),
                    click: None,
                });
            });
        }
        MouseKind::Move => {
            let action = PRESS.with_borrow_mut(|p| {
                let press = p.as_mut()?;
                let (axis, delta) = press.gesture.step(event.cursor)?;
                press.click = None;
                let target = match axis {
                    Axis::Horizontal => press.targets.horizontal,
                    Axis::Vertical => press.targets.vertical,
                }?;
                (delta != 0.0).then_some((target.node, axis, delta))
            });
            if let Some((node, axis, delta)) = action {
                // Leave a focused text field or an active native selection to Yoru.
                let editing = ui
                    .focused()
                    .is_some_and(|id| ui.frame_mut(id).is_some_and(|frame| frame.focus_on_click));
                if editing || ui.selected_text().is_some_and(|text| !text.is_empty()) {
                    cancel();
                } else if let Some(offset) = ui.scroll_of(node) {
                    let delta = match axis {
                        Axis::Horizontal => Vec2::new(delta, 0.0),
                        Axis::Vertical => Vec2::new(0.0, delta),
                    };
                    ui.set_scroll(node, offset - delta);
                }
            }
        }
        MouseKind::Release(MouseButton::Left) => {
            let press = PRESS.with_borrow_mut(Option::take);
            if let Some(press) = press
                && press.gesture.is_click(event.cursor)
                && press.targets.covers(event.cursor)
                && let Some((node, click)) = press.click
                && hit(ui, node, event.cursor)
            {
                click(ui);
            }
        }
        MouseKind::Press(_) | MouseKind::Wheel { .. } => cancel(),
        _ => (),
    }
}

fn delta_for(axis: Axis, point: Vec2) -> f32 {
    match axis {
        Axis::Horizontal => point.x(),
        Axis::Vertical => point.y(),
    }
}

fn hit(ui: &mut Ui, node: NodeId, pos: Vec2) -> bool {
    if let Some(frame) = ui.frame_mut(node) {
        frame.visible && frame.geometry.area().contains(pos)
    } else {
        ui.text_mut(node)
            .is_some_and(|text| text.geometry.area().contains(pos))
    }
}

fn targets_at(ui: &mut Ui, cursor: Vec2) -> Option<Targets> {
    prune(ui);
    VIEWPORTS.with_borrow(|ports| {
        let mut targets = Targets::default();
        for port in ports {
            let Some(frame) = ui.frame_mut(port.node) else {
                continue;
            };
            let g = frame.geometry;
            if !frame.visible || delta_for(port.axis, g.content - g.size) <= 0.0 {
                continue;
            }
            let bounds = match &port.clip {
                Some(clip) => clip.get(),
                None => Some(g.area().bounds()),
            };
            let Some(bounds) = bounds.filter(|bounds| bounds.contains(cursor)) else {
                continue;
            };
            if g.thumb(port.axis).is_some_and(|thumb| {
                let slack = match port.axis {
                    Axis::Horizontal => Vec2::new(0.0, 4.0),
                    Axis::Vertical => Vec2::new(4.0, 0.0),
                };
                Bounds::new(thumb.pos - slack, thumb.end() + slack).contains(cursor)
            }) {
                return None;
            }
            let surface = g.size.x() * g.size.y();
            let target = match port.axis {
                Axis::Horizontal => &mut targets.horizontal,
                Axis::Vertical => &mut targets.vertical,
            };
            // Nested scroll areas take precedence over the page beneath them.
            if target.is_none_or(|current| surface <= current.surface) {
                *target = Some(Target {
                    node: port.node,
                    bounds,
                    surface,
                });
            }
        }
        targets.covers(cursor).then_some(targets)
    })
}

pub(super) fn is_panning(node: NodeId) -> bool {
    PRESS.with_borrow(|p| {
        p.as_ref().is_some_and(|press| match press.gesture {
            Gesture::Dragging(Axis::Horizontal, _) => {
                press.targets.horizontal.is_some_and(|t| t.node == node)
            }
            Gesture::Dragging(Axis::Vertical, _) => {
                press.targets.vertical.is_some_and(|t| t.node == node)
            }
            Gesture::Pending(_) => false,
        })
    })
}

// Native Yoru click handlers fire on press. Defer buttons and cards only inside
// a scrollable viewport, so a drag cannot also activate the pressed control.
pub(super) fn click(ui: &mut Ui, node: NodeId, click: impl FnOnce(&mut Ui) + 'static) {
    let mut click = Some(click);
    PRESS.with_borrow_mut(|p| {
        if let Some(press) = p
            && let Gesture::Pending(start) = press.gesture
            && hit(ui, node, start)
        {
            press.click = Some((node, Box::new(click.take().unwrap())));
        }
    });
    if let Some(click) = click {
        click(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_jitter_does_not_scroll_or_activate_after_crossing_the_threshold() {
        let mut gesture = Gesture::Pending(Vec2::ZERO);
        assert_eq!(gesture.step(Vec2::new(3.0, 1.0)), None);
        assert!(gesture.is_click(Vec2::new(3.0, 1.0)));
        assert!(!gesture.is_click(Vec2::new(0.0, 6.0)));
        assert_eq!(
            gesture.step(Vec2::new(1.0, -6.0)),
            Some((Axis::Vertical, -6.0))
        );
        assert_eq!(
            gesture.step(Vec2::new(30.0, -4.0)),
            Some((Axis::Vertical, 2.0))
        );
        assert!(!gesture.is_click(Vec2::ZERO));
    }

    #[test]
    fn horizontal_gesture_remains_horizontal_when_crossing_a_vertical_page() {
        let mut gesture = Gesture::Pending(Vec2::ZERO);
        assert_eq!(
            gesture.step(Vec2::new(-9.0, 2.0)),
            Some((Axis::Horizontal, -9.0))
        );
        assert_eq!(
            gesture.step(Vec2::new(-4.0, 30.0)),
            Some((Axis::Horizontal, 5.0))
        );
        assert!(!gesture.is_click(Vec2::ZERO));
    }
}
