//! Native month calendar backed by the shared AniList schedule cache.

use crate::yoru_frontend::i18n::{self, tr};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use chrono::{DateTime, Datelike, Days, Local, Months, NaiveDate, NaiveTime, Utc};
use yoru::{
    NodeId, Ui,
    layout::{Align, GridLayout, Padding, StackLayout},
    raw_elements::frame::Frame,
    states::SharedState,
    utils::{Color, Cursor, Icon, Size},
    widgets::{ScrollArea, ScrollAreaHandle},
};
use zanui::backend::{
    cache::storage::now,
    library::{Entry, Library, LibraryStore},
    settings::TitleLanguage,
    week,
};

use crate::yoru_frontend::controls::Button;

use super::{
    CLEAR, Context, Route, action, action_button, failure, heading, label, motion, page,
    parts::{self, Update},
    row, theme,
};

const DAY_WIDTH: f32 = 108.0;
const CELL_HEIGHT: f32 = 100.0;
const CELL_GAP: f32 = 5.0;
const SCOPE_WIDTH: f32 = 112.0;
const PAGE_INSET: f32 = 16.0;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(70);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Library,
    All,
}

impl Scope {
    fn label(self) -> &'static str {
        match self {
            Self::Library => tr("week_my_library"),
            Self::All => tr("week_all"),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Selection {
    day: NaiveDate,
    scope: Scope,
}

struct Episode {
    id: u32,
    time: DateTime<Local>,
    number: u32,
    title: String,
    artwork: String,
}

type Airings = BTreeMap<NaiveDate, Vec<Episode>>;

struct Data {
    airings: Option<Airings>,
    message: String,
    error: Option<String>,
    loading: bool,
}

#[derive(Clone)]
struct Calendar {
    cx: Context,
    root: NodeId,
    /// Whether it is a page of its own instead of a part of Home.
    page: bool,
    selection: SharedState<Option<Selection>>,
}

#[derive(Clone)]
struct MonthView {
    calendar: Calendar,
    area: ScrollAreaHandle,
    grid_viewport: Rc<Cell<Option<ScrollAreaHandle>>>,
    data: Rc<RefCell<Data>>,
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, parent: NodeId, page: bool) {
    cx.calendar_selection
        .borrow_mut()
        .get_or_insert_with(|| Selection {
            day: Local::now().date_naive(),
            scope: Scope::Library,
        });
    ui.child_of(parent, |ui| {
        let root = ui.stack(StackLayout::vertical(Size::Fill, Size::Fill), |_| {});
        Calendar {
            cx: cx.clone(),
            root,
            page,
            selection: cx.calendar_selection.clone(),
        }
        .open(ui, false);
    });
}

impl Calendar {
    fn selection(&self) -> Selection {
        self.selection.borrow().expect("mounted calendar selection")
    }

    fn open(&self, ui: &mut Ui, force: bool) {
        // Each month/scope gets a new task scope. Old results can populate the
        // backend cache but cannot replace the newly selected month's view.
        ui.clear_children(self.root);
        let padding = if self.page {
            let inset = super::chrome::page_inset(ui.window_size().x());
            Padding {
                top: page::TOP,
                bottom: page::BOTTOM,
                left: inset,
                right: inset,
            }
        } else {
            PAGE_INSET.into()
        };
        ui.child_of(self.root, |ui| {
            let area = ScrollArea::new(Size::Fill, Size::Fill)
                .padding(padding)
                .gap(8.0)
                .scroll_bar(true)
                .build(ui, |_| {});
            if self.page {
                page::follow_inset(ui, area.content);
            }
            crate::yoru_frontend::drag_scroll::vertical(area.root);
            let scope = self.selection().scope;
            let view = MonthView {
                calendar: self.clone(),
                area,
                grid_viewport: Rc::default(),
                data: Rc::new(RefCell::new(Data {
                    airings: None,
                    message: match scope {
                        Scope::Library => tr("calendar_opening_library"),
                        Scope::All => tr("calendar_loading_public"),
                    }
                    .into(),
                    error: None,
                    loading: true,
                })),
            };
            view.draw(ui);
            view.load(ui, force);
        });
    }
}

impl MonthView {
    fn load(&self, ui: &mut Ui, force: bool) {
        let selection = self.calendar.selection();
        let month = month_start(selection.day);
        let (start, end) = query_bounds(month);
        let cx = &self.calendar.cx;
        let language = cx.settings.borrow().title_language;
        let scope = self.area.root;
        let view = self.clone();

        cx.task(
            ui,
            scope,
            async move {
                let (library, cached) =
                    tokio::join!(saved_library(selection.scope), week::cached(start, end));
                let library = library?;
                let airings = airing_days(month, cached.as_ref(), library.as_deref(), language);
                let fresh = cached.as_ref().is_some_and(|cached| {
                    now()
                        .checked_sub(cached.fetched_at)
                        .is_some_and(|age| age < week::TTL.as_secs())
                });
                Ok((library, airings, cached.is_some(), fresh))
            },
            move |ui, saved| {
                let (library, airings, had_cached, fresh) = match saved {
                    Ok(saved) => saved,
                    Err(error) => return view.finish(ui, Err(error)),
                };
                // The whole public month is a lot to ask for if nothing in it can match.
                let nothing_to_find = library
                    .as_ref()
                    .is_some_and(|library| anime(library).next().is_none());
                if (fresh && !force) || nothing_to_find {
                    view.finish(ui, Ok(airings));
                    return;
                }
                // The library knows its next episodes even without a saved month.
                if had_cached || !airings.is_empty() {
                    {
                        let mut data = view.data.borrow_mut();
                        data.airings = Some(airings);
                        data.message = tr("calendar_showing_cached").into();
                    }
                    view.draw(ui);
                }
                let done = view.clone();
                parts::load(
                    ui,
                    &view.calendar.cx,
                    scope,
                    move |parts| async move {
                        let days = |schedule: &_| {
                            airing_days(month, Some(schedule), library.as_deref(), language)
                        };
                        let load = week::load(start, end, force, |so_far| {
                            // The cached month has more in it than the first pages.
                            if !had_cached {
                                parts.show(days(so_far));
                            }
                        });
                        let schedule = tokio::time::timeout(REQUEST_TIMEOUT, load)
                            .await
                            .map_err(|_| tr("anilist_took_too_long").to_owned())??;
                        Ok(days(&schedule))
                    },
                    move |ui, update| match update {
                        Update::Preview(airings) => {
                            {
                                let mut data = done.data.borrow_mut();
                                data.airings = Some(airings);
                                data.message = tr("loading_more").into();
                            }
                            done.draw(ui);
                        }
                        Update::Finished(result) => done.finish(ui, result),
                    },
                );
            },
        );
    }

    fn finish(&self, ui: &mut Ui, result: Result<Airings, String>) {
        {
            let mut data = self.data.borrow_mut();
            data.loading = false;
            match result {
                Ok(airings) => {
                    data.airings = Some(airings);
                    data.message.clear();
                }
                Err(error) => {
                    data.message.clear();
                    data.error = Some(error);
                }
            }
        }
        self.draw(ui);
    }

    fn select(&self, ui: &mut Ui, day: NaiveDate) {
        let current = self.calendar.selection();
        if current.day == day {
            return;
        }
        *self.calendar.selection.borrow_mut() = Some(Selection { day, ..current });
        if month_start(current.day) == month_start(day) {
            self.draw(ui);
        } else {
            self.calendar.open(ui, false);
        }
    }

    fn draw(&self, ui: &mut Ui) {
        let selection = self.calendar.selection();
        let today = Local::now().date_naive();
        let month = month_start(selection.day);
        let data = self.data.borrow();
        let offset = self
            .grid_viewport
            .get()
            .map(|grid| grid.scroll(ui))
            .unwrap_or_default();
        self.area.clear(ui);
        self.area.add(ui, |ui| {
            if self.calendar.page {
                page::title(ui, tr("week_heading"), tr("calendar_subtitle"));
            } else {
                heading(ui, tr("week_heading"));
                label(ui, tr("calendar_subtitle"));
            }
            row(ui, |ui| {
                for scope in [Scope::Library, Scope::All] {
                    let calendar = self.calendar.clone();
                    Button::new(scope.label(), SCOPE_WIDTH, 34.0)
                        .style(theme::segment(selection.scope == scope))
                        .on_click(move |ui| {
                            if selection.scope != scope {
                                *calendar.selection.borrow_mut() =
                                    Some(Selection { scope, ..selection });
                                calendar.open(ui, false);
                            }
                        })
                        .build(ui);
                }
                if !data.loading {
                    let calendar = self.calendar.clone();
                    action(ui, tr("refresh"), 92.0, move |ui| {
                        calendar.open(ui, true);
                    });
                }
            });
            ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Auto)
                    .align(Align::Center)
                    .gap(8.0),
                |ui| {
                    // Match the existing calendar's AniList GraphQL Int date range.
                    if let Some(previous) = month
                        .checked_sub_months(Months::new(1))
                        .filter(|date| date.year() >= 1970)
                    {
                        let view = self.clone();
                        action_button("", 36.0)
                            .icon(Icon::ChevronLeft)
                            .on_click(move |ui| view.select(ui, previous))
                            .build(ui);
                    }
                    theme::text(&month_title(month))
                        .bold()
                        .centered(true)
                        .build(ui);
                    if let Some(next) = month
                        .checked_add_months(Months::new(1))
                        .filter(|date| date.year() < 2038)
                    {
                        let view = self.clone();
                        action_button("", 36.0)
                            .icon(Icon::ChevronRight)
                            .on_click(move |ui| view.select(ui, next))
                            .build(ui);
                    }
                    let view = self.clone();
                    action(ui, tr("week_today"), 80.0, move |ui| {
                        view.select(ui, Local::now().date_naive())
                    });
                },
            );
            if !data.message.is_empty() {
                label(ui, &data.message);
            }
            if let Some(error) = &data.error {
                let what = if data.airings.is_some() {
                    tr("calendar_update_failed")
                } else {
                    tr("calendar_load_failed")
                };
                let calendar = self.calendar.clone();
                failure::note(ui, what, error, |ui| {
                    failure::retry(ui, false, move |ui| calendar.open(ui, true))
                });
            }
            self.grid(ui, selection.day, today, data.airings.as_ref());
            self.agenda(ui, selection.day, data.airings.as_ref());
        });
        if let Some(grid) = self.grid_viewport.get() {
            grid.scroll_to(ui, offset);
        }
    }

    fn grid(&self, ui: &mut Ui, selected: NaiveDate, today: NaiveDate, airings: Option<&Airings>) {
        let month = month_start(selected);
        let first = week_start(month);
        let end = month + Months::new(1);
        let weeks = month_weeks(first, end);
        let height = 22.0 + weeks as f32 * (CELL_HEIGHT + CELL_GAP);
        let viewport = ScrollArea::new(Size::Fill, Size::Px(height + 10.0))
            .horizontal(true)
            .scroll_bar(true)
            .build(ui, |_| {});
        crate::yoru_frontend::drag_scroll::horizontal(viewport.root, None);
        self.grid_viewport.set(Some(viewport));
        let cx = self
            .calendar
            .cx
            .clipped_to(self.area.root)
            .clipped_to(viewport.root);
        let mut width = grid_width(ui, self.calendar.page);
        let fallback = width;
        let mut grid = viewport.content;
        ui.child_of(viewport.content, |ui| {
            grid = ui.grid(
                GridLayout::new(Size::Px(width), Size::Auto)
                    .columns(7)
                    .gap(CELL_GAP),
                |ui| {
                    for day in [
                        "week_mon", "week_tue", "week_wed", "week_thu", "week_fri", "week_sat",
                        "week_sun",
                    ] {
                        theme::text(tr(day))
                            .font_size(12.0)
                            .color(theme::muted())
                            .bold()
                            .centered(true)
                            .height(Size::Px(22.0))
                            .build(ui);
                    }
                    for offset in 0..weeks * 7 {
                        let date = first + Days::new(offset);
                        let episodes = airings
                            .and_then(|days| days.get(&date))
                            .map_or(&[][..], Vec::as_slice);
                        self.day_cell(ui, &cx, date, selected, today, episodes);
                    }
                },
            );
        });
        let viewport_node = viewport.root;
        ui.on_update(grid, move |ui, id| {
            // Fit the month to the viewport the layout actually gave us.
            let measured = ui
                .frame_mut(viewport_node)
                .map(|frame| frame.geometry.size.x())
                .filter(|width| *width > 0.0);
            let next = measured.map_or_else(|| fallback, fit_width);
            if width != next
                && let Some(mut grid) = ui.grid_mut(id)
            {
                grid.geometry.width = Size::Px(next);
                width = next;
            }
        });
    }

    fn day_cell(
        &self,
        ui: &mut Ui,
        cx: &Context,
        date: NaiveDate,
        selected: NaiveDate,
        today: NaiveDate,
        episodes: &[Episode],
    ) {
        let in_month = date.month() == selected.month();
        let art = episodes.iter().find(|episode| !episode.artwork.is_empty());
        let url = art.map_or("", |episode| episode.artwork.as_str());
        let cell = cx.artwork(ui, url, DAY_WIDTH, CELL_HEIGHT);
        if let Some(mut frame) = ui.frame_mut(cell) {
            frame.geometry.width = Size::Fill;
            frame.geometry.clip = true;
            frame.style.radius = theme::radius(6).into();
            if art.is_none() {
                frame.style.color = CLEAR;
            }
            if in_month {
                let view = self.clone();
                frame.cursor = Some(Cursor::Click);
                frame.set_on_click(move |ui, _| {
                    let view = view.clone();
                    super::drag_scroll::click(ui, cell, move |ui| view.select(ui, date));
                });
            }
        }
        let (fill, ink, muted) = if art.is_some() {
            (
                Color::rgba(0, 0, 0, 188),
                Color::rgb(255, 255, 255),
                Color::rgb(198, 198, 198),
            )
        } else {
            let fill = if date == selected {
                theme::alpha(theme::accent(), 51)
            } else if date == today {
                theme::alpha(theme::accent(), 22)
            } else {
                theme::alpha(theme::foreground(), 10)
            };
            (fill, theme::foreground(), theme::muted())
        };
        let edge = if date == selected {
            2.0
        } else {
            f32::from(date == today)
        };
        let mut overlay = Frame::new(Size::Fill, Size::Fill, fill)
            .radius(theme::radius(6))
            .border(edge, theme::accent());
        // A scrim on the image’s layer would be painted beneath the texture.
        overlay.geometry.layer = 1;
        ui.child_of(cell, |ui| {
            let overlay = ui.frame(overlay);
            let date_ink = if date == today {
                // The scrim stays dark in light themes, whose accent is dark too.
                if art.is_some() { ink } else { theme::accent() }
            } else if in_month {
                muted
            } else {
                theme::alpha(muted, 115)
            };
            ui.child_of(overlay, |ui| {
                day_preview(ui, date, date == today, episodes, ink, date_ink)
            });
            if in_month && edge == 0.0 {
                let mut highlight =
                    Frame::new(Size::Fill, Size::Fill, CLEAR).radius(theme::radius(6));
                highlight.geometry.layer = 2;
                motion::poster_hover_overlay(ui, highlight, &cx.settings);
            }
        });
    }

    fn agenda(&self, ui: &mut Ui, day: NaiveDate, airings: Option<&Airings>) {
        heading(ui, &agenda_heading(day));
        let Some(airings) = airings else { return };
        if let Some(episodes) = airings.get(&day) {
            for episode in episodes {
                let caption = tr("calendar_agenda_episode")
                    .replace("{time}", &episode.time.format("%H:%M").to_string())
                    .replace("{number}", &episode.number.to_string())
                    .replace("{title}", &episode.title);
                let (id, cx) = (episode.id, self.calendar.cx.clone());
                super::catalog::styled_text_block(ui, &caption, 14.0, |text| {
                    text.color(theme::accent())
                        .selectable(false)
                        .change_cursor(Cursor::Click)
                        .on_click(move |ui| cx.navigate(ui, Route::Detail(id)))
                });
            }
        } else {
            label(
                ui,
                if airings.is_empty() {
                    tr("calendar_no_airings_month")
                } else {
                    tr("calendar_no_airings_day")
                },
            );
        }
    }
}

fn day_preview(
    ui: &mut Ui,
    date: NaiveDate,
    today: bool,
    episodes: &[Episode],
    ink: Color,
    date_ink: Color,
) {
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto)
            .padding(6.0)
            .gap(2.0),
        |ui| {
            let caption = if today {
                tr("calendar_today_cell").replace("{day}", &date.day().to_string())
            } else {
                date.day().to_string()
            };
            let small = |text: &str| {
                theme::text(text)
                    .font_size(12.0)
                    .max_lines(1)
                    .ellipsis()
                    .color(ink)
                    .selectable(false)
            };
            small(&caption)
                .bold()
                .font_size(13.0)
                .color(date_ink)
                .build(ui);
            for episode in episodes.iter().take(2) {
                small(
                    &tr("calendar_cell_episode")
                        .replace("{number}", &episode.number.to_string())
                        .replace("{title}", &episode.title),
                )
                .build(ui);
            }
            if episodes.len() > 2 {
                small(
                    &tr("calendar_more_episodes")
                        .replace("{count}", &(episodes.len() - 2).to_string()),
                )
                .build(ui);
            }
        },
    );
}

/// Narrow windows still scroll sideways rather than crushing the day cells.
fn fit_width(available: f32) -> f32 {
    available.max(7.0 * DAY_WIDTH + 6.0 * CELL_GAP)
}

fn grid_width(ui: &Ui, page: bool) -> f32 {
    let window = ui.window_size().x();
    let mut sides = 2.0 * super::chrome::page_inset(window);
    if !page {
        sides += 2.0 * PAGE_INSET;
    }
    fit_width(window - super::rail_width(window) - sides)
}

fn month_weeks(first: NaiveDate, end: NaiveDate) -> u64 {
    ((end - first).num_days() as u64).div_ceil(7)
}

fn month_name(date: NaiveDate) -> &'static str {
    i18n::month_long(date.month0())
}

fn month_title(date: NaiveDate) -> String {
    i18n::fill(
        tr("calendar_month"),
        &[month_name(date), &date.year().to_string()],
    )
}

fn agenda_heading(day: NaiveDate) -> String {
    tr("calendar_agenda_heading")
        .replace("{weekday}", i18n::weekday_long(day.weekday()))
        .replace("{month}", month_name(day))
        .replace("{day}", &day.day().to_string())
}

fn month_start(date: NaiveDate) -> NaiveDate {
    date.with_day(1).expect("every month starts on day 1")
}

fn week_start(date: NaiveDate) -> NaiveDate {
    date - Days::new(u64::from(date.weekday().num_days_from_monday()))
}

fn query_bounds(month: NaiveDate) -> (i64, i64) {
    // Identical padded UTC bounds keep the cache keys stable and
    // cover local month boundaries on either side of UTC, including DST.
    let timestamp = |date: NaiveDate| date.and_time(NaiveTime::MIN).and_utc().timestamp();
    (
        timestamp(month - Days::new(1)),
        timestamp(month + Months::new(1) + Days::new(1)),
    )
}

fn anime(library: &Library) -> impl Iterator<Item = &Entry> + Clone {
    let entries = library.entries.iter();
    entries.filter(|entry| entry.media_id != 0 && !entry.is_manga())
}

/// What to filter the public schedule by, if anything. AniList is never told.
async fn saved_library(scope: Scope) -> Result<Option<Arc<Library>>, String> {
    if scope == Scope::All {
        return Ok(None);
    }
    tokio::task::spawn_blocking(|| LibraryStore::open()?.load())
        .await
        .map_err(|error| error.to_string())?
        .map(|library| Some(Arc::new(library)))
}

fn airing_days(
    month: NaiveDate,
    schedule: Option<&week::Schedule>,
    library: Option<&Library>,
    language: TitleLanguage,
) -> Airings {
    let end = month + Months::new(1);
    let local_time = |timestamp, episode| {
        let time = DateTime::<Utc>::from_timestamp(timestamp, 0)?.with_timezone(&Local);
        (episode != 0 && (month..end).contains(&time.date_naive())).then_some(time)
    };
    let entries = library.into_iter().flat_map(anime);
    let library_ids: HashSet<_> = entries.clone().map(|entry| entry.media_id).collect();
    let mut known = HashSet::new();
    let mut days = Airings::new();
    let mut insert = |time: DateTime<Local>, id, number, title: &str, artwork: &str| {
        days.entry(time.date_naive()).or_default().push(Episode {
            id,
            time,
            number,
            title: title.to_owned(),
            artwork: artwork.to_owned(),
        });
    };
    for airing in schedule.into_iter().flat_map(|schedule| &schedule.airings) {
        if let Some(id) = airing.media_id().and_then(|id| u32::try_from(id).ok())
            && (library.is_none() || library_ids.contains(&id))
            && let Some(time) = local_time(airing.airing_at, airing.episode)
            && let Some(page) = airing.page()
        {
            known.insert((id, airing.episode));
            insert(
                time,
                id,
                airing.episode,
                language.select(
                    &page.title,
                    page.title_english.as_deref(),
                    page.title_romaji.as_deref(),
                    page.title_native.as_deref(),
                ),
                page.banner
                    .as_deref()
                    .or(page.image.as_deref())
                    .unwrap_or_default(),
            );
        }
    }
    for entry in entries {
        if let Some(next) = &entry.next_airing
            && let Some(time) = local_time(next.airing_at, next.episode)
            && known.insert((entry.media_id, next.episode))
        {
            insert(
                time,
                entry.media_id,
                next.episode,
                language.select(
                    &entry.title,
                    entry.title_english.as_deref(),
                    entry.title_romaji.as_deref(),
                    entry.title_native.as_deref(),
                ),
                &entry.image,
            );
        }
    }
    for episodes in days.values_mut() {
        episodes.sort_unstable_by_key(|episode| (episode.time, episode.id, episode.number));
    }
    days
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::cache::{AnimePage, MediaKind, NextAiring};

    #[test]
    fn month_grid_starts_monday_and_cache_key_bounds_include_utc_padding() {
        let date = |year, month, day| NaiveDate::from_ymd_opt(year, month, day).unwrap();
        let feb = date(2026, 2, 1);
        assert_eq!(week_start(feb), date(2026, 1, 26));
        assert_eq!(month_weeks(week_start(feb), date(2026, 3, 1)), 5);
        let august = date(2026, 8, 1);
        assert_eq!(month_weeks(week_start(august), date(2026, 9, 1)), 6);
        let midnight = |day: NaiveDate| day.and_time(NaiveTime::MIN).and_utc().timestamp();
        assert_eq!(
            query_bounds(feb),
            (midnight(date(2026, 1, 31)), midnight(date(2026, 3, 2)))
        );
    }

    #[test]
    fn library_merges_cached_public_airings_with_saved_next_episodes() {
        let time = DateTime::parse_from_rfc3339("2026-02-14T14:00:00Z").unwrap();
        let timestamp = time.timestamp();
        let day = time.with_timezone(&Local).date_naive();
        let month = month_start(day);
        let saved = |id, media_type, episode| {
            Entry::from_page(&AnimePage {
                id,
                media_type: Some(media_type),
                title: "Saved title".into(),
                next_airing: Some(NextAiring {
                    episode,
                    airing_at: timestamp + 60,
                }),
                ..Default::default()
            })
        };
        let library = Library {
            entries: vec![
                saved(1, MediaKind::Anime, 2),
                saved(2, MediaKind::Anime, 3),
                saved(3, MediaKind::Manga, 1),
            ],
            ..Default::default()
        };
        let airing = |id, episode| {
            serde_json::from_value(serde_json::json!({
                "airingAt": timestamp,
                "episode": episode,
                "media": {
                    "id": id,
                    "type": "ANIME",
                    "isAdult": false,
                    "title": { "userPreferred": "Public title" },
                    "bannerImage": "https://example.com/banner.jpg",
                    "coverImage": { "large": "https://example.com/cover.jpg" }
                }
            }))
            .unwrap()
        };
        let schedule = week::Schedule {
            fetched_at: 1,
            airings: vec![airing(1, 2), airing(3, 1), airing(4, 1)],
        };
        let rows = airing_days(
            month,
            Some(&schedule),
            Some(&library),
            TitleLanguage::Preferred,
        );
        let episodes = &rows[&day];
        assert_eq!(
            episodes
                .iter()
                .map(|ep| (ep.id, ep.number))
                .collect::<Vec<_>>(),
            [(1, 2), (2, 3)]
        );
        assert_eq!(episodes[0].time.timestamp(), timestamp);
        assert_eq!(episodes[0].title, "Public title");
        assert_eq!(episodes[0].artwork, "https://example.com/banner.jpg");
        assert_eq!(episodes[1].title, "Saved title");

        let offline = airing_days(month, None, Some(&library), TitleLanguage::Preferred);
        assert_eq!(offline[&day].len(), 2);
        assert_eq!(offline[&day][0].title, "Saved title");
        let public = airing_days(month, Some(&schedule), None, TitleLanguage::Preferred);
        assert_eq!(
            public[&day].iter().map(|ep| ep.id).collect::<Vec<_>>(),
            [1, 3, 4]
        );
    }
}
