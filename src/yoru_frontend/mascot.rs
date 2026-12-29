//! Miso, the cat of the logo, drawn in the logo color of the theme.

use std::sync::{Arc, LazyLock};

use image::{Rgba, RgbaImage, imageops};
use yoru::{
    NodeId, Ui,
    raw_elements::frame::Frame,
    utils::{Color, Size, Vec2},
    widgets::Image,
};

use super::theme;

mod run;
pub(super) use run::running;

/// `docs/icons/zanui.svg` as pixels.
const PICTURE: &[u8] = include_bytes!("../../docs/icons/zanui-256.png");
/// The colors in it.
const FILL: [f32; 3] = [134.0, 232.0, 200.0];
const INK: [f32; 3] = [22.0, 33.0, 29.0];
const WHITE: [f32; 3] = [255.0; 3];
/// Pixels per point, enough for a screen at 200%.
const DENSITY: f32 = 2.0;

/// How much of each pixel is cat, in red, and white of the eyes, in green. The rest is background.
static SHAPES: LazyLock<RgbaImage> = LazyLock::new(|| {
    let mut picture = image::load_from_memory(PICTURE)
        .expect("the logo is a PNG")
        .into_rgba8();
    for pixel in picture.pixels_mut() {
        *pixel = shapes(*pixel);
    }
    picture
});

fn shapes(Rgba([r, g, b, alpha]): Rgba<u8>) -> Rgba<u8> {
    let from_fill = |[r, g, b]: [f32; 3]| [r - FILL[0], g - FILL[1], b - FILL[2]];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (ink, white) = (from_fill(INK), from_fill(WHITE));
    let color = from_fill([r, g, b].map(f32::from));
    // The mix of the two that comes closest to the color.
    let (ii, iw, ww) = (dot(ink, ink), dot(ink, white), dot(white, white));
    let (ci, cw) = (dot(color, ink), dot(color, white));
    let scale = f32::from(alpha) / (ii * ww - iw * iw);
    let byte = |share: f32| (share * scale).round().clamp(0.0, 255.0) as u8;
    Rgba([byte(ci * ww - cw * iw), byte(cw * ii - ci * iw), 0, 255])
}

/// The cat alone, `pixels` wide and high.
fn cat(pixels: u32, ink: Color, eyes: Color) -> RgbaImage {
    let mut cat = imageops::thumbnail(&*SHAPES, pixels, pixels);
    let (ink, eyes) = (ink.get_color(), eyes.get_color());
    for pixel in cat.pixels_mut() {
        let [body, white] = [pixel[0], pixel[1]].map(|share| f32::from(share) / 255.0);
        let covered = body + white;
        let mix = |channel: usize| {
            let color = (ink[channel] * body + eyes[channel] * white) / covered.max(0.001);
            (color * 255.0).round() as u8
        };
        let alpha = (covered.min(1.0) * 255.0).round() as u8;
        *pixel = Rgba([mix(0), mix(1), mix(2), alpha]);
    }
    cat
}

/// The logo's background, the cat, and its eyes.
fn colors() -> (Color, Color, Color) {
    let fill = theme::logo();
    let ink = theme::on_color(fill);
    let white = Color::rgb(255, 255, 255);
    // A white cat, on a dark color, has eyes of that color.
    let eyes = if ink.get_color() == white.get_color() {
        fill
    } else {
        white
    };
    (fill, ink, eyes)
}

/// The logo, `size` wide and high.
pub(super) fn badge(ui: &mut Ui, size: f32, at: Vec2) -> NodeId {
    let (fill, ink, eyes) = colors();
    let pixels = (size * DENSITY).round() as u32;
    let cat = cat(pixels, ink, eyes).into_raw();
    let badge = ui.frame(
        Frame::new(Size::Px(size), Size::Px(size), fill)
            .at(at)
            .radius(theme::radius((size * 0.23).round() as u32)),
    );
    ui.child_of(badge, |ui| {
        Image::new(Arc::new(cat), pixels, pixels)
            .size(Size::Fill, Size::Fill)
            .build(ui);
    });
    badge
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cat_takes_the_colors_it_is_given() {
        let cat = cat(64, Color::rgb(10, 20, 30), Color::rgb(200, 100, 50));
        // At a quarter of the picture: the background, the body, the tail and an eye.
        assert_eq!(cat.get_pixel(0, 0)[3], 0);
        assert_eq!(cat.get_pixel(52, 12)[3], 0);
        for (x, y) in [(22, 44), (45, 35)] {
            assert_eq!(*cat.get_pixel(x, y), Rgba([10, 20, 30, 255]));
        }
        let eyes = cat
            .pixels()
            .filter(|pixel| pixel[0] > 180 && pixel[3] > 200);
        assert!(eyes.count() > 4);
    }
}
