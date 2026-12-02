use crate::frontend::{
    Message, View, Zanui, data, i18n::tr, images::Images, request_timeout, widgets,
};
use eframe::egui::{self, vec2};
use zanui::backend::cache::{
    AnimePage, ImageType,
    image::{IMAGE_CACHE, ImageCache},
};

#[derive(Clone, Copy, Debug, Hash)]
pub(in crate::frontend) enum Artwork {
    Poster,
    Banner,
    Portrait,
    Avatar,
}

#[derive(Clone)]
pub(in crate::frontend) struct ArtworkImage {
    kind: Artwork,
    source: ImageType,
    label: String,
    filename: String,
}

#[derive(Clone, Copy)]
pub(in crate::frontend) enum ArtworkAction {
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

    pub(in crate::frontend) fn inline_action(
        self,
        ui: &egui::Ui,
        image: egui::Response,
        source: &ImageType,
        can_save: bool,
    ) -> Option<ArtworkAction> {
        let response = artwork_response(ui, image, source, egui::Sense::click())?;
        let label = match self {
            Self::Poster => tr!(view_larger_poster),
            Self::Banner => tr!(view_larger_banner),
            Self::Portrait | Self::Avatar => tr!(view_larger_image),
        };
        let save = artwork_save_menu(&response, can_save);
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
        let enlarge = response.on_hover_text(label).clicked();
        if save {
            Some(ArtworkAction::Save)
        } else if enlarge {
            Some(ArtworkAction::Enlarge)
        } else {
            None
        }
    }

    pub(in crate::frontend) fn title_inline_action(
        self,
        ui: &egui::Ui,
        response: egui::Response,
        page: &AnimePage,
        can_save: bool,
    ) -> Option<ArtworkAction> {
        self.inline_action(ui, response, self.source(page)?, can_save)
    }

    pub(in crate::frontend) fn title_save_menu(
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

    pub(in crate::frontend) fn title_image(
        self,
        ctx: &egui::Context,
        page: &AnimePage,
    ) -> Option<ArtworkImage> {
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

    pub(in crate::frontend) fn standalone(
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

    fn queue(ctx: &egui::Context, image: ArtworkImage, action: ArtworkAction) {
        ctx.data_mut(|data| data.insert_temp(artwork_command_id(), Some((image, action))));
    }
}

impl ArtworkImage {
    pub(in crate::frontend) fn new(
        kind: Artwork,
        source: &ImageType,
        label: &str,
        filename: String,
    ) -> Self {
        Self {
            kind,
            source: source.clone(),
            label: label.to_owned(),
            filename,
        }
    }

    /// Returns whether the modal remains open and whether the user requested an export.
    pub(in crate::frontend) fn show(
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

                let menu_save = artwork_response(ui, preview, source, egui::Sense::CLICK)
                    .is_some_and(|response| artwork_save_menu(&response, can_save));
                let (close, save) = ui
                    .horizontal_wrapped(|ui| {
                        let close = widgets::secondary(ui, tr!(close))
                            .on_hover_text(tr!(close_preview_esc))
                            .clicked();
                        let save = ui
                            .add_enabled_ui(can_save, |ui| {
                                widgets::secondary(ui, tr!(save_as)).clicked()
                            })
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
    pub(in crate::frontend) fn detail_artwork_open(&self) -> bool {
        self.view == View::Detail
            && self.detail_artwork.is_some_and(|(id, _)| {
                self.detail
                    .as_ref()
                    .is_some_and(|detail| detail.page.id == id)
            })
    }

    pub(in crate::frontend) fn show_detail_artwork(&mut self, ctx: &egui::Context) {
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
        let Some(image) = artwork.title_image(ctx, &detail.page) else {
            return;
        };
        let (keep_open, save) = image.show(ctx, &mut self.images, !self.saving_detail_artwork);
        if keep_open {
            self.detail_artwork = Some((id, artwork));
        }
        if save {
            self.save_artwork_image(ctx, image);
        }
    }

    pub(in crate::frontend) fn prepare_standalone_artwork(&self, ctx: &egui::Context) {
        ctx.data_mut(|data| {
            data.insert_temp(
                egui::Id::unique("saving-artwork"),
                self.saving_detail_artwork,
            )
        });
    }

    pub(in crate::frontend) fn show_standalone_artwork(&mut self, ctx: &egui::Context) {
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
        if keep_open {
            if save {
                self.export_artwork(ctx, image.source.clone(), image.filename.clone());
            }
            self.standalone_artwork = Some((view, image));
        } else if save {
            self.save_artwork_image(ctx, image);
        }
    }

    pub(super) fn save_artwork(&mut self, ctx: &egui::Context, page: &AnimePage, artwork: Artwork) {
        if let Some(image) = artwork.title_image(ctx, page) {
            self.save_artwork_image(ctx, image);
        }
    }

    pub(in crate::frontend) fn save_artwork_image(
        &mut self,
        ctx: &egui::Context,
        image: ArtworkImage,
    ) {
        self.export_artwork(ctx, image.source, image.filename);
    }

    fn export_artwork(&mut self, ctx: &egui::Context, source: ImageType, filename: String) {
        let (ImageType::ImageUrl(url) | ImageType::CachedImage(url)) = source else {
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
                let filename = format!("{filename}.{}", extensions[0]);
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
}

fn artwork_command_id() -> egui::Id {
    egui::Id::unique("standalone-artwork-command")
}

fn artwork_response(
    ui: &egui::Ui,
    image: egui::Response,
    source: &ImageType,
    sense: egui::Sense,
) -> Option<egui::Response> {
    (!matches!(source, ImageType::Missing) && ui.is_rect_visible(image.rect))
        .then(|| ui.interact(image.rect, image.id.with("artwork-actions"), sense))
}

fn artwork_save_menu(response: &egui::Response, can_save: bool) -> bool {
    let mut save = false;
    widgets::context_menu(response, |ui| {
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
        None => request_timeout::run_background(cache.load(url)).await?,
    };
    let format = image::guess_format(&bytes).map_err(|_| tr!(artwork_format_unknown).to_owned())?;
    Ok((bytes, format))
}

#[cfg(test)]
mod artwork_export_tests {
    use super::*;
    use std::sync::Arc;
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
