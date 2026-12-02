use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::LazyLock,
    thread,
};

use tokio::sync::oneshot;
use zanui::rayon::{ThreadPool, ThreadPoolBuildError, ThreadPoolBuilder};

const DECODER_STOPPED: &str = "Image decoder stopped unexpectedly";

pub(super) static CAPACITY: LazyLock<usize> =
    LazyLock::new(|| (thread::available_parallelism().map_or(8, |n| n.get()) / 2).max(1));

static POOL: LazyLock<Result<ThreadPool, ThreadPoolBuildError>> = LazyLock::new(|| {
    ThreadPoolBuilder::new()
        .num_threads(*CAPACITY)
        .thread_name(|index| format!("zanui-decode-{index}"))
        .build()
});

fn pool() -> Result<&'static ThreadPool, String> {
    POOL.as_ref()
        .map_err(|error| format!("Could not start image decode workers: {error}"))
}

fn execute<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work)).map_err(|_| DECODER_STOPPED)?
}

pub(super) async fn run<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (sender, receiver) = oneshot::channel();
    pool()?.spawn_fifo(move || {
        if !sender.is_closed() {
            let _ = sender.send(execute(work));
        }
    });
    receiver.await.map_err(|_| DECODER_STOPPED.to_owned())?
}

pub(super) fn submit<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
    complete: impl FnOnce(Result<T, String>) + Send + 'static,
) {
    match pool() {
        Ok(pool) => pool.spawn_fifo(move || complete(execute(work))),
        Err(error) => complete(Err(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn decodes_on_the_shared_rayon_pool() {
        let name = run(|| Ok(thread::current().name().unwrap_or_default().to_owned()))
            .await
            .unwrap();
        assert!(name.starts_with("zanui-decode-"));
    }
}
