use crate::frontend::i18n::tr;
use crate::frontend::widgets::menu_button;
use crate::frontend::widgets::{button as feedback_button, ripple_button};
use std::time::{Duration, Instant};

use eframe::egui;
use zanui::backend::local_manga::SourceKind;

use crate::frontend::{
    BACKGROUND, BORDER, MUTED, SURFACE,
    theme::alpha,
    widgets::{eyebrow, glass_panel, panel, slider, toolbar_panel},
};

use super::{Fit, Pick, Reader, SAVE_DELAY, WEB_TEXTURE_PIXELS, WebLayout};

const MAX_WEB_CACHE_PIXELS: u64 = 48 * 1024 * 1024;
const MAX_WEB_TEXTURES: usize = 64;

impl Reader {
    fn page_view(&mut self, ui: &mut egui::Ui) {
        let viewport = ui.available_size().max(egui::vec2(1.0, 1.0));
        ui.set_min_size(viewport);
        self.wheel_zoom(ui, viewport);
        if self.webtoon {
            self.webtoon_view(ui, viewport);
        } else if let Some(texture) = &self.texture {
            let native = texture.resolution_vec2() / ui.ctx().pixels_per_point();
            let displayed = page_size(native, viewport, self.fit, self.zoom);
            let mut shown = None;
            egui::ScrollArea::both()
                .id_salt(("reader-page", self.generation))
                .animated(!reader_key_scroll_held(ui))
                .scroll_source(egui::scroll_area::ScrollSource::ALL)
                .show_viewport(ui, |ui, view| {
                    ui.set_min_width(viewport.x.max(displayed.x));
                    ui.horizontal(|ui| {
                        ui.add_space(((viewport.x - displayed.x) / 2.0).max(0.0));
                        let image = ui.add(egui::Image::new(texture).fit_to_exact_size(displayed));
                        if !ui.is_sizing_pass() && ui.is_rect_visible(image.rect) {
                            shown = Some(image.rect.bottom() <= ui.clip_rect().bottom() + 1.0);
                        }
                    });
                    if self.picker.is_none()
                        && self.confirm_replace.is_none()
                        && self.confirm_remove.is_none()
                    {
                        scroll_reader_with_keys(ui, displayed.y - view.max.y);
                    }
                });
            if let Some(at_bottom) = shown {
                let last_page = self.page_count() == Some(self.page + 1);
                self.note_reading(last_page && at_bottom);
            }
        } else {
            ui.vertical_centered(|ui| {
                ui.add_space((viewport.y * 0.3).min(120.0));
                if self.pending || self.decode.is_some() || self.web_decode.is_some() {
                    ui.spinner();
                    ui.add_space(8.0);
                    ui.strong(tr!(loading_page));
                    if self.online.is_none() {
                        ui.weak(tr!(preparing_your_local_chapter));
                    }
                } else if self.chapter.is_none() {
                    ui.heading(tr!(your_next_chapter_awaits));
                    ui.weak(if self.online.is_some() {
                        tr!(select_a_chapter_to_begin)
                    } else {
                        tr!(select_a_chapter_or_use_local_chapter)
                    });
                } else {
                    ui.heading(tr!(page_unavailable));
                    ui.weak(tr!(try_loading_this_page_again));
                    if feedback_button(ui, tr!(retry_page)).clicked() {
                        self.error = None;
                        self.pending = true;
                    }
                }
            });
        }
    }

    fn wheel_zoom(&mut self, ui: &egui::Ui, viewport: egui::Vec2) {
        if self.chapter.is_none()
            || self.picker.is_some()
            || self.confirm_replace.is_some()
            || self.confirm_remove.is_some()
            || egui::Popup::is_any_open(ui.ctx())
            || ui.ctx().current_pass_index() != 0
            || !ui.rect_contains_pointer(egui::Rect::from_min_size(
                ui.next_widget_position(),
                viewport,
            ))
        {
            return;
        }
        let factor = ui.input(|input| input.zoom_delta());
        if !factor.is_finite() || factor <= 0.0 || factor == 1.0 {
            return;
        }
        let start = if self.fit == Fit::Zoom {
            self.zoom
        } else {
            let pixels = if self.webtoon {
                self.web_sizes.get(&self.page).copied()
            } else {
                self.texture
                    .as_ref()
                    .map(egui::TextureHandle::resolution_vec2)
            };
            let native = pixels.unwrap_or(egui::vec2(800.0, 1200.0)) / ui.ctx().pixels_per_point();
            let size = if self.webtoon {
                web_page_size(native, viewport, self.fit, self.zoom)
            } else {
                page_size(native, viewport, self.fit, self.zoom)
            };
            size.x / native.x
        };
        self.fit = Fit::Zoom;
        self.zoom = (start * factor).clamp(0.1, 4.0);
    }

    fn webtoon_view(&mut self, ui: &mut egui::Ui, viewport: egui::Vec2) {
        let Some(count) = self.page_count() else {
            ui.label(tr!(select_a_chapter_to_begin));
            return;
        };
        let ppp = ui.ctx().pixels_per_point();
        let estimate = egui::vec2(800.0, 1200.0) / ppp;
        let sizes = &self.web_sizes;
        let fit = self.fit;
        let zoom = self.zoom;
        let height = |page: usize| {
            web_page_size(
                sizes
                    .get(&page)
                    .copied()
                    .map(|s| s / ppp)
                    .unwrap_or(estimate),
                viewport,
                fit,
                zoom,
            )
            .y
        };
        let mut area = egui::ScrollArea::both()
            .id_salt(("webtoon", self.generation))
            .animated(!reader_key_scroll_held(ui))
            .scroll_source(egui::scroll_area::ScrollSource::ALL);
        if self.web_jump {
            area = area.vertical_scroll_offset((0..self.page.min(count)).map(&height).sum());
            self.web_jump = false;
        } else if let Some(layout) = self.web_layout.filter(|layout| {
            layout.viewport == viewport
                && layout.pixels_per_point == ppp
                && layout.fit == fit
                && layout.zoom == zoom
        }) {
            if self.web_adjust != 0.0 {
                area = area.vertical_scroll_offset((layout.offset + self.web_adjust).max(0.0));
            }
        }
        self.web_adjust = 0.0;
        let mut best = None;
        let mut visible_pages = Vec::new();
        let mut retry = None;
        let mut view_offset = 0.0;
        let mut shown = false;
        let mut finished = false;
        area.show_viewport(ui, |ui, view| {
            view_offset = view.min.y;
            let mut y = 0.0;
            let mut width = viewport.x;
            for page in 0..count {
                let native = sizes
                    .get(&page)
                    .copied()
                    .map(|s| s / ppp)
                    .unwrap_or(estimate);
                width = width.max(web_page_size(native, viewport, fit, zoom).x);
                let h = height(page);
                let overlap = (view.max.y.min(y + h) - view.min.y.max(y)).max(0.0);
                if overlap > 0.0 {
                    visible_pages.push((page, y));
                    if best.is_none_or(|(_, amount)| overlap > amount) {
                        best = Some((page, overlap));
                    }
                }
                y += h;
            }
            ui.set_min_size(egui::vec2(width, y));
            if self.picker.is_none()
                && self.confirm_replace.is_none()
                && self.confirm_remove.is_none()
            {
                scroll_reader_with_keys(ui, y - view.max.y);
            }
            for (page, y) in visible_pages.iter().copied() {
                let native = sizes
                    .get(&page)
                    .copied()
                    .map(|s| s / ppp)
                    .unwrap_or(estimate);
                let size = web_page_size(native, viewport, fit, zoom);
                let rect = egui::Rect::from_min_size(
                    ui.max_rect().min + egui::vec2(((width - size.x) / 2.0).max(0.0), y),
                    size,
                );
                if let Some((texture, _)) = self.web_cache.get(&page) {
                    ui.put(rect, egui::Image::new(texture).fit_to_exact_size(size));
                    if !ui.is_sizing_pass() && ui.is_rect_visible(rect) {
                        shown = true;
                        finished |= page + 1 == count && y + size.y <= view.max.y + 1.0;
                    }
                } else {
                    let failed = self.web_failed.contains(&page);
                    ui.painter().text(
                        rect.intersect(ui.clip_rect()).center(),
                        egui::Align2::CENTER_CENTER,
                        if failed {
                            format!("Page {} failed to load — click to retry", page + 1)
                        } else {
                            format!("Loading page {}…", page + 1)
                        },
                        egui::TextStyle::Body.resolve(ui.style()),
                        ui.visuals().weak_text_color(),
                    );
                    if failed
                        && ui
                            .interact(
                                rect,
                                ui.scope_id().with(("retry", page)),
                                egui::Sense::click(),
                            )
                            .clicked()
                    {
                        retry = Some(page);
                    }
                }
            }
        });
        if shown {
            self.note_reading(finished);
        }
        if let Some(&(top_page, top_y)) = visible_pages.first() {
            self.web_layout = Some(WebLayout {
                viewport,
                pixels_per_point: ppp,
                fit,
                zoom,
                top_page,
                top_inset: (view_offset - top_y).max(0.0),
                offset: view_offset,
            });
        }
        if let Some(page) = retry {
            self.web_failed.remove(&page);
            self.error = None;
        }
        let mut wanted = None;
        if let Some((page, _)) = best {
            if self.work.is_none() && self.page != page {
                self.page = page;
                self.progress_at = Some(Instant::now() + SAVE_DELAY);
            }
            self.page_name = self
                .web_cache
                .get(&page)
                .map(|(_, name)| name.clone())
                .unwrap_or_default();
            let visible = visible_pages[0].0..=visible_pages[visible_pages.len() - 1].0;
            let planned = web_cache_plan(visible.clone(), page, count, |index| {
                if let Some((texture, _)) = self.web_cache.get(&index) {
                    let [w, h] = texture.resolution();
                    (w * h) as u64
                } else if let Some(size) = self.web_sizes.get(&index) {
                    (size.x as u64 * size.y as u64).min(WEB_TEXTURE_PIXELS)
                } else {
                    WEB_TEXTURE_PIXELS
                }
            });
            self.web_cache.retain(|p, _| planned.contains(p));
            wanted = planned.into_iter().find(|index| {
                visible.contains(index)
                    && !self.web_cache.contains_key(index)
                    && !self.web_failed.contains(index)
            });
        }
        if self.web_wanted != wanted || retry.is_some() {
            ui.ctx().request_repaint();
        }
        self.web_wanted = wanted;
    }

    pub(in crate::frontend) fn show(&mut self, ctx: &egui::Context) {
        let had_work = self.work.is_some();
        self.poll_work();
        self.poll_picker(ctx);
        self.poll_online();
        self.poll_decode(ctx);
        self.poll_web_decode(ctx);
        if self.work.is_some() {
            ctx.request_repaint_after(Duration::from_millis(250));
        } else if had_work && self.resume_dirty {
            // Home may already have drawn before we observed the completed write.
            ctx.request_repaint();
        }
        if !self.visible {
            return;
        }
        if self.picker.is_none()
            && !egui::Popup::is_any_open(ctx)
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            if self.confirm_remove.take().is_none() && self.confirm_replace.take().is_none() {
                if self.fullscreen {
                    self.fullscreen = false;
                } else {
                    self.close();
                    self.sync_fullscreen(ctx);
                    ctx.request_repaint();
                    return;
                }
            }
        }
        let mut visible = self.visible;
        let previous_preferences = (self.fit, self.zoom, self.rtl);
        let size = ctx.content_rect().size();
        if self.fullscreen {
            self.shortcuts(ctx);
            let rect = ctx.content_rect();
            egui::Area::new(egui::Id::unique("reader-fullscreen"))
                .order(egui::Order::Middle)
                .fixed_pos(rect.min)
                .show(ctx, |ui| {
                    ui.set_min_size(rect.size());
                    egui::Frame::new()
                        .fill(ui.visuals().extreme_bg_color)
                        .show(ui, |ui| {
                            ui.set_min_size(rect.size());
                            self.page_view(ui);
                        });
                });
            if !self.webtoon {
                for (forward, x) in [(false, rect.left() + 12.0), (true, rect.right() - 44.0)] {
                    let enabled = self.work.is_none() && self.can_navigate(forward);
                    egui::Area::new(egui::Id::unique(("reader-fullscreen-page", forward)))
                        .order(egui::Order::Foreground)
                        .fixed_pos(egui::pos2(x, rect.center().y - 22.0))
                        .show(ctx, |ui| {
                            if ui
                                .add_enabled(
                                    enabled,
                                    ripple_button(
                                        egui::Button::new(if forward { "›" } else { "‹" })
                                            .min_size(egui::vec2(32.0, 44.0)),
                                    ),
                                )
                                .on_hover_text(if forward {
                                    tr!(next_page)
                                } else {
                                    tr!(previous_page)
                                })
                                .clicked()
                            {
                                self.navigate(forward);
                            }
                        });
                }
            }
            egui::Area::new(egui::Id::unique("reader-fullscreen-controls"))
                .order(egui::Order::Foreground)
                .fixed_pos(rect.min + egui::vec2(12.0, 12.0))
                .show(ctx, |ui| {
                    ui.set_max_width((rect.width() - 24.0).max(1.0));
                    let frame = if self.fullscreen_controls {
                        toolbar_panel(ui)
                    } else {
                        glass_panel()
                    };
                    frame.inner_margin(10).show(ui, |ui| {
                        if !self.fullscreen_controls {
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .add(ripple_button(reader_button(tr!(show_controls))))
                                    .clicked()
                                {
                                    self.fullscreen_controls = true;
                                }
                                if ui
                                    .add(ripple_button(reader_button(tr!(exit_fullscreen))))
                                    .on_hover_text(tr!(escape_exits_fullscreen))
                                    .clicked()
                                {
                                    self.fullscreen = false;
                                }
                            });
                        } else {
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .add(ripple_button(reader_button(tr!(hide_controls))))
                                    .on_hover_text(tr!(hide_the_toolbar_to_see_the_artwork))
                                    .clicked()
                                {
                                    self.fullscreen_controls = false;
                                }
                                if ui
                                    .add(ripple_button(reader_button(tr!(exit_fullscreen))))
                                    .on_hover_text(tr!(escape_exits_fullscreen))
                                    .clicked()
                                {
                                    self.fullscreen = false;
                                }

                                let position = match (self.chapter_label(), self.page_count()) {
                                    (Some(label), Some(count)) => format!(
                                        "{label}  •  {} {} / {count}",
                                        tr!(reader_page_2),
                                        self.page + 1
                                    ),
                                    _ => tr!(no_chapter_selected).to_owned(),
                                };
                                ui.strong(position);
                                self.chapter_selector(ui);
                                self.webtoon_button(ui);
                                menu_button(ui, tr!(reading_options), |ui| {
                                    if feedback_button(ui, tr!(close_reader)).clicked() {
                                        visible = false;
                                        ui.close();
                                    }
                                    self.reading_options(ui);
                                });
                            });
                        }
                        if let Some(online) = &mut self.online {
                            online.status_ui(ui);
                        }
                        self.work_status_ui(ui);
                        if let Some(message) = &self.message {
                            ui.label(message);
                        }
                        if let Some(warning) = &self.fullscreen_warning {
                            ui.colored_label(ui.visuals().warn_fg_color, warning);
                        }
                        if let Some(error) = &self.error {
                            ui.colored_label(ui.visuals().error_fg_color, error);
                        }
                        self.settings_error_ui(ui);
                        self.progress_errors_ui(ui);
                    });
                });
            if self.fullscreen {
                for (forward, corner, offset) in [
                    (false, egui::Align2::LEFT_BOTTOM, egui::vec2(12.0, -12.0)),
                    (true, egui::Align2::RIGHT_BOTTOM, egui::vec2(-12.0, -12.0)),
                ] {
                    egui::Area::new(egui::Id::unique(("reader-fullscreen-chapter", forward)))
                        .order(egui::Order::Foreground)
                        .anchor(corner, offset)
                        .show(ctx, |ui| {
                            self.chapter_step_button(ui, forward, !self.fullscreen_controls)
                        });
                }
            }
        } else {
            egui::Window::new(format!("Reader — {}", self.title))
                .id(egui::Id::unique("local-manga-reader"))
                .frame(panel().fill(BACKGROUND()).inner_margin(12))
                .open(&mut visible)
                .default_size(egui::vec2(
                    (size.x - 40.0).max(200.0),
                    (size.y - 40.0).max(200.0),
                ))
                .show(ctx, |ui| self.ui(ui));
        }
        if let Some(at) = self.progress_at {
            if Instant::now() >= at {
                self.flush_progress();
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
            }
        }
        if self.fit != previous_preferences.0 {
            self.settings_dirty.fit = Some(self.fit);
        }
        if self.zoom != previous_preferences.1 {
            self.settings_dirty.zoom = Some(self.zoom);
        }
        if self.rtl != previous_preferences.2 {
            self.settings_dirty.rtl = Some(self.rtl);
        }
        if previous_preferences != (self.fit, self.zoom, self.rtl) {
            self.schedule_settings();
        }
        if let Some(at) = self.settings_save_at {
            if Instant::now() >= at {
                self.flush_settings();
            } else {
                ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
            }
        }
        if !visible {
            self.close();
            ctx.request_repaint();
        }
        self.sync_fullscreen(ctx);
    }
    fn shortcuts(&mut self, ctx: &egui::Context) {
        if !ctx.egui_wants_keyboard_input()
            && !egui::Popup::is_any_open(ctx)
            && self.confirm_replace.is_none()
            && self.confirm_remove.is_none()
            && self.work.is_none()
        {
            let (left, right, prev, next) = ctx.input(|i| {
                (
                    i.key_pressed(egui::Key::ArrowLeft),
                    i.key_pressed(egui::Key::ArrowRight),
                    i.key_pressed(egui::Key::PageUp),
                    i.key_pressed(egui::Key::PageDown),
                )
            });
            if prev || (if self.rtl { right } else { left }) {
                self.navigate(false);
            }
            if next || (if self.rtl { left } else { right }) {
                self.navigate(true);
            }
        }
    }
    pub(super) fn ui(&mut self, ui: &mut egui::Ui) {
        self.shortcuts(ui.ctx());
        if let Some(online) = &mut self.online {
            toolbar_panel(ui).inner_margin(10).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                online.ui(ui);
            });
        } else {
            self.local_setup(ui);
        }
        self.reading_ui(ui);
    }

    fn local_setup(&mut self, ui: &mut egui::Ui) {
        let setup_panel = toolbar_panel(ui).inner_margin(10).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            egui::CollapsingHeader::new(tr!(local_chapter_setup))
                .id_salt("reader-folders")
                .default_open(self.chapter.is_none())
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(tr!(reader_discovery_hint)).color(MUTED()));
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                self.id.is_some() && self.picker.is_none() && self.work.is_none(),
                                ripple_button(egui::Button::new(tr!(discover_chapters))),
                            )
                            .clicked()
                        {
                            self.start_picker(ui.ctx(), Pick::Discovery);
                        }
                        ui.label(tr!(chapter));
                        ui.add_enabled(
                            self.work.is_none(),
                            egui::TextEdit::singleline(&mut self.chapter_input).desired_width(55.0),
                        );
                        for (label, kind) in [
                            (tr!(associate_folder), SourceKind::Folder),
                            (tr!(associate_cbz_zip), SourceKind::Cbz),
                            (tr!(associate_pdf), SourceKind::Pdf),
                        ] {
                            if ui
                                .add_enabled(
                                    self.id.is_some()
                                        && self.picker.is_none()
                                        && self.work.is_none(),
                                    ripple_button(egui::Button::new(label)),
                                )
                                .clicked()
                            {
                                match self.chapter_input.trim().parse::<u32>() {
                                    Ok(chapter) => {
                                        self.start_picker(ui.ctx(), Pick::Chapter(chapter, kind))
                                    }
                                    Err(_) => {
                                        self.message = None;
                                        self.error = Some(
                                            tr!(enter_a_non_negative_whole_chapter_number).into(),
                                        );
                                    }
                                }
                            }
                        }
                        if ui
                            .add_enabled(
                                self.work.is_none() && self.picker.is_none(),
                                ripple_button(egui::Button::new(tr!(reload_chapters))),
                            )
                            .clicked()
                        {
                            self.reload();
                        }
                    });
                    egui::CollapsingHeader::new(tr!(supported_layouts_pdf_requirements))
                        .id_salt("reader-setup-help")
                        .show(ui, |ui| {
                            ui.weak(tr!(reader_supported_chapter_sources));
                            ui.weak(tr!(reader_supported_chapter_examples));
                            ui.weak(tr!(pdf_support_requires_poppler_s_pdfinfo_and));
                        });

                    if let Some((chapter, kind, path, expected)) = self.confirm_replace.clone() {
                        ui.group(|ui| {
                            ui.label(format!(
                                "Replace chapter {chapter} with {}? Its saved page will reset.",
                                path.display()
                            ));
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(
                                        self.work.is_none() && self.picker.is_none(),
                                        ripple_button(egui::Button::new(tr!(replace_and_reset))),
                                    )
                                    .clicked()
                                {
                                    self.confirm_replace = None;
                                    self.associate(
                                        ui.ctx(),
                                        chapter,
                                        kind,
                                        path.clone(),
                                        Some(expected.clone()),
                                    );
                                }
                                if ui
                                    .add_enabled(
                                        self.work.is_none(),
                                        ripple_button(egui::Button::new(tr!(cancel))),
                                    )
                                    .clicked()
                                {
                                    self.confirm_replace = None;
                                }
                            });
                        });
                    }
                    if let Some(scan) = &self.discovery {
                        let existing = self.manga();
                        ui.group(|ui| {
                            ui.label(format!(
                                "Discovery preview: {}",
                                scan.root.join(&scan.title_directory).display()
                            ));
                            egui::ScrollArea::vertical()
                                .id_salt("discovery-preview")
                                .max_height(150.0)
                                .show(ui, |ui| {
                                    if scan.candidates.is_empty() && scan.conflicts.is_empty() {
                                        ui.weak(tr!(reader_no_chapters_found));
                                    }
                                    for (chapter, candidate) in &scan.candidates {
                                        let suffix = if existing
                                            .is_some_and(|m| m.chapters.contains_key(chapter))
                                        {
                                            tr!(chapter_will_be_reassociated)
                                        } else {
                                            ""
                                        };
                                        ui.label(format!(
                                            "Chapter {chapter}: {}{suffix}",
                                            candidate.path.display()
                                        ));
                                    }
                                    for conflict in &scan.conflicts {
                                        ui.colored_label(ui.visuals().warn_fg_color, conflict);
                                    }
                                });
                        });
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    self.work.is_none() && self.picker.is_none(),
                                    ripple_button(egui::Button::new(tr!(
                                        apply_discovered_chapters
                                    ))),
                                )
                                .clicked()
                            {
                                self.apply_discovery(ui.ctx());
                            }
                            if ui
                                .add_enabled(
                                    self.work.is_none(),
                                    ripple_button(egui::Button::new(tr!(discard_preview))),
                                )
                                .clicked()
                            {
                                self.discovery = None;
                            }
                        });
                    }
                });
        });
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(
                egui::Id::unique("reader-setup-rect"),
                setup_panel.response.rect,
            )
        });
        #[cfg(not(test))]
        let _ = setup_panel;
        if let Some(chapter) = self.confirm_remove {
            ui.group(|ui| {
                ui.label(format!("Remove the association for chapter {chapter}? Its saved reading progress will be removed. The source folder or file and its contents will not be deleted."));
                ui.horizontal(|ui| {
                    if ui.add_enabled(self.work.is_none() && self.picker.is_none(), ripple_button(egui::Button::new(tr!(remove_association_and_progress)))).clicked() {
                        self.confirm_remove = None;
                        self.remove_chapter(ui.ctx(), chapter);
                    }
                    if feedback_button(ui, tr!(cancel_removal)).clicked() {
                        self.confirm_remove = None;
                    }
                });
            });
        }
    }

    fn reading_ui(&mut self, ui: &mut egui::Ui) {
        self.work_status_ui(ui);
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        if let Some(message) = &self.message {
            ui.label(message);
        }
        self.progress_errors_ui(ui);
        self.settings_error_ui(ui);

        ui.add_space(6.0);
        let reading_panel = toolbar_panel(ui).inner_margin(10).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            eyebrow(ui, tr!(reading));
            ui.add_enabled_ui(self.work.is_none(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    self.chapter_step_button(ui, false, false);
                    if self.online.is_none() {
                        self.chapter_selector(ui);
                    }
                    self.chapter_step_button(ui, true, false);
                    if self.online.is_none()
                        && ui
                            .add_enabled(
                                self.chapter.is_some()
                                    && self.picker.is_none()
                                    && self.confirm_remove.is_none(),
                                ripple_button(egui::Button::new(tr!(remove_selected_chapter))),
                            )
                            .clicked()
                    {
                        self.confirm_replace = None;
                        self.confirm_remove = self.chapter;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    let can_previous = self.can_navigate(false);
                    let can_next = self.can_navigate(true);
                    if ui
                        .add_enabled(can_previous, ripple_button(egui::Button::new(tr!(page))))
                        .on_hover_text(tr!(previous_page))
                        .clicked()
                    {
                        self.navigate(false);
                    }
                    if ui
                        .add_enabled(can_next, ripple_button(egui::Button::new(tr!(reader_page))))
                        .on_hover_text(tr!(next_page))
                        .clicked()
                    {
                        self.navigate(true);
                    }
                    if let Some(count) = self.page_count() {
                        let mut value = self.jump_page.unwrap_or(self.page) + 1;
                        let response = ui
                            .add_enabled_ui(count > 1, |ui| {
                                slider(
                                    ui,
                                    egui::Slider::new(&mut value, 1..=count)
                                        .text(tr!(reader_page_2)),
                                )
                            })
                            .inner;
                        if response.changed() {
                            self.jump_page = Some(value - 1);
                        }
                        if response.drag_stopped() || (response.changed() && !response.dragged()) {
                            if let (Some(chapter), Some(page)) =
                                (self.chapter, self.jump_page.take())
                            {
                                self.go_to_page(chapter, page);
                            }
                        }
                        ui.weak(format!("/ {count}"));
                        if !self.page_name.is_empty() {
                            ui.weak(&self.page_name);
                        }
                    }
                });
            });
            ui.horizontal_wrapped(|ui| {
                self.webtoon_button(ui);
                menu_button(ui, tr!(reading_options), |ui| self.reading_options(ui));
                if ui
                    .add(ripple_button(reader_button(tr!(fullscreen))))
                    .on_hover_text(tr!(expand_reader_to_the_available_viewport))
                    .clicked()
                {
                    self.fullscreen = true;
                }
            });
        });
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(
                egui::Id::unique("reader-reading-rect"),
                reading_panel.response.rect,
            )
        });
        #[cfg(not(test))]
        let _ = reading_panel;
        ui.add_space(6.0);
        egui::Frame::new()
            .fill(ui.visuals().extreme_bg_color)
            .stroke(ui.visuals().window_stroke)
            .corner_radius(12)
            .inner_margin(8)
            .show(ui, |ui| {
                self.page_view(ui);
            });
    }

    fn chapter_step_button(&mut self, ui: &mut egui::Ui, forward: bool, glass: bool) {
        let target = self.chapter_target(forward);
        let (label, hint) = if forward {
            (
                tr!(reader_chapter_2),
                tr!(open_the_next_chapter_at_its_saved),
            )
        } else {
            (
                tr!(reader_chapter),
                tr!(open_the_previous_chapter_at_its_saved),
            )
        };
        let mut button = reader_button(label);
        if glass {
            button = button
                .fill(alpha(SURFACE(), 180))
                .stroke(egui::Stroke::new(1.0, alpha(BORDER(), 190)));
        }
        if ui
            .add_enabled(
                self.work.is_none() && target.is_some(),
                ripple_button(button),
            )
            .on_hover_text(hint)
            .clicked()
            && let Some(chapter) = target
        {
            self.open_chapter(chapter, ui.ctx());
            ui.ctx().request_repaint();
        }
    }

    fn chapter_selector(&mut self, ui: &mut egui::Ui) {
        if let Some(online) = &mut self.online {
            online.chapters_ui(ui);
            return;
        }
        let mut selected = None;
        let available = self.work.is_none() && self.manga().is_some_and(|m| !m.chapters.is_empty());
        ui.add_enabled_ui(available, |ui| {
            let label = self.chapter.map_or_else(
                || tr!(select_chapter).to_owned(),
                |n| format!("Chapter {n}"),
            );
            let button = ui.add(ripple_button(reader_button(&label)));
            egui::Popup::menu(&button)
                .frame(egui::Frame::popup(ui.style()).fill(SURFACE()))
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 30.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            let input = ui.add(
                                egui::TextEdit::singleline(&mut self.chapter_jump_input)
                                    .hint_text(tr!(chapter))
                                    .desired_width(90.0)
                                    .min_size(egui::vec2(90.0, 30.0))
                                    .align(egui::Align2::LEFT_CENTER)
                                    .background_color(BACKGROUND()),
                            );
                            let target =
                                self.chapter_jump_input
                                    .trim()
                                    .parse::<u32>()
                                    .ok()
                                    .filter(|n| {
                                        self.manga().is_some_and(|m| m.chapters.contains_key(n))
                                    });
                            let enter =
                                input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            if ui
                                .add_enabled(
                                    target.is_some(),
                                    ripple_button(reader_button(tr!(select_chapter))),
                                )
                                .clicked()
                                || enter
                            {
                                selected = target;
                            }
                        },
                    );
                    ui.separator();
                    if let Some(manga) = self.manga() {
                        egui::ScrollArea::vertical()
                            .id_salt("reader-chapter-list")
                            .scroll_source(egui::scroll_area::ScrollSource::ALL)
                            .max_height(ui.spacing().combo_height)
                            .show(ui, |ui| {
                                for (&n, entry) in &manga.chapters {
                                    if ui
                                        .selectable_label(
                                            self.chapter == Some(n),
                                            format!(
                                                "Chapter {n} — {}/{}",
                                                entry.page + 1,
                                                entry.page_count
                                            ),
                                        )
                                        .clicked()
                                    {
                                        selected = Some(n);
                                    }
                                }
                            });
                    }
                    if selected.is_some() {
                        ui.close();
                    }
                });
        });
        if let Some(chapter) = selected {
            self.chapter_jump_input.clear();
            if self.chapter != Some(chapter) {
                self.select_chapter(chapter);
                ui.ctx().request_repaint();
            }
        }
    }

    fn webtoon_button(&mut self, ui: &mut egui::Ui) {
        if ui
            .add_enabled(
                self.work.is_none(),
                ripple_button(reader_button(tr!(webtoon)).selected(self.webtoon)),
            )
            .on_hover_text(tr!(continuous_vertical_pages_within_the_current_chapter))
            .clicked()
        {
            self.toggle_webtoon();
        }
    }

    fn reading_options(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.rtl, tr!(right_to_left))
            .on_hover_text(tr!(reverses_left_right_arrow_navigation_chapter_and));
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            for (fit, label) in [
                (Fit::Width, tr!(fit_width)),
                (Fit::Page, tr!(fit_page)),
                (Fit::Zoom, tr!(zoom)),
            ] {
                if ui
                    .add(ripple_button(
                        reader_button(label).selected(self.fit == fit),
                    ))
                    .clicked()
                {
                    self.fit = fit;
                }
            }
        });
        if self.fit == Fit::Zoom {
            slider(ui, egui::Slider::new(&mut self.zoom, 0.1..=4.0).suffix("×"));
        }
        ui.separator();
        ui.weak(tr!(arrows_page_up_page_down_pages_escape));
        ui.weak(tr!(page_buttons_cross_chapters_chapter_buttons_resume));
    }

    fn work_status_ui(&self, ui: &mut egui::Ui) {
        if let Some(work) = &self.work {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(work.label);
                if self.deferred_open.is_some() {
                    ui.weak(tr!(waiting_to_open_this_title));
                }
            });
        }
    }

    fn settings_error_ui(&mut self, ui: &mut egui::Ui) {
        if let Some(error) = &self.settings_error {
            ui.colored_label(ui.visuals().warn_fg_color, error);
            if !self.settings_dirty.is_empty()
                && feedback_button(ui, tr!(retry_saving_reader_settings)).clicked()
            {
                self.flush_settings();
            }
        }
    }

    fn progress_errors_ui(&mut self, ui: &mut egui::Ui) {
        if self.failed_progress.is_empty() {
            return;
        }
        for (&(id, chapter), failed) in &self.failed_progress {
            ui.colored_label(
                ui.visuals().error_fg_color,
                format!(
                    "Unsaved progress for manga {id}, chapter {chapter}, page {}: {}",
                    failed.page + 1,
                    failed.error
                ),
            );
        }
        ui.weak(tr!(progress_remains_in_memory_while_the_app));
        ui.horizontal_wrapped(|ui| {
            if feedback_button(ui, tr!(retry_saving_progress)).clicked() {
                self.retry_progress();
            }
            if ui
                .button(tr!(discard_unsaved_progress))
                .on_hover_text(tr!(the_listed_reading_positions_will_be_lost))
                .clicked()
            {
                self.failed_progress.clear();
            }
        });
    }

    pub(super) fn sync_fullscreen(&mut self, ctx: &egui::Context) {
        if self.fullscreen && self.fullscreen_restore.is_none() {
            match ctx.input(|i| i.viewport().fullscreen) {
                Some(already_fullscreen) => {
                    let changed = !already_fullscreen;
                    if changed {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                    }
                    self.fullscreen_restore = Some(changed);
                    self.fullscreen_warning = None;
                }
                None => {
                    self.fullscreen_warning =
                        Some(tr!(native_fullscreen_state_is_unavailable_showing_the).into());
                    self.fullscreen_restore = Some(false);
                    ctx.request_repaint();
                }
            }
        } else if !self.fullscreen {
            if self.fullscreen_restore.take() == Some(true) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
            self.fullscreen_warning = None;
        }
    }
}

pub(super) fn reader_key_scroll_held(ui: &egui::Ui) -> bool {
    ui.input(|input| input.key_down(egui::Key::Space) || input.key_down(egui::Key::ArrowDown))
}

pub(super) fn scroll_reader_with_keys(ui: &egui::Ui, remaining: f32) {
    let ctx = ui.ctx();
    if remaining <= 0.0
        || ui.is_sizing_pass()
        || ctx.current_pass_index() != 0
        || ctx.egui_wants_keyboard_input()
        || egui::Popup::is_any_open(ctx)
        || !reader_key_scroll_held(ui)
    {
        return;
    }
    let step = ui.input(|input| 600.0 * input.stable_dt.clamp(0.0, 0.05));
    if step > 0.0 {
        ui.scroll_with_delta_animation(
            egui::vec2(0.0, -step.min(remaining)),
            egui::style::ScrollAnimation::none(),
        );
        ctx.request_repaint();
    }
}

fn reader_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(label)
        .stroke(egui::Stroke::new(1.0, BORDER()))
        .corner_radius(8)
        .min_size(egui::vec2(0.0, 30.0))
}

pub(super) fn web_cache_plan(
    visible: std::ops::RangeInclusive<usize>,
    current: usize,
    count: usize,
    cost: impl Fn(usize) -> u64,
) -> Vec<usize> {
    let mut pages: Vec<_> = visible.clone().collect();
    pages.sort_unstable_by_key(|&page| (page.abs_diff(current), page));
    // Retain the adjacent slices if there's room, but never at the expense of visible slices.
    pages.extend(visible.start().checked_sub(1));
    pages.extend(visible.end().checked_add(1).filter(|&page| page < count));
    let mut budget = MAX_WEB_CACHE_PIXELS;
    pages
        .into_iter()
        .filter(|&page| {
            let pixels = cost(page);
            if pixels > budget {
                return false;
            }
            budget -= pixels;
            true
        })
        .take(MAX_WEB_TEXTURES)
        .collect()
}

pub(super) fn web_size_adjustment(
    layout: WebLayout,
    page: usize,
    old: egui::Vec2,
    new: egui::Vec2,
) -> f32 {
    if page > layout.top_page {
        return 0.0;
    }
    let ppp = layout.pixels_per_point;
    let old_height = web_page_size(old / ppp, layout.viewport, layout.fit, layout.zoom).y;
    let new_height = web_page_size(new / ppp, layout.viewport, layout.fit, layout.zoom).y;
    let fraction = if page == layout.top_page {
        (layout.top_inset / old_height).clamp(0.0, 1.0)
    } else {
        1.0
    };
    (new_height - old_height) * fraction
}

pub(super) fn web_page_size(
    native: egui::Vec2,
    viewport: egui::Vec2,
    fit: Fit,
    zoom: f32,
) -> egui::Vec2 {
    // A continuous strip should not become narrower just because one slice is taller.
    page_size(
        native,
        viewport,
        if fit == Fit::Page { Fit::Width } else { fit },
        zoom,
    )
}

pub(super) fn page_size(
    native: egui::Vec2,
    viewport: egui::Vec2,
    fit: Fit,
    zoom: f32,
) -> egui::Vec2 {
    let scale = match fit {
        Fit::Width => viewport.x / native.x,
        Fit::Page => (viewport.x / native.x).min(viewport.y / native.y),
        Fit::Zoom => zoom,
    };
    native * scale
}
