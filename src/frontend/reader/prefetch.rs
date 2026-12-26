use std::ops::Range;

use eframe::egui;
use tokio::task::JoinHandle;

use super::Reader;
use crate::frontend::i18n::tr;

const AHEAD: usize = 3;

fn preference_id() -> egui::Id {
    egui::Id::unique("online-reader-download-ahead")
}

fn download_ahead_enabled(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp::<bool>(preference_id()))
        .unwrap_or(true)
}

pub(in crate::frontend) fn download_ahead_toggle(ui: &mut egui::Ui) {
    let mut enabled = download_ahead_enabled(ui.ctx());
    if ui
        .checkbox(&mut enabled, tr!(online_reader_download_ahead))
        .on_hover_text(tr!(online_reader_download_ahead_hint))
        .changed()
    {
        ui.ctx()
            .data_mut(|data| data.insert_temp(preference_id(), enabled));
    }
}

fn upcoming(page: usize, count: usize) -> Range<usize> {
    page.saturating_add(1).min(count)..page.saturating_add(1 + AHEAD).min(count)
}

#[derive(Default)]
pub(super) struct Prefetch {
    scheduled_from: Option<usize>,
    task: Option<JoinHandle<()>>,
}

impl Prefetch {
    pub(super) fn reset(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.scheduled_from = None;
    }
}

impl Drop for Prefetch {
    fn drop(&mut self) {
        self.reset();
    }
}

impl Reader {
    pub(super) fn schedule_prefetch(&mut self, ctx: &egui::Context) {
        let enabled = download_ahead_enabled(ctx);
        let Some((chapter, runtime)) = self
            .remote_chapter
            .as_ref()
            .zip(self.picker_runtime.as_ref())
        else {
            return;
        };
        if !enabled || !self.visible || self.online.as_ref().is_some_and(|online| online.busy()) {
            self.prefetch.reset();
            return;
        }
        if let Some(task) = self.prefetch.task.as_ref() {
            let from = self
                .prefetch
                .scheduled_from
                .expect("active prefetch has a starting page");
            if self.page < from || self.page > from + AHEAD {
                self.prefetch.reset();
            } else if task.is_finished() {
                self.prefetch.task = None;
            } else {
                // Let an in-flight fetch finish when the reader steps onto its page.
                return;
            }
        }

        let ready = if self.webtoon {
            self.web_cache.contains_key(&self.page)
        } else {
            self.texture.is_some()
        };
        if !ready || self.prefetch.scheduled_from == Some(self.page) {
            return;
        }
        let targets: Vec<_> = upcoming(self.page, chapter.pages.len())
            .filter(|page| !self.web_cache.contains_key(page) && !self.web_failed.contains(page))
            .collect();
        if targets.is_empty() {
            return;
        }
        self.prefetch.scheduled_from = Some(self.page);
        let pages = chapter.pages.clone();
        let ctx = ctx.clone();
        self.prefetch.task = Some(runtime.spawn(async move {
            for page in targets {
                // Keep background failures out of reader UI. A foreground request can retry.
                if pages.fetch(page).await.is_err() {
                    break;
                }
            }
            ctx.request_repaint();
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_ahead_defaults_on_and_respects_session_opt_out() {
        let ctx = egui::Context::default();
        assert!(download_ahead_enabled(&ctx));
        ctx.data_mut(|data| data.insert_temp(preference_id(), false));
        assert!(!download_ahead_enabled(&ctx));
    }

    #[test]
    fn prefetch_looks_forward_and_stops_at_the_end_of_the_chapter() {
        assert_eq!(upcoming(0, 12), 1..4);
        assert_eq!(upcoming(9, 12), 10..12);
        assert!(upcoming(11, 12).is_empty());
    }

    #[tokio::test]
    async fn resetting_prefetch_cancels_the_worker() {
        let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
        let mut state = Prefetch {
            task: Some(tokio::spawn(async move {
                let _tx = tx;
                std::future::pending::<()>().await;
            })),
            scheduled_from: Some(5),
        };
        state.reset();
        assert!(state.scheduled_from.is_none());
        assert!((&mut rx).await.is_err());
    }
}
