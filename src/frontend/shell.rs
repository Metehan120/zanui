use super::i18n::tr;
use super::theme::{ACCENT, BACKGROUND, MUTED};
use super::widgets;
use super::widgets::{Icon, action, secondary};
use super::{View, Zanui, collection, markdown, navigation};
use eframe::egui::{self, FontId, RichText, Stroke, vec2};
use std::sync::Arc;

fn glass_content(view: View, glass: bool) -> bool {
    view == View::Detail || glass
}

fn backdrop_accent_tint(enabled: bool, glass_home: bool, spotlight_background: bool) -> bool {
    enabled && !(glass_home && spotlight_background)
}

fn home_glass_wash(rect: egui::Rect, opacity: u8, accent_tint: bool) -> egui::Mesh {
    let background = BACKGROUND();
    let mut mesh = egui::Mesh::default();
    for (position, color) in [
        (rect.left_top(), background),
        (
            rect.right_top(),
            if accent_tint {
                background.lerp_to_gamma(ACCENT(), 0.09)
            } else {
                background
            },
        ),
        (
            rect.right_bottom(),
            background.lerp_to_gamma(super::theme::SURFACE(), 0.45),
        ),
        (rect.left_bottom(), background),
    ] {
        mesh.colored_vertex(position, super::theme::alpha(color, opacity));
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    mesh
}

#[cfg(test)]
mod glass_tests {
    use super::*;

    #[test]
    fn home_glass_wash_uses_the_backdrop_palette_and_preserves_opacity() {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0));
        let mesh = home_glass_wash(rect, 250, true);
        assert_eq!(
            mesh.vertices[0].color,
            crate::frontend::theme::alpha(BACKGROUND(), 250)
        );
        assert_eq!(
            mesh.vertices[1].color,
            crate::frontend::theme::alpha(BACKGROUND().lerp_to_gamma(ACCENT(), 0.09), 250)
        );
        assert_eq!(mesh.indices, [0, 1, 2, 0, 2, 3]);
        let untinted = home_glass_wash(rect, 250, false);
        assert_eq!(untinted.vertices[1].color, untinted.vertices[0].color);
    }

    #[test]
    fn spotlight_background_disables_tint_only_on_glass_home() {
        assert!(!backdrop_accent_tint(true, true, true));
        assert!(backdrop_accent_tint(true, true, false));
        assert!(backdrop_accent_tint(true, false, true));
        assert!(!backdrop_accent_tint(false, true, false));
    }

    #[test]
    fn preference_covers_non_home_pages_without_changing_home_or_detail() {
        for view in [
            View::Discover,
            View::Search,
            View::Library,
            View::Characters,
            View::Studios,
            View::Statistics,
            View::Account,
            View::Settings,
        ] {
            assert!(!glass_content(view, false));
            assert!(glass_content(view, true));
        }
        assert!(!glass_content(View::Home, false));
        assert!(glass_content(View::Home, true));
        assert!(glass_content(View::Detail, false));
    }
}

impl Zanui {
    pub(super) fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        self.workspace.apply_motion(ctx);
        self.prepare_standalone_artwork(ctx);
        ctx.data_mut(|data| {
            data.insert_temp(
                egui::Id::unique("zanui-default-add-mode"),
                self.workspace.default_add_mode,
            )
        });
        if self.workspace.startup_loading() || self.workspace.needs_welcome() {
            self.welcome(ui);
            self.finish_draw(ctx);
            return;
        }
        super::card_menu::prepare(
            ctx,
            &self.workspace.library,
            self.workspace.library_revision(),
            self.workspace.ready && !self.refreshing_cache,
        );
        self.preview
            .set_editor_open(ctx, self.workspace.collection.is_editing());
        self.shortcuts(ctx);
        self.refresh_visible(ctx);
        if self.view == View::Characters && !self.refreshing_cache {
            self.characters.refresh_if_due(ctx);
        }
        if self.view == View::Studios && !self.refreshing_cache {
            self.studios.refresh_if_due(ctx);
        }
        self.update_spotlight_slideshow(ctx);
        if self.view == View::Home {
            self.refresh_spotlight(ctx, false);
        }
        if !self.refreshing_cache {
            self.workspace.refresh_watching_metadata(ctx);
        }
        let glass_home = self.view == View::Home && self.workspace.glass_home_page;
        let accent_tint = backdrop_accent_tint(
            self.workspace.show_glass_background_accent_tint,
            glass_home,
            self.workspace.use_spotlight_banner_for_home_background,
        );
        widgets::paint_backdrop(ctx, accent_tint);
        self.sidebar(ui);
        if glass_home {
            if self.workspace.use_spotlight_banner_for_home_background
                && let Some(artwork) = self.spotlight_background()
            {
                self.images.request_ambient(ctx, &artwork);
                self.images.paint_ambient(
                    ui,
                    &artwork,
                    ui.available_rect_before_wrap(),
                    false,
                    255,
                );
            }
            let opacity = if ui.visuals().dark_mode { 250 } else { 235 };
            ui.painter().add(home_glass_wash(
                ui.available_rect_before_wrap(),
                opacity,
                accent_tint,
            ));
        } else if self.view == View::Detail {
            ui.painter()
                .rect_filled(ui.available_rect_before_wrap(), 0, BACKGROUND());
        }
        self.topbar(ui);
        let padding = if ctx.content_rect().width() < 1100.0 {
            20
        } else {
            32
        };
        if !egui::Popup::is_id_open(ctx, egui::Id::unique("sidebar-notification-history")) {
            let origin =
                ui.available_rect_before_wrap().left_top() + vec2(f32::from(padding), 12.0);
            self.workspace.show_notification_popup(ctx, origin);
        }
        let navigation_key = self.navigation_key();
        let page_opacity = widgets::page_opacity(ctx, self.page_transition_key());
        let glass_content = glass_content(self.view, self.workspace.glass_home_page);
        let page_fill = if glass_content {
            egui::Color32::TRANSPARENT
        } else {
            BACKGROUND()
        };
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(page_fill)
                    .inner_margin(egui::Margin::symmetric(padding, 0)),
            )
            .show(ui, |ui| {
                let hover_id = ui.make_persistent_id(("page-scrollbar-hover", &navigation_key));
                let previous_scroll_style = ui.spacing().scroll;
                ui.spacing_mut().scroll = widgets::proximity_style(ui, hover_id, false);
                let scroll = egui::ScrollArea::vertical()
                    .id_salt(("page", &navigation_key))
                    .scroll_source(widgets::background_scroll_source(ui.ctx()))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.multiply_opacity(page_opacity);
                        if glass_content {
                            widgets::match_background(ui);
                        }
                        ui.set_min_width(ui.available_width());
                        ui.add_space(if self.view == View::Detail { 8.0 } else { 24.0 });
                        match self.view {
                            View::Home => self.home(ui),
                            View::Discover => self.discover_page(ui),
                            View::Search => self.search_page(ui),
                            View::Detail => self.detail_page(ui),

                            View::ManualLibrary => {
                                let action = self.manual_library.show(
                                    ui,
                                    &mut self.images,
                                    self.runtime.handle(),
                                );
                                match action {
                                    collection::ManualAction::None => {}
                                    collection::ManualAction::Open(id) => {
                                        self.open_manual_entry(Some(id))
                                    }
                                    collection::ManualAction::Back => self.open_manual_entry(None),
                                    collection::ManualAction::Read(page) => {
                                        self.manual_reader.open(&page)
                                    }
                                }
                            }
                            View::Library => {
                                if self.workspace.library_feedback(ui) {
                                    self.workspace.library_sync_feedback(ui);
                                    let action = self.workspace.collection.show(
                                        ui,
                                        &mut self.workspace.library,
                                        &mut self.images,
                                    );
                                    if self.workspace.collection.is_up_next() {
                                        self.tonight(ui);
                                    }
                                    if action.changed {
                                        self.workspace.changed();
                                    } else if action.local_changed {
                                        self.workspace.persist();
                                    }
                                    if let Some(page) = action.open {
                                        self.open(ui.ctx(), Arc::new(page));
                                    }
                                }
                            }
                            View::Characters | View::Studios => {
                                ui.add_enabled_ui(!self.refreshing_cache, |ui| {
                                    let view = self.view;
                                    let previous = self.location();
                                    let old_route = self.browser_route(view);
                                    let anime = if view == View::Characters {
                                        self.characters.show(
                                            ui,
                                            &mut self.images,
                                            &mut self.workspace.favorite_characters,
                                        )
                                    } else {
                                        self.studios.show(
                                            ui,
                                            &mut self.images,
                                            &mut self.workspace.favorite_studios,
                                        )
                                    };
                                    if old_route != self.browser_route(view) {
                                        self.remember_location(previous);
                                    }
                                    if let Some(page) = anime {
                                        self.open(ui.ctx(), Arc::new(page));
                                    }
                                });
                            }
                            View::Statistics => {
                                if self.workspace.library_feedback(ui) {
                                    collection::statistics(ui, &self.workspace.library);
                                }
                            }
                            View::Account => self.workspace.account(ui, &mut self.images),
                            View::Settings => {
                                let was_enabled = self.workspace.enable_hentai;
                                let refresh_status = self.cache_refresh_status(ui.ctx());
                                let clear_cache =
                                    self.workspace.settings(ui, refresh_status.as_deref());
                                if was_enabled && !self.workspace.enable_hentai {
                                    self.disable_adult_content(ui.ctx());
                                }
                                if let Some(scope) = clear_cache {
                                    self.clear_cache(ui.ctx(), scope);
                                }
                            }
                        }
                        ui.add_space(32.0);
                        widgets::divider(ui);
                        ui.add_space(14.0);
                        widgets::quiet_label(ui, tr!(made_for_the_next_great_story_data));
                        ui.add_space(24.0);
                    });
                // Drop a request if its section disappeared before this frame.
                super::jumps::clear(ctx);
                ui.spacing_mut().scroll = previous_scroll_style;
                widgets::remember_scrollbar(ui, hover_id, false, &scroll);
                if !glass_content {
                    widgets::vertical_fades(ui, &scroll);
                }
            });
        self.handle_card_command(ctx);
        if let Some(target) = markdown::take_navigation(ctx) {
            self.follow_markdown_link(ctx, target);
        }

        self.draw_overlays(ctx);
        if self.view == View::ManualLibrary
            && let Some(id) = self.manual_library.overlays(ctx)
        {
            self.open_manual_entry(Some(id));
        }
        self.finish_draw(ctx);
    }

    fn handle_card_command(&mut self, ctx: &egui::Context) {
        if let Some(command) = super::card_menu::take(ctx)
            && self.workspace.ready
            && !self.refreshing_cache
            && super::card_menu::valid_id(command.page.id)
        {
            use super::card_menu::Action;
            let id = command.page.id as u32;
            match command.action {
                Action::Add { without_sync } => {
                    self.workspace.add_direct(&command.page, without_sync)
                }
                Action::Preview => {
                    super::preview::queue(ctx, super::preview::Target::Anime(command.page))
                }
                Action::Details => self.open_full(ctx, command.page),
                Action::ReadLocal => {
                    self.preview.close(ctx);
                    self.reader.open(&command.page);
                }
                Action::Characters => {
                    super::card_menu::queue_characters(ctx, command.page);
                }
                Action::AniList => ctx.open_url(egui::OpenUrl::new_tab(super::data::anilist_url(
                    &command.page,
                ))),
                Action::CopyAniListLink => super::card_menu::copy_anilist_link(ctx, &command.page),
                Action::Edit => {
                    if self.workspace.library.entry(id).is_some() {
                        if let Some(anchor) = command.anchor {
                            self.workspace.collection.edit_at(id, anchor);
                        } else {
                            self.preview.close(ctx);
                            self.workspace.collection.edit(id);
                        }
                    }
                }
                Action::Remove => self.workspace.remove_local(id),
                Action::Favorite(value) => {
                    if let Some(entry) = self.workspace.library.entry_mut(id)
                        && entry.favorite != value
                    {
                        entry.favorite = value;
                        self.workspace.changed();
                    }
                }
                Action::ExcludeSync(value) => {
                    if let Some(entry) = self.workspace.library.entry_mut(id)
                        && entry.sync_disabled != value
                    {
                        entry.set_sync_disabled(value);
                        self.workspace.changed();
                    }
                }
            }
        }
    }

    fn draw_overlays(&mut self, ctx: &egui::Context) {
        self.show_detail_artwork(ctx);
        self.show_standalone_artwork(ctx);
        let editor_over_preview = self.preview.is_open();
        if !editor_over_preview {
            self.draw_collection_editor(ctx);
        }
        if let Some(target) = super::preview::take_request(ctx)
            && !self.refreshing_cache
            && !self.workspace.collection.is_editing()
        {
            self.preview.open(ctx, target);
        }
        self.preview
            .set_editor_open(ctx, self.workspace.collection.is_editing());
        let workspace = &mut self.workspace;

        match self.preview.show_with_tools(
            ctx,
            &mut self.images,
            &mut workspace.favorite_characters,
            workspace.glass_home_page,
            !self.saving_detail_artwork,
            &mut super::card_menu::library_actions,
        ) {
            Some(super::preview::Outcome::SaveArtwork(image)) => {
                self.save_artwork_image(ctx, image);
            }
            Some(super::preview::Outcome::FullPage(target)) => match target {
                super::preview::Target::Anime(page) => self.open_full(ctx, page),
                super::preview::Target::Staff { .. } => {}
                super::preview::Target::Cast {
                    media_id, title, ..
                } => {
                    self.remember_location(self.location());
                    self.characters.cast(ctx, media_id, &title);
                    self.view = View::Characters;
                }
                super::preview::Target::Character(character) => {
                    self.remember_location(self.location());
                    self.characters.open_full(ctx, (*character).clone());
                    self.view = View::Characters;
                }
            },
            None => {}
        }

        self.dispatch_preview_studio_request(ctx);

        // Render once, after the preview, so the same editor owns the top modal.
        if self.preview.is_open() && self.workspace.collection.is_editing() {
            self.workspace.collection.dismiss_on_outside_press(ctx);
            ctx.move_to_top(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("collection-editor"),
            ));
        }
        if editor_over_preview {
            self.draw_collection_editor(ctx);
        }
        if self.manual_reader.is_open() {
            self.manual_reader.show(ctx);
        } else {
            self.reader.show(ctx);
        }
        if let Some((id, finished_chapter)) = self.reader.take_reading_activity()
            && self.workspace.record_local_reading(id, finished_chapter)
        {
            ctx.request_repaint();
        }
        self.draw_quick_switcher(ctx);
    }

    fn finish_draw(&mut self, ctx: &egui::Context) {
        self.workspace.persist_settings_if_changed();
        self.show_timeout_notice(ctx);
        self.images.finish_frame(ctx);
    }

    fn show_timeout_notice(&mut self, ctx: &egui::Context) {
        self.timeout_notice.show(ctx);
        if let Some((title, detail)) = self.timeout_notice.take_error_notice() {
            self.workspace.notify_error(title, detail);
        }
    }

    pub(super) fn dispatch_preview_studio_request(&mut self, ctx: &egui::Context) {
        if let Some(studio) = super::preview::take_studio_request(ctx)
            && self.workspace.ready
            && !self.refreshing_cache
            && !self.workspace.collection.is_editing()
        {
            self.preview.close(ctx);
            if self.view == View::Studios {
                self.remember_location(self.location());
            } else {
                self.visit(View::Studios);
            }
            self.studios.open_studio(
                ctx,
                zanui::backend::studios::Studio {
                    id: studio.id,
                    name: studio.name,
                    is_animation_studio: studio.is_animation_studio,
                    ..Default::default()
                },
            );
        }
    }

    fn draw_collection_editor(&mut self, ctx: &egui::Context) {
        let edited = if self.preview.is_open() || self.view == View::Detail {
            self.workspace
                .collection
                .glass_editor(ctx, &mut self.workspace.library)
        } else {
            self.workspace
                .collection
                .editor(ctx, &mut self.workspace.library)
        };
        if edited {
            self.workspace.changed();
        }
        if let Some(id) = self.workspace.collection.take_removal() {
            self.workspace.remove_local(id);
        }
    }

    pub(super) fn sidebar(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        let width = if ctx.content_rect().width() < 1100.0 {
            176.0
        } else {
            208.0
        };
        egui::Panel::left("navigation")
            .show_separator_line(false)
            .exact_size(width)
            .resizable(false)
            .frame(
                widgets::glass_panel()
                    .fill(super::theme::SIDEBAR())
                    .stroke(Stroke::NONE)
                    .corner_radius(0)
                    .shadow(egui::epaint::Shadow::NONE)
                    .inner_margin(16),
            )
            .show(ui, |ui| {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::hover());
                    ui.painter().rect_filled(rect, 9, super::theme::LOGO());
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "Z",
                        FontId::proportional(22.0),
                        super::theme::on_color(super::theme::LOGO()),
                    );
                    ui.vertical(|ui| {
                        ui.label(RichText::new("ZANUI").size(20.0).strong());
                        widgets::quiet_label(ui, tr!(a_little_more_anime));
                    });
                });
                ui.add_space(24.0);
                egui::ScrollArea::vertical()
                    .id_salt("sidebar-links")
                    .scroll_source(widgets::background_scroll_source(ui.ctx()))
                    .auto_shrink([false, false])
                    .max_height((ui.available_height() - 140.0).max(0.0))
                    .show(ui, |ui| {
                        for (section, items) in [
                            (
                                tr!(explore),
                                &[
                                    (View::Home, Icon::Home, tr!(home)),
                                    (View::Discover, Icon::Discover, tr!(discover)),
                                    (View::Search, Icon::Search, tr!(search)),
                                    (View::Characters, Icon::Characters, tr!(characters)),
                                    (View::Studios, Icon::Library, tr!(studios)),
                                ][..],
                            ),
                            (
                                tr!(your_collection),
                                &[
                                    (View::Library, Icon::Library, tr!(my_library)),
                                    (View::ManualLibrary, Icon::Library, tr!(manual_library)),
                                    (View::Statistics, Icon::Statistics, tr!(statistics)),
                                ][..],
                            ),
                        ] {
                            widgets::quiet_label(ui, section);
                            ui.add_space(6.0);
                            for &(view, symbol, label) in items {
                                let active = self.view == view
                                    || (self.view == View::Detail
                                        && self.navigation_origin() == view);
                                if widgets::navigation(ui, symbol, label, active).clicked() {
                                    self.navigate(ctx, view);
                                }
                                ui.add_space(2.0);
                            }
                            ui.add_space(16.0);
                        }
                    });
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    widgets::quiet_label(ui, tr!(data_artwork_by_anilist));
                    ui.add_space(8.0);
                    ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                        if widgets::navigation(
                            ui,
                            Icon::Settings,
                            tr!(settings),
                            self.view == View::Settings,
                        )
                        .clicked()
                        {
                            self.navigate(ctx, View::Settings);
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            let account_width =
                                (ui.available_width() - 38.0 - ui.spacing().item_spacing.x)
                                    .max(0.0);
                            if self.sidebar_profile(ui, account_width).clicked() {
                                self.navigate(ctx, View::Account);
                            }
                            let unread = self.workspace.notification_unread_count();
                            let (_, rect) = ui.allocate_space(vec2(38.0, 38.0));
                            let bell = ui.interact(
                                rect,
                                egui::Id::unique("sidebar-notifications"),
                                egui::Sense::click(),
                            );
                            if bell.hovered() || bell.has_focus() {
                                ui.painter().rect_filled(
                                    rect,
                                    8,
                                    super::theme::alpha(ACCENT(), 22),
                                );
                            }

                            widgets::icon(
                                ui.painter(),
                                rect.shrink(10.0),
                                Icon::Bell,
                                super::TEXT(),
                            );
                            let label = if unread == 0 {
                                tr!(notifications).to_owned()
                            } else {
                                tr!(notifications_unread_unread; unread = unread)
                            };
                            bell.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::Button, true, &label)
                            });
                            if unread > 0 {
                                ui.painter().circle_filled(
                                    bell.rect.right_top() + vec2(-6.0, 6.0),
                                    3.0,
                                    ACCENT(),
                                );
                            }
                            let bell = bell.on_hover_text(label);
                            let mut open_settings = false;
                            egui::Popup::menu(&bell)
                                .id(egui::Id::unique("sidebar-notification-history"))
                                .width((ctx.content_rect().width() - 32.0).clamp(1.0, 360.0))
                                .show(|ui| open_settings = self.workspace.show_notifications(ui));
                            if open_settings {
                                self.workspace.open_notification_settings();
                                self.navigate(ctx, View::Settings);
                            }
                        });
                    });
                    ui.add_space(10.0);
                    widgets::divider(ui);
                });
            });
    }

    fn sidebar_profile(&mut self, ui: &mut egui::Ui, width: f32) -> egui::Response {
        let profile = self.workspace.account_profile();
        let label = profile
            .as_ref()
            .map_or(tr!(account_sync), |(name, _)| name.as_str());
        let (_, rect) = ui.allocate_space(vec2(width, 38.0));
        let response = ui.interact(
            rect,
            egui::Id::unique("sidebar-account"),
            egui::Sense::click(),
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                true,
                tr!(account_sync_label; label = label),
            )
        });
        if response.hovered() || response.has_focus() || self.view == View::Account {
            ui.painter()
                .rect_filled(rect, 8, super::theme::alpha(ACCENT(), 22));
        }

        let avatar_rect = egui::Rect::from_min_size(rect.min + vec2(6.0, 7.0), vec2(24.0, 24.0));
        if let Some((_, Some(url))) = &profile {
            let mut avatar_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("sidebar-profile-avatar")
                    .max_rect(avatar_rect),
            );
            self.images.paint_with_radius(
                &mut avatar_ui,
                &zanui::backend::cache::ImageType::ImageUrl(url.clone()),
                avatar_rect.size(),
                label,
                12,
            );
        } else if profile.is_some() {
            ui.painter().circle_filled(
                avatar_rect.center(),
                12.0,
                super::theme::alpha(ACCENT(), 32),
            );
            ui.painter().text(
                avatar_rect.center(),
                egui::Align2::CENTER_CENTER,
                label
                    .chars()
                    .next()
                    .unwrap_or('?')
                    .to_uppercase()
                    .to_string(),
                FontId::proportional(14.0),
                ACCENT(),
            );
        } else {
            widgets::icon(
                ui.painter(),
                avatar_rect.shrink(3.0),
                Icon::Account,
                MUTED(),
            );
        }
        let text_rect =
            egui::Rect::from_min_max(rect.min + vec2(36.0, 0.0), rect.max - vec2(4.0, 0.0));
        let mut job = egui::text::LayoutJob::simple(
            label.to_owned(),
            FontId::proportional(12.0),
            super::TEXT(),
            text_rect.width().max(0.0),
        );
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(
            egui::pos2(
                text_rect.left(),
                text_rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            super::TEXT(),
        );
        response
            .on_hover_text(tr!(label_account_sync; label = label))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
    }

    fn topbar_media_selector(&mut self, ui: &mut egui::Ui) {
        use super::data::{self, BrowseMedia};
        ui.add_enabled_ui(!self.refreshing_cache, |ui| match self.view {
            View::Home => {
                let mut media = self.home_media();
                if data::media_selector(ui, &mut media) {
                    self.set_home_media(ui.ctx(), media);
                }
            }
            View::Discover => {
                let mut media = self.discover_filters.media;
                if data::media_selector(ui, &mut media) {
                    self.discover_filters.set_media(media);
                    if media == BrowseMedia::Manga {
                        self.season = None;
                    }
                    self.discover(ui.ctx());
                }
            }
            View::Search => {
                let mut media = self.search_filters.media;
                if data::media_selector(ui, &mut media) {
                    self.search_filters.set_media(media);
                    self.search(ui.ctx());
                }
            }
            View::Library
                if !self.workspace.collection.is_up_next()
                    && !self.workspace.collection.is_my_lists() =>
            {
                self.workspace.collection.media_selector(ui)
            }
            _ => {}
        });
    }

    pub(super) fn topbar_search_media(&self) -> super::data::BrowseMedia {
        match self.view {
            View::Home => self.home_media(),
            View::Discover => self.discover_filters.media,
            View::Library
                if !self.workspace.collection.is_up_next()
                    && !self.workspace.collection.is_my_lists() =>
            {
                self.workspace
                    .collection
                    .media_kind()
                    .map(super::data::BrowseMedia::from)
                    .unwrap_or(self.search_filters.media)
            }
            _ => self.search_filters.media,
        }
    }

    pub(super) fn submit_title_search(
        &mut self,
        ctx: &egui::Context,
        media: super::data::BrowseMedia,
    ) {
        self.search_filters.set_media(media);
        self.search(ctx);
    }

    pub(super) fn topbar(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        let compact = ctx.content_rect().width() < 1100.0;
        let glass_home = self.view == View::Home && self.workspace.glass_home_page;
        let glass_content = glass_content(self.view, self.workspace.glass_home_page);
        let topbar_fill = if glass_content {
            egui::Color32::TRANSPARENT
        } else {
            super::theme::SIDEBAR()
        };
        let topbar = egui::Panel::top("topbar")
            .show_separator_line(false)
            .exact_size(72.0)
            .frame(
                widgets::glass_panel()
                    .fill(topbar_fill)
                    .stroke(Stroke::NONE)
                    .corner_radius(0)
                    .shadow(egui::epaint::Shadow::NONE)
                    .inner_margin(egui::Margin::symmetric(if compact { 20 } else { 32 }, 16)),
            )
            .show(ui, |ui| {
                ui.style_mut().interaction.selectable_labels = false;
                if glass_content { widgets::match_background(ui); }
                ui.horizontal_centered(|ui| {
                    if ui
                        .add_enabled_ui(!self.history.is_empty(), |ui| {
                            action(ui, Icon::Left, if compact { "" } else { tr!(go_back) }, false)
                        })
                        .inner
                        .on_hover_text(tr!(shell_go_back; self.workspace.shortcuts.label(zanui::backend::shortcuts::Action::Back)))
                        .clicked()
                    {
                        self.go_back(ctx);
                    }
                    if ui
                        .add_enabled_ui(!self.forward_history.is_empty(), |ui| {
                            action(ui, Icon::Right, if compact { "" } else { tr!(go_forward) }, false)
                        })
                        .inner
                        .on_hover_text(tr!(shell_go_forward; self.workspace.shortcuts.label(zanui::backend::shortcuts::Action::Forward)))
                        .clicked()
                    {
                        self.go_forward(ctx);
                    }
                    if self.view == View::Detail {
                        let refreshing = self.detail.as_ref().is_some_and(|detail| detail.loading);
                        let can_refresh = !self.refreshing_cache && self.detail.as_ref().is_some_and(|detail| {
                            !detail.loading && u32::try_from(detail.page.id).is_ok_and(|id| id > 0)
                        });
                        if ui.add_enabled_ui(can_refresh, |ui| {
                            widgets::action_animated(ui, Icon::Refresh, tr!(refresh), false, refreshing)
                        }).inner
                            .on_hover_text(tr!(fetch_fresh_details_poster_and_banner_for))
                            .clicked()
                        {
                            self.refresh_visible_view(ctx);
                        }
                    } else if self.view == View::Account {
                        let refreshing = self.workspace.profile_refresh_busy();
                        if ui.add_enabled_ui(self.workspace.profile_refresh_available(), |ui| {
                            widgets::action_animated(ui, Icon::Refresh, tr!(refresh), false, refreshing)
                        }).inner.on_hover_text(tr!(refresh_your_anilist_profile_and_statistics_without)).clicked() {
                            self.refresh_visible_view(ctx);
                        }
                    } else if matches!(self.view, View::Home | View::Discover | View::Search | View::Characters | View::Studios) {
                        let refreshing = self.area_refresh_loading();
                        let status = self.cache_refresh_status(ctx);
                        let can_refresh = !self.refreshing_cache && !refreshing && self.cache_refresh_remaining().is_zero();
                        let hint = if refreshing {
                            tr!(refreshing_this_view).to_owned()
                        } else {
                            status.unwrap_or_else(|| tr!(fetch_fresh_data_for_this_view_only).into())
                        };
                        if ui.add_enabled_ui(can_refresh, |ui| {
                            widgets::action_animated(ui, Icon::Refresh, tr!(refresh), false, refreshing)
                        }).inner.on_hover_text(hint).clicked() {
                            self.refresh_visible_view(ctx);
                        }
                    }
                    if self.view == View::Library {
                        self.workspace.sync_bar(ui);
                    }
                    let manual_toolbar = self.view == View::ManualLibrary && self.manual_library.detail_id().is_none();
                    let path = self.breadcrumbs();
                    if ui.available_width() > if manual_toolbar { 860.0 } else { 620.0 } {
                        for (position, &(view, target)) in path.iter().enumerate() {
                            if position > 0 {
                                let (rect, _) =
                                    ui.allocate_exact_size(vec2(12.0, 14.0), egui::Sense::hover());
                                widgets::icon(ui.painter(), rect.shrink(2.0), Icon::Right, MUTED());
                            }
                            if position + 1 == path.len() {
                                ui.label(
                                    RichText::new(navigation::label(view)).size(13.0).strong(),
                                );
                            } else if ui
                                .link(
                                    RichText::new(navigation::label(view))
                                        .size(12.0)
                                        .color(ACCENT()),
                                )
                                .on_hover_text(tr!(go_to; navigation::label(view)))
                                .clicked()
                            {
                                self.jump_to_breadcrumb(ctx, view, target);
                            }
                        }
                    } else if !manual_toolbar || ui.available_width() > 490.0 {
                        ui.label(
                            RichText::new(navigation::label(self.view))
                                .size(13.0)
                                .strong(),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let submit = secondary(ui, tr!(search)).clicked();
                        let compact_manual = ui.available_width() < 620.0;
                        let manual_icon_only = ui.available_width() < 345.0;
                        let selector_width = match self.view {
                            View::ManualLibrary if manual_toolbar => if manual_icon_only { 145.0 } else if compact_manual { 232.0 } else { 335.0 },
                            View::Home | View::Discover | View::Search => 136.0,
                            View::Library if !self.workspace.collection.is_up_next() && !self.workspace.collection.is_my_lists() => 220.0,
                            _ => 0.0,
                        };
                        let width = (ui.available_width() - selector_width - 12.0)
                            .clamp(1.0, if compact { 240.0 } else { 340.0 });
                        let media = self.topbar_search_media();
                        let input = ui.add_sized(
                            [width, 36.0],
                            egui::TextEdit::singleline(&mut self.query)
                                .align(egui::Align2::LEFT_CENTER)
                                .id(egui::Id::unique("anime-search"))
                                .hint_text(tr!(shell_search; media.noun()))
                                .margin(vec2(12.0, 9.0))
                                .font(egui::TextStyle::Button),
                        );
                        input
                            .clone()
                            .on_hover_text(tr!(find_by_title; media.noun(), self.workspace.shortcuts.label(zanui::backend::shortcuts::Action::FocusSearch)));
                        if selector_width > 0.0 {
                            ui.allocate_ui_with_layout(
                                vec2(selector_width, 36.0),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    if manual_toolbar {
                                        self.manual_library.toolbar(ui, compact_manual, manual_icon_only);
                                    } else {
                                        self.topbar_media_selector(ui);
                                    }
                                },
                            );
                        }
                        let submit = submit || (input.lost_focus()
                            && ui.input(|input| input.key_pressed(egui::Key::Enter)));
                        let corrected = self.title_suggestion_popup(&input, media, submit);
                        if submit || corrected {
                            self.submit_title_search(ctx, media);
                        }
                    });
                });
            });
        let loading = self.refreshing_cache
            || if self.view == View::Detail {
                self.detail.as_ref().is_some_and(|detail| detail.loading)
            } else {
                self.area_refresh_loading()
                    || (glass_home && self.spotlight.as_ref().is_some_and(|detail| detail.loading))
            };
        if loading {
            let rect = topbar.response.rect;
            widgets::loading_bar(
                ui,
                egui::Rect::from_min_max(
                    egui::pos2(rect.left(), rect.bottom() - 2.0),
                    rect.right_bottom(),
                ),
            );
        }
    }
}
