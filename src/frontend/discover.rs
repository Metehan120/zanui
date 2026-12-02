use super::data::{BrowseFilters, BrowseMedia, Feed, Request, genre_label, season_label};
use super::theme::{ACCENT, BACKGROUND, SURFACE};
use super::widgets::{catalog_controls, panel, segmented};
use super::{List, MUTED, Zanui};
use crate::frontend::i18n::tr;
use crate::frontend::widgets::button as feedback_button;

use eframe::egui::{self, RichText, vec2};
use std::{
    hash::{BuildHasher, RandomState},
    sync::Arc,
};
use zanui::backend::{
    cache::AnimePage,
    settings::{DiscoverFeed, DiscoverPreset},
};

fn filter_choice<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    id: &str,
    value: &mut T,
    choices: &[(T, &str)],
) {
    filter_slot(ui, |ui| {
        catalog_controls::choice(ui, id, 120.0, value, tr!(any), choices);
    });
}

fn filter_slot(ui: &mut egui::Ui, contents: impl FnOnce(&mut egui::Ui)) {
    // Reserve the full control width before laying out nested ComboBox UIs,
    // so wrapped rows move the whole control rather than overflowing.
    ui.allocate_ui_with_layout(
        vec2(132.0, ui.spacing().interact_size.y),
        egui::Layout::left_to_right(egui::Align::Center),
        contents,
    );
}

fn random_candidate(
    items: &[Arc<AnimePage>],
    include_adult: bool,
    previous: Option<usize>,
    draw: u64,
) -> Option<Arc<AnimePage>> {
    let allowed = |page: &&Arc<AnimePage>| include_adult || page.is_adult == Some(false);
    let eligible = items.iter().filter(allowed);
    let count = eligible.clone().count();
    let avoid_repeat = count > 1 && eligible.clone().any(|page| Some(page.id) == previous);
    let count = count.checked_sub(usize::from(avoid_repeat))?;
    if count == 0 {
        return None;
    }
    eligible
        .filter(|page| !avoid_repeat || Some(page.id) != previous)
        .nth((draw % count as u64) as usize)
        .cloned()
}

fn discover_copy(feed: Feed, media: BrowseMedia) -> (&'static str, &'static str) {
    match feed {
        Feed::Trending => (
            tr!(in_the_conversation),
            if media == BrowseMedia::Manga {
                tr!(the_manga_everyone_is_talking_about_find)
            } else {
                tr!(the_anime_everyone_is_talking_about_find)
            },
        ),
        Feed::Popular => (
            tr!(worth_the_obsession),
            tr!(big_worlds_unforgettable_characters_explore_the_all),
        ),
        Feed::TopRated => (
            tr!(stories_that_stay_with_you),
            if media == BrowseMedia::Manga {
                tr!(explore_the_highest_rated_manga_and_find)
            } else {
                tr!(explore_the_highest_rated_anime_and_find)
            },
        ),
        Feed::Upcoming => (tr!(on_the_horizon), tr!(your_next_obsession_is_on_its_way)),
    }
}

impl Zanui {
    fn advanced_discover_filter_count(&self) -> usize {
        usize::from(self.discover_filters.status.is_some())
            + usize::from(self.discover_filters.minimum_score > 0)
    }

    pub(super) fn discover_request(&self) -> Request {
        Request::Browse {
            feed: self.feed,
            filters: self.discover_filters.clone(),
            genre: (!self.genre.is_empty()).then(|| self.genre.clone()),
            season: if self.discover_filters.media == BrowseMedia::Anime {
                self.season
            } else {
                None
            },
            year: self.filter_year.then_some(self.year),
            include_adult: self.include_adult,
        }
    }

    pub(super) fn discover(&mut self, ctx: &egui::Context) {
        self.load(ctx, List::Discover, self.discover_request(), false);
    }

    fn reset_discover(&mut self) {
        self.feed = Feed::Trending;
        self.discover_filters = BrowseFilters::for_media(self.discover_filters.media);
        self.genre.clear();
        self.season = None;
        self.filter_year = false;
        self.include_adult = false;
    }

    fn discover_preset(&self, name: String) -> DiscoverPreset {
        DiscoverPreset {
            name,
            manga: self.discover_filters.media == BrowseMedia::Manga,
            feed: match self.feed {
                Feed::Trending => DiscoverFeed::Trending,
                Feed::Popular => DiscoverFeed::Popular,
                Feed::TopRated => DiscoverFeed::TopRated,
                Feed::Upcoming => DiscoverFeed::Upcoming,
            },
            genre: if self.genre != "Hentai" && super::data::GENRES.contains(&self.genre.as_str()) {
                self.genre.clone()
            } else {
                String::new()
            },
            format: self.discover_filters.format,
            status: self.discover_filters.status,
            sort: self.discover_filters.sort,
            season: (self.discover_filters.media == BrowseMedia::Anime)
                .then_some(self.season)
                .flatten(),
            year: self.filter_year.then_some(self.year),
            minimum_score: self.discover_filters.minimum_score,
        }
    }

    fn apply_discover_preset(&mut self, preset: &DiscoverPreset) {
        let media = if preset.manga {
            BrowseMedia::Manga
        } else {
            BrowseMedia::Anime
        };
        self.feed = match preset.feed {
            DiscoverFeed::Trending => Feed::Trending,
            DiscoverFeed::Popular => Feed::Popular,
            DiscoverFeed::TopRated => Feed::TopRated,
            DiscoverFeed::Upcoming => Feed::Upcoming,
        };
        self.discover_filters = BrowseFilters {
            media,
            format: media.format(preset.format),
            status: preset.status.filter(|status| {
                self.feed != Feed::Upcoming
                    && media
                        .statuses()
                        .iter()
                        .any(|(value, _)| *value == Some(*status))
            }),
            sort: preset.sort.map(|sort| media.sort(sort)),
            minimum_score: preset.minimum_score,
        };
        self.genre =
            if preset.genre != "Hentai" && super::data::GENRES.contains(&preset.genre.as_str()) {
                preset.genre.clone()
            } else {
                String::new()
            };
        self.season = if preset.manga { None } else { preset.season };
        self.filter_year = preset.year.is_some();
        if let Some(year) = preset.year {
            self.year = year;
        }
        // Reapplying a preset does not opt in to adult results.
        self.include_adult = false;
    }

    fn discover_preset_controls(&mut self, ui: &mut egui::Ui) {
        use super::filter_presets::{self, Action};
        match filter_presets::menu(
            ui,
            &self.workspace.discover_presets,
            |preset| (&preset.name, preset.manga),
            self.workspace.settings_ready,
        ) {
            Some(Action::Apply(index)) => {
                let preset = self.workspace.discover_presets[index].clone();
                self.apply_discover_preset(&preset);
            }
            Some(Action::Delete(index)) => {
                self.workspace.discover_presets.remove(index);
                self.workspace.persist_settings_if_changed();
            }
            Some(Action::Save(name)) => {
                let preset = self.discover_preset(name);
                self.workspace.discover_presets.push(preset);
                self.workspace.persist_settings_if_changed();
            }
            None => {}
        }
    }

    fn discover_filter_bar(&mut self, ui: &mut egui::Ui) -> egui::Rect {
        panel()
            .fill(if self.workspace.glass_home_page {
                super::theme::alpha(SURFACE(), 85)
            } else {
                BACKGROUND().lerp_to_gamma(SURFACE(), 0.55)
            })
            .inner_margin(16)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(10.0, 8.0);
                    filter_slot(ui, |ui| {
                        catalog_controls::genre_picker(
                            ui,
                            "genre",
                            120.0,
                            &mut self.genre,
                            self.workspace.enable_hentai,
                            &mut self.include_adult,
                        );
                    });
                    filter_choice(
                        ui,
                        "discover-format",
                        &mut self.discover_filters.format,
                        self.discover_filters.media.formats(),
                    );

                    if self.discover_filters.media == BrowseMedia::Anime {
                        filter_choice(
                            ui,
                            "season",
                            &mut self.season,
                            &catalog_controls::season_choices(tr!(all_seasons)),
                        );
                    }
                    filter_choice(
                        ui,
                        "discover-sort",
                        &mut self.discover_filters.sort,
                        &catalog_controls::discover_sort_choices(self.discover_filters.media),
                    );
                    filter_slot(ui, |ui| {
                        ui.checkbox(&mut self.filter_year, tr!(year)).on_hover_text(
                            if self.discover_filters.media == BrowseMedia::Manga {
                                tr!(publication_start_year)
                            } else {
                                tr!(anime_season_year)
                            },
                        );
                        if self.filter_year {
                            ui.add(
                                egui::DragValue::new(&mut self.year)
                                    .range(1900..=2100)
                                    .speed(0.1),
                            );
                        }
                    });
                    if self.workspace.enable_hentai {
                        if ui
                            .checkbox(&mut self.include_adult, tr!(include_adult_18))
                            .changed()
                            && !self.include_adult
                            && self.genre == "Hentai"
                        {
                            self.genre.clear();
                        }
                    }
                });
                ui.add_space(8.0);
                let active = self.advanced_discover_filter_count();
                let label = if active == 0 {
                    tr!(more_filters).to_owned()
                } else {
                    tr!(more_filters_active_active; active = active)
                };
                egui::CollapsingHeader::new(label)
                    .id_salt("discover-more-filters")
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(10.0, 8.0);
                            if self.feed == Feed::Upcoming {
                                let label = if self.discover_filters.media == BrowseMedia::Manga {
                                    tr!(discover_not_yet_published)
                                } else {
                                    tr!(discover_not_yet_aired)
                                };
                                ui.label(RichText::new(label).color(MUTED()))
                                    .on_hover_text(tr!(
                                        coming_soon_shows_unreleased_titles_choose_another
                                    ));
                            } else {
                                filter_choice(
                                    ui,
                                    "discover-status",
                                    &mut self.discover_filters.status,
                                    self.discover_filters.media.statuses(),
                                );
                            }
                            filter_slot(ui, |ui| {
                                ui.label(tr!(min_score));
                                ui.add(
                                    egui::DragValue::new(&mut self.discover_filters.minimum_score)
                                        .range(0..=100)
                                        .suffix("%"),
                                )
                                .on_hover_text(tr!(anilist_average_score_0_means_no_minimum));
                            });
                        });
                    });
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(12.0, 8.0);
                    if feedback_button(ui, tr!(discover_reset_filters)).clicked() {
                        self.reset_discover();
                    }
                    self.discover_preset_controls(ui);
                    let state = &self.listings[&List::Discover];
                    let items = &state.items;
                    let include_adult = self.workspace.enable_hentai && self.include_adult;
                    let available = state.request.as_ref() == Some(&self.discover_request())
                        && items
                            .iter()
                            .any(|page| include_adult || page.is_adult == Some(false));
                    let random = ui.add_enabled(
                        available && !self.refreshing_cache,
                        egui::Button::new(match self.discover_filters.media {
                            BrowseMedia::Anime => tr!(random_anime),
                            BrowseMedia::Manga => tr!(random_manga),
                        })
                        .wrap_mode(egui::TextWrapMode::Extend)
                        .corner_radius(8),
                    );
                    super::widgets::card_hover(ui, &random, 8);
                    if random
                        .on_hover_text(tr!(open_a_random_title_from_the_loaded))
                        .clicked()
                    {
                        let draw = RandomState::new().hash_one("discover-random");
                        let previous = self.detail.as_ref().map(|detail| detail.page.id);
                        if let Some(page) = random_candidate(items, include_adult, previous, draw) {
                            self.open(ui.ctx(), page);
                        }
                    }
                });
            })
            .response
            .rect
    }

    pub(super) fn discover_page(&mut self, ui: &mut egui::Ui) {
        let before = self.discover_request();
        panel()
            .fill(if self.workspace.glass_home_page {
                super::theme::alpha(SURFACE().lerp_to_gamma(ACCENT(), 0.035), 85)
            } else {
                SURFACE().lerp_to_gamma(ACCENT(), 0.035)
            })
            .inner_margin(if ui.available_width() < 560.0 { 20 } else { 28 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add_space(10.0);

                let (title, subtitle) = discover_copy(self.feed, self.discover_filters.media);
                ui.add(
                    egui::Label::new(RichText::new(title).heading().size(32.0)).selectable(false),
                );
                ui.add_space(6.0);
                ui.add(egui::Label::new(RichText::new(subtitle).color(MUTED())).selectable(false));
                ui.add_space(22.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                    for feed in Feed::ALL {
                        if segmented(ui, feed.label(), self.feed == feed).clicked()
                            && self.feed != feed
                        {
                            self.feed = feed;
                            self.discover_filters.sort = None;
                            self.discover_filters.status = None;
                        }
                    }
                });
            });

        ui.add_space(18.0);
        super::jumps::anchor(ui, super::jumps::Jump::DiscoverFilters);
        self.discover_filter_bar(ui);

        if self.discover_request() != before {
            self.discover(ui.ctx());
        }
        ui.add_space(28.0);
        ui.heading(
            RichText::new(
                tr!(feed_media_heading; self.feed.label(), self.discover_filters.media.noun()),
            )
            .size(23.0),
        );
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 6.0);

            if !self.genre.is_empty() {
                super::widgets::pill(ui, genre_label(&self.genre));
            }
            if self.discover_filters.media == BrowseMedia::Anime
                && let Some(season) = self.season
            {
                ui.label(RichText::new(season_label(season)).small().color(MUTED()));
            }
            if self.filter_year {
                ui.label(RichText::new(self.year.to_string()).small().color(MUTED()));
            }
            let state = &self.listings[&List::Discover];
            ui.label(
                RichText::new(format!(
                    "{}{}",
                    tr!(titles_loaded; state.items.len()),
                    if state.has_next_page {
                        tr!(more_titles_available)
                    } else {
                        ""
                    }
                ))
                .small()
                .color(MUTED()),
            );
        });
        ui.add_space(18.0);
        self.cards(ui, List::Discover);
        self.list_feedback(ui, List::Discover, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anilist_moe::enums::media::{MediaFormat, MediaSeason, MediaSort, MediaStatus};

    #[test]
    fn saved_filters_menu_stays_open_and_stacks_the_form_at_compact_width() {
        let mut app = app();
        app.workspace.discover_presets.push(DiscoverPreset {
            name: "Fantasy".into(),
            genre: "Fantasy".into(),
            ..Default::default()
        });
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        let mut render = |events| {
            super::super::tests::run_ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(320.0, 480.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    app.discover_filter_bar(ui);
                },
            )
        };
        let label = |output: &egui::FullOutput, name| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == name => Some((
                        egui::Rect::from_min_size(text.pos, text.galley.size()),
                        text.galley.rows.len(),
                    )),
                    _ => None,
                })
                .expect("label should be visible")
        };
        let launcher = label(&render(vec![]), "Saved filters").0.center();
        let click = |render: &mut dyn FnMut(Vec<egui::Event>) -> egui::FullOutput, pos| {
            render(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                render(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            render(vec![])
        };
        let output = click(&mut render, launcher);
        let (name, _) = label(&output, "Preset name");
        let (save, rows) = label(&output, "Save current filters");
        assert_eq!(rows, 1);
        assert!(save.top() > name.bottom());
        assert!(save.right() <= 320.0);
        let output = click(&mut render, name.center());
        let preset = label(&output, "Fantasy · Anime").0.center();
        let output = click(&mut render, preset);
        label(&output, "Save current filters");
        assert_eq!(app.genre, "Fantasy");
    }

    #[test]
    fn saved_discover_preset_round_trips_and_restores_the_same_request() {
        use zanui::backend::settings::Settings;

        let mut app = app();
        app.feed = Feed::TopRated;
        app.discover_filters = BrowseFilters {
            media: BrowseMedia::Manga,
            format: Some(MediaFormat::Manga),
            status: Some(MediaStatus::Finished),
            sort: Some(MediaSort::ChaptersDesc),
            minimum_score: 75,
        };
        app.genre = "Fantasy".into();
        app.year = 2022;
        app.filter_year = true;
        let expected = app.discover_request();
        let settings = Settings {
            discover_presets: vec![app.discover_preset("Finished manga".into())],
            ..Default::default()
        };
        let archive = rkyv::to_bytes::<rkyv::rancor::Error>(&settings.discover_presets).unwrap();
        let restored =
            rkyv::from_bytes::<Vec<DiscoverPreset>, rkyv::rancor::Error>(&archive).unwrap();
        app.discover_filters = BrowseFilters::default();
        app.reset_discover();
        app.include_adult = true;
        app.apply_discover_preset(&restored[0]);
        assert_eq!(app.discover_request(), expected);
    }

    fn app() -> Zanui {
        Zanui::empty(std::sync::Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        ))
    }

    #[test]
    fn random_pick_respects_adult_policy_and_avoids_immediate_repeats() {
        let page = |id, is_adult| {
            Arc::new(AnimePage {
                id,
                is_adult,
                ..Default::default()
            })
        };
        let items = vec![
            page(1, Some(false)),
            page(2, Some(true)),
            page(3, None),
            page(4, Some(false)),
        ];
        assert!(random_candidate(&[], false, None, 0).is_none());
        assert!(random_candidate(&items[1..3], false, None, 0).is_none());
        for draw in 0..20 {
            let selected = random_candidate(&items, false, Some(1), draw).unwrap();
            assert_eq!(selected.id, 4);
            assert_eq!(selected.is_adult, Some(false));
        }
        assert_eq!(random_candidate(&items, true, Some(1), 0).unwrap().id, 2);
        assert_eq!(random_candidate(&items, true, Some(1), 1).unwrap().id, 3);
        assert_eq!(
            random_candidate(&items[..1], false, Some(1), 0).unwrap().id,
            1
        );
        for draw in 0..4 {
            assert_eq!(
                random_candidate(&items, true, None, draw).unwrap().id,
                draw as usize + 1
            );
        }
    }

    #[test]
    fn discover_controls_wrap_without_horizontal_overflow() {
        let mut app = app();
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        for width in [320.0, 560.0, 900.0, 1400.0] {
            for _ in 0..2 {
                let _ = crate::frontend::tests::run_pass(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(width, 1600.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                let right = ui.max_rect().right();
                                app.discover_page(ui);
                                assert!(
                                    ui.min_rect().right() <= right + 1.0,
                                    "Discover overflow at {width}: {:?} beyond {right}",
                                    ui.min_rect()
                                );
                            });
                        });
                    },
                );
            }
        }
    }

    #[test]
    fn discover_media_selector_loads_manga_and_publication_controls_wrap() {
        let mut app = app();
        app.view = super::super::View::Discover;
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        app.discover_filters.format = Some(MediaFormat::Tv);
        app.discover_filters.sort = Some(MediaSort::EpisodesDesc);
        app.season = Some(MediaSeason::Spring);
        app.filter_year = true;
        let render = |app: &mut Zanui, width, events| {
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(width, 2000.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| {
                        // The 320px case exercises content wrapping, not the desktop topbar.
                        if width >= 640.0 {
                            app.topbar(ui);
                        }
                        egui::CentralPanel::default().show(ui, |ui| {
                            let right = ui.max_rect().right();
                            app.discover_page(ui);
                            assert!(
                                ui.min_rect().right() <= right + 1.0,
                                "Manga Discover overflow at {width}"
                            );
                        });
                    });
                },
            )
        };
        let click = |app: &mut Zanui, label: &str| {
            render(app, 900.0, vec![]);
            let output = render(app, 900.0, vec![]);
            let point = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text)
                        if text.galley.text() == label
                            && (label != "Manga" || text.pos.y < 72.0) =>
                    {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing control: {label}"));
            for pressed in [true, false] {
                render(
                    app,
                    900.0,
                    vec![
                        egui::Event::PointerMoved(point),
                        egui::Event::PointerButton {
                            pos: point,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        };
        click(&mut app, "Manga");
        assert_eq!(app.discover_filters.media, BrowseMedia::Manga);
        assert_eq!(app.discover_filters.format, None);
        assert_eq!(app.discover_filters.sort, Some(MediaSort::ChaptersDesc));
        assert_eq!(app.season, None);
        assert_eq!(
            app.listings[&List::Discover].request.as_ref(),
            Some(&app.discover_request())
        );
        click(&mut app, "More filters");
        for width in [320.0, 560.0, 900.0, 1800.0] {
            render(&mut app, width, vec![]);
            let output = render(&mut app, width, vec![]);
            for label in [
                "Trending manga",
                "Random manga",
                "Any publication status",
                "Most chapters",
            ] {
                assert!(
                    output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Text(text) if text.galley.text() == label)),
                    "Missing {label} at {width}"
                );
            }
            assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if ["All seasons", "Airing now", "Random anime"].contains(&text.galley.text()))));
        }
        app.view = super::super::View::Discover;
        let request = app.discover_request();
        app.visit(super::super::View::Library);
        app.discover_filters = BrowseFilters::default();
        app.go_back(&ctx);
        assert_eq!(app.discover_request(), request);
        app.reset_discover();
        assert_eq!(
            app.discover_request(),
            Request::feed_for(Feed::Trending, BrowseMedia::Manga)
        );
    }

    #[test]
    fn discover_filter_bar_fills_width_and_wraps_compactly() {
        let mut app = app();
        app.workspace.enable_hentai = true;
        app.filter_year = true;
        app.include_adult = true;
        app.genre = "Hentai".into();
        let request = app.discover_request();
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        let mut heights = Vec::new();
        for width in [320.0, 560.0, 900.0, 1800.0] {
            for _ in 0..2 {
                let _ = crate::frontend::tests::run_pass(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(width, 1600.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                let available = ui.available_rect_before_wrap();
                                let bar = app.discover_filter_bar(ui);
                                assert!((bar.left() - available.left()).abs() <= 1.0);
                                assert!(
                                    (bar.right() - available.right()).abs() <= 1.0,
                                    "Filter bar must fill width {width}: {bar:?} vs {available:?}"
                                );
                                assert!(
                                    bar.height() < 360.0,
                                    "Excessive toolbar height at {width}: {bar:?}"
                                );
                                if width == 1800.0 {
                                    assert!(
                                        bar.height() < 180.0,
                                        "Wide filters should keep a compact common row, disclosure, and actions: {bar:?}"
                                    );
                                }
                                heights.push(bar.height());
                            });
                        });
                    },
                );
                assert_eq!(app.discover_request(), request);
            }
        }
        assert!(heights[0] > *heights.last().unwrap());
    }

    #[test]
    fn discover_header_tracks_category_with_home_scale_hierarchy() {
        let mut app = app();
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        for feed in Feed::ALL {
            app.feed = feed;
            let request = app.discover_request();
            let output = crate::frontend::tests::run_ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(1000.0, 1600.0),
                    )),
                    ..Default::default()
                },
                |ui| app.discover_page(ui),
            );
            let text = |label: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.job.text == label => Some(text),
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("Missing Discover copy: {label}"))
            };
            let (title, subtitle) = discover_copy(feed, BrowseMedia::Anime);
            let heading = text(title);
            assert_eq!(heading.galley.job.sections[0].format.font_id.size, 32.0);
            assert!(text(subtitle).pos.y > heading.pos.y);
            let section = text(&format!("{} anime", feed.label()));
            assert_eq!(section.galley.job.sections[0].format.font_id.size, 23.0);
            assert!(section.pos.y > text("More filters").pos.y);
            assert_eq!(app.discover_request(), request);
        }
    }

    #[test]
    fn discover_advanced_disclosure_preserves_filters_and_wraps_when_open() {
        let mut app = app();
        app.workspace.enable_hentai = true;
        app.include_adult = true;
        app.discover_filters.status = Some(MediaStatus::Finished);
        app.discover_filters.minimum_score = 80;
        let request = app.discover_request();
        assert_eq!(app.advanced_discover_filter_count(), 2);
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let render = |app: &mut Zanui, width, events| {
            crate::frontend::tests::run_ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(width, 1600.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let right = ui.max_rect().right();
                    app.discover_filter_bar(ui);
                    assert!(ui.min_rect().right() <= right + 1.0);
                },
            )
        };
        render(&mut app, 900.0, vec![]);
        let output = render(&mut app, 900.0, vec![]);
        assert!(output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == "Include adult (18+)")
        }));
        let mut pointer = None;
        for shape in &output.shapes {
            if let egui::Shape::Text(text) = &shape.shape {
                assert_ne!(text.galley.job.text, "Min. score");
                if text.galley.job.text == "More filters · 2 active" {
                    pointer = Some(text.pos + text.galley.size() * 0.5);
                }
            }
        }
        let pointer = pointer.expect("Active advanced filter summary");
        for pressed in [true, false] {
            render(
                &mut app,
                900.0,
                vec![
                    egui::Event::PointerMoved(pointer),
                    egui::Event::PointerButton {
                        pos: pointer,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        for width in [320.0, 560.0, 900.0, 1800.0] {
            render(&mut app, width, vec![]);
            let output = render(&mut app, width, vec![]);
            for label in ["Min. score", "Finished", "Include adult (18+)"] {
                assert!(
                    output.shapes.iter().any(|shape| matches!(
                        &shape.shape, egui::Shape::Text(text) if text.galley.job.text == label
                    )),
                    "Expanded filters must expose {label}"
                );
            }
            assert_eq!(app.discover_request(), request);
        }
        app.reset_discover();
        assert_eq!(app.advanced_discover_filter_count(), 0);
    }

    #[test]
    fn discover_history_restores_advanced_filters_and_reset_clears_them() {
        let mut app = app();
        let ctx = egui::Context::default();
        app.view = super::super::View::Discover;
        app.feed = Feed::TopRated;
        app.genre = "Ecchi".into();
        app.discover_filters = BrowseFilters {
            format: Some(MediaFormat::Movie),
            status: Some(MediaStatus::Finished),
            sort: Some(MediaSort::FavouritesDesc),
            minimum_score: 80,
            ..Default::default()
        };
        let request = app.discover_request();
        app.listings.get_mut(&List::Discover).unwrap().request = Some(request.clone());
        app.visit(super::super::View::Library);
        app.reset_discover();
        app.go_back(&ctx);
        assert_eq!(app.discover_request(), request);
        app.reset_discover();
        assert_eq!(app.discover_request(), Request::feed(Feed::Trending));
    }
}
