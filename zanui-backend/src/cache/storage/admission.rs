//! Atomic operation admission; blocking waits are limited to recovery.

use std::{
    io,
    sync::{
        Condvar, Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
    },
};

const RECOVERING: usize = 1 << (usize::BITS - 1);
const COUNT: usize = RECOVERING - 1;

#[derive(Default)]
pub(super) struct Admission {
    state: AtomicUsize,
    wait: Mutex<()>,
    changed: Condvar,
}

impl Admission {
    pub(super) fn enter(&self) -> io::Result<Operation<'_>> {
        let mut state = self.state.load(Ordering::Relaxed);
        loop {
            if state & RECOVERING != 0 {
                let mut wait = self
                    .wait
                    .lock()
                    .map_err(|_| io::Error::other("cache recovery wait poisoned"))?;
                while self.state.load(Ordering::Acquire) & RECOVERING != 0 {
                    wait = self.wait_for_change(wait)?;
                }
                state = self.state.load(Ordering::Relaxed);
                continue;
            }
            if state & COUNT == COUNT {
                return Err(io::Error::other("too many active cache operations"));
            }
            match self.state.compare_exchange_weak(
                state,
                state + 1,
                Ordering::Acquire,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Ok(Operation(self)),
                Err(current) => state = current,
            }
        }
    }

    /// The caller must serialize recovery owners before closing admission.
    pub(super) fn close(&self) -> io::Result<Recovery<'_>> {
        let previous = self.state.fetch_or(RECOVERING, Ordering::AcqRel);
        let recovery = Recovery(self);
        debug_assert_eq!(previous & RECOVERING, 0);
        if self.state.load(Ordering::Acquire) & COUNT != 0 {
            let mut wait = self
                .wait
                .lock()
                .map_err(|_| io::Error::other("cache recovery wait poisoned"))?;
            while self.state.load(Ordering::Acquire) & COUNT != 0 {
                wait = self.wait_for_change(wait)?;
            }
        }
        Ok(recovery)
    }

    fn wait_for_change<'a>(&self, wait: MutexGuard<'a, ()>) -> io::Result<MutexGuard<'a, ()>> {
        let result = self.changed.wait(wait);
        result.map_err(|_| io::Error::other("cache recovery wait poisoned"))
    }
}

pub(super) struct Operation<'a>(&'a Admission);

impl Drop for Operation<'_> {
    fn drop(&mut self) {
        let previous = self.0.state.fetch_sub(1, Ordering::Release);
        if previous == RECOVERING | 1 {
            let _wait = self
                .0
                .wait
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            // Both blocked operations and the recovery owner may be waiting.
            self.0.changed.notify_all();
        }
    }
}

pub(super) struct Recovery<'a>(&'a Admission);

impl Drop for Recovery<'_> {
    fn drop(&mut self) {
        let _wait = self
            .0
            .wait
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        self.0.state.fetch_and(COUNT, Ordering::Release);
        self.0.changed.notify_all();
    }
}
