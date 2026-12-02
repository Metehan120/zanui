use super::data::{self, BrowseMedia, Feed, Request, plain_text};
use super::theme::{ACCENT, MUTED, TEXT};
use super::widgets;
use super::widgets::{Icon, action, eyebrow, metadata};
use super::{Detail, List, Message, View, Zanui};
use crate::frontend::i18n::tr;
use crate::frontend::preview::NavigationResponse;
use eframe::egui::{self, Color32, RichText, Stroke, vec2};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use zanui::backend::cache::{AnimePage, ImageType};

pub(super) const SLIDE_INTERVAL: Duration = Duration::from_secs(8);
pub(super) const SLIDE_TRANSITION_SECONDS: f64 = 0.4;

#[derive(Clone, Copy)]
pub(super) struct SlideVisual {
    pub(super) offset: f32,
    pub(super) opacity: f32,
    pub(super) active: bool,
}

impl SlideVisual {
    const STILL: Self = Self {
        offset: 0.0,
        opacity: 1.0,
        active: false,
    };
}

struct SlideTransition {
    page_id: usize,
    index: usize,
    started: Option<f64>,
    direction: f32,
}

#[derive(Default)]
pub(super) struct Slideshow {
    ids: Vec<usize>,
    index: usize,
    next_at: Option<Instant>,
    bounds: Option<egui::Rect>,
    transition: Option<SlideTransition>,
}

impl Slideshow {
    pub(super) fn sync(&mut self, ids: &[usize], now: Instant) {
        let ids = &ids[..ids.len().min(5)];
        if self.ids != ids {
            self.ids = ids.to_vec();
            self.index = 0;
            self.next_at = Some(now + SLIDE_INTERVAL);
            self.transition = None;
        }
    }

    pub(super) fn index(&self) -> usize {
        self.index
    }
    pub(super) fn len(&self) -> usize {
        self.ids.len()
    }

    pub(super) fn select(&mut self, index: usize, now: Instant) {
        self.index = index.min(self.ids.len().saturating_sub(1));
        self.next_at = Some(now + SLIDE_INTERVAL);
    }

    pub(super) fn visual(&mut self, page_id: usize, now: f64, reduced: bool) -> SlideVisual {
        let Some(transition) = self.transition.as_mut() else {
            self.transition = Some(SlideTransition {
                page_id,
                index: self.index,
                started: None,
                direction: 1.0,
            });
            return SlideVisual::STILL;
        };
        if transition.page_id != page_id {
            let count = self.ids.len().max(1);
            let forward = (self.index + count - transition.index.min(count - 1)) % count;
            transition.direction = if forward <= count / 2 { 1.0 } else { -1.0 };
            transition.page_id = page_id;
            transition.index = self.index;
            transition.started = (!reduced).then_some(now);
        }
        if reduced {
            transition.started = None;
        }
        let Some(started) = transition.started else {
            return SlideVisual::STILL;
        };
        let progress = ((now - started) / SLIDE_TRANSITION_SECONDS).clamp(0.0, 1.0) as f32;
        if progress >= 1.0 {
            transition.started = None;
            return SlideVisual::STILL;
        }
        let remaining = 1.0 - progress * progress * (3.0 - 2.0 * progress);
        SlideVisual {
            offset: 24.0 * remaining * transition.direction,
            opacity: 1.0 - 0.9 * remaining,
            active: true,
        }
    }

    pub(super) fn advance(&mut self, now: Instant, automatic: bool, paused: bool) -> bool {
        if self.len() < 2 || !automatic || paused {
            self.next_at = None;
            return false;
        }
        let next = self.next_at.get_or_insert(now + SLIDE_INTERVAL);
        if now < *next {
            return false;
        }
        self.select((self.index + 1) % self.len(), now);
        true
    }
}

fn spotlight_animated_content<R>(
    ui: &mut egui::Ui,
    visual: SlideVisual,
    draw: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    if !visual.active {
        return draw(ui);
    }
    let bounds = ui.available_rect_before_wrap();
    let offset = vec2(visual.offset, 0.0);
    let mut content = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("spotlight-motion")
            .max_rect(bounds.translate(offset)),
    );
    // Auto-height columns may begin with zero available height. Clip horizontal
    // motion without hiding text that extends the column as it is laid out.
    let mut clip = ui.clip_rect();
    clip.min.x = clip.min.x.max(bounds.min.x);
    clip.max.x = clip.max.x.min(bounds.max.x);
    content.set_clip_rect(clip);
    content.set_opacity(visual.opacity * ui.opacity());
    let result = draw(&mut content);
    // Reserve the final geometry, not the moving content's temporary position.
    ui.allocate_space(content.min_rect().size());
    result
}

fn spotlight_icon_control(
    ui: &mut egui::Ui,
    key: &str,
    symbol: Icon,
    label: &str,
) -> egui::Response {
    let (_, rect) = ui.allocate_space(vec2(28.0, 28.0));
    let response = ui.interact(
        rect,
        egui::Id::unique("spotlight-controls").with(key),
        egui::Sense::click(),
    );
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), label));
    if response.hovered() || response.has_focus() {
        ui.painter()
            .rect_filled(rect.shrink(1.0), 14, super::theme::alpha(ACCENT(), 22));
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.shrink(1.0),
            14,
            Stroke::new(1.0, ACCENT()),
            egui::StrokeKind::Inside,
        );
    }
    widgets::icon(
        ui.painter(),
        egui::Rect::from_center_size(rect.center(), vec2(14.0, 14.0)),
        symbol,
        if response.enabled() && (response.hovered() || response.has_focus()) {
            TEXT()
        } else {
            MUTED()
        },
    );
    response
        .on_hover_text(label)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

impl Zanui {
    pub(super) fn spotlight_page(&self) -> Option<Arc<AnimePage>> {
        let page = self.listings[&List::Trending]
            .items
            .get(self.spotlight_slideshow.index())?;
        Some(
            self.spotlight
                .as_ref()
                .filter(|detail| detail.page.id == page.id)
                .map_or_else(|| Arc::clone(page), |detail| Arc::clone(&detail.page)),
        )
    }

    pub(super) fn spotlight_background(&self) -> Option<ImageType> {
        self.listings[&List::Trending]
            .items
            .first()
            .map(|page| page.banner.as_ref().unwrap_or(&page.image).clone())
    }

    pub(super) fn update_spotlight_slideshow(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let ids: Vec<_> = self.listings[&List::Trending]
            .items
            .iter()
            .take(5)
            .map(|page| page.id)
            .collect();
        self.spotlight_slideshow.sync(&ids, now);
        let hovered = self.spotlight_slideshow.bounds.is_some_and(|bounds| {
            ctx.input(|input| {
                input
                    .pointer
                    .hover_pos()
                    .is_some_and(|pos| bounds.contains(pos))
            })
        });
        let paused = self.view != View::Home
            || self.refreshing_cache
            || hovered
            || self.preview.is_open()
            || self.workspace.collection.is_editing()
            || ctx.egui_wants_keyboard_input()
            || ctx.input(|input| !input.focused);
        self.spotlight_slideshow
            .advance(now, !widgets::reduced_motion(ctx), paused);
        if let Some(deadline) = self.spotlight_slideshow.next_at {
            if !paused && !widgets::reduced_motion(ctx) && self.spotlight_slideshow.len() > 1 {
                ctx.request_repaint_after(deadline.saturating_duration_since(now));
            }
        }
    }
    pub(super) fn refresh_spotlight(&mut self, ctx: &egui::Context, force: bool) {
        use std::time::Instant;
        use zanui::backend::anilist::ANILIST_CLIENT;

        if self.refreshing_cache {
            return;
        }
        let Some(page) = self.listings[&List::Trending]
            .items
            .get(self.spotlight_slideshow.index())
            .cloned()
        else {
            return;
        };
        if let Some(detail) = &self.spotlight
            && detail.page.id == page.id
        {
            if !force && (detail.loading || detail.refreshed_at.is_some()) {
                return;
            }
        }
        let Ok(id) = u32::try_from(page.id) else {
            return;
        };
        let generation = self
            .spotlight
            .as_ref()
            .map_or(1, |detail| detail.generation + 1);
        if let Some(detail) = &mut self.spotlight
            && let Some(task) = detail.task.take()
        {
            task.abort();
        }
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        let fallback = Arc::clone(&page);
        let task = self.runtime.spawn(async move {
            let result = super::request_timeout::run(async {
                if force {
                    ANILIST_CLIENT
                        .refresh_media_by_id(id)
                        .await
                        .map_err(|error| error.to_string())
                } else {
                    Ok(ANILIST_CLIENT
                        .cached_media_by_id(id)
                        .await
                        .unwrap_or_else(|| (*fallback).clone()))
                }
            })
            .await;
            let _ = sender.send(Message::Spotlight { generation, result });
            ctx.request_repaint();
        });
        self.spotlight = Some(Detail {
            page,
            refreshed_at: Some(Instant::now()),
            generation,
            loading: true,
            error: None,
            task: Some(task),
        });
    }

    pub(super) fn home_media(&self) -> BrowseMedia {
        self.listings[&List::Trending]
            .request
            .as_ref()
            .and_then(Request::media)
            .unwrap_or_default()
    }

    pub(super) fn set_home_media(&mut self, ctx: &egui::Context, media: BrowseMedia) {
        if self.refreshing_cache || media == self.home_media() {
            return;
        }
        if let Some(detail) = &mut self.spotlight {
            if let Some(task) = detail.task.take() {
                task.abort();
            }
            // Invalidate already-queued results as well as the running task.
            detail.generation += 1;
            detail.loading = false;
            detail.refreshed_at = None;
        }
        for (list, feed) in [
            (List::Trending, Feed::Trending),
            (List::Popular, Feed::Popular),
            (List::Upcoming, Feed::Upcoming),
        ] {
            self.load(ctx, list, Request::feed_for(feed, media), false);
        }
    }

    /// Whether Home can render this target in its currently selected media mode.
    pub(super) fn home_jump_available(&self, target: super::jumps::Jump) -> bool {
        use super::jumps::Jump;

        match target {
            Jump::Spotlight => !self.listings[&List::Trending].items.is_empty(),
            Jump::Trending | Jump::Popular | Jump::Upcoming | Jump::AiringCalendar => true,
            Jump::ContinueWatching | Jump::ContinueReading => {
                let manga = target == Jump::ContinueReading;
                let current_is_manga = self.home_media() == BrowseMedia::Manga;
                (!self.refreshing_cache || manga == current_is_manga)
                    && self.workspace.has_continue_media(manga)
            }
            Jump::HomeRecommendations => self.home_recommendations_visible(),
            _ => false,
        }
    }

    pub(super) fn home(&mut self, ui: &mut egui::Ui) {
        use super::jumps::{self, Jump};
        let media = self.home_media();
        if self.workspace.glass_home_page {
            let fill = super::theme::alpha(super::theme::SIDEBAR(), 170);
            let inactive = &mut ui.visuals_mut().widgets.inactive;
            inactive.bg_fill = fill;
            inactive.weak_bg_fill = fill;
        }
        let ids: Vec<_> = self.listings[&List::Trending]
            .items
            .iter()
            .take(5)
            .map(|page| page.id)
            .collect();

        self.spotlight_slideshow.sync(&ids, Instant::now());
        let feature = self.spotlight_page();
        if let Some(page) = feature {
            jumps::anchor(ui, Jump::Spotlight);
            let bounds = self.hero(ui, page);
            self.spotlight_slideshow.bounds = Some(bounds);
        } else {
            widgets::contextual_panel(ui)
                .inner_margin(28)
                .show(ui, |ui| {
                    eyebrow(ui, tr!(welcome_to_your_next_obsession));
                    ui.add_space(14.0);
                    ui.heading(RichText::new(tr!(great_stories_start_here)).size(36.0));
                    ui.label(
                        RichText::new(tr!(discover_what_s_trending_find_an_old)).color(MUTED()),
                    );
                    ui.add_space(20.0);
                    if action(ui, Icon::Discover, tr!(explore_the_catalog), true).clicked() {
                        self.navigate(ui.ctx(), View::Discover);
                    }
                    ui.add_space(10.0);
                });
        }
        let continue_page = match media {
            BrowseMedia::Anime => self.workspace.continue_watching(ui, &mut self.images),
            BrowseMedia::Manga => self.workspace.continue_reading(ui, &mut self.images),
        };
        if let Some(page) = continue_page {
            self.open(ui.ctx(), Arc::new(page));
        }
        ui.add_space(30.0);
        for (list, jump, title, subtitle, feed) in [
            (
                List::Trending,
                Jump::Trending,
                tr!(in_the_conversation),
                if media == BrowseMedia::Manga {
                    tr!(the_manga_everyone_is_talking_about)
                } else {
                    tr!(the_anime_everyone_is_talking_about)
                },
                Feed::Trending,
            ),
            (
                List::Popular,
                Jump::Popular,
                tr!(worth_the_obsession),
                tr!(big_worlds_unforgettable_characters_all_time_favorites),
                Feed::Popular,
            ),
            (
                List::Upcoming,
                Jump::Upcoming,
                tr!(on_the_horizon),
                tr!(home_your_next_obsession_is_on_its_way),
                Feed::Upcoming,
            ),
        ] {
            jumps::anchor(ui, jump);
            let viewport_width = ui.available_width();
            let card_width = viewport_width.clamp(1.0, 188.0);
            let state = &self.listings[&list];
            let count = state.items.len();
            let tail = if state.has_next_page && count > 0 {
                176.0
            } else {
                0.0
            };
            let content_width = (count as f32 * (card_width + 16.0) - 16.0 + tail).max(0.0);
            let max_offset = (content_width - viewport_width).max(0.0);
            let scroll_id = ui.make_persistent_id(("home-shelf", list));
            let offset = egui::scroll_area::State::load(ui.ctx(), scroll_id)
                .map_or(0.0, |state| state.clamped_offset().x);
            let step =
                ((viewport_width / (card_width + 16.0)).floor().max(1.0)) * (card_width + 16.0);
            let mut target = None;
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    vec2((viewport_width - 184.0).max(1.0), 0.0),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        ui.heading(RichText::new(title).size(23.0));
                        ui.label(RichText::new(subtitle).color(MUTED()));
                    },
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui
                        .add(
                            egui::Button::new(RichText::new(tr!(view_all)).color(ACCENT()))
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE)
                                .corner_radius(8),
                        )
                        .clicked()
                    {
                        self.feed = feed;
                        self.discover_filters.set_media(media);
                        self.visit(View::Discover);
                        self.discover(ui.ctx());
                    }
                    if ui
                        .add_enabled_ui(offset < max_offset - 1.0, |ui| {
                            widgets::icon_button(ui, Icon::Right, tr!(next_titles))
                        })
                        .inner
                        .clicked()
                    {
                        target = Some((offset + step).min(max_offset));
                    }
                    if ui
                        .add_enabled_ui(offset > 1.0, |ui| {
                            widgets::icon_button(ui, Icon::Left, tr!(previous_titles))
                        })
                        .inner
                        .clicked()
                    {
                        target = Some((offset - step).max(0.0));
                    }
                });
            });
            ui.add_space(18.0);
            self.shelf(ui, list, card_width, target);
            self.list_feedback(ui, list, false);
            ui.add_space(30.0);
        }
        if self.view == View::Home && media == BrowseMedia::Anime {
            self.home_recommendations(ui);
        }
        if self.view == View::Home {
            jumps::anchor(ui, Jump::AiringCalendar);
            self.home_week(ui);
        }
    }

    pub(super) fn hero(&mut self, ui: &mut egui::Ui, page: Arc<AnimePage>) -> egui::Rect {
        let title = data::anime_title(ui.ctx(), &page);
        let visual = self.spotlight_slideshow.visual(
            page.id,
            ui.input(|input| input.time),
            widgets::reduced_motion(ui.ctx()),
        );
        if visual.active && ui.is_rect_visible(ui.available_rect_before_wrap()) {
            ui.ctx().request_repaint();
        }
        let frame = if self.view == View::Home && !self.workspace.glass_home_page {
            widgets::glass_panel().fill(super::theme::alpha(super::SURFACE(), 190))
        } else {
            widgets::contextual_panel(ui)
        };
        frame
            .inner_margin(16)
            .show(ui, |ui| {
                // Keep the surface aligned with the shelves even when its copy is short.
                ui.set_width(ui.available_width());
                let width = ui.available_width();
                if width >= 560.0 {
                    let poster = (width * 0.2).clamp(120.0, 160.0);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 20.0;
                        spotlight_animated_content(ui, visual, |ui| {
                            use super::detail::Artwork;
                            let response = self.images.paint_with_radius(
                                ui,
                                &page.image,
                                vec2(poster, poster * 1.42),
                                title,
                                10,
                            );
                            if ui.is_rect_visible(response.rect) {
                                let response = response
                                    .interact(egui::Sense::click())
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                response.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::Role::Button,
                                        response.enabled(),
                                        title,
                                    )
                                });
                                Artwork::Poster.title_save_menu(
                                    &response,
                                    &page,
                                    !self.saving_detail_artwork,
                                );
                                if response.clicked() {
                                    self.open_full(ui.ctx(), Arc::clone(&page));
                                }
                            }
                        });
                        ui.allocate_ui_with_layout(
                            vec2(width - poster - 20.0, 0.0),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                ui.set_width(width - poster - 20.0);
                                self.spotlight_header(ui);
                                ui.add_space(4.0);
                                ui.scope(|ui| {
                                    ui.set_max_width(ui.available_width().min(920.0));
                                    spotlight_animated_content(ui, visual, |ui| {
                                        self.hero_copy(ui, &page)
                                    });
                                });
                            },
                        );
                    });
                } else {
                    self.spotlight_header(ui);
                    ui.add_space(4.0);
                    spotlight_animated_content(ui, visual, |ui| self.hero_copy(ui, &page));
                }
            })
            .response
            .rect
    }

    fn spotlight_header(&mut self, ui: &mut egui::Ui) {
        let count = self.spotlight_slideshow.len();
        if count < 2 {
            eyebrow(ui, tr!(in_the_spotlight));
            return;
        }
        let width = ui.available_width();
        let controls_width = count as f32 * 24.0 + 58.0;
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 28.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.allocate_ui_with_layout(
                    vec2((width - controls_width - 8.0).max(0.0), 28.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_min_size(vec2((width - controls_width - 8.0).max(0.0), 28.0));
                        if width >= 360.0 {
                            eyebrow(ui, tr!(in_the_spotlight));
                        }
                    },
                );
                ui.allocate_ui_with_layout(
                    vec2(controls_width, 28.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.add_enabled_ui(!self.refreshing_cache, |ui| {
                            ui.horizontal(|ui| {
                                let mut selected = self.spotlight_slideshow.index();
                                if spotlight_icon_control(
                                    ui,
                                    "previous",
                                    Icon::Left,
                                    tr!(previous_spotlight),
                                )
                                .clicked()
                                {
                                    selected = (selected + count - 1) % count;
                                }
                                for index in 0..count {
                                    let (_, rect) = ui.allocate_space(vec2(22.0, 28.0));
                                    let response = ui.interact(
                                        rect,
                                        egui::Id::unique("spotlight-controls")
                                            .with(("slide", index)),
                                        egui::Sense::click(),
                                    );
                                    let active = index == self.spotlight_slideshow.index();
                                    let label = tr!(show_trending; index + 1);
                                    response.widget_info(|| {
                                        egui::WidgetInfo::selected(
                                            egui::Role::Button,
                                            response.enabled(),
                                            active,
                                            &label,
                                        )
                                    });
                                    let color = if active {
                                        ACCENT()
                                    } else if response.hovered() {
                                        TEXT()
                                    } else {
                                        MUTED().gamma_multiply(0.55)
                                    };
                                    let indicator = egui::Rect::from_center_size(
                                        rect.center(),
                                        vec2(if active { 20.0 } else { 6.0 }, 6.0),
                                    );
                                    ui.painter().rect_filled(indicator, 3, color);
                                    if response.has_focus() {
                                        ui.painter().rect_stroke(
                                            rect.shrink(1.0),
                                            8,
                                            Stroke::new(1.0, ACCENT()),
                                            egui::StrokeKind::Inside,
                                        );
                                    }
                                    if response
                                        .on_hover_text(label)
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        selected = index;
                                    }
                                }
                                if spotlight_icon_control(
                                    ui,
                                    "next",
                                    Icon::Right,
                                    tr!(next_spotlight),
                                )
                                .clicked()
                                {
                                    selected = (selected + 1) % count;
                                }

                                if selected != self.spotlight_slideshow.index() {
                                    self.spotlight_slideshow.select(selected, Instant::now());
                                    ui.ctx().request_repaint();
                                }
                            });
                        });
                    },
                );
            });
        });
    }

    pub(super) fn hero_copy(&mut self, ui: &mut egui::Ui, page: &Arc<AnimePage>) {
        widgets::clamped_heading(ui, data::anime_title(ui.ctx(), page), 28.0, 2);
        ui.add_space(6.0);
        metadata(ui, page);
        ui.add_space(8.0);
        let description = plain_text(&page.description);
        widgets::clamped_text(
            ui,
            if description.is_empty() {
                tr!(a_new_world_is_waiting_find_your)
            } else {
                &description
            },
            14.0,
            MUTED(),
            2,
        );
        ui.add_space(12.0);
        let explore = action(
            ui,
            Icon::Right,
            if page.media_type == Some(zanui::backend::cache::MediaKind::Manga) {
                tr!(explore_this_manga)
            } else {
                tr!(explore_this_anime)
            },
            true,
        );
        super::card_menu::show(&explore, page);
        if explore.navigation_clicked() {
            self.open(ui.ctx(), Arc::clone(page));
        }
    }
}
