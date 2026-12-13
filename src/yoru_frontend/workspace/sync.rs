//! App-lifetime scheduling for the same operation used by Account's Sync and Pull.

use super::{Context, LIBRARY_IO, account, completed};
use std::{
    sync::{LazyLock, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tokio::{runtime::Handle, sync::Notify, time};
use zanui::backend::{
    library::LibraryStore,
    settings::{PeriodicAction, Settings},
};

const EDIT_DEBOUNCE: Duration = Duration::from_secs(3);
const SYNC_COOLDOWN: Duration = Duration::from_secs(3);
const PERIODIC_INTERVAL: Duration = Duration::from_secs(450);

static SCHEDULE: LazyLock<Mutex<Schedule>> = LazyLock::new(Default::default);
static WAKE: Notify = Notify::const_new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Due {
    Initial,
    Periodic(PeriodicAction),
    Edit,
}

#[derive(Default)]
struct Schedule {
    started: bool,
    owner: Option<u32>,
    after_edits: bool,
    periodic: PeriodicAction,
    initial_due: Option<Instant>,
    edit_due: Option<Instant>,
    periodic_due: Option<Instant>,
    not_before: Option<Instant>,
    result: Option<String>,
}

impl Schedule {
    fn configure(&mut self, after_edits: bool, periodic: PeriodicAction, now: Instant) {
        self.after_edits = after_edits;
        if !after_edits {
            self.edit_due = None;
        }
        if self.periodic != periodic {
            self.periodic = periodic;
            self.reset_periodic(now);
        }
    }

    fn edit(&mut self, now: Instant) {
        if self.after_edits {
            self.edit_due = Some(now + EDIT_DEBOUNCE);
        }
    }

    fn reset_periodic(&mut self, now: Instant) {
        self.periodic_due = (self.owner.is_some() && self.periodic != PeriodicAction::Nothing)
            .then_some(now + PERIODIC_INTERVAL);
    }

    fn connect(&mut self, owner: Option<u32>, initial: bool, now: Instant) {
        self.owner = owner;
        self.initial_due = (initial && owner.is_some()).then_some(now);
        self.edit_due = None;
        self.not_before = None;
        self.result = None;
        self.reset_periodic(now);
    }

    fn next(&self) -> Option<Instant> {
        self.owner?;
        let due = [self.initial_due, self.periodic_due, self.edit_due]
            .into_iter()
            .flatten()
            .min()?;
        Some(self.not_before.map_or(due, |cooldown| due.max(cooldown)))
    }

    fn take(&mut self, now: Instant) -> Option<(u32, Due)> {
        let owner = self.owner?;
        if self.next()? > now {
            return None;
        }
        let (deadline, due) = if self.initial_due.is_some_and(|at| at <= now) {
            (&mut self.initial_due, Due::Initial)
        } else if self.periodic_due.is_some_and(|at| at <= now) {
            (&mut self.periodic_due, Due::Periodic(self.periodic))
        } else {
            (&mut self.edit_due, Due::Edit)
        };
        *deadline = None;
        Some((owner, due))
    }

    fn finished(&mut self, now: Instant) {
        self.not_before = Some(now + SYNC_COOLDOWN);
        self.reset_periodic(now);
    }
}

fn schedule() -> MutexGuard<'static, Schedule> {
    SCHEDULE.lock().unwrap_or_else(|error| error.into_inner())
}

/// Call once from Yoru setup, after the saved settings have been loaded.
pub(in crate::yoru_frontend) fn start(cx: &Context) {
    let mut state = schedule();
    if state.started {
        return;
    }
    let settings = cx.settings.borrow();
    state.configure(
        settings.sync_after_edits,
        settings.periodic_action,
        Instant::now(),
    );
    state.started = true;
    let runtime = cx.runtime.handle().clone();
    cx.runtime.spawn(run(runtime));
}

/// Call inside the catalog write job after a successful save. Do not call for
/// Manual Library writes or AniList's own acknowledgement and merge saves.
pub(in crate::yoru_frontend) fn catalog_changed() {
    schedule().edit(Instant::now());
    WAKE.notify_one();
}

pub(super) fn configure(settings: &Settings) {
    schedule().configure(
        settings.sync_after_edits,
        settings.periodic_action,
        Instant::now(),
    );
    WAKE.notify_one();
}

// Account calls this while holding ACTIVE, after saving sign-in or before forgetting it.
pub(super) fn connected(owner: Option<u32>, initial: bool) {
    schedule().connect(owner, initial, Instant::now());
    WAKE.notify_one();
}

pub(super) fn last_automatic_result(owner: u32) -> Option<String> {
    let state = schedule();
    (state.owner == Some(owner))
        .then(|| state.result.clone())
        .flatten()
}

// Account's manual operations already hold ACTIVE.
pub(super) async fn manual(owner: u32, push: bool) -> Result<usize, String> {
    let cooldown = schedule().not_before;
    if let Some(at) = cooldown {
        time::sleep_until(at.into()).await;
    }
    let result = account::sync_lists(owner, push).await;
    schedule().finished(Instant::now());
    WAKE.notify_one();
    result
}

async fn run(runtime: Handle) {
    {
        let _active = account::ACTIVE.lock().await;
        match account::saved_owner().await {
            Ok(owner) => {
                let mut state = schedule();
                // A sign-in may have acquired ACTIVE before startup did. Preserve
                // its first-sync request, as well as edits made during disk I/O.
                if state.owner != owner {
                    state.owner = owner;
                    state.reset_periodic(Instant::now());
                }
            }
            Err(error) => log::warn!("Could not load Yoru's saved AniList sign-in: {error}"),
        }
    }

    loop {
        let next = schedule().next();
        match next {
            None => WAKE.notified().await,
            Some(at) if at > Instant::now() => {
                let _ = time::timeout_at(at.into(), WAKE.notified()).await;
            }
            Some(_) => {
                let _active = account::ACTIVE.lock().await;
                // Settings, edits, and manual/account actions can all change the
                // deadline while we're waiting for exclusive access.
                let due = schedule().take(Instant::now());
                if let Some((owner, due)) = due {
                    run_due(&runtime, owner, due).await;
                }
            }
        }
    }
}

async fn run_due(runtime: &Handle, owner: u32, due: Due) {
    let push = due != Due::Periodic(PeriodicAction::Pull);
    if due == Due::Edit {
        // Check in the catalog FIFO so writes submitted before this job are
        // visible. Never contact AniList for an edit with no pending upload.
        let pending = completed(LIBRARY_IO.submit(runtime, move || {
            let library = LibraryStore::open()?.load()?;
            Ok(library.entries.iter().any(|entry| entry.pending_sync()))
        }))
        .await;
        {
            let state = schedule();
            if !state.after_edits || state.edit_due.is_some() {
                return;
            }
        }
        match pending {
            Ok(true) => (),
            Ok(false) => return,
            Err(error) => {
                record_result(push, Err(error));
                return;
            }
        }
    }
    let result = account::sync_lists(owner, push).await;
    schedule().finished(Instant::now());
    record_result(push, result);
}

fn record_result(push: bool, result: Result<usize, String>) {
    let action = if push { "sync" } else { "pull" };
    let message = match result {
        Ok(count) => format!("Automatic {action} complete · {count} AniList entries received."),
        Err(error) => {
            log::warn!("Automatic AniList {action} failed: {error}");
            format!("Automatic {action} failed: {error}")
        }
    };
    schedule().result = Some(message);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_debounce_and_respect_cooldown_without_repeating() {
        let mut state = Schedule::default();
        let now = Instant::now();
        state.configure(true, PeriodicAction::Nothing, now);
        state.connect(Some(7), false, now);
        state.edit(now);
        state.edit(now + Duration::from_secs(1));
        assert_eq!(state.take(now + EDIT_DEBOUNCE), None);
        let finished = now + Duration::from_secs(2);
        state.finished(finished);
        let due = finished + SYNC_COOLDOWN;
        assert_eq!(state.next(), Some(due));
        assert_eq!(state.take(due), Some((7, Due::Edit)));
        assert_eq!(state.next(), None);
    }

    #[test]
    fn edit_during_a_periodic_pull_stays_scheduled_for_upload() {
        let mut state = Schedule::default();
        let now = Instant::now();
        state.configure(true, PeriodicAction::Pull, now);
        state.connect(Some(7), false, now);
        let due = now + PERIODIC_INTERVAL;
        assert_eq!(
            state.take(due),
            Some((7, Due::Periodic(PeriodicAction::Pull)))
        );
        state.edit(due + Duration::from_secs(1));
        let finished = due + Duration::from_secs(5);
        state.finished(finished);
        assert_eq!(state.take(finished), None);
        assert_eq!(state.take(finished + SYNC_COOLDOWN), Some((7, Due::Edit)));
    }

    #[test]
    fn disabling_edits_cancels_debounce_not_initial_sync() {
        let mut state = Schedule::default();
        let now = Instant::now();
        state.configure(true, PeriodicAction::Nothing, now);
        state.connect(Some(7), true, now);
        state.edit(now);
        state.configure(false, PeriodicAction::Nothing, now);
        assert_eq!(state.take(now), Some((7, Due::Initial)));
        assert_eq!(state.next(), None);
    }

    #[test]
    fn periodic_uses_current_mode_reschedules_on_completion_and_stops_on_disconnect() {
        let mut state = Schedule::default();
        let now = Instant::now();
        state.connect(Some(7), false, now);
        assert_eq!(state.next(), Some(now + PERIODIC_INTERVAL));
        let changed = now + Duration::from_secs(1);
        state.configure(false, PeriodicAction::Pull, changed);
        assert_eq!(state.take(now + PERIODIC_INTERVAL), None);
        let due = changed + PERIODIC_INTERVAL;
        assert_eq!(
            state.take(due),
            Some((7, Due::Periodic(PeriodicAction::Pull)))
        );
        let finished = due + Duration::from_secs(1);
        state.finished(finished);
        assert_eq!(state.next(), Some(finished + PERIODIC_INTERVAL));
        state.configure(false, PeriodicAction::Nothing, finished);
        assert_eq!(state.next(), None);
        state.configure(true, PeriodicAction::Sync, finished);
        state.edit(finished);
        state.connect(None, false, finished);
        assert_eq!(state.next(), None);
        assert_eq!(state.edit_due, None);
    }
}
