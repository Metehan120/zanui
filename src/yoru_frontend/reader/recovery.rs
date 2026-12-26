use std::collections::BTreeMap;

use super::store::{Save, SaveTarget};

#[derive(Default)]
pub(super) struct Recovery {
    serial: u64,
    writes: BTreeMap<SaveTarget, (u64, Save, Option<String>)>,
}

impl Recovery {
    pub(super) fn start(&mut self, save: Save) -> (SaveTarget, u64) {
        self.serial = self.serial.wrapping_add(1);
        let target = save.target();
        self.writes
            .insert(target.clone(), (self.serial, save, None));
        (target, self.serial)
    }

    pub(super) fn finish(&mut self, target: SaveTarget, serial: u64, result: Result<(), String>) {
        let Some((latest, _, error)) = self.writes.get_mut(&target) else {
            return;
        };
        if *latest != serial {
            return;
        }
        if let Err(message) = result {
            *error = Some(message);
        } else {
            self.writes.remove(&target);
        }
    }

    pub(super) fn errors(&self) -> impl Iterator<Item = (&SaveTarget, &Save, &str)> {
        self.writes
            .iter()
            .filter_map(|(target, (_, save, error))| Some((target, save, error.as_deref()?)))
    }

    // Drops failed writes of one kind; the on-disk bookmark stays as it was.
    pub(super) fn discard(&mut self, progress: bool) {
        self.writes
            .retain(|target, (_, _, error)| error.is_none() || target.is_progress() != progress);
    }

    pub(super) fn retry(&self, progress: bool) -> Vec<Save> {
        self.errors()
            .filter(|(target, _, _)| target.is_progress() == progress)
            .map(|(_, save, _)| save.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::yoru_frontend::reader::store::{OnlineResume, Preference};

    #[test]
    fn unrelated_or_stale_completions_do_not_clear_failures() {
        let mut state = Recovery::default();
        let (progress, page) = state.start(Save::Online {
            key: "release".into(),
            target: OnlineResume {
                provider_id: "provider".into(),
                title_id: "title".into(),
                title: "Title".into(),
                chapter_id: "release".into(),
                opened_at: 1,
            },
            page: 4,
            remember: true,
        });
        state.finish(progress, page, Err("failed to save page".into()));
        let (zoom, old) = state.start(Save::Preference(Preference::Zoom(1.2)));
        let (_, latest) = state.start(Save::Preference(Preference::Zoom(1.4)));
        state.finish(zoom.clone(), latest, Err("failed to save zoom".into()));
        state.finish(zoom.clone(), old, Ok(()));
        assert!(matches!(
            state.retry(true).as_slice(),
            [Save::Online { page: 4, .. }]
        ));
        assert!(matches!(
            state.retry(false).as_slice(),
            [Save::Preference(Preference::Zoom(1.4))]
        ));
        let (_, retry) = state.start(Save::Preference(Preference::Zoom(1.4)));
        state.finish(zoom, retry, Ok(()));
        assert!(state.retry(false).is_empty());
        assert_eq!(state.retry(true).len(), 1);
    }

    fn resume(chapter: &str) -> OnlineResume {
        OnlineResume {
            provider_id: "provider".into(),
            title_id: "title".into(),
            title: "Title".into(),
            chapter_id: chapter.into(),
            opened_at: 1,
        }
    }

    #[test]
    fn discard_drops_only_failed_writes_of_that_kind() {
        let mut state = Recovery::default();
        let (progress, p) = state.start(Save::Online {
            key: "a".into(),
            target: resume("a"),
            page: 1,
            remember: true,
        });
        state.finish(progress, p, Err("disk full".into()));
        let (zoom, z) = state.start(Save::Preference(Preference::Zoom(1.5)));
        state.finish(zoom, z, Err("disk full".into()));
        // A write still in flight is not a failure and must survive a discard.
        let (_, _) = state.start(Save::Preference(Preference::Rtl(true)));
        state.discard(true);
        assert!(state.retry(true).is_empty());
        assert_eq!(state.retry(false).len(), 1);
        state.discard(false);
        assert!(state.retry(false).is_empty());
        assert_eq!(state.errors().count(), 0);
    }

    #[test]
    fn retrying_an_old_position_never_replaces_the_current_bookmark() {
        use crate::yoru_frontend::reader::store::{Media, Preferences};
        let media = Media::new(5, false).unwrap();
        let mut prefs = Preferences::default();
        let current = resume("current");
        prefs.online_resume.insert(media.key, current.clone());
        let mut old = Save::Online {
            key: resume("old").key(),
            target: resume("old"),
            page: 3,
            remember: true,
        };
        old.keep_current_bookmark(&prefs, media);
        assert!(matches!(
            old,
            Save::Online {
                remember: false,
                ..
            }
        ));
        let mut same = Save::Online {
            key: current.key(),
            target: current,
            page: 9,
            remember: false,
        };
        same.keep_current_bookmark(&prefs, media);
        assert!(matches!(same, Save::Online { remember: true, .. }));
    }
}
