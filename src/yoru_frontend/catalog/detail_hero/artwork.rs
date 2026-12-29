use crate::yoru_frontend::i18n::tr;
use std::{cell::Cell, rc::Rc, time::Duration};

use yoru::{
    NodeId, Ui,
    layout::{Align, StackLayout},
    utils::{Size, Vec2},
};
use zanui::backend::cache::{
    AnimePage,
    image::{IMAGE_CACHE, ImageCache},
};

use crate::yoru_frontend::CLEAR;

use super::super::{Context, action, detail::links::context_anchor, replace, row, slot, wrapped};

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Poster,
    Banner,
    Portrait,
}

impl Kind {
    fn title(self) -> &'static str {
        match self {
            Self::Poster => tr("artwork_kind_poster"),
            Self::Banner => tr("artwork_kind_banner"),
            Self::Portrait => tr("artwork_kind_portrait"),
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Self::Poster => "poster",
            Self::Banner => "banner",
            Self::Portrait => "portrait",
        }
    }

    fn url(self, page: &AnimePage) -> Option<&str> {
        if page.is_adult == Some(true) {
            return None;
        }
        match self {
            Self::Poster => page.image.as_deref(),
            Self::Banner => page.banner.as_deref(),
            Self::Portrait => None,
        }
    }

    pub(super) fn install(self, ui: &mut Ui, cx: &Context, node: NodeId, page: &AnimePage) {
        let Some(url) = self.url(page) else {
            return;
        };
        let filename = format!("anilist-{}-{}", page.id, self.suffix());
        self.install_url(ui, cx, node, url, filename);
    }

    /// Lets the image be enlarged, copied and saved.
    pub(super) fn install_url(
        self,
        ui: &mut Ui,
        cx: &Context,
        node: NodeId,
        url: &str,
        filename: String,
    ) {
        let url = url.to_owned();
        if let Some(mut frame) = ui.frame_mut(node) {
            // Don't swallow input the artwork doesn't handle on the detail page.
            frame.block_under = false;
            let (context, source, file) = (cx.clone(), url.clone(), filename.clone());
            frame.set_on_click(move |ui, _| {
                let (context, source, file) = (context.clone(), source.clone(), file.clone());
                crate::yoru_frontend::drag_scroll::click(ui, node, move |ui| {
                    self.preview(ui, &context, &source, &file);
                });
            });
            let cx = cx.clone();
            let saving = Rc::new(Cell::new(false));
            frame.set_on_mouse(move |ui, _, event| {
                let Some(anchor) = context_anchor(event) else {
                    return;
                };
                let (context, source, file) = (cx.clone(), url.clone(), filename.clone());
                let saving = saving.clone();
                cx.modals.choose_at(
                    ui,
                    node,
                    anchor.pos,
                    164.0,
                    ["View larger", tr("copy_image"), tr("save_as")],
                    move |ui, index| match index {
                        0 => self.preview(ui, &context, &source, &file),
                        2 if !saving.replace(true) => {
                            let saving = saving.clone();
                            let notifications = context.notifications.clone();
                            notifications.push(ui, self.title(), tr("artwork_preparing"));
                            save(
                                ui,
                                &context,
                                node,
                                source.clone(),
                                file.clone(),
                                move |ui, result| {
                                    saving.set(false);
                                    if let Some(message) = save_message(result) {
                                        notifications.push(ui, self.title(), message);
                                    }
                                },
                            );
                        }
                        1 if !saving.replace(true) => {
                            let saving = saving.clone();
                            let notifications = context.notifications.clone();
                            notifications.push(ui, self.title(), tr("artwork_preparing"));
                            copy(ui, &context, node, source.clone(), move |ui, result| {
                                saving.set(false);
                                notifications.push(ui, self.title(), copy_message(result));
                            });
                        }
                        _ => (),
                    },
                );
            });
        }
    }

    fn preview(self, ui: &mut Ui, cx: &Context, url: &str, filename: &str) {
        let window = ui.window_size();
        let (dialog, height) = match self {
            Self::Poster | Self::Portrait => {
                let height = window.y() * 0.88;
                (cx.modals.show(ui, None, self.title(), height), height)
            }
            Self::Banner => {
                let width = (window.x() * 0.92).min(1600.0);
                let height = window.y() * 0.88;
                (cx.modals.show_wide(ui, self.title(), width, height), height)
            }
        };
        dialog.body.add(ui, |ui| {
            // This image lives in the modal tree, not inside the detail page's scroll clip.
            let mut context = cx.clone();
            context.clips.clear();
            let context = context.clipped_to(dialog.body.root);
            let art_height = match self {
                Self::Poster | Self::Portrait => {
                    (dialog.field_width * 1.42).min(height - 150.0).max(1.0)
                }
                Self::Banner => (dialog.field_width / 4.75).min(height - 150.0).max(1.0),
            };
            let mut art = None;
            let middle = StackLayout::vertical(Size::Fill, Size::Auto).align(Align::Center);
            let middle = ui.stack(middle, |ui| {
                art = Some(context.artwork(ui, url, dialog.field_width, art_height));
            });
            let art = art.expect("artwork is mounted");
            // Once it is there, the frame is as large as the picture, so nothing shows around it.
            ui.on_update(art, move |ui, art| {
                let room = ui.area(middle).map_or(0.0, |area| area.size.x());
                let Some(mut frame) = ui.frame_mut(art) else {
                    return;
                };
                let Some(picture) = frame.texture.as_ref().map(|texture| texture.size) else {
                    return;
                };
                let [width, height] = fitted(picture, Vec2::new(room, art_height));
                if room > 0.0
                    && (frame.geometry.width != Size::Px(width)
                        || frame.geometry.height != Size::Px(height))
                {
                    frame.geometry.set_px(width, height);
                    // The picture can be see-through itself.
                    frame.style.color = CLEAR;
                }
            });
        });
        ui.child_of(dialog.footer, |ui| {
            save_button(ui, cx, &dialog, url, filename)
        });
    }
}

/// The largest size for `picture` in `room` that keeps its proportions.
fn fitted(picture: Vec2, room: Vec2) -> [f32; 2] {
    let scale = (room.x() / picture.x()).min(room.y() / picture.y());
    [picture.x() * scale, picture.y() * scale].map(f32::round)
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
    let (copy_cx, copy_url, copy_busy) = (cx.clone(), url.clone(), busy.clone());
    row(ui, |ui| {
        action(ui, tr("copy_image"), 148.0, move |ui| {
            if copy_busy.replace(true) {
                return;
            }
            replace(ui, notice, |ui| wrapped(ui, tr("artwork_preparing")));
            let busy = copy_busy.clone();
            copy(ui, &copy_cx, notice, copy_url.clone(), move |ui, result| {
                busy.set(false);
                replace(ui, notice, |ui| wrapped(ui, &copy_message(result)));
            });
        });
        action(ui, tr("save_as"), 148.0, move |ui| {
            if busy.replace(true) {
                return;
            }
            replace(ui, notice, |ui| wrapped(ui, tr("artwork_preparing")));
            let (url, filename, busy) = (url.clone(), filename.clone(), busy.clone());
            save(ui, &cx, notice, url, filename, move |ui, result| {
                busy.set(false);
                replace(ui, notice, |ui| {
                    if let Some(message) = save_message(result) {
                        wrapped(ui, &message);
                    }
                });
            });
        });
    });
}

fn save_message(result: Result<bool, String>) -> Option<String> {
    match result {
        Ok(true) => Some(tr("artwork_saved").into()),
        Ok(false) => None,
        Err(error) => Some(tr("artwork_save_error").replace("{error}", &error)),
    }
}

fn copy_message(result: Result<(), String>) -> String {
    match result {
        Ok(()) => tr("artwork_copied").into(),
        Err(error) => tr("artwork_copy_error").replace("{error}", &error),
    }
}

fn copy(
    ui: &mut Ui,
    cx: &Context,
    scope: NodeId,
    url: String,
    report: impl FnOnce(&mut Ui, Result<(), String>) + 'static,
) {
    cx.task(
        ui,
        scope,
        async move {
            let (bytes, _) = original(&IMAGE_CACHE, &url).await?;
            tokio::task::spawn_blocking(move || {
                let rgba = image::load_from_memory(&bytes)
                    .map_err(|error| error.to_string())?
                    .into_rgba8();
                Ok::<_, String>((rgba.width(), rgba.height(), rgba.into_raw()))
            })
            .await
            .map_err(|error| error.to_string())?
        },
        move |ui, result| {
            report(
                ui,
                result.and_then(|(width, height, rgba)| {
                    if yoru::clipboard::set_image(width, height, &rgba) {
                        Ok(())
                    } else {
                        Err(tr("artwork_clipboard_unavailable").into())
                    }
                }),
            )
        },
    );
}

fn save(
    ui: &mut Ui,
    cx: &Context,
    scope: NodeId,
    url: String,
    filename: String,
    report: impl FnOnce(&mut Ui, Result<bool, String>) + 'static,
) {
    cx.task(
        ui,
        scope,
        async move {
            let (bytes, format) = original(&IMAGE_CACHE, &url).await?;
            let extensions = format.extensions_str();
            let ext = extensions.first().ok_or(tr("artwork_unknown_extension"))?;
            let file = rfd::AsyncFileDialog::new()
                .set_title(tr("artwork_save_title"))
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
        report,
    );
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
            .map_err(|_| tr("artwork_download_timed_out"))?
            .map_err(|error| error.to_string())?,
    };
    let format = image::guess_format(&bytes).map_err(|_| tr("artwork_unknown_format"))?;
    Ok((bytes, format))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use zanui::backend::cache::storage::Storage;

    #[test]
    fn a_picture_fills_the_room_in_one_direction_only() {
        let room = Vec2::new(400.0, 600.0);
        assert_eq!(fitted(Vec2::new(200.0, 300.0), room), [400.0, 600.0]);
        assert_eq!(fitted(Vec2::new(200.0, 400.0), room), [300.0, 600.0]);
        assert_eq!(fitted(Vec2::new(1900.0, 400.0), room), [400.0, 84.0]);
    }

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
            image: Some("https://s4.anilist.co/poster.png".into()),
            ..Default::default()
        };
        assert!(Kind::Poster.url(&page).is_some());
        assert!(Kind::Banner.url(&page).is_none());
        page.banner = page.image.clone();
        assert!(Kind::Banner.url(&page).is_some());
        page.is_adult = Some(true);
        assert!(Kind::Poster.url(&page).is_none());
        assert!(Kind::Banner.url(&page).is_none());
    }
}
