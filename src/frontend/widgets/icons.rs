use eframe::egui::{self, Color32, Stroke, pos2};

#[derive(Clone, Copy)]
pub enum Icon {
    Home,
    Discover,
    Search,
    Library,
    Characters,
    Statistics,
    Account,
    Bell,
    Lock,
    Info,
    Settings,
    Left,
    Right,

    Plus,
    Minus,
    Refresh,
    External,
    Heart,
}

/// Small vector icons keep navigation independent of system font glyph coverage.
pub fn icon(painter: &egui::Painter, rect: egui::Rect, kind: Icon, color: Color32) {
    let p = |x: f32, y: f32| {
        pos2(
            rect.left() + x * rect.width(),
            rect.top() + y * rect.height(),
        )
    };
    let stroke = Stroke::new(1.5_f32, color);
    let line = |points: &[(f32, f32)]| {
        painter.add(egui::Shape::line(
            points.iter().map(|&(x, y)| p(x, y)).collect(),
            stroke,
        ));
    };
    match kind {
        Icon::Home => {
            line(&[(0.1, 0.43), (0.5, 0.1), (0.9, 0.43)]);
            line(&[
                (0.23, 0.38),
                (0.23, 0.88),
                (0.43, 0.88),
                (0.43, 0.63),
                (0.63, 0.63),
                (0.63, 0.88),
                (0.8, 0.88),
                (0.8, 0.38),
            ]);
        }
        Icon::Discover => {
            painter.circle_stroke(rect.center(), rect.width() * 0.42, stroke);
            line(&[
                (0.65, 0.28),
                (0.56, 0.58),
                (0.3, 0.72),
                (0.43, 0.42),
                (0.65, 0.28),
            ]);
        }
        Icon::Search => {
            painter.circle_stroke(p(0.43, 0.43), rect.width() * 0.29, stroke);
            line(&[(0.65, 0.65), (0.9, 0.9)]);
        }
        Icon::Library => {
            line(&[
                (0.15, 0.15),
                (0.15, 0.86),
                (0.35, 0.86),
                (0.35, 0.15),
                (0.15, 0.15),
            ]);
            line(&[(0.49, 0.15), (0.49, 0.86)]);
            line(&[(0.65, 0.2), (0.85, 0.85)]);
        }
        Icon::Characters => {
            painter.circle_stroke(p(0.38, 0.29), rect.width() * 0.16, stroke);
            line(&[
                (0.08, 0.86),
                (0.11, 0.65),
                (0.25, 0.55),
                (0.51, 0.55),
                (0.65, 0.65),
                (0.68, 0.86),
            ]);
            line(&[(0.7, 0.2), (0.83, 0.29), (0.79, 0.43)]);
            line(&[(0.77, 0.58), (0.9, 0.68), (0.93, 0.86)]);
        }
        Icon::Statistics => {
            for (x, top) in [(0.2, 0.58), (0.5, 0.22), (0.8, 0.4)] {
                line(&[(x, 0.86), (x, top)]);
            }
        }
        Icon::Account => {
            painter.circle_stroke(p(0.5, 0.3), rect.width() * 0.2, stroke);
            line(&[
                (0.12, 0.9),
                (0.15, 0.7),
                (0.33, 0.59),
                (0.67, 0.59),
                (0.85, 0.7),
                (0.88, 0.9),
            ]);
        }
        Icon::Bell => {
            line(&[
                (0.18, 0.72),
                (0.27, 0.59),
                (0.27, 0.35),
                (0.32, 0.2),
                (0.5, 0.13),
                (0.68, 0.2),
                (0.73, 0.35),
                (0.73, 0.59),
                (0.82, 0.72),
                (0.18, 0.72),
            ]);
            line(&[(0.4, 0.84), (0.5, 0.88), (0.6, 0.84)]);
        }
        Icon::Lock => {
            line(&[
                (0.27, 0.46),
                (0.27, 0.3),
                (0.33, 0.16),
                (0.5, 0.1),
                (0.67, 0.16),
                (0.73, 0.3),
                (0.73, 0.46),
            ]);
            line(&[
                (0.18, 0.46),
                (0.82, 0.46),
                (0.82, 0.9),
                (0.18, 0.9),
                (0.18, 0.46),
            ]);
            painter.circle_filled(p(0.5, 0.67), rect.width() * 0.045, color);
        }
        Icon::Info => {
            painter.circle_stroke(rect.center(), rect.width() * 0.42, stroke);
            painter.circle_filled(p(0.5, 0.3), rect.width() * 0.045, color);
            line(&[(0.5, 0.45), (0.5, 0.72)]);
        }
        Icon::Settings => {
            painter.circle_stroke(rect.center(), rect.width() * 0.25, stroke);
            for (a, b) in [
                ((0.5, 0.04), (0.5, 0.19)),
                ((0.5, 0.81), (0.5, 0.96)),
                ((0.04, 0.5), (0.19, 0.5)),
                ((0.81, 0.5), (0.96, 0.5)),
                ((0.17, 0.17), (0.28, 0.28)),
                ((0.72, 0.72), (0.83, 0.83)),
                ((0.17, 0.83), (0.28, 0.72)),
                ((0.72, 0.28), (0.83, 0.17)),
            ] {
                line(&[a, b]);
            }
        }
        Icon::Left => line(&[(0.62, 0.18), (0.3, 0.5), (0.62, 0.82)]),
        Icon::Right => line(&[(0.38, 0.18), (0.7, 0.5), (0.38, 0.82)]),

        Icon::Minus => line(&[(0.15, 0.5), (0.85, 0.5)]),
        Icon::Plus => {
            line(&[(0.5, 0.15), (0.5, 0.85)]);
            line(&[(0.15, 0.5), (0.85, 0.5)]);
        }
        Icon::Refresh => {
            line(&[
                (0.85, 0.4),
                (0.8, 0.22),
                (0.62, 0.12),
                (0.35, 0.12),
                (0.15, 0.3),
                (0.1, 0.56),
                (0.23, 0.8),
                (0.47, 0.89),
                (0.75, 0.8),
            ]);
            line(&[(0.65, 0.4), (0.88, 0.43), (0.9, 0.2)]);
        }
        Icon::External => {
            line(&[(0.55, 0.14), (0.88, 0.14), (0.88, 0.47)]);
            line(&[(0.88, 0.14), (0.38, 0.64)]);
            line(&[
                (0.36, 0.17),
                (0.14, 0.17),
                (0.14, 0.87),
                (0.83, 0.87),
                (0.83, 0.64),
            ]);
        }
        Icon::Heart => line(&[
            (0.5, 0.88),
            (0.12, 0.49),
            (0.08, 0.29),
            (0.22, 0.15),
            (0.39, 0.15),
            (0.5, 0.3),
            (0.61, 0.15),
            (0.78, 0.15),
            (0.92, 0.29),
            (0.88, 0.49),
            (0.5, 0.88),
        ]),
    }
}
