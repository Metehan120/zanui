use super::{CacheUsage, Message, Workspace, persistence::Write, view::section};
use crate::frontend::i18n::{language_name, tr};
use crate::frontend::jumps::{self, Jump, SettingsCategory};
use crate::frontend::widgets::ComboBoxRipple;
use crate::frontend::widgets::{button as feedback_button, ripple_button};
use crate::frontend::{
    ACCENT, GOLD, MUTED, eyebrow,
    widgets::{Icon, icon, panel, secondary, slider},
};
use eframe::egui::{self, RichText};
use std::time::Duration;
use zanui::backend::{
    cache::{ANIME_PAGE_CACHE, ClearScope},
    rate_limit,
    settings::{
        DEFAULT_CACHE_SIZE_GIB, DefaultAddMode, INFINITE_CACHE_BYTES, INFINITE_CACHE_SIZE_GIB,
        MAX_CACHE_SIZE_GIB, MIN_CACHE_SIZE_GIB, MotionPreference, NOTIFICATION_POPUP_SECONDS,
        Settings, ThemeMode, ThemePalette, TitleLanguage, UiLanguage, cache_size_bytes,
        normalize_cache_size_gib,
    },
};

const MANGA_PROVIDERS_CATEGORY: usize = 6;

fn title_language_label(value: TitleLanguage) -> &'static str {
    match value {
        TitleLanguage::Preferred => {
            tr!(anilist_default)
        }
        TitleLanguage::English => tr!(english),
        TitleLanguage::Romaji => tr!(japanese_romaji),
        TitleLanguage::Native => tr!(japanese_native),
    }
}

fn cache_limit_slider(ui: &mut egui::Ui, gib: &mut f64) -> egui::Response {
    let infinite = tr!(cache_size_infinite);
    slider(
        ui,
        egui::Slider::new(gib, MIN_CACHE_SIZE_GIB..=INFINITE_CACHE_SIZE_GIB)
            .step_by(0.25)
            .custom_formatter(move |value, _| {
                if value > MAX_CACHE_SIZE_GIB as f64 {
                    infinite.into()
                } else {
                    let value = format!("{value:.2}");
                    format!("{} GiB", value.trim_end_matches('0').trim_end_matches('.'))
                }
            })
            .custom_parser(move |text| {
                let text = text.trim();
                if text == infinite {
                    Some(INFINITE_CACHE_SIZE_GIB)
                } else {
                    let value = text
                        .strip_suffix("GiB")
                        .unwrap_or(text)
                        .trim()
                        .parse::<f64>()
                        .ok()?;
                    value.is_finite().then(|| normalize_cache_size_gib(value))
                }
            }),
    )
}

fn theme_mode_label(value: ThemeMode) -> &'static str {
    match value {
        ThemeMode::System => tr!(system),
        ThemeMode::Light => tr!(light),
        ThemeMode::Dark => tr!(dark),
    }
}

fn motion_label(value: MotionPreference) -> &'static str {
    match value {
        MotionPreference::Full => tr!(full),
        MotionPreference::Reduced => tr!(reduced),
    }
}

fn add_mode_label(value: DefaultAddMode) -> &'static str {
    match value {
        DefaultAddMode::Ask => tr!(ask),
        DefaultAddMode::Sync => tr!(workspace_sync),
        DefaultAddMode::WithoutSync => tr!(without_sync),
    }
}

pub(super) fn settings_row(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    controls: impl FnOnce(&mut egui::Ui),
) {
    let width = ui.available_width();
    let label = |ui: &mut egui::Ui| {
        ui.label(RichText::new(title).strong());
        ui.label(RichText::new(description).small().color(MUTED()));
    };
    if width >= 600.0 {
        ui.horizontal_top(|ui| {
            let label_width = (width * 0.45).min(340.0).min(width - 300.0);
            ui.allocate_ui_with_layout(
                egui::vec2(label_width, 0.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ui.set_width(label_width);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    label(ui);
                },
            );
            ui.vertical(controls);
        });
    } else {
        label(ui);
        ui.add_space(4.0);
        controls(ui);
    }
}

fn settings_card_heading(ui: &mut egui::Ui, symbol: Icon, heading: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
        icon(ui.painter(), rect, symbol, ACCENT());
        ui.label(RichText::new(heading).strong());
    });
    ui.add_space(4.0);
}

impl Workspace {
    pub(in crate::frontend) fn apply_motion(&self, ctx: &egui::Context) {
        let reduced = self.motion == MotionPreference::Reduced;
        let previous = ctx.data_mut(|data| {
            let id = egui::Id::unique("zanui-reduced-motion");
            let previous = data.get_temp::<bool>(id).unwrap_or(false);
            data.insert_temp(id, reduced);
            previous
        });
        if previous != reduced {
            ctx.global_style_mut(|style| style.animation_time = if reduced { 0.0 } else { 0.16 });
        }
    }

    pub(super) fn current_settings(&self) -> Settings {
        Settings {
            shortcuts: self.shortcuts.clone(),
            onboarding_complete: self.onboarding_complete,
            cache_size_gib: self.cache_size_gib,
            interface_scale: self.scale,
            ui_language: self.ui_language,
            motion: self.motion,
            default_add_mode: self.default_add_mode,
            show_frame_times: self.show_frame_times,

            glass_home_page: self.glass_home_page,
            use_spotlight_banner_for_home_background: self.use_spotlight_banner_for_home_background,
            show_glass_background_accent_tint: self.show_glass_background_accent_tint,

            custom_theme: self.custom_theme,
            theme_mode: self.theme_mode,
            theme_palette: self.theme_palette,
            favorite_studios: self.favorite_studios.clone(),
            favorite_characters: self.favorite_characters.clone(),
            discover_presets: self.discover_presets.clone(),
            search_presets: self.search_presets.clone(),
            continue_watching_sort: self.continue_watching_sort,
            title_language: self.title_language,
            request_interval_ms: rate_limit::request_interval().as_millis() as u64,
            enable_hentai: self.enable_hentai,
            sync_after_edits: self.auto_sync,
            periodic_action: self.periodic_action,
            notify_sync_started: self.notifications.notify_sync_started,
            notify_sync_complete: self.notifications.notify_sync_complete,

            notify_episode_aired: self.notifications.notify_episode_aired,
            notify_background_metadata_errors: self.notifications.notify_background_metadata_errors,
            show_notification_popups: self.notifications.popups_enabled(),
            notification_popup_seconds: self.notifications.popup_seconds,
            anilist_client_id: self.client_id.clone(),
            backup_path: self.backup_path.clone(),
        }
        .normalized()
    }

    pub(in crate::frontend) fn ui_language_picker(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        egui::ComboBox::from_id_salt("ui-language")
            .width(180.0_f32.min(ui.available_width()))
            .selected_text(language_name(self.ui_language))
            .show_ui_with_ripple(ui, |ui| {
                for language in UiLanguage::ALL {
                    changed |= ui
                        .selectable_value(&mut self.ui_language, language, language_name(language))
                        .changed();
                }
            });
        if changed {
            ui.ctx().request_repaint();
        }
    }

    fn title_language_picker(&mut self, ui: &mut egui::Ui, id_salt: &str) {
        egui::ComboBox::from_id_salt(id_salt)
            .width(220.0_f32.min(ui.available_width()))
            .selected_text(title_language_label(self.title_language))
            .show_ui_with_ripple(ui, |ui| {
                for language in TitleLanguage::ALL {
                    ui.selectable_value(
                        &mut self.title_language,
                        language,
                        title_language_label(language),
                    );
                }
            });
        crate::frontend::data::set_title_language(ui.ctx(), self.title_language);
    }

    fn glass_background_options(&mut self, ui: &mut egui::Ui) {
        ui.add_enabled_ui(self.glass_home_page, |ui| {
            ui.checkbox(
                &mut self.use_spotlight_banner_for_home_background,
                tr!(use_spotlight_banner_for_home_background),
            )
            .on_hover_text(tr!(use_the_first_spotlight_title_s_banner));
            ui.checkbox(
                &mut self.show_glass_background_accent_tint,
                tr!(show_glass_background_accent_tint),
            )
            .on_hover_text(tr!(tint_the_glass_background_with_the_current));
        });
    }

    pub(in crate::frontend) fn welcome_content(&mut self, ui: &mut egui::Ui) {
        let compact = ui.available_width() < 600.0 || ui.ctx().content_rect().height() < 600.0;
        let margin = if compact { 12 } else { 16 };
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        let panel_width = ui.available_width();
        panel().inner_margin(margin).show(ui, |ui| {
            ui.set_width((panel_width - 2.0 * margin as f32 - 2.0).max(1.0));
            eyebrow(ui, tr!(your_preferences));
            ui.add_space(4.0);
            ui.label(RichText::new(tr!(make_zanui_yours)).size(18.0).strong());
            ui.label(
                RichText::new(tr!(you_can_change_these_later_in_settings))
                    .small()
                    .color(MUTED()),
            );
            ui.add_space(10.0);
            ui.label(RichText::new(tr!(theme)).strong());
            ui.label(
                RichText::new(tr!(follow_your_device_or_choose_light_or))
                    .small()
                    .color(MUTED()),
            );
            ui.add_space(4.0);
            self.theme_choice(ui);
            if self.custom_theme {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(tr!(your_custom_palette_is_active_choose_a))
                        .small()
                        .color(MUTED()),
                );
            }
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(10.0);
            let columns = if ui.available_width() >= 600.0 { 2 } else { 1 };
            let width = (ui.available_width() - 12.0 * (columns - 1) as f32) / columns as f32;
            for row in [0, 1, 2, 3].chunks(columns) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for &card in row {
                        ui.allocate_ui_with_layout(
                            egui::vec2(width, 0.0),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                ui.set_width(width.max(1.0));

                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                                let (symbol, heading, description) = match card {
                                    0 => (
                                        Icon::Library,
                                        tr!(title_language),
                                        tr!(how_titles_appear_across_zanui),
                                    ),
                                    1 => (
                                        Icon::Settings,
                                        tr!(adult_content),
                                        tr!(text_18_only_adult_results_still_require_opting),
                                    ),
                                    2 => (
                                        Icon::Home,
                                        tr!(page_appearance),
                                        tr!(choose_translucent_pages_or_the_classic_appearance),
                                    ),
                                    _ => (
                                        Icon::Statistics,
                                        tr!(cache_limit),
                                        tr!(artwork_and_public_catalog_data_only_your),
                                    ),
                                };
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 7.0;
                                    let (rect, _) = ui.allocate_exact_size(
                                        egui::vec2(16.0, 16.0),
                                        egui::Sense::hover(),
                                    );
                                    icon(ui.painter(), rect, symbol, ACCENT());
                                    ui.label(RichText::new(heading).strong());
                                });
                                ui.add_space(4.0);
                                ui.label(RichText::new(description).small().color(MUTED()));
                                ui.add_space(4.0);
                                match card {
                                    0 => {
                                        self.title_language_picker(ui, "welcome-title-language");
                                    }
                                    1 => {
                                        ui.checkbox(
                                            &mut self.enable_hentai,
                                            tr!(show_hentai_category_and_adult_content_filters),
                                        );
                                    }
                                    2 => {
                                        ui.checkbox(&mut self.glass_home_page, tr!(glass_pages));
                                        self.glass_background_options(ui);
                                    }
                                    _ => {
                                        let response = ui
                                            .add_enabled_ui(
                                                !self.cache_limit_busy && !self.cache_loading,
                                                |ui| {
                                                    ui.spacing_mut().slider_width =
                                                        (ui.available_width() - 90.0)
                                                            .clamp(0.0, 360.0);
                                                    cache_limit_slider(
                                                        ui,
                                                        &mut self.cache_size_draft_gib,
                                                    )
                                                },
                                            )
                                            .inner;
                                        if response.drag_stopped()
                                            || (response.changed() && !response.dragged())
                                        {
                                            self.apply_cache_limit(ui.ctx());
                                        }
                                        if self.cache_limit_busy {
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spinner();
                                                ui.label(
                                                    RichText::new(tr!(applying_cache_limit))
                                                        .small()
                                                        .color(MUTED()),
                                                );
                                            });
                                        }
                                        if let Some(error) = &self.cache_limit_error {
                                            ui.colored_label(GOLD(), error);
                                            if feedback_button(ui, tr!(retry_cache_limit)).clicked()
                                            {
                                                self.apply_cache_limit(ui.ctx());
                                            }
                                        }
                                    }
                                }
                            },
                        );
                    }
                });
                ui.add_space(10.0);
            }
        });
    }

    pub fn persist_settings_if_changed(&mut self) {
        let settings = self.current_settings();
        if settings != self.settings_observed {
            self.settings_revision += 1;
            self.settings_observed = settings;
            if self.settings_ready {
                self.queue_settings();
            }
        }
    }

    pub(super) fn queue_settings(&mut self) {
        self.settings_pending = true;
        match &self.writes {
            Some(writer)
                if writer
                    .send(Write::Settings(
                        self.settings_revision,
                        self.current_settings(),
                    ))
                    .is_ok() => {}
            _ => {
                self.settings_pending = false;
                let error = "Settings writer unavailable; changes apply only until restart.";
                self.notifications.push("Settings error", error.into());
                self.settings_error = Some(error.into());
            }
        }
    }

    pub fn inspect_cache(&mut self, ctx: &egui::Context) {
        if self.cache_loading || self.cache_limit_busy {
            return;
        }
        self.cache_loading = true;
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        self.runtime.spawn(async move {
            let result = tokio::task::spawn_blocking(|| {
                let storage = ANIME_PAGE_CACHE.storage();
                Ok(CacheUsage {
                    payload_bytes: storage.size_bytes().map_err(|error| error.to_string())?,
                    file_bytes: storage
                        .file_size_bytes()
                        .map_err(|error| error.to_string())?,
                    limit_bytes: storage.max_cache_bytes(),
                })
            })
            .await
            .unwrap_or_else(|error| Err(error.to_string()));
            let _ = sender.send(Message::CacheSize(result));
            ctx.request_repaint();
        });
    }

    fn apply_cache_limit(&mut self, ctx: &egui::Context) {
        if self.cache_limit_busy || self.cache_loading {
            return;
        }
        let gib = normalize_cache_size_gib(self.cache_size_draft_gib);
        self.cache_size_draft_gib = gib;
        self.cache_limit_busy = true;
        self.cache_limit_error = None;
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        self.runtime.spawn(async move {
            let result = tokio::task::spawn_blocking(move || {
                ANIME_PAGE_CACHE
                    .storage()
                    .set_max_cache_bytes(cache_size_bytes(gib))
                    .map_err(|error| error.to_string())
            })
            .await
            .unwrap_or_else(|error| Err(error.to_string()));
            let _ = sender.send(Message::CacheLimitChanged { gib, result });
            ctx.request_repaint();
        });
    }

    pub(super) fn effective_palette(&self, ctx: &egui::Context) -> ThemePalette {
        if self.custom_theme {
            self.theme_palette
        } else {
            crate::frontend::theme::palette_for(self.theme_mode, ctx)
        }
    }

    pub(super) fn apply_theme(&mut self, ctx: &egui::Context) {
        let palette = self.effective_palette(ctx);
        crate::frontend::theme::apply_palette(ctx, &palette);
        self.applied_theme = Some(palette);
    }

    fn theme_choice(&mut self, ui: &mut egui::Ui) {
        egui::ComboBox::from_id_salt("theme-mode-setting")
            .width(180.0_f32.min(ui.available_width()))
            .selected_text(if self.custom_theme {
                tr!(custom)
            } else {
                theme_mode_label(self.theme_mode)
            })
            .show_ui_with_ripple(ui, |ui| {
                for mode in ThemeMode::ALL {
                    if ui
                        .selectable_label(
                            !self.custom_theme && self.theme_mode == mode,
                            theme_mode_label(mode),
                        )
                        .clicked()
                    {
                        self.theme_mode = mode;
                        self.custom_theme = false;
                        self.apply_theme(ui.ctx());
                    }
                }
            });
    }

    fn theme_settings(&mut self, ui: &mut egui::Ui) {
        section(ui, tr!(your_palette), |ui| {
            let mut changed = ui
                .checkbox(&mut self.custom_theme, tr!(use_custom_theme))
                .changed();
            ui.label(
                RichText::new(tr!(custom_colors_override_the_built_in_theme))
                    .small()
                    .color(MUTED()),
            );
            if self.custom_theme {
                self.theme_file_controls(ui);
                ui.add_space(12.0);
                ui.label(
                    RichText::new(tr!(enter_hex_or_rgba_values_or_use))
                        .small()
                        .color(MUTED()),
                );
                ui.add_space(12.0);
                for (label, color) in [
                    (tr!(accent), &mut self.theme_palette.accent),
                    (tr!(logo), &mut self.theme_palette.logo),
                    (tr!(background), &mut self.theme_palette.background),
                    (tr!(sidebar), &mut self.theme_palette.sidebar),
                    (tr!(cards_surfaces), &mut self.theme_palette.surface),
                    (tr!(primary_text), &mut self.theme_palette.text),
                    (tr!(secondary_text), &mut self.theme_palette.muted),
                    (tr!(borders), &mut self.theme_palette.border),
                    (tr!(highlights), &mut self.theme_palette.gold),
                ] {
                    let (color_changed, invalid) =
                        super::theme_editor::color_editor(ui, label, color);
                    changed |= color_changed;
                    if invalid {
                        self.notifications.push(
                            tr!(invalid_theme_color),
                            format!(
                                "{label}: use hex or RGBA with integer channels from 0 to 255."
                            ),
                        );
                    }
                    ui.add_space(10.0);
                }
                ui.label(
                    RichText::new(tr!(logo_color_is_independent_of_buttons_links))
                        .small()
                        .color(MUTED()),
                );
                ui.add_space(12.0);
                let palette = self.theme_palette;
                let rgba = |color: [u8; 4]| {
                    egui::Color32::from_rgba_unmultiplied(color[0], color[1], color[2], color[3])
                };
                egui::Frame::new()
                    .fill(rgba(palette.background))
                    .stroke(egui::Stroke::new(1.0, rgba(palette.border)))
                    .corner_radius(12)
                    .inner_margin(16)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(tr!(a_preview_of_your_next_favorite))
                                .strong()
                                .color(rgba(palette.text)),
                        );
                        ui.label(
                            RichText::new(tr!(artwork_stories_and_a_little_more_you))
                                .small()
                                .color(rgba(palette.muted)),
                        );
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(tr!(your_accent))
                                    .strong()
                                    .color(rgba(palette.accent)),
                            );
                            ui.label(RichText::new(tr!(logo)).strong().color(rgba(palette.logo)));
                            ui.label(RichText::new(tr!(highlights)).color(rgba(palette.gold)));
                        });
                    });
                ui.add_space(12.0);
                ui.horizontal_wrapped(|ui| {
                    if secondary(ui, tr!(start_from_selected_theme)).clicked() {
                        self.theme_palette =
                            crate::frontend::theme::palette_for(self.theme_mode, ui.ctx());
                        changed = true;
                    }
                    if secondary(ui, tr!(reset_to_dark_mint)).clicked() {
                        self.custom_theme = false;
                        self.theme_mode = ThemeMode::Dark;
                        self.theme_palette = ThemePalette::default();
                        changed = true;
                    }
                });
                ui.label(
                    RichText::new(tr!(keep_text_and_background_colors_distinct_for))
                        .small()
                        .color(MUTED()),
                );
            }
            if changed {
                self.apply_theme(ui.ctx());
            }
        });
    }

    /// Returns the requested cache-clearing scope, if any.
    pub fn settings(
        &mut self,
        ui: &mut egui::Ui,
        cache_refresh_status: Option<&str>,
    ) -> Option<ClearScope> {
        let selectable =
            std::mem::replace(&mut ui.style_mut().interaction.selectable_labels, false);
        let clear_cache = self.settings_content(ui, cache_refresh_status);
        ui.style_mut().interaction.selectable_labels = selectable;
        clear_cache
    }

    fn settings_content(
        &mut self,
        ui: &mut egui::Ui,
        cache_refresh_status: Option<&str>,
    ) -> Option<ClearScope> {
        let mut clear_cache = None;
        if let Some(error) = self.settings_error.clone() {
            ui.colored_label(GOLD(), error);
            if self.settings_ready && feedback_button(ui, tr!(retry_saving_settings)).clicked() {
                self.queue_settings();
            }
        } else if self.settings_pending {
            ui.label(RichText::new(tr!(saving_settings)).small().color(MUTED()));
        } else if self.settings_ready {
            ui.label(
                RichText::new(tr!(preferences_saved_locally_in_settings_archive))
                    .small()
                    .color(MUTED()),
            );
        }
        ui.add_space(14.0);
        let category_id = ui.make_persistent_id("settings-category");
        let jump = match jumps::pending(ui.ctx()) {
            Some(Jump::Settings(category)) => Some(category),
            _ => None,
        };
        let requested = self.settings_category_request.take();
        let mut category = jump
            .map(|category| match category {
                SettingsCategory::Appearance => 0,
                SettingsCategory::Content => 1,
                SettingsCategory::MangaProviders => MANGA_PROVIDERS_CATEGORY,
                SettingsCategory::Shortcuts => 4,
                SettingsCategory::Notifications => 5,
                SettingsCategory::StorageNetwork => 2,
                SettingsCategory::Advanced => 3,
            })
            .or(requested)
            .unwrap_or_else(|| {
                ui.data(|data| data.get_temp::<usize>(category_id))
                    .unwrap_or(0)
            })
            .min(MANGA_PROVIDERS_CATEGORY);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
            for (index, label) in [
                (0, tr!(appearance)),
                (1, tr!(content)),
                (MANGA_PROVIDERS_CATEGORY, tr!(manga_providers)),
                (4, tr!(shortcuts)),
                (5, tr!(notifications)),
                (2, tr!(storage_network)),
                (3, tr!(advanced)),
            ] {
                if crate::frontend::widgets::segmented(ui, label, category == index).clicked()
                    && jump.is_none()
                {
                    category = index;
                }
            }
        });
        ui.data_mut(|data| data.insert_temp(category_id, category));
        ui.add_space(12.0);
        if let Some(category) = jump {
            jumps::anchor(ui, Jump::Settings(category));
        }
        settings_card_heading(
            ui,
            [
                Icon::Settings,
                Icon::Library,
                Icon::Statistics,
                Icon::Settings,
                Icon::Settings,
                Icon::Settings,
                Icon::Library,
            ][category],
            [
                tr!(appearance),
                tr!(content),
                tr!(storage_network),
                tr!(advanced),
                tr!(shortcuts),
                tr!(notifications),
                tr!(manga_providers),
            ][category],
        );
        ui.label(
            RichText::new(
                [
                    tr!(your_space_your_style_fine_tune_the),
                    tr!(choose_the_titles_and_content_you_want),
                    tr!(balance_fast_browsing_with_your_disk_space),
                    tr!(manage_library_backups_and_diagnostic_controls),
                    tr!(customize_keyboard_shortcuts_for_search_and_navigation),
                    tr!(choose_which_activity_appears_in_your_notifications),
                    tr!(manga_plugins_local_only),
                ][category],
            )
            .color(MUTED()),
        );
        ui.add_space(12.0);
        if category == 0 {
            section(ui, tr!(interface), |ui| {
                settings_row(
                    ui,
                    tr!(interface_language),
                    tr!(changes_menus_and_controls_not_media_titles),
                    |ui| self.ui_language_picker(ui),
                );
                ui.separator();
                settings_row(
                    ui,
                    tr!(theme),
                    tr!(follow_your_device_or_choose_light_or),
                    |ui| {
                        self.theme_choice(ui);
                    },
                );
                ui.separator();
                settings_row(
                    ui,
                    tr!(motion),
                    tr!(reduced_skips_movement_and_decorative_animation_while),
                    |ui| {
                        egui::ComboBox::from_id_salt("motion-setting")
                            .width(180.0_f32.min(ui.available_width()))
                            .selected_text(motion_label(self.motion))
                            .show_ui_with_ripple(ui, |ui| {
                                for motion in MotionPreference::ALL {
                                    if ui
                                        .selectable_value(
                                            &mut self.motion,
                                            motion,
                                            motion_label(motion),
                                        )
                                        .changed()
                                    {
                                        self.apply_motion(ui.ctx());
                                    }
                                }
                            });
                    },
                );
                ui.separator();
                settings_row(
                    ui,
                    tr!(page_appearance),
                    tr!(customize_translucent_page_surfaces_and_the_home),
                    |ui| {
                        ui.vertical(|ui| {
                            ui.checkbox(&mut self.glass_home_page, tr!(glass_pages))
                                .on_hover_text(tr!(use_translucent_surfaces_on_pages_instead_of));
                            self.glass_background_options(ui);
                        });
                    },
                );
                ui.separator();
                settings_row(
                    ui,
                    tr!(interface_scale),
                    tr!(adjust_the_size_of_the_interface),
                    |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().slider_width =
                                (ui.available_width() - 96.0).clamp(0.0, 280.0);
                            if slider(
                                ui,
                                egui::Slider::new(&mut self.scale, 0.8..=1.5)
                                    .suffix("×")
                                    .step_by(0.05)
                                    .fixed_decimals(2),
                            )
                            .changed()
                            {
                                ui.ctx().set_zoom_factor(self.scale);
                            }
                            if secondary(ui, tr!(reset_scale)).clicked() {
                                self.scale = 1.0;
                                ui.ctx().set_zoom_factor(1.0);
                            }
                        });
                    },
                );
            });
            self.theme_settings(ui);
        }
        if category == 1 {
            section(ui, tr!(content_preferences), |ui| {
                settings_row(
                    ui,
                    tr!(anime_title_language),
                    tr!(applies_immediately_falls_back_to_the_available),
                    |ui| {
                        self.title_language_picker(ui, "anime-title-language-setting");
                    },
                );
                ui.separator();
                settings_row(
                    ui,
                    tr!(library_defaults),
                    tr!(choose_how_future_additions_are_added_explicit),
                    |ui| {
                        ui.label(RichText::new(tr!(default_add_mode)).strong());
                        egui::ComboBox::from_id_salt("default-add-mode-setting")
                            .width(180.0_f32.min(ui.available_width()))
                            .selected_text(add_mode_label(self.default_add_mode))
                            .show_ui_with_ripple(ui, |ui| {
                                for mode in DefaultAddMode::ALL {
                                    if ui
                                        .selectable_value(
                                            &mut self.default_add_mode,
                                            mode,
                                            add_mode_label(mode),
                                        )
                                        .on_hover_text(match mode {
                                            DefaultAddMode::Ask => {
                                                tr!(choose_whether_to_sync_each_time_you)
                                            }
                                            DefaultAddMode::Sync => {
                                                tr!(add_titles_directly_and_include_them_in)
                                            }
                                            DefaultAddMode::WithoutSync => {
                                                tr!(add_titles_directly_and_exclude_them_from)
                                            }
                                        })
                                        .changed()
                                    {
                                        ui.ctx().data_mut(|data| {
                                            data.insert_temp(
                                                egui::Id::unique("zanui-default-add-mode"),
                                                mode,
                                            )
                                        });
                                    }
                                }
                            });
                    },
                );
                ui.separator();
                settings_row(
                    ui,
                    tr!(adult_content),
                    tr!(show_the_hentai_category_and_adult_18),
                    |ui| {
                        ui.checkbox(&mut self.enable_hentai, tr!(enable_hentai));
                    },
                );
            });
        }
        if category == 2 {
            section(ui, tr!(network_pacing), |ui| {
                ui.label(
                    RichText::new(tr!(control_how_quickly_zanui_contacts_anilist))
                        .small()
                        .color(MUTED()),
                );
                ui.add_space(10.0);
                ui.label(RichText::new(tr!(anilist_request_spacing)).strong());
                let mut seconds = rate_limit::request_interval().as_secs_f64();
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().slider_width =
                        (ui.available_width() - 110.0).clamp(80.0, 280.0);
                    if slider(
                        ui,
                        egui::Slider::new(
                            &mut seconds,
                            rate_limit::MIN_REQUEST_INTERVAL.as_secs_f64()
                                ..=rate_limit::MAX_REQUEST_INTERVAL.as_secs_f64(),
                        )
                        .suffix(" s")
                        .step_by(0.001)
                        .fixed_decimals(3),
                    )
                    .changed()
                    {
                        rate_limit::set_request_interval(Duration::from_secs_f64(seconds));
                    }
                    if secondary(ui, tr!(reset_to_90_min)).clicked() {
                        seconds =
                            rate_limit::set_request_interval(rate_limit::DEFAULT_REQUEST_INTERVAL)
                                .as_secs_f64();
                    }
                });
                let pacing = if seconds == 0.0 {
                    "0 ms · no client-side request spacing. Saved automatically; AniList cooldowns still take priority.".into()
                } else {
                    format!(
                        "About {:.0} requests/minute. Saved automatically; AniList cooldowns still take priority.",
                        60.0 / seconds
                    )
                };
                ui.label(RichText::new(pacing).small().color(MUTED()));
            });
            section(ui, tr!(cache_storage), |ui| {
                ui.label(
                    RichText::new(tr!(keep_frequently_used_artwork_and_anime_data))
                        .small()
                        .color(MUTED()),
                );
                ui.add_space(10.0);
                ui.label(RichText::new(tr!(maximum_cached_data_size)).strong());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().slider_width =
                        (ui.available_width() - 120.0).clamp(80.0, 280.0);
                    let mut gib = self.cache_size_draft_gib;
                    if ui
                        .add_enabled_ui(!self.cache_limit_busy, |ui| {
                            cache_limit_slider(ui, &mut gib)
                        })
                        .inner
                        .changed()
                    {
                        self.cache_size_draft_gib = gib;
                    }
                    let can_apply = self.settings_ready
                        && !self.cache_loading
                        && !self.cache_limit_busy
                        && cache_refresh_status.is_none()
                        && self.cache_limit_bytes.is_some();
                    if ui
                        .add_enabled(
                            can_apply,
                            ripple_button(egui::Button::new(tr!(apply_cache_limit))),
                        )
                        .clicked()
                    {
                        self.apply_cache_limit(ui.ctx());
                    }
                    if ui
                        .add_enabled(
                            !self.cache_limit_busy,
                            ripple_button(egui::Button::new(tr!(default_5_gib))),
                        )
                        .clicked()
                    {
                        self.cache_size_draft_gib = DEFAULT_CACHE_SIZE_GIB as f64;
                    }
                    if self.cache_limit_busy {
                        ui.spinner();
                        ui.label(tr!(applying_cache_limit));
                    }
                });
                ui.label(
                    RichText::new(tr!(cache_size_limit_hint))
                        .small()
                        .color(MUTED()),
                );
                if let Some(error) = &self.cache_limit_error {
                    ui.colored_label(GOLD(), error);
                }
                ui.add_space(10.0);
                if let Some(bytes) = self.cache_bytes {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "{:.1} MiB cached",
                                bytes as f64 / (1024.0 * 1024.0),
                            ))
                            .size(18.0)
                            .strong(),
                        );
                        let limit = match (self.cache_file_bytes, self.cache_limit_bytes) {
                            (Some(file), Some(INFINITE_CACHE_BYTES)) => {
                                let mib = format!("{:.1}", file as f64 / (1024.0 * 1024.0));
                                tr!(cache_size_infinite_usage; mib = mib)
                            }
                            (Some(file), Some(limit)) => format!(
                                "{:.1} MiB on disk · {:.0} MiB cached data limit",
                                file as f64 / (1024.0 * 1024.0),
                                limit as f64 / (1024.0 * 1024.0),
                            ),
                            _ => "Memory fallback · 256 MiB cached data limit".into(),
                        };
                        ui.label(RichText::new(limit).small().color(MUTED()));
                    });
                    if self.cache_limit_bytes != Some(INFINITE_CACHE_BYTES) {
                        ui.add(
                            egui::ProgressBar::new(match self.cache_limit_bytes {
                                Some(limit) => (bytes as f64 / limit.max(1) as f64) as f32,
                                None => (bytes as f64 / (256.0 * 1024.0 * 1024.0)) as f32,
                            })
                            .desired_width(ui.available_width())
                            .desired_height(4.0)
                            .fill(ACCENT()),
                        );
                    }
                    ui.add_space(10.0);
                } else {
                    ui.label(
                        RichText::new(tr!(check_storage_usage_when_you_need_it)).color(MUTED()),
                    );
                    ui.add_space(6.0);
                }
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled_ui(!self.cache_loading && !self.cache_limit_busy, |ui| {
                            secondary(ui, tr!(inspect_cache_usage))
                        })
                        .inner
                        .clicked()
                    {
                        self.inspect_cache(ui.ctx());
                    }
                    for (label, scope) in [
                        (tr!(clear_images), ClearScope::Images),
                        (tr!(clear_metadata), ClearScope::Metadata),
                        (tr!(clear_all_cache), ClearScope::All),
                    ] {
                        if ui
                            .add_enabled_ui(
                                cache_refresh_status.is_none() && !self.cache_limit_busy,
                                |ui| secondary(ui, label),
                            )
                            .inner
                            .clicked()
                        {
                            clear_cache = Some(scope);
                        }
                    }
                    if let Some(status) = cache_refresh_status {
                        ui.label(RichText::new(status).small().color(MUTED()));
                    }
                    if self.cache_loading {
                        ui.add(egui::Spinner::new().size(16.0));
                    }
                });
                ui.add_space(8.0);
                ui.label(RichText::new("Images usually take up more cache space; clearing metadata typically has a smaller effect. The database file may not shrink immediately.").small().color(MUTED()));
                ui.label(
                    RichText::new(tr!(your_library_notes_scores_and_favorites_will))
                        .small()
                        .color(ACCENT()),
                );
                ui.collapsing(tr!(refresh_storage_details), |ui| {
                ui.label("Search results refresh after 15 minutes. Catalog feeds, anime details, characters and artwork refresh after 7 minutes 30 seconds. Cached content appears immediately, stays visible while refreshing, and is kept if an update fails. Refreshing does not renew the old record's timestamp. When cached data reaches the limit, all cached images are cleared rather than individual oldest records. Metadata reaching 25% of the limit clears both groups. Database overhead is not included in the cached data limit. Cleared pages are reused, so the file may not shrink. Already displayed artwork stays visible; missing cached artwork is downloaded again when needed.");
            });
            });
        }
        if category == 4 {
            section(ui, tr!(keyboard_shortcuts), |ui| self.shortcut_settings(ui));
        }
        if category == 5 {
            section(ui, tr!(notification_preferences), |ui| {
                ui.label(
                    RichText::new(tr!(notifications_are_kept_for_this_session_changes))
                        .small()
                        .color(MUTED()),
                );
                ui.add_space(8.0);
                settings_row(
                    ui,
                    tr!(notification_popup_duration),
                    tr!(notification_popup_duration_hint),
                    |ui| {
                        let mut enabled = self.notifications.popups_enabled();
                        if ui
                            .checkbox(&mut enabled, tr!(show_notification_popups))
                            .changed()
                        {
                            self.notifications.set_popups_enabled(enabled);
                        }
                        ui.add_enabled_ui(enabled, |ui| {
                            slider(
                                ui,
                                egui::Slider::new(
                                    &mut self.notifications.popup_seconds,
                                    NOTIFICATION_POPUP_SECONDS,
                                )
                                .suffix(tr!(notification_seconds_suffix)),
                            );
                        });
                    },
                );
                ui.separator();
                settings_row(
                    ui,
                    tr!(sync_activity),
                    tr!(sync_scheduled_notifications_are_always_shown),
                    |ui| {
                        ui.checkbox(
                            &mut self.notifications.notify_sync_started,
                            tr!(workspace_sync_started),
                        );
                        ui.checkbox(
                            &mut self.notifications.notify_sync_complete,
                            tr!(sync_completed),
                        );
                        ui.label(tr!(sync_failures_and_essential_errors_are_always));
                    },
                );
                ui.separator();
                settings_row(
                    ui,
                    tr!(episode_activity),
                    tr!(choose_whether_new_episodes_appear_in_notifications),
                    |ui| {
                        ui.checkbox(
                            &mut self.notifications.notify_episode_aired,
                            tr!(new_episode_aired),
                        );
                    },
                );
                ui.separator();
                settings_row(
                    ui,
                    tr!(background_metadata),
                    tr!(controls_background_refresh_errors_and_timeout_alerts),
                    |ui| {
                        ui.checkbox(
                            &mut self.notifications.notify_background_metadata_errors,
                            tr!(background_metadata_errors),
                        );
                    },
                );
            });
        }
        if category == MANGA_PROVIDERS_CATEGORY {
            self.manga_plugin_settings(ui);
        }
        if category == 3 {
            self.backup_settings(ui);

            section(ui, tr!(advanced), |ui| {
                ui.checkbox(&mut self.show_frame_times, tr!(show_frame_timing_overlay));
                ui.label(
                    RichText::new(tr!(shows_fps_cpu_frame_times_and_backend))
                        .small()
                        .color(MUTED()),
                );
            });
        }
        clear_cache
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    #[test]
    fn settings_rows_align_controls_and_stack_on_narrow_widths() {
        for width in [320.0, 900.0] {
            let ctx = egui::Context::default();
            let mut positions = Vec::new();
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 900.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|ui| egui::CentralPanel::default().show(ui, |ui| {
                    for description in ["Short.", "A much longer description that should wrap rather than moving the controls out of alignment."] {
                        settings_row(ui, "Label", description, |ui| {
                            positions.push(ui.allocate_exact_size(egui::vec2(30.0, 20.0), egui::Sense::hover()).0.min);
                        });
                    }
                }));
                },
            );
            assert_eq!(positions.len(), 2);
            assert!(
                (positions[0].x - positions[1].x).abs() < 1.0,
                "Controls should align at {width}: {positions:?}"
            );
            if width < 600.0 {
                assert!(positions[0].x < 30.0);
            } else {
                assert!(positions[0].x > 300.0 && positions[0].x < 380.0);
            }
        }
    }
}
