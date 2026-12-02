use super::Message;
use crate::frontend::i18n::tr;
use eframe::egui;
use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::mpsc,
};

/// Native Windows/macOS dialogs; the desktop portal supplies the Linux picker.
/// Construct and await only in response to an explicit user action.
pub(super) async fn choose_json(
    import: bool,
    previous_path: &str,
    default_name: &str,
    title: &str,
) -> Option<PathBuf> {
    let (directory, filename) = initial_location(previous_path, default_name);
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_title(title)
        .add_filter(tr!(json_files), &["json"])
        .set_file_name(filename);
    if let Some(directory) = directory {
        dialog = dialog.set_directory(directory);
    }
    let selected = if import {
        dialog.pick_file().await
    } else {
        dialog.save_file().await
    };
    selected.map(|file| file.path().to_path_buf())
}

pub(super) async fn run_json_job(
    selection: impl Future<Output = Option<PathBuf>>,
    sender: &mpsc::Sender<Message>,
    ctx: &egui::Context,
    cancelled: Message,
    path_selected: impl FnOnce(String) -> Message,
    work: impl FnOnce(PathBuf) -> Message + Send + 'static,
    join_error: impl FnOnce(tokio::task::JoinError) -> Message,
) {
    let Some(path) = selection.await else {
        let _ = sender.send(cancelled);
        ctx.request_repaint();
        return;
    };
    let _ = sender.send(path_selected(path.to_string_lossy().into_owned()));
    ctx.request_repaint();
    let result = tokio::task::spawn_blocking(move || work(path))
        .await
        .unwrap_or_else(join_error);
    let _ = sender.send(result);
    ctx.request_repaint();
}

fn initial_location(previous_path: &str, default_name: &str) -> (Option<PathBuf>, String) {
    let path = Path::new(previous_path.trim());
    if !path.is_absolute() {
        return (None, default_name.into());
    }
    (
        path.parent().map(Path::to_path_buf),
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(default_name)
            .to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_dialogs_use_the_default_json_name() {
        for previous in ["", "   ", "relative/theme.json"] {
            assert_eq!(
                initial_location(previous, "zanui-theme.json"),
                (None, "zanui-theme.json".into())
            );
        }
    }

    #[test]
    fn dialogs_remember_the_previous_directory_and_filename_without_io() {
        let directory = std::env::temp_dir().join("zanui-dialog-hint");
        let path = directory.join("my-theme.json");
        assert_eq!(
            initial_location(path.to_str().unwrap(), "zanui-theme.json"),
            (Some(directory), "my-theme.json".into()),
        );
    }
}
