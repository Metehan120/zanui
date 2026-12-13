use std::time::Duration;

use yoru::{
    NodeId, Ui,
    utils::{Area, Cursor, Fit, Size, Vec2},
};
use zanui::backend::cache::{
    AnimePage,
    image::{IMAGE_CACHE, ImageCache},
};

use super::super::{
    Context, action, detail::links::context_anchor, image_url, replace, slot, wrapped,
};

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Poster,
    Banner,
}

impl Kind {
    fn title(self) -> &'static str {
        match self {
            Self::Poster => "Poster",
            Self::Banner => "Banner",
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Self::Poster => "poster",
            Self::Banner => "banner",
        }
    }

    fn url(self, page: &AnimePage) -> Option<&str> {
        if page.is_adult == Some(true) {
            return None;
        }
        image_url(match self {
            Self::Poster => &page.image,
            Self::Banner => page.banner.as_ref()?,
        })
    }

    pub(super) fn install(self, ui: &mut Ui, cx: &Context, node: NodeId, page: &AnimePage) {
        let Some(url) = self.url(page) else {
            return;
        };
        let url = url.to_owned();
        let filename = format!("anilist-{}-{}", page.id, self.suffix());
        if let Some(mut frame) = ui.frame_mut(node) {
            let context = cx.clone();
            let source = url.clone();
            let file = filename.clone();
            frame.set_on_click(move |ui, _| {
                let (context, source, file) = (context.clone(), source.clone(), file.clone());
                crate::yoru_frontend::drag_scroll::click(ui, node, move |ui| {
                    self.preview(ui, &context, &source, &file)
                });
            });
            let cx = cx.clone();
            frame.set_on_mouse(move |ui, _, event| {
                let Some(anchor) = context_anchor(event) else {
                    return;
                };
                let dialog = cx
                    .modals
                    .popover(ui, anchor, self.title(), Vec2::new(240.0, 242.0));
                dialog.body.add(ui, |ui| {
                    let context = cx.clone();
                    let source = url.clone();
                    let file = filename.clone();
                    action(ui, "View larger", 146.0, move |ui| {
                        self.preview(ui, &context, &source, &file)
                    });
                    save_button(ui, &cx, &dialog, &url, &filename);
                });
            });
        }
        ui.change_cursor(node, Cursor::Click);
    }

    fn preview(self, ui: &mut Ui, cx: &Context, url: &str, filename: &str) {
        let window = ui.window_size();
        let (dialog, height) = match self {
            Self::Poster => {
                let height = window.y() * 0.88;
                (cx.modals.show(ui, None, self.title(), height), height)
            }
            Self::Banner => {
                let width = (window.x() * 0.92).min(1600.0);
                let height = (width / 3.0 + 150.0).min(window.y() * 0.88);
                // The sized popover opens 8 px below its anchor. Place the
                // anchor just above the desired viewport-centered panel.
                let anchor = Area::new(
                    (window - Vec2::new(width, height)) * 0.5 - Vec2::new(0.0, 8.0),
                    Vec2::ZERO,
                );
                (
                    cx.modals
                        .popover(ui, anchor, self.title(), Vec2::new(width, height)),
                    height,
                )
            }
        };
        dialog.body.add(ui, |ui| {
            // This image lives in the modal tree, not inside the detail page's scroll clip.
            let mut context = cx.clone();
            context.clips.clear();
            let context = context.clipped_to(dialog.body.root);
            let art = context.artwork(ui, url, dialog.field_width, (height - 150.0).max(1.0));
            if let Some(mut frame) = ui.frame_mut(art) {
                frame.geometry.width = Size::Fill;
            }
            ui.on_update(art, move |ui, art| {
                if let Some(mut frame) = ui.frame_mut(art)
                    && let Some(texture) = &mut frame.texture
                    && texture.fit != Fit::Contain
                {
                    texture.fit = Fit::Contain;
                }
            });
        });
        ui.child_of(dialog.footer, |ui| {
            save_button(ui, cx, &dialog, url, filename)
        });
    }
}

fn save_button(
    ui: &mut Ui,
    cx: &Context,
    dialog: &crate::yoru_frontend::modal::Dialog,
    url: &str,
    filename: &str,
) {
    let notice = slot(ui);
    let busy = dialog.busy.clone();
    let cx = cx.clone();
    let url = url.to_owned();
    let filename = filename.to_owned();
    action(ui, "Save as…", 112.0, move |ui| {
        if busy.replace(true) {
            return;
        }
        replace(ui, notice, |ui| wrapped(ui, "Preparing original artwork…"));
        let (url, filename, busy) = (url.clone(), filename.clone(), busy.clone());
        cx.task(
            ui,
            notice,
            async move {
                let (bytes, format) = original(&IMAGE_CACHE, &url).await?;
                let extensions = format.extensions_str();
                let ext = extensions.first().ok_or("Unknown artwork extension.")?;
                let file = rfd::AsyncFileDialog::new()
                    .set_title("Save artwork")
                    .set_file_name(format!("{filename}.{ext}"))
                    .add_filter(ext.to_ascii_uppercase(), extensions)
                    .save_file()
                    .await;
                if let Some(file) = file {
                    file.write(&bytes)
                        .await
                        .map_err(|error| error.to_string())?;
                    Ok::<_, String>(true)
                } else {
                    Ok(false)
                }
            },
            move |ui, result| {
                busy.set(false);
                replace(ui, notice, |ui| match result {
                    Ok(true) => wrapped(ui, "Artwork saved."),
                    Ok(false) => (),
                    Err(error) => wrapped(ui, &format!("Could not save artwork: {error}")),
                });
            },
        );
    });
}

async fn original(cache: &ImageCache, url: &str) -> Result<(Vec<u8>, image::ImageFormat), String> {
    let bytes = match cache
        .cached_with_timestamp(url)
        .await
        .map_err(|error| error.to_string())?
    {
        Some((bytes, _)) => bytes,
        None => tokio::time::timeout(Duration::from_secs(40), cache.load(url))
            .await
            .map_err(|_| "Artwork download timed out.")?
            .map_err(|error| error.to_string())?,
    };
    let format = image::guess_format(&bytes).map_err(|_| "Unknown artwork format.")?;
    Ok((bytes, format))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use zanui::backend::cache::{ImageType, storage::Storage};

    #[tokio::test]
    async fn export_uses_original_cached_bytes_without_rewriting_the_image() {
        let path =
            std::env::temp_dir().join(format!("zanui-yoru-artwork-{}.redb", std::process::id()));
        let storage = Arc::new(Storage::open_with_max_bytes(&path, 1024 * 1024).unwrap());
        let cache = ImageCache::new(storage.clone());
        let url = "https://s4.anilist.co/poster.png";
        let key = format!("image:{url}");
        let mut encoded = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(2, 3)
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        let bytes = encoded.into_inner();
        assert!(storage.put(&key, &bytes, 1).unwrap());
        assert_eq!(
            original(&cache, url).await.unwrap(),
            (bytes.clone(), image::ImageFormat::Png)
        );
        let stored = storage.get(&key).unwrap().unwrap();
        assert_eq!((stored.bytes, stored.fetched_at), (bytes, 1));
        drop(cache);
        drop(storage);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn artwork_actions_do_not_expose_missing_or_adult_images() {
        let mut page = AnimePage {
            image: ImageType::CachedImage("https://s4.anilist.co/poster.png".into()),
            ..Default::default()
        };
        assert!(Kind::Poster.url(&page).is_some());
        assert!(Kind::Banner.url(&page).is_none());
        page.banner = Some(page.image.clone());
        page.is_adult = Some(true);
        assert!(Kind::Poster.url(&page).is_none());
        assert!(Kind::Banner.url(&page).is_none());
    }
}
