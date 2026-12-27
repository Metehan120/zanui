//! App-lifetime scheduling for the same operation used by Account's Sync and Pull.

use super::{Context, LIBRARY_IO, account, completed};
use crate::yoru_frontend::{Work, cancel, chrome, i18n::tr};
use std::{
    sync::{LazyLock, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tokio::{runtime::Handle, sync::Notify, time};
use yoru::{Mailbox, Ui};
use zanui::backend::{
    library::LibraryStore,
    settings::{PeriodicAction, Settings},
};

const EDIT_DEBOUNCE: Duration = Duration::from_secs(3);
const SYNC_COOLDOWN: Duration = Duration::from_secs(3);
const PERIODIC_INTERVAL: Duration = Duration::from_secs(450);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Progress {
    Preparing,
    Verifying,
    Uploading { current: usize, total: usize },
    Pulling,
    Merging,
}

impl Progress {
    pub(super) fn message(self) -> String {
        match self {
            Self::Preparing => tr("sync_preparing").into(),
            Self::Verifying => tr("sync_verifying").into(),
            Self::Uploading { current, total } => tr("sync_uploading")
                .replace("{current}", &current.to_string())
                .replace("{total}", &total.to_string()),
            Self::Pulling => tr("pulling_anilist_anime_and_manga_pending_local").into(),
            Self::Merging => tr("sync_merging").into(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Event {
    Started { push: bool },
    Finished { success: bool, detail: String },
    Cancelled { title: String, push: bool },
    ProfileChanged { signed_out: bool },
}

impl Event {
    fn visible(&self, settings: &Settings) -> bool {
        match self {
            Self::Started { .. } => settings.notify_sync_started,
            Self::Finished { success: true, .. } => settings.notify_sync_complete,
            _ => true,
        }
    }
}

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
    progress: Option<(u32, Progress)>,
    events: Option<Mailbox<(u64, Event)>>,
    event_generation: u64,
    waker: Option<yoru::Waker>,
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

    fn event(&mut self, event: Event) {
        if let Some(events) = &self.events {
            let _ = events.send((self.event_generation, event));
        }
    }

    fn redraw(&self) {
        if let Some(waker) = &self.waker {
            waker.request_redraw();
        }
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
pub(in crate::yoru_frontend) fn start(ui: &mut Ui, cx: &Context) {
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
    state.waker = Some(cx.waker.clone());
    let context = cx.clone();
    state.events = Some(ui.on_message(move |ui, (generation, event): (u64, Event)| {
        if generation != schedule().event_generation || !event.visible(&context.settings.borrow()) {
            return;
        }
        match event {
            Event::Started { push } => context.notifications.push_as(
                ui,
                crate::yoru_frontend::notifications::Kind::Sync,
                tr("sync_started"),
                if push {
                    tr("uploading_local_edits_then_pulling_your_anilist")
                } else {
                    tr("pulling_anilist_anime_and_manga_pending_local")
                },
            ),
            Event::Finished { success, detail } => context.notifications.push_as(
                ui,
                if success {
                    crate::yoru_frontend::notifications::Kind::Done
                } else {
                    crate::yoru_frontend::notifications::Kind::Problem
                },
                tr(if success {
                    "sync_complete"
                } else {
                    "sync_failed"
                }),
                detail,
            ),
            Event::Cancelled { title, push } => context.notifications.push_as(
                ui,
                crate::yoru_frontend::notifications::Kind::Sync,
                &title,
                tr(if push {
                    "sync_cancelled_push"
                } else {
                    "sync_cancelled_pull"
                }),
            ),
            Event::ProfileChanged { signed_out } => {
                if signed_out {
                    context.notifications.clear(ui);
                }
                chrome::set_profile(ui, &context, account::current_sidebar_profile());
            }
        }
    }));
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

// Account calls this while holding ACTIVE after publishing sign-in, or before
// clearing it (which updates the in-memory identity before awaiting disk I/O).
pub(super) fn connected(owner: Option<u32>, initial: bool) {
    let mut state = schedule();
    state.connect(owner, initial, Instant::now());
    // Discard notifications queued for the previous account.
    state.event_generation += 1;
    state.event(Event::ProfileChanged {
        signed_out: owner.is_none(),
    });
    WAKE.notify_one();
}

pub(super) fn last_automatic_result(owner: u32) -> Option<String> {
    let state = schedule();
    (state.owner == Some(owner))
        .then(|| state.result.clone())
        .flatten()
}

pub(super) fn progress(owner: u32) -> Option<Progress> {
    schedule()
        .progress
        .filter(|(id, _)| *id == owner)
        .map(|(_, progress)| progress)
}

/// Whether a sync or pull is running, for the Refresh button.
pub(super) fn work() -> Work {
    match schedule().progress {
        None => Work::Idle,
        // The library is being saved. That takes a moment and must not stop halfway.
        Some((_, Progress::Merging)) => Work::Busy,
        Some(_) => Work::Cancellable(&cancel::SYNC),
    }
}

fn advance(owner: u32, progress: Progress) {
    let mut state = schedule();
    state.progress = Some((owner, progress));
    state.redraw();
}

// Account's manual operations already hold ACTIVE. Removal stamps, if
// requested, were queued at the click, not after waiting for this cooldown.
pub(super) async fn manual(
    owner: u32,
    push: bool,
    restore: account::Removed,
) -> Result<usize, String> {
    let result = perform(owner, push, restore, false).await;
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
                report(push, true, &Err(error));
                return;
            }
        }
    }
    let _ = perform(owner, push, Default::default(), true).await;
}

async fn perform(
    owner: u32,
    push: bool,
    restore: account::Removed,
    automatic: bool,
) -> Result<usize, String> {
    let mut stop = cancel::SYNC.listen();
    advance(owner, Progress::Preparing);
    schedule().event(Event::Started { push });
    let cooldown = schedule().not_before;
    let ready = stop
        .guard(async {
            if let Some(at) = cooldown {
                time::sleep_until(at.into()).await;
            }
            Ok(())
        })
        .await;
    let result = match ready {
        Ok(()) => {
            account::sync_lists(owner, push, restore, &mut stop, |progress| {
                advance(owner, progress)
            })
            .await
        }
        Err(error) => Err(error),
    };
    schedule().finished(Instant::now());
    report(push, automatic, &result);
    result
}

fn report(push: bool, automatic: bool, result: &Result<usize, String>) {
    let action = match (automatic, push) {
        (true, true) => tr("automatic_sync"),
        (true, false) => tr("sync_automatic_pull"),
        (false, true) => tr("sync"),
        (false, false) => tr("pull"),
    };
    let cancelled = result.as_ref().is_err_and(|error| cancel::is(error));
    let message = match result {
        Err(_) if cancelled => tr("sync_report_cancelled").replace("{action}", action),
        Ok(count) => tr("sync_report_complete")
            .replace("{action}", action)
            .replace("{count}", &count.to_string()),
        Err(error) => {
            if automatic {
                log::warn!("{action} failed: {error}");
            }
            tr("sync_report_failed")
                .replace("{action}", action)
                .replace("{error}", error)
        }
    };
    let mut state = schedule();
    state.progress = None;
    if automatic {
        state.result = Some(message.clone());
    }
    state.event(if cancelled {
        Event::Cancelled {
            title: message,
            push,
        }
    } else {
        Event::Finished {
            success: result.is_ok(),
            detail: message,
        }
    });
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
