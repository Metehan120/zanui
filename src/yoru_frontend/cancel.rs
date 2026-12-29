//! Lets the Refresh button stop what it is waiting for.

use std::{
    future::{Future, poll_fn},
    pin::pin,
    sync::LazyLock,
    task::Poll,
};

use tokio::sync::watch;

use super::i18n::tr;

/// What the pages load from AniList.
pub(super) static PAGE: Cancel = Cancel::new();
/// The sync or pull that is running, whoever started it.
pub(super) static SYNC: Cancel = Cancel::new();

pub(super) struct Cancel(LazyLock<watch::Sender<()>>);

impl Cancel {
    const fn new() -> Self {
        Self(LazyLock::new(|| watch::Sender::new(())))
    }

    /// Stops everything that listens by now. What starts later is not affected.
    pub(super) fn stop(&self) {
        self.0.send_replace(());
    }

    pub(super) fn listen(&self) -> Listener {
        Listener(self.0.subscribe())
    }
}

pub(super) struct Listener(watch::Receiver<()>);

impl Listener {
    /// Does the work, or drops it halfway if it is cancelled.
    pub(super) async fn guard<T>(
        &mut self,
        work: impl Future<Output = Result<T, String>>,
    ) -> Result<T, String> {
        let mut work = pin!(work);
        let mut stopped = pin!(self.0.changed());
        poll_fn(|cx| {
            if stopped.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Err(error()));
            }
            work.as_mut().poll(cx)
        })
        .await
    }

    /// For the last moment before something that must not stop halfway.
    pub(super) fn check(&self) -> Result<(), String> {
        match self.0.has_changed() {
            Ok(false) => Ok(()),
            _ => Err(error()),
        }
    }
}

fn error() -> String {
    tr("cancelled").into()
}

/// Whether this error is only there because someone cancelled.
pub(super) fn is(error: &str) -> bool {
    error == tr("cancelled")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stops_only_what_was_already_listening() {
        let cancel = Cancel::new();
        let mut before = cancel.listen();
        assert_eq!(before.guard(async { Ok(1) }).await, Ok(1));
        cancel.stop();
        let mut after = cancel.listen();
        assert!(before.check().is_err());
        let stopped = before.guard(std::future::pending::<Result<(), _>>()).await;
        assert!(is(&stopped.unwrap_err()));
        assert!(after.check().is_ok());
        assert_eq!(after.guard(async { Ok(2) }).await, Ok(2));
    }
}
