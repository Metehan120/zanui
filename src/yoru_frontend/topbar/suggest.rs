use crate::yoru_frontend::i18n::tr;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use yoru::{NodeId, Ui};
use zanui::backend::{
    anilist,
    cache::{
        MediaKind,
        title_index::{self, CachedTitle},
    },
    settings::TitleLanguage,
};

use crate::title_matching::{TypoQuery, literal_rank, title_aliases, typo_distance};
use crate::yoru_frontend::Context;

const CACHE_DELAY: Duration = Duration::from_millis(100);
const ONLINE_DELAY: Duration = Duration::from_millis(450);
const ONLINE_SPACING: Duration = Duration::from_secs(1);
const MAX_ROWS: usize = 5;

#[derive(Clone, PartialEq, Eq)]
pub(in crate::yoru_frontend) struct Draft {
    pub query: String,
    pub kind: MediaKind,
    pub language: TitleLanguage,
    pub allow_adult: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::yoru_frontend) enum Source {
    Cached,
    Correction,
    Online,
}

impl Source {
    pub(in crate::yoru_frontend) fn heading(self) -> &'static str {
        match self {
            Self::Cached => tr("suggest_cached"),
            Self::Correction => tr("suggest_correction"),
            Self::Online => tr("suggest_online"),
        }
    }
}

struct IndexedTitle {
    title: CachedTitle,
    keys: [String; 4],
    aliases: Vec<String>,
}

impl IndexedTitle {
    fn new(title: CachedTitle) -> Self {
        let keys = TitleLanguage::ALL.map(|language| label(&title, language).to_lowercase());
        let aliases = title_aliases(
            "",
            std::iter::once(title.title.as_str())
                .chain(title.title_english.as_deref())
                .chain(title.title_romaji.as_deref())
                .chain(title.title_native.as_deref())
                .chain(title.synonyms.iter().map(String::as_str)),
        );
        Self {
            title,
            keys,
            aliases,
        }
    }
}

fn label(title: &CachedTitle, language: TitleLanguage) -> &str {
    language.select(
        &title.title,
        title.title_english.as_deref(),
        title.title_romaji.as_deref(),
        title.title_native.as_deref(),
    )
}

#[derive(Default)]
pub(in crate::yoru_frontend) struct Local {
    rows: Vec<String>,
    correction: bool,
    exact: bool,
}

fn rank(titles: &[IndexedTitle], draft: &Draft) -> Local {
    let query = draft.query.to_lowercase();
    let language = TitleLanguage::ALL
        .iter()
        .position(|&lang| lang == draft.language)
        .unwrap();
    let candidates = || {
        titles.iter().filter(|row| {
            row.title.media_type == draft.kind && (draft.allow_adult || !row.title.is_adult)
        })
    };
    let mut result = Local::default();
    let mut best = Vec::new();
    for row in candidates() {
        let key = &row.keys[language];
        if *key == query {
            result.exact = true;
        } else if let Some(rank) = literal_rank(&query, key, &row.aliases) {
            let name = label(&row.title, draft.language);
            // Prefer starts of displayed titles, then starts of alternate titles.
            let rank = if rank == 0 {
                0
            } else if row.aliases.iter().any(|alias| alias.starts_with(&query)) {
                1
            } else {
                rank + 1
            };
            let score = (rank, name.len(), name);
            let at = best.partition_point(|&old| old < score);
            if at < MAX_ROWS && best.get(at) != Some(&score) {
                best.insert(at, score);
                best.truncate(MAX_ROWS);
            }
        }
    }
    result.rows = best.into_iter().map(|(_, _, name)| name.into()).collect();
    if !result.rows.is_empty() || result.exact {
        return result;
    }
    if let Some(typo) = TypoQuery::new(&query) {
        if let Some((_, _, name)) = candidates()
            .filter_map(|row| {
                let name = label(&row.title, draft.language);
                Some((
                    typo_distance(&typo, &row.keys[language], &row.aliases)?,
                    name.len(),
                    name,
                ))
            })
            .min()
        {
            result.rows.push(name.into());
            result.correction = true;
        }
    }
    result
}

pub(in crate::yoru_frontend) struct Snapshot {
    revision: u64,
    titles: Vec<IndexedTitle>,
}

struct Current {
    draft: Draft,
    revision: u64,
    since: Instant,
    local: Option<Local>,
}

pub(in crate::yoru_frontend) struct OnlineEntry {
    draft: Draft,
    expires: Instant,
    rows: Vec<String>,
}

#[derive(Default)]
pub(in crate::yoru_frontend) struct Lookup {
    snapshot: Option<Snapshot>,
    current: Option<Current>,
    local_in_flight: bool,
    online_in_flight: bool,
    last_online: Option<Instant>,
    online: VecDeque<OnlineEntry>,
    wake_at: Option<Instant>,
}

impl Lookup {
    pub(in crate::yoru_frontend) fn clear(&mut self) {
        self.current = None;
    }

    pub(in crate::yoru_frontend) fn matches(&self, draft: &Draft) -> bool {
        self.current.as_ref().is_some_and(|current| {
            current.draft == *draft && current.revision == title_index::revision()
        })
    }

    pub(in crate::yoru_frontend) fn rows(&self) -> Option<(Source, &[String])> {
        let current = self.current.as_ref()?;
        let local = current.local.as_ref()?;
        if !local.rows.is_empty() {
            let source = if local.correction {
                Source::Correction
            } else {
                Source::Cached
            };
            return Some((source, &local.rows));
        }
        if local.exact {
            return None;
        }
        let entry = self
            .online
            .iter()
            .find(|entry| entry.draft == current.draft && entry.expires > Instant::now())?;
        (!entry.rows.is_empty()).then_some((Source::Online, &entry.rows))
    }

    pub(in crate::yoru_frontend) fn local_exact(&self) -> Option<bool> {
        Some(self.current.as_ref()?.local.as_ref()?.exact)
    }

    pub(super) fn update(
        &mut self,
        ui: &mut Ui,
        cx: &Context,
        scope: NodeId,
        draft: Draft,
        receive: impl FnOnce(Outcome) + 'static,
    ) {
        self.update_with_fallback(ui, cx, scope, draft, true, receive);
    }

    pub(in crate::yoru_frontend) fn update_with_fallback(
        &mut self,
        ui: &mut Ui,
        cx: &Context,
        scope: NodeId,
        draft: Draft,
        allow_online: bool,
        receive: impl FnOnce(Outcome) + 'static,
    ) {
        let revision = title_index::revision();
        let now = Instant::now();
        if self
            .current
            .as_ref()
            .is_none_or(|current| current.draft != draft || current.revision != revision)
        {
            self.current = Some(Current {
                draft: draft.clone(),
                revision,
                since: now,
                local: None,
            });
        }
        let current = self.current.as_ref().unwrap();
        let deadline = if current.local.is_none() {
            if self.local_in_flight {
                return;
            }
            current.since + CACHE_DELAY
        } else {
            let local = current.local.as_ref().unwrap();
            if !allow_online
                || local.exact
                || !local.rows.is_empty()
                || self.online_in_flight
                || !(3..=80).contains(&draft.query.chars().take(81).count())
                || self
                    .online
                    .iter()
                    .any(|entry| entry.draft == draft && entry.expires > now)
            {
                return;
            }
            self.last_online
                .map_or(current.since + ONLINE_DELAY, |last| {
                    (last + ONLINE_SPACING).max(current.since + ONLINE_DELAY)
                })
        };
        if deadline > now {
            if self
                .wake_at
                .is_none_or(|wake| wake <= now || wake > deadline)
            {
                self.wake_at = Some(deadline);
                let waker = cx.waker.clone();
                ui.after(scope, deadline - now, move |_, _| waker.request_redraw());
            }
            return;
        }
        // `receive` gets called by the UI dispatcher, never by either worker.
        if current.local.is_none() {
            self.local_in_flight = true;
            let snapshot = self.snapshot.take();
            cx.task(
                ui,
                scope,
                async move {
                    let search = draft.clone();
                    let (snapshot, result) = tokio::task::spawn_blocking(move || {
                        let snapshot = snapshot
                            .filter(|snapshot| snapshot.revision == revision)
                            .unwrap_or_else(|| Snapshot {
                                revision,
                                titles: title_index::load()
                                    .into_iter()
                                    .map(IndexedTitle::new)
                                    .collect(),
                            });
                        let result = rank(&snapshot.titles, &search);
                        (Some(snapshot), result)
                    })
                    .await
                    .unwrap_or_default();
                    Outcome::Local(draft, revision, snapshot, result)
                },
                move |_, outcome| receive(outcome),
            );
        } else {
            self.online_in_flight = true;
            self.last_online = Some(now);
            cx.task(
                ui,
                scope,
                async move {
                    let result = anilist::title_suggestions(&draft.query, draft.kind).await;
                    let ttl = if result.is_ok() { 300 } else { 30 };
                    let mut rows = Vec::new();
                    let query = draft.query.to_lowercase();
                    for row in result.unwrap_or_default() {
                        let title = label(&row, draft.language);
                        if title.to_lowercase() != query && !rows.iter().any(|old| old == title) {
                            rows.push(title.to_owned());
                        }
                    }
                    Outcome::Online(OnlineEntry {
                        draft,
                        expires: Instant::now() + Duration::from_secs(ttl),
                        rows,
                    })
                },
                move |_, outcome| receive(outcome),
            );
        }
    }

    pub(in crate::yoru_frontend) fn receive(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Local(draft, revision, snapshot, local) => {
                self.local_in_flight = false;
                self.snapshot = snapshot;
                if let Some(current) = &mut self.current
                    && current.draft == draft
                    && current.revision == revision
                {
                    current.local = Some(local);
                }
            }
            Outcome::Online(entry) => {
                self.online_in_flight = false;
                self.online
                    .retain(|old| old.expires > Instant::now() && old.draft != entry.draft);
                self.online.push_back(entry);
                if self.online.len() > 64 {
                    self.online.pop_front();
                }
            }
        }
    }
}

pub(in crate::yoru_frontend) enum Outcome {
    Local(Draft, u64, Option<Snapshot>, Local),
    Online(OnlineEntry),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(name: &str, kind: MediaKind) -> CachedTitle {
        CachedTitle {
            id: 1,
            title: name.into(),
            title_english: None,
            title_romaji: None,
            title_native: None,
            synonyms: Vec::new(),
            media_type: kind,
            is_adult: false,
        }
    }

    fn draft(query: &str, kind: MediaKind) -> Draft {
        Draft {
            query: query.into(),
            kind,
            language: TitleLanguage::English,
            allow_adult: false,
        }
    }

    #[test]
    fn cached_ranking_respects_media_language_and_adult_visibility() {
        let mut alias = title("Sousou no Frieren", MediaKind::Anime);
        alias.title_english = Some("Beyond Journey’s End".into());
        alias.synonyms.push("Frieren: Beyond Journey’s End".into());
        let mut adult = title("Frieren: Adult", MediaKind::Anime);
        adult.is_adult = true;
        let anime = title("Frieren: Prelude", MediaKind::Anime);
        let manga = title("Frieren: Manga", MediaKind::Manga);
        let rows = [adult, alias, anime, manga].map(IndexedTitle::new);
        let mut search = draft("FRIE", MediaKind::Anime);
        assert_eq!(
            rank(&rows, &search).rows,
            ["Frieren: Prelude", "Beyond Journey’s End"]
        );
        search.kind = MediaKind::Manga;
        assert_eq!(rank(&rows, &search).rows, ["Frieren: Manga"]);
    }

    #[test]
    fn local_typo_is_suggested_but_an_exact_title_is_not() {
        let rows = [IndexedTitle::new(title("Frieren", MediaKind::Anime))];
        let correction = rank(&rows, &draft("Frierne", MediaKind::Anime));
        assert!(correction.correction);
        assert_eq!(correction.rows, ["Frieren"]);
        let exact = rank(&rows, &draft("Frieren", MediaKind::Anime));
        assert!(exact.exact);
        assert!(exact.rows.is_empty());
    }

    #[test]
    fn late_local_results_cannot_replace_a_new_draft_or_revision() {
        let revision = title_index::revision();
        let old = draft("Frierne", MediaKind::Anime);
        let current = draft("Frie", MediaKind::Anime);
        let local = || Local {
            rows: vec!["Frieren".into()],
            correction: true,
            exact: false,
        };
        let mut lookup = Lookup {
            current: Some(Current {
                draft: current.clone(),
                revision,
                since: Instant::now(),
                local: None,
            }),
            ..Default::default()
        };
        lookup.receive(Outcome::Local(old, revision, None, local()));
        lookup.receive(Outcome::Local(
            current.clone(),
            revision.wrapping_sub(1),
            None,
            local(),
        ));
        assert!(lookup.rows().is_none());
        lookup.receive(Outcome::Local(current, revision, None, local()));
        assert_eq!(lookup.rows().unwrap().1, ["Frieren"]);
    }

    #[test]
    fn late_online_results_only_apply_to_the_matching_draft_and_media() {
        let mut lookup = Lookup::default();
        let manga = draft("Trigu", MediaKind::Manga);
        lookup.current = Some(Current {
            draft: draft("Trigu", MediaKind::Anime),
            revision: 0,
            since: Instant::now(),
            local: Some(Local::default()),
        });
        lookup.receive(Outcome::Online(OnlineEntry {
            draft: manga.clone(),
            expires: Instant::now() + Duration::from_secs(1),
            rows: vec!["Trigun".into()],
        }));
        assert!(lookup.rows().is_none());
        let current = &mut lookup.current.as_mut().unwrap().draft;
        *current = Draft {
            query: "Frieren".into(),
            ..manga.clone()
        };
        assert!(lookup.rows().is_none());
        lookup.current.as_mut().unwrap().draft = Draft {
            allow_adult: true,
            ..manga.clone()
        };
        assert!(lookup.rows().is_none());
        lookup.current.as_mut().unwrap().draft = manga;
        assert_eq!(lookup.rows().unwrap().1, ["Trigun"]);
    }
}
