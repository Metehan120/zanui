use super::{Workspace, view::source};
use crate::frontend::i18n::tr;
use crate::frontend::widgets::{ComboBoxRipple, menu_button};
use crate::frontend::{
    ACCENT, GOLD, MUTED,
    data::checked_anilist_url,
    detail::Artwork,
    eyebrow,
    images::Images,
    primary,
    widgets::{Icon, contextual_panel, icon, panel, secondary},
};
use eframe::egui::{self, RichText, vec2};
use zanui::backend::{
    cache::{ImageType, storage::now},
    settings::PeriodicAction,
};

const ANILIST_CLIENT_ID: &str = "54801";

impl Workspace {
    pub(in crate::frontend) fn needs_sign_in(&self) -> bool {
        self.viewer.is_none()
    }

    fn sign_in_form(&mut self, ui: &mut egui::Ui, compact_privacy: bool) {
        if ui.hyperlink_to(
        tr!(authorize_in_browser),
        format!("https://anilist.co/api/v2/oauth/authorize?client_id={ANILIST_CLIENT_ID}&response_type=token"),
    ).clicked() {
        self.client_id = ANILIST_CLIENT_ID.into();
    }
        ui.label(
            RichText::new(tr!(authorize_zanui_in_your_browser_then_paste))
                .small()
                .color(MUTED()),
        );
        ui.add_space(12.0);
        ui.label(RichText::new(tr!(access_token_or_redirect_url)).strong());
        ui.add_sized(
            [ui.available_width(), 38.0],
            egui::TextEdit::singleline(self.token.as_mut_string())
                .align(egui::Align2::LEFT_CENTER)
                .password(!self.show_token)
                .hint_text(tr!(paste_token_or_authorization_url)),
        );
        ui.checkbox(&mut self.show_token, tr!(show_token));
        ui.add_space(6.0);

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(12.0, 8.0);
            if ui
                .add_enabled_ui(self.ready && !self.account_busy, |ui| {
                    primary(ui, tr!(connect_to_anilist))
                })
                .inner
                .clicked()
            {
                self.connect(ui.ctx());
            }
        });

        ui.add_space(14.0);
        let privacy = |ui: &mut egui::Ui| {
            ui.label(
                RichText::new(tr!(no_password_is_sent_to_zanui_your))
                    .small()
                    .color(ACCENT()),
            );
            ui.label(
                RichText::new(tr!(only_profile_metadata_is_saved_in_account))
                    .small()
                    .color(MUTED()),
            );
        };
        if compact_privacy {
            ui.label(
                RichText::new(tr!(no_password_required_you_authorize_securely_through))
                    .small()
                    .color(ACCENT()),
            );
            ui.collapsing(tr!(token_storage_privacy), privacy);
        } else {
            privacy(ui);
        }
    }

    /// Sign-in controls embedded in first-launch setup.
    pub(in crate::frontend) fn welcome_sign_in(&mut self, ui: &mut egui::Ui) {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        eyebrow(ui, tr!(account_view_your_list_your_way));
        ui.add_space(4.0);
        ui.label(
            RichText::new(tr!(connect_anilist_optional))
                .size(19.0)
                .strong(),
        );
        ui.add_space(4.0);
        ui.label(RichText::new(tr!(keep_your_anime_and_manga_lists_in)).color(MUTED()));
        ui.add_space(12.0);
        let connected = self.viewer.is_some();
        panel().inner_margin(14).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            if let Some(viewer) = &self.viewer {
                account_card_heading(ui, Icon::Account, tr!(your_anilist_profile));
                ui.add_space(6.0);
                ui.label(RichText::new(&viewer.name).size(20.0).strong());
                ui.label(
                    RichText::new(format!("AniList #{}", viewer.id))
                        .small()
                        .color(MUTED()),
                );
                ui.label(
                    RichText::new(tr!(connected_to_anilist))
                        .small()
                        .color(ACCENT()),
                );
                if let Some(url) = checked_anilist_url(&viewer.site_url) {
                    ui.hyperlink_to(tr!(open_profile), url.as_str());
                }
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);
                ui.checkbox(&mut self.auto_sync, tr!(sync_edits_automatically));
                ui.label(
                    RichText::new(tr!(your_anime_and_manga_lists_sync_after))
                        .small()
                        .color(MUTED()),
                );
            } else {
                account_card_heading(ui, Icon::Account, tr!(connect_to_anilist));
                ui.label(
                    RichText::new(tr!(bring_your_anime_and_manga_lists_together))
                        .small()
                        .color(MUTED()),
                );
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(6.0);
                ui.label(RichText::new(tr!(text_1_authorize_in_your_browser_2_paste)).strong());
                ui.add_space(4.0);
                self.sign_in_form(ui, true);
                ui.label(
                    RichText::new(tr!(your_token_is_stored_in_your_system))
                        .small()
                        .color(MUTED()),
                );
            }
        });
        if self.account_busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(if connected {
                    tr!(syncing_your_anilist_anime_and_manga_lists)
                } else {
                    tr!(verifying_your_anilist_account)
                });
            });
        }
        for error in [&self.account_error, &self.account_storage_error] {
            if let Some(error) = error {
                ui.colored_label(GOLD(), error);
            }
        }
        if let Some(error) = &self.load_error {
            ui.colored_label(GOLD(), error);
        }
    }

    pub(in crate::frontend) fn welcome_finish_button(&mut self, ui: &mut egui::Ui) -> bool {
        if self.viewer.is_some() {
            return primary(ui, tr!(continue_to_zanui)).clicked();
        }
        if secondary(ui, tr!(continue_locally)).clicked() {
            if let Some(task) = self.account_task.take() {
                task.abort();
            }
            self.epoch += 1;
            self.account_busy = false;
            self.token.zeroize();
            self.show_token = false;
            self.account_error = None;
            self.account_notice.clear();
            return true;
        }
        false
    }

    pub fn sync_bar(&mut self, ui: &mut egui::Ui) {
        if self.client.is_none() {
            return;
        }
        let label = if self.account_busy {
            tr!(syncing)
        } else {
            tr!(sync_now)
        };
        let hint = if let Some(error) = &self.account_error {
            tr!(sync_failed_error_click_to_retry; error = error)
        } else if self.account_busy && self.sync_progress.1 > 0 {
            tr!(done_total_edits_uploaded; done = self.sync_progress.0, total = self.sync_progress.1)
        } else {
            tr!(count_pending_edits_sync_anime_and_manga; count = self.pending())
        };
        if ui
            .add_enabled_ui(!self.account_busy, |ui| secondary(ui, label))
            .inner
            .on_hover_text(hint)
            .clicked()
        {
            self.sync(ui.ctx(), true);
        }
        ui.add_enabled_ui(!self.account_busy, |ui| {
            menu_button(ui, "▾", |ui| {
                if ui
                    .button(tr!(sync_with_removed))
                    .on_hover_text(tr!(one_time_sync_that_also_restores_removed))
                    .clicked()
                {
                    self.sync_with_removed(ui.ctx(), true);
                    ui.close();
                }
                if ui
                    .button(tr!(pull_from_anilist))
                    .on_hover_text(tr!(pull_without_uploading_pending_local_edits_are))
                    .clicked()
                {
                    self.sync(ui.ctx(), false);
                    ui.close();
                }
                if ui
                    .button(tr!(pull_with_removed))
                    .on_hover_text(tr!(pull_without_uploading_and_restore_removed_titles))
                    .clicked()
                {
                    self.sync_with_removed(ui.ctx(), false);
                    ui.close();
                }
            })
            .response
            .on_hover_text(tr!(sync_options));
        });
    }

    pub fn library_sync_feedback(&self, ui: &mut egui::Ui) {
        if self.account_busy && self.sync_progress.1 > 0 {
            ui.add(
                egui::ProgressBar::new(self.sync_progress.0 as f32 / self.sync_progress.1 as f32)
                    .desired_width(ui.available_width())
                    .desired_height(4.0)
                    .fill(ACCENT()),
            );
            ui.add_space(8.0);
        }
        if let Some(error) = &self.account_error {
            ui.add(egui::Label::new(RichText::new(error).small().color(GOLD())).wrap());
            ui.add_space(8.0);
        }
    }

    pub fn account(&mut self, ui: &mut egui::Ui, images: &mut Images) {
        let selectable =
            std::mem::replace(&mut ui.style_mut().interaction.selectable_labels, false);
        self.account_content(ui, images);
        ui.style_mut().interaction.selectable_labels = selectable;
    }

    fn account_content(&mut self, ui: &mut egui::Ui, images: &mut Images) {
        if !self.library_feedback(ui) {
            ui.add_space(12.0);
            if ui
                .add_enabled_ui(!self.account_storage_pending, |ui| {
                    secondary(ui, tr!(forget_saved_sign_in))
                })
                .inner
                .clicked()
            {
                self.disconnect();
            }
            if let Some(error) = &self.account_storage_error {
                ui.colored_label(GOLD(), error);
            }
            if !self.account_notice.is_empty() {
                ui.label(RichText::new(&self.account_notice).color(MUTED()));
            }
            return;
        }
        if let Some(viewer) = self.viewer.clone() {
            contextual_panel(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                let width = ui.available_width().max(0.0);
                let avatar_size = width.min(88.0);
                let overlap = if viewer.banner.is_empty() {
                    0.0
                } else {
                    avatar_size * 0.4
                };
                if !viewer.banner.is_empty() {
                    let source = ImageType::ImageUrl(viewer.banner.clone());
                    let response = images.paint_with_radius(
                        ui,
                        &source,
                        vec2(width, (width * 0.18).clamp(72.0, 140.0)),
                        "",
                        10,
                    );
                    Artwork::Banner.standalone(ui, response, &source, &viewer.name, || {
                        format!("anilist-user-{}-banner", viewer.id)
                    });
                }
                let layout = if width < 240.0 {
                    egui::Layout::top_down(egui::Align::LEFT)
                } else {
                    egui::Layout::left_to_right(egui::Align::TOP)
                };
                ui.with_layout(layout, |ui| {
                    ui.spacing_mut().item_spacing = vec2(16.0, 8.0);
                    let (slot, _) = ui.allocate_exact_size(
                        vec2(avatar_size, avatar_size - overlap),
                        egui::Sense::hover(),
                    );
                    let avatar_rect = egui::Rect::from_min_size(
                        slot.min - vec2(0.0, overlap),
                        vec2(avatar_size, avatar_size),
                    );
                    ui.painter().circle_filled(
                        avatar_rect.center(),
                        avatar_size * 0.5,
                        ui.visuals().panel_fill,
                    );
                    let inset = (avatar_size * 0.25).min(4.0);
                    let image_rect = avatar_rect.shrink(inset);
                    let mut avatar_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt("account-profile-avatar")
                            .max_rect(image_rect),
                    );
                    let source = source(&viewer.avatar);
                    let response = images.paint_with_radius(
                        &mut avatar_ui,
                        &source,
                        image_rect.size(),
                        &viewer.name,
                        (image_rect.width() * 0.5) as u8,
                    );
                    Artwork::Avatar.standalone(&avatar_ui, response, &source, &viewer.name, || {
                        format!("anilist-user-{}-avatar", viewer.id)
                    });
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::Label::new(RichText::new(&viewer.name).size(21.0).strong())
                                .wrap(),
                        );
                        ui.label(
                            RichText::new(format!("AniList #{}", viewer.id))
                                .small()
                                .color(MUTED()),
                        );
                        ui.label(
                            RichText::new(tr!(connected_to_anilist))
                                .small()
                                .color(ACCENT()),
                        );
                        if let Some(url) = checked_anilist_url(&viewer.site_url) {
                            ui.hyperlink_to(tr!(open_profile), url.as_str());
                        }
                    });
                });
                ui.add_space(12.0);
                ui.separator();
                ui.add_space(8.0);
                let stats = [
                    (tr!(account_view_anime), viewer.anime_count.to_string()),
                    (tr!(episodes), viewer.episodes_watched.to_string()),
                    (
                        tr!(hours_watched),
                        format!("{:.1}", viewer.minutes_watched as f64 / 60.0),
                    ),
                    (tr!(mean_score), format!("{:.1} / 100", viewer.mean_score)),
                ];
                let columns = if width >= 520.0 {
                    4
                } else if width >= 260.0 {
                    2
                } else {
                    1
                };
                for row in stats.chunks(columns) {
                    ui.columns(columns, |uis| {
                        for (ui, (label, value)) in uis.iter_mut().zip(row) {
                            crate::frontend::fact(ui, label, value);
                        }
                    });
                    if columns < 4 {
                        ui.add_space(8.0);
                    }
                }
                ui.add_space(10.0);
                ui.label(
                    RichText::new(tr!(anime_profile_snapshot_from_the_latest_successful))
                        .small()
                        .color(MUTED()),
                );
            });
            ui.add_space(16.0);

            account_columns(
                ui,
                self,
                |this, ui| this.account_sync_card(ui),
                |this, ui, column_height| {
                    let security_height = this.account_security_card(ui).height();
                    ui.add_space(12.0);
                    let help_height = column_height.map(|height| {
                        (height - security_height - 12.0 - ui.spacing().item_spacing.y).max(0.0)
                    });
                    account_help_card(ui, true, help_height);
                },
            );
        } else {
            self.account_signed_out_columns(ui);
        }
        if self.account_busy
            || !self.account_notice.is_empty()
            || self.account_error.is_some()
            || self.account_storage_error.is_some()
        {
            ui.add_space(8.0);
            contextual_panel(ui).inner_margin(14).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                ui.horizontal_wrapped(|ui| {
                    if self.account_busy {
                        ui.add(egui::Spinner::new().size(16.0));
                    }
                    if !self.account_notice.is_empty() {
                        ui.label(RichText::new(&self.account_notice).color(ACCENT()));
                    }
                });
                if self.account_busy && self.sync_progress.1 > 0 {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(tr!(done_total_local_edits_uploaded; done = self.sync_progress.0, total = self.sync_progress.1))
                        .small()
                        .color(MUTED()),
                    );
                    ui.add(
                        egui::ProgressBar::new(
                            self.sync_progress.0 as f32 / self.sync_progress.1 as f32,
                        )
                        .desired_width(ui.available_width())
                        .desired_height(4.0)
                        .fill(ACCENT()),
                    );
                }
                if let Some(error) = &self.account_error {
                    ui.colored_label(GOLD(), error);
                }
                if let Some(error) = &self.account_storage_error {
                    ui.colored_label(GOLD(), error);
                }
            });
        }
    }

    pub(in crate::frontend) fn account_sync_visible(&self) -> bool {
        self.ready && self.load_error.is_none() && self.viewer.is_some()
    }

    fn account_sync_card(&mut self, ui: &mut egui::Ui) {
        crate::frontend::jumps::anchor(ui, crate::frontend::jumps::Jump::AccountSync);
        contextual_panel(ui).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            account_card_heading(ui, Icon::Refresh, tr!(list_synchronization));
            ui.label(
                RichText::new(tr!(anime_and_manga_are_synchronized_together))
                    .small()
                    .color(MUTED()),
            );
            ui.add_space(8.0);
            let status = if self.account_busy {
                tr!(sync_in_progress)
            } else if self.account_error.is_some() {
                tr!(sync_needs_attention)
            } else if self.sync_requested.is_some() || self.sync_due.is_some() {
                tr!(sync_queued)
            } else if self.pending() > 0 {
                tr!(local_edits_pending)
            } else if self.library.last_synced.is_some() {
                tr!(no_pending_edits)
            } else {
                tr!(not_synced_yet)
            };
            let last_pull = self
                .library
                .last_synced
                .map(relative_time)
                .unwrap_or_else(|| tr!(never).into());
            egui::Frame::new()
                .fill(ui.visuals().extreme_bg_color)
                .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                .corner_radius(8.0)
                .inner_margin(12.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let color = if self.account_error.is_some() {
                        GOLD()
                    } else {
                        ACCENT()
                    };
                    if ui.available_width() < 400.0 {
                        eyebrow(ui, tr!(account_view_status));
                        ui.label(RichText::new(status).strong().color(color));
                        eyebrow(ui, tr!(last_successful_pull));
                        ui.label(RichText::new(&last_pull).strong());
                        eyebrow(ui, tr!(pending));
                        ui.label(RichText::new(tr!(count_edits; count = self.pending())).strong());
                    } else {
                        ui.columns(3, |columns| {
                            eyebrow(&mut columns[0], tr!(account_view_status));
                            columns[0].label(RichText::new(status).strong().color(color));
                            eyebrow(&mut columns[1], tr!(last_successful_pull));
                            columns[1].label(RichText::new(&last_pull).strong());
                            eyebrow(&mut columns[2], tr!(pending));
                            columns[2].label(
                                RichText::new(tr!(count_edits; count = self.pending())).strong(),
                            );
                        });
                    }
                });
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);
            egui::Frame::new()
                .fill(ui.visuals().extreme_bg_color)
                .stroke(egui::Stroke::new(
                    1.0,
                    crate::frontend::theme::alpha(ACCENT(), 110),
                ))
                .corner_radius(8.0)
                .inner_margin(12.0)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    account_card_heading(ui, Icon::Refresh, tr!(automatic_sync));
                    ui.checkbox(
                        &mut self.auto_sync,
                        RichText::new(tr!(sync_edits_automatically)).strong(),
                    );
                    ui.label(
                        RichText::new(tr!(uploads_pending_edits_3_seconds_after_your))
                            .small()
                            .color(MUTED()),
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(tr!(every_7_minutes_30_seconds)).strong());
                        let mut action = self.periodic_action();
                        egui::ComboBox::from_id_salt("periodic-sync-action")
                            .selected_text(periodic_action_label(action))
                            .width(120.0)
                            .show_ui_with_ripple(ui, |ui| {
                                for option in PeriodicAction::ALL {
                                    ui.selectable_value(
                                        &mut action,
                                        option,
                                        periodic_action_label(option),
                                    );
                                }
                            });
                        if action != self.periodic_action() {
                            self.set_periodic_action(action);
                        }
                    });
                    ui.label(
                        RichText::new(tr!(nothing_disables_periodic_work_sync_uploads_pending))
                            .small()
                            .color(MUTED()),
                    );
                });
            ui.add_space(6.0);
            ui.label(
                RichText::new(tr!(use_the_library_sync_menu_for_manual))
                    .small()
                    .color(MUTED()),
            );
            ui.collapsing(tr!(how_list_sync_works), |ui| {
                ui.label(tr!(pull_merges_both_anilist_anime_and_manga));
                ui.label(tr!(account_view_favorites_stay_on_this_device_and_are));
                ui.label(tr!(exclude_from_sync_in_an_entry_s));
                ui.label(tr!(removing_a_title_is_local_only_normal));
            });
        });
    }

    fn account_security_card(&mut self, ui: &mut egui::Ui) -> egui::Rect {
        contextual_panel(ui)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                account_card_heading(ui, Icon::Lock, tr!(sign_in_security));
                ui.add_space(8.0);
                egui::Frame::new()
                    .fill(ui.visuals().extreme_bg_color)
                    .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                    .corner_radius(8.0)
                    .inner_margin(12.0)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        eyebrow(ui, tr!(secure_storage));
                        let (state, detail, color) = if self.account_storage_pending {
                            (tr!(saving), tr!(saving_your_profile_and_sign_in), MUTED())
                        } else if self.account_remembered {
                            (
                                tr!(remembered_on_this_device),
                                tr!(your_token_is_stored_in_this_device),
                                ACCENT(),
                            )
                        } else {
                            (
                                tr!(storage_unavailable),
                                tr!(your_sign_in_is_active_but_could),
                                GOLD(),
                            )
                        };
                        ui.label(RichText::new(state).strong().color(color));
                        ui.label(RichText::new(detail).small().color(MUTED()));
                    });
                ui.add_space(8.0);
                ui.label(
                    RichText::new(tr!(signing_out_keeps_your_local_library_and))
                        .small()
                        .color(MUTED()),
                );
                ui.add_space(4.0);
                if secondary(ui, tr!(sign_out)).clicked() {
                    self.disconnect();
                }
            })
            .response
            .rect
    }

    fn account_signed_out_columns(&mut self, ui: &mut egui::Ui) {
        ui.add_space(12.0);
        let width = ui.available_width();
        if width < 680.0 {
            self.account_connect_card(ui, None);
            ui.add_space(12.0);
            account_benefits_card(ui);
            ui.add_space(12.0);
            account_help_card(ui, false, None);
            return;
        }

        let gap = 12.0;
        let left_width = (width - gap) * 0.6;
        let right_width = width - gap - left_width;
        let origin = ui.cursor().min;
        let mut measure = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("account-signed-out-measure")
                .max_rect(egui::Rect::from_min_size(
                    origin + vec2(left_width + gap, 0.0),
                    vec2(right_width, 0.0),
                ))
                .layout(egui::Layout::top_down(egui::Align::LEFT))
                .sizing_pass()
                .invisible(),
        );
        measure.set_max_width(right_width);
        account_benefits_card(&mut measure);
        measure.add_space(12.0);
        account_help_card(&mut measure, false, None);
        let right_height = measure.min_rect().height() + ui.spacing().item_spacing.y;

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let connect = ui.allocate_ui_with_layout(
                vec2(left_width, 0.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ui.set_max_width(left_width);
                    self.account_connect_card(ui, Some(right_height));
                },
            );
            ui.allocate_ui_with_layout(
                vec2(right_width, 0.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ui.set_max_width(right_width);
                    let benefits_height = account_benefits_card(ui).height();
                    ui.add_space(12.0);
                    let help_height = (connect.response.rect.height()
                        - benefits_height
                        - 12.0
                        - ui.spacing().item_spacing.y)
                        .max(0.0);
                    account_help_card(ui, false, Some(help_height));
                },
            );
        });
    }

    fn account_connect_card(&mut self, ui: &mut egui::Ui, min_height: Option<f32>) {
        let frame = contextual_panel(ui);
        let inner_height =
            min_height.map(|height| (height - frame.total_margin().sum().y).max(0.0));
        frame.show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some(height) = inner_height { ui.set_min_height(height); }
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                account_card_heading(ui, Icon::Account, tr!(connect_to_anilist));
                ui.label(RichText::new(tr!(connect_your_anime_and_manga_lists_without)).color(MUTED()));
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);
                account_step_heading(ui, "1", tr!(authorize_in_your_browser));
                ui.label(RichText::new(tr!(allow_zanui_access_on_anilist)).small().color(MUTED()));
                let authorize = primary(ui, tr!(authorize_in_browser));
                if authorize.clicked() {
                    self.client_id = ANILIST_CLIENT_ID.into();
                    ui.ctx().open_url(egui::OpenUrl::new_tab(format!("https://anilist.co/api/v2/oauth/authorize?client_id={ANILIST_CLIENT_ID}&response_type=token")));
                }
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);
                account_step_heading(ui, "2", tr!(paste_your_access_token_or_redirect_url));
                ui.add_sized([ui.available_width(), 38.0], egui::TextEdit::singleline(self.token.as_mut_string()).align(egui::Align2::LEFT_CENTER).password(!self.show_token).hint_text(tr!(paste_token_or_authorization_url)));
                ui.checkbox(&mut self.show_token, tr!(show_token));
                ui.add_space(6.0);
                if ui.add_enabled_ui(self.ready && !self.account_busy, |ui| primary(ui, tr!(connect_to_anilist))).inner.clicked() {
                    self.connect(ui.ctx());
                }
                ui.collapsing(tr!(token_storage_privacy), |ui| {
                    ui.label(RichText::new(tr!(no_password_is_sent_to_zanui_your)).small().color(ACCENT()));
                    ui.label(RichText::new(tr!(only_profile_metadata_is_saved_in_account)).small().color(MUTED()));
                });
                if self.account_storage_error.is_some()
                    && secondary(ui, tr!(forget_saved_sign_in)).clicked()
                {
                    self.disconnect();
                }
            });
    }
}

fn account_columns(
    ui: &mut egui::Ui,
    workspace: &mut Workspace,
    left: impl FnOnce(&mut Workspace, &mut egui::Ui),
    right: impl FnOnce(&mut Workspace, &mut egui::Ui, Option<f32>),
) {
    let width = ui.available_width();
    if width >= 680.0 {
        let gap = 12.0;
        let left_width = (width - gap) * 0.65;
        let right_width = width - gap - left_width;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let left_column = ui.allocate_ui_with_layout(
                vec2(left_width, 0.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ui.set_max_width(left_width);
                    left(workspace, ui);
                },
            );
            ui.allocate_ui_with_layout(
                vec2(right_width, 0.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ui.set_max_width(right_width);
                    right(workspace, ui, Some(left_column.response.rect.height()));
                },
            );
        });
    } else {
        left(workspace, ui);
        ui.add_space(12.0);
        right(workspace, ui, None);
    }
}

fn account_benefits_card(ui: &mut egui::Ui) -> egui::Rect {
    contextual_panel(ui)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            account_card_heading(ui, Icon::Library, tr!(your_list_together));
            ui.label(
                RichText::new(tr!(a_connected_library_that_stays_yours))
                    .small()
                    .color(MUTED()),
            );
            for (symbol, title, detail) in [
                (
                    Icon::Library,
                    tr!(anime_and_manga),
                    tr!(bring_both_anilist_lists_together_in_one),
                ),
                (
                    Icon::Refresh,
                    tr!(local_edits_preserved),
                    tr!(pending_edits_are_preserved_on_pull_and),
                ),
                (
                    Icon::Home,
                    tr!(account_view_local_first),
                    tr!(your_library_remains_on_this_device_when),
                ),
            ] {
                ui.add_space(10.0);
                ui.horizontal_top(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), egui::Sense::hover());
                    icon(ui.painter(), rect, symbol, ACCENT());
                    ui.vertical(|ui| {
                        ui.label(RichText::new(title).strong());
                        ui.label(RichText::new(detail).small().color(MUTED()));
                    });
                });
            }
            ui.add_space(10.0);
            ui.separator();
            ui.horizontal_top(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), egui::Sense::hover());
                icon(ui.painter(), rect, Icon::Lock, ACCENT());
                ui.label(
                    RichText::new(tr!(account_view_your_token_is_stored_in_your_system))
                        .small()
                        .color(MUTED()),
                );
            });
        })
        .response
        .rect
}

fn account_help_card(ui: &mut egui::Ui, connected: bool, min_height: Option<f32>) {
    let frame = contextual_panel(ui);
    let inner_height = min_height.map(|height| (height - frame.total_margin().sum().y).max(0.0));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        if let Some(height) = inner_height {
            ui.set_min_height(height);
        }
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        if connected {
            account_card_heading(ui, Icon::Info, tr!(how_sync_works));
            ui.label(
                RichText::new(tr!(sync_uploads_pending_edits_then_pulls_your))
                    .small()
                    .color(MUTED()),
            );
            ui.label(
                RichText::new(tr!(expand_how_list_sync_works_for_details))
                    .small()
                    .color(MUTED()),
            );
        } else {
            account_card_heading(ui, Icon::Info, tr!(how_sign_in_works));
            ui.label(
                RichText::new(tr!(authorize_zanui_on_anilist_then_paste_the))
                    .small()
                    .color(MUTED()),
            );
            ui.label(
                RichText::new(tr!(if_secure_storage_is_unavailable_sign_in))
                    .small()
                    .color(MUTED()),
            );
        }
    });
}

fn account_step_heading(ui: &mut egui::Ui, number: &str, title: &str) {
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(24.0, 24.0), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 12.0, ACCENT());
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            number,
            egui::FontId::proportional(13.0),
            ui.visuals().panel_fill,
        );
        ui.label(RichText::new(title).strong());
    });
}

fn account_card_heading(ui: &mut egui::Ui, symbol: Icon, title: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(20.0, 20.0), egui::Sense::hover());
        icon(ui.painter(), rect, symbol, ACCENT());
        ui.heading(title);
    });
}

fn relative_time(timestamp: u64) -> String {
    let age = now().saturating_sub(timestamp);
    if age < 60 {
        tr!(just_now).into()
    } else if age < 3600 {
        tr!(count_minutes_ago; count = age / 60)
    } else if age < 86400 {
        tr!(count_hours_ago; count = age / 3600)
    } else {
        tr!(count_days_ago; count = age / 86400)
    }
}

fn periodic_action_label(action: PeriodicAction) -> &'static str {
    match action {
        PeriodicAction::Nothing => tr!(nothing),
        PeriodicAction::Sync => tr!(sync),
        PeriodicAction::Pull => tr!(pull),
    }
}
