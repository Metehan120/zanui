//! Bulk local chapter discovery for the catalog and Manual readers.

use std::{path::Path, sync::Arc};

use yoru::{Ui, utils::Size, widgets::ScrollArea};
use zanui::backend::chapters::{
    ChapterDiscovery, ChapterManga, ChapterStore, DiscoveryReport, scan_chapters,
};

use super::{Active, Gap, Reader, heading, label, row, store, theme, toolbar, tr};

impl Reader {
    pub(super) fn pick_discovery(&self, ui: &mut Ui) {
        self.work(
            ui,
            tr("manga_plugins_picking"),
            async {
                Ok(rfd::AsyncFileDialog::new()
                    .set_title(tr("rd_discovery_title"))
                    .pick_folder()
                    .await
                    .map(|folder| folder.path().to_path_buf()))
            },
            |r, ui, selected| {
                let Some(path) = selected else { return };
                r.0.borrow_mut().discovery = None;
                r.panel(ui);
                r.work(
                    ui,
                    tr("scanning_chapters"),
                    store::blocking(move || {
                        scan_title(&path).map_err(|e| {
                            tr("rd_discovery_failed").replace("{error}", &e.to_string())
                        })
                    }),
                    |r, ui, scan| {
                        let mut s = r.0.borrow_mut();
                        s.discovery = Some(Arc::new(scan));
                        s.discovery_conflicts = Arc::default();
                        s.browse = None;
                        drop(s);
                        // The preview belongs to the sources, wherever this was started.
                        r.show_sources(ui);
                    },
                );
            },
        );
    }

    pub(super) fn discovery_panel(&self, ui: &mut Ui, scan: &ChapterDiscovery) {
        let settings = self.0.borrow().cx.settings.clone();
        let preview = toolbar(ui, |ui| {
            heading(ui, tr("preview"));
            label(
                ui,
                &scan.root.join(&scan.title_directory).display().to_string(),
            );
            if scan.candidates.is_empty() {
                label(ui, tr("reader_no_chapters_found"));
            } else {
                label(ui, tr("rd_discovery_note"));
            }
            if !scan.candidates.is_empty() || !scan.conflicts.is_empty() {
                let s = self.0.borrow();
                ScrollArea::new(Size::Fill, Size::Px(150.0))
                    .gap(4.0)
                    .scroll_bar(true)
                    .build(ui, |ui| {
                        for conflict in &scan.conflicts {
                            conflict_label(ui, conflict);
                        }
                        for (chapter, candidate) in &scan.candidates {
                            let update = s
                                .manga
                                .as_ref()
                                .is_some_and(|manga| manga.chapters.contains_key(chapter));
                            let action = if update {
                                tr("rd_update_link")
                            } else {
                                tr("rd_new_link")
                            };
                            label(
                                ui,
                                &tr("rd_discovery_row")
                                    .replace("{chapter}", &chapter.to_string())
                                    .replace("{action}", action)
                                    .replace("{path}", &candidate.path.display().to_string()),
                            );
                        }
                    });
            }
            row(ui, |ui| {
                if !scan.candidates.is_empty() {
                    self.button(
                        ui,
                        tr("apply_discovered_chapters"),
                        195.0,
                        Self::apply_discovery,
                    );
                }
                self.button(ui, tr("discard_preview"), 126.0, |r, ui| {
                    let mut s = r.0.borrow_mut();
                    if s.work {
                        return;
                    }
                    s.discovery = None;
                    s.note.clear();
                    drop(s);
                    r.panel(ui);
                    r.status(ui);
                });
            });
        });
        super::super::motion::cover(ui, preview, &settings);
    }

    fn apply_discovery(&self, ui: &mut Ui) {
        let (media, title, total, scan, failures) = {
            let s = self.0.borrow();
            let (Some(manga), Some(scan)) = (&s.manga, &s.discovery) else {
                return;
            };
            if s.work || scan.candidates.is_empty() {
                return;
            }
            (
                s.media,
                manga.title.clone(),
                manga.total,
                scan.clone(),
                s.progress_failures.clone(),
            )
        };
        self.work(
            ui,
            tr("applying_discovery"),
            store::ordered(move || {
                if let Some(chapter) = failures.affected_by(&scan) {
                    return Err(
                        tr("rd_discovery_unsaved").replace("{chapter}", &chapter.to_string())
                    );
                }
                let store = media.store()?;
                commit_discovery(&store, media.key, title, total, &scan)
                    .map_err(|e| tr("rd_discovery_apply_failed").replace("{error}", &e.to_string()))
            }),
            |r, ui, (report, manga)| r.discovery_applied(ui, report, manga),
        );
    }

    fn discovery_applied(
        &self,
        ui: &mut Ui,
        mut report: DiscoveryReport,
        manga: Result<ChapterManga, String>,
    ) {
        // The backend can report the same conflict on both the preview and apply scans.
        report.conflicts.sort_unstable();
        report.conflicts.dedup();
        let mut note = tr("rd_discovery_applied")
            .replace("{added}", &report.added.len().to_string())
            .replace("{updated}", &report.reassociated.len().to_string());
        if !report.conflicts.is_empty() {
            note.push_str(
                &tr("rd_discovery_conflicts")
                    .replace("{count}", &report.conflicts.len().to_string()),
            );
        }
        {
            let mut s = self.0.borrow_mut();
            s.discovery = None;
            s.discovery_conflicts = report.conflicts.into();
        }
        match manga {
            Ok(manga) => {
                let (selected, removed) = {
                    let mut s = self.0.borrow_mut();
                    let wanted = match s.gap {
                        Some(Gap::Unlinked(chapter)) if manga.chapters.contains_key(&chapter) => {
                            Some(chapter)
                        }
                        _ => None,
                    };
                    let next = match &s.active {
                        _ if wanted.is_some() => (wanted, false),
                        Some(Active::Local { chapter, source }) => {
                            match manga.chapters.get(chapter) {
                                Some(current)
                                    if report.reassociated.contains(chapter)
                                        || !store::same_source(current, source) =>
                                {
                                    (Some(*chapter), false)
                                }
                                None => (first_added(&manga, &report.added), true),
                                _ => (None, false),
                            }
                        }
                        Some(Active::Online(_)) => (None, false),
                        None => (first_added(&manga, &report.added), false),
                    };
                    s.manga = Some(manga);
                    next
                };
                if let Some(chapter) = selected {
                    self.local_chapter(ui, chapter, None);
                } else if removed {
                    self.set_active(ui, None, 0);
                }
            }
            Err(error) => {
                note.push_str(&tr("rd_reload_failed").replace("{error}", &error.to_string()))
            }
        }
        self.0.borrow_mut().note = note;
        self.panel(ui);
    }
}

fn conflict_label(ui: &mut Ui, conflict: &str) {
    theme::text(&tr("rd_conflict").replace("{conflict}", conflict))
        .color(theme::gold())
        .build(ui);
}

pub(super) fn conflicts_panel(ui: &mut Ui, conflicts: &[String]) {
    label(ui, tr("rd_conflicts_heading"));
    ScrollArea::new(Size::Fill, Size::Px(80.0))
        .gap(4.0)
        .scroll_bar(true)
        .build(ui, |ui| {
            for conflict in conflicts {
                conflict_label(ui, conflict);
            }
        });
}

fn scan_title(path: &Path) -> Result<ChapterDiscovery, String> {
    let parent = path.parent().ok_or(tr("rd_folder_parent"))?;
    let name = path.file_name().ok_or(tr("rd_folder_named"))?;
    scan_chapters(parent, Path::new(name))
}

fn commit_discovery(
    store: &ChapterStore,
    id: i32,
    title: String,
    total: Option<u32>,
    scan: &ChapterDiscovery,
) -> Result<(DiscoveryReport, Result<ChapterManga, String>), String> {
    let report = store
        .update(|collection| {
            // A catalog title (or a Manual title without local links) can have metadata
            // in the reader before it has an entry in this chapter namespace.
            if !collection.entries.contains_key(&id) {
                collection.register(id, title, total)?;
            }
            collection.apply_discovery(id, scan)
        })
        .map_err(|e| e.to_string())?;
    let manga = store.load().and_then(|mut collection| {
        collection
            .entries
            .remove(&id)
            .ok_or_else(|| tr("rd_manga_missing").into())
    });
    Ok((report, manga))
}

fn first_added(manga: &ChapterManga, added: &[u32]) -> Option<u32> {
    added
        .iter()
        .copied()
        .find(|chapter| manga.chapters.contains_key(chapter))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write, path::PathBuf};
    use zanui::backend::local_manga::SourceKind;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let mut random = [0; 8];
            getrandom::fill(&mut random).unwrap();
            let path = std::env::temp_dir().join(format!(
                "zanui-yoru-scan-{:016x}",
                u64::from_ne_bytes(random)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn pages(path: &Path, count: usize) -> Vec<u8> {
        fs::create_dir_all(path).unwrap();
        let image = image::RgbImage::new(1, 1);
        for i in 0..count {
            image.save(path.join(format!("{i}.png"))).unwrap();
        }
        fs::read(path.join("0.png")).unwrap()
    }

    #[test]
    fn preview_is_read_only_and_apply_registers_in_the_selected_store() {
        let temp = Fixture::new();
        let title = temp.0.join("Series 20");
        let png = pages(&title.join("Chapter 0/raw"), 1);
        let mut cbz =
            zip::ZipWriter::new(fs::File::create(title.join("Series 20 - Chapter 2.CBZ")).unwrap());
        cbz.start_file("001.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        cbz.write_all(&png).unwrap();
        cbz.finish().unwrap();
        pages(&title.join("3"), 1);
        pages(&title.join("Chapter 3"), 1);

        let catalog = ChapterStore::at(temp.0.join("catalog.rkyv"));
        let manual = ChapterStore::at(temp.0.join("manual.rkyv"));
        let scan = scan_title(&title).unwrap();
        assert_eq!(scan.candidates.keys().copied().collect::<Vec<_>>(), [0, 2]);
        assert_eq!(scan.conflicts, ["Duplicate chapter number: 3"]);
        assert!(!catalog.path().exists());
        assert!(!manual.path().exists());

        for (target, other, name) in [
            (&manual, &catalog, "Manual title"),
            (&catalog, &manual, "Catalog title"),
        ] {
            let original = other.load().unwrap();
            let (report, manga) =
                commit_discovery(target, 1, name.into(), Some(20), &scan).unwrap();
            let manga = manga.unwrap();
            assert_eq!(report.added, [0, 2]);
            assert_eq!(first_added(&manga, &report.added), Some(0));
            assert_eq!(manga.title, name);
            assert_eq!(manga.total, Some(20));
            assert_eq!(manga.chapters[&0].source, SourceKind::Folder);
            assert_eq!(manga.chapters[&2].source, SourceKind::Cbz);
            assert!(!manga.chapters.contains_key(&3));
            assert_eq!(other.load().unwrap(), original);
        }
    }

    #[test]
    fn apply_keeps_saved_progress_and_skips_chapters_changed_since_preview() {
        let temp = Fixture::new();
        let title = temp.0.join("Series");
        pages(&title.join("1"), 2);
        pages(&title.join("2"), 1);
        let previous = temp.0.join("Previous link");
        pages(&previous, 3);
        let store = ChapterStore::at(temp.0.join("chapters.rkyv"));
        store
            .update(|collection| {
                collection.register(1, "Original title", None)?;
                collection.associate_chapter(1, 1, SourceKind::Folder, &previous)?;
                collection.set_page(1, 1, 2)
            })
            .unwrap();
        let scan = scan_title(&title).unwrap();
        fs::copy(title.join("2/0.png"), title.join("2/1.png")).unwrap();

        let (report, manga) =
            commit_discovery(&store, 1, "Stale title".into(), Some(5), &scan).unwrap();
        let manga = manga.unwrap();
        assert!(report.added.is_empty());
        assert_eq!(report.reassociated, [1]);
        assert_eq!(report.conflicts, ["Chapter 2 changed since scan"]);
        assert_eq!(manga.title, "Original title");
        assert_eq!(manga.chapters[&1].page, 1);
        assert!(!manga.chapters.contains_key(&2));
        assert!(previous.join("2.png").exists());
    }
}
