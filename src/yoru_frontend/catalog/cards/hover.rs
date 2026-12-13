use std::{cell::Cell, rc::Rc, time::Duration};

use yoru::{
    NodeId, TaskId, Ui,
    raw_elements::frame::Frame,
    utils::{Ease, Size, Vec2},
};
use zanui::backend::settings::MotionPreference;

use super::{Context, INSET};
use crate::yoru_frontend::{CLEAR, theme};

const DURATION: Duration = Duration::from_millis(160);

pub(super) fn install(ui: &mut Ui, cx: &Context, card: NodeId, art: NodeId, has_art: bool) {
    let mut strokes = Vec::new();
    ui.child_of(card, |ui| {
        for (width, opacity) in [(6.0, 9_u8), (3.0, 17), (1.0, 140)] {
            let mut frame = Frame::new(Size::Fill, Size::Fill, CLEAR)
                .radius(12)
                .border(width, CLEAR);
            frame.geometry.layer = 4;
            strokes.push((ui.frame(frame), opacity));
        }
    });
    let accent = theme::accent();
    let tint = move |ui: &mut Ui, amount: f32| {
        for &(stroke, opacity) in &strokes {
            if let Some(mut frame) = ui.frame_mut(stroke) {
                frame.borrow_mut_style().border_color =
                    theme::alpha(accent, (f32::from(opacity) * amount).round() as u8);
            }
        }
    };
    let edge = animate(cx, card, Rc::new(Transition::default()), tint);
    let zoom = has_art.then(|| {
        let zoom = Rc::new(Transition::default());
        let state = Rc::clone(&zoom);
        let settings = Rc::clone(&cx.settings);
        // A texture may arrive after the transition. Sync its crop on draws the
        // artwork loader already wakes; an unchanged crop never requests a frame.
        ui.on_update(art, move |ui, id| {
            let amount = if settings.borrow().motion == MotionPreference::Reduced {
                0.0
            } else {
                state.amount.get()
            };
            apply_crop(ui, id, amount);
        });
        animate(cx, art, zoom, |_, _| {})
    });
    if let Some(mut frame) = ui.frame_mut(card) {
        let enter = edge.clone();
        frame.set_on_hover(move |ui, _| enter(ui, 1.0));
        let zoom_out = zoom.clone();
        frame.set_on_leave(move |ui, _| {
            edge(ui, 0.0);
            if let Some(zoom) = &zoom_out {
                zoom(ui, 0.0);
            }
        });
        if let Some(zoom) = zoom {
            frame.set_on_move(move |ui, _, pointer| {
                let over = ui
                    .frame_mut(art)
                    .is_some_and(|art| over_cover(pointer.local, art.geometry.size));
                zoom(ui, f32::from(over));
            });
        }
    }
}

fn over_cover(local: Vec2, size: Vec2) -> bool {
    let at = local - Vec2::splat(INSET);
    at.x() >= 0.0 && at.y() >= 0.0 && at.x() < size.x() && at.y() < size.y()
}

#[derive(Default)]
struct Transition {
    target: Cell<f32>,
    amount: Cell<f32>,
    task: Cell<Option<TaskId>>,
}

fn animate<F: Fn(&mut Ui, f32) + 'static>(
    cx: &Context,
    node: NodeId,
    state: Rc<Transition>,
    paint: F,
) -> impl Fn(&mut Ui, f32) + Clone + use<F> {
    let settings = Rc::clone(&cx.settings);
    let paint = Rc::new(paint);
    move |ui, to| {
        if state.target.replace(to) == to {
            return;
        }
        if let Some(task) = state.task.take() {
            ui.cancel(task);
        }
        let from = state.amount.get();
        if from == to || settings.borrow().motion == MotionPreference::Reduced {
            state.amount.set(to);
            paint(ui, to);
            return;
        }
        let (running, settings, paint) =
            (Rc::clone(&state), Rc::clone(&settings), Rc::clone(&paint));
        state.task.set(Some(ui.animate(
            node,
            DURATION,
            Ease::Linear,
            move |ui, _, t| {
                let reduced = settings.borrow().motion == MotionPreference::Reduced;
                if reduced || t >= 1.0 {
                    if let Some(task) = running.task.take()
                        && reduced
                    {
                        ui.cancel(task);
                    }
                    running.amount.set(to);
                    paint(ui, to);
                    return;
                }
                let amount = from + (to - from) * t * t * (3.0 - 2.0 * t);
                running.amount.set(amount);
                paint(ui, amount);
            },
        )));
    }
}

fn apply_crop(ui: &mut Ui, id: NodeId, amount: f32) {
    let Some(frame) = ui.frame_mut(id) else {
        return;
    };
    let Some(texture) = &frame.texture else {
        return;
    };
    let source = hover_source(texture.size, amount);
    if texture.source == source {
        return;
    }
    if let Some(texture) = &mut frame.no_relayout().texture {
        texture.source = source;
    }
    ui.repaint(id);
}

fn hover_source(size: Vec2, amount: f32) -> Option<[f32; 4]> {
    if amount <= 0.0 {
        return None;
    }
    // Cover fitting is uniform: cropping the full source about its center before
    // Fit::Cover has the same effect as scaling the final cover crop in place.
    let cropped = size / (1.0 + 0.035 * amount);
    let pos = (size - cropped) * 0.5;
    Some([pos.x(), pos.y(), cropped.x(), cropped.y()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_cover_area_triggers_zoom() {
        let size = Vec2::new(150.0, 213.0);
        assert!(!over_cover(Vec2::new(10.0, 100.0), size));
        assert!(over_cover(Vec2::new(11.0, 11.0), size));
        assert!(over_cover(Vec2::new(160.0, 223.0), size));
        assert!(!over_cover(Vec2::new(161.0, 100.0), size));
        assert!(!over_cover(Vec2::new(100.0, 224.0), size));
    }

    #[test]
    fn hover_crop_preserves_source_center_and_aspect() {
        let size = Vec2::new(300.0, 600.0);
        assert_eq!(hover_source(size, 0.0), None);
        let [x, y, width, height] = hover_source(size, 1.0).unwrap();
        assert!((width / height - 0.5).abs() < 0.001);
        assert!((x + width / 2.0 - 150.0).abs() < 0.001);
        assert!((y + height / 2.0 - 300.0).abs() < 0.001);
        assert!((size.x() / width - 1.035).abs() < 0.001);
    }
}
