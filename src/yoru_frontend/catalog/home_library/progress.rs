use std::time::{Duration, Instant};

use zanui::backend::{
    cache::MediaKind,
    library::{Entry, Library, LibraryStore, SyncFields},
    watching::WatchingMetadata,
};

use super::{RECENT_AIRING, active, now};
use crate::yoru_frontend::workspace::sync;

const UNDO_WINDOW: Duration = Duration::from_secs(12);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Release {
    pub(super) episode: u32,
    pub(super) confirmed: u32,
    pub(super) aired_at: u64,
}

impl Release {
    pub(super) fn for_entry(
        entry: &Entry,
        item: &WatchingMetadata,
        timestamp: u64,
    ) -> Option<Self> {
        let aired_at = item.latest_episode_at?;
        let confirmed = item.latest_episode?;
        let release = Self {
            episode: entry.progress.checked_add(1)?,
            confirmed,
            aired_at,
        };
        release.valid_for(entry, timestamp).then_some(release)
    }

    fn valid_for(self, entry: &Entry, timestamp: u64) -> bool {
        active(entry, MediaKind::Anime)
            && self.aired_at > 0
            && timestamp
                .checked_sub(self.aired_at)
                .is_some_and(|age| age < RECENT_AIRING)
            && entry.progress.checked_add(1) == Some(self.episode)
            && self.episode <= self.confirmed
            && self.episode <= i32::MAX as u32
            && self.episode <= entry.progress_total().unwrap_or(u32::MAX)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Snapshot {
    owner: Option<u32>,
    removals: u64,
    id: u32,
    revision: u64,
    episode: u32,
    watched_at: Option<u64>,
}

impl Snapshot {
    pub(super) fn capture(library: &Library, entry: &Entry) -> Self {
        Self {
            owner: library.owner_id,
            removals: library.removal_revision,
            id: entry.media_id,
            revision: entry.revision,
            episode: entry.progress,
            watched_at: entry.last_watched_at,
        }
    }

    fn current(self, library: &Library) -> Option<&Entry> {
        if self.owner != library.owner_id || self.removals != library.removal_revision {
            return None;
        }
        library.entry(self.id).filter(|entry| {
            !entry.is_manga()
                && entry.revision == self.revision
                && entry.progress == self.episode
                && entry.last_watched_at == self.watched_at
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Receipt {
    logged: Snapshot,
    previous: Snapshot,
}

#[derive(Clone, Copy)]
pub(super) struct Undo {
    receipt: Receipt,
    pub(super) deadline: Instant,
}

impl Undo {
    fn new(receipt: Receipt, clock: Instant) -> Self {
        Self {
            receipt,
            deadline: clock + UNDO_WINDOW,
        }
    }

    pub(super) fn episode(self) -> u32 {
        self.receipt.logged.episode
    }

    pub(super) fn available(self, library: &Library, clock: Instant) -> bool {
        self.unexpired(clock) && self.receipt.logged.current(library).is_some()
    }

    fn unexpired(self, clock: Instant) -> bool {
        clock < self.deadline
    }
}

pub(super) enum Edit {
    Log(Snapshot, Release),
    Undo(Undo, Instant),
}

pub(super) enum Outcome {
    Logged(Undo),
    Undone,
    Unchanged(&'static str),
}

impl Edit {
    pub(super) fn save(self) -> Result<(Library, Outcome), String> {
        let store = LibraryStore::open()?;
        let mut library = store.load()?;
        let outcome = match self.apply(&mut library, now()) {
            Ok(receipt) => {
                store.save(&library)?;
                sync::catalog_changed();
                match receipt {
                    Some(receipt) => Outcome::Logged(Undo::new(receipt, Instant::now())),
                    None => Outcome::Undone,
                }
            }
            Err(reason) => Outcome::Unchanged(reason),
        };
        Ok((library, outcome))
    }

    fn apply(self, library: &mut Library, timestamp: u64) -> Result<Option<Receipt>, &'static str> {
        match self {
            Self::Log(previous, release) => {
                if !previous
                    .current(library)
                    .is_some_and(|entry| release.valid_for(entry, timestamp))
                {
                    return Err("This episode is no longer the next confirmed episode.");
                }
                let entry = library.entry_mut(previous.id).unwrap();
                entry.progress = release.episode;
                entry.last_watched_at = Some(timestamp);
                entry.mark_dirty(SyncFields::PROGRESS);
                let logged = Snapshot::capture(library, library.entry(previous.id).unwrap());
                Ok(Some(Receipt { logged, previous }))
            }
            Self::Undo(undo, clicked_at) => {
                if !undo.unexpired(clicked_at) {
                    return Err("The Undo window expired.");
                }
                let Receipt { logged, previous } = undo.receipt;
                if logged.current(library).is_none() {
                    return Err("Could not undo: the saved entry changed.");
                }
                let entry = library.entry_mut(logged.id).unwrap();
                entry.progress = previous.episode;
                entry.last_watched_at = previous.watched_at;
                // The increment may already be uploaded or queued for an acknowledgement.
                // Keep any other dirty bits and give this progress write a new revision.
                entry.mark_dirty(SyncFields::PROGRESS);
                Ok(None)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::{cache::AnimePage, library::ListStatus};

    const TIMESTAMP: u64 = 1_000;
    const RELEASE: Release = Release {
        episode: 3,
        confirmed: 4,
        aired_at: 900,
    };

    fn library() -> Library {
        let mut entry = Entry::from_page(&AnimePage {
            id: 42,
            episodes: Some(12),
            ..Default::default()
        });
        entry.status = ListStatus::Repeating;
        entry.progress = 2;
        entry.last_watched_at = Some(500);
        entry.notes = "Keep these notes".into();
        entry.score = 8.0;
        entry.sync_fields = SyncFields::NOTES;
        Library {
            entries: vec![entry],
            owner_id: Some(7),
            ..Default::default()
        }
    }

    fn log(library: &mut Library, clock: Instant) -> Undo {
        let snapshot = Snapshot::capture(library, library.entry(42).unwrap());
        let receipt = Edit::Log(snapshot, RELEASE)
            .apply(library, TIMESTAMP)
            .unwrap()
            .unwrap();
        Undo::new(receipt, clock)
    }

    #[test]
    fn undo_preserves_fields_and_supersedes_an_in_flight_upload() {
        let mut library = library();
        let clock = Instant::now();
        let undo = log(&mut library, clock);
        let logged = library.entry_mut(42).unwrap();
        assert_eq!(logged.progress, 3);
        assert_eq!(logged.last_watched_at, Some(TIMESTAMP));
        assert_eq!(logged.sync_fields, SyncFields::NOTES | SyncFields::PROGRESS);
        let uploaded_revision = logged.revision;
        logged.favorite = true; // A local-only edit doesn't change the revision.
        Edit::Undo(undo, clock + Duration::from_secs(11))
            .apply(&mut library, TIMESTAMP)
            .unwrap();
        library.acknowledge(42, uploaded_revision);
        let restored = library.entry(42).unwrap();
        assert_eq!(restored.progress, 2);
        assert_eq!(restored.last_watched_at, Some(500));
        assert_eq!(restored.status, ListStatus::Repeating);
        assert_eq!(restored.score, 8.0);
        assert_eq!(restored.notes, "Keep these notes");
        assert!(restored.favorite);
        assert_ne!(restored.revision, uploaded_revision);
        assert_eq!(
            restored.sync_fields,
            SyncFields::NOTES | SyncFields::PROGRESS
        );
    }

    #[test]
    fn logging_the_latest_release_removes_the_pick_until_undo_restores_it() {
        use super::super::{Metadata, Reason, up_next};
        use std::collections::BTreeSet;

        let mut library = library();
        let metadata = Metadata::from([(
            42,
            WatchingMetadata {
                latest_episode: Some(3),
                latest_episode_at: Some(RELEASE.aired_at),
                ..Default::default()
            },
        )]);
        let linked = BTreeSet::new();
        let next_pick = |library: &Library| {
            up_next(library, &metadata, &linked, TIMESTAMP)
                .first()
                .map(|(_, reason)| *reason)
        };
        let Some(Reason::Release(release)) = next_pick(&library) else {
            panic!("the unwatched episode should be queued");
        };
        let previous = Snapshot::capture(&library, library.entry(42).unwrap());
        let receipt = Edit::Log(previous, release)
            .apply(&mut library, TIMESTAMP)
            .unwrap()
            .unwrap();
        assert_eq!(next_pick(&library), None);

        let clock = Instant::now();
        Edit::Undo(Undo::new(receipt, clock), clock)
            .apply(&mut library, TIMESTAMP)
            .unwrap();
        assert_eq!(next_pick(&library), Some(Reason::Release(release)));
    }

    #[test]
    fn undo_is_pending_even_when_the_increment_was_acknowledged() {
        let mut library = library();
        let clock = Instant::now();
        let undo = log(&mut library, clock);
        library.acknowledge(42, library.entry(42).unwrap().revision);
        assert!(!library.entry(42).unwrap().pending_sync());
        Edit::Undo(undo, clock)
            .apply(&mut library, TIMESTAMP)
            .unwrap();
        let restored = library.entry(42).unwrap();
        assert_eq!(restored.sync_fields, SyncFields::PROGRESS);
        assert!(restored.pending_sync());
    }

    #[test]
    fn both_edits_respect_sync_exclusion() {
        let mut library = library();
        let clock = Instant::now();
        library.entry_mut(42).unwrap().set_sync_disabled(true);
        let undo = log(&mut library, clock);
        assert!(!library.entry(42).unwrap().pending_sync());
        Edit::Undo(undo, clock)
            .apply(&mut library, TIMESTAMP)
            .unwrap();
        let entry = library.entry(42).unwrap();
        assert!(entry.sync_disabled);
        assert!(!entry.pending_sync());
    }

    #[test]
    fn undo_rejects_expiry_account_change_replacement_and_newer_edits() {
        let clock = Instant::now();
        let mut library = library();
        let undo = log(&mut library, clock);
        assert!(undo.available(&library, clock + UNDO_WINDOW - Duration::from_millis(1)));
        assert!(!undo.available(&library, clock + UNDO_WINDOW));
        assert!(
            Edit::Undo(undo, clock + UNDO_WINDOW)
                .apply(&mut library, TIMESTAMP)
                .is_err()
        );
        for change in [
            |library: &mut Library| library.owner_id = Some(8),
            |library: &mut Library| {
                let logged = library.entry(42).unwrap().clone();
                library.remove(42);
                library.entries.push(logged);
            },
            |library: &mut Library| library.entry_mut(42).unwrap().mark_dirty(SyncFields::SCORE),
            // A remote merge can replace progress without bumping the local revision.
            |library: &mut Library| library.entry_mut(42).unwrap().progress = 4,
            |library: &mut Library| library.entry_mut(42).unwrap().last_watched_at = None,
        ] {
            let mut changed = library.clone();
            change(&mut changed);
            let before = changed.entry(42).unwrap().progress;
            assert!(
                Edit::Undo(undo, clock)
                    .apply(&mut changed, TIMESTAMP)
                    .is_err()
            );
            assert_eq!(changed.entry(42).unwrap().progress, before);
        }
    }

    #[test]
    fn log_rechecks_next_episode_confirmation_total_age_and_snapshot() {
        let mut library = library();
        let snapshot = Snapshot::capture(&library, library.entry(42).unwrap());
        for (release, timestamp) in [
            (
                Release {
                    episode: 4,
                    ..RELEASE
                },
                TIMESTAMP,
            ),
            (
                Release {
                    confirmed: 2,
                    ..RELEASE
                },
                TIMESTAMP,
            ),
            (RELEASE, RELEASE.aired_at - 1),
            (RELEASE, RELEASE.aired_at + RECENT_AIRING),
        ] {
            assert!(
                Edit::Log(snapshot, release)
                    .apply(&mut library, timestamp)
                    .is_err()
            );
        }
        library.entry_mut(42).unwrap().episodes = Some(2);
        assert!(
            Edit::Log(snapshot, RELEASE)
                .apply(&mut library, TIMESTAMP)
                .is_err()
        );
        library.entry_mut(42).unwrap().episodes = Some(12);
        log(&mut library, Instant::now());
        assert!(
            Edit::Log(snapshot, RELEASE)
                .apply(&mut library, TIMESTAMP)
                .is_err()
        );
        assert_eq!(library.entry(42).unwrap().progress, 3);
    }

    #[test]
    fn release_does_not_offer_progress_outside_the_storage_range() {
        let mut library = library();
        let entry = library.entry_mut(42).unwrap();
        entry.episodes = None;
        entry.progress = i32::MAX as u32;
        let metadata = WatchingMetadata {
            latest_episode_at: Some(RELEASE.aired_at),
            latest_episode: Some(entry.progress + 1),
            ..Default::default()
        };
        assert_eq!(Release::for_entry(entry, &metadata, TIMESTAMP), None);
    }
}
