use std::{collections::BTreeMap, io::Cursor, ops::Range, sync::Arc};

use image::ImageDecoder as _;
use tokio::sync::{Semaphore, SemaphorePermit, watch};
use yoru::{
    NodeId, Ui,
    raw_elements::frame::Frame,
    utils::{Color, Size, Vec2},
    wgpu,
    widgets::Image,
};
use zanui::backend::{
    local_manga::{ImageArchive, ImageFolder, LocalManga, LocalMangaSource, SourceKind},
    manga_pages::RemoteChapter,
};

use super::store::Fit;

// At most one worker holds compressed bytes and decoder scratch, even while
// switching routes. Only the visible images are installed, directly on the GPU.
static DECODE: Semaphore = Semaphore::const_new(1);
// Match the egui reader's source bounds; a single worker owns decode scratch.
const MAX_DECODE_ALLOC: u64 = 256 * 1024 * 1024;
const MAX_DECODE_PIXELS: u64 = 32 * 1024 * 1024;
const MAX_TEXTURE_EDGE: u32 = 8192;
const TEXTURE_PIXELS: u32 = 16 * 1024 * 1024;
const WEB_TEXTURE_PIXELS: u32 = 4 * 1024 * 1024;
// Switching modes can retain the paged texture plus two new strip textures.
const VISIBLE_PAGES: usize = 3;
const _: () = assert!(
    4 * (TEXTURE_PIXELS as usize + (VISIBLE_PAGES - 1) * WEB_TEXTURE_PIXELS as usize)
        <= 96 * 1024 * 1024
);
// Pages decoded past the visible ones may hold at most half of the texture limit
// above (and at most this many pages), so reading never outgrows the budget.
const AHEAD_BYTES: usize = 48 * 1024 * 1024;
const AHEAD_PAGES: usize = 6;
const GAP: f32 = 6.0;
const ESTIMATE: Vec2 = Vec2::new(800.0, 1200.0);
const BLACK: Color = Color::hex(0x121215);

#[derive(Clone)]
pub(super) enum Source {
    Local(LocalManga),
    Remote(Arc<RemoteChapter>),
}

pub(super) struct Decoded {
    size: Vec2,
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    _permit: SemaphorePermit<'static>,
}

pub(super) async fn decode(
    source: Source,
    page: usize,
    webtoon: bool,
    max_edge: u32,
    mut cancel: watch::Receiver<()>,
) -> Result<Option<Decoded>, String> {
    // The guard travels through the blocking decode and the UI handoff.
    let permit = tokio::select! {
        biased;
        _ = cancel.changed() => return Ok(None),
        permit = DECODE.acquire() => permit.map_err(|e| e.to_string())?,
    };
    let remote = match &source {
        Source::Remote(chapter) => {
            let bytes = tokio::select! {
                biased;
                _ = cancel.changed() => return Ok(None),
                bytes = chapter.fetch(page) => bytes?,
            };
            // The backend buffers successful fetches by default. The reader already
            // holds the visible texture, so don't keep another copy of the download.
            chapter.discard_buffered(page, &bytes);
            Some(bytes)
        }
        Source::Local(_) => None,
    };
    super::store::blocking(move || {
        if cancel.has_changed().is_err() {
            return Ok(None);
        }
        let local;
        let bytes = if let Some(bytes) = &remote {
            bytes.as_slice()
        } else {
            let Source::Local(entry) = source else {
                unreachable!()
            };
            let mut chapter = match entry.source {
                SourceKind::Folder => LocalMangaSource::Folder(ImageFolder::open(&entry.path)?),
                SourceKind::Cbz => LocalMangaSource::Cbz(ImageArchive::open(&entry.path)?),
            };
            if chapter.page_count() != entry.page_count {
                return Err("Page count changed; link this chapter again".into());
            }
            local = chapter.read_page(page)?;
            &local
        };
        if cancel.has_changed().is_err() {
            return Ok(None);
        }
        let (size, rgba, width, height) = decode_bytes(bytes, max_edge, webtoon)?;
        Ok(Some(Decoded {
            size,
            rgba,
            width,
            height,
            _permit: permit,
        }))
    })
    .await
}

fn decode_bytes(
    bytes: &[u8],
    max_edge: u32,
    webtoon: bool,
) -> Result<(Vec2, Vec<u8>, u32, u32), String> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(65_535);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let (w, h) = decoder.dimensions();
    if w == 0
        || h == 0
        || w > 16_384
        || h > 65_535
        || u64::from(w) * u64::from(h) > MAX_DECODE_PIXELS
    {
        return Err(format!(
            "Image dimensions {w} × {h} exceed reader decode limits"
        ));
    }
    limits
        .reserve(decoder.total_bytes())
        .map_err(|e| e.to_string())?;
    decoder.set_limits(limits).map_err(|e| e.to_string())?;
    let img = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    let cap = if webtoon {
        WEB_TEXTURE_PIXELS
    } else {
        TEXTURE_PIXELS
    };
    let (width, height) = texture_size(w, h, max_edge.clamp(1, MAX_TEXTURE_EDGE), cap);
    let rgba = if (width, height) == (w, h) {
        img.into_rgba8()
    } else {
        img.thumbnail_exact(width, height).into_rgba8()
    };
    Ok((
        Vec2::new(w as f32, h as f32),
        rgba.into_raw(),
        width,
        height,
    ))
}

fn texture_size(w: u32, h: u32, max_edge: u32, max_pixels: u32) -> (u32, u32) {
    let pixels = f64::from(w) * f64::from(h);
    let scale = 1.0_f64
        .min(f64::from(max_edge) / f64::from(w.max(h)))
        .min((f64::from(max_pixels) / pixels).sqrt());
    let dim = |n| ((f64::from(n) * scale).floor() as u32).max(1);
    (dim(w), dim(h))
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Mode {
    pub(super) fit: Fit,
    pub(super) zoom: f32,
    pub(super) webtoon: bool,
}

impl Mode {
    fn size(self, native: Vec2, viewport: Vec2) -> Vec2 {
        let width = viewport.x() / native.x();
        let height = viewport.y() / native.y();
        let scale = match self.fit {
            Fit::Page => width.min(height),
            Fit::Zoom => {
                if self.webtoon {
                    self.zoom.min(width)
                } else {
                    self.zoom
                }
            }
            Fit::Width => width,
        };
        // Constrain pathological skinny pages before using their height in the
        // chapter's logical scroll extent.
        (native * scale.min(65_535.0 / native.y())).max(Vec2::new(1.0, 1.0))
    }
}

struct Placement {
    size: Vec2,
    at: Vec2,
}

#[derive(Default)]
struct Layout {
    // In continuous mode, only sizes/offsets are kept for offscreen pages.
    bands: Vec<f32>,
    extent: Vec2,
}

impl Layout {
    fn page_at(&self, y: f32) -> usize {
        let count = self.bands.len().saturating_sub(1);
        self.bands
            .partition_point(|&top| top <= y)
            .saturating_sub(1)
            .min(count.saturating_sub(1))
    }

    fn visible(&self, y: f32, height: f32) -> Range<usize> {
        let count = self.bands.len().saturating_sub(1);
        let end = self
            .bands
            .partition_point(|&top| top < y + height)
            .min(count);
        self.page_at(y)..end
    }
}

pub(super) struct View {
    pub(super) viewport: NodeId,
    extent: NodeId,
    nodes: BTreeMap<usize, NodeId>,
    bytes: BTreeMap<usize, usize>,
    declined: std::collections::BTreeSet<usize>,
    sizes: BTreeMap<usize, Vec2>,
    layout: Layout,
    size: Vec2,
    mode: Mode,
    count: usize,
    active: usize,
    dirty: bool,
    pub(super) visible: Range<usize>,
}

impl View {
    pub(super) fn mount(
        ui: &mut Ui,
        frame: Frame,
        wheel: impl FnMut(&mut Ui, f32) -> bool + 'static,
    ) -> Self {
        let viewport = ui.frame(frame);
        let mut extent = viewport;
        ui.child_of(viewport, |ui| {
            // The extent covers the viewport and handles Ctrl-wheel before the scrollable
            // parent. Returning false lets Yoru route normal and horizontal scrolling.
            let mut frame = Frame::new(Size::Px(0.0), Size::Px(0.0), BLACK);
            frame.set_on_wheel(wheel);
            extent = ui.frame(frame);
        });
        Self {
            viewport,
            extent,
            nodes: BTreeMap::new(),
            bytes: BTreeMap::new(),
            declined: Default::default(),
            sizes: BTreeMap::new(),
            layout: Layout::default(),
            size: Vec2::ZERO,
            mode: Mode {
                fit: Fit::Page,
                zoom: 1.0,
                webtoon: false,
            },
            count: 0,
            active: 0,
            dirty: true,
            visible: 0..0,
        }
    }

    pub(super) fn frame() -> Frame {
        let mut frame = Frame::new(Size::Fill, Size::Fill, BLACK)
            .radius(12)
            .border(1.0, crate::yoru_frontend::theme::border())
            .focus_on_click(true)
            .clip(true)
            .scrollable(true)
            .scrollable_x(true)
            .scroll_bar(true);
        frame.escape = false;
        frame
    }

    pub(super) fn park(&mut self, ui: &mut Ui, active: usize) {
        self.declined.clear();
        // Keeping the active texture while Sources is open avoids reloading
        // or downloading the same image if the user returns to it.
        self.evict(ui, active..active + 1);
        self.visible = 0..0;
    }

    pub(super) fn clear(&mut self, ui: &mut Ui) {
        self.declined.clear();
        self.evict(ui, 0..0);
        self.visible = 0..0;
        ui.set_scroll(self.viewport, Vec2::ZERO);
        self.sizes.clear();
        self.dirty = true;
    }

    pub(super) fn refresh(
        &mut self,
        ui: &mut Ui,
        mode: Mode,
        count: usize,
        jump: Option<usize>,
    ) -> Option<usize> {
        let size = ui
            .frame_mut(self.viewport)
            .map_or(Vec2::ZERO, |frame| frame.geometry.size);
        if size.x() <= 1.0 || size.y() <= 1.0 {
            return None;
        }
        let scroll = ui.scroll_of(self.viewport).unwrap_or(Vec2::ZERO);
        if self.dirty
            || self.size != size
            || self.mode != mode
            || self.count != count
            || jump.is_some()
        {
            let anchor = if self.mode.webtoon && !self.layout.bands.is_empty() {
                let page = self.layout.page_at(scroll.y());
                let top = self.layout.bands[page];
                let height = self
                    .layout
                    .bands
                    .get(page + 1)
                    .copied()
                    .unwrap_or(top + 1.0)
                    - top;
                (page, ((scroll.y() - top) / height.max(1.0)).clamp(0.0, 1.0))
            } else {
                (self.active, 0.0)
            };
            let reset = self.count != count || self.mode.webtoon != mode.webtoon || jump.is_some();
            let reset_paged = reset || self.mode != mode;
            self.active = jump.unwrap_or(anchor.0).min(count.saturating_sub(1));
            self.size = size;
            self.mode = mode;
            self.count = count;
            self.reflow(ui);
            let position = if mode.webtoon && count > 0 {
                let top = self.layout.bands[self.active];
                let next = self.layout.bands[self.active + 1];
                Vec2::new(0.0, top + if reset { 0.0 } else { anchor.1 * (next - top) })
            } else if reset_paged {
                Vec2::ZERO
            } else {
                scroll
            };
            self.set_scroll(ui, position);
            self.dirty = false;
        }
        if count == 0 {
            self.visible = 0..0;
        } else if mode.webtoon {
            let y = ui.scroll_of(self.viewport).unwrap_or(Vec2::ZERO).y();
            self.visible = self.layout.visible(y, size.y());
            self.active = self.layout.page_at(y);
        } else {
            self.visible = self.active..self.active + 1;
        }
        self.visible.end = self.visible.end.min(self.visible.start + VISIBLE_PAGES);
        let keep = self.visible.start..self.visible.end + self.ahead_held();
        self.evict(ui, keep);
        // Pages kept only for look-ahead stay hidden; in paged mode they would
        // otherwise be drawn over the current page.
        for (page, node) in &self.nodes {
            let shown = self.visible.contains(page);
            if let Some(mut frame) = ui.frame_mut(*node) {
                frame.visible = shown;
            }
        }
        Some(self.active)
    }

    /// Pages after the visible ones that are already decoded, within the budget.
    fn ahead_held(&self) -> usize {
        let sizes = (self.visible.end..self.count.min(self.visible.end + AHEAD_PAGES))
            .map(|page| self.bytes.get(&page).copied());
        ahead_count(sizes, AHEAD_BYTES)
    }

    /// The pages worth decoding early: visible ones are never in this range.
    pub(super) fn ahead_wanted(&self) -> Option<usize> {
        if self.visible.is_empty() {
            return None;
        }
        let held = self.ahead_held();
        let next = self.visible.end + held;
        let used: usize = (self.visible.end..next)
            .filter_map(|page| self.bytes.get(&page))
            .sum();
        (next < self.count
            && held < AHEAD_PAGES
            && used < AHEAD_BYTES
            && !self.declined.contains(&next))
        .then_some(next)
    }

    /// Whether a decode of this page is still worth finishing.
    pub(super) fn wants(&self, page: usize) -> bool {
        self.visible.contains(&page)
            || (!self.visible.is_empty()
                && page >= self.visible.end
                && page < self.visible.end + AHEAD_PAGES)
    }

    fn evict(&mut self, ui: &mut Ui, keep: Range<usize>) {
        self.bytes.retain(|page, _| keep.contains(page));
        self.nodes.retain(|page, node| {
            if keep.contains(page) {
                true
            } else {
                ui.remove_element(*node);
                false
            }
        });
    }

    fn reflow(&mut self, ui: &mut Ui) {
        self.layout.bands.clear();
        if self.mode.webtoon {
            let mut top = 0.0;
            self.layout.bands.push(top);
            for page in 0..self.count {
                // This floor also bounds the number of intersecting bands to three,
                // even when a source contains unusually thin, wide images.
                let size = self.page_size(page);
                let min = if page + 1 == self.count {
                    self.size.y()
                } else {
                    self.size.y() * 0.5
                };
                top += (size.y() + GAP).max(min);
                self.layout.bands.push(top);
            }
            self.layout.extent = Vec2::new(self.size.x(), top.max(self.size.y()));
        } else {
            self.layout.extent = self.page_size(self.active).max(self.size);
        }
        if let Some(mut frame) = ui.frame_mut(self.extent) {
            frame.geometry.width = Size::Px(self.layout.extent.x());
            frame.geometry.height = Size::Px(self.layout.extent.y());
        }
        for (&page, &node) in &self.nodes {
            if (!self.mode.webtoon && page != self.active) || page >= self.count {
                continue;
            }
            if let Some(mut frame) = ui.frame_mut(node) {
                let p = self.placement(page);
                frame.geometry.width = Size::Px(p.size.x());
                frame.geometry.height = Size::Px(p.size.y());
                frame.geometry.offset = p.at;
            }
        }
    }

    pub(super) fn displayed_scale(&self, page: usize) -> Option<f32> {
        (self.size.x() > 1.0 && self.size.y() > 1.0).then(|| {
            let native = self.sizes.get(&page).copied().unwrap_or(ESTIMATE);
            self.page_size(page).x() / native.x()
        })
    }

    fn page_size(&self, page: usize) -> Vec2 {
        self.mode.size(
            self.sizes.get(&page).copied().unwrap_or(ESTIMATE),
            self.size,
        )
    }

    fn placement(&self, page: usize) -> Placement {
        let size = self.page_size(page);
        let y = if self.mode.webtoon {
            self.layout.bands[page]
        } else {
            (self.size.y() - size.y()).max(0.0) * 0.5
        };
        Placement {
            size,
            at: Vec2::new((self.size.x() - size.x()).max(0.0) * 0.5, y),
        }
    }

    fn set_scroll(&self, ui: &mut Ui, scroll: Vec2) {
        ui.set_scroll(
            self.viewport,
            scroll
                .max(Vec2::ZERO)
                .min((self.layout.extent - self.size).max(Vec2::ZERO)),
        );
    }

    pub(super) fn scroll_by(&self, ui: &mut Ui, factor: f32) -> bool {
        let before = ui.scroll_of(self.viewport).unwrap_or(Vec2::ZERO);
        self.set_scroll(ui, before + Vec2::new(0.0, self.size.y() * factor));
        ui.scroll_of(self.viewport) != Some(before)
    }

    /// Scrolls by a pixel distance; false at the end of the content.
    pub(super) fn scroll_pixels(&self, ui: &mut Ui, pixels: f32) -> bool {
        let before = ui.scroll_of(self.viewport).unwrap_or(Vec2::ZERO);
        self.set_scroll(ui, before + Vec2::new(0.0, pixels));
        ui.scroll_of(self.viewport) != Some(before)
    }

    pub(super) fn has(&self, page: usize) -> bool {
        self.nodes.contains_key(&page)
    }

    pub(super) fn activity(&self, ui: &Ui) -> Option<bool> {
        let scroll = ui.scroll_of(self.viewport).unwrap_or(Vec2::ZERO);
        let bottom = scroll.y() + self.size.y();
        let mut visible = false;
        for page in self.visible.clone().filter(|&page| self.has(page)) {
            let placement = self.placement(page);
            let end = placement.at.y() + placement.size.y();
            if placement.at.y() < bottom && end > scroll.y() {
                visible = true;
                if page + 1 == self.count && end <= bottom + 1.0 {
                    return Some(true);
                }
            }
        }
        visible.then_some(false)
    }

    pub(super) fn install(
        &mut self,
        ui: &mut Ui,
        page: usize,
        image: Decoded,
    ) -> Result<(), String> {
        let (device, queue) = ui.gpu().ok_or("Reader GPU is unavailable")?;
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let size = wgpu::Extent3d {
            width: image.width,
            height: image.height,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("manga reader page"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            texture.as_image_copy(),
            &image.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(image.width * 4),
                rows_per_image: Some(image.height),
            },
            size,
        );
        let bytes = image.width as usize * image.height as usize * 4;
        if !self.visible.contains(&page) {
            let held: usize = (self.visible.end..self.count)
                .filter(|held| self.nodes.contains_key(held))
                .filter_map(|held| self.bytes.get(&held))
                .sum();
            if held + bytes > AHEAD_BYTES {
                // Too big for the look-ahead share; it is decoded when it is reached.
                self.declined.insert(page);
                return Ok(());
            }
        }
        self.bytes.insert(page, bytes);
        self.sizes.insert(page, image.size);
        self.dirty = true;
        let p = self.placement(page);
        ui.child_of(self.extent, |ui| {
            let node =
                ui.frame(Frame::new(Size::Px(p.size.x()), Size::Px(p.size.y()), BLACK).at(p.at));
            Image::set_gpu_texture_in_place(ui, node, texture, image.width, image.height);
            self.nodes.insert(page, node);
        });
        Ok(())
    }
}

/// How many leading pages fit the budget; a missing size ends the run.
fn ahead_count(sizes: impl Iterator<Item = Option<usize>>, budget: usize) -> usize {
    let mut used = 0;
    let mut count = 0;
    for size in sizes {
        match size {
            Some(size) if used + size <= budget => {
                used += size;
                count += 1;
            }
            _ => break,
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn look_ahead_stops_at_the_budget_or_the_first_gap() {
        let mb = 1024 * 1024;
        let sizes = |list: &[Option<usize>]| ahead_count(list.iter().copied(), 48 * mb);
        assert_eq!(sizes(&[Some(16 * mb), Some(16 * mb), Some(16 * mb), Some(mb)]), 3);
        assert_eq!(sizes(&[Some(4 * mb), None, Some(4 * mb)]), 1);
        assert_eq!(sizes(&[Some(64 * mb)]), 0);
        assert_eq!(sizes(&[]), 0);
    }

    #[test]
    fn extreme_aspect_ratio_stays_inside_texture_budget() {
        for (w, h) in [(10_000, 10_000), (1, 65_535), (16_384, 1), (900, 12_000)] {
            let (w, h) = texture_size(w, h, MAX_TEXTURE_EDGE, WEB_TEXTURE_PIXELS);
            assert!(w > 0 && h > 0 && w.max(h) <= MAX_TEXTURE_EDGE);
            assert!(w * h <= WEB_TEXTURE_PIXELS);
        }
    }

    #[test]
    fn decodes_rgba_and_preserves_the_source_aspect_ratio_for_layout() {
        let image = image::RgbaImage::from_pixel(8, 24, image::Rgba([255, 0, 0, 255]));
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let (source, rgba, w, h) = decode_bytes(bytes.get_ref(), 12, true).unwrap();
        assert_eq!(source, Vec2::new(8.0, 24.0));
        assert_eq!((w, h), (4, 12));
        assert_eq!(rgba.len(), 4 * 4 * 12);
        assert_eq!(&rgba[..4], &[255, 0, 0, 255]);
    }

    #[test]
    fn continuous_layout_excludes_nonintersecting_boundaries() {
        let layout = Layout {
            bands: vec![0.0, 200.0, 400.0, 600.0, 1000.0],
            extent: Vec2::ZERO,
        };
        assert_eq!(layout.visible(200.0, 400.0), 1..3);
        assert_eq!(layout.visible(201.0, 400.0), 1..4);
        assert_eq!(layout.page_at(400.0), 2);
    }
}
