//! The page of a manual title. Its artwork and description are files that the egui frontend shares.

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::LazyLock,
};

use yoru::{
    NodeId, Ui,
    layout::StackLayout,
    utils::Size,
    widgets::{ScrollAreaHandle, TextInputStyle},
};
use zanui::{
    backend::library::{Entry, LibraryStore},
    persistence::replace_local_file,
};

use super::{
    Context, LIBRARY_IO, Route, Screen, Shelf, action, action_button, caption,
    collection::button_width, edit_button, editor, label, page_width, panel, row, storage_task,
};
use crate::yoru_frontend::{
    artwork::{MAX_FILE_BYTES, is_readable, read_file},
    catalog::styled_text_block,
    i18n::tr,
    modal, theme,
};

const MAX_DESCRIPTION_CHARS: usize = 8192;
const PROGRESS_WIDTH: f32 = 320.0;

#[derive(Clone, Copy)]
pub(super) enum Artwork {
    Poster,
    Banner,
}

impl Artwork {
    fn path(self, id: u32) -> Option<PathBuf> {
        Some(directory(id)?.join(match self {
            Self::Poster => "poster.image",
            Self::Banner => "banner.image",
        }))
    }

    /// The imported image of a title, if it has one.
    pub(super) fn existing(self, id: u32) -> Option<PathBuf> {
        self.path(id).filter(|path| path.is_file())
    }

    fn choose_label(self) -> &'static str {
        match self {
            Self::Poster => tr("manual_poster"),
            Self::Banner => tr("manual_banner"),
        }
    }

    /// The size in a page of the given width.
    fn size(self, page: f32) -> (f32, f32) {
        match self {
            Self::Poster => {
                let width = (page * 0.23).clamp(48.0, 150.0);
                (width, width * 1.4)
            }
            Self::Banner => (page, (page * 0.28).clamp(110.0, 280.0)),
        }
    }
}

fn directory(id: u32) -> Option<PathBuf> {
    static ROOT: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
        let store = LibraryStore::open_manual().ok()?;
        Some(store.path().with_file_name("manual_titles"))
    });
    Some(ROOT.as_ref()?.join(id.to_string()))
}

/// Copies an image the reader chose. A file that is no image leaves the previous one alone.
fn import(source: &Path, destination: &Path) -> Result<(), String> {
    let bytes = read_file(source, MAX_FILE_BYTES)?.ok_or(tr("manual_file_unavailable"))?;
    if !is_readable(&bytes) {
        return Err(tr("artwork_unknown_format").into());
    }
    replace_local_file(destination, &bytes).map_err(|error| error.to_string())
}

fn read_description(path: &Path) -> Result<String, String> {
    let bytes = read_file(path, MAX_DESCRIPTION_CHARS * 4)?.unwrap_or_default();
    String::from_utf8(bytes).map_err(|error| error.to_string())
}

fn save_description(path: &Path, text: &str) -> Result<(), String> {
    if text.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(tr("manual_file_too_large").into());
    }
    replace_local_file(path, text.as_bytes()).map_err(|error| error.to_string())
}

pub(in crate::yoru_frontend::workspace) fn mount(
    ui: &mut Ui,
    cx: &Context,
    area: ScrollAreaHandle,
    id: u32,
) {
    let screen = Screen {
        cx: cx.clone(),
        head: None,
        area,
        shelf: Shelf::Manual,
        filters: Default::default(),
        loading: Rc::default(),
    };
    storage_task(
        &LIBRARY_IO,
        ui,
        cx,
        area.root,
        move || {
            let entry = Shelf::Manual.load()?.entry(id).cloned();
            let entry = entry.ok_or(tr("lib_title_missing"))?;
            let folder = directory(id).ok_or(tr("manual_file_unavailable"))?;
            Ok((entry, read_description(&folder.join("description.txt"))))
        },
        move |ui, result| {
            area.add(ui, |ui| {
                back(ui, &screen.cx);
                match result {
                    Ok((entry, description)) => Page::mount(ui, screen, entry, description),
                    Err(error) => label(ui, &error),
                }
            });
        },
    );
}

fn back(ui: &mut Ui, cx: &Context) {
    let cx = cx.clone();
    let title = tr("manual_back_to_library");
    let width = button_width(ui, title);
    action(ui, title, width, move |ui| {
        cx.navigate(ui, Route::ManualLibrary);
    });
}

/// The description as typed, and whether it differs from the saved one.
#[derive(Default)]
struct Draft {
    text: RefCell<String>,
    dirty: Cell<bool>,
}

#[derive(Clone)]
struct Page {
    screen: Screen,
    entry: Rc<RefCell<Entry>>,
    /// The banner, the poster and what the library knows about the title.
    header: NodeId,
    artwork: NodeId,
    notice: NodeId,
    busy: Rc<Cell<bool>>,
}

impl Page {
    fn mount(ui: &mut Ui, screen: Screen, entry: Entry, description: Result<String, String>) {
        let id = entry.media_id;
        let header = ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(12.0),
            |_| {},
        );
        panel(ui, |ui| {
            let page = Page {
                screen,
                entry: Rc::new(RefCell::new(entry)),
                header,
                artwork: ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
                    |_| {},
                ),
                notice: editor::status_slot(ui),
                busy: Rc::default(),
            };
            page.draw(ui);
            page.description(ui, id, description);
        });
    }

    fn draw(&self, ui: &mut Ui) {
        self.draw_header(ui);
        ui.clear_children(self.artwork);
        ui.child_of(self.artwork, |ui| {
            for kind in [Artwork::Poster, Artwork::Banner] {
                self.artwork_controls(ui, kind);
            }
        });
    }

    fn draw_header(&self, ui: &mut Ui) {
        let entry = self.entry.borrow();
        let id = entry.media_id;
        ui.clear_children(self.header);
        ui.child_of(self.header, |ui| {
            self.image(ui, id, Artwork::Banner);
            ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Auto).gap(16.0),
                |ui| {
                    self.image(ui, id, Artwork::Poster);
                    ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
                        |ui| {
                            styled_text_block(ui, &entry.title, 26.0, |text| text.bold());
                            caption(
                                ui,
                                if entry.is_manga() {
                                    tr("collection_manga")
                                } else {
                                    tr("anime")
                                },
                            );
                            ui.stack(
                                StackLayout::vertical(Size::Px(PROGRESS_WIDTH), Size::Auto)
                                    .gap(8.0),
                                |ui| {
                                    self.screen.status_and_score(ui, &entry);
                                    self.screen.progress(ui, &entry);
                                },
                            );
                            self.buttons(ui, &entry);
                        },
                    );
                },
            );
        });
    }

    fn image(&self, ui: &mut Ui, id: u32, kind: Artwork) {
        let Some(path) = kind.existing(id) else {
            return;
        };
        let (width, height) = kind.size(page_width(ui));
        let image = self.screen.cx.local_artwork(ui, path, width, height);
        ui.on_update(image, move |ui, image| {
            let (width, height) = kind.size(page_width(ui));
            let (width, height) = (Size::Px(width), Size::Px(height));
            if let Some(mut frame) = ui.frame_mut(image)
                && (frame.geometry.width, frame.geometry.height) != (width, height)
            {
                frame.geometry.width = width;
                frame.geometry.height = height;
            }
        });
    }

    fn buttons(&self, ui: &mut Ui, entry: &Entry) {
        let id = entry.media_id;
        row(ui, |ui| {
            if entry.is_manga() {
                let cx = self.screen.cx.clone();
                let title = tr("read_local_manga");
                modal::primary(title, button_width(ui, title))
                    .on_click(move |ui| cx.navigate(ui, Route::ManualReader(id)))
                    .build(ui);
            }
            let page = self.clone();
            let editor = editor::Editor {
                cx: self.screen.cx.clone(),
                shelf: Shelf::Manual,
                saved: Rc::new(move |ui, library, _| match library.entry(id) {
                    Some(entry) => {
                        page.entry.replace(entry.clone());
                        // The description below may hold text that is not saved yet.
                        page.draw_header(ui);
                    }
                    None => page.screen.cx.navigate(ui, Route::ManualLibrary),
                }),
            };
            let title = tr("edit");
            let width = button_width(ui, title);
            edit_button(ui, editor, entry, title, width, false);
        });
    }

    fn artwork_controls(&self, ui: &mut Ui, kind: Artwork) {
        let id = self.entry.borrow().media_id;
        row(ui, |ui| {
            let page = self.clone();
            let title = kind.choose_label();
            let width = button_width(ui, title);
            action(ui, title, width, move |ui| page.choose(ui, id, kind));
            if kind.existing(id).is_some() {
                let page = self.clone();
                let title = tr("manual_remove_artwork");
                let width = button_width(ui, title);
                action(ui, title, width, move |ui| {
                    if !page.busy.get() {
                        page.change(ui, id, kind, |path| {
                            std::fs::remove_file(path).map_err(|error| error.to_string())
                        });
                    }
                });
            }
        });
    }

    fn choose(&self, ui: &mut Ui, id: u32, kind: Artwork) {
        if self.busy.replace(true) {
            return;
        }
        editor::message(ui, self.notice, "");
        let page = self.clone();
        self.screen.cx.task(
            ui,
            self.notice,
            async move {
                let file = rfd::AsyncFileDialog::new()
                    .set_title(kind.choose_label())
                    .add_filter("Images", &["jpg", "jpeg", "png", "webp", "gif"])
                    .pick_file()
                    .await?;
                Some(file.path().to_owned())
            },
            move |ui, source| {
                page.busy.set(false);
                if let Some(source) = source {
                    page.change(ui, id, kind, move |path| import(&source, path));
                }
            },
        );
    }

    /// Changes an image file and shows the result.
    fn change(
        &self,
        ui: &mut Ui,
        id: u32,
        kind: Artwork,
        work: impl FnOnce(&Path) -> Result<(), String> + Send + 'static,
    ) {
        self.busy.set(true);
        editor::message(ui, self.notice, tr("lib_saving"));
        let page = self.clone();
        storage_task(
            &LIBRARY_IO,
            ui,
            &self.screen.cx,
            self.notice,
            move || work(&kind.path(id).ok_or(tr("manual_file_unavailable"))?),
            move |ui, result| {
                page.busy.set(false);
                editor::message(ui, page.notice, result.as_ref().err().map_or("", |e| e));
                if result.is_ok() {
                    page.draw(ui);
                }
            },
        );
    }

    fn description(&self, ui: &mut Ui, id: u32, saved: Result<String, String>) {
        caption(ui, tr("synopsis"));
        let width = |ui: &Ui| page_width(ui) - 24.0;
        let field = theme::input(width(ui))
            .multiline(true)
            .placeholder(tr("no_description_available_yet"))
            .style(TextInputStyle {
                height: 130.0,
                ..theme::input_style()
            })
            .build(ui);
        match &saved {
            Ok(text) => field.set_text(ui, text),
            Err(error) => editor::message(ui, self.notice, error),
        }
        let save = editor::status_slot(ui);
        let draft = Rc::new(Draft::default());
        self.save_button(ui, save, id, &draft);
        let page = self.clone();
        field.set_on_change(move |ui, text| {
            draft.text.replace(text.to_owned());
            if !draft.dirty.replace(true) {
                page.save_button(ui, save, id, &draft);
            }
        });
        let mut last = width(ui);
        crate::yoru_frontend::page::watch(ui, save, move |ui, _| {
            let next = width(ui);
            if next != last {
                last = next;
                field.set_width(ui, next);
            }
        });
    }

    fn save_button(&self, ui: &mut Ui, slot: NodeId, id: u32, draft: &Rc<Draft>) {
        ui.clear_children(slot);
        ui.child_of(slot, |ui| {
            let title = tr("manual_save_description");
            let width = button_width(ui, title);
            if !draft.dirty.get() {
                action_button(title, width).disabled().build(ui);
                return;
            }
            let (page, draft) = (self.clone(), draft.clone());
            modal::primary(title, width)
                .on_click(move |ui| {
                    if !page.busy.replace(true) {
                        page.save(ui, slot, id, &draft);
                    }
                })
                .build(ui);
        });
    }

    fn save(&self, ui: &mut Ui, slot: NodeId, id: u32, draft: &Rc<Draft>) {
        editor::message(ui, self.notice, tr("lib_saving"));
        let text = draft.text.borrow().clone();
        let written = text.clone();
        let (page, draft) = (self.clone(), draft.clone());
        storage_task(
            &LIBRARY_IO,
            ui,
            &self.screen.cx,
            self.notice,
            move || {
                let folder = directory(id).ok_or(tr("manual_file_unavailable"))?;
                save_description(&folder.join("description.txt"), &written)
            },
            move |ui, result| {
                page.busy.set(false);
                match result {
                    Ok(()) => {
                        editor::message(ui, page.notice, tr("editor_changes_saved"));
                        // The reader may have typed on while the file was written.
                        draft.dirty.set(*draft.text.borrow() != text);
                        page.save_button(ui, slot, id, &draft);
                    }
                    Err(error) => editor::message(ui, page.notice, &error),
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> PathBuf {
        let mut nonce = [0_u8; 8];
        getrandom::fill(&mut nonce).unwrap();
        let name = format!("zanui-yoru-manual-{}", u64::from_ne_bytes(nonce));
        let root = std::env::temp_dir().join(name);
        std::fs::create_dir(&root).unwrap();
        root
    }

    #[test]
    fn imports_are_copies_and_a_bad_file_keeps_the_previous_image() {
        let root = folder();
        let (source, poster) = (root.join("a.png"), root.join("1/poster.image"));
        image::RgbaImage::from_pixel(2, 3, image::Rgba([12, 34, 56, 255]))
            .save(&source)
            .unwrap();
        import(&source, &poster).unwrap();
        let copy = std::fs::read(&poster).unwrap();
        assert!(is_readable(&copy));
        std::fs::write(&source, "not an image").unwrap();
        assert!(import(&source, &poster).is_err());
        std::fs::remove_file(&source).unwrap();
        assert!(import(&source, &poster).is_err());
        assert_eq!(std::fs::read(&poster).unwrap(), copy);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn descriptions_round_trip_and_are_limited() {
        let root = folder();
        let path = root.join("1/description.txt");
        assert_eq!(read_description(&path).unwrap(), "");
        let longest = "説".repeat(MAX_DESCRIPTION_CHARS);
        save_description(&path, &longest).unwrap();
        assert!(save_description(&path, &format!("{longest}x")).is_err());
        assert_eq!(read_description(&path).unwrap(), longest);
        std::fs::remove_dir_all(root).unwrap();
    }
}
