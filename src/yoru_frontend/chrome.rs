//! Shared shell dimensions and small, font-independent navigation icons.
use std::cell::Cell;

use yoru::{
    NodeId, Ui,
    raw_elements::frame::Frame,
    utils::{Color, Cursor, Size, Vec2},
};

use super::{CLEAR, Context, Route, theme};

pub(super) fn page_inset(window_width: f32) -> f32 {
    if window_width < 1100.0 { 20.0 } else { 32.0 }
}

pub(super) struct Tab {
    route: Route,
    root: NodeId,
    label: NodeId,
    icon: NodeId,
    mark: NodeId,
    active: Cell<bool>,
}

impl Tab {
    pub(super) fn build(ui: &mut Ui, cx: &Context, route: Route, title: &str, width: f32) -> Self {
        let cx = cx.clone();
        let mut frame = Frame::new(Size::Px(width), Size::Px(39.0), CLEAR).radius(8);
        frame.cursor = Some(Cursor::Click);
        frame.set_on_click(move |ui, _| cx.navigate(ui, route));
        tab_colors(&mut frame, false);
        let root = ui.frame(frame);
        let mut children = None;
        ui.child_of(root, |ui| {
            let label = theme::text(title)
                .color(theme::muted())
                .font_size(13.0)
                .width(Size::Px(width - 50.0))
                .height(Size::Px(18.0))
                .at(Vec2::new(42.0, 11.0))
                .selectable(false)
                .build(ui);
            let icon = ui
                .frame(Frame::new(Size::Px(17.0), Size::Px(17.0), CLEAR).at(Vec2::new(15.0, 11.0)));
            draw_icon(ui, icon, route, theme::muted());
            let mark = ui.frame(
                Frame::new(Size::Px(3.0), Size::Px(18.0), CLEAR)
                    .at(Vec2::new(0.0, 10.5))
                    .radius(2),
            );
            children = Some((label, icon, mark));
        });
        let (label, icon, mark) = children.expect("rail button exists");
        Self {
            route,
            root,
            label,
            icon,
            mark,
            active: Cell::new(false),
        }
    }

    pub(super) fn select(&self, ui: &mut Ui, route: Route) {
        let active = route == self.route;
        if self.active.replace(active) == active {
            return;
        }
        if let Some(mut tab) = ui.frame_mut(self.root) {
            tab_colors(&mut tab, active);
        }
        if let Some(mut label) = ui.text_mut(self.label) {
            label.style.color = if active {
                theme::foreground()
            } else {
                theme::muted()
            };
        }
        let color = if active {
            theme::accent()
        } else {
            theme::muted()
        };
        if let Some(mut mark) = ui.frame_mut(self.mark) {
            mark.borrow_mut_style().color = if active { color } else { CLEAR };
        }
        draw_icon(ui, self.icon, self.route, color);
    }
}

fn tab_colors(frame: &mut Frame, active: bool) {
    let selected = theme::surface().lerp(theme::accent(), 0.10);
    let background = if active { selected } else { CLEAR };
    let hover = if active { selected } else { theme::surface() };
    frame.style.color = background;
    frame.set_on_hover(move |_, (mut style, _)| style.color = hover);
    frame.set_on_leave(move |_, (mut style, _)| style.color = background);
}

// The egui sidebar uses normalized 1.5px strokes. Rasterize these tiny icons
// once per theme/selection change instead of depending on Unicode glyphs.
fn draw_icon(ui: &mut Ui, node: NodeId, route: Route, color: Color) {
    const SIDE: usize = 34;
    let [r, g, b, a] = color.get_color();
    let rgb = [r, g, b].map(|v| (v * 255.0).round() as u8);
    let mut rgba = Vec::with_capacity(SIDE * SIDE * 4);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let p = Vec2::new(
                (x as f32 + 0.5) / SIDE as f32,
                (y as f32 + 0.5) / SIDE as f32,
            );
            let d = distance(route, p);
            let coverage = (0.5 + (0.75 / 17.0 - d) * SIDE as f32).clamp(0.0, 1.0);
            rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], (a * coverage * 255.0).round() as u8]);
        }
    }
    ui.load_texture(node, rgba, SIDE as u32, SIDE as u32);
}

fn distance(route: Route, p: Vec2) -> f32 {
    let line = |points: &[(f32, f32)]| -> f32 {
        points
            .windows(2)
            .map(|pair| {
                let from = Vec2::new(pair[0].0, pair[0].1);
                let v = Vec2::new(pair[1].0, pair[1].1) - from;
                let d = p - from;
                let fraction = ((d.x() * v.x() + d.y() * v.y()) / (v.x() * v.x() + v.y() * v.y()))
                    .clamp(0.0, 1.0);
                let delta = d - v * fraction;
                delta.x().hypot(delta.y())
            })
            .fold(f32::INFINITY, f32::min)
    };
    let circle = |x: f32, y: f32, radius: f32| ((p.x() - x).hypot(p.y() - y) - radius).abs();
    match route {
        Route::Home => line(&[(0.1, 0.43), (0.5, 0.1), (0.9, 0.43)]).min(line(&[
            (0.23, 0.38),
            (0.23, 0.88),
            (0.43, 0.88),
            (0.43, 0.63),
            (0.63, 0.63),
            (0.63, 0.88),
            (0.8, 0.88),
            (0.8, 0.38),
        ])),
        Route::Discover => circle(0.5, 0.5, 0.42).min(line(&[
            (0.65, 0.28),
            (0.56, 0.58),
            (0.3, 0.72),
            (0.43, 0.42),
            (0.65, 0.28),
        ])),
        Route::Search => circle(0.43, 0.43, 0.29).min(line(&[(0.65, 0.65), (0.9, 0.9)])),
        Route::Calendar => line(&[
            (0.14, 0.25),
            (0.86, 0.25),
            (0.86, 0.84),
            (0.14, 0.84),
            (0.14, 0.25),
        ])
        .min(line(&[(0.14, 0.43), (0.86, 0.43)]))
        .min(line(&[(0.34, 0.13), (0.34, 0.31)]))
        .min(line(&[(0.66, 0.13), (0.66, 0.31)])),
        Route::Characters => circle(0.38, 0.29, 0.16)
            .min(line(&[
                (0.08, 0.86),
                (0.11, 0.65),
                (0.25, 0.55),
                (0.51, 0.55),
                (0.65, 0.65),
                (0.68, 0.86),
            ]))
            .min(line(&[(0.7, 0.2), (0.83, 0.29), (0.79, 0.43)]))
            .min(line(&[(0.77, 0.58), (0.9, 0.68), (0.93, 0.86)])),
        Route::Statistics => [(0.2, 0.58), (0.5, 0.22), (0.8, 0.4)]
            .into_iter()
            .map(|(x, top)| line(&[(x, 0.86), (x, top)]))
            .fold(f32::INFINITY, f32::min),
        Route::Settings => (0..8).fold(circle(0.5, 0.5, 0.25), |d, spoke| {
            let (s, c) = (spoke as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
            d.min(line(&[
                (0.5 + 0.31 * c, 0.5 + 0.31 * s),
                (0.5 + 0.46 * c, 0.5 + 0.46 * s),
            ]))
        }),
        Route::Account => circle(0.5, 0.3, 0.2).min(line(&[
            (0.12, 0.9),
            (0.15, 0.7),
            (0.33, 0.59),
            (0.67, 0.59),
            (0.85, 0.7),
            (0.88, 0.9),
        ])),
        _ => line(&[
            (0.15, 0.15),
            (0.15, 0.86),
            (0.35, 0.86),
            (0.35, 0.15),
            (0.15, 0.15),
        ])
        .min(line(&[(0.49, 0.15), (0.49, 0.86)]))
        .min(line(&[(0.65, 0.2), (0.85, 0.85)])),
    }
}
