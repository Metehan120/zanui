use std::{
    collections::HashMap,
    io::{Cursor, ErrorKind, Read},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use fast_image_resize::{FilterType, ResizeAlg, ResizeOptions, Resizer};
use image::{DynamicImage, ImageReader, Limits};
use tokio::{runtime::Runtime, sync::Semaphore};
use yoru::{
    Mailbox, NodeId, Ui,
    raw_elements::frame::Frame,
    states::SharedState,
    utils::{Area, Bounds, Fit, Size, Vec2},
};
use zanui::{
    backend::{cache::image::IMAGE_CACHE, settings::Settings},
    persistence::open_regular_import,
};

use super::{artwork_accent, i18n::tr, motion, theme};

// Artwork residency budget, separate from Yoru's shared, growing GPU atlas.
const BUDGET: usize = 96 * 1024 * 1024;
const SIDE_BUDGET: usize = BUDGET / 2;
/// Jobs at once in each `Lane`, and decodes at once in both together.
const JOB_LIMIT: usize = 4;
static DECODES: Semaphore = Semaphore::const_new(JOB_LIMIT);
const MAX_EDGE: u32 = 1024;
const RETRY_AFTER: Duration = Duration::from_secs(60);

/// The largest image a reader can import.
pub(super) const MAX_FILE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, PartialEq)]
enum Source {
    Web(String),
    File(PathBuf),
}

struct Entry {
    node: NodeId,
    source: Source,
    clips: Vec<NodeId>,
    logical_edge: f32,
    position: Position,
    visible: bool,
    nearby: Option<(Side, f32)>,
    decoded_size: Option<usize>,
    wanted: bool,
    resident: usize,
    /// Shared with the frame while it shows them.
    pixels: Option<SharedPixels>,
    revealed: bool,
    loading: bool,
    /// Not on disk, so it waits for a download.
    missing: bool,
    retry_at: Option<Instant>,
}

#[derive(Default)]
struct Position {
    last_layout: Option<Area>,
    in_content: Option<Area>,
}

impl Position {
    fn project(&mut self, laid_out: Area, scroll: Vec2) -> Option<Area> {
        // Fresh geometry already reflects the current scroll. A culled node keeps
        // its old geometry, so reuse its last content-space position in that case.
        if laid_out.size.x() > 0.0 && laid_out.size.y() > 0.0 && self.last_layout != Some(laid_out)
        {
            self.last_layout = Some(laid_out);
            self.in_content = Some(laid_out.translate(scroll));
        }
        Some(self.in_content?.translate(-scroll))
    }
}

type Pixels = (Vec<u8>, u32, u32);
type SharedPixels = (Arc<Vec<u8>>, u32, u32);
type Completion = (NodeId, Lane, Loaded);

/// Artwork on disk never waits for slow downloads.
#[derive(Clone, Copy)]
enum Lane {
    Disk,
    Web,
}

enum Loaded {
    Pixels(Pixels),
    /// The disk has no copy; it has to be downloaded.
    Missing,
    Failed,
}

impl From<Option<Pixels>> for Loaded {
    fn from(pixels: Option<Pixels>) -> Self {
        pixels.map_or(Self::Failed, Self::Pixels)
    }
}

pub(super) struct Artwork {
    runtime: Arc<Runtime>,
    mailbox: Option<Mailbox<Completion>>,
    entries: Vec<Entry>,
    /// By `Lane`.
    in_flight: [usize; 2],
}

impl Artwork {
    pub(super) fn install(
        ui: &mut Ui,
        runtime: Arc<Runtime>,
        settings: SharedState<Settings>,
    ) -> SharedState<Self> {
        let artwork = ui.add_state(Self {
            runtime,
            mailbox: None,
            entries: Vec::new(),
            in_flight: [0; 2],
        });
        let received = artwork.clone();
        let mailbox = ui.on_message(move |ui, completion| {
            super::controls::set_motion(settings.borrow().motion);
            received
                .borrow_mut()
                .apply_completion(ui, &settings, completion);
        });
        artwork.borrow_mut().mailbox = Some(mailbox);
        artwork
    }

    pub(super) fn add(
        &mut self,
        ui: &mut Ui,
        url: &str,
        width: f32,
        height: f32,
        clips: &[NodeId],
    ) -> NodeId {
        let source = (!url.is_empty()).then(|| Source::Web(url.into()));
        self.mount(ui, source, width, height, clips)
    }

    pub(super) fn add_file(
        &mut self,
        ui: &mut Ui,
        path: PathBuf,
        width: f32,
        height: f32,
        clips: &[NodeId],
    ) -> NodeId {
        self.mount(ui, Some(Source::File(path)), width, height, clips)
    }

    fn mount(
        &mut self,
        ui: &mut Ui,
        source: Option<Source>,
        width: f32,
        height: f32,
        clips: &[NodeId],
    ) -> NodeId {
        let node = ui.frame(
            Frame::new(Size::Px(width), Size::Px(height), theme::surface())
                .radius(theme::radius(7)),
        );
        let Some(source) = source else {
            return node;
        };
        // A page that is drawn again, such as with fresh details, keeps the artwork it had.
        let before = self.entries.iter().rev().find(|entry| {
            (entry.revealed || entry.resident != 0)
                && entry.source == source
                && !clips.is_empty()
                && entry.clips.first() == clips.first()
        });
        let revealed = before.is_some();
        // A file may have been replaced under the same name.
        let pixels = before
            .filter(|entry| {
                matches!(source, Source::Web(_)) && entry.logical_edge == width.max(height)
            })
            .and_then(|entry| entry.pixels.clone())
            .filter(|pixels| show(ui, node, pixels));
        let size = pixels
            .as_ref()
            .map(|&(_, width, height)| texture_cost(width, height));
        self.entries.push(Entry {
            node,
            source,
            clips: clips.to_vec(),
            logical_edge: width.max(height),
            position: Position::default(),
            visible: false,
            nearby: None,
            decoded_size: size,
            wanted: false,
            resident: size.unwrap_or(0),
            pixels,
            revealed,
            loading: false,
            missing: false,
            retry_at: None,
        });
        node
    }

    pub(super) fn update_visibility(&mut self, ui: &mut Ui) {
        self.entries
            .retain(|entry| ui.root_of(entry.node).is_some());
        let screen = Area::new(Vec2::ZERO, ui.window_size()).bounds();
        let mut visible_ranges = HashMap::<NodeId, (usize, usize)>::new();
        let mut unplaced = Vec::new();
        for (index, entry) in self.entries.iter_mut().enumerate() {
            let mut bounds = screen;
            let mut offset = Vec2::ZERO;
            let mut scroll = None;
            for &clip in &entry.clips {
                let Some(frame) = ui.frame_mut(clip) else {
                    continue;
                };
                let g = frame.geometry;
                bounds = bounds.intersect(g.area().bounds());
                offset = offset + g.scroll;
                if g.scrollable || g.scrollable_x {
                    scroll = Some((clip, g.scrollable_x && !g.scrollable));
                }
            }
            entry.visible = false;
            entry.nearby = None;
            let Some(frame) = ui.frame_mut(entry.node) else {
                continue;
            };
            if !frame.visible || !overlaps(bounds, bounds) {
                continue;
            }
            let image = entry.position.project(frame.geometry.area(), offset);
            entry.visible = image.is_some_and(|area| overlaps(bounds, area.bounds()));
            if let Some((clip, horizontal)) = scroll {
                if entry.visible {
                    visible_ranges
                        .entry(clip)
                        .and_modify(|range| range.1 = index)
                        .or_insert((index, index));
                } else if let Some(area) = image {
                    entry.nearby = neighbor(bounds, area.bounds(), horizontal);
                } else {
                    unplaced.push((index, clip));
                }
            }
        }
        // A scroll layout can skip positioning children that have never been visible.
        // Within that viewport, use artwork insertion order until layout gives us geometry.
        for (index, clip) in unplaced {
            let Some(&(first, last)) = visible_ranges.get(&clip) else {
                continue;
            };
            let entry = &mut self.entries[index];
            entry.nearby = if index < first {
                Some((Side::Before, (first - index) as f32 * entry.logical_edge))
            } else if index > last {
                Some((Side::After, (index - last) as f32 * entry.logical_edge))
            } else {
                None
            };
        }
        self.plan(ui);
        self.start_loads(ui);
    }

    fn plan(&mut self, ui: &mut Ui) {
        let now = Instant::now();
        let scale = ui.scale_factor();
        let mut budget = PrefetchBudget::default();
        let mut neighbors = Vec::new();
        for (index, entry) in self.entries.iter_mut().enumerate() {
            entry.wanted = entry.visible;
            if entry.visible {
                budget.reserve_visible(entry.cost(scale));
            } else if let Some((side, distance)) = entry.nearby
                && entry.retry_at.is_none_or(|deadline| deadline <= now)
            {
                neighbors.push((index, side, distance));
            }
        }
        neighbors.sort_by(|a, b| a.2.total_cmp(&b.2));
        for (index, side, _) in neighbors {
            let entry = &mut self.entries[index];
            entry.wanted = budget.reserve(side, entry.cost(scale));
        }
        for entry in &mut self.entries {
            if !entry.wanted && entry.resident != 0 {
                ui.unload_texture(entry.node);
                entry.resident = 0;
                entry.pixels = None;
            }
        }
    }

    fn apply_completion(
        &mut self,
        ui: &mut Ui,
        settings: &SharedState<Settings>,
        completion: Completion,
    ) {
        self.in_flight[completion.1 as usize] -= 1;
        self.entries
            .retain(|entry| ui.root_of(entry.node).is_some());
        self.apply_pixels(ui, settings, completion);
        self.start_loads(ui);
    }

    fn apply_pixels(
        &mut self,
        ui: &mut Ui,
        settings: &SharedState<Settings>,
        (node, _, loaded): Completion,
    ) {
        let Some(index) = self.entries.iter().position(|entry| entry.node == node) else {
            return;
        };
        self.entries[index].loading = false;
        self.entries[index].missing = matches!(loaded, Loaded::Missing);
        let (rgba, width, height) = match loaded {
            Loaded::Pixels(pixels) => pixels,
            Loaded::Missing => return,
            Loaded::Failed => {
                self.entries[index].retry_at = Some(Instant::now() + RETRY_AFTER);
                self.plan(ui);
                return;
            }
        };
        let bytes = texture_cost(width, height);
        self.entries[index].decoded_size = Some(bytes);
        self.plan(ui);
        if !self.entries[index].wanted {
            return;
        }
        let resident: usize = self.entries.iter().map(|entry| entry.resident).sum();
        if resident + bytes > BUDGET {
            // A viewport can be larger than the budget. Don't evict visible images.
            self.entries[index].retry_at = Some(Instant::now() + RETRY_AFTER);
            return;
        }
        let pixels = (Arc::new(rgba), width, height);
        if show(ui, node, &pixels) {
            let entry = &mut self.entries[index];
            entry.resident = bytes;
            entry.pixels = Some(pixels);
            if entry.visible && !std::mem::replace(&mut entry.revealed, true) {
                motion::cover(ui, node, settings);
            }
        }
    }

    fn start_loads(&mut self, ui: &Ui) {
        let now = Instant::now();
        let mailbox = self.mailbox.as_ref().expect("installed artwork mailbox");
        let mut queue: Vec<_> = self
            .entries
            .iter_mut()
            .filter(|entry| {
                entry.wanted
                    && entry.resident == 0
                    && !entry.loading
                    && entry.retry_at.is_none_or(|at| at <= now)
            })
            .collect();
        queue.sort_by(|a, b| {
            let priority = |entry: &Entry| entry.nearby.map_or(0.0, |(_, distance)| distance + 1.0);
            priority(a).total_cmp(&priority(b))
        });
        for entry in queue {
            // Leave a slot free for a cover that comes on screen during prefetching.
            let limit = if entry.visible {
                JOB_LIMIT
            } else {
                JOB_LIMIT - 1
            };
            let lane = if entry.missing { Lane::Web } else { Lane::Disk };
            let in_flight = &mut self.in_flight[lane as usize];
            if *in_flight >= limit {
                continue;
            }
            entry.loading = true;
            *in_flight += 1;
            let (node, source, target) = (
                entry.node,
                entry.source.clone(),
                entry.target(ui.scale_factor()),
            );
            let mailbox = mailbox.clone();
            self.runtime.spawn(async move {
                let loaded = match (source, lane) {
                    (Source::File(path), _) => load_file(path, target).await.into(),
                    (Source::Web(url), Lane::Disk) => load_cached(url, target).await,
                    (Source::Web(url), Lane::Web) => download(url, target).await.into(),
                };
                let _ = mailbox.send((node, lane, loaded));
            });
        }
    }
}

impl Entry {
    fn target(&self, scale: f32) -> u32 {
        (self.logical_edge * scale)
            .ceil()
            .clamp(1.0, MAX_EDGE as f32) as u32
    }

    fn cost(&self, scale: f32) -> usize {
        // A decode cannot exceed the target in either dimension. Replace the
        // reservation with the actual padded size as soon as we have pixels.
        self.decoded_size.unwrap_or_else(|| {
            let target = self.target(scale);
            texture_cost(target, target)
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Before,
    After,
}

#[derive(Default)]
struct PrefetchBudget {
    total: usize,
    sides: [usize; 2],
}

impl PrefetchBudget {
    fn reserve_visible(&mut self, bytes: usize) {
        self.total += bytes;
    }

    fn reserve(&mut self, side: Side, bytes: usize) -> bool {
        let used = &mut self.sides[side as usize];
        if self.total + bytes > BUDGET || *used + bytes > SIDE_BUDGET {
            return false;
        }
        *used += bytes;
        self.total += bytes;
        true
    }
}

fn show(ui: &mut Ui, node: NodeId, (rgba, width, height): &SharedPixels) -> bool {
    let Some(mut frame) = ui.frame_mut(node) else {
        return false;
    };
    let shown = frame.load_texture(rgba.clone(), *width, *height);
    if shown && let Some(texture) = &mut frame.texture {
        texture.fit = Fit::Cover;
    }
    shown
}

fn texture_cost(width: u32, height: u32) -> usize {
    (width as usize + 2) * (height as usize + 2) * 4
}

fn neighbor(clip: Bounds, image: Bounds, horizontal: bool) -> Option<(Side, f32)> {
    let axes = |p: Vec2| {
        if horizontal {
            (p.x(), p.y())
        } else {
            (p.y(), p.x())
        }
    };
    let (start, cross_start) = axes(clip.start());
    let (end, cross_end) = axes(clip.end());
    let (image_start, image_cross_start) = axes(image.start());
    let (image_end, image_cross_end) = axes(image.end());
    if image_cross_end <= cross_start || image_cross_start >= cross_end {
        return None;
    }
    if image_end <= start {
        Some((Side::Before, start - image_end))
    } else if image_start >= end {
        Some((Side::After, image_start - end))
    } else {
        None
    }
}

fn overlaps(clip: Bounds, image: Bounds) -> bool {
    let intersection = clip.intersect(image);
    let size = intersection.end() - intersection.start();
    size.x() > 0.0 && size.y() > 0.0
}

async fn load_file(path: PathBuf, target: u32) -> Option<Pixels> {
    let _slot = DECODES.acquire().await.ok()?;
    tokio::task::spawn_blocking(move || decode(read_file(&path, MAX_FILE_BYTES).ok()??, target))
        .await
        .ok()?
}

/// An expired copy is enough for browsing.
async fn load_cached(url: String, target: u32) -> Loaded {
    match IMAGE_CACHE.cached_with_timestamp(&url).await {
        Ok(Some((bytes, _))) => decode_poster(url, bytes, target).await.into(),
        _ => Loaded::Missing,
    }
}

async fn download(url: String, target: u32) -> Option<Pixels> {
    let bytes = tokio::time::timeout(Duration::from_secs(20), IMAGE_CACHE.load(&url))
        .await
        .ok()?
        .ok()?;
    decode_poster(url, bytes, target).await
}

async fn decode_poster(url: String, bytes: Vec<u8>, target: u32) -> Option<Pixels> {
    let _slot = DECODES.acquire().await.ok()?;
    tokio::task::spawn_blocking(move || {
        let pixels = decode(bytes, target)?;
        artwork_accent::record(url, &pixels.0);
        Some(pixels)
    })
    .await
    .ok()?
}

/// Reads a regular file of at most `limit` bytes. `None` stands for a file that does not exist.
pub(super) fn read_file(path: &Path, limit: usize) -> Result<Option<Vec<u8>>, String> {
    let file = match open_regular_import(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > limit {
        return Err(tr("manual_file_too_large").into());
    }
    Ok(Some(bytes))
}

/// Whether the image can be shown.
pub(super) fn is_readable(bytes: &[u8]) -> bool {
    decode(bytes.to_vec(), 1).is_some()
}

fn decode(bytes: Vec<u8>, target: u32) -> Option<Pixels> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    let image = if image.width().max(image.height()) > target {
        shrink(&image, target)?
    } else {
        image
    }
    .into_rgba8();
    let (width, height) = image.dimensions();
    Some((image.into_raw(), width, height))
}

/// Fits the image in a square of `target` pixels.
fn shrink(image: &DynamicImage, target: u32) -> Option<DynamicImage> {
    let scale = f64::from(target) / f64::from(image.width().max(image.height()));
    let edge = |length: u32| ((f64::from(length) * scale).round() as u32).max(1);
    let mut small = DynamicImage::new(edge(image.width()), edge(image.height()), image.color());
    let filter = ResizeAlg::Convolution(FilterType::CatmullRom);
    Resizer::new()
        .resize(image, &mut small, &ResizeOptions::new().resize_alg(filter))
        .ok()?;
    Some(small)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolling_past_a_culled_node_does_not_reuse_its_old_screen_position() {
        let mut position = Position::default();
        let image = Area::new(Vec2::new(200.0, 300.0), Vec2::new(100.0, 150.0));
        assert_eq!(position.project(image, Vec2::ZERO), Some(image));
        let offset = Vec2::new(0.0, 400.0);
        assert_eq!(
            position.project(image, offset),
            Some(image.translate(-offset))
        );
        assert_eq!(position.project(image, Vec2::ZERO), Some(image));
    }

    #[test]
    fn fresh_geometry_already_includes_the_current_scroll() {
        let mut position = Position::default();
        let image = Area::new(Vec2::new(200.0, 300.0), Vec2::new(100.0, 150.0));
        assert_eq!(position.project(image, Vec2::ZERO), Some(image));
        let scroll = Vec2::new(0.0, 100.0);
        let laid_out = image.translate(-scroll);
        assert_eq!(position.project(laid_out, scroll), Some(laid_out));
        let culled_scroll = Vec2::new(0.0, 500.0);
        assert_eq!(
            position.project(laid_out, culled_scroll),
            Some(image.translate(-culled_scroll))
        );
    }

    #[test]
    fn prefetch_shares_the_cache_with_visible_artwork_and_caps_each_side() {
        let mut budget = PrefetchBudget::default();
        budget.reserve_visible(8 * 1024 * 1024);
        assert!(budget.reserve(Side::Before, SIDE_BUDGET));
        assert!(!budget.reserve(Side::Before, 1));
        assert!(budget.reserve(Side::After, SIDE_BUDGET - 8 * 1024 * 1024));
        assert!(!budget.reserve(Side::After, 1));
    }

    #[test]
    fn prefetch_uses_the_scroll_axis_and_rejects_other_lanes() {
        let viewport = Bounds::new(Vec2::new(0.0, 0.0), Vec2::new(100.0, 100.0));
        let below = Bounds::new(Vec2::new(0.0, 120.0), Vec2::new(50.0, 160.0));
        let left = Bounds::new(Vec2::new(-85.0, 20.0), Vec2::new(-5.0, 80.0));
        assert_eq!(neighbor(viewport, below, false), Some((Side::After, 20.0)));
        assert_eq!(neighbor(viewport, left, true), Some((Side::Before, 5.0)));
        assert_eq!(neighbor(viewport, below, true), None);
        assert_eq!(neighbor(viewport, left, false), None);
    }

    #[test]
    fn visible_artwork_must_intersect_the_clip() {
        let clip = Bounds::new(Vec2::new(160.0, 100.0), Vec2::new(700.0, 580.0));
        let card = |x, y| Area::new(Vec2::new(x, y), Vec2::new(100.0, 150.0)).bounds();
        assert!(!overlaps(clip, card(60.0, 100.0)));
        assert!(!overlaps(clip, card(220.0, 580.0)));
        assert!(overlaps(clip, card(159.0, 579.0)));
    }
}
