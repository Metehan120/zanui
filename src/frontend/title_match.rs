use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

use eframe::egui;
use tokio::{runtime::Runtime, sync::oneshot, task::JoinHandle};
use zanui::backend::{
    cache::{
        AnimePage, MediaKind,
        title_index::{self, CachedTitle},
    },
    library::Entry,
    settings::TitleLanguage,
};

use super::{
    List, Listing, MUTED, Zanui,
    data::{self, BrowseMedia},
    widgets,
};

// Short queries already match many titles; keep those literal. The upper
// bound keeps the edit-distance work and scratch space small on the UI thread.
const MAX_FUZZY_LEN: usize = 64;
const DISTANCE_COLUMNS: usize = MAX_FUZZY_LEN + 3;

pub(super) struct TypoQuery {
    chars: Vec<char>,
    limit: usize,
}

impl TypoQuery {
    pub(super) fn new(query: &str) -> Option<Self> {
        let chars: Vec<_> = query.chars().take(MAX_FUZZY_LEN + 1).collect();
        let limit = match chars.len() {
            4..=7 => 1,
            8..=MAX_FUZZY_LEN => 2,
            _ => return None,
        };
        Some(Self { chars, limit })
    }

    pub(super) fn distance(&self, title: &str) -> Option<usize> {
        let mut word_start = true;
        let mut best = None;
        for (index, ch) in title.char_indices() {
            if word_start && ch.is_alphanumeric() {
                if let Some(distance) = self.prefix_distance(&title[index..]) {
                    best = Some(best.map_or(distance, |old: usize| old.min(distance)));
                    if best == Some(0) {
                        break;
                    }
                }
            }
            word_start = !ch.is_alphanumeric();
        }
        best
    }

    // Compare against plausible prefix lengths at a word start. Adjacent
    // transpositions cost one edit, and only cells inside the edit band matter.
    fn prefix_distance(&self, title: &str) -> Option<usize> {
        let length = self.chars.len();
        let mut chars = ['\0'; DISTANCE_COLUMNS - 1];
        let mut count = 0;
        for ch in title.chars().take(length + self.limit) {
            chars[count] = ch;
            count += 1;
        }
        if count < length - self.limit {
            return None;
        }

        let outside = self.limit + 1;
        let mut older = [outside; DISTANCE_COLUMNS];
        let mut previous = older;
        for (j, cell) in previous[..=self.limit].iter_mut().enumerate() {
            *cell = j;
        }
        for (i, &ch) in self.chars.iter().enumerate() {
            let row = i + 1;
            let mut current = [outside; DISTANCE_COLUMNS];
            if row <= self.limit {
                current[0] = row;
            }
            for j in row.saturating_sub(self.limit).max(1)..=(row + self.limit).min(count) {
                current[j] = (previous[j] + 1)
                    .min(current[j - 1] + 1)
                    .min(previous[j - 1] + usize::from(ch != chars[j - 1]));
                if i > 0 && j > 1 && ch == chars[j - 2] && self.chars[i - 1] == chars[j - 1] {
                    current[j] = current[j].min(older[j - 2] + 1);
                }
            }
            older = previous;
            previous = current;
        }
        previous[length - self.limit..=count]
            .iter()
            .copied()
            .min()
            .filter(|&distance| distance <= self.limit)
    }
}

pub(super) fn literal_rank(query: &str, key: &str, aliases: &[String]) -> Option<usize> {
    if key.starts_with(query) {
        Some(0)
    } else if key.contains(query) {
        Some(1)
    } else if aliases.iter().any(|alias| alias.contains(query)) {
        Some(2)
    } else {
        None
    }
}

pub(super) fn typo_distance(typo: &TypoQuery, key: &str, aliases: &[String]) -> Option<usize> {
    std::iter::once(key)
        .chain(aliases.iter().map(String::as_str))
        .filter_map(|candidate| typo.distance(candidate))
        .min()
}

pub(super) fn title_aliases<'a>(
    title: &str,
    aliases: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    aliases
        .into_iter()
        .filter(|alias| *alias != title)
        .map(str::to_lowercase)
        .collect()
}

pub(super) fn other_media(media: BrowseMedia) -> BrowseMedia {
    match media {
        BrowseMedia::Anime => BrowseMedia::Manga,
        BrowseMedia::Manga => BrowseMedia::Anime,
    }
}

pub(super) struct TitleQuery {
    text: String,
    typo: Option<TypoQuery>,
}

impl TitleQuery {
    pub(super) fn new(input: &str) -> Self {
        let text = input.trim().to_lowercase();
        let typo = TypoQuery::new(&text);
        Self { text, typo }
    }

    /// Literal matches have rank zero; approximate hits are ordered by edit count.
    pub(super) fn entry_rank(&self, entry: &Entry) -> Option<usize> {
        if self.text.is_empty() {
            return Some(0);
        }
        let mut best = None;
        for title in [
            Some(entry.title.as_str()),
            entry.title_english.as_deref(),
            entry.title_romaji.as_deref(),
            entry.title_native.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            let key = title.to_lowercase();
            if key.contains(&self.text) {
                return Some(0);
            }
            if let Some(distance) = self.typo.as_ref().and_then(|typo| typo.distance(&key)) {
                best = Some(best.map_or(distance, |old: usize| old.min(distance)));
            }
        }
        best
    }
}

type Score<T> = (usize, usize, T, usize);

#[derive(Clone, Default)]
pub(super) struct Corrections {
    best: [Option<Score<String>>; 2],
}

impl Corrections {
    pub(super) fn labels(self) -> [Option<String>; 2] {
        self.best
            .map(|candidate| candidate.map(|(_, _, label, _)| label))
    }
}

struct TitleRef<'a> {
    id: usize,
    name: &'a str,
    english: Option<&'a str>,
    romaji: Option<&'a str>,
    native: Option<&'a str>,
    synonyms: &'a [String],
    media: MediaKind,
}

fn rank_corrections<'a>(
    titles: impl IntoIterator<Item = TitleRef<'a>>,
    query: &str,
    typo: &TypoQuery,
    language: TitleLanguage,
    preferred: BrowseMedia,
    skip: [bool; 2],
) -> Corrections {
    let mut best: [Option<Score<&str>>; 2] = [None, None];
    let mut literal = skip;
    for title in titles {
        let slot = usize::from(BrowseMedia::from(title.media) != preferred);
        if literal[slot] {
            continue;
        }
        let name = title.name;
        let label = language.select(name, title.english, title.romaji, title.native);
        let mut distance = None;
        for name in [Some(name), title.english, title.romaji, title.native]
            .into_iter()
            .flatten()
            .chain(title.synonyms.iter().map(String::as_str))
        {
            let key = name.to_lowercase();
            if key.contains(query) {
                literal[slot] = true;
                best[slot] = None;
                break;
            }
            if let Some(edits) = typo.distance(&key) {
                distance = Some(distance.map_or(edits, |old: usize| old.min(edits)));
            }
        }
        if !literal[slot]
            && let Some(edits) = distance
        {
            let score = (edits, label.len(), label, title.id);
            if best[slot].is_none_or(|old| score < old) {
                best[slot] = Some(score);
            }
        }
    }
    Corrections {
        best: best
            .map(|score| score.map(|(edits, len, label, id)| (edits, len, label.to_owned(), id))),
    }
}

impl<'a> TitleRef<'a> {
    fn page(page: &'a AnimePage) -> Option<Self> {
        Some(Self {
            id: page.id,
            name: &page.title,
            english: page.title_english.as_deref(),
            romaji: page.title_romaji.as_deref(),
            native: page.title_native.as_deref(),
            synonyms: &page.synonyms,
            media: page.media_type?,
        })
    }

    fn cached(row: &'a CachedTitle) -> Self {
        Self {
            id: row.id,
            name: &row.title,
            english: row.title_english.as_deref(),
            romaji: row.title_romaji.as_deref(),
            native: row.title_native.as_deref(),
            synonyms: &row.synonyms,
            media: row.media_type,
        }
    }

    fn label(&self, language: TitleLanguage) -> &'a str {
        language.select(self.name, self.english, self.romaji, self.native)
    }

    fn names(&self) -> impl Iterator<Item = &'a str> + use<'a> {
        [Some(self.name), self.english, self.romaji, self.native]
            .into_iter()
            .flatten()
            .chain(self.synonyms.iter().map(String::as_str))
    }
}

#[cfg(test)]
pub(super) fn corrections<'a>(
    known_titles: impl IntoIterator<Item = &'a AnimePage>,
    query: &str,
    typo: &TypoQuery,
    language: TitleLanguage,
    preferred: BrowseMedia,
) -> Corrections {
    rank_corrections(
        known_titles.into_iter().filter_map(TitleRef::page),
        query,
        typo,
        language,
        preferred,
        [false; 2],
    )
}

const MAX_COMPLETIONS: usize = 5;
const TYPO_DELAY: Duration = Duration::from_millis(100);

struct TitleSnapshot {
    titles: Vec<CachedTitle>,
    keys: Vec<(String, usize)>,
}

impl TitleSnapshot {
    fn new(titles: Vec<CachedTitle>) -> Self {
        let mut keys: Vec<_> = titles
            .iter()
            .enumerate()
            .flat_map(|(index, title)| {
                TitleRef::cached(title)
                    .names()
                    .map(move |name| (name.to_lowercase(), index))
            })
            .collect();
        keys.sort_unstable();
        keys.dedup();
        Self { titles, keys }
    }
}

#[derive(Default)]
pub(super) struct Suggestions {
    pub(super) literal: [Vec<String>; 2],
    pub(super) typos: [Option<String>; 2],
}

type LiteralMatches = ([Vec<String>; 2], [bool; 2]);

fn literal_matches<'a>(
    snapshot: Option<&'a TitleSnapshot>,
    live: &'a [Arc<AnimePage>],
    query: &str,
    scope: DiskScope,
    scan_disk: bool,
) -> LiteralMatches {
    let mut exact = [false; 2];
    let mut best: [Vec<(u8, usize, &str)>; 2] = Default::default();

    let mut consider = |title: TitleRef<'a>, alias_prefix: bool| {
        let slot = usize::from(BrowseMedia::from(title.media) != scope.preferred);
        if slot == 1 && !scope.both_media {
            return;
        }
        let label = title.label(scope.language);
        let key = label.to_lowercase();
        if key == query {
            exact[slot] = true;
            return;
        }
        if label.is_empty() {
            return;
        }
        let rank = if key.starts_with(query) {
            0
        } else if alias_prefix {
            1
        } else if key.contains(query) {
            2
        } else {
            3
        };
        let score = (rank, label.len(), label);
        let rows = &mut best[slot];
        if let Some(index) = rows.iter().position(|old| old.2 == label) {
            if rows[index] <= score {
                return;
            }
            rows.remove(index);
        }
        let index = rows.partition_point(|old| *old < score);
        if index < MAX_COMPLETIONS {
            if rows.len() == MAX_COMPLETIONS {
                rows.pop();
            }
            rows.insert(index, score);
        }
    };
    if let Some(snapshot) = snapshot {
        // The UI only visits the sorted prefix range. The wider scan uses the
        // same pre-normalized keys on a blocking worker.
        let start = if scan_disk {
            0
        } else {
            snapshot
                .keys
                .partition_point(|(key, _)| key.as_str() < query)
        };
        for (key, index) in &snapshot.keys[start..] {
            let prefix = key.starts_with(query);
            if !prefix {
                if !scan_disk {
                    break;
                }
                if !key.contains(query) {
                    continue;
                }
            }
            let row = &snapshot.titles[*index];
            if scope.allow_adult || !row.is_adult {
                consider(TitleRef::cached(row), prefix);
            }
        }
    }
    for page in live {
        if !(scope.allow_adult || page.is_adult != Some(true)) {
            continue;
        }
        if let Some(row) = TitleRef::page(page) {
            let mut contains = false;
            let prefix = row.names().any(|name| {
                let key = name.to_lowercase();
                contains |= key.contains(query);
                key.starts_with(query)
            });
            if contains {
                consider(row, prefix);
            }
        }
    }
    (
        best.map(|rows| {
            rows.into_iter()
                .map(|(_, _, label)| label.to_owned())
                .collect()
        }),
        exact,
    )
}

#[derive(Default)]
pub(super) struct DiskTitles {
    active: bool,
    pending: Option<(u64, oneshot::Receiver<Arc<TitleSnapshot>>)>,
    loaded: Option<u64>,
    snapshot: Option<Arc<TitleSnapshot>>,
    version: u64,
}

impl DiskTitles {
    #[cfg(test)]
    pub(super) fn from_snapshot(titles: Vec<CachedTitle>) -> Self {
        Self {
            snapshot: Some(Arc::new(TitleSnapshot::new(titles))),
            ..Default::default()
        }
    }

    pub(super) fn start(&mut self) {
        self.active = true;
    }

    pub(super) fn invalidate(&mut self) {
        self.pending = None;
        self.loaded = None;
        self.snapshot = None;
        self.version = self.version.wrapping_add(1);
    }

    pub(super) fn poll(&mut self, ctx: &egui::Context, runtime: &Runtime) {
        if !self.active {
            return;
        }
        if let Some((revision, pending)) = &mut self.pending {
            match pending.try_recv() {
                Ok(titles) => {
                    self.snapshot = Some(titles);
                    self.version = self.version.wrapping_add(1);
                }
                Err(oneshot::error::TryRecvError::Empty) => return,
                Err(oneshot::error::TryRecvError::Closed) => {}
            }
            self.loaded = Some(*revision);
            self.pending = None;
        }
        let revision = title_index::revision();
        if self.loaded != Some(revision) {
            let (send, receive) = oneshot::channel();
            self.pending = Some((revision, receive));
            let ctx = ctx.clone();
            runtime.spawn_blocking(move || {
                let _ = send.send(Arc::new(TitleSnapshot::new(title_index::load())));
                ctx.request_repaint();
            });
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct DiskScope {
    version: u64,
    language: TitleLanguage,
    preferred: BrowseMedia,
    allow_adult: bool,
    both_media: bool,
}

struct LookupState {
    scope: DiskScope,
    stamp: ListingsStamp,
    input: String,
    normalized: String,
    suggestions: Suggestions,
    exact: [bool; 2],
    fallback: Option<(Instant, Option<TypoQuery>, Vec<Arc<AnimePage>>, bool)>,
}

struct LookupResult {
    literal: Option<LiteralMatches>,
    typos: [Option<String>; 2],
}

#[derive(Default)]
pub(super) struct DiskLookup {
    state: Option<LookupState>,
    pending: Option<(u64, oneshot::Receiver<LookupResult>)>,
    token: u64,
}

impl DiskLookup {
    pub(super) fn suggestions(
        &mut self,
        ctx: &egui::Context,
        runtime: &Runtime,
        titles: &DiskTitles,
        input: &str,
        language: TitleLanguage,
        preferred: BrowseMedia,
        allow_adult: bool,
        both_media: bool,
        stamp: ListingsStamp,
        live: impl FnOnce() -> Vec<Arc<AnimePage>>,
    ) -> (u64, &Suggestions, bool) {
        let scope = DiskScope {
            version: titles.version,
            language,
            preferred,
            allow_adult,
            both_media,
        };
        let input = input.trim();
        if self
            .state
            .as_ref()
            .is_none_or(|old| old.scope != scope || old.input != input || old.stamp != stamp)
        {
            let normalized = input.to_lowercase();
            let mut suggestions = Suggestions::default();
            let mut fallback = None;
            let mut exact = [false; 2];
            if input.chars().take(2).count() == 2 {
                let live = live();
                (suggestions.literal, exact) =
                    literal_matches(titles.snapshot.as_deref(), &live, &normalized, scope, false);
                let scan_disk = titles.snapshot.as_ref().is_some_and(|s| !s.keys.is_empty());
                let typo = TypoQuery::new(&normalized);
                if scan_disk
                    || (!live.is_empty()
                        && typo.is_some()
                        && !skip_typos(&suggestions.literal, both_media)
                            .into_iter()
                            .all(|skip| skip))
                {
                    let delay = if scan_disk
                        && (typo.is_none()
                            || skip_typos(&suggestions.literal, both_media)
                                .into_iter()
                                .all(|skip| skip))
                    {
                        Duration::ZERO
                    } else {
                        TYPO_DELAY
                    };
                    fallback = Some((Instant::now() + delay, typo, live, scan_disk));
                }
            }
            self.token = self.token.wrapping_add(1);
            self.state = Some(LookupState {
                scope,
                stamp,
                input: input.to_owned(),
                normalized,
                suggestions,
                exact,
                fallback,
            });
        }
        let state = self.state.as_mut().unwrap();
        if let Some((token, pending)) = &mut self.pending {
            match pending.try_recv() {
                Ok(result) => {
                    if *token == self.token {
                        if let Some((literal, exact)) = result.literal {
                            state.suggestions.literal = literal;
                            state.exact = exact;
                        }
                        state.suggestions.typos = result.typos;
                        self.token = self.token.wrapping_add(1);
                    }
                    self.pending = None;
                }
                Err(oneshot::error::TryRecvError::Empty) => {}
                Err(oneshot::error::TryRecvError::Closed) => self.pending = None,
            }
        }
        if self.pending.is_none()
            && let Some((deadline, _, _, _)) = state.fallback.as_ref()
        {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if !remaining.is_zero() {
                ctx.request_repaint_after(remaining);
            } else {
                let (_, typo, live, scan_disk) = state.fallback.take().unwrap();
                let (send, receive) = oneshot::channel();
                self.pending = Some((self.token, receive));
                let snapshot = titles.snapshot.clone();
                let query = state.normalized.clone();
                let fast_skip = skip_typos(&state.suggestions.literal, both_media);
                let ctx = ctx.clone();
                runtime.spawn_blocking(move || {
                    if !send.is_closed() {
                        let literal = scan_disk.then(|| {
                            literal_matches(snapshot.as_deref(), &live, &query, scope, true)
                        });
                        let skip = literal
                            .as_ref()
                            .map_or(fast_skip, |(rows, _)| skip_typos(rows, both_media));
                        let typos = if let Some(typo) = typo
                            && !skip.into_iter().all(|skip| skip)
                        {
                            let disk = snapshot
                                .iter()
                                .flat_map(|s| &s.titles)
                                .filter(|row| allow_adult || !row.is_adult)
                                .map(TitleRef::cached);
                            let live = live
                                .iter()
                                .filter(|page| allow_adult || page.is_adult != Some(true))
                                .filter_map(|page| TitleRef::page(page));
                            rank_corrections(
                                live.chain(disk),
                                &query,
                                &typo,
                                language,
                                preferred,
                                skip,
                            )
                            .labels()
                        } else {
                            [None, None]
                        };
                        let _ = send.send(LookupResult { literal, typos });
                    }
                    ctx.request_repaint();
                });
            }
        }
        let settled_miss = state.fallback.is_none()
            && !self
                .pending
                .as_ref()
                .is_some_and(|(token, _)| *token == self.token)
            && !state.exact[0];
        (self.token, &state.suggestions, settled_miss)
    }
}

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
pub(super) struct OnlineTitles {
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
    pub(super) fn invalidate(&mut self) {
        if let Some((_, task, _)) = self.pending.take() {
            task.abort();
        }
        self.draft = None;
        self.cache.clear();
    }

    pub(super) fn disarm(&mut self, id: egui::Id) {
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

    pub(super) fn result(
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
        // Wait for the first local snapshot before sending anything. The empty
        // app used by UI tests likewise never starts network autocomplete.
        if !titles.active || titles.loaded.is_none() {
            return None;
        }
        if self
            .draft
            .as_ref()
            .is_none_or(|(owner, old, _)| *owner != id || old.0 != media || old.1 != query)
        {
            self.draft = Some((id, (media, query.to_owned()), now + ONLINE_DELAY));
        }
        if self.pending.is_none() {
            let deadline = self.draft.as_ref().unwrap().2;
            let deadline = self
                .last_request
                .map_or(deadline, |last| deadline.max(last + ONLINE_SPACING));
            if deadline > now {
                ctx.request_repaint_after(deadline - now);
            } else {
                let query = query.to_owned();
                let request = query.clone();
                let (send, receiver) = oneshot::channel();
                let ctx = ctx.clone();
                let task = runtime.spawn(async move {
                    let kind = match media {
                        BrowseMedia::Anime => MediaKind::Anime,
                        BrowseMedia::Manga => MediaKind::Manga,
                    };
                    let _ =
                        send.send(zanui::backend::anilist::title_suggestions(&request, kind).await);
                    ctx.request_repaint();
                });
                self.pending = Some(((media, query), task, receiver));
                self.last_request = Some(now);
            }
        }
        None
    }
}

fn skip_typos(rows: &[Vec<String>; 2], both_media: bool) -> [bool; 2] {
    [!rows[0].is_empty(), !both_media || !rows[1].is_empty()]
}

const SUGGESTION_LISTS: [List; 8] = [
    List::Trending,
    List::Popular,
    List::Upcoming,
    List::Discover,
    List::Search,
    List::Recommendations,
    List::Prequels,
    List::Sequels,
];

type ListingStamp = (u64, usize, Option<Instant>);
pub(super) type ListingsStamp = [ListingStamp; SUGGESTION_LISTS.len()];

pub(super) fn listings_stamp(listings: &HashMap<List, Listing>) -> ListingsStamp {
    SUGGESTION_LISTS.map(|list| {
        let listing = &listings[&list];
        (
            listing.generation,
            listing.items.len(),
            listing.refreshed_at,
        )
    })
}

pub(super) fn consume_plain_key(input: &mut egui::InputState, key: egui::Key) -> bool {
    let Some(index) = input.events.iter().position(|event| {
        matches!(event,
            egui::Event::Key { key: pressed_key, pressed: true, modifiers, .. }
                if *pressed_key == key && !modifiers.any()
        )
    }) else {
        return false;
    };
    input.events.remove(index);
    true
}

pub(super) fn keep_completion_focus(ctx: &egui::Context, id: egui::Id) {
    ctx.memory_mut(|memory| {
        memory.set_focus_lock_filter(
            id,
            egui::EventFilter {
                tab: true,
                horizontal_arrows: true,
                vertical_arrows: true,
                ..Default::default()
            },
        )
    });
}

pub(super) fn move_completion_caret(ctx: &egui::Context, id: egui::Id, text: &str) {
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let cursor = egui::text::CCursor::new(egui::text::CharIndex(text.chars().count()));
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(cursor)));
    state.store(ctx, id);
    ctx.request_repaint();
}

impl Zanui {
    pub(super) fn title_suggestion_popup(
        &mut self,
        input: &egui::Response,
        media: BrowseMedia,
        submit: bool,
    ) -> bool {
        let popup = egui::Popup::from_response(input);
        let id = popup.get_id();
        let ctx = &input.ctx;
        let open = egui::Popup::is_id_open(ctx, id);
        let selection_id = id.with("keyboard-selection");
        let armed_id = id.with("pending-suggestion");
        let selection = (open && !input.changed())
            .then(|| ctx.data(|data| data.get_temp::<String>(selection_id)))
            .flatten();
        if submit || self.quick_switcher.is_some() || self.refreshing_cache {
            let keyboard_submit = submit
                && input.lost_focus()
                && ctx.input(|input| input.key_pressed(egui::Key::Enter));
            self.online_titles.disarm(id);
            ctx.data_mut(|data| data.remove::<bool>(armed_id));
            egui::Popup::close_id(ctx, id);
            if keyboard_submit
                && !self.refreshing_cache
                && let Some(correction) = selection
            {
                self.query = correction;
                return true;
            }
            return false;
        }
        if !input.has_focus() && !open {
            self.online_titles.disarm(id);
            ctx.data_mut(|data| data.remove::<bool>(armed_id));
            return false;
        }
        if input.changed() || input.gained_focus() {
            ctx.data_mut(|data| data.insert_temp(armed_id, true));
        }
        let language = data::title_language(ctx);
        let (_, suggestions, settled_miss) = self.disk_title_lookup.suggestions(
            ctx,
            &self.runtime,
            &self.disk_titles,
            &self.query,
            language,
            media,
            self.workspace.enable_hentai && self.search_filters.include_adult,
            false,
            listings_stamp(&self.listings),
            || {
                SUGGESTION_LISTS
                    .into_iter()
                    .flat_map(|list| &self.listings[&list].items)
                    .filter(|page| page.media_type.map(BrowseMedia::from) == Some(media))
                    .cloned()
                    .collect()
            },
        );
        let has_literal = !suggestions.literal[0].is_empty();
        let local_rows = if has_literal {
            suggestions.literal[0].as_slice()
        } else {
            suggestions.typos[0].as_slice()
        };
        let armed = ctx.data(|data| data.get_temp::<bool>(armed_id).unwrap_or(false));
        let online_rows =
            if settled_miss && local_rows.is_empty() && (open || (armed && input.has_focus())) {
                self.online_titles
                    .result(
                        ctx,
                        &self.runtime,
                        &self.disk_titles,
                        id,
                        &self.query,
                        language,
                        media,
                    )
                    .map(|(_, rows)| rows)
            } else {
                self.online_titles.disarm(id);
                None
            };
        let rows = online_rows.unwrap_or(local_rows);
        if rows.is_empty() {
            if open && input.has_focus() {
                // A refreshed snapshot can temporarily remove a visible suggestion.
                ctx.data_mut(|data| data.insert_temp(armed_id, true));
            }
            egui::Popup::close_id(ctx, id);
            return false;
        }
        let mut selected = selection
            .as_ref()
            .and_then(|label| rows.iter().position(|row| row == label));
        if open && input.has_focus() {
            let (tab, up, down) = ctx.input_mut(|input| {
                (
                    consume_plain_key(input, egui::Key::Tab),
                    consume_plain_key(input, egui::Key::ArrowUp),
                    consume_plain_key(input, egui::Key::ArrowDown),
                )
            });
            if tab {
                self.query = rows[selected.unwrap_or(0)].clone();
                self.online_titles.disarm(id);
                move_completion_caret(ctx, input.id, &self.query);
                egui::Popup::close_id(ctx, id);
                return false;
            }
            if up {
                selected = Some(selected.map_or(rows.len() - 1, |index| {
                    (index + rows.len() - 1) % rows.len()
                }));
            } else if down {
                selected = Some(selected.map_or(0, |index| (index + 1) % rows.len()));
            }
        }
        // Do not reopen on every repaint after the user dismisses it.
        if armed {
            ctx.data_mut(|data| data.remove::<bool>(armed_id));
        }
        let open_command = (!open && armed).then_some(egui::SetOpenCommand::Bool(true));
        let width = (input.rect.width() - 20.0)
            .clamp(190.0, 410.0)
            .min((ctx.content_rect().width() - 28.0).max(1.0));
        let popup = popup
            .open_memory(open_command)
            .gap(5.0)
            .width(width)
            .frame(widgets::panel().inner_margin(10))
            .show(|ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 3.0;
                let heading = if online_rows.is_some() {
                    "AniList suggestions"
                } else if has_literal {
                    "Cached titles"
                } else {
                    "Did you mean? · Cached title"
                };
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(heading)
                            .size(11.0)
                            .strong()
                            .color(MUTED()),
                    )
                    .truncate(),
                );
                let mut clicked = None;
                for (index, title) in rows.iter().enumerate() {
                    if widgets::picker_row(
                        ui,
                        title,
                        widgets::Icon::Search,
                        selected == Some(index),
                    )
                    .clicked()
                    {
                        clicked = Some(index);
                    }
                }
                ui.add_space(2.0);
                widgets::divider(ui);
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    widgets::key_hint(ui, "↑ ↓", "Select");
                    widgets::key_hint(ui, "Tab", "Fill");
                });
                clicked
            });
        if egui::Popup::is_id_open(ctx, id) {
            keep_completion_focus(ctx, input.id);
            ctx.data_mut(|data| {
                if let Some(index) = selected {
                    data.insert_temp(selection_id, rows[index].clone());
                } else {
                    data.remove::<String>(selection_id);
                }
            });
        }
        if let Some(index) = popup.and_then(|response| response.inner) {
            self.query = rows[index].clone();
            ctx.memory_mut(|memory| memory.surrender_focus(input.id));
            egui::Popup::close_id(ctx, id);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod online_tests {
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
