use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use eframe::egui;
use tokio::{runtime::Runtime, sync::oneshot, task::JoinHandle};
use zanui::backend::{
    cache::{MediaKind, title_index::CachedTitle},
    settings::TitleLanguage,
};

use super::{DiskTitles, TitleRef};
use crate::frontend::data::BrowseMedia;

const ONLINE_DELAY: Duration = Duration::from_millis(450);
const ONLINE_SPACING: Duration = Duration::from_secs(1);
const ONLINE_CACHE_LIMIT: usize = 64;

type OnlineResult = Result<Vec<CachedTitle>, anilist_moe::AniListError>;

struct OnlineEntry {
    key: (BrowseMedia, String),
    until: Instant,
    labels: [Vec<String>; 4],
    token: u64,
}

#[derive(Default)]
pub(in crate::frontend) struct OnlineTitles {
    draft: Option<(egui::Id, (BrowseMedia, String), Instant)>,
    pending: Option<(
        (BrowseMedia, String),
        JoinHandle<()>,
        oneshot::Receiver<OnlineResult>,
    )>,
    cache: VecDeque<OnlineEntry>,
    last_request: Option<Instant>,
    token: u64,
}

impl OnlineTitles {
    pub(in crate::frontend) fn invalidate(&mut self) {
        if let Some((_, task, _)) = self.pending.take() {
            task.abort();
        }
        self.draft = None;
        self.cache.clear();
    }

    pub(in crate::frontend) fn disarm(&mut self, id: egui::Id) {
        if self
            .draft
            .as_ref()
            .is_some_and(|(owner, _, _)| *owner == id)
        {
            self.draft = None;
        }
    }

    fn remember(&mut self, key: (BrowseMedia, String), result: OnlineResult, now: Instant) {
        let ttl = if result.is_ok() {
            Duration::from_secs(300)
        } else {
            Duration::from_secs(30)
        };
        let rows = result.unwrap_or_default();
        let labels = TitleLanguage::ALL.map(|language| {
            let mut labels = Vec::<String>::new();
            for row in &rows {
                let label = TitleRef::cached(row).label(language);
                if !label.eq_ignore_ascii_case(&key.1) && !labels.iter().any(|old| old == label) {
                    labels.push(label.to_owned());
                }
            }
            labels
        });
        self.token = self.token.wrapping_add(1);
        self.cache
            .retain(|entry| entry.until > now && entry.key != key);
        if self.cache.len() == ONLINE_CACHE_LIMIT {
            self.cache.pop_front();
        }
        self.cache.push_back(OnlineEntry {
            key,
            until: now + ttl,
            labels,
            token: self.token,
        });
    }

    pub(in crate::frontend) fn result(
        &mut self,
        ctx: &egui::Context,
        runtime: &Runtime,
        titles: &DiskTitles,
        id: egui::Id,
        input: &str,
        language: TitleLanguage,
        media: BrowseMedia,
    ) -> Option<(u64, &[String])> {
        let query = input.trim();
        if !(3..=80).contains(&query.chars().take(81).count()) {
            self.disarm(id);
            return None;
        }
        let now = Instant::now();
        if let Some((_, _, receiver)) = &mut self.pending {
            match receiver.try_recv() {
                Ok(result) => {
                    let (query, _, _) = self.pending.take().unwrap();
                    self.remember(query, result, now);
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
                Err(oneshot::error::TryRecvError::Closed) => self.pending = None,
            }
        }
        if let Some(entry) = self
            .cache
            .iter()
            .find(|entry| entry.until > now && entry.key.0 == media && entry.key.1 == query)
        {
            let index = TitleLanguage::ALL
                .iter()
                .position(|value| *value == language)
                .unwrap();
            return Some((entry.token, &entry.labels[index]));
        }
        // Wait for the first local load to settle before sending anything. The
        // empty app used by UI tests likewise never starts network autocomplete.
        if !titles.is_ready_for_online() {
            return None;
        }
        if self
            .draft
            .as_ref()
            .is_none_or(|(owner, old, _)| *owner != id || old.0 != media || old.1 != query)
        {
            self.draft = Some((id, (media, query.to_owned()), now + ONLINE_DELAY));
        }
        if self.pending.is_some() {
            return None;
        }
        let deadline = self.draft.as_ref().unwrap().2;
        let deadline = self
            .last_request
            .map_or(deadline, |last| deadline.max(last + ONLINE_SPACING));
        if deadline > now {
            ctx.request_repaint_after(deadline - now);
            return None;
        }

        let query = query.to_owned();
        let request = query.clone();
        let (send, receiver) = oneshot::channel();
        let ctx = ctx.clone();
        let task = runtime.spawn(async move {
            let kind = match media {
                BrowseMedia::Anime => MediaKind::Anime,
                BrowseMedia::Manga => MediaKind::Manga,
            };
            let _ = send.send(zanui::backend::anilist::title_suggestions(&request, kind).await);
            ctx.request_repaint();
        });
        self.pending = Some(((media, query), task, receiver));
        self.last_request = Some(now);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_anilist_response_is_only_used_for_its_own_query_and_media() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let ctx = egui::Context::default();
        let titles = DiskTitles::default();
        let id = egui::Id::unique("online-suggestions-test");
        let mut online = OnlineTitles::default();
        let (send, receive) = oneshot::channel();
        online.pending = Some((
            (BrowseMedia::Manga, "Cowb".into()),
            runtime.spawn(async {}),
            receive,
        ));
        send.send(Ok(vec![CachedTitle {
            id: 1,
            title: "Cowboy Bebop".into(),
            title_english: None,
            title_romaji: None,
            title_native: None,
            synonyms: Vec::new(),
            media_type: MediaKind::Manga,
            is_adult: false,
        }]))
        .unwrap();
        assert!(
            online
                .result(
                    &ctx,
                    &runtime,
                    &titles,
                    id,
                    "Trig",
                    TitleLanguage::Preferred,
                    BrowseMedia::Manga,
                )
                .is_none()
        );
        assert!(
            online
                .result(
                    &ctx,
                    &runtime,
                    &titles,
                    id,
                    "Cowb",
                    TitleLanguage::Preferred,
                    BrowseMedia::Anime
                )
                .is_none()
        );
        let (_, labels) = online
            .result(
                &ctx,
                &runtime,
                &titles,
                id,
                "Cowb",
                TitleLanguage::Preferred,
                BrowseMedia::Manga,
            )
            .unwrap();
        assert_eq!(labels, ["Cowboy Bebop"]);
        online.invalidate();
        assert!(
            online
                .result(
                    &ctx,
                    &runtime,
                    &titles,
                    id,
                    "Cowb",
                    TitleLanguage::Preferred,
                    BrowseMedia::Manga,
                )
                .is_none()
        );
    }
}
