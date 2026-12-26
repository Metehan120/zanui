//! Page decode scheduling and image limits for paged and webtoon views.

use crate::frontend::{decode_pool, i18n::tr, images};
use std::{io::Cursor, sync::mpsc, thread};

use eframe::egui;
use image::ImageDecoder as _;
use zanui::backend::chapters::ChapterCollection;

use super::{Reader, view::web_size_adjustment};

const MAX_TEXTURE_EDGE: u32 = 8192;
pub(super) const MAX_TEXTURE_PIXELS: u64 = 16 * 1024 * 1024;
pub(super) const WEB_TEXTURE_PIXELS: u64 = 4 * 1024 * 1024;
const MAX_IMAGE_WIDTH: u32 = 16_384;
const MAX_IMAGE_HEIGHT: u32 = 65_535;
// Keep source image bounds independent of the smaller GPU texture bounds.
pub(super) const MAX_PIXELS: u64 = 32 * 1024 * 1024;
const MAX_DECODE_ALLOC: u64 = 256 * 1024 * 1024;

pub(super) struct Decoded {
    pub(super) image: egui::ColorImage,
    pub(super) native_size: egui::Vec2,
    pub(super) name: String,
}
pub(super) struct DecodeResult {
    pub(super) generation: u64,
    pub(super) result: Result<Decoded, String>,
}

impl Reader {
    pub(super) fn poll_decode(&mut self, ctx: &egui::Context) {
        if let Some(result) = self.decode.as_ref().map(|rx| rx.try_recv())
            && !matches!(result, Err(mpsc::TryRecvError::Empty))
        {
            self.decode = None;
            self.remote_decode = None;
            match result {
                Ok(result) if self.visible && result.generation == self.generation => {
                    match result.result {
                        Ok(decoded) => {
                            self.page_name = decoded.name;
                            self.texture = Some(ctx.load_texture(
                                "local-manga-page",
                                decoded.image,
                                egui::TextureOptions::LINEAR,
                            ));
                        }
                        Err(e) => self.error = Some(format!("Could not load page: {e}")),
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) if self.visible && !self.pending => {
                    self.error = Some(tr!(page_decoder_stopped_unexpectedly).into());
                }
                _ => {}
            }
        }
        if self.visible
            && !self.webtoon
            && self.pending
            && self.decode.is_none()
            && self.web_decode.is_none()
        {
            self.pending = false;
            self.decode = self.spawn_page_decode(ctx, self.page);
        }
    }

    pub(super) fn poll_web_decode(&mut self, ctx: &egui::Context) {
        if let Some((page, generation, result)) = self
            .web_decode
            .as_ref()
            .map(|(page, generation, rx)| (*page, *generation, rx.try_recv()))
            && !matches!(result, Err(mpsc::TryRecvError::Empty))
        {
            self.web_decode = None;
            self.remote_decode = None;
            match result {
                Ok(result)
                    if self.visible && self.webtoon && result.generation == self.generation =>
                {
                    match result.result {
                        Ok(decoded) => {
                            let size = decoded.native_size;
                            if let Some(layout) = self.web_layout {
                                let old = self
                                    .web_sizes
                                    .get(&page)
                                    .copied()
                                    .unwrap_or(egui::vec2(800.0, 1200.0));
                                self.web_adjust += web_size_adjustment(layout, page, old, size);
                            }
                            self.web_sizes.insert(page, size);
                            let texture = ctx.load_texture(
                                format!("webtoon-{page}"),
                                decoded.image,
                                egui::TextureOptions::LINEAR,
                            );
                            self.web_cache.insert(page, (texture, decoded.name));
                        }
                        Err(e) => {
                            self.web_failed.insert(page);
                            self.error = Some(format!("Could not load page {}: {e}", page + 1));
                        }
                    }
                }
                Err(mpsc::TryRecvError::Disconnected)
                    if self.visible && self.webtoon && generation == self.generation =>
                {
                    self.web_failed.insert(page);
                    self.error = Some(tr!(page_decoder_stopped_unexpectedly).into());
                }
                _ => {}
            }
        }
        if !self.visible || !self.webtoon || self.web_decode.is_some() || self.decode.is_some() {
            return;
        }
        let Some(page) = self
            .web_wanted
            .filter(|p| !self.web_cache.contains_key(p) && !self.web_failed.contains(p))
        else {
            return;
        };
        if let Some(rx) = self.spawn_page_decode(ctx, page) {
            self.web_decode = Some((page, self.generation, rx));
        }
    }

    fn spawn_page_decode(
        &mut self,
        ctx: &egui::Context,
        page: usize,
    ) -> Option<mpsc::Receiver<DecodeResult>> {
        let generation = self.generation;
        let max_side = ctx
            .input(|i| i.max_texture_side)
            .clamp(1, MAX_TEXTURE_EDGE as usize) as u32;
        let max_texture_pixels = if self.webtoon {
            WEB_TEXTURE_PIXELS
        } else {
            MAX_TEXTURE_PIXELS
        };
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let complete = move |result| {
            let _ = tx.send(DecodeResult { generation, result });
            ctx.request_repaint();
        };
        if let Some(remote) = &self.remote_chapter {
            let pages = remote.pages.clone();
            let runtime = self.picker_runtime.as_ref()?;
            self.remote_decode = Some(runtime.spawn(async move {
                let result = match pages.fetch(page).await {
                    Ok(bytes) => {
                        let decode_bytes = bytes.clone();
                        let result = decode_pool::run(move || {
                            decode_page_bytes(
                                &decode_bytes,
                                String::new(),
                                max_side,
                                max_texture_pixels,
                            )
                        })
                        .await;
                        if result.is_err() {
                            pages.discard_buffered(page, &bytes);
                        }
                        result
                    }
                    Err(error) => Err(error),
                };
                complete(result);
            }));
        } else {
            let (id, chapter) = (self.id?, self.chapter?);
            let collection = self.collection.clone();
            thread::spawn(
                move || match read_local_page(&collection, id, chapter, page) {
                    Ok((bytes, name)) => decode_pool::submit(
                        move || decode_page_bytes(&bytes, name, max_side, max_texture_pixels),
                        complete,
                    ),
                    Err(error) => complete(Err(error)),
                },
            );
        }
        Some(rx)
    }
}

fn read_local_page(
    collection: &ChapterCollection,
    id: i32,
    chapter: u32,
    page: usize,
) -> Result<(Vec<u8>, String), String> {
    let mut source = collection.open_chapter(id, chapter)?;
    let name = source
        .page_name(page)
        .ok_or(tr!(page_index_out_of_range))?
        .to_owned();
    Ok((source.read_page(page)?, name))
}

#[cfg(test)]
pub(super) fn decode_page(
    collection: &ChapterCollection,
    id: i32,
    chapter: u32,
    page: usize,
    max_side: u32,
    max_texture_pixels: u64,
) -> Result<Decoded, String> {
    let (bytes, name) = read_local_page(collection, id, chapter, page)?;
    decode_page_bytes(&bytes, name, max_side, max_texture_pixels)
}

pub(super) fn decode_page_bytes(
    bytes: &[u8],
    name: String,
    max_side: u32,
    max_texture_pixels: u64,
) -> Result<Decoded, String> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_WIDTH);
    limits.max_image_height = Some(MAX_IMAGE_HEIGHT);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    reader.limits(limits.clone());

    // Decoder construction can buffer the entire compressed file (e.g. JPEG).
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let (width, height) = decoder.dimensions();

    if width == 0
        || height == 0
        || width > MAX_IMAGE_WIDTH
        || height > MAX_IMAGE_HEIGHT
        || u64::from(width) * u64::from(height) > MAX_PIXELS
    {
        return Err(format!(
            "Image dimensions {width}×{height} exceed reader limits ({MAX_IMAGE_WIDTH} wide, {MAX_IMAGE_HEIGHT} tall, {MAX_PIXELS} pixels)"
        ));
    }

    // Match ImageReader::decode: reserve the output before giving the codec
    // the remaining allocation budget for its own work.
    limits
        .reserve(decoder.total_bytes())
        .map_err(|e| e.to_string())?;
    decoder.set_limits(limits).map_err(|e| e.to_string())?;
    let image = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    let (texture_width, texture_height) =
        texture_dimensions(width, height, max_side, max_texture_pixels);
    let image = if (texture_width, texture_height) != (width, height) {
        image.thumbnail_exact(texture_width, texture_height)
    } else {
        image
    };
    Ok(Decoded {
        image: images::into_color_image(image),
        native_size: egui::vec2(width as f32, height as f32),
        name,
    })
}

pub(super) fn texture_dimensions(
    width: u32,
    height: u32,
    max_side: u32,
    max_pixels: u64,
) -> (u32, u32) {
    let pixels = f64::from(width) * f64::from(height);
    let scale = 1.0_f64
        .min(f64::from(max_side) / f64::from(width.max(height)))
        .min((max_pixels as f64 / pixels).sqrt());
    let scale_dimension = |value| ((f64::from(value) * scale) as u32).max(1);
    (scale_dimension(width), scale_dimension(height))
}
