use crate::yoru_frontend::cancel;
use crate::yoru_frontend::i18n::tr;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    time::Duration,
};

use anilist_moe::{
    endpoints::media::FetchMediaOptions,
    enums::media::{MediaSort, MediaType},
};
use xxhash_rust::const_xxh64::xxh64;
use yoru::{
    NodeId, Ui,
    layout::{Align, StackLayout},
    utils::Size,
};
use zanui::backend::{
    anilist::ANILIST_CLIENT,
    cache::{AnimePage, MediaKind, recommendation_candidates, storage::now},
    library::{Library, ListStatus},
    settings::Settings,
};

use super::{Context, Update, cache_first, cards, hidden_genres, label, media_id, replace, slot};
use crate::yoru_frontend::{
    controls::{Button, ButtonHandle},
    failure, page, theme,
};

use super::{
    feed::rail::{POSTER_GAP, Rail},
    home::{SLOT_GAP, arrows, follow, section_title, space},
};

const INTERVAL: Duration = Duration::from_secs(600);
const PICK_COUNT: usize = 10;
const DISCOVERY_PAGES: i32 = 5;

type Taste = BTreeMap<String, u64>;

pub(super) fn mount(ui: &mut Ui, cx: &Context, root: NodeId, library: &Library) {
    let hidden = hidden_genres::of(&cx.settings.borrow());
    let profile = wanted_taste(library, &hidden);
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
        .map(str::to_owned)
    else {
        return;
    };
    replace(ui, root, |ui| {
        let mut refresh = None;
        let mut arrows = None;
        let header = ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .align(Align::Center)
                .gap(8.0),
            |ui| {
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(2.0),
                    |ui| {
                        section_title(ui, tr("recommended_for_you"), Size::Fill);
                        theme::text(tr("anime_that_match_your_favorite_genres_refreshed"))
                            .color(theme::muted())
                            .max_lines(1)
                            .ellipsis()
                            .selectable(false)
                            .build(ui);
                    },
                );
                refresh = Some(ui.stack(StackLayout::vertical(Size::Auto, Size::Auto), |_| {}));
                arrows = Some(self::arrows(ui));
            },
        );
        let view = Picks {
            cx: cx.clone(),
            profile: Rc::new(profile),
            hidden,
            genre,
            saved: Rc::new(library.entries.iter().map(|entry| entry.media_id).collect()),
            header,
            refresh: refresh.expect("header mounted"),
            arrows: arrows.expect("header mounted"),
            status: slot(ui),
            results: slot(ui),
            state: Rc::default(),
        };
        space(ui, page::SECTION - SLOT_GAP);
        view.load(ui, false);
    });
}

#[derive(Clone)]
struct Picks {
    cx: Context,
    profile: Rc<Taste>,
    hidden: Vec<&'static str>,
    genre: String,
    saved: Rc<BTreeSet<u32>>,
    header: NodeId,
    refresh: NodeId,
    arrows: [ButtonHandle; 2],
    status: NodeId,
    results: NodeId,
    state: Rc<RefCell<State>>,
}

#[derive(Default)]
struct State {
    batch: i32,
    busy: bool,
    ids: Vec<usize>,
    timer: Option<yoru::TaskId>,
    offset: f32,
}

impl Picks {
    fn load(&self, ui: &mut Ui, force: bool) {
        let (page, previous, seed) = {
            let mut state = self.state.borrow_mut();
            if state.busy {
                return;
            }
            if let Some(timer) = state.timer.take() {
                ui.cancel(timer);
            }
            state.busy = true;
            state.batch = state.batch % DISCOVERY_PAGES + 1;
            let seed = xxh64(&state.batch.to_le_bytes(), now() / INTERVAL.as_secs());
            (
                state.batch,
                state.ids.iter().copied().collect::<BTreeSet<_>>(),
                seed,
            )
        };
        self.header(ui);
        if previous.is_empty() {
            replace(ui, self.status, |_| {});
            replace(ui, self.results, |ui| {
                self.rail(ui).placeholders(ui, &self.cx);
            });
        } else {
            replace(ui, self.status, |ui| {
                label(ui, tr("fetching_anime_from_anilist"))
            });
        }

        let genre = self.genre.clone();
        let hidden = self.hidden.clone();
        let view = self.clone();
        let mut cached = Vec::new();
        cache_first(
            ui,
            &self.cx,
            self.status,
            async { recommendation_candidates().await.ok() },
            async move {
                let options = FetchMediaOptions {
                    media_type: Some(MediaType::Anime),
                    is_adult: Some(false),
                    sort: Some(vec![MediaSort::TrendingDesc].into()),
                    genre: Some(genre.into()),
                    genre_not_in: (!hidden.is_empty()).then(|| hidden.into()),
                    page: Some(page),
                    per_page: Some(24),
                    ..Default::default()
                };
                let response = if force {
                    ANILIST_CLIENT.refresh_media(&options).await
                } else {
                    ANILIST_CLIENT.fetch_media(&options).await
                };
                response
                    .map(|page| page.items)
                    .map_err(|error| error.to_string())
            },
            move |ui, update| match update {
                Update::Preview(mut pages) => {
                    pages.retain(|page| !hidden_genres::hides(&view.hidden, page));
                    cached = pages;
                    if view.state.borrow().ids.is_empty() {
                        let picks =
                            rank(cached.iter(), &view.profile, &view.saved, &previous, seed);
                        if !picks.is_empty() {
                            view.install(ui, picks);
                        }
                    }
                }
                Update::Finished(result) => {
                    let (fresh, error) = match result {
                        Ok(fresh) => (fresh, None),
                        Err(error) => (Vec::new(), Some(error)),
                    };
                    let picks = rank(
                        fresh.iter().chain(cached.iter()),
                        &view.profile,
                        &view.saved,
                        &previous,
                        seed,
                    );
                    let empty = picks.is_empty() && view.state.borrow().ids.is_empty();
                    if empty {
                        // Nothing takes the place of the placeholders.
                        replace(ui, view.results, |_| {});
                    } else if !picks.is_empty() || error.is_none() {
                        view.install(ui, picks);
                    }
                    replace(ui, view.status, |ui| match (&error, empty) {
                        (Some(error), false) if cancel::is(error) => (),
                        (Some(error), empty) => {
                            let what = if empty {
                                tr("picks_load_failed")
                            } else {
                                tr("picks_showing_saved")
                            };
                            let view = view.clone();
                            failure::note(ui, what, error, |ui| {
                                failure::retry(ui, false, move |ui| view.load(ui, true))
                            });
                        }
                        (None, true) => label(ui, tr("no_matching_anime_yet_try_refresh_picks")),
                        _ => (),
                    });
                    view.state.borrow_mut().busy = false;
                    view.header(ui);
                    let reload = view.clone();
                    let timer = ui.after(view.header, INTERVAL, move |ui, _| {
                        reload.state.borrow_mut().timer = None;
                        reload.load(ui, true);
                    });
                    view.state.borrow_mut().timer = Some(timer);
                }
            },
        );
    }

    fn header(&self, ui: &mut Ui) {
        replace(ui, self.refresh, |ui| {
            let refresh = Button::new(tr("refresh_picks"), 108.0, theme::ACTION_HEIGHT);
            if self.state.borrow().busy {
                refresh.disabled().build(ui);
            } else {
                let view = self.clone();
                refresh.on_click(move |ui| view.load(ui, true)).build(ui);
            }
        });
    }

    fn rail(&self, ui: &mut Ui) -> Rail {
        let fades = super::feed::rail::fades(&self.cx);
        Rail::mount(
            ui,
            &self.cx,
            cards::height(cards::shelf_width()),
            POSTER_GAP,
            fades,
        )
    }

    fn install(&self, ui: &mut Ui, picks: Vec<&AnimePage>) {
        let ids: Vec<_> = picks.iter().map(|page| page.id).collect();
        if ids == self.state.borrow().ids {
            return;
        }
        self.state.borrow_mut().ids = ids;
        replace(ui, self.results, |ui| {
            if picks.is_empty() {
                return;
            }
            let rail = self.rail(ui);
            let cx = rail.context(&self.cx);
            rail.viewport.add(ui, |ui| {
                for page in picks {
                    {
                        let width = cards::shelf_width();
                        cards::mount(ui, &cx, page, Size::Px(width), width)
                    };
                }
            });
            rail.restore(ui, self.state.borrow().offset);
            let state = self.state.clone();
            let step = cards::shelf_width() + POSTER_GAP;
            let mut arrows = follow(ui, &self.cx, &rail, self.arrows, step);
            ui.on_update(rail.viewport.root, move |ui, _| {
                arrows(ui, true);
                if let Some(g) = rail.metrics(ui)
                    && g.extent > 0.0
                {
                    state.borrow_mut().offset = g.offset;
                }
            });
        });
    }
}

fn genres(values: &[String]) -> BTreeSet<String> {
    values
        .iter()
        .map(|genre| genre.trim().to_ascii_lowercase())
        .filter(|genre| !genre.is_empty())
        .collect()
}

pub(in crate::yoru_frontend) fn has_home_picks(library: &Library, settings: &Settings) -> bool {
    !wanted_taste(library, &hidden_genres::of(settings)).is_empty()
}

fn wanted_taste(library: &Library, hidden: &[&str]) -> Taste {
    let mut taste = taste(library);
    taste.retain(|genre, _| {
        !hidden
            .iter()
            .any(|hidden| hidden.eq_ignore_ascii_case(genre))
    });
    taste
}

fn taste(library: &Library) -> Taste {
    let mut profile = Taste::new();
    for entry in &library.entries {
        let finished = matches!(entry.status, ListStatus::Completed | ListStatus::Repeating);
        if entry.is_manga()
            || entry.status == ListStatus::Dropped
            || (!entry.favorite
                && (!finished && entry.progress == 0 || (0.0 < entry.score && entry.score < 5.0)))
        {
            continue;
        }
        let weight = 1
            + u64::from(finished)
            + 2 * u64::from(entry.score >= 8.0)
            + 4 * u64::from(entry.favorite);
        for genre in genres(&entry.genres) {
            *profile.entry(genre).or_default() += weight;
        }
    }
    profile
}

fn rank<'a>(
    pages: impl IntoIterator<Item = &'a AnimePage>,
    profile: &Taste,
    saved: &BTreeSet<u32>,
    previous: &BTreeSet<usize>,
    seed: u64,
) -> Vec<&'a AnimePage> {
    let mut seen = BTreeSet::new();
    let mut ranked = Vec::new();
    for page in pages {
        let Some(id) = media_id(page.id) else {
            continue;
        };
        if saved.contains(&id)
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
        ranked.push((
            u128::from(affinity) * u128::from(100 + jitter) * multiplier,
            page,
        ));
    }
    ranked.sort_unstable_by_key(|(weight, page)| (std::cmp::Reverse(*weight), page.id));
    ranked
        .into_iter()
        .take(PICK_COUNT)
        .map(|(_, page)| page)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::library::Entry;

    fn item(id: usize, genre: &str) -> AnimePage {
        AnimePage {
            id,
            media_type: Some(MediaKind::Anime),
            is_adult: Some(false),
            genres: vec![genre.into()],
            ..Default::default()
        }
    }

    #[test]
    fn favorite_taste_counts_genres_once_and_dislikes_do_not_shape_it() {
        let mut favorite = Entry::from_page(&item(1, " Action "));
        favorite.favorite = true;
        favorite.genres.push("ACTION".into());
        let mut disliked = Entry::from_page(&item(2, "Drama"));
        disliked.score = 4.0;
        disliked.status = ListStatus::Completed;
        let library = Library {
            entries: vec![favorite, disliked],
            ..Default::default()
        };
        assert_eq!(taste(&library), Taste::from([("action".into(), 5)]));
    }

    #[test]
    fn picks_filter_saved_unrelated_and_unverified_adult_media_and_deduplicate() {
        let mut unknown = item(2, "Action");
        unknown.is_adult = None;
        let mut manga = item(3, "Action");
        manga.media_type = Some(MediaKind::Manga);
        let pages = [
            item(1, "Action"),
            unknown,
            manga,
            item(4, "Comedy"),
            item(5, "Action"),
            item(5, "Action"),
        ];
        let picks = rank(
            &pages,
            &Taste::from([("action".into(), 2)]),
            &BTreeSet::from([1]),
            &BTreeSet::new(),
            12,
        );
        assert_eq!(picks.iter().map(|page| page.id).collect::<Vec<_>>(), [5]);
        assert!(std::ptr::eq(picks[0], &pages[4]));
    }
}
