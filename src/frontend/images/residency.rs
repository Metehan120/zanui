use std::time::Duration;

use eframe::egui::{self, Vec2};
use zanui::backend::cache::{ImageType, storage::CACHE_TTL};

use super::super::request_timeout;
use super::{Entry, Images, STALE_RETRY_DELAY, artwork_url};

pub(super) const ERROR_NOTICE_INTERVAL: Duration = Duration::from_secs(60);
const TEXTURE_BUDGET: usize = 96 * 1024 * 1024;
const COMPLETIONS_PER_POLL: usize = 16;
const UPLOADS_PER_POLL: usize = 2;
const UPLOAD_BYTES_PER_POLL: usize = 1024 * 1024;

impl Images {
    /// Forget only this artwork, retaining handles already used by a paint frame.
    pub fn invalidate(&mut self, source: &ImageType) {
        let Some(url) = artwork_url(source) else {
            return;
        };
        if let Some(task) = self.tasks.remove(url) {
            task.abort();
        }
        if let Some(entry) = self.entries.remove(url)
            && let (Some(frame), Some(texture)) = (entry.last_visible, entry.texture)
        {
            self.retired.push((frame, texture));
        }
    }

    /// Drain a coalesced notice for artwork that could not be displayed.
    pub(in crate::frontend) fn take_error_notice(&mut self) -> Option<(&'static str, String)> {
        if !std::mem::take(&mut self.error_notice_pending) {
            return None;
        }
        Some((
            "Artwork failed to load",
            "Some artwork could not be loaded. Please try again later.".into(),
        ))
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        let frame = ctx.cumulative_frame_nr();
        self.retired.retain(|(used, _)| *used >= frame);
        let mut uploads = 0;
        let mut upload_bytes = 0;
        for _ in 0..COMPLETIONS_PER_POLL {
            let Ok(image) = self.receiver.try_recv() else {
                return;
            };
            let Some(entry) = self.entries.get_mut(&image.key) else {
                continue;
            };
            if entry.request_id != image.request_id {
                continue;
            }
            if image.finished {
                self.tasks.remove(&image.key);
            }
            entry.loading = !image.finished;
            match image.result {
                Ok((pixels, refresh_at)) => {
                    entry.refresh_at = Some(refresh_at);
                    let Some(pixels) = pixels else {
                        continue;
                    };
                    uploads += 1;
                    upload_bytes += pixels.pixels().len() * size_of::<egui::Color32>();
                    let texture =
                        ctx.load_texture(&image.key, pixels, egui::TextureOptions::LINEAR);
                    if entry.texture.is_none() {
                        entry.fade_started = Some(ctx.input(|input| input.time));
                    }
                    if let Some(old) = entry.texture.replace(texture)
                        && entry.last_visible == Some(frame)
                    {
                        self.retired.push((frame, old));
                    }
                    entry.attempted_target = image.target;
                    entry.source_edge = image.source_edge;
                    entry.unpainted_upload = true;
                    entry.error = None;
                    // Yield after registering a large image; never strand one that exceeds the budget.
                    if uploads >= UPLOADS_PER_POLL || upload_bytes >= UPLOAD_BYTES_PER_POLL {
                        break;
                    }
                }
                // Preserve an existing texture when revalidation fails.
                Err(error) => {
                    // Timeouts are reported by TimeoutNotice; failed refreshes retain artwork.
                    if image.finished
                        && entry.texture.is_none()
                        && entry.error.is_none()
                        && error != request_timeout::TIMEOUT_MESSAGE
                        && self.last_error_notice.is_none_or(|last| {
                            image.completed_at.saturating_duration_since(last)
                                >= ERROR_NOTICE_INTERVAL
                        })
                    {
                        self.error_notice_pending = true;
                        self.last_error_notice = Some(image.completed_at);
                    }
                    entry.error = Some(error);
                    entry.refresh_at = Some(
                        image.completed_at
                            + if entry.texture.is_some() {
                                STALE_RETRY_DELAY
                            } else {
                                CACHE_TTL
                            },
                    );
                }
            }
        }
        // Queued completions have already signaled a repaint, so wake again for the remainder.
        if !self.receiver.is_empty() {
            ctx.request_repaint();
        }
    }

    pub(in crate::frontend) fn texture_size(&self, source: &ImageType) -> Option<Vec2> {
        let texture = self.entries.get(artwork_url(source)?)?.texture.as_ref()?;
        Some(texture.resolution_vec2())
    }

    /// Call once at the end of drawing, after all image widgets. Entries painted
    /// in this egui frame are pinned: if their RGBA estimates exceed 96 MiB,
    /// residency may exceed the budget until the visible working set shrinks.
    /// Retired handles (clear/replacement after painting) survive until the next
    /// frame as well. The budget excludes those transient handles and GPU overhead.
    pub fn finish_frame(&mut self, ctx: &egui::Context) {
        let frame = ctx.cumulative_frame_nr();
        self.retired.retain(|(used, _)| *used >= frame);
        // Unseen completions must not acquire permanent residency even when the
        // cache is below budget. Cancel obsolete work, but leave disk bytes alone.
        let mut obsolete = Vec::new();
        let mut bytes = 0;
        for (key, entry) in &self.entries {
            if entry.last_visible != Some(frame)
                && (entry.loading || entry.unpainted_upload || entry.texture.is_none())
            {
                obsolete.push(key.clone());
            } else {
                bytes += entry.bytes();
            }
        }
        for key in obsolete {
            self.evict(&key);
        }
        if bytes <= TEXTURE_BUDGET {
            return;
        }
        let mut candidates: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.last_visible != Some(frame))
            .map(|(key, entry)| (entry.visible_order, key.clone(), entry.bytes()))
            .collect();
        candidates.sort_unstable_by_key(|(order, _, _)| *order);
        for (_, key, cost) in candidates {
            if bytes <= TEXTURE_BUDGET {
                break;
            }
            self.evict(&key);
            bytes -= cost;
        }
    }

    fn evict(&mut self, key: &str) {
        if let Some(task) = self.tasks.remove(key) {
            task.abort();
        }
        self.entries.remove(key);
    }
}

impl Entry {
    fn bytes(&self) -> usize {
        self.texture.as_ref().map_or(0, |texture| {
            let [width, height] = texture.resolution();
            width * height * 4
        })
    }
}
