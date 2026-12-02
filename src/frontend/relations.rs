use crate::frontend::i18n::tr;
use crate::frontend::preview::NavigationResponse;
use std::sync::Arc;

use eframe::egui::{self, RichText, vec2};
use zanui::backend::{
    anilist::RelationKind,
    cache::{AnimePage, MediaKind},
};

use super::{
    ACCENT, GOLD, List, MUTED, TEXT, Zanui,
    data::{self, Request, media_format_label},
    widgets::{self, secondary},
};

fn relation_requests(id: u32, include_adult: bool) -> impl Iterator<Item = (List, Request)> {
    [
        (List::Prequels, RelationKind::Prequel),
        (List::Sequels, RelationKind::Sequel),
    ]
    .into_iter()
    .map(move |(list, kind)| {
        (
            list,
            Request::Related {
                id,
                kind,
                include_adult,
            },
        )
    })
}

impl Zanui {
    pub(super) fn detail_relations_visible(&self, source: usize) -> bool {
        let Some(id) = data::nonzero_media_id(source) else {
            return false;
        };
        relation_requests(id, self.workspace.enable_hentai).any(|(list, request)| {
            let state = &self.listings[&list];
            // The renderer starts mismatched requests before checking its visibility gate.
            (!self.refreshing_cache && state.request.as_ref() != Some(&request))
                || !state.items.is_empty()
                || state.loading
                || state.error.is_some()
        })
    }

    pub(super) fn detail_relations(&mut self, ui: &mut egui::Ui, source: usize) {
        let Some(id) = data::nonzero_media_id(source) else {
            return;
        };
        for (list, request) in relation_requests(id, self.workspace.enable_hentai) {
            if !self.refreshing_cache && self.listings[&list].request.as_ref() != Some(&request) {
                self.load(ui.ctx(), list, request, false);
            }
        }
        let cards: Vec<_> = [List::Prequels, List::Sequels]
            .into_iter()
            .flat_map(|list| {
                self.listings[&list]
                    .items
                    .iter()
                    .cloned()
                    .map(move |page| (list, page))
            })
            .collect();
        let loading = [List::Prequels, List::Sequels]
            .iter()
            .any(|list| self.listings[list].loading);
        let failed = [List::Prequels, List::Sequels]
            .iter()
            .any(|list| self.listings[list].error.is_some());
        if cards.is_empty() && !loading && !failed {
            return;
        }
        ui.add_space(10.0);
        widgets::divider(ui);
        ui.add_space(6.0);
        ui.heading(RichText::new(tr!(prequels_sequels)).size(23.0));
        if !cards.is_empty() {
            ui.label(
                RichText::new(tr!(direct_story_connections_from_anilist))
                    .small()
                    .color(MUTED()),
            );
            ui.add_space(12.0);
            let available = ui.available_width();
            let columns = ((available + 16.0) / 380.0).floor().max(1.0);
            let width = ((available - 16.0 * (columns - 1.0)) / columns)
                .floor()
                .clamp(1.0, 420.0);
            let mut selected = None;
            ui.push_id(("anime-relations", id), |ui| {
                for row in cards.chunks(columns as usize) {
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 16.0;
                        for (list, page) in row {
                            let label = if *list == List::Prequels {
                                tr!(relations_prequel)
                            } else {
                                tr!(relations_sequel)
                            };
                            let response = self.relation_card(ui, page, *list, label, width);
                            if response.navigation_clicked()
                                || (response.has_focus()
                                    && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                            {
                                selected = Some(Arc::clone(page));
                            }
                        }
                    });
                    ui.add_space(12.0);
                }
            });
            if let Some(page) = selected {
                self.open(ui.ctx(), page);
            }
        }
        if loading {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr!(loading_story_connections))
                        .small()
                        .color(MUTED()),
                );
            });
        }
        for list in [List::Prequels, List::Sequels] {
            let state = &self.listings[&list];
            if let Some(error) = state.error.clone() {
                let request = state.request.clone();
                ui.push_id(list, |ui| {
                    ui.colored_label(GOLD(), tr!(story_connections_unavailable))
                        .on_hover_text(error);
                    if secondary(ui, tr!(retry_connections)).clicked()
                        && let Some(request) = request
                    {
                        self.load(ui.ctx(), list, request, false);
                    }
                });
            }
        }
    }

    fn relation_card(
        &mut self,
        ui: &mut egui::Ui,
        page: &AnimePage,
        list: List,
        label: &str,
        width: f32,
    ) -> egui::Response {
        let title = data::anime_title(ui.ctx(), page);
        let content = (width - 26.0).max(1.0);
        let frame = widgets::contextual_panel(ui)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.style_mut().interaction.selectable_labels = false;
                ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                    ui.set_width(content);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        let poster_width = if content >= 180.0 { 72.0 } else { 0.0 };
                        if poster_width > 0.0 {
                            self.images.paint_with_radius_zoomed(
                                ui,
                                &page.image,
                                vec2(poster_width, 103.0),
                                title,
                                10,
                            );
                        }
                        let text_width = (content
                            - if poster_width > 0.0 {
                                poster_width + 12.0
                            } else {
                                0.0
                            })
                        .max(1.0);
                        ui.allocate_ui_with_layout(
                            vec2(text_width, 103.0),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                ui.set_width(text_width);
                                ui.set_min_height(103.0);
                                ui.label(RichText::new(label).size(10.0).strong().color(ACCENT()));
                                widgets::clamped_text(ui, title, 14.0, TEXT(), 3);
                                let format = media_format_label(page.format, page.media_type);
                                let metadata = match page
                                    .season_year
                                    .filter(|_| page.media_type != Some(MediaKind::Manga))
                                {
                                    Some(year) => format!("{format} · {year}"),
                                    None => format.into(),
                                };
                                ui.label(RichText::new(metadata).size(11.0).color(MUTED()));
                            },
                        );
                    });
                });
            });
        let response = widgets::card_target(
            ui,
            frame.response.rect,
            ui.scope_id().with(("relation", list, page.id)),
            title,
            12,
        )
        .on_hover_text(tr!(title_alt_shift_click_or_middle_click; title = title));
        super::card_menu::show(&response, page);
        response
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Message, View};
    use super::*;
    use zanui::backend::cache::SearchPage;

    fn app() -> Zanui {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let mut app = Zanui::empty(runtime);
        app.view = View::Detail;
        for (list, kind, id, title) in [
            (List::Prequels, RelationKind::Prequel, 7, "Earlier story"),
            (List::Sequels, RelationKind::Sequel, 9, "Later story"),
        ] {
            let state = app.listings.get_mut(&list).unwrap();
            state.request = Some(Request::Related {
                id: 42,
                kind,
                include_adult: false,
            });
            state.items = vec![Arc::new(AnimePage {
                id,
                title: title.into(),
                ..Default::default()
            })];
        }
        app
    }

    fn render(
        app: &mut Zanui,
        ctx: &egui::Context,
        width: f32,
        source: usize,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        crate::frontend::tests::run_pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(width, 800.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let right = ui.max_rect().right();
                        app.detail_relations(ui, source);
                        assert!(
                            ui.min_rect().right() <= right + 1.0,
                            "Relation cards overflow at {width}: {:?}, right={right}",
                            ui.min_rect()
                        );
                    });
                });
            },
        )
    }

    #[test]
    fn relation_cards_are_labeled_responsive_and_clickable() {
        for (width, button) in [
            (260.0, egui::PointerButton::Primary),
            (1560.0, egui::PointerButton::Primary),
            (260.0, egui::PointerButton::Middle),
            (1560.0, egui::PointerButton::Middle),
        ] {
            for (label, id) in [("Earlier story", 7), ("Later story", 9)] {
                let mut app = app();
                let ctx = egui::Context::default();
                super::super::configure_style(&ctx);
                render(&mut app, &ctx, width, 42, vec![]);
                let output = render(&mut app, &ctx, width, 42, vec![]);
                for badge in ["PREQUEL", "SEQUEL"] {
                    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == badge)));
                }
                let pointer = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.job.text == label => {
                            Some(text.pos + text.galley.size() * 0.5)
                        }
                        _ => None,
                    })
                    .unwrap();
                render(
                    &mut app,
                    &ctx,
                    width,
                    42,
                    vec![egui::Event::PointerMoved(pointer)],
                );
                for pressed in [true, false] {
                    render(
                        &mut app,
                        &ctx,
                        width,
                        42,
                        vec![egui::Event::PointerButton {
                            pos: pointer,
                            button,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        }],
                    );
                }
                if button == egui::PointerButton::Middle {
                    assert!(matches!(
                        crate::frontend::preview::take_request(&ctx),
                        Some(crate::frontend::preview::Target::Anime(page)) if page.id == id
                    ));
                    assert!(app.detail.is_none());
                    assert_eq!(app.view, View::Detail);
                    assert!(app.history.is_empty());
                } else {
                    assert_eq!(app.detail.as_ref().map(|detail| detail.page.id), Some(id));
                }
            }
        }
    }

    #[test]
    fn manga_relation_captions_use_each_related_pages_media_kind() {
        let mut app = app();
        app.images.set_paused(true);
        app.listings.get_mut(&List::Prequels).unwrap().items = vec![Arc::new(AnimePage {
            id: 7,
            title: "Earlier manga".into(),
            media_type: Some(MediaKind::Manga),
            season_year: Some(2026),
            ..Default::default()
        })];
        app.listings.get_mut(&List::Sequels).unwrap().items = vec![Arc::new(AnimePage {
            id: 9,
            title: "Animated sequel".into(),
            media_type: Some(MediaKind::Anime),
            format: Some(zanui::backend::cache::Format::Movie),
            season_year: Some(2025),
            ..Default::default()
        })];
        let ctx = egui::Context::default();
        let output = render(&mut app, &ctx, 720.0, 42, vec![]);
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        for label in ["Manga", "Movie · 2025", "PREQUEL", "SEQUEL"] {
            assert!(labels.contains(&label), "Missing {label}: {labels:?}");
        }
        assert!(!labels.contains(&"Anime"));
        assert!(!labels.iter().any(|label| label.contains("2026")));
    }

    #[test]
    fn source_changes_clear_relations_and_ignore_stale_results() {
        let mut app = app();
        let ctx = egui::Context::default();
        let old = app.listings[&List::Prequels].generation;
        render(&mut app, &ctx, 720.0, 84, vec![]);
        for list in [List::Prequels, List::Sequels] {
            assert!(app.listings[&list].loading && app.listings[&list].items.is_empty());
        }
        app.accept(Message::Listing {
            list: List::Prequels,
            generation: old,
            page: 1,
            result: Ok(SearchPage {
                items: vec![AnimePage {
                    id: 7,
                    ..Default::default()
                }],
                ..Default::default()
            }),
        });
        assert!(app.listings[&List::Prequels].items.is_empty());
    }
}
