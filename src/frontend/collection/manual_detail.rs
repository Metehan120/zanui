use std::{
    collections::HashMap,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
};

use eframe::egui;
use zanui::backend::library::Entry;
use zanui::persistence::{open_regular_import, replace_local_file};

use crate::frontend::{
    i18n::tr,
    images::decode_local_art,
    primary,
    widgets::{contextual_panel, secondary},
};

const MAX_ART_BYTES: usize = 16 * 1024 * 1024;
const MAX_DESCRIPTION_CHARS: usize = 8192;

#[derive(Clone, Copy)]
enum Artwork {
    Poster,
    Banner,
}

impl Artwork {
    fn file(self) -> &'static str {
        match self {
            Self::Poster => "poster.image",
            Self::Banner => "banner.image",
        }
    }
    fn edge(self) -> u32 {
        match self {
            Self::Poster => 512,
            Self::Banner => 1280,
        }
    }
}

fn read(path: &Path, limit: usize) -> Result<Option<Vec<u8>>, String> {
    let file = match open_regular_import(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let mut bytes = Vec::new();
    file.take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err(tr!(manual_file_too_large).into());
    }
    Ok(Some(bytes))
}

fn artwork_image(bytes: &[u8], kind: Artwork) -> Result<egui::ColorImage, String> {
    decode_local_art(bytes, kind.edge()).map(|(image, _)| image)
}

fn import_artwork(source: &Path, path: &Path, kind: Artwork) -> Result<(), String> {
    let bytes =
        read(source, MAX_ART_BYTES)?.ok_or_else(|| tr!(manual_file_unavailable).to_owned())?;
    artwork_image(&bytes, kind)?;
    replace_local_file(path, &bytes).map_err(|error| error.to_string())
}

#[derive(Clone)]
pub(super) struct ManualArt {
    root: PathBuf,
    cache: Arc<Mutex<ArtCache>>,
}

#[derive(Default)]
struct ArtCache {
    slots: HashMap<PathBuf, (u64, ArtSlot)>,
    turn: u64,
}

enum ArtSlot {
    Loading(mpsc::Receiver<Option<egui::ColorImage>>),
    Ready(Option<egui::TextureHandle>),
}

fn art_context_id() -> egui::Id {
    egui::Id::unique("manual-library-artwork")
}

impl ManualArt {
    pub(super) fn new(root: PathBuf) -> Self {
        Self {
            root,
            cache: Default::default(),
        }
    }

    pub(super) fn prepare(&self, ctx: &egui::Context) {
        ctx.data_mut(|data| data.insert_temp(art_context_id(), self.clone()));
    }

    fn dir(&self, id: u32) -> PathBuf {
        self.root.join(id.to_string())
    }

    fn invalidate(&self, path: &Path) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.slots.remove(path);
        }
    }

    fn texture(
        &self,
        ctx: &egui::Context,
        path: PathBuf,
        kind: Artwork,
    ) -> Option<egui::TextureHandle> {
        let mut cache = self.cache.lock().ok()?;
        cache.turn = cache.turn.wrapping_add(1);
        let turn = cache.turn;
        if let Some((last, slot)) = cache.slots.get_mut(&path) {
            *last = turn;
            if let ArtSlot::Loading(receiver) = slot {
                let data = match receiver.try_recv() {
                    Ok(data) => data,
                    Err(mpsc::TryRecvError::Disconnected) => None,
                    Err(mpsc::TryRecvError::Empty) => return None,
                };
                *slot = ArtSlot::Ready(data.map(|image| {
                    ctx.load_texture("manual-artwork", image, egui::TextureOptions::LINEAR)
                }));
            }
            if let ArtSlot::Ready(texture) = slot {
                return texture.clone();
            }
            return None;
        }
        // Poll completed offscreen slots before counting live workers, so a
        // fast scroll cannot leave the cache stuck waiting for old cards.
        for (_, slot) in cache.slots.values_mut() {
            if let ArtSlot::Loading(receiver) = slot {
                match receiver.try_recv() {
                    Ok(data) => {
                        *slot = ArtSlot::Ready(data.map(|image| {
                            ctx.load_texture("manual-artwork", image, egui::TextureOptions::LINEAR)
                        }))
                    }
                    Err(mpsc::TryRecvError::Disconnected) => *slot = ArtSlot::Ready(None),
                    Err(mpsc::TryRecvError::Empty) => {}
                }
            }
        }
        if cache
            .slots
            .values()
            .filter(|(_, slot)| matches!(slot, ArtSlot::Loading(_)))
            .count()
            >= 4
        {
            return None;
        }
        if cache.slots.len() >= 24 {
            let oldest = cache
                .slots
                .iter()
                .filter(|(_, (_, slot))| matches!(slot, ArtSlot::Ready(_)))
                .min_by_key(|(_, (last, _))| *last)
                .map(|(path, _)| path.clone())?;
            cache.slots.remove(&oldest);
        }
        if path.symlink_metadata().is_err() {
            cache.slots.insert(path, (turn, ArtSlot::Ready(None)));
            return None;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let file = path.clone();
        if std::thread::Builder::new()
            .name("manual-artwork".into())
            .spawn(move || {
                let image = read(&file, MAX_ART_BYTES)
                    .ok()
                    .flatten()
                    .and_then(|bytes| artwork_image(&bytes, kind).ok());
                let _ = tx.send(image);
                ctx.request_repaint();
            })
            .is_ok()
        {
            cache.slots.insert(path, (turn, ArtSlot::Loading(rx)));
        }
        None
    }

    fn paint(&self, ui: &mut egui::Ui, id: u32, kind: Artwork, size: egui::Vec2) -> bool {
        let Some(texture) = self.texture(ui.ctx(), self.dir(id).join(kind.file()), kind) else {
            return false;
        };
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let source = texture.resolution_vec2();
        let scale = (size.x / source.x).max(size.y / source.y);
        let half_uv = 0.5 * size / (source * scale);
        let uv = egui::Rect::from_center_size(egui::pos2(0.5, 0.5), 2.0 * half_uv);
        egui::Image::from_texture((texture.id(), source))
            .uv(uv)
            .corner_radius(10)
            .paint_at(ui, rect);
        true
    }
}

pub(super) fn paint_poster(ui: &mut egui::Ui, id: u32, size: egui::Vec2) -> bool {
    let art = ui
        .ctx()
        .data(|data| data.get_temp::<ManualArt>(art_context_id()));
    art.is_some_and(|art| art.paint(ui, id, Artwork::Poster, size))
}

#[derive(Default)]
pub(super) struct Details {
    id: Option<u32>,
    description: String,
    dirty: bool,
    error: Option<String>,
    picker: Option<mpsc::Receiver<(PathBuf, Result<bool, String>)>>,
}

#[derive(Default)]
pub(super) struct DetailAction {
    pub(super) edit: bool,
    pub(super) read: bool,
}

impl Details {
    fn refresh(&mut self, id: u32, file: &Path) {
        self.id = Some(id);
        self.dirty = false;
        self.description.clear();
        self.error = None;
        match read(file, MAX_DESCRIPTION_CHARS * 4).and_then(|data| {
            data.map(String::from_utf8)
                .transpose()
                .map_err(|error| error.to_string())
        }) {
            Ok(Some(text)) => self.description = text,
            Ok(None) => {}
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        entry: &Entry,
        art: &ManualArt,
        runtime: &tokio::runtime::Handle,
    ) -> DetailAction {
        let dir = art.dir(entry.media_id);
        let description = dir.join("description.txt");
        if self.id != Some(entry.media_id) {
            self.refresh(entry.media_id, &description);
        }
        if let Some(result) = self.picker.as_ref().map(|receiver| receiver.try_recv()) {
            match result {
                Ok((path, result)) => {
                    self.picker = None;
                    match result {
                        Ok(true) => art.invalidate(&path),
                        Ok(false) => {}
                        Err(error) => self.error = Some(error),
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.picker = None;
                    self.error = Some(tr!(file_picker_stopped_unexpectedly).into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        let mut action = DetailAction::default();
        let width = ui.available_width().max(1.0);
        art.paint(
            ui,
            entry.media_id,
            Artwork::Banner,
            egui::vec2(width, (width * 0.28).clamp(110.0, 280.0)),
        );
        ui.horizontal_top(|ui| {
            let poster_width = (width * 0.23).clamp(48.0, 150.0);
            if width >= 220.0 {
                art.paint(
                    ui,
                    entry.media_id,
                    Artwork::Poster,
                    egui::vec2(poster_width, poster_width * 1.4),
                );
            }
            ui.vertical(|ui| {
                ui.add(egui::Label::new(egui::RichText::new(&entry.title).heading()).wrap());
                ui.label(if entry.is_manga() {
                    tr!(collection_manga)
                } else {
                    tr!(anime)
                });
                ui.horizontal_wrapped(|ui| {
                    if entry.is_manga() {
                        action.read = primary(ui, tr!(read_local_manga)).clicked();
                    }
                    action.edit = secondary(ui, tr!(edit)).clicked();
                });
            });
        });
        ui.add_space(12.0);
        contextual_panel(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            for (kind, label) in [
                (Artwork::Poster, tr!(manual_poster)),
                (Artwork::Banner, tr!(manual_banner)),
            ] {
                let path = dir.join(kind.file());
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled_ui(self.picker.is_none(), |ui| secondary(ui, label))
                        .inner
                        .clicked()
                    {
                        self.pick(ui.ctx(), runtime, path.clone(), kind, label);
                    }
                    if path.is_file()
                        && ui
                            .add_enabled_ui(self.picker.is_none(), |ui| {
                                secondary(ui, tr!(manual_remove_artwork))
                            })
                            .inner
                            .clicked()
                    {
                        match std::fs::remove_file(&path) {
                            Ok(()) => art.invalidate(&path),
                            Err(error) => self.error = Some(error.to_string()),
                        }
                    }
                });
            }
            if self.picker.is_some() {
                ui.spinner();
            }
            ui.label(tr!(synopsis));
            self.dirty |= ui
                .add(
                    egui::TextEdit::multiline(&mut self.description)
                        .desired_width(f32::INFINITY)
                        .desired_rows(5)
                        .char_limit(MAX_DESCRIPTION_CHARS)
                        .hint_text(tr!(no_description_available_yet)),
                )
                .changed();
            if ui
                .add_enabled_ui(self.dirty, |ui| primary(ui, tr!(manual_save_description)))
                .inner
                .clicked()
            {
                match replace_local_file(&description, self.description.as_bytes()) {
                    Ok(()) => {
                        self.dirty = false;
                        self.error = None;
                    }
                    Err(error) => self.error = Some(error.to_string()),
                }
            }
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
        });
        action
    }

    fn pick(
        &mut self,
        ctx: &egui::Context,
        runtime: &tokio::runtime::Handle,
        path: PathBuf,
        kind: Artwork,
        title: &'static str,
    ) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.error = None;
        self.picker = Some(rx);
        runtime.spawn(async move {
            let result = if let Some(file) = rfd::AsyncFileDialog::new()
                .set_title(title)
                .add_filter("Images", &["jpg", "jpeg", "png", "webp", "gif"])
                .pick_file()
                .await
            {
                let source = file.path().to_path_buf();
                let destination = path.clone();
                tokio::task::spawn_blocking(move || import_artwork(&source, &destination, kind))
                    .await
                    .map_err(|error| error.to_string())
                    .and_then(|result| result)
                    .map(|()| true)
            } else {
                Ok(false)
            };
            let _ = tx.send((path, result));
            ctx.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_artwork_is_a_private_copy_and_bad_imports_keep_the_previous_image() {
        let mut nonce = [0_u8; 8];
        getrandom::fill(&mut nonce).unwrap();
        let root =
            std::env::temp_dir().join(format!("zanui-manual-art-{}", u64::from_ne_bytes(nonce)));
        std::fs::create_dir(&root).unwrap();
        let source = root.join("source.png");
        image::RgbaImage::from_pixel(2, 3, image::Rgba([12, 34, 56, 255]))
            .save(&source)
            .unwrap();
        let art = ManualArt::new(root.join("manual"));
        let id = i32::MAX as u32 + 1;
        let destination = art.dir(id).join(Artwork::Poster.file());
        import_artwork(&source, &destination, Artwork::Poster).unwrap();
        std::fs::write(&source, "not an image").unwrap();
        assert!(import_artwork(&source, &destination, Artwork::Poster).is_err());
        std::fs::remove_file(source).unwrap();
        let imported = read(&destination, MAX_ART_BYTES).unwrap().unwrap();
        assert_eq!(
            artwork_image(&imported, Artwork::Poster)
                .unwrap()
                .resolution(),
            [2, 3]
        );
        assert!(!art.dir(id + 1).exists());
        let description = art.dir(id).join("description.txt");
        replace_local_file(&description, b"Working notes").unwrap();
        let mut details = Details::default();
        details.refresh(id, &description);
        assert_eq!(details.description, "Working notes");
        assert!(!details.dirty);
        std::fs::remove_dir_all(root).unwrap();
    }
}
