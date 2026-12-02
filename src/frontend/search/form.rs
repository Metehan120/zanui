use eframe::egui;

use crate::frontend::{
    ACCENT, MUTED,
    data::{BrowseMedia, SearchSpec},
    i18n::tr,
    widgets::{
        Icon, action,
        catalog_controls::{
            choice, genre_picker, search_field, search_sort_choices, season_choices,
        },
    },
};

pub(super) fn title_controls(
    ui: &mut egui::Ui,
    query: &mut String,
    media: BrowseMedia,
) -> (egui::Response, bool) {
    let mut draw = |ui: &mut egui::Ui, width, stacked| {
        let response = title_input(ui, query, width, media);
        let submitted = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if stacked {
            ui.add_space(8.0);
        }
        let clicked = action(ui, Icon::Search, tr!(search), true).clicked();
        (response, submitted || clicked)
    };
    let width = ui.available_width();
    if width < 440.0 {
        draw(ui, width, true)
    } else {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            draw(ui, width - 110.0, false)
        })
        .inner
    }
}

fn title_input(
    ui: &mut egui::Ui,
    query: &mut String,
    width: f32,
    media: BrowseMedia,
) -> egui::Response {
    let response = ui.add_sized(
        egui::vec2(width.max(1.0), 38.0),
        search_field(query, tr!(search_by_title; media.noun()))
            .id_salt("advanced-search-title")
            .margin(egui::vec2(12.0, 9.0))
            .font(egui::TextStyle::Button),
    );
    let focus = ui.ctx().animate_bool_with_time(
        response.id.with("search-focus"),
        response.has_focus(),
        0.16,
    );
    if focus > 0.0 && ui.is_rect_visible(response.rect) {
        let rect = response.rect.shrink2(egui::vec2(8.0, 1.0));
        ui.painter().hline(
            rect.x_range(),
            rect.bottom(),
            egui::Stroke::new(2.0, ACCENT().gamma_multiply(focus)),
        );
    }
    response
}

pub(super) fn filter_controls(
    ui: &mut egui::Ui,
    filters: &mut SearchSpec,
    current_year: i32,
    adult_enabled: bool,
) -> bool {
    let available = ui.available_width();
    let columns = if available >= 860.0 {
        4
    } else if available >= 620.0 {
        3
    } else if available >= 380.0 {
        2
    } else {
        1
    };
    let width = ((available - 12.0 * (columns - 1) as f32) / columns as f32).max(1.0);
    let mut submit = false;
    let fields: Vec<_> = (0..8)
        .filter(|field| *field != 3 || filters.media == BrowseMedia::Anime)
        .collect();
    for row in fields.chunks(columns) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            for &field in row {
                ui.allocate_ui_with_layout(
                    egui::vec2(width, 0.0),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        ui.set_width(width);
                        ui.spacing_mut().interact_size.y = 34.0;
                        ui.label(
                            egui::RichText::new(
                                [
                                    tr!(genre),
                                    tr!(format),
                                    if filters.media == BrowseMedia::Manga {
                                        tr!(publication_status)
                                    } else {
                                        tr!(airing_status)
                                    },
                                    tr!(season),
                                    tr!(sort_by),
                                    tr!(tag),
                                    tr!(minimum_score),
                                    if filters.media == BrowseMedia::Manga {
                                        tr!(publication_year)
                                    } else {
                                        tr!(year)
                                    },
                                ][field],
                            )
                            .small()
                            .color(MUTED()),
                        );
                        let choice_width = (ui.available_width() - 2.0).max(1.0);
                        match field {
                            0 => genre_picker(
                                ui,
                                "search-genre",
                                (width - 2.0).max(1.0),
                                &mut filters.genre,
                                adult_enabled,
                                &mut filters.include_adult,
                            ),
                            1 => choice(
                                ui,
                                "search-format",
                                choice_width,
                                &mut filters.format,
                                tr!(form_any),
                                filters.media.formats(),
                            ),
                            2 => choice(
                                ui,
                                "search-status",
                                choice_width,
                                &mut filters.status,
                                tr!(form_any),
                                filters.media.statuses(),
                            ),
                            3 => choice(
                                ui,
                                "search-season",
                                choice_width,
                                &mut filters.season,
                                tr!(form_any),
                                &season_choices(tr!(form_all_seasons)),
                            ),
                            4 => choice(
                                ui,
                                "search-sort",
                                choice_width,
                                &mut filters.sort,
                                tr!(form_any),
                                &search_sort_choices(filters.media),
                            ),
                            5 => {
                                let response = ui.add_sized(
                                    egui::vec2(width, 34.0),
                                    egui::TextEdit::singleline(&mut filters.tag)
                                        .hint_text(tr!(e_g_time_manipulation))
                                        .margin(egui::vec2(10.0, 8.0))
                                        .font(egui::TextStyle::Button),
                                );
                                submit |= response.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            }
                            6 => {
                                ui.add_sized(
                                    egui::vec2(width, 34.0),
                                    egui::DragValue::new(&mut filters.minimum_score)
                                        .range(0..=100)
                                        .suffix("%"),
                                )
                                .on_hover_text(tr!(form_anilist_average_score_0_means_no_minimum));
                            }
                            _ => {
                                ui.horizontal_wrapped(|ui| {
                                    let mut enabled = filters.year.is_some();
                                    if ui.checkbox(&mut enabled, tr!(choose_year)).changed() {
                                        filters.year = enabled.then_some(current_year);
                                    }
                                    if let Some(year) = &mut filters.year {
                                        ui.add(
                                            egui::DragValue::new(year)
                                                .range(1900..=2100)
                                                .speed(0.1),
                                        );
                                    }
                                });
                            }
                        }
                    },
                );
            }
        });
        ui.add_space(12.0);
    }
    submit
}
