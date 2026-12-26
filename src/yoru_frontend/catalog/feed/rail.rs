use std::{cell::Cell, rc::Rc};

use yoru::{
    NodeId, Ui,
    input::{MouseButton, MouseKind},
    layout::Axis,
    raw_elements::frame::Frame,
    utils::{Area, Bounds, Size, Vec2},
    widgets::{ScrollArea, ScrollAreaHandle},
};

use super::super::{Context, cards};
use crate::yoru_frontend::{CLEAR, drag_scroll, page, theme};

pub(in crate::yoru_frontend::catalog) const POSTER_GAP: f32 = page::GAP;
const PLACEHOLDERS: usize = 8;
const END_THRESHOLD: f32 = 48.0;
const BAR_PROXIMITY: f32 = 8.0;
#[derive(Clone)]
pub(in crate::yoru_frontend::catalog) struct Rail {
    root: NodeId,
    pub(in crate::yoru_frontend::catalog) viewport: ScrollAreaHandle,
    clipped: Rc<Cell<Option<Bounds>>>,
    restore: Rc<Cell<Option<f32>>>,
    restore_task: Rc<Cell<Option<yoru::HookId>>>,
}

#[derive(Clone, Copy)]
pub(in crate::yoru_frontend::catalog) struct Metrics {
    pub offset: f32,
    pub width: f32,
    pub extent: f32,
}

impl Metrics {
    pub fn max_offset(self) -> f32 {
        (self.extent - self.width).max(0.0)
    }

    pub fn near_end(self) -> bool {
        self.extent - self.width - self.offset <= END_THRESHOLD
    }
}

/// The edge fades are painted in the page's color, which glass has none of.
pub(in crate::yoru_frontend::catalog) fn fades(cx: &Context) -> bool {
    let settings = cx.settings.borrow();
    settings.look.shelf_fades && !settings.glass_home_page
}

impl Rail {
    /// The viewport is exclusively horizontal. Leave vertical wheel routing to
    /// the parent and let Yoru handle trackpads, Shift-wheel and thumb dragging.
    pub fn mount(ui: &mut Ui, cx: &Context, height: f32, gap: f32, fades: bool) -> Self {
        let root = ui.frame(Frame::new(Size::Fill, Size::Px(height), CLEAR).clip(true));
        let mut viewport = None;
        let mut edges = None;
        ui.child_of(root, |ui| {
            viewport = Some(
                ScrollArea::new(Size::Fill, Size::Fill)
                    .horizontal(true)
                    .gap(gap)
                    .scroll_bar(false)
                    .build(ui, |_| {}),
            );
            if fades {
                // Solid at the outer edge and clear towards the cards. Yoru's 0° points up.
                edges = Some([90.0, 270.0].map(|angle| {
                    let clear = theme::alpha(theme::background(), 0);
                    let mut edge =
                        Frame::new(Size::Px(0.0), Size::Fill, clear).gradient(clear, angle);
                    // A sibling overlay does not move with the cards or take their input.
                    edge.geometry.layer = 8;
                    edge.visible = false;
                    ui.frame(edge)
                }));
            }
        });
        let rail = Self {
            root,
            viewport: viewport.expect("rail viewport mounted"),
            clipped: Rc::default(),
            restore: Rc::default(),
            restore_task: Rc::default(),
        };
        drag_scroll::horizontal(rail.viewport.root, Some(rail.clipped.clone()));
        let clips = cx.clips.clone();
        let modals = cx.modals.clone();
        let pointer = Rc::new(Cell::new(None));
        let grabbed = Rc::new(Cell::new(false));
        let view = rail.clone();
        let cursor = pointer.clone();
        let dragging = grabbed.clone();
        let bar_modals = modals.clone();
        let event = ui.on_mouse_event(move |ui, event| {
            cursor.set(Some(event.cursor));
            let blocked = bar_modals.is_open();
            match event.kind {
                MouseKind::Press(MouseButton::Left) if !blocked => {
                    dragging.set(
                        view.clipped
                            .get()
                            .is_some_and(|clip| clip.contains(event.cursor))
                            && ui.frame_mut(view.viewport.root).is_some_and(|frame| {
                                frame.geometry.thumb(Axis::Horizontal).is_some_and(|thumb| {
                                    let slack = Vec2::new(0.0, 4.0);
                                    Bounds::new(thumb.pos - slack, thumb.end() + slack)
                                        .contains(event.cursor)
                                })
                            }),
                    );
                }
                MouseKind::Release(MouseButton::Left) => dragging.set(false),
                _ => (),
            }
            view.update_bar(ui, cursor.get(), dragging.get(), blocked);
        });
        let cancel_thumb = grabbed.clone();
        let focus = ui.on_window_focus(move |_, focused| {
            if !focused {
                cancel_thumb.set(false);
            }
        });
        let hook = Rc::new(Cell::new(None));
        let cleanup = hook.clone();
        hook.set(Some(ui.add_on_draw(move |ui| {
            // Global mouse listeners are not scoped to a node by Yoru.
            if ui.root_of(root).is_none() {
                ui.remove_event(event);
                ui.remove_event(focus);
                if let Some(id) = cleanup.take() {
                    ui.remove_on_draw(id);
                }
            }
        })));

        let view = rail.clone();
        let mut last_layout = None;
        let mut in_content = None;
        let mut last_scroll = Vec2::ZERO;
        ui.on_update(root, move |ui, _| {
            if ui
                .frame_mut(root)
                .is_some_and(|frame| frame.geometry.height == Size::Px(0.0))
            {
                view.clipped.set(None);
                return;
            }
            let Some(g) = ui.frame_mut(view.viewport.root).map(|frame| frame.geometry) else {
                return;
            };
            let mut clip = Area::new(Vec2::ZERO, ui.window_size()).bounds();
            let mut scroll = Vec2::ZERO;
            for &ancestor in &clips {
                if let Some(frame) = ui.frame_mut(ancestor) {
                    clip = clip.intersect(frame.geometry.area().bounds());
                    scroll = scroll + frame.geometry.scroll;
                }
            }
            let area = g.area();
            if g.size.x() > 0.0 && g.size.y() > 0.0 && last_layout != Some(area) {
                // Off-screen nodes keep their last Yoru geometry. Use the
                // ancestor scroll at that layout, not the old screen position.
                last_layout = Some(area);
                in_content = Some(area.translate(last_scroll));
            }
            let clipped = in_content
                .map(|area| area.translate(-scroll).bounds())
                .filter(|area| clip.overlaps(*area))
                .map(|area| clip.intersect(area));
            view.clipped.set(clipped);
            if last_scroll != scroll {
                last_scroll = scroll;
                view.settle(ui);
            }
            let end = (g.content.x() - g.size.x()).max(0.0);
            if clipped.is_some()
                && g.content.x() > 0.0
                && view.restore_task.get().is_none()
                && let Some(x) = view.restore.take()
            {
                ui.set_scroll(view.viewport.root, Vec2::new(x.min(end), 0.0));
            }
            if let Some(edges) = edges {
                let width = (g.size.x() * 0.2).min(80.0);
                let x = view.viewport.scroll(ui).x();
                for (node, left, hidden) in [(edges[0], true, x), (edges[1], false, end - x)] {
                    let opacity = ((hidden / width.max(1.0)).clamp(0.0, 1.0) * 255.0) as u8;
                    if let Some(mut frame) = ui.frame_mut(node) {
                        let visible = opacity > 0 && clipped.is_some();
                        let color = theme::alpha(theme::background(), opacity);
                        let offset = Vec2::new(if left { 0.0 } else { g.size.x() - width }, 0.0);
                        if frame.visible != visible {
                            frame.visible = visible;
                        }
                        if frame.style.color != color
                            || frame.geometry.offset != offset
                            || frame.geometry.width != Size::Px(width)
                        {
                            frame.style.color = color;
                            frame.geometry.width = Size::Px(width);
                            frame.geometry.offset = offset;
                        }
                    }
                }
            }
            view.update_bar(ui, pointer.get(), grabbed.get(), modals.is_open());
        });
        rail.settle(ui);
        rail
    }

    pub fn context(&self, cx: &Context) -> Context {
        cx.clipped_to(self.viewport.root)
    }

    pub fn is_panning(&self) -> bool {
        drag_scroll::is_panning(self.viewport.root)
    }

    /// Fills the rail with cards that have no title yet, until the caller removes them.
    pub fn placeholders(&self, ui: &mut Ui, cx: &Context) -> Vec<NodeId> {
        let width = cards::shelf_width();
        self.set_height(ui, cards::height(width));
        let mut added = Vec::new();
        ui.child_of(self.viewport.content, |ui| {
            let rail = self.clone();
            added = cards::placeholders(ui, cx, PLACEHOLDERS, Size::Px(width), width, move |ui| {
                rail.metrics(ui).is_some()
            });
        });
        added
    }

    pub fn set_height(&self, ui: &mut Ui, height: f32) {
        if let Some(mut frame) = ui.frame_mut(self.root) {
            frame.geometry.height = Size::Px(height);
        }
    }

    pub fn restore(&self, ui: &mut Ui, x: f32) {
        if let Some(id) = self.restore_task.take() {
            ui.remove_on_layout(id);
        }
        self.restore.set((x > 0.0).then_some(x));
        if x > 0.0 {
            // An existing viewport may still have the previous (or skeleton) extent.
            crate::yoru_frontend::motion::after_layout_tracked(
                ui,
                self.root,
                &self.restore_task,
                |ui, root| ui.repaint(root),
            );
        }
    }

    pub fn settle(&self, ui: &mut Ui) {
        // Updates precede layout; run once more after mounting or appending has laid out.
        crate::yoru_frontend::motion::after_layout(ui, self.root, |ui, root| ui.repaint(root));
    }

    pub fn metrics(&self, ui: &mut Ui) -> Option<Metrics> {
        self.clipped.get()?;
        if self.restore.get().is_some() && self.restore_task.get().is_some() {
            return None;
        }
        let g = ui.frame_mut(self.viewport.root)?.geometry;
        (g.size.x() > 0.0).then_some(Metrics {
            offset: g.scroll.x(),
            width: g.size.x(),
            extent: g.content.x(),
        })
    }

    fn update_bar(&self, ui: &mut Ui, pointer: Option<Vec2>, grabbed: bool, blocked: bool) {
        let Some(mut frame) = ui.frame_mut(self.viewport.root) else {
            return;
        };
        let enabled = !blocked
            && (grabbed
                || self.clipped.get().is_some_and(|clip| {
                    pointer.is_some_and(|p| {
                        let bottom = frame.geometry.area().end().y();
                        near_bar(clip, p, bottom)
                    })
                }));
        if frame.geometry.scroll_bar != enabled {
            frame.geometry.scroll_bar = enabled;
        }
    }
}

fn near_bar(clip: Bounds, pointer: Vec2, bottom: f32) -> bool {
    // The native 6 px thumb sits 2 px in from the bottom.
    clip.contains(pointer) && pointer.y() >= bottom - 8.0 - BAR_PROXIMITY
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pagination_uses_horizontal_remaining_distance() {
        let g = Metrics {
            offset: 451.0,
            width: 500.0,
            extent: 1000.0,
        };
        assert_eq!(g.max_offset(), 500.0);
        assert!(!g.near_end());
        assert!(Metrics { offset: 452.0, ..g }.near_end());
        let short = Metrics {
            offset: 0.0,
            extent: 150.0,
            ..g
        };
        assert_eq!(short.max_offset(), 0.0);
        assert!(short.near_end());
    }

    #[test]
    fn pointer_must_be_near_the_unclipped_bottom_edge_and_inside_the_clip() {
        let clip = Bounds::new(Vec2::new(50.0, 40.0), Vec2::new(250.0, 200.0));
        assert!(near_bar(clip, Vec2::new(150.0, 188.0), 200.0));
        assert!(!near_bar(clip, Vec2::new(150.0, 150.0), 200.0));
        assert!(!near_bar(clip, Vec2::new(20.0, 188.0), 200.0));
        assert!(!near_bar(clip, Vec2::new(150.0, 188.0), 220.0));
    }
}
