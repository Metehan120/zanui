use super::{Message, Workspace};
use crate::frontend::GOLD;
use crate::frontend::widgets::button as feedback_button;
use eframe::egui;
use std::{sync::mpsc, thread};
use zanui::backend::{
    account::{AccountStore, SavedAccount},
    library::{Library, LibraryStore},
    settings::{Settings, SettingsStore},
};

pub(super) enum Write {
    Library(u64, Library),
    Settings(u64, Settings),
    Account {
        epoch: u64,
        profile: Option<SavedAccount>,
    },
}

impl Workspace {
    pub fn initialize(&mut self, ctx: &egui::Context) {
        self.initialize_with(ctx, LibraryStore::open);
    }

    pub(super) fn initialize_with(
        &mut self,
        ctx: &egui::Context,
        open: impl FnOnce() -> Result<LibraryStore, String> + Send + 'static,
    ) {
        self.initialize_with_credentials(ctx, open, AccountStore::at);
    }

    pub(super) fn initialize_with_credentials(
        &mut self,
        ctx: &egui::Context,
        open: impl FnOnce() -> Result<LibraryStore, String> + Send + 'static,
        account_store: impl FnOnce(std::path::PathBuf) -> AccountStore + Send + 'static,
    ) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        self.load_error = None;
        let (writes, receiver) = mpsc::channel::<Write>();
        let epoch = self.epoch;
        self.writes = Some(writes);
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        // One ordered writer owns persistence; shutdown drains and joins it.
        // No library filesystem work runs on the rendering thread.
        self.writer = Some(thread::spawn(move || {
            let store = match open() {
                Ok(store) => store,
                Err(error) => {
                    let _ = sender.send(Message::SettingsLoaded(Err(error.clone())));
                    let _ = sender.send(Message::Loaded(Err(error)));
                    ctx.request_repaint();
                    return;
                }
            };
            let account_store = account_store(store.path().with_file_name("account.rkyv"));
            let settings_store = SettingsStore::at(store.path().with_file_name("settings.rkyv"));
            let _ = sender.send(Message::Loaded(store.load()));
            ctx.request_repaint();
            let _ = sender.send(Message::AccountLoaded {
                epoch,
                result: account_store.load(),
            });
            ctx.request_repaint();
            let settings = settings_store.load_existing();
            let _ = sender.send(Message::SettingsLoaded(settings));
            ctx.request_repaint();
            while let Ok(write) = receiver.recv() {
                match write {
                    Write::Settings(revision, settings) => {
                        let result = settings_store.save(&settings);
                        let _ = sender.send(Message::SettingsStored { revision, result });
                    }
                    Write::Library(revision, library) => {
                        let result = store.save(&library);
                        let _ = sender.send(Message::Saved { revision, result });
                    }
                    Write::Account { epoch, profile } => {
                        let forget = profile.is_none();
                        let result = match profile {
                            Some(profile) => account_store.save(&profile),
                            None => account_store.clear(),
                        };
                        let _ = sender.send(Message::AccountStored {
                            epoch,
                            forget,
                            result,
                        });
                    }
                }
                ctx.request_repaint();
            }
        }));
    }

    pub(in crate::frontend) fn persist(&mut self) {
        // The in-memory edit already happened, even if saving is unavailable.
        self.collection.invalidate_index_cache();
        if !self.ready {
            return;
        }
        self.revision += 1;
        if let Some(writer) = &self.writes
            && writer
                .send(Write::Library(self.revision, self.library.clone()))
                .is_err()
        {
            let error = "Library writer stopped; edits are still in memory. Export a backup.";
            self.notifications.push("Library error", error.into());
            self.save_error = Some(error.into());
        }
    }

    pub fn library_feedback(&mut self, ui: &mut egui::Ui) -> bool {
        if let Some(error) = &self.load_error {
            ui.colored_label(GOLD(), error);
            ui.label("Your existing file has not been overwritten. Fix the file or its permissions, then retry.");
            if feedback_button(ui, "Retry opening library").clicked() {
                self.writes = None;
                if let Some(writer) = self.writer.take() {
                    let _ = writer.join();
                }
                self.initialized = false;
                self.initialize(ui.ctx());
            }
        } else if !self.ready {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Opening your local library…");
            });
        }
        if let Some(error) = &self.save_error {
            ui.colored_label(GOLD(), error);
            if feedback_button(ui, "Retry save").clicked() {
                self.persist();
            }
        }
        self.ready
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        self.persist_settings_if_changed();
        if let Some(task) = self.account_task.take() {
            task.abort();
        }
        self.writes = None;
        if let Some(writer) = self.writer.take()
            && writer.join().is_err()
        {
            eprintln!("Library writer failed during shutdown");
        }
    }
}
