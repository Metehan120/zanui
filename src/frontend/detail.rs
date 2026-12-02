use super::data::{self, Request};
use super::images::Images;
use super::theme::{ACCENT, BACKGROUND, GOLD, MUTED};
use super::widgets;
use super::widgets::{
    Icon, action, badge,
    favorite::{FavoriteButton, favorite_toggle},
    library_add::{self, ChoiceLayout},
    pill, secondary,
};
use super::{List, Message, View, Zanui, markdown};
use crate::frontend::i18n::tr;

use eframe::egui::{self, RichText, vec2};
use std::sync::Arc;
use std::time::Duration;
use zanui::backend::{
    anilist::RelationKind,
    cache::{
        AnimePage, ImageType, MediaKind,
        image::{IMAGE_CACHE, ImageCache},
    },
};

#[derive(Clone, Copy, Debug, Hash)]
pub(super) enum Artwork {
    Poster,
    Banner,
    Portrait,
    Avatar,
}

#[derive(Clone)]
pub(super) struct ArtworkImage {
    kind: Artwork,
    source: ImageType,
    label: String,
    filename: String,
}

impl ArtworkImage {
    pub(super) fn new(kind: Artwork, source: &ImageType, label: &str, filename: String) -> Self {
        Self {
            kind,
            source: source.clone(),
            label: label.to_owned(),
            filename,
        }
    }
}

fn artwork_command_id() -> egui::Id {
    egui::Id::unique("standalone-artwork-command")
}

#[derive(Clone, Copy)]
pub(super) enum ArtworkAction {
    Enlarge,
    Save,
}

impl Artwork {
    fn source(self, page: &AnimePage) -> Option<&ImageType> {
        if page.is_adult == Some(true) {
            return None;
        }
        match self {
            Self::Poster => Some(&page.image),
            Self::Banner => page.banner.as_ref(),
            Self::Portrait | Self::Avatar => None,
        }
        .filter(|source| !matches!(source, ImageType::Missing))
    }

    pub(super) fn inline_action(
        self,
        ui: &egui::Ui,
        image: egui::Response,
        source: &ImageType,
        can_save: bool,
    ) -> Option<ArtworkAction> {
        let label = match self {
            Self::Poster => tr!(view_larger_poster),
            Self::Banner => tr!(view_larger_banner),
            Self::Portrait | Self::Avatar => tr!(view_larger_image),
        };
        let (enlarge, save) = artwork_actions(ui, image, source, Some(label), can_save);
        if save {
            Some(ArtworkAction::Save)
        } else if enlarge {
            Some(ArtworkAction::Enlarge)
        } else {
            None
        }
    }

    pub(super) fn title_inline_action(
        self,
        ui: &egui::Ui,
        response: egui::Response,
        page: &AnimePage,
        can_save: bool,
    ) -> Option<ArtworkAction> {
        self.inline_action(ui, response, self.source(page)?, can_save)
    }

    pub(super) fn title_save_menu(
        self,
        response: &egui::Response,
        page: &AnimePage,
        can_save: bool,
    ) {
        if self.source(page).is_some()
            && artwork_save_menu(response, can_save)
            && let Some(image) = self.title_image(&response.ctx, page)
        {
            Self::queue(&response.ctx, image, ArtworkAction::Save);
        }
    }

    pub(super) fn title_image(self, ctx: &egui::Context, page: &AnimePage) -> Option<ArtworkImage> {
        let source = self.source(page)?;
        let kind = match self {
            Self::Poster => "poster",
            Self::Banner => "banner",
            _ => return None,
        };
        Some(ArtworkImage::new(
            self,
            source,
            data::anime_title(ctx, page),
            format!("anilist-{}-{kind}", page.id),
        ))
    }

    pub(super) fn standalone(
        self,
        ui: &egui::Ui,
        response: egui::Response,
        source: &ImageType,
        label: &str,
        filename: impl FnOnce() -> String,
    ) {
        let busy = ui
            .ctx()
            .data(|data| data.get_temp::<bool>(egui::Id::unique("saving-artwork")))
            .unwrap_or(false);
        if let Some(action) = self.inline_action(ui, response, source, !busy) {
            let image = ArtworkImage::new(self, source, label, filename());
            Self::queue(ui.ctx(), image, action);
        }
    }

    pub(super) fn queue(ctx: &egui::Context, image: ArtworkImage, action: ArtworkAction) {
        ctx.data_mut(|data| data.insert_temp(artwork_command_id(), Some((image, action))));
    }
}

fn artwork_actions(
    ui: &egui::Ui,
    image: egui::Response,
    source: &ImageType,
    enlarge_label: Option<&str>,
    can_save: bool,
) -> (bool, bool) {
    if matches!(source, ImageType::Missing) || !ui.is_rect_visible(image.rect) {
        return (false, false);
    }
    let sense = if enlarge_label.is_some() {
        egui::Sense::click()
    } else {
        egui::Sense::CLICK
    };
    let response = ui.interact(image.rect, image.id.with("artwork-actions"), sense);
    let save = artwork_save_menu(&response, can_save);
    let enlarge = enlarge_label.is_some_and(|label| {
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
        response.on_hover_text(label).clicked()
    });
    (enlarge, save)
}

fn artwork_save_menu(response: &egui::Response, can_save: bool) -> bool {
    let mut save = false;
    super::widgets::context_menu(response, |ui| {
        if ui
            .add_enabled(can_save, egui::Button::new(tr!(save_as)))
            .clicked()
        {
            save = true;
            ui.close();
        }
    });
    save
}

async fn load_artwork_for_export(
    cache: &ImageCache,
    url: &str,
) -> Result<(Vec<u8>, image::ImageFormat), String> {
    let bytes = match cache
        .cached_with_timestamp(url)
        .await
        .map_err(|err| err.to_string())?
    {
        Some((bytes, _)) => bytes,
        None => super::request_timeout::run_background(cache.load(url)).await?,
    };
    let format = image::guess_format(&bytes).map_err(|_| tr!(artwork_format_unknown).to_owned())?;
    Ok((bytes, format))
}

#[cfg(test)]
mod artwork_export_tests {
    use super::*;
    use zanui::backend::cache::storage::Storage;

    #[tokio::test]
    async fn artwork_export_reads_original_bytes_without_altering_the_cache() {
        let path =
            std::env::temp_dir().join(format!("zanui-artwork-export-{}.redb", std::process::id()));
        let storage = Arc::new(Storage::open_with_max_bytes(&path, 1024 * 1024).unwrap());
        let cache = ImageCache::new(storage.clone());
        let url = "https://s4.anilist.co/artwork.jpg";

        let mut encoded = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(2, 3)
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        let bytes = encoded.into_inner();
        let key = format!("image:{url}");
        assert!(storage.put(&key, &bytes, 1).unwrap());
        let (export, format) = load_artwork_for_export(&cache, url).await.unwrap();
        assert_eq!(format, image::ImageFormat::Png);
        assert_eq!(export, bytes);
        let stored = storage.get(&key).unwrap().unwrap();
        assert_eq!(stored.bytes, bytes);
        assert_eq!(stored.fetched_at, 1);
        drop(cache);
        drop(storage);
        std::fs::remove_file(path).unwrap();
    }
}

fn alternate_titles<'a>(main: &str, candidates: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let mut titles = Vec::new();
    let main = main.trim();
    for title in candidates.into_iter().map(str::trim) {
        if !title.is_empty() && title != main && !titles.contains(&title) {
            titles.push(title);
        }
    }
    titles
}

fn inline_subtitle<'a>(titles: &[&'a str]) -> Option<&'a str> {
    titles
        .first()
        .copied()
        .filter(|title| title.split_whitespace().count() <= 12)
}

#[cfg(test)]
mod alternate_title_tests {
    use super::*;

    #[test]
    fn subtitle_threshold_counts_whitespace_words() {
        let twelve = "one two three four five six seven eight nine ten eleven twelve";
        assert_eq!(inline_subtitle(&[twelve]), Some(twelve));
        assert_eq!(
            inline_subtitle(&["one\t two\nthree"]),
            Some("one\t two\nthree")
        );
        assert_eq!(
            inline_subtitle(&[
                "one two three four five six seven eight nine ten eleven twelve thirteen"
            ]),
            None
        );
        assert_eq!(inline_subtitle(&[]), None);
    }

    #[test]
    fn popup_preserves_hidden_subtitle_and_variants_without_synonyms() {
        let long = "one two three four five six seven eight nine ten eleven twelve thirteen";
        let romaji = Some(format!("  {long}  "));
        let native = Some(" Native title ");
        let english = Some("Main title");
        let synonyms: Vec<String> = Vec::new();
        let titles = alternate_titles(
            " Main title ",
            romaji
                .as_deref()
                .into_iter()
                .chain(native)
                .chain(english)
                .chain(synonyms.iter().map(String::as_str)),
        );
        assert_eq!(inline_subtitle(&titles), None);
        assert_eq!(titles, vec![long, "Native title"]);
    }

    #[test]
    fn popup_trims_deduplicates_and_excludes_empty_and_main_titles() {
        assert_eq!(
            alternate_titles(
                " Main ",
                [
                    "Main",
                    "  ",
                    " Alternate ",
                    "Alternate",
                    "Native",
                    " Native ",
                    ""
                ]
            ),
            vec!["Alternate", "Native"]
        );
    }
}

fn detail_anilist_id(source: usize) -> Option<u32> {
    u32::try_from(source).ok().filter(|&id| id != 0)
}

fn removal_notice_remaining(removed_at: u64, now: Duration) -> Option<Duration> {
    let elapsed = now.checked_sub(Duration::from_secs(removed_at))?;
    // Removal timestamps have whole-second precision: this displays for 2–3 seconds.
    Duration::from_secs(3)
        .checked_sub(elapsed)
        .filter(|remaining| !remaining.is_zero())
}

#[cfg(test)]
mod removal_notice_tests {
    use super::*;

    #[test]
    fn removed_notice_expires_without_touching_the_persistent_stamp() {
        assert_eq!(
            removal_notice_remaining(100, Duration::from_millis(100_500)),
            Some(Duration::from_millis(2500))
        );
        assert_eq!(
            removal_notice_remaining(100, Duration::from_secs(103)),
            None
        );
        assert_eq!(
            removal_notice_remaining(100, Duration::from_secs(200)),
            None
        );
        assert_eq!(removal_notice_remaining(100, Duration::from_secs(99)), None);
    }
}

impl Zanui {
    pub(super) fn detail_tools(&mut self, ui: &mut egui::Ui, page: &AnimePage) {
        let entry = u32::try_from(page.id)
            .ok()
            .and_then(|id| self.workspace.library.entry(id))
            .cloned();

        let manga = page.media_type == Some(MediaKind::Manga);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            if manga {
                self.detail_read_menu(ui, page);
            }

            if let Some(entry) = &entry {
                let edit = action(ui, Icon::Library, tr!(editor_edit_library_entry), !manga);
                if edit.clicked() {
                    self.workspace.collection.edit_at(entry.media_id, edit.rect);
                }
                if !manga
                    && favorite_toggle(
                        ui,
                        entry.favorite,
                        FavoriteButton::Labeled {
                            emphasize_saved: false,
                        },
                        if entry.favorite {
                            tr!(favorited)
                        } else {
                            tr!(favorite)
                        },
                        tr!(favorites_stay_on_this_device),
                    )
                    .clicked()
                {
                    if let Some(local) = self.workspace.library.entry_mut(entry.media_id) {
                        local.favorite = !local.favorite;
                    }
                    self.workspace.changed();
                }
            }
            if entry.is_none() {
                let removal_notice = u32::try_from(page.id)
                    .ok()
                    .and_then(|id| self.workspace.library.removed.get(&id))
                    .and_then(|stamp| {
                        let now = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .ok()?;
                        removal_notice_remaining(stamp.removed_at, now)
                    });
                if let Some(remaining) = removal_notice {
                    ui.ctx().request_repaint_after(remaining);
                    ui.label(RichText::new(tr!(removed)).color(GOLD()))
                        .on_hover_text(tr!(removed_locally_normal_sync_will_not_restore));
                }
                let enabled = self.workspace.ready && super::card_menu::valid_id(page.id);
                let without_sync = self.workspace.default_add_mode.without_sync();
                let add = ui
                    .add_enabled_ui(enabled, |ui| {
                        action(ui, Icon::Plus, tr!(add_to_my_library), !manga)
                    })
                    .inner;
                if add.clicked()
                    && let Some(without_sync) = without_sync
                {
                    self.workspace.add_direct(page, without_sync);
                }
                let trigger = if without_sync.is_some() {
                    ui.add_enabled(enabled, egui::Button::new("▾"))
                        .on_hover_text(tr!(choose_how_to_add))
                } else {
                    add.clone()
                };
                let frame = egui::Frame::popup(ui.style());
                let width = add.rect.width().min(ui.ctx().content_rect().width());
                let inner_width = (width - frame.total_margin().sum().x).max(0.0);
                // Popup's Area supplies the theme-timed opening fade and viewport constraints.
                egui::Popup::menu(&trigger)
                    .width(width)
                    .frame(frame)
                    .show(|ui| {
                        ui.set_width(inner_width);
                        ui.add_enabled_ui(enabled, |ui| {
                            if let Some(without_sync) =
                                library_add::choices(ui, ChoiceLayout::FullWidth)
                            {
                                self.workspace.add_direct(page, without_sync);
                                ui.close();
                            }
                        });
                    });
            }
            self.detail_people_tools(ui, page);
        });

        if let Some(entry) = &entry {
            ui.add_space(2.0);
            if self.workspace.collection.quick_controls(
                ui,
                &mut self.workspace.library,
                entry.media_id,
            ) {
                self.workspace.changed();
            }
        }
        ui.add_space(12.0);
    }

    fn detail_people_tools(&mut self, ui: &mut egui::Ui, page: &AnimePage) {
        if ui
            .add_enabled_ui(
                self.workspace.ready
                    && !self.refreshing_cache
                    && super::card_menu::valid_id(page.id),
                |ui| action(ui, Icon::Characters, tr!(meet_the_characters), false),
            )
            .inner
            .clicked()
        {
            super::card_menu::queue_characters(ui.ctx(), Arc::new(page.clone()));
        }
        if ui
            .add_enabled_ui(!self.refreshing_cache, |ui| {
                action(ui, Icon::Characters, tr!(view_staff_info), false)
            })
            .inner
            .clicked()
            && let Ok(media_id) = u32::try_from(page.id)
            && media_id > 0
        {
            super::preview::queue(
                ui.ctx(),
                super::preview::Target::Staff {
                    media_id,
                    entries: Arc::new(Vec::new()),
                },
            );
        }
    }

    fn detail_tools_width(&self, ui: &egui::Ui, page: &AnimePage) -> f32 {
        let button = |text| widgets::action_width(ui, text);
        let width = button(tr!(meet_the_characters)) + button(tr!(view_staff_info)) + 16.0;
        let entry = u32::try_from(page.id)
            .ok()
            .and_then(|id| self.workspace.library.entry(id));
        let manga = page.media_type == Some(MediaKind::Manga);
        let library = if let Some(entry) = entry {
            let favorite = if manga {
                0.0
            } else {
                button(if entry.favorite {
                    tr!(favorited)
                } else {
                    tr!(favorite)
                }) + 8.0
            };
            button(tr!(editor_edit_library_entry)) + favorite
        } else {
            let dropdown = if self.workspace.default_add_mode.without_sync().is_some() {
                ui.spacing().interact_size.x + 8.0
            } else {
                0.0
            };
            button(tr!(add_to_my_library)) + dropdown
        };
        let reader = if manga {
            button(tr!(read_local_manga)) + 8.0
        } else {
            0.0
        };
        (width + library + reader).ceil() + 2.0
    }

    pub(super) fn detail_jump_available(&self, target: super::jumps::Jump) -> bool {
        let Some(detail) = self.detail.as_ref().filter(|_| self.view == View::Detail) else {
            return false;
        };
        match target {
            super::jumps::Jump::DetailStory => true,
            super::jumps::Jump::DetailRelations => self.detail_relations_visible(detail.page.id),
            super::jumps::Jump::DetailRecommendations => {
                detail_anilist_id(detail.page.id).is_some()
            }
            _ => false,
        }
    }

    fn detail_relations_visible(&self, source: usize) -> bool {
        let Some(id) = detail_anilist_id(source) else {
            return false;
        };
        [
            (List::Prequels, RelationKind::Prequel),
            (List::Sequels, RelationKind::Sequel),
        ]
        .into_iter()
        .any(|(list, kind)| {
            let state = &self.listings[&list];
            let request = Request::Related {
                id,
                kind,
                include_adult: self.workspace.enable_hentai,
            };
            // The renderer starts mismatched requests before checking its visibility gate.
            (!self.refreshing_cache && state.request.as_ref() != Some(&request))
                || !state.items.is_empty()
                || state.loading
                || state.error.is_some()
        })
    }

    pub(super) fn detail_page(&mut self, ui: &mut egui::Ui) {
        let Some(detail) = &self.detail else {
            return;
        };
        let page = Arc::clone(&detail.page);
        let loading = detail.loading;
        let error = detail.error.clone();
        let width = ui.available_width();
        let side_by_side = width >= 640.0;
        let framed = side_by_side && page.banner.is_some();
        let cover_inset = if framed {
            (width * 0.03).clamp(16.0, 44.0)
        } else {
            0.0
        };
        let hero_width = width - cover_inset * 2.0;
        let mut cover_origin = ui.cursor().min + vec2(cover_inset, 0.0);
        let mut heading_offset = 0.0;
        if let Some(source) = &page.banner {
            let banner = self.images.paint_with_radius(
                ui,
                source,
                vec2(width, (width * 0.23).clamp(140.0, 250.0)),
                data::anime_title(ui.ctx(), &page),
                12,
            );
            let mut fade = banner.rect;
            fade.min.y += fade.height() * 0.48;
            widgets::gradient(ui, fade, egui::Color32::TRANSPARENT, BACKGROUND());
            cover_origin.y = banner.rect.bottom() - banner.rect.height() * 0.40;
            heading_offset = banner.rect.height() * 0.24;
            match Artwork::Banner.title_inline_action(
                ui,
                banner,
                &page,
                !self.saving_detail_artwork,
            ) {
                Some(ArtworkAction::Enlarge) => {
                    self.detail_artwork = Some((page.id, Artwork::Banner))
                }
                Some(ArtworkAction::Save) => self.save_artwork(ui.ctx(), &page, Artwork::Banner),
                None => {}
            }
        }
        let poster = if side_by_side {
            let base = (width * 0.22).clamp(160.0, 205.0);
            let limit = (width * 0.26).clamp(base, 300.0);
            self.detail_cover_width(ui, &page, hero_width, base, limit)
        } else {
            width.min(150.0)
        };
        // The banner owns its normal layout space. Paint the poster over it in a
        // child UI, then advance past the lowest part of the hero.
        let mut cover_ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("detail-cover")
                .max_rect(egui::Rect::from_min_size(
                    cover_origin,
                    vec2(poster, poster * 1.42),
                ))
                .layout(egui::Layout::top_down(egui::Align::LEFT)),
        );
        if self.detail_cover(&mut cover_ui, &page, poster) {
            self.detail_artwork = Some((page.id, Artwork::Poster));
        }
        let mut hero_bottom = cover_ui.min_rect().bottom();
        if side_by_side {
            let content = (hero_width - poster - 24.0).max(1.0);
            let mut content_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("detail-content")
                    .max_rect(egui::Rect::from_min_size(
                        cover_origin + vec2(poster + 24.0, heading_offset),
                        vec2(content, 0.0),
                    ))
                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
            );
            content_ui.set_width(content);
            let gap = 24.0;
            let tools = if content >= 900.0 {
                self.detail_tools_width(&content_ui, &page)
            } else {
                f32::INFINITY
            };
            let facts = content - gap - tools;
            if facts >= 400.0 {
                content_ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.allocate_ui_with_layout(
                        vec2(facts, 0.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_width(facts);
                            self.detail_title(ui, &page);
                            self.detail_metadata(ui, &page);
                        },
                    );
                    ui.allocate_ui_with_layout(
                        vec2(tools, 0.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_width(tools);
                            ui.add_space(10.0);
                            self.detail_tools(ui, &page);
                        },
                    );
                });
            } else {
                self.detail_title(&mut content_ui, &page);
                self.detail_metadata(&mut content_ui, &page);

                self.detail_tools(&mut content_ui, &page);
            }
            hero_bottom = hero_bottom.max(content_ui.min_rect().bottom());
        }
        ui.advance_cursor_after_rect(egui::Rect::from_min_max(
            cover_origin,
            egui::pos2(
                cover_origin.x + hero_width,
                hero_bottom.max(ui.cursor().top()),
            ),
        ));
        if !side_by_side {
            ui.add_space(16.0);
            self.detail_heading(ui, &page);
        }

        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(
                (cover_inset * 0.6).round() as i8,
                0,
            ))
            .show(ui, |ui| {
                ui.add_space(4.0);
                widgets::divider(ui);
                ui.add_space(6.0);
                let story_width = ui.available_width().min(1220.0);
                ui.scope(|ui| {
                    ui.set_max_width(story_width);
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    ui.spacing_mut().item_spacing.y = 5.0;
                    self.detail_story(ui, &page, loading, error.as_deref());
                });
                if self.detail_relations_visible(page.id) {
                    super::jumps::anchor(ui, super::jumps::Jump::DetailRelations);
                }
                self.detail_relations(ui, page.id);
                self.detail_recommendations(ui, page.id);
            });
    }

    pub(super) fn detail_artwork_open(&self) -> bool {
        self.view == View::Detail
            && self.detail_artwork.is_some_and(|(id, _)| {
                self.detail
                    .as_ref()
                    .is_some_and(|detail| detail.page.id == id)
            })
    }

    pub(super) fn show_detail_artwork(&mut self, ctx: &egui::Context) {
        let Some((id, artwork)) = self.detail_artwork.take() else {
            return;
        };
        let Some(detail) = self
            .detail
            .as_ref()
            .filter(|detail| self.view == View::Detail && detail.page.id == id)
        else {
            return;
        };
        let page = Arc::clone(&detail.page);
        let Some(image) = artwork.title_image(ctx, &page) else {
            return;
        };
        let (keep_open, save) = image.show(ctx, &mut self.images, !self.saving_detail_artwork);
        if keep_open {
            self.detail_artwork = Some((page.id, artwork));
        }
        if save {
            self.save_artwork_image(ctx, image);
        }
    }

    pub(super) fn prepare_standalone_artwork(&self, ctx: &egui::Context) {
        ctx.data_mut(|data| {
            data.insert_temp(
                egui::Id::unique("saving-artwork"),
                self.saving_detail_artwork,
            )
        });
    }

    pub(super) fn show_standalone_artwork(&mut self, ctx: &egui::Context) {
        let command = ctx.data_mut(|data| {
            data.remove_temp::<Option<(ArtworkImage, ArtworkAction)>>(artwork_command_id())
                .flatten()
        });
        if let Some((image, action)) = command {
            match action {
                ArtworkAction::Save => self.save_artwork_image(ctx, image),
                ArtworkAction::Enlarge => self.standalone_artwork = Some((self.view, image)),
            }
        }
        let Some((view, image)) = self
            .standalone_artwork
            .take()
            .filter(|(view, _)| *view == self.view)
        else {
            return;
        };
        let (keep_open, save) = image.show(ctx, &mut self.images, !self.saving_detail_artwork);
        if save {
            self.save_artwork_image(ctx, image.clone());
        }
        if keep_open {
            self.standalone_artwork = Some((view, image));
        }
    }
}

impl ArtworkImage {
    /// Returns whether the modal remains open and whether the user requested an export.
    pub(super) fn show(
        &self,
        ctx: &egui::Context,
        images: &mut Images,
        can_save: bool,
    ) -> (bool, bool) {
        let source = &self.source;
        let (fallback, cap) = match self.kind {
            Artwork::Poster | Artwork::Portrait => (vec2(1.0, 1.42), vec2(560.0, 780.0)),
            Artwork::Banner => (vec2(5.0, 1.0), vec2(1600.0, 520.0)),
            Artwork::Avatar => (vec2(1.0, 1.0), vec2(520.0, 520.0)),
        };
        let frame = widgets::panel().inner_margin(8);
        let viewport = ctx.content_rect();
        let margins = frame.total_margin().sum();
        let controls_height = 44.0;
        let bounds = (viewport.size() * vec2(0.92, 0.88) - margins - vec2(0.0, controls_height))
            .min(cap)
            .max(vec2(1.0, 1.0));
        let native = images.texture_size(source).unwrap_or(fallback);
        let size = native * (bounds.x / native.x).min(bounds.y / native.y);
        let id = egui::Id::unique(("artwork-preview", self.kind));
        let modal = egui::Modal::new(id)
            .area(
                egui::Modal::default_area(id)
                    .default_size(size + margins + vec2(0.0, controls_height))
                    .constrain_to(viewport)
                    .fade_in(false),
            )
            .frame(frame)
            .backdrop_color(egui::Color32::from_black_alpha(100))
            .show(ctx, |ui| {
                let preview = images.paint_with_radius(ui, source, size, &self.label, 10);

                let (_, menu_save) = artwork_actions(ui, preview, source, None, can_save);
                let (close, save) = ui
                    .horizontal_wrapped(|ui| {
                        let close = secondary(ui, tr!(close))
                            .on_hover_text(tr!(close_preview_esc))
                            .clicked();
                        let save = ui
                            .add_enabled_ui(can_save, |ui| secondary(ui, tr!(save_as)).clicked())
                            .inner;
                        (close, save)
                    })
                    .inner;
                (close, save || menu_save)
            });
        let (close, save) = modal.inner;
        (!close && !modal.should_close(), save)
    }
}

impl Zanui {
    pub(super) fn save_artwork(&mut self, ctx: &egui::Context, page: &AnimePage, artwork: Artwork) {
        if let Some(image) = artwork.title_image(ctx, page) {
            self.save_artwork_image(ctx, image);
        }
    }

    pub(super) fn save_artwork_image(&mut self, ctx: &egui::Context, image: ArtworkImage) {
        let (ImageType::ImageUrl(url) | ImageType::CachedImage(url)) = image.source else {
            return;
        };
        if self.saving_detail_artwork {
            return;
        }
        self.saving_detail_artwork = true;
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        self.runtime.spawn(async move {
            let result = async {
                let (bytes, format) = load_artwork_for_export(&IMAGE_CACHE, &url).await?;
                let extensions = format.extensions_str();
                let filename = format!("{}.{}", image.filename, extensions[0]);
                if let Some(file) = rfd::AsyncFileDialog::new()
                    .set_title(tr!(save_as))
                    .set_file_name(filename)
                    .add_filter(extensions[0].to_ascii_uppercase(), extensions)
                    .save_file()
                    .await
                {
                    file.write(&bytes).await.map_err(|err| err.to_string())?;
                }
                Ok(())
            }
            .await;
            let _ = sender.send(Message::ArtworkSaved(result));
            ctx.request_repaint();
        });
    }

    pub(super) fn detail_recommendations(&mut self, ui: &mut egui::Ui, source: usize) {
        let Some(id) = detail_anilist_id(source) else {
            return;
        };
        let request = Request::Recommendations {
            id,
            include_adult: self.workspace.enable_hentai,
        };
        if !self.refreshing_cache
            && self.listings[&List::Recommendations].request.as_ref() != Some(&request)
        {
            self.load(ui.ctx(), List::Recommendations, request.clone(), false);
        }
        ui.add_space(28.0);
        super::jumps::anchor(ui, super::jumps::Jump::DetailRecommendations);
        ui.heading(RichText::new(tr!(you_might_also_like)).size(23.0));
        let manga = self.detail.as_ref().is_some_and(|detail| {
            detail.page.id == source && detail.page.media_type == Some(MediaKind::Manga)
        });
        ui.label(
            RichText::new(if manga {
                tr!(community_picks_for_your_next_read_ranked)
            } else {
                tr!(community_picks_for_your_next_watch_ranked)
            })
            .color(MUTED()),
        );
        ui.add_space(16.0);
        if !self.listings[&List::Recommendations].items.is_empty() {
            self.shelf(
                ui,
                List::Recommendations,
                ui.available_width().clamp(1.0, 188.0),
                None,
            );
        }
        let state = &self.listings[&List::Recommendations];
        if state.items.is_empty() && !state.loading && state.error.is_none() {
            ui.label(
                RichText::new(if state.has_next_page {
                    tr!(no_matching_titles_on_this_page_there)
                } else {
                    tr!(no_recommendations_available_for_this_title_yet)
                })
                .color(MUTED()),
            );
            if state.has_next_page && super::listing::near_vertical_end(ui) {
                self.load_next_listing(ui.ctx(), List::Recommendations);
            }
        } else {
            self.list_feedback(ui, List::Recommendations, false);
        }
    }

    // Start fresh on every layout so shrinking content, style changes and resizing
    // cannot retain an oversized cover. Only non-action header content is measured;
    // library controls and story rendering run in the real layout only.
    fn detail_cover_width(
        &mut self,
        ui: &mut egui::Ui,
        page: &AnimePage,
        width: f32,
        base: f32,
        limit: f32,
    ) -> f32 {
        widgets::adaptive_cover_width(
            ui,
            "detail-header-measure",
            base..=limit,
            0.5,
            |poster| (width - poster - 24.0).max(1.0),
            |measure| {
                self.detail_title(measure, page);
                self.detail_metadata(measure, page);
            },
        )
    }

    pub(super) fn detail_cover(&mut self, ui: &mut egui::Ui, page: &AnimePage, width: f32) -> bool {
        let poster = self.images.paint_with_radius(
            ui,
            &page.image,
            vec2(width, width * 1.42),
            data::anime_title(ui.ctx(), page),
            10,
        );
        widgets::adult_badge(ui, poster.rect, page.is_adult);
        let action =
            Artwork::Poster.title_inline_action(ui, poster, page, !self.saving_detail_artwork);
        if matches!(action, Some(ArtworkAction::Save)) {
            self.save_artwork(ui.ctx(), page, Artwork::Poster);
        }
        let can_copy_link = super::card_menu::valid_id(page.id);
        let url = if can_copy_link {
            Some(data::anilist_url(page))
        } else {
            data::checked_anilist_url(&page.url).map(String::from)
        };
        if let Some(url) = url {
            ui.add_space(12.0);
            let link = ui.hyperlink_to(
                RichText::new(tr!(view_on_anilist))
                    .size(12.0)
                    .color(ACCENT()),
                url,
            );
            let rect =
                egui::Rect::from_min_size(link.rect.right_top() + vec2(5.0, 1.0), vec2(12.0, 12.0));
            widgets::icon(ui.painter(), rect, Icon::External, ACCENT());
            if can_copy_link {
                widgets::context_menu(&link, |ui| {
                    if ui.button(tr!(copy_anilist_link)).clicked() {
                        super::card_menu::copy_anilist_link(ui.ctx(), page);
                        ui.close();
                    }
                });
            }
        }
        matches!(action, Some(ArtworkAction::Enlarge))
    }

    pub(super) fn detail_heading(&mut self, ui: &mut egui::Ui, page: &AnimePage) {
        self.detail_title(ui, page);
        self.detail_facts(ui, page);
    }

    pub(super) fn detail_title(&mut self, ui: &mut egui::Ui, page: &AnimePage) {
        let title = data::anime_title(ui.ctx(), page);
        let title_size = if ui.available_width() < 480.0 {
            28.0
        } else {
            34.0
        };
        let title_label = || {
            egui::Label::new(RichText::new(title).size(title_size).strong())
                .wrap()
                .selectable(false)
        };
        let candidates = || {
            page.title_romaji
                .as_deref()
                .into_iter()
                .chain(page.title_native.as_deref())
                .chain(page.title_english.as_deref())
                .chain(page.synonyms.iter().map(String::as_str))
        };
        let first = candidates()
            .map(str::trim)
            .find(|candidate| !candidate.is_empty() && *candidate != title.trim());
        let subtitle = first.and_then(|first| inline_subtitle(std::slice::from_ref(&first)));
        let has_disclosures = first.is_some() || super::anime_info::has_supplementary(page);
        if subtitle.is_some() || !has_disclosures {
            ui.add(title_label());
        }
        if has_disclosures {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 3.0);
                ui.spacing_mut().button_padding.x = 4.0;
                if let Some(subtitle) = subtitle {
                    ui.add(
                        egui::Label::new(RichText::new(subtitle).size(14.0).color(MUTED()))
                            .selectable(false),
                    );
                } else {
                    ui.add(title_label());
                    ui.add_space(8.0);
                }
                if first.is_some() {
                    let response = ui.add(widgets::ripple_button(
                        egui::Button::new(
                            RichText::new(tr!(more_titles)).size(12.0).color(MUTED()),
                        )
                        .frame(false)
                        .wrap_mode(egui::TextWrapMode::Extend),
                    ));
                    if ui.is_enabled() {
                        let viewport = ui.ctx().content_rect();
                        let frame = widgets::glass_panel();
                        let margins = frame.total_margin().sum();
                        let width = (viewport.width() - 32.0 - margins.x).clamp(1.0, 360.0);
                        egui::Popup::menu(&response)
                            .frame(frame)
                            .width(width)
                            .show(|ui| {
                                ui.set_max_width(width);
                                egui::ScrollArea::vertical()
                                    .max_height((viewport.height() - 64.0 - margins.y).max(1.0))
                                    .show(ui, |ui| {
                                        ui.set_max_width(width);
                                        for title in alternate_titles(title, candidates()) {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(title).size(12.0).color(MUTED()),
                                                )
                                                .wrap(),
                                            );
                                        }
                                    });
                            });
                    }
                }
                if let Some(studio) = super::anime_info::supplementary(ui, page)
                    && !self.refreshing_cache
                {
                    self.visit(View::Studios);
                    self.studios.open_studio(
                        ui.ctx(),
                        zanui::backend::studios::Studio {
                            id: studio.id,
                            name: studio.name,
                            is_animation_studio: studio.is_animation_studio,
                            ..Default::default()
                        },
                    );
                }
            });
        }
    }

    pub(super) fn detail_facts(&mut self, ui: &mut egui::Ui, page: &AnimePage) {
        self.detail_metadata(ui, page);
        ui.add_space(16.0);
        self.detail_tools(ui, page);
    }

    fn detail_read_menu(&mut self, ui: &mut egui::Ui, page: &AnimePage) {
        let read = action(ui, Icon::Library, tr!(read_manga), true);
        egui::Popup::menu(&read).show(|ui| {
            if ui
                .add_enabled(
                    super::card_menu::valid_id(page.id),
                    egui::Button::new(tr!(read_local_manga)),
                )
                .on_hover_text(tr!(open_the_local_chapter_reader_and_manage))
                .clicked()
            {
                self.reader.open(page);
                ui.close();
            }
            if ui.button(tr!(read_online_manga)).clicked() {
                self.reader.open_online(page, ui.ctx());
                ui.close();
            }
        });
    }

    fn detail_metadata(&mut self, ui: &mut egui::Ui, page: &AnimePage) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            badge(
                ui,
                data::media_status_label(page.status, page.media_type),
                ACCENT(),
            );
            super::widgets::metadata_fields(ui, page, true);
        });
        super::anime_info::airing(ui, page, true);
        if !page.genres.is_empty() {
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(7.0, 7.0);
                for genre in &page.genres {
                    pill(ui, genre);
                }
            });
        }

        ui.add_space(5.0);
    }

    pub(super) fn detail_story(
        &mut self,
        ui: &mut egui::Ui,
        page: &Arc<AnimePage>,
        loading: bool,
        error: Option<&str>,
    ) {
        let description = markdown::cached_source(ui.ctx(), &page.description);
        let loading_delay = Duration::from_millis(200);
        let show_loading = if loading && description.is_empty() {
            self.detail_loading_since.is_some_and(|since| {
                let elapsed = since.elapsed();
                if elapsed < loading_delay {
                    ui.ctx().request_repaint_after(loading_delay - elapsed);
                    false
                } else {
                    true
                }
            })
        } else {
            false
        };
        if show_loading {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr!(loading_full_details))
                        .size(12.0)
                        .color(MUTED()),
                );
            });
            ui.add_space(10.0);
        }
        if let Some(error) = error {
            ui.colored_label(GOLD(), tr!(full_details_unavailable))
                .on_hover_text(error);
            if secondary(ui, tr!(retry_details)).clicked() {
                self.open(ui.ctx(), Arc::clone(page));
            }
            ui.add_space(12.0);
        }
        super::jumps::anchor(ui, super::jumps::Jump::DetailStory);
        ui.heading(RichText::new(tr!(the_story)).size(23.0));
        ui.add_space(4.0);
        markdown::show(
            ui,
            &mut self.markdown,
            if description.is_empty() {
                tr!(no_synopsis_available_yet)
            } else {
                &description
            },
        );
    }
}
