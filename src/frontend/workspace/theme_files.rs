use super::{
    Message, Workspace,
    file_dialog::{choose_json, run_json_job},
};
use crate::frontend::i18n::tr;
use crate::frontend::{MUTED, widgets::secondary};
use eframe::egui::{self, RichText};
use std::{io::Read, path::Path};
use zanui::{
    backend::settings::ThemePalette,
    persistence::{json_payload, open_regular_import, seal_json, write_json_export},
};

const MAX_THEME_BYTES: u64 = 64 * 1024;
const COLOR_FIELDS: [&str; 9] = [
    "background",
    "sidebar",
    "surface",
    "text",
    "muted",
    "accent",
    "logo",
    "border",
    "gold",
];

#[derive(Default)]
pub(super) struct ThemeFiles {
    pub(super) path: String,
    pub(super) busy: bool,
    pub(super) notice: Option<String>,
}

impl Workspace {
    /// File actions never change the palette synchronously; the import message handler applies it.
    pub(super) fn theme_file_controls(&mut self, ui: &mut egui::Ui) -> bool {
        ui.add_space(10.0);
        if !self.theme_files.path.is_empty() {
            ui.label(RichText::new(tr!(last_selected_theme_file)).strong());
            ui.add(egui::Label::new(&self.theme_files.path).wrap());
        }
        ui.add_enabled_ui(!self.theme_files.busy, |ui| {
            ui.horizontal_wrapped(|ui| {
                if secondary(ui, tr!(load_theme_json)).clicked() {
                    self.start_theme_file(ui.ctx(), true);
                }
                if secondary(ui, tr!(export_theme_json)).clicked() {
                    self.start_theme_file(ui.ctx(), false);
                }
                if secondary(ui, tr!(copy_theme_json)).clicked() {
                    match palette_json(&self.theme_palette) {
                        Ok(json) => {
                            ui.ctx().copy_text(seal_json(&json));
                            self.theme_files.notice =
                                Some(tr!(theme_json_copied_to_clipboard).into());
                        }
                        Err(error) => {
                            self.notifications.push(tr!(theme_error), error.clone());
                            self.theme_files.notice = Some(error);
                        }
                    }
                }
            });
        });
        if self.theme_files.busy {
            ui.add(egui::Spinner::new().size(16.0));
        }
        ui.label(
            RichText::new(tr!(palette_colors_only_no_settings_or_credentials))
                .small()
                .color(MUTED()),
        );
        if let Some(notice) = &self.theme_files.notice {
            ui.label(RichText::new(notice).small().color(MUTED()));
        }
        false
    }

    fn start_theme_file(&mut self, ctx: &egui::Context, import: bool) {
        if self.theme_files.busy {
            return;
        }
        let previous_path = self.theme_files.path.clone();
        self.theme_files.busy = true;
        self.theme_files.notice = None;
        let palette = self.theme_palette;
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        self.runtime.spawn(async move {
            let title = if import {
                tr!(load_theme_json)
            } else {
                tr!(export_theme_json)
            };
            run_json_job(
                choose_json(import, &previous_path, "zanui-theme.json", title),
                &sender,
                &ctx,
                Message::ThemeDialogCancelled,
                Message::ThemePathSelected,
                move |path| {
                    if import {
                        Message::ThemeImported(read_theme(&path))
                    } else {
                        Message::ThemeExported(write_theme(&path, &palette))
                    }
                },
                |error| {
                    let error = tr!(theme_file_task_failed_error; error = error);
                    if import {
                        Message::ThemeImported(Err(error))
                    } else {
                        Message::ThemeExported(Err(error))
                    }
                },
            )
            .await;
        });
    }
}

fn palette_json(palette: &ThemePalette) -> Result<String, String> {
    serde_json::to_string_pretty(palette)
        .map_err(|error| tr!(could_not_encode_theme_palette_error; error = error))
}

fn parse_palette(bytes: &[u8]) -> Result<ThemePalette, String> {
    if bytes.len() as u64 > MAX_THEME_BYTES {
        return Err(tr!(theme_file_exceeds_the_64_kib_size).into());
    }
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| tr!(invalid_theme_json_error; error = error))?;
    let object = value
        .as_object()
        .ok_or_else(|| tr!(theme_json_must_be_a_palette_object).to_string())?;
    if object.is_empty()
        || !object
            .keys()
            .any(|key| COLOR_FIELDS.contains(&key.as_str()))
    {
        return Err(tr!(theme_json_must_contain_at_least_one).into());
    }
    if let Some(key) = object
        .keys()
        .find(|key| !COLOR_FIELDS.contains(&key.as_str()))
    {
        return Err(tr!(unknown_theme_palette_field_key; key = key));
    }

    serde_json::from_value(value).map_err(|error| tr!(invalid_theme_palette_error; error = error))
}

fn read_theme(path: &Path) -> Result<ThemePalette, String> {
    let file = open_regular_import(path)
        .map_err(|error| tr!(could_not_open_theme_file_error; error = error))?;
    let opened = file
        .metadata()
        .map_err(|error| tr!(could_not_inspect_open_theme_file_error; error = error))?;
    if opened.len() > MAX_THEME_BYTES {
        return Err(tr!(theme_file_exceeds_the_64_kib_size).into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_THEME_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| tr!(could_not_read_theme_file_error; error = error))?;
    if bytes.len() as u64 > MAX_THEME_BYTES {
        return Err(tr!(theme_file_exceeds_the_64_kib_size).into());
    }
    parse_palette(json_payload(&bytes)?)
}

fn write_theme(path: &Path, palette: &ThemePalette) -> Result<(), String> {
    let json = seal_json(&palette_json(palette)?);
    write_json_export(path, &json, MAX_THEME_BYTES).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            tr!(could_not_create_theme_file_existing_files; error = error)
        } else {
            tr!(could_not_write_theme_file_error; error = error)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    static SEQUENCE: AtomicU64 = AtomicU64::new(0);

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "zanui-theme-files-{}-{nonce}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn default_state_is_idle() {
        let state = ThemeFiles::default();
        assert!(state.path.is_empty());
        assert!(!state.busy);
        assert!(state.notice.is_none());
    }

    #[test]
    fn file_roundtrip_preserves_all_colors_alpha_and_independent_logo() {
        let directory = TestDirectory::new();
        let path = directory.file("theme.json");
        let mut palette = ThemePalette::light();
        palette.background = [1, 2, 3, 0];
        palette.accent = [4, 5, 6, 128];
        palette.logo = [7, 8, 9, 47];
        write_theme(&path, &palette).unwrap();
        assert_eq!(read_theme(&path).unwrap(), palette);
        let bytes = fs::read(&path).unwrap();
        let value: serde_json::Value =
            serde_json::from_slice(json_payload(&bytes).unwrap()).unwrap();
        let object = value.as_object().unwrap();
        assert_eq!(object.len(), COLOR_FIELDS.len());
        assert!(
            object
                .keys()
                .all(|key| COLOR_FIELDS.contains(&key.as_str()))
        );
        for alpha in [0, 1, 127, 128, 254, 255] {
            palette.logo[3] = alpha;
            assert_eq!(
                parse_palette(palette_json(&palette).unwrap().as_bytes()).unwrap(),
                palette
            );
        }
    }

    #[test]
    fn import_rejects_unsigned_and_modified_palettes() {
        let directory = TestDirectory::new();
        let path = directory.file("theme.json");
        let unsigned = r#"{"accent":[1,2,3,47]}"#;
        fs::write(&path, unsigned).unwrap();
        assert!(read_theme(&path).is_err());
        let modified = seal_json(unsigned).replace("3,47", "3,48");
        fs::write(&path, modified).unwrap();
        assert!(read_theme(&path).unwrap_err().contains("checksum mismatch"));
    }

    #[test]
    fn partial_rgba_palette_defaults_omitted_colors() {
        let parsed = parse_palette(br#"{"accent":[1,2,3,47]}"#).unwrap();
        assert_eq!(
            parsed,
            ThemePalette {
                accent: [1, 2, 3, 47],
                ..ThemePalette::default()
            }
        );
    }

    #[test]
    fn rejects_legacy_rgb_arrays_for_every_color() {
        for field in COLOR_FIELDS {
            let bytes = serde_json::to_vec(&serde_json::json!({ field: [10, 20, 30] })).unwrap();
            assert!(parse_palette(&bytes).is_err(), "{field}");
        }
    }

    #[test]
    fn rejects_invalid_unrelated_and_mixed_documents() {
        for bytes in [
            b"".as_slice(),
            b"{",
            b"{}",
            b"null",
            b"[]",
            br#"{"theme_palette":{"accent":[1,2,3,255]}}"#,
            br#"{"interface_scale":1.2}"#,
            br#"{"access_token":"secret"}"#,
            br#"{"accent":[1,2,3,255],"access_token":"secret"}"#,
            br#"{"accent":null}"#,
            br#"{"accent":[256,0,0,255]}"#,
            br#"{"accent":[-1,0,0,255]}"#,
            br#"{"accent":[1,2]}"#,
            br#"{"accent":[1,2,3,4,5]}"#,
            br#"{"accent":[1,2,3,255],"logo":[0,0,0,999]}"#,
            br#"{"accent":[1,2,3,255]} trailing"#,
            b"\xff",
        ] {
            assert!(parse_palette(bytes).is_err(), "{bytes:?}");
        }
    }

    #[test]
    fn import_enforces_size_limit_including_valid_json_with_padding() {
        let directory = TestDirectory::new();
        let path = directory.file("theme.json");
        let mut bytes = seal_json(r#"{"accent":[1,2,3,255]}"#).into_bytes();
        bytes.resize(MAX_THEME_BYTES as usize, b' ');
        fs::write(&path, &bytes).unwrap();
        assert!(read_theme(&path).is_ok());
        bytes.push(b' ');
        fs::write(&path, &bytes).unwrap();
        assert!(read_theme(&path).unwrap_err().contains("64 KiB"));
        assert!(parse_palette(&bytes).unwrap_err().contains("64 KiB"));
    }

    #[test]
    fn export_never_overwrites_and_import_rejects_missing_or_directory() {
        let directory = TestDirectory::new();
        let path = directory.file("existing.json");
        let original = b"keep this file unchanged";
        fs::write(&path, original).unwrap();
        assert!(write_theme(&path, &ThemePalette::default()).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(read_theme(&directory.0).is_err());
        assert!(write_theme(&directory.0, &ThemePalette::default()).is_err());
        assert!(read_theme(&directory.file("missing.json")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_and_dangling_symlinks() {
        use std::os::unix::fs::symlink;
        let directory = TestDirectory::new();
        let target = directory.file("target.json");
        write_theme(&target, &ThemePalette::default()).unwrap();
        let original = fs::read(&target).unwrap();
        let link = directory.file("link.json");
        symlink(&target, &link).unwrap();
        assert!(read_theme(&link).is_err());
        assert!(write_theme(&link, &ThemePalette::light()).is_err());
        assert_eq!(fs::read(&target).unwrap(), original);
        let missing = directory.file("missing.json");
        let dangling = directory.file("dangling.json");
        symlink(&missing, &dangling).unwrap();
        assert!(read_theme(&dangling).is_err());
        assert!(write_theme(&dangling, &ThemePalette::default()).is_err());
        assert!(!missing.exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rejects_fifo_without_opening_or_waiting_for_a_writer() {
        let directory = TestDirectory::new();
        let fifo = directory.file("fifo");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        assert!(read_theme(&fifo).is_err());
        assert!(write_theme(&fifo, &ThemePalette::default()).is_err());
    }
}
