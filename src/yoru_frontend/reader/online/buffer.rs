use std::{ops::Range, sync::Arc};

use tokio::{runtime::Handle, sync::oneshot, task::JoinHandle};
use yoru::Waker;
use zanui::backend::manga_pages::RemoteChapter;

const AHEAD: usize = 3;

fn upcoming(page: usize, count: usize) -> Range<usize> {
    page.saturating_add(1).min(count)..page.saturating_add(1 + AHEAD).min(count)
}

#[derive(Default)]
pub(in crate::yoru_frontend::reader) struct Buffer {
    scheduled_from: Option<usize>,
    task: Option<(JoinHandle<()>, oneshot::Receiver<()>)>,
}

impl Buffer {
    pub(in crate::yoru_frontend::reader) fn reset(&mut self) {
        if let Some((task, _)) = self.task.take() {
            task.abort();
        }
        self.scheduled_from = None;
    }

    pub(in crate::yoru_frontend::reader) fn schedule(
        &mut self,
        runtime: &Handle,
        waker: &Waker,
        chapter: &Arc<RemoteChapter>,
        page: usize,
        ready: bool,
        needs_download: impl Fn(usize) -> bool,
    ) {
        if !super::provider_preferences::download_ahead() {
            self.reset();
            return;
        }
        if let Some(from) = self.scheduled_from {
            if page < from || page > from + AHEAD {
                self.reset();
            } else if from == page
                || self
                    .task
                    .as_ref()
                    .is_some_and(|(task, done)| done.is_empty() && !task.is_finished())
            {
                // A foreground read can join the existing fetch of the same page.
                return;
            }
        }
        if !ready {
            return;
        }
        let targets: Vec<_> = upcoming(page, chapter.len())
            .filter(|&p| needs_download(p))
            .collect();
        if targets.is_empty() {
            return;
        }
        self.scheduled_from = Some(page);
        let chapter = Arc::clone(chapter);
        let waker = waker.clone();
        let (send, done) = oneshot::channel();
        let task = runtime.spawn(async move {
            for target in targets {
                // Let a foreground request retry any background failures.
                if chapter.fetch(target).await.is_err() {
                    break;
                }
            }
            let _ = send.send(());
            waker.request_redraw();
        });
        self.task = Some((task, done));
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_targets_only_the_next_three_pages_of_the_chapter() {
        assert_eq!(upcoming(0, 12), 1..4);
        assert_eq!(upcoming(9, 12), 10..12);
        assert!(upcoming(11, 12).is_empty());
    }

    #[tokio::test]
    async fn resetting_the_buffer_aborts_its_worker() {
        let (send, recv) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let _send = send;
            std::future::pending::<()>().await;
        });
        let (_completion, done) = oneshot::channel();
        let mut buffer = Buffer {
            scheduled_from: Some(0),
            task: Some((task, done)),
        };
        buffer.reset();
        assert!(buffer.scheduled_from.is_none());
        assert!(buffer.task.is_none());
        assert!(recv.await.is_err());
    }
}
