//! Requests that take several steps and show what they have before the last one.

use std::future::Future;

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use yoru::{NodeId, Ui};

use super::{Context, i18n::tr};

pub(super) enum Update<T> {
    /// Everything there is so far.
    Preview(T),
    Finished(Result<T, String>),
}

/// Where a request reports what it has so far.
pub(super) struct Parts<T>(UnboundedSender<Update<T>>);

impl<T> Parts<T> {
    pub(super) fn show(&self, so_far: T) {
        // The page may be gone. The request still fills the cache.
        let _ = self.0.send(Update::Preview(so_far));
    }
}

/// Calls `apply` for each part in order, then once with the result, while `scope` exists.
pub(super) fn load<T, F>(
    ui: &mut Ui,
    cx: &Context,
    scope: NodeId,
    work: impl FnOnce(Parts<T>) -> F,
    apply: impl FnMut(&mut Ui, Update<T>) + 'static,
) where
    T: Send + 'static,
    F: Future<Output = Result<T, String>> + Send + 'static,
{
    let (send, updates) = unbounded_channel();
    let work = work(Parts(send.clone()));
    cx.runtime.spawn(async move {
        let _ = send.send(Update::Finished(work.await));
    });
    next(ui, cx, scope, updates, apply);
}

fn next<T: Send + 'static>(
    ui: &mut Ui,
    cx: &Context,
    scope: NodeId,
    mut updates: UnboundedReceiver<Update<T>>,
    mut apply: impl FnMut(&mut Ui, Update<T>) + 'static,
) {
    let context = cx.clone();
    cx.task(
        ui,
        scope,
        async move { (updates.recv().await, updates) },
        move |ui, (update, updates)| {
            let update =
                update.unwrap_or_else(|| Update::Finished(Err(tr("anilist_load_failed").into())));
            let finished = matches!(update, Update::Finished(_));
            apply(ui, update);
            if !finished {
                next(ui, &context, scope, updates, apply);
            }
        },
    );
}
