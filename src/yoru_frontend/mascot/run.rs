//! Miso running, drawn point by point, for the moments that take a while.

use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use yoru::{
    NodeId, Ui,
    raw_elements::frame::Frame,
    utils::{Ease, Size},
    widgets::Image,
};

use super::{DENSITY, theme};
use crate::yoru_frontend::Context;

/// One leap.
const LEAP: Duration = Duration::from_millis(620);
/// The size of a picture, in points.
const WIDTH: f32 = 132.0;
const HEIGHT: f32 = 96.0;
const FRAMES: usize = 16;

type Colors = [Rgb; 4];
type Point = (f32, f32);
type Rgb = [f32; 3];

/// The head of `docs/icons/zanui.svg`, around the middle between its eyes, facing right.
const HEAD: [Point; 20] = [
    (-50.0, -38.0),
    (-48.0, -46.0),
    (-42.0, -50.0),
    (-33.0, -47.0),
    (-15.0, -32.0),
    (0.0, -35.0),
    (15.0, -32.0),
    (33.0, -47.0),
    (42.0, -50.0),
    (48.0, -46.0),
    (50.0, -38.0),
    (52.0, -2.0),
    (50.0, 14.0),
    (43.0, 26.0),
    (30.0, 35.0),
    (0.0, 40.0),
    (-30.0, 35.0),
    (-43.0, 26.0),
    (-50.0, 14.0),
    (-52.0, -2.0),
];
const HEAD_SCALE: f32 = 0.36;
/// Rounds the corners of the head, which is drawn that much smaller.
const HEAD_EDGE: f32 = 3.2;
const GROUND: f32 = 82.0;

/// How far a point is outside of a line with round ends.
fn line(p: Point, a: Point, b: Point, radius: f32) -> f32 {
    let (px, py, dx, dy) = (p.0 - a.0, p.1 - a.1, b.0 - a.0, b.1 - a.1);
    let t = ((px * dx + py * dy) / (dx * dx + dy * dy).max(0.001)).clamp(0.0, 1.0);
    (px - dx * t).hypot(py - dy * t) - radius
}

fn ellipse(p: Point, center: Point, rx: f32, ry: f32) -> f32 {
    ((p.0 - center.0) / rx)
        .hypot((p.1 - center.1) / ry)
        .mul_add(rx.min(ry), -rx.min(ry))
}

fn polygon(p: Point, points: &[Point]) -> f32 {
    let mut inside = false;
    let mut distance = f32::MAX;
    for (i, &a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        distance = distance.min(line(p, a, b, 0.0));
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
    }
    if inside { -distance } else { distance }
}

/// Where everything is at one moment of a leap.
struct Pose {
    /// Hip, knee and paw. The two on the far side come first.
    legs: [[Point; 3]; 4],
    rear: Point,
    chest: Point,
    tail: [Point; 4],
    head: Point,
    dashes: [(Point, Point); 4],
}

impl Pose {
    fn new(time: f32) -> Self {
        let wave = |shift: f32| ((time + shift) * std::f32::consts::TAU).sin();
        let lift = 2.6 * wave(0.10);
        let pitch = 2.2 * wave(0.35);
        let rear = (45.0, 53.0 - lift + pitch);
        let chest = (75.0, 52.0 - lift - pitch);
        // Paws go around a flat circle: back along the ground, forward above it.
        let leg = |hip: Point, shift: f32, reach: f32, bend: f32| {
            let turn = (time + shift) * std::f32::consts::TAU;
            let paw = (
                hip.0 + 2.0 + reach * turn.cos(),
                (GROUND - 3.6 - 13.0 * (-turn.sin()).max(0.0)).max(hip.1 + 6.0),
            );
            let (dx, dy) = (paw.0 - hip.0, paw.1 - hip.1);
            let length = dx.hypot(dy).max(1.0);
            let out = bend * (15.5_f32.powi(2) - (length / 2.0).powi(2)).max(4.0).sqrt();
            let knee = (
                hip.0 + dx / 2.0 + dy / length * out,
                hip.1 + dy / 2.0 - dx / length * out,
            );
            [hip, knee, paw]
        };
        let hip = (rear.0 - 1.0, rear.1 + 5.0);
        let shoulder = (chest.0 + 2.0, chest.1 + 5.0);
        let sway = 2.4 * wave(0.6);
        let (x, y) = (rear.0 - 7.0, rear.1 - 5.0);
        let dash = |i: usize, length: f32| {
            let x = (i as f32 * 44.0 + 20.0 - time * 44.0).rem_euclid(176.0) - 30.0;
            ((x, GROUND + 5.0), (x + length, GROUND + 5.0))
        };
        Self {
            legs: [
                leg(hip, 0.16, 15.0, 0.7),
                leg(shoulder, 0.62, 15.0, -0.5),
                leg(hip, 0.0, 15.0, 0.7),
                leg(shoulder, 0.46, 15.0, -0.5),
            ],
            rear,
            chest,
            tail: [
                (x, y),
                (x - 21.0, y + sway * 0.4),
                (x - 5.0, y - 21.0 + sway * 0.7),
                (x - 25.0, y - 21.0 + sway),
            ],
            head: (91.0, 38.0 - lift * 1.2 - pitch),
            dashes: [dash(0, 18.0), dash(1, 18.0), dash(2, 18.0), dash(3, 18.0)],
        }
    }

    fn color(&self, p: Point, scale: f32, [fill, ink, eyes, pupils]: Colors) -> Rgb {
        let mut color = fill;
        let mut paint = |distance: f32, with: Rgb, strength: f32| {
            let share = (0.5 - distance * scale).clamp(0.0, 1.0) * strength;
            for (color, with) in color.iter_mut().zip(with) {
                *color += (with - *color) * share;
            }
        };
        let leg = |[hip, knee, paw]: [Point; 3]| {
            line(p, hip, knee, 4.6)
                .min(line(p, knee, paw, 3.4))
                .min(line(p, paw, (paw.0 + 2.6, paw.1), 3.6))
        };
        let dash = |&(a, b): &(Point, Point)| line(p, a, b, 1.4);
        paint(
            self.dashes.iter().map(dash).fold(f32::MAX, f32::min),
            ink,
            0.35,
        );
        paint(leg(self.legs[0]).min(leg(self.legs[1])), ink, 0.62);
        let [a, b, c, d] = self.tail;
        let tail = line(p, a, b, 3.9)
            .min(line(p, b, c, 3.9))
            .min(line(p, c, d, 3.9));
        let body = line(p, self.rear, self.chest, 12.0);
        let local = (
            (p.0 - self.head.0) / HEAD_SCALE,
            (p.1 - self.head.1) / HEAD_SCALE,
        );
        // Most of the picture is nowhere near the head.
        let near_head = local.0.abs() < 62.0 && local.1.abs() < 62.0;
        let head = if near_head {
            let shrink = HEAD_SCALE - HEAD_EDGE / 50.0;
            let local = ((p.0 - self.head.0) / shrink, (p.1 - self.head.1) / shrink);
            polygon(local, &HEAD) * shrink - HEAD_EDGE
        } else {
            f32::MAX
        };
        paint(
            tail.min(body)
                .min(head)
                .min(leg(self.legs[2]))
                .min(leg(self.legs[3])),
            ink,
            1.0,
        );
        // The eyes look where Miso is going.
        for x in [-15.0, 29.0].into_iter().filter(|_| near_head) {
            let eye = |dx: f32, dy: f32, rx: f32, ry: f32| {
                ellipse(local, (x + dx, dy), rx, ry) * HEAD_SCALE
            };
            paint(eye(0.0, 2.0, 14.0, 16.0), eyes, 1.0);
            paint(eye(3.0, 2.0, 8.0, 11.0), pupils, 1.0);
            paint(eye(5.8, -2.4, 3.2, 3.2), eyes, 1.0);
        }
        color
    }
}

/// Red, green, blue and opacity of every picture, one below the other.
type Film = Arc<Vec<u8>>;

const fn pixels(points: f32) -> usize {
    (points * DENSITY) as usize
}

fn draw(colors: Colors) -> Film {
    let (width, height) = (pixels(WIDTH), pixels(HEIGHT));
    let mut film = Vec::with_capacity(width * height * FRAMES * 4);
    for frame in 0..FRAMES {
        let pose = Pose::new(frame as f32 / FRAMES as f32);
        for y in 0..height {
            for x in 0..width {
                let point = ((x as f32 + 0.5) / DENSITY, (y as f32 + 0.5) / DENSITY);
                let color = pose.color(point, DENSITY, colors);
                film.extend(color.map(|channel| (channel * 255.0).round() as u8));
                film.push(255);
            }
        }
    }
    Arc::new(film)
}

/// The film in these colors. The last one is kept, since the colors rarely change.
fn film(colors: Colors) -> Film {
    static LAST: Mutex<Option<(Colors, Film)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    match &*last {
        Some((of, film)) if *of == colors => film.clone(),
        _ => {
            let film = draw(colors);
            *last = Some((colors, film.clone()));
            film
        }
    }
}

/// Miso running on a tile in the colors of the logo.
pub(in crate::yoru_frontend) fn running(ui: &mut Ui, cx: &Context) -> NodeId {
    let (fill, ink, eyes) = super::colors();
    let radius = theme::radius(18);
    let tile = ui.frame(Frame::new(Size::Px(WIDTH), Size::Px(HEIGHT), fill).radius(radius));
    let colors = [fill, ink, eyes, ink].map(|color| {
        let [r, g, b, _] = color.get_color();
        [r, g, b]
    });
    cx.task(
        ui,
        tile,
        async move { tokio::task::spawn_blocking(move || film(colors)).await },
        move |ui, film| {
            let Ok(film) = film else { return };
            ui.child_of(tile, |ui| play(ui, film, radius));
        },
    );
    tile
}

fn play(ui: &mut Ui, film: Film, radius: u32) {
    let (width, height) = (pixels(WIDTH) as f32, pixels(HEIGHT) as f32);
    let image = Image::new(film, width as u32, height as u32 * FRAMES as u32)
        .size(Size::Fill, Size::Fill)
        .source(0.0, 0.0, width, height)
        .build(ui);
    if let Some(mut image) = ui.frame_mut(image) {
        image.style.radius = radius.into();
    }
    let leaping = Rc::new(Cell::new(false));
    ui.on_update(image, move |ui, image| {
        if leaping.replace(true) {
            return;
        }
        let leaping = leaping.clone();
        let mut shown = 0;
        ui.animate(image, LEAP, Ease::Linear, move |ui, image, t| {
            leaping.set(t < 1.0);
            let next = (t * FRAMES as f32) as usize % FRAMES;
            if next != shown
                && let Some(frame) = ui.frame_mut(image)
                && let Some(texture) = &mut frame.no_relayout().texture
            {
                shown = next;
                texture.source = Some([0.0, next as f32 * height, width, height]);
                ui.repaint(image);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn miso_runs_in_the_given_colors_and_every_picture_differs() {
        let (fill, ink) = ([0.5, 0.9, 0.8], [0.1, 0.1, 0.1]);
        let film = draw([fill, ink, [1.0; 3], ink]);
        let size = pixels(WIDTH) * pixels(HEIGHT) * 4;
        let pictures: Vec<_> = film.chunks(size).collect();
        assert_eq!(pictures.len(), FRAMES);
        assert_eq!(pictures[0][..4], [128, 230, 204, 255]);
        for (index, picture) in pictures.iter().enumerate() {
            assert_ne!(*picture, pictures[(index + 1) % FRAMES]);
            for color in [[26, 26, 26, 255], [255; 4]] {
                assert!(picture.chunks(4).any(|pixel| pixel == color));
            }
        }
    }
}
