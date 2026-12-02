use std::{io::Cursor, sync::Arc};

use eframe::egui::{self, Vec2};
use tokio::sync::Semaphore;

use super::super::decode_pool;

pub(super) const MAX_EDGE: u32 = 1600;

pub(super) async fn decode_with_permit(
    bytes: Arc<Vec<u8>>,
    target: u32,
    slots: Arc<Semaphore>,
) -> Result<(egui::ColorImage, u32), String> {
    with_decode_permit(slots, move || decode(&bytes, target)).await
}

async fn with_decode_permit<T: Send + 'static>(
    slots: Arc<Semaphore>,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let permit = slots
        .acquire_owned()
        .await
        .map_err(|error| error.to_string())?;
    decode_pool::run(move || {
        // A started decode cannot be aborted. Keep the permit until it exits.
        let _permit = permit;
        work()
    })
    .await
}

pub(super) fn upload_target(size: Vec2, pixels_per_point: f32) -> u32 {
    let edge = (size.max_elem() * pixels_per_point)
        .ceil()
        .clamp(1.0, MAX_EDGE as f32) as u32;
    edge.max(128).next_power_of_two().min(MAX_EDGE)
}

pub(super) fn decode(bytes: &[u8], target: u32) -> Result<(egui::ColorImage, u32), String> {
    let _activity = zanui::backend::timing::span(zanui::backend::timing::Category::Image);
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;

    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);

    let decoded = reader.decode().map_err(|error| error.to_string())?;
    let source_edge = decoded.width().max(decoded.height());
    let edge = target.min(MAX_EDGE).min(source_edge).max(1);
    let decoded = if edge == source_edge {
        decoded
    } else {
        decoded.thumbnail(edge, edge)
    };

    Ok((into_color_image(decoded), source_edge))
}

pub(in crate::frontend) fn into_color_image(image: image::DynamicImage) -> egui::ColorImage {
    use image::DynamicImage::*;

    let size = [image.width() as usize, image.height() as usize];
    // Convert straight into egui's premultiplied buffer rather than expanding
    // RGB and grayscale images into a separate RGBA buffer first.
    match image {
        ImageRgb8(pixels) => egui::ColorImage::from_rgb(size, pixels.as_raw()),
        ImageLuma8(pixels) => egui::ColorImage::from_gray(size, pixels.as_raw()),
        ImageLumaA8(pixels) => egui::ColorImage::new(
            size,
            pixels
                .as_raw()
                .chunks_exact(2)
                .map(|p| egui::Color32::from_rgba_unmultiplied(p[0], p[0], p[0], p[1]))
                .collect(),
        ),
        ImageRgba8(pixels) => egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_raw()),
        other => egui::ColorImage::from_rgba_unmultiplied(size, other.into_rgba8().as_raw()),
    }
}
