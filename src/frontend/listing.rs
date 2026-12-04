use super::data::{self, Request, media_format_label};
use super::theme::{BORDER, GOLD, MUTED, SURFACE, TEXT};
use super::widgets::{self, listing_feedback};

use super::{List, Listing, View, Zanui, images::Images};
use crate::frontend::i18n::tr;
use crate::frontend::preview::NavigationResponse;
use eframe::egui::{self, FontId, RichText, vec2};
use std::sync::Arc;
use zanui::backend::cache::AnimePage;

impl View {
    pub(super) fn visible_lists(self) -> &'static [List] {
        match self {
            Self::Home => &[List::Trending, List::Popular, List::Upcoming],
            Self::Discover => &[List::Discover],
            Self::Search => &[List::Search],
            Self::Detail => &[List::Recommendations, List::Prequels, List::Sequels],
            Self::Library
            | Self::ManualLibrary
            | Self::Characters
            | Self::Studios
            | Self::Statistics
            | Self::Account
            | Self::Settings => &[],
        }
    }
}

impl Listing {
    pub(super) fn reset(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        *self = Self {
            generation: self.generation + 1,
            ..Default::default()
        };
    }
}

impl Zanui {
    pub(super) fn shelf(
        &mut self,
        ui: &mut egui::Ui,
        list: List,
        card_width: f32,
        target: Option<f32>,
    ) -> egui::scroll_area::ScrollAreaOutput<()> {
        let state = &self.listings[&list];
        let items = &state.items;
        let loading = state.loading;

        let reveal = state.reveal;
        let request = state.request.clone();
        let mut selected = None;

        let mut scroll = egui::ScrollArea::horizontal()
            .id_salt(("home-shelf", list))
            .auto_shrink([false, true])
            .max_height(360.0)
            .scroll_source(widgets::background_scroll_source(ui.ctx()));
        if let Some(Request::Recommendations { id, .. }) = &request {
            scroll = scroll.id_salt(("anime-recommendations", id));
        }
        if let Some(target) = target {
            scroll = scroll.horizontal_scroll_offset(target);
        }
        let hover_id = ui.make_persistent_id(("shelf-scrollbar-hover", list));
        let previous_scroll_style = ui.spacing().scroll;
        ui.spacing_mut().scroll = widgets::proximity_style(ui, hover_id, true);
        let shelf_bounds = ui.available_rect_before_wrap();

        let output = scroll.show(ui, |ui| {
            // ScrollArea expands its paint clip for widget strokes; keep cards
            // contained within the shelf viewport.
            let mut clip = ui.clip_rect();
            clip.min.x = clip.min.x.max(shelf_bounds.left());
            clip.max.x = clip.max.x.min(shelf_bounds.right());
            ui.set_clip_rect(clip);

            ui.push_id(("home-shelf-content", list), |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let mut card_size = vec2(card_width, 0.0);
                    for (index, page) in items.iter().enumerate() {
                        let rect = egui::Rect::from_min_size(ui.next_widget_position(), card_size);
                        let focused = ui.memory(|memory| {
                            memory.has_focus(ui.scope_id().with(("anime", page.id)))
                        });

                        // Measure once, then reserve space without laying out
                        // text/widgets for cards clipped horizontally or vertically.
                        if index > 0 && !ui.is_rect_visible(rect) && !focused {
                            ui.allocate_space(card_size);
                            continue;
                        }

                        let response =
                            animated_card(ui, &mut self.images, page, card_width, reveal, index);
                        card_size = response.rect.size();
                        if card_activated(ui, &response) {
                            selected = Some(Arc::clone(page));
                        }

                        if response.has_focus() {
                            response.scroll_to_me(Some(egui::Align::Center));
                        }
                    }
                    if loading && !items.is_empty() {
                        shelf_loading_status(ui, card_size.y);
                    }
                });
            });
        });
        ui.spacing_mut().scroll = previous_scroll_style;
        widgets::remember_scrollbar(ui, hover_id, true, &output);
        if self.view != super::View::Detail && !self.workspace.glass_home_page {
            widgets::horizontal_fades(ui, &output);
        }
        if let Some(page) = selected {
            self.open(ui.ctx(), page);
        } else if near_horizontal_end(ui, &output) {
            self.load_next_listing(ui.ctx(), list);
            if !loading && self.listings[&list].loading {
                ui.ctx().request_repaint();
            }
        }
        output
    }

    pub(super) fn cards(&mut self, ui: &mut egui::Ui, list: List) {
        let state = &self.listings[&list];
        let items = &state.items;
        if items.is_empty() {
            return;
        }
        let reveal = state.reveal;
        let available_width = ui.available_width();
        let columns = columns(available_width);
        let width = grid_card_width(available_width, columns);
        let row_count = items.len().div_ceil(columns);
        let mut selected = None;
        let mut draw_row = |ui: &mut egui::Ui, index: usize| {
            let start = index * columns;
            let row = &items[start..(start + columns).min(items.len())];
            ui.push_id(("anime-grid-row", index), |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 16.0;
                    for (column, page) in row.iter().enumerate() {
                        let response = animated_card(
                            ui,
                            &mut self.images,
                            page,
                            width,
                            reveal,
                            start + column,
                        );
                        if card_activated(ui, &response) {
                            selected = Some(Arc::clone(page));
                        }
                    }
                })
            });
            ui.add_space(16.0);
        };

        // Cards reserve the same title and metadata height. Measure the first
        // row's cursor advance to include egui's spacing as well as our gap.
        let top = ui.next_widget_position().y;
        draw_row(ui, 0);
        if row_count > 1 {
            let row_stride = ui.next_widget_position().y - top;
            let clip = ui.clip_rect();
            let first = (((clip.top() - top) / row_stride).floor() as usize).clamp(1, row_count);
            let end = (((clip.bottom() - top) / row_stride).floor() as usize)
                .saturating_add(1)
                .clamp(first, row_count);
            skip_grid_rows(ui, first - 1, row_stride);
            for index in first..end {
                draw_row(ui, index);
            }
            skip_grid_rows(ui, row_count - end, row_stride);
        }
        if let Some(page) = selected {
            self.open(ui.ctx(), page);
        }
    }

    pub(super) fn anime_card(
        ui: &mut egui::Ui,
        images: &mut Images,
        page: &AnimePage,
        width: f32,
    ) -> egui::Response {
        let title = data::anime_title(ui.ctx(), page);
        let content = (width - 22.0).max(1.0);
        let card = widgets::contextual_panel(ui)
            .inner_margin(10)
            .show(ui, |ui| {
                ui.style_mut().interaction.selectable_labels = false;
                ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                    ui.set_width(content);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let poster = images.paint_with_radius_zoomed(
                        ui,
                        &page.image,
                        vec2(content, content * 1.42),
                        title,
                        7,
                    );
                    widgets::adult_badge(ui, poster.rect, page.is_adult);
                    if let Some(score) = page.average_score {
                        let text = format!("{:.1}", score as f32 / 10.0);
                        let galley =
                            ui.painter()
                                .layout_no_wrap(text, FontId::proportional(12.0), GOLD());
                        let size = galley.size() + vec2(14.0, 10.0);
                        let rect = egui::Rect::from_min_size(
                            poster.rect.right_top() + vec2(-size.x - 8.0, 8.0),
                            size,
                        );
                        ui.painter().rect_filled(rect, 5, SURFACE());
                        ui.painter().rect_stroke(
                            rect,
                            5,
                            egui::Stroke::new(1.0, BORDER()),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter()
                            .galley(rect.min + vec2(7.0, 5.0), galley, GOLD());
                    }
                    ui.add_space(10.0);
                    ui.allocate_ui_with_layout(
                        vec2(content, 38.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_min_height(38.0);
                            widgets::clamped_text(ui, title, 14.0, TEXT(), 2);
                        },
                    );
                    ui.add_space(3.0);
                    let format = match page.season_year {
                        Some(year) => format!(
                            "{} · {year}",
                            media_format_label(page.format, page.media_type)
                        ),
                        None => media_format_label(page.format, page.media_type).into(),
                    };
                    ui.add(
                        egui::Label::new(RichText::new(format).size(11.0).color(MUTED()))
                            .truncate(),
                    );
                    ui.add_space(3.0);
                });
            });
        let response = widgets::card_target(
            ui,
            card.response.rect,
            ui.scope_id().with(("anime", page.id)),
            title,
            12,
        )
        .on_hover_text(tr!(title_alt_shift_click_or_middle_click; title = title));
        super::card_menu::show(&response, page);
        response
    }

    pub(super) fn list_feedback(&mut self, ui: &mut egui::Ui, list: List, pagination: bool) {
        let state = &self.listings[&list];
        let loading = state.loading;
        let error = state.error.clone();
        let empty = state.items.is_empty();

        let request = state.request.clone();
        let retry_append = state.failed_page.is_some_and(|page| page > 1);
        if loading {
            if !empty && !pagination {
                return;
            }
            ui.add_space(14.0);
            if empty {
                loading_skeletons(ui);
            } else {
                ui.label(RichText::new(tr!(updating_results)).small().color(MUTED()));
            }
        } else if let Some(error) = error {
            if listing_feedback::retry_panel(
                widgets::contextual_panel(ui).inner_margin(20),
                ui,
                false,
                RichText::new(tr!(couldn_t_reach_anilist)).strong(),
                &error,
                |ui| widgets::button(ui, tr!(try_again)),
            ) && let Some(request) = request
            {
                self.load(ui.ctx(), list, request, retry_append);
            }
        } else if pagination && state.has_next_page && near_vertical_end(ui) {
            self.load_next_listing(ui.ctx(), list);
        } else if empty && request.is_some() && !state.has_next_page {
            ui.add_space(28.0);
            listing_feedback::note(
                ui,
                RichText::new(tr!(no_matches_this_time)).heading(),
                RichText::new(tr!(try_another_title_or_loosen_your_filters)).color(MUTED()),
                0.0,
            );
            ui.add_space(28.0);
        }
    }

    pub(super) fn load_next_listing(&mut self, ctx: &egui::Context, list: List) {
        let state = &self.listings[&list];
        if !state.loading
            && state.error.is_none()
            && state.has_next_page
            && (1..i32::MAX).contains(&state.page)
            && let Some(request) = state.request.clone()
        {
            self.load(ctx, list, request, true);
        }
    }
}

fn loading_skeletons(ui: &mut egui::Ui) {
    let available = ui.available_width();
    let count = columns(available);
    let content = (grid_card_width(available, count) - 22.0).max(1.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        for _ in 0..count {
            widgets::contextual_panel(ui)
                .inner_margin(10)
                .show(ui, |ui| {
                    ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                        ui.set_width(content);
                        listing_feedback::skeleton_block(
                            ui,
                            vec2(content, content * 1.42),
                            7,
                            SURFACE().lerp_to_gamma(TEXT(), 0.05),
                            7.0,
                        );
                        ui.add_space(12.0);
                        for ratio in [0.88, 0.55] {
                            listing_feedback::skeleton_line(ui, vec2(content * ratio, 9.0));
                        }
                        ui.add_space(10.0);
                    });
                });
        }
    });
}

fn shelf_loading_status(ui: &mut egui::Ui, row_height: f32) {
    let text = ui.painter().layout_no_wrap(
        tr!(updating_results).into(),
        FontId::proportional(12.0),
        MUTED(),
    );
    let (_, rect) = ui.allocate_space(vec2(text.size().x + 32.0, row_height));
    if ui.is_rect_visible(rect) {
        ui.painter()
            .galley(rect.center() - text.size() * 0.5, text, MUTED());
    }
}

fn animated_card(
    ui: &mut egui::Ui,
    images: &mut Images,
    page: &AnimePage,
    width: f32,
    reveal: Option<(std::time::Instant, usize)>,
    index: usize,
) -> egui::Response {
    let opacity = ui.opacity();
    ui.multiply_opacity(widgets::arrival_opacity(ui, reveal, index));
    let response = Zanui::anime_card(ui, images, page, width);
    ui.set_opacity(opacity);
    response
}

fn card_activated(ui: &egui::Ui, response: &egui::Response) -> bool {
    response.navigation_clicked()
        || (response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)))
}

fn skip_grid_rows(ui: &mut egui::Ui, count: usize, stride: f32) {
    if count != 0 {
        ui.add_space(count as f32 * stride);
        // Each drawn row consumes one parent auto ID via push_id.
        ui.skip_ahead_auto_ids(count);
    }
}

fn grid_card_width(available_width: f32, columns: usize) -> f32 {
    ((available_width - 16.0 * (columns - 1) as f32) / columns as f32)
        .floor()
        .clamp(1.0, 200.0)
}

const PAGINATION_THRESHOLD: f32 = 48.0;

pub(super) fn near_vertical_end(ui: &egui::Ui) -> bool {
    let clip = ui.clip_rect();
    let end = ui.next_widget_position().y;
    pagination_enabled(ui) && end >= clip.top() && end <= clip.bottom() + PAGINATION_THRESHOLD
}

pub(super) fn near_horizontal_end<R>(
    ui: &egui::Ui,
    scroll: &egui::scroll_area::ScrollAreaOutput<R>,
) -> bool {
    let remaining =
        scroll.content_size.x - scroll.inner_rect.width() - scroll.state.clamped_offset().x;
    pagination_enabled(ui)
        && ui.is_rect_visible(scroll.inner_rect)
        && remaining <= PAGINATION_THRESHOLD
}

fn pagination_enabled(ui: &egui::Ui) -> bool {
    ui.is_enabled()
        && ui.is_visible()
        && !ui.is_sizing_pass()
        && ui.memory(|memory| memory.is_above_modal_layer(ui.layer_id()))
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn grid_card_width_matches_responsive_grid_and_skeleton() {
        for available in [0.0, 100.0, 200.0, 216.0, 217.0, 432.0, 1000.0] {
            let count = columns(available);
            let expected = ((available - (count - 1) as f32 * 16.0) / count as f32)
                .floor()
                .clamp(1.0, 200.0);
            assert_eq!(grid_card_width(available, count), expected);
        }
    }

    #[test]
    fn vertical_pagination_only_triggers_near_the_visible_content_end() {
        for (height, expected) in [(220.0, true), (280.0, false)] {
            let ctx = egui::Context::default();
            crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
                ctx.root_ui(|ui| {
                    let clip =
                        egui::Rect::from_min_size(ui.next_widget_position(), vec2(400.0, 200.0));
                    ui.set_clip_rect(clip);
                    ui.add_space(height);
                    assert_eq!(near_vertical_end(ui), expected);
                    ui.disable();
                    assert!(!near_vertical_end(ui));
                });
            });
        }
    }
}

pub(super) fn columns(width: f32) -> usize {
    ((width + 16.0) / (200.0 + 16.0)).ceil().max(1.0) as usize
}
