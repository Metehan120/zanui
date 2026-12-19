use std::{
    io::Cursor,
    sync::Arc,
    time::{Duration, Instant},
};

use image::{ImageReader, Limits};
use tokio::runtime::Runtime;
use yoru::{
    Mailbox, NodeId, Ui,
    raw_elements::frame::Frame,
    states::SharedState,
    utils::{Area, Bounds, Fit, Size, Vec2},
};
use zanui::backend::{cache::image::IMAGE_CACHE, settings::Settings};

use super::{motion, theme};

// Artwork residency budget, separate from Yoru's shared, growing GPU atlas.
const BUDGET: usize = 96 * 1024 * 1024;
const JOB_LIMIT: usize = 4;
const MAX_EDGE: u32 = 1024;
const RETRY_AFTER: Duration = Duration::from_secs(60);

struct Entry {
    node: NodeId,
    url: String,
    clips: Vec<NodeId>,
    logical_edge: f32,
    position: Position,
    visible: bool,
    last_seen: u64,
    resident: usize,
    revealed: bool,
    loading: bool,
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
type Completion = (NodeId, Option<Pixels>);

pub(super) struct Artwork {
    runtime: Arc<Runtime>,
    mailbox: Option<Mailbox<Completion>>,
    entries: Vec<Entry>,
    clock: u64,
    in_flight: usize,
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
            clock: 0,
            in_flight: 0,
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
        let node =
            ui.frame(Frame::new(Size::Px(width), Size::Px(height), theme::surface()).radius(7));
        if url.is_empty() {
            return node;
        }
        self.entries.push(Entry {
            node,
            url: url.into(),
            clips: clips.to_vec(),
            logical_edge: width.max(height),
            position: Position::default(),
            visible: false,
            last_seen: 0,
            resident: 0,
            revealed: false,
            loading: false,
            retry_at: None,
        });
        node
    }

    pub(super) fn update_visibility(&mut self, ui: &mut Ui) {
        self.clock += 1;
        self.entries
            .retain(|entry| ui.root_of(entry.node).is_some());
        let screen = Area::new(Vec2::ZERO, ui.window_size()).bounds();
        for entry in &mut self.entries {
            let mut bounds = screen;
            let mut offset = Vec2::ZERO;
            for &clip in &entry.clips {
                let Some(frame) = ui.frame_mut(clip) else {
                    continue;
                };
                bounds = bounds.intersect(frame.geometry.area().bounds());
                offset = offset + frame.geometry.scroll;
            }
            entry.visible = ui.frame_mut(entry.node).is_some_and(|frame| {
                entry
                    .position
                    .project(frame.geometry.area(), offset)
                    .is_some_and(|image| overlaps(bounds, image.bounds()))
            });
            if entry.visible {
                entry.last_seen = self.clock;
            }
        }
        self.start_loads(ui);
    }

    fn apply_completion(
        &mut self,
        ui: &mut Ui,
        settings: &SharedState<Settings>,
        completion: Completion,
    ) {
        self.in_flight -= 1;
        self.entries
            .retain(|entry| ui.root_of(entry.node).is_some());
        self.apply_pixels(ui, settings, completion);
        self.start_loads(ui);
    }

    fn apply_pixels(
        &mut self,
        ui: &mut Ui,
        settings: &SharedState<Settings>,
        (node, result): Completion,
    ) {
        let mut resident: usize = self.entries.iter().map(|entry| entry.resident).sum();
        let Some(index) = self.entries.iter().position(|entry| entry.node == node) else {
            return;
        };
        self.entries[index].loading = false;
        let Some((rgba, width, height)) = result else {
            self.entries[index].retry_at = Some(Instant::now() + RETRY_AFTER);
            return;
        };
        if !self.entries[index].visible {
            return;
        }
        // The atlas allocator reserves a one-pixel border on each side.
        let bytes = (width as usize + 2) * (height as usize + 2) * 4;
        while resident + bytes > BUDGET {
            let Some(old) = self
                .entries
                .iter_mut()
                .filter(|entry| entry.resident > 0 && !entry.visible)
                .min_by_key(|entry| entry.last_seen)
            else {
                break;
            };
            ui.unload_texture(old.node);
            resident -= std::mem::take(&mut old.resident);
        }
        // Protect visible textures from eviction ping-pong on an oversized viewport.
        if resident + bytes > BUDGET {
            self.entries[index].retry_at = Some(Instant::now() + RETRY_AFTER);
            return;
        }
        if ui.load_texture(node, rgba, width, height) {
            if let Some(mut frame) = ui.frame_mut(node)
                && let Some(texture) = &mut frame.texture
            {
                texture.fit = Fit::Cover;
            }
            let entry = &mut self.entries[index];
            entry.resident = bytes;
            if !std::mem::replace(&mut entry.revealed, true) {
                motion::cover(ui, node, settings);
            }
        }
    }

    fn start_loads(&mut self, ui: &Ui) {
        let now = Instant::now();
        let mailbox = self.mailbox.as_ref().expect("installed artwork mailbox");
        for entry in self
            .entries
            .iter_mut()
            .filter(|entry| {
                entry.visible
                    && entry.resident == 0
                    && !entry.loading
                    && entry.retry_at.is_none_or(|at| at <= now)
            })
            .take(JOB_LIMIT.saturating_sub(self.in_flight))
        {
            entry.loading = true;
            self.in_flight += 1;
            let (node, url, target) = (
                entry.node,
                entry.url.clone(),
                (entry.logical_edge * ui.scale_factor())
                    .ceil()
                    .clamp(1.0, MAX_EDGE as f32) as u32,
            );
            let mailbox = mailbox.clone();
            self.runtime.spawn(async move {
                let result = load(url, target).await;
                let _ = mailbox.send((node, result));
            });
        }
    }
}

fn overlaps(clip: Bounds, image: Bounds) -> bool {
    let intersection = clip.intersect(image);
    let size = intersection.end() - intersection.start();
    size.x() > 0.0 && size.y() > 0.0
}

async fn load(url: String, target: u32) -> Option<Pixels> {
    let bytes = tokio::time::timeout(Duration::from_secs(20), async {
        // Both frontends use the same disk cache; an expired but usable local
        // copy is enough for browsing. Only download on a cache miss.
        match IMAGE_CACHE.cached_with_timestamp(&url).await {
            Ok(Some((bytes, _))) => Some(bytes),
            _ => IMAGE_CACHE.load(&url).await.ok(),
        }
    })
    .await
    .ok()??;
    tokio::task::spawn_blocking(move || decode(bytes, target))
        .await
        .ok()?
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
        image.thumbnail(target, target)
    } else {
        image
    }
    .into_rgba8();
    let (width, height) = image.dimensions();
    Some((image.into_raw(), width, height))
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
    fn only_intersecting_artwork_is_eligible() {
        let clip = Bounds::new(Vec2::new(160.0, 100.0), Vec2::new(700.0, 580.0));
        let card = |x, y| Area::new(Vec2::new(x, y), Vec2::new(100.0, 150.0)).bounds();
        assert!(!overlaps(clip, card(60.0, 100.0)));
        assert!(!overlaps(clip, card(220.0, 580.0)));
        assert!(overlaps(clip, card(159.0, 579.0)));
    }
}
