use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use chrono::{DateTime, Datelike, Duration as Days, Local, Months, NaiveDate, Utc, Weekday};
use eframe::egui::{self, RichText, vec2};
use tokio::task::JoinHandle;
use zanui::backend::{
    cache::{AnimePage, ImageType, storage::now},
    library::Library,
    week,
};

use super::{
    ACCENT, GOLD, MUTED, TEXT, Zanui, data,
    i18n::tr,
    images::Images,
    preview::NavigationResponse,
    request_timeout,
    widgets::{self, Icon},
};

const CHECK_CLOCK: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Scope {
    #[default]
    Library,
    All,
}

struct Card {
    time: DateTime<Local>,
    episode: u32,
    page: Arc<AnimePage>,
}

impl Card {
    fn new(
        start: NaiveDate,
        end: NaiveDate,
        airing_at: i64,
        episode: u32,
        page: impl FnOnce() -> Option<AnimePage>,
    ) -> Option<Self> {
        let time = DateTime::<Utc>::from_timestamp(airing_at, 0)?.with_timezone(&Local);
        if !(start..end).contains(&time.date_naive()) || episode == 0 {
            return None;
        }
        Some(Self {
            time,
            episode,
            page: Arc::new(page()?),
        })
    }
}

fn library_cards(library: &Library, start: NaiveDate, end: NaiveDate) -> Vec<Card> {
    library
        .entries
        .iter()
        .filter(|entry| !entry.is_manga() && entry.media_id != 0)
        .filter_map(|entry| {
            let next = entry.next_airing.as_ref()?;
            Card::new(start, end, next.airing_at, next.episode, || {
                Some(data::entry_page(entry))
            })
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Load {
    CacheOnly,
    Automatic,
    Refresh,
}

enum Update {
    Cached(week::Schedule),
    CacheOnly(Option<week::Schedule>),
    Done(Result<week::Schedule, String>),
}

struct Pending {
    updates: mpsc::Receiver<Update>,
    task: JoinHandle<()>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default)]
pub(super) struct ThisWeek {
    scope: Scope,
    clock: Option<(NaiveDate, Instant)>,
    month: Option<NaiveDate>,
    schedule: Option<week::Schedule>,
    cache_checked: bool,
    pending: Option<Pending>,
    error: Option<String>,
    check_after: Option<Instant>,
    rows_key: Option<(Scope, NaiveDate, u64)>,
    rows: BTreeMap<NaiveDate, Vec<Card>>,
}

impl ThisWeek {
    pub(super) fn clear_metadata(&mut self) {
        self.schedule = None;
        self.cache_checked = false;
        self.pending = None;
        self.error = None;
        self.check_after = None;
        self.rows_key = None;
        self.rows.clear();
    }

    fn today(&mut self, instant: Instant) -> NaiveDate {
        if let Some((date, due)) = self.clock
            && instant < due
        {
            return date;
        }
        let today = Local::now().date_naive();
        self.clock = Some((today, instant + CHECK_CLOCK));
        today
    }

    pub(super) fn poll(&mut self) {
        while let Some(update) = self
            .pending
            .as_ref()
            .and_then(|p| p.updates.try_recv().ok())
        {
            match update {
                Update::Cached(schedule) => self.apply_cached(schedule),
                Update::CacheOnly(schedule) => {
                    self.pending = None;
                    if let Some(schedule) = schedule {
                        self.apply_cached(schedule);
                    }
                }
                Update::Done(result) => {
                    self.pending = None;
                    match result {
                        Ok(schedule) => {
                            let age =
                                Duration::from_secs(now().saturating_sub(schedule.fetched_at));
                            self.check_after = Some(Instant::now() + week::TTL.saturating_sub(age));
                            self.schedule = Some(schedule);
                            self.rows_key = None;
                        }
                        Err(error) => {
                            self.check_after = Some(Instant::now() + week::TTL);
                            self.error = Some(error);
                        }
                    }
                }
            }
        }
    }

    fn apply_cached(&mut self, schedule: week::Schedule) {
        if self
            .schedule
            .as_ref()
            .is_none_or(|current| schedule.fetched_at >= current.fetched_at)
        {
            self.schedule = Some(schedule);
            self.rows_key = None;
        }
    }

    fn start(
        &mut self,
        ctx: &egui::Context,
        runtime: &tokio::runtime::Runtime,
        month: NaiveDate,
        load: Load,
    ) {
        let (start, end) = query_bounds(month);
        let (send, updates) = mpsc::channel();
        let ctx = ctx.clone();
        let task = runtime.spawn(async move {
            let cached = week::cached(start, end).await;
            if load == Load::CacheOnly {
                let _ = send.send(Update::CacheOnly(cached));
                ctx.request_repaint();
                return;
            }
            if let Some(cached) = cached {
                if load == Load::Automatic
                    && now()
                        .checked_sub(cached.fetched_at)
                        .is_some_and(|age| age < week::TTL.as_secs())
                {
                    let _ = send.send(Update::Done(Ok(cached)));
                    ctx.request_repaint();
                    return;
                }
                let _ = send.send(Update::Cached(cached));
                ctx.request_repaint();
            }
            let result = request_timeout::run(week::load(start, end, load == Load::Refresh)).await;
            let _ = send.send(Update::Done(result));
            ctx.request_repaint();
        });
        self.cache_checked = true;
        if load != Load::CacheOnly {
            self.error = None;
        }
        self.pending = Some(Pending { updates, task });
    }

    fn set_month(&mut self, month: NaiveDate) {
        if self.month != Some(month) {
            self.clear_metadata();
            self.month = Some(month);
        }
    }

    fn rows(&mut self, library: &Library, revision: u64, month: NaiveDate) {
        let key = (
            self.scope,
            month,
            if self.scope == Scope::Library {
                revision
            } else {
                0
            },
        );
        if self.rows_key == Some(key) {
            return;
        }
        self.rows_key = Some(key);
        self.rows.clear();
        let end = month + Months::new(1);
        let library_ids: HashSet<_> = if self.scope == Scope::Library {
            library
                .entries
                .iter()
                .filter(|entry| !entry.is_manga())
                .map(|entry| entry.media_id as usize)
                .collect()
        } else {
            HashSet::new()
        };
        let mut cards: Vec<_> = self
            .schedule
            .iter()
            .flat_map(|schedule| &schedule.airings)
            .filter(|airing| {
                self.scope == Scope::All
                    || airing
                        .media_id()
                        .is_some_and(|id| library_ids.contains(&id))
            })
            .filter_map(|airing| {
                Card::new(month, end, airing.airing_at, airing.episode, || {
                    airing.page()
                })
            })
            .collect();
        if self.scope == Scope::Library {
            let known: HashSet<_> = cards
                .iter()
                .map(|card| (card.page.id, card.episode))
                .collect();
            cards.extend(
                library_cards(library, month, end)
                    .into_iter()
                    .filter(|card| !known.contains(&(card.page.id, card.episode))),
            );
        }
        for card in cards {
            self.rows
                .entry(card.time.date_naive())
                .or_default()
                .push(card);
        }
        for cards in self.rows.values_mut() {
            cards.sort_unstable_by_key(|card| (card.time, card.page.id, card.episode));
        }
    }
}

fn month_start(date: NaiveDate) -> NaiveDate {
    date.with_day(1).expect("every month starts on day 1")
}

fn calendar_extent(month: NaiveDate) -> (NaiveDate, usize) {
    let leading = i64::from(month.weekday().num_days_from_monday());
    let days = (month + Months::new(1) - month).num_days();
    (
        month - Days::days(leading),
        ((leading + days + 6) / 7) as usize,
    )
}

fn query_bounds(month: NaiveDate) -> (i64, i64) {
    // Padding covers local dates in time zones on either side of UTC, including DST.
    let timestamp = |date: NaiveDate| date.and_time(chrono::NaiveTime::MIN).and_utc().timestamp();
    (
        timestamp(month - Days::days(1)),
        timestamp(month + Months::new(1) + Days::days(1)),
    )
}

fn weekday(day: Weekday) -> &'static str {
    match day {
        Weekday::Mon => tr!(week_mon),
        Weekday::Tue => tr!(week_tue),
        Weekday::Wed => tr!(week_wed),
        Weekday::Thu => tr!(week_thu),
        Weekday::Fri => tr!(week_fri),
        Weekday::Sat => tr!(week_sat),
        Weekday::Sun => tr!(week_sun),
    }
}

fn month_label(date: NaiveDate) -> String {
    let month = [
        tr!(calendar_january),
        tr!(calendar_february),
        tr!(calendar_march),
        tr!(calendar_april),
        tr!(calendar_may),
        tr!(calendar_june),
        tr!(calendar_july),
        tr!(calendar_august),
        tr!(calendar_september),
        tr!(calendar_october),
        tr!(calendar_november),
        tr!(calendar_december),
    ][date.month0() as usize];
    tr!(calendar_month; month, date.year())
}

impl Zanui {
    pub(super) fn home_week(&mut self, ui: &mut egui::Ui) {
        ui.scope(|ui| {
            ui.style_mut().interaction.selectable_labels = false;
            self.week_calendar(ui);
        });
    }

    fn week_calendar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(24.0);
        ui.heading(RichText::new(tr!(week_heading)).size(23.0).strong());
        ui.label(RichText::new(tr!(week_subtitle)).color(MUTED()));
        ui.add_space(14.0);
        let state = &mut self.this_week;
        let instant = Instant::now();
        let today = state.today(instant);
        let current = month_start(today);
        let month = state.month.unwrap_or(current);
        state.set_month(month);
        let mut open = None;
        widgets::contextual_panel(ui)
            .inner_margin(10)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let mut target = month;
                ui.horizontal_wrapped(|ui| {
                    for (scope, label) in [
                        (Scope::Library, tr!(week_my_library)),
                        (Scope::All, tr!(week_all)),
                    ] {
                        if widgets::segmented(ui, label, state.scope == scope).clicked() {
                            state.scope = scope;
                        }
                    }
                    if ui
                        .add_enabled_ui(!self.refreshing_cache && state.pending.is_none(), |ui| {
                            widgets::action(ui, Icon::Refresh, tr!(refresh), false)
                        })
                        .inner
                        .clicked()
                    {
                        let load = if state.scope == Scope::All {
                            Load::Refresh
                        } else {
                            Load::CacheOnly
                        };
                        state.rows_key = None;
                        state.start(ui.ctx(), &self.runtime, month, load);
                    }
                    if month != current && widgets::secondary(ui, tr!(week_today)).clicked() {
                        target = current;
                    }
                });
                widgets::divider(ui);
                let nav = month_label(month);
                // Stay in the date range AniList can represent with GraphQL Int timestamps.
                ui.horizontal(|ui| {
                    let previous = month
                        .checked_sub_months(Months::new(1))
                        .filter(|d| d.year() >= 1970);
                    if ui
                        .add_enabled_ui(previous.is_some(), |ui| {
                            widgets::icon_button(ui, Icon::Left, tr!(calendar_previous))
                        })
                        .inner
                        .clicked()
                        && let Some(previous) = previous
                    {
                        target = previous;
                    }
                    let center =
                        (ui.available_width() - 36.0 - ui.spacing().item_spacing.x).max(1.0);
                    ui.allocate_ui_with_layout(
                        vec2(center, 36.0),
                        egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                        |ui| {
                            ui.add(egui::Label::new(RichText::new(nav).strong()).truncate());
                        },
                    );
                    let next = month
                        .checked_add_months(Months::new(1))
                        .filter(|d| d.year() < 2038);
                    if ui
                        .add_enabled_ui(next.is_some(), |ui| {
                            widgets::icon_button(ui, Icon::Right, tr!(calendar_next))
                        })
                        .inner
                        .clicked()
                        && let Some(next) = next
                    {
                        target = next;
                    }
                });
                if target != month {
                    state.set_month(target);
                    ui.ctx().request_repaint();
                    return;
                }
                widgets::divider(ui);
                let visible = ui.is_rect_visible(egui::Rect::from_min_size(
                    ui.cursor().min,
                    vec2(ui.available_width(), 920.0),
                ));
                if visible {
                    ui.ctx().request_repaint_after(CHECK_CLOCK);
                }
                if visible
                    && state.scope == Scope::All
                    && !self.refreshing_cache
                    && state.pending.is_none()
                    && state.check_after.is_none_or(|due| instant >= due)
                {
                    state.start(ui.ctx(), &self.runtime, month, Load::Automatic);
                } else if visible
                    && state.scope == Scope::Library
                    && self.workspace.ready
                    && !self.refreshing_cache
                    && !state.cache_checked
                    && state.pending.is_none()
                {
                    state.start(ui.ctx(), &self.runtime, month, Load::CacheOnly);
                }
                if state.scope == Scope::All {
                    if state.pending.is_some() {
                        ui.horizontal_wrapped(|ui| {
                            ui.spinner();
                            ui.label(RichText::new(tr!(week_loading)).color(MUTED()));
                        });
                    } else if let Some(error) = &state.error {
                        let retry = ui
                            .horizontal_wrapped(|ui| {
                                ui.colored_label(GOLD(), tr!(week_error))
                                    .on_hover_text(error);
                                widgets::secondary(ui, tr!(week_retry)).clicked()
                            })
                            .inner;
                        if retry && !self.refreshing_cache {
                            state.start(ui.ctx(), &self.runtime, month, Load::Refresh);
                        }
                    }
                }
                state.rows(
                    &self.workspace.library,
                    self.workspace.library_revision(),
                    month,
                );
                open = calendar_grid(ui, &mut self.images, state, month, today);
            });
        if let Some(page) = open {
            self.open(ui.ctx(), page);
        }
    }
}

const CELL_HEIGHT: f32 = 126.0;
const CELL_GAP: f32 = 5.0;
const EPISODE_ROW_HEIGHT: f32 = 18.0;

fn calendar_grid(
    ui: &mut egui::Ui,
    images: &mut Images,
    state: &ThisWeek,
    month: NaiveDate,
    today: NaiveDate,
) -> Option<Arc<AnimePage>> {
    let (first, weeks) = calendar_extent(month);
    let width = ui.available_width();
    let cell_width = ((width - 6.0 * CELL_GAP) / 7.0).floor().max(108.0);
    let mut open = None;
    let grid = |ui: &mut egui::Ui| {
        ui.spacing_mut().item_spacing = vec2(CELL_GAP, CELL_GAP);
        ui.horizontal_top(|ui| {
            for day in [
                Weekday::Mon,
                Weekday::Tue,
                Weekday::Wed,
                Weekday::Thu,
                Weekday::Fri,
                Weekday::Sat,
                Weekday::Sun,
            ] {
                ui.allocate_ui_with_layout(
                    vec2(cell_width, 24.0),
                    egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                    |ui| {
                        ui.label(
                            RichText::new(weekday(day))
                                .size(12.0)
                                .strong()
                                .color(MUTED()),
                        );
                    },
                );
            }
        });
        for week in 0..weeks {
            ui.horizontal_top(|ui| {
                for column in 0..7 {
                    let date = first + Days::days((week * 7 + column) as i64);
                    let (rect, _) =
                        ui.allocate_exact_size(vec2(cell_width, CELL_HEIGHT), egui::Sense::hover());
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let cards = state.rows.get(&date).map_or(&[][..], Vec::as_slice);
                    let mut cell = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt(date)
                            .max_rect(rect)
                            .layout(egui::Layout::top_down(egui::Align::LEFT)),
                    );
                    cell.set_clip_rect(ui.clip_rect().intersect(rect));
                    let (text, muted) = day_backdrop(&mut cell, images, rect, cards, date == today);
                    let mut content = cell.new_child(
                        egui::UiBuilder::new()
                            .id_salt("text")
                            .max_rect(rect.shrink(6.0))
                            .layout(egui::Layout::top_down(egui::Align::LEFT)),
                    );
                    content.set_width((cell_width - 12.0).max(1.0));
                    content.spacing_mut().item_spacing = vec2(3.0, 1.0);
                    content.label(
                        RichText::new(date.day().to_string())
                            .size(13.0)
                            .strong()
                            .color(if date == today {
                                ACCENT()
                            } else if date.month() != month.month() {
                                muted.gamma_multiply(0.45)
                            } else {
                                muted
                            }),
                    );
                    content.add_space(3.0);
                    if !cards.is_empty() {
                        let height =
                            (rect.bottom() - 6.0 - content.next_widget_position().y).max(1.0);
                        content.spacing_mut().interact_size.y = EPISODE_ROW_HEIGHT;
                        egui::ScrollArea::vertical()
                            .id_salt(("episodes", state.scope == Scope::All))
                            .max_height(height)
                            .auto_shrink([false, true])
                            .scroll_source(widgets::background_scroll_source(ui.ctx()))
                            .show_rows(
                                &mut content,
                                EPISODE_ROW_HEIGHT,
                                cards.len(),
                                |ui, rows| {
                                    for card in &cards[rows] {
                                        if let Some(page) = episode_row(ui, card, text, muted) {
                                            open = Some(page);
                                        }
                                    }
                                },
                            );
                    }
                }
            });
        }
    };
    if width < 7.0 * cell_width + 6.0 * CELL_GAP {
        egui::ScrollArea::horizontal()
            .id_salt("airing-calendar-grid")
            .auto_shrink([false, true])
            .show(ui, grid);
    } else {
        ui.scope(grid);
    }
    open
}

fn day_backdrop(
    ui: &mut egui::Ui,
    images: &mut Images,
    rect: egui::Rect,
    cards: &[Card],
    today: bool,
) -> (egui::Color32, egui::Color32) {
    let artwork = cards.iter().find_map(|card| {
        card.page
            .banner
            .as_ref()
            .filter(|image| !matches!(image, ImageType::Missing))
            .or_else(|| {
                (!matches!(card.page.image, ImageType::Missing)).then_some(&card.page.image)
            })
    });
    let painted = if let Some(source) = artwork {
        images.paint_with_radius(ui, source, rect.size(), "", 6);
        ui.painter()
            .rect_filled(rect, 6, egui::Color32::from_black_alpha(188));
        true
    } else {
        ui.painter().rect_filled(
            rect,
            6,
            super::theme::alpha(
                if today { ACCENT() } else { TEXT() },
                if today { 22 } else { 10 },
            ),
        );
        false
    };
    if today {
        ui.painter().rect_stroke(
            rect,
            6,
            egui::Stroke::new(1.0, ACCENT()),
            egui::StrokeKind::Inside,
        );
    }
    if painted {
        (egui::Color32::WHITE, egui::Color32::from_gray(198))
    } else {
        (TEXT(), MUTED())
    }
}

fn episode_row(
    ui: &mut egui::Ui,
    card: &Card,
    text: egui::Color32,
    muted: egui::Color32,
) -> Option<Arc<AnimePage>> {
    let title = data::anime_title(ui.ctx(), &card.page);
    let time = card.time.format("%H:%M");
    let label = tr!(calendar_episode; card.episode);
    let full = format!(
        "{title}\n{}",
        tr!(week_episode_time; episode = card.episode, time = time)
    );
    let response = ui
        .horizontal(|ui| {
            let metadata =
                ui.painter()
                    .layout_no_wrap(label, egui::FontId::proportional(11.0), muted);
            let width =
                (ui.available_width() - metadata.size().x - ui.spacing().item_spacing.x).max(1.0);
            ui.add_sized(
                vec2(width, 16.0),
                egui::Label::new(RichText::new(title).size(12.0).color(text)).truncate(),
            );
            ui.label(metadata);
        })
        .response
        .interact(egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(full);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), title));
    response
        .navigation_clicked()
        .then(|| Arc::clone(&card.page))
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::cache::{MediaKind, NextAiring};

    #[test]
    fn calendar_lines_up_monday_columns_and_month_boundaries() {
        let feb = NaiveDate::from_ymd_opt(2026, 2, 1).unwrap();
        assert_eq!(
            calendar_extent(feb),
            (NaiveDate::from_ymd_opt(2026, 1, 26).unwrap(), 5)
        );
        let aug = NaiveDate::from_ymd_opt(2026, 8, 1).unwrap();
        assert_eq!(calendar_extent(aug).1, 6);
    }

    #[test]
    fn newly_added_anime_appears_from_cached_schedule_without_refresh() {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap(),
        );
        let mut app = Zanui::empty(runtime);
        let today = NaiveDate::from_ymd_opt(2026, 2, 4).unwrap();
        let airing_at =
            chrono::TimeZone::from_local_datetime(&Local, &today.and_hms_opt(12, 0, 0).unwrap())
                .single()
                .unwrap()
                .timestamp();
        app.this_week.clock = Some((today, Instant::now() + CHECK_CLOCK));
        app.this_week.set_month(month_start(today));
        app.this_week.apply_cached(week::Schedule {
            fetched_at: 1,
            airings: vec![serde_json::from_value(serde_json::json!({
                "airingAt": airing_at,
                "episode": 4,
                "media": {"id": 7, "type": "ANIME", "isAdult": false, "title": {"userPreferred": "New title"}}
            })).unwrap()],
        });
        app.this_week.cache_checked = true;
        app.workspace.ready = true;
        let ctx = egui::Context::default();
        let frame = |app: &mut Zanui| {
            crate::frontend::tests::run_ui(&ctx, egui::RawInput::default(), |ui| app.home_week(ui))
        };
        frame(&mut app);
        assert!(app.this_week.rows.is_empty());
        app.workspace.add_direct(
            &AnimePage {
                id: 7,
                title: "New title".into(),
                media_type: Some(MediaKind::Anime),
                ..Default::default()
            },
            true,
        );
        frame(&mut app);
        assert_eq!(app.this_week.rows[&today][0].page.id, 7);
        assert!(app.this_week.pending.is_none());
    }

    #[test]
    fn crowded_calendar_day_scrolls_to_the_last_airing() {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap(),
        );
        let mut app = Zanui::empty(runtime);
        let today = NaiveDate::from_ymd_opt(2026, 2, 4).unwrap();
        let airing_at =
            chrono::TimeZone::from_local_datetime(&Local, &today.and_hms_opt(12, 0, 0).unwrap())
                .single()
                .unwrap()
                .timestamp();
        app.this_week.clock = Some((today, Instant::now() + CHECK_CLOCK));
        for id in 1..=12 {
            let entry = app.workspace.library.add(&AnimePage {
                id,
                title: format!("Airing {id}"),
                media_type: Some(MediaKind::Anime),
                ..Default::default()
            });
            entry.next_airing = Some(NextAiring {
                episode: 4,
                airing_at,
            });
        }
        let ctx = egui::Context::default();
        let frame = |app: &mut Zanui, events, time| {
            crate::frontend::tests::run_ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(1100.0, 900.0),
                    )),
                    events,
                    time: Some(time),
                    ..Default::default()
                },
                |ui| app.home_week(ui),
            )
        };
        let position = |output: &egui::FullOutput, label: &str| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    let center = text.pos + text.galley.size() * 0.5;
                    shape.clip_rect.contains(center).then_some(center)
                }
                _ => None,
            })
        };
        let first = frame(&mut app, vec![], 0.0);
        let pointer = position(&first, "Airing 1").unwrap();
        let date = position(&first, "4").unwrap();
        assert!(position(&first, "Airing 12").is_none());
        frame(
            &mut app,
            vec![
                egui::Event::PointerMoved(pointer),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0.0, -500.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            0.05,
        );
        let mut last = frame(&mut app, vec![], 0.1);
        for step in 3..=12 {
            last = frame(&mut app, vec![], f64::from(step) * 0.05);
        }
        assert!(position(&last, "Airing 12").is_some());
        assert_eq!(position(&last, "4"), Some(date));
    }

    #[test]
    fn calendar_renders_library_airings_on_multiple_days_without_a_request() {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap(),
        );
        let mut app = Zanui::empty(runtime);
        let today = NaiveDate::from_ymd_opt(2026, 2, 4).unwrap();
        let time =
            chrono::TimeZone::from_local_datetime(&Local, &today.and_hms_opt(12, 30, 0).unwrap())
                .single()
                .unwrap()
                .timestamp();
        app.this_week.clock = Some((today, Instant::now() + CHECK_CLOCK));
        for (id, kind, title, airing_at) in [
            (1, MediaKind::Anime, "Today’s show", time),
            (2, MediaKind::Anime, "Another show", time + 86_400),
            (3, MediaKind::Manga, "Manga never airs", time),
        ] {
            let entry = app.workspace.library.add(&AnimePage {
                id,
                media_type: Some(kind),
                title: title.into(),
                ..Default::default()
            });
            entry.next_airing = Some(NextAiring {
                episode: 4,
                airing_at,
            });
        }
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(1100.0, 900.0),
            )),
            ..Default::default()
        };
        let output = crate::frontend::tests::run_ui(&ctx, input, |ui| app.home_week(ui));
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        for label in [
            "Airing Calendar",
            "February 2026",
            "Mon",
            "Sun",
            "Today’s show",
            "Another show",
            "Ep. 4",
        ] {
            assert!(labels.contains(&label), "missing {label}: {labels:?}");
        }
        assert!(!labels.contains(&"Manga never airs"));
        assert!(app.this_week.pending.is_none());
    }
}
