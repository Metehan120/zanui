use eframe::egui::{self, Rect};

const HOVER_MARGIN: f32 = 8.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveals_near_the_track_but_not_in_the_middle_of_the_area() {
        for horizontal in [true, false] {
            for (distance_from_edge, expected) in
                [(3.0, true), (12.0, true), (30.0, false), (100.0, false)]
            {
                let ctx = egui::Context::default();
                let id = egui::Id::unique("scrollbar-proximity-test");
                ctx.data_mut(|data| {
                    data.insert_temp(
                        id,
                        Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(200.0, 200.0)),
                    )
                });
                let pointer = if horizontal {
                    egui::pos2(100.0, 200.0 - distance_from_edge)
                } else {
                    egui::pos2(200.0 - distance_from_edge, 100.0)
                };
                let _ = crate::frontend::tests::run_pass(
                    &ctx,
                    egui::RawInput {
                        events: vec![egui::Event::PointerMoved(pointer)],
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                ui.spacing_mut().scroll.bar_width = 6.0;
                                ui.spacing_mut().scroll.bar_outer_margin = 0.0;
                                assert_eq!(
                                    proximity_style(ui, id, horizontal).active_handle_opacity > 0.0,
                                    expected
                                );
                            });
                        });
                    },
                );
            }
        }
    }
}

pub(in crate::frontend) fn proximity_style(
    ui: &egui::Ui,
    id: egui::Id,
    horizontal: bool,
) -> egui::style::ScrollStyle {
    let mut style = ui.spacing().scroll;
    let near = ui
        .ctx()
        .data(|data| data.get_temp::<Rect>(id))
        .is_some_and(|rect| {
            ui.input(|input| input.pointer.hover_pos())
                .is_some_and(|pointer| {
                    let (coordinate, edge) = if horizontal {
                        (pointer.y, rect.bottom())
                    } else {
                        (pointer.x, rect.right())
                    };
                    let end = edge - style.bar_outer_margin;
                    let start = end - style.bar_width;
                    let distance = (coordinate - coordinate.clamp(start, end)).abs();
                    rect.expand(HOVER_MARGIN).contains(pointer) && distance <= HOVER_MARGIN
                })
        });
    style.active_handle_opacity = if near { 0.65 } else { 0.0 };
    style.active_background_opacity = if near { 0.08 } else { 0.0 };
    style
}

pub(in crate::frontend) fn remember_scrollbar<R>(
    ui: &egui::Ui,
    id: egui::Id,
    horizontal: bool,
    output: &egui::scroll_area::ScrollAreaOutput<R>,
) {
    let mut rect = output.inner_rect;
    if horizontal {
        rect.max.y = rect.min.y + output.content_size.y;
    }
    let rect = rect.intersect(ui.clip_rect());
    ui.ctx().data_mut(|data| data.insert_temp(id, rect));
}
