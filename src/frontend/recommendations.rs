//! Seeded genre recommendations for Anime Home, with AniList discovery and a cache fallback.

use crate::frontend::i18n::tr;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{Duration, Instant},
};

use anilist_moe::{
    endpoints::media::FetchMediaOptions,
    enums::media::{MediaSort, MediaType},
};
use eframe::egui::{self, RichText};
use tokio::sync::oneshot;
use xxhash_rust::const_xxh64::xxh64;
use zanui::backend::{
    anilist::ANILIST_CLIENT,
    cache::{AnimePage, MediaKind, recommendation_candidates, storage::now},
    library::{Library, ListStatus},
};

use super::{MUTED, Zanui, preview::NavigationResponse, widgets};

const REFRESH_INTERVAL: Duration = Duration::from_secs(600);
const PICK_COUNT: usize = 10;
const DISCOVERY_PAGES: i32 = 5;

struct RefreshResult {
    picks: Vec<Pick>,
    notice: Option<String>,
}

fn discovery_options(genre: String, page: i32) -> FetchMediaOptions<'static> {
    FetchMediaOptions {
        media_type: Some(MediaType::Anime),
        is_adult: Some(false),
        sort: Some(vec![MediaSort::TrendingDesc].into()),
        genre: Some(genre.into()),
        page: Some(page),
        per_page: Some(24),
        ..Default::default()
    }
}

#[derive(Default)]
pub(super) struct Recommendations {
    owner: Option<u32>,
    seed: u64,
    refresh_at: Option<Instant>,
    pending: Option<oneshot::Receiver<RefreshResult>>,
    discovery_cursor: Option<(String, i32)>,
    picks: Vec<Pick>,
    error: Option<String>,
    has_taste: bool,
}

struct Pick {
    page: Arc<AnimePage>,
}

fn genres(values: &[String]) -> BTreeSet<String> {
    values
        .iter()
        .map(|genre| genre.trim().to_ascii_lowercase())
        .filter(|genre| !genre.is_empty())
        .collect()
}

fn taste(library: &Library) -> BTreeMap<String, u64> {
    let mut profile = BTreeMap::<String, u64>::new();
    for entry in &library.entries {
        if entry.is_manga()
            || entry.status == ListStatus::Dropped
            || (!entry.favorite
                && entry.progress == 0
                && !matches!(entry.status, ListStatus::Completed | ListStatus::Repeating))
        {
            continue;
        }
        if !entry.favorite && entry.score > 0.0 && entry.score < 5.0 {
            continue;
        }
        let weight =
            1 + u64::from(matches!(
                entry.status,
                ListStatus::Completed | ListStatus::Repeating
            )) + 2 * u64::from(entry.score >= 8.0)
                + 4 * u64::from(entry.favorite);
        for genre in genres(&entry.genres) {
            *profile.entry(genre).or_default() += weight;
        }
    }
    profile
}

fn rank(
    pages: Vec<AnimePage>,
    profile: &BTreeMap<String, u64>,
    in_library: &BTreeSet<u32>,
    previous: &BTreeSet<usize>,
    seed: u64,
) -> Vec<Pick> {
    let mut seen = BTreeSet::new();
    let mut candidates = Vec::new();
    for page in pages {
        let Ok(id) = u32::try_from(page.id) else {
            continue;
        };
        if id == 0
            || in_library.contains(&id)
            || page.media_type != Some(MediaKind::Anime)
            || page.is_adult != Some(false)
            || !seen.insert(id)
        {
            continue;
        }
        let mut matched: Vec<_> = genres(&page.genres)
            .iter()
            .filter_map(|genre| profile.get(genre).copied())
            .collect();
        matched.sort_unstable_by(|a, b| b.cmp(a));
        let affinity: u64 = matched.into_iter().take(3).sum();
        if affinity == 0 {
            continue;
        }
        let jitter = xxh64(&id.to_le_bytes(), seed) % 51;
        let multiplier = if previous.contains(&page.id) { 75 } else { 100 };
        let score = u128::from(affinity) * u128::from(100 + jitter) * multiplier;
        candidates.push((
            score,
            Pick {
                page: Arc::new(page),
            },
        ));
    }
    candidates.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.page.id.cmp(&b.1.page.id)));
    candidates
        .into_iter()
        .take(PICK_COUNT)
        .map(|(_, pick)| pick)
        .collect()
}

fn finish_refresh(
    fetched: Result<Vec<AnimePage>, String>,
    cached: Result<Vec<AnimePage>, String>,
    profile: &BTreeMap<String, u64>,
    in_library: &BTreeSet<u32>,
    previous: &BTreeSet<usize>,
    seed: u64,
) -> RefreshResult {
    // Put the current response first so its metadata wins when IDs overlap.
    let (mut pages, fetch_error) = match fetched {
        Ok(pages) => (pages, None),
        Err(error) => (Vec::new(), Some(error)),
    };
    let cache_error = match cached {
        Ok(cached) => {
            pages.extend(cached);
            None
        }
        Err(error) => Some(error),
    };
    let picks = rank(pages, profile, in_library, previous, seed);
    let notice = match (fetch_error, cache_error) {
        (Some(network), Some(cache)) => Some(
            tr!(couldn_t_refresh_recommendations_anilist_network_cache; network = network, cache = cache),
        ),
        (Some(error), None) if picks.is_empty() => {
            Some(tr!(couldn_t_reach_anilist_and_found_no; error = error))
        }
        (Some(error), None) => {
            Some(tr!(couldn_t_reach_anilist_showing_cached_picks; error = error))
        }
        (None, Some(error)) if picks.is_empty() => {
            Some(tr!(no_matching_titles_in_the_new_batch; error = error))
        }
        _ => None,
    };
    RefreshResult { picks, notice }
}

impl Recommendations {
    fn due(&self, clock: Instant) -> bool {
        self.pending.is_none() && self.refresh_at.is_none_or(|deadline| clock >= deadline)
    }

    fn poll(&mut self) {
        let Some(pending) = &mut self.pending else {
            return;
        };
        let result = match pending.try_recv() {
            Ok(result) => result,
            Err(oneshot::error::TryRecvError::Empty) => return,
            Err(oneshot::error::TryRecvError::Closed) => RefreshResult {
                picks: Vec::new(),
                notice: Some(tr!(recommendation_task_stopped_try_refreshing_again).into()),
            },
        };
        self.pending = None;
        self.refresh_at = Some(Instant::now() + REFRESH_INTERVAL);
        if !result.picks.is_empty() || result.notice.is_none() {
            self.picks = result.picks;
        }
        self.error = result.notice;
    }

    fn refresh(
        &mut self,
        library: &Library,
        runtime: &tokio::runtime::Runtime,
        ctx: &egui::Context,
        clock: Instant,
    ) {
        if self.pending.is_some() {
            return;
        }
        self.refresh_at = Some(clock + REFRESH_INTERVAL);
        self.error = None;
        let profile = taste(library);
        self.has_taste = !profile.is_empty();
        if !self.has_taste {
            self.picks.clear();
            return;
        }
        let options = {
            let Some((key, _)) = profile.iter().max_by_key(|(_, weight)| *weight) else {
                return;
            };
            let Some(genre) = library
                .entries
                .iter()
                .filter(|entry| !entry.is_manga())
                .flat_map(|entry| &entry.genres)
                .map(|genre| genre.trim())
                .find(|genre| genre.eq_ignore_ascii_case(key))
            else {
                return;
            };
            let page = self
                .discovery_cursor
                .as_ref()
                .filter(|(previous, _)| previous == genre)
                .map_or(1, |(_, page)| page % DISCOVERY_PAGES + 1);
            self.discovery_cursor = Some((genre.to_owned(), page));
            discovery_options(genre.to_owned(), page)
        };
        let in_library = library.entries.iter().map(|entry| entry.media_id).collect();
        let previous = self.picks.iter().map(|pick| pick.page.id).collect();
        self.seed = self.seed.wrapping_add(1);
        let seed = xxh64(&self.seed.to_le_bytes(), now() / REFRESH_INTERVAL.as_secs());
        let (mut send, receive) = oneshot::channel();
        self.pending = Some(receive);

        let ctx = ctx.clone();
        runtime.spawn(async move {
            let load = async {
                let fetched =
                    super::request_timeout::run_background(ANILIST_CLIENT.refresh_media(&options))
                        .await
                        .map(|page| page.items);
                let cached = recommendation_candidates().await;
                finish_refresh(fetched, cached, &profile, &in_library, &previous, seed)
            };
            let result = tokio::select! {
                result = load => result,
                _ = send.closed() => return,
            };
            let _ = send.send(result);
            ctx.request_repaint();
        });
    }
}

impl Zanui {
    pub(super) fn home_recommendations_visible(&self) -> bool {
        self.workspace.ready
            && !self.refreshing_cache
            && self.recommendations.owner == self.workspace.library.owner_id
            && self.recommendations.has_taste
    }

    pub(super) fn home_recommendations(&mut self, ui: &mut egui::Ui) {
        if self.refreshing_cache || !self.workspace.ready {
            return;
        }
        let clock = Instant::now();
        let state = &mut self.recommendations;
        let library = &self.workspace.library;
        if state.owner != library.owner_id {
            *state = Recommendations {
                owner: library.owner_id,
                ..Default::default()
            };
        }
        state.poll();
        if state.due(clock) {
            state.refresh(library, &self.runtime, ui.ctx(), clock);
        }
        if !state.has_taste {
            return;
        }
        super::jumps::anchor(ui, super::jumps::Jump::HomeRecommendations);
        ui.horizontal_wrapped(|ui| {
            ui.heading(RichText::new(tr!(recommended_for_you)).size(23.0));
            if ui
                .add_enabled_ui(state.pending.is_none(), |ui| {
                    widgets::secondary(ui, tr!(refresh_picks))
                })
                .inner
                .on_hover_text(tr!(fetch_more_anime_from_anilist_using_one))
                .clicked()
            {
                state.refresh(library, &self.runtime, ui.ctx(), clock);
            }
            if state.pending.is_some() {
                ui.spinner();
            }
        });
        ui.label(
            RichText::new(tr!(anime_that_match_your_favorite_genres_refreshed)).color(MUTED()),
        );
        ui.add_space(18.0);
        if let Some(deadline) = state.refresh_at.filter(|_| state.pending.is_none()) {
            ui.ctx()
                .request_repaint_after(deadline.saturating_duration_since(clock));
        }
        if let Some(error) = &state.error {
            let message = error.lines().next().unwrap_or(error);
            ui.label(RichText::new(message).color(MUTED()))
                .on_hover_text(error);
        }
        let picks: Vec<_> = state
            .picks
            .iter()
            .filter(|pick| library.entry(pick.page.id as u32).is_none())
            .collect();
        if picks.is_empty() {
            if state.error.is_none() {
                let message = if state.pending.is_some() {
                    tr!(fetching_anime_from_anilist)
                } else {
                    tr!(no_matching_anime_yet_try_refresh_picks)
                };
                ui.label(RichText::new(message).color(MUTED()));
            }
            return;
        }
        let pages: Vec<_> = picks.iter().map(|pick| Arc::clone(&pick.page)).collect();
        self.home_recommendation_cards(ui, &pages);
        ui.add_space(30.0);
    }

    fn home_recommendation_cards(&mut self, ui: &mut egui::Ui, pages: &[Arc<AnimePage>]) {
        let width = ui.available_width().clamp(1.0, 188.0);
        let bounds = ui.available_rect_before_wrap();
        let hover_id = ui.make_persistent_id("home-recommendations-scrollbar");
        let previous_scroll_style = ui.spacing().scroll;
        ui.spacing_mut().scroll = widgets::proximity_style(ui, hover_id, true);
        let mut selected = None;
        let output = egui::ScrollArea::horizontal()
            .id_salt("home-recommendation-cards")
            .auto_shrink([false, true])
            .max_height(360.0)
            .scroll_source(widgets::background_scroll_source(ui.ctx()))
            .show(ui, |ui| {
                let mut clip = ui.clip_rect();
                clip.min.x = clip.min.x.max(bounds.left());
                clip.max.x = clip.max.x.min(bounds.right());
                ui.set_clip_rect(clip);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for page in pages {
                        let response = Self::anime_card(ui, &mut self.images, page, width);
                        if response.navigation_clicked()
                            || (response.has_focus()
                                && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                        {
                            selected = Some(Arc::clone(page));
                        }
                        if response.has_focus() {
                            response.scroll_to_me(Some(egui::Align::Center));
                        }
                    }
                });
            });
        ui.spacing_mut().scroll = previous_scroll_style;
        widgets::remember_scrollbar(ui, hover_id, true, &output);
        if !self.workspace.glass_home_page {
            widgets::horizontal_fades(ui, &output);
        }
        if let Some(page) = selected {
            self.open(ui.ctx(), page);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::library::Entry;

    fn page(id: usize, genre: &str) -> AnimePage {
        AnimePage {
            id,
            media_type: Some(MediaKind::Anime),
            is_adult: Some(false),
            genres: vec![genre.into()],
            ..Default::default()
        }
    }

    #[test]
    fn favors_liked_genres_and_filters_candidates() {
        let mut liked = Entry::from_page(&page(1, "Mystery"));
        liked.favorite = true;
        let mut watched = Entry::from_page(&page(2, "Action"));
        watched.progress = 1;
        let mut dropped = Entry::from_page(&page(3, "Drama"));
        dropped.status = ListStatus::Dropped;
        dropped.progress = 1;
        let profile = taste(&Library {
            entries: vec![liked, watched, dropped],
            ..Default::default()
        });
        assert!(profile["mystery"] > profile["action"]);
        assert!(!profile.contains_key("drama"));
        let mut unrated = page(8, "Mystery");
        unrated.is_adult = None;
        let mut adult = page(9, "Mystery");
        adult.is_adult = Some(true);
        let picks = rank(
            vec![
                page(1, "Mystery"),
                page(4, "Drama"),
                page(5, "Mystery"),
                page(6, "Action"),
                page(5, "Mystery"),
                unrated,
                adult,
            ],
            &profile,
            &BTreeSet::from([1, 2, 3]),
            &BTreeSet::new(),
            123,
        );
        assert_eq!(
            picks.iter().map(|pick| pick.page.id).collect::<Vec<_>>(),
            [5, 6]
        );
    }

    #[test]
    fn seeding_is_stable_and_rotates_equally_relevant_candidates() {
        let profile = BTreeMap::from([("mystery".into(), 5)]);
        let picks = |seed| {
            rank(
                (1..=24).map(|id| page(id, "Mystery")).collect(),
                &profile,
                &BTreeSet::new(),
                &BTreeSet::new(),
                seed,
            )
            .into_iter()
            .map(|pick| pick.page.id)
            .collect::<Vec<_>>()
        };
        let first = picks(1);
        assert_eq!(first.len(), 10);
        assert_eq!(first, picks(1));
        assert!((2..=5).any(|seed| picks(seed) != first));
    }

    #[test]
    fn home_recommendations_render_after_upcoming_with_poster_cards() {
        use crate::frontend::{configure_style, tests::run_ui};

        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let mut app = Zanui::empty(runtime);
        app.images.set_paused(true);
        app.workspace.ready = true;
        let mut recommendation = page(91, "Mystery");
        recommendation.title = "Recommended fixture".into();
        app.recommendations = Recommendations {
            has_taste: true,
            refresh_at: Some(Instant::now() + REFRESH_INTERVAL),
            picks: vec![Pick {
                page: Arc::new(recommendation),
            }],
            ..Default::default()
        };
        let ctx = egui::Context::default();
        configure_style(&ctx);
        let render = |app: &mut Zanui| {
            run_ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1280.0, 1800.0),
                    )),
                    ..Default::default()
                },
                |ui| app.home(ui),
            )
        };
        render(&mut app);
        let output = render(&mut app);
        let text_y = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => Some(text.pos.y),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing label: {label}"))
        };
        assert!(text_y("On the horizon") < text_y("Recommended for you"));
        assert!(text_y("Recommended fixture") - text_y("Recommended for you") > 200.0);
    }

    #[test]
    fn refresh_combines_fetched_and_cached_candidates_without_duplicates() {
        let profile = BTreeMap::from([("mystery".into(), 5)]);
        let result = finish_refresh(
            Ok(vec![page(1, "Mystery"), page(2, "Mystery")]),
            Ok(vec![page(2, "Mystery"), page(3, "Mystery")]),
            &profile,
            &BTreeSet::new(),
            &BTreeSet::new(),
            1,
        );
        assert_eq!(result.picks.len(), 3);
        assert_eq!(
            result
                .picks
                .iter()
                .map(|pick| pick.page.id)
                .collect::<BTreeSet<_>>(),
            BTreeSet::from([1, 2, 3])
        );
        assert!(result.notice.is_none());
    }

    #[test]
    fn offline_refresh_uses_cached_picks_and_keeps_previous_picks_if_cache_is_empty() {
        let profile = BTreeMap::from([("mystery".into(), 5)]);
        let refresh = |cached| {
            finish_refresh(
                Err("offline".into()),
                Ok(cached),
                &profile,
                &BTreeSet::new(),
                &BTreeSet::new(),
                1,
            )
        };
        let mut state = Recommendations::default();
        for (cached, message) in [
            (vec![page(2, "Mystery")], "Showing cached picks."),
            (Vec::new(), "found no matching cached titles."),
        ] {
            let (send, receive) = oneshot::channel();
            assert!(send.send(refresh(cached)).is_ok());
            state.pending = Some(receive);
            state.poll();
            assert_eq!(state.picks[0].page.id, 2);
            assert!(state.error.as_ref().unwrap().contains(message));
        }
    }

    #[test]
    fn discovery_requests_only_a_small_non_adult_anime_page() {
        let options = discovery_options("Sci-Fi".into(), 2);
        assert_eq!(options.media_type, Some(MediaType::Anime));
        assert_eq!(options.is_adult, Some(false));
        assert_eq!(options.genre.as_deref(), Some("Sci-Fi"));
        assert_eq!((options.page, options.per_page), (Some(2), Some(24)));
        assert!(options.search.is_none());
    }

    #[test]
    fn refresh_waits_ten_minutes_and_never_duplicates_pending_work() {
        let clock = Instant::now();
        let mut state = Recommendations::default();
        assert!(state.due(clock));
        state.refresh_at = Some(clock + REFRESH_INTERVAL);
        assert!(!state.due(clock + Duration::from_secs(599)));
        assert!(state.due(clock + Duration::from_secs(600)));
        let (_send, receive) = oneshot::channel();
        state.pending = Some(receive);
        assert!(!state.due(clock + REFRESH_INTERVAL));
    }
}
