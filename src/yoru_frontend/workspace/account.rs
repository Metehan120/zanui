use super::{
    Context, LIBRARY_IO, action, column,
    library::Shelf,
    row, screen,
    settings::{preference_panel, summary},
    storage_task, sync,
};
use crate::yoru_frontend::{action_button, catalog::styled_text_block, theme};
use std::future::Future;
use tokio::sync::Mutex;
use yoru::{
    Ui,
    widgets::{ScrollAreaHandle, Text},
};
use zanui::backend::{account::Token, community::Viewer};

mod operation;

// Held by the operation, not its screen: navigating away only drops the paint
// callback. A remounted Account waits for the operation before reading sign-in.
pub(super) static ACTIVE: Mutex<()> = Mutex::const_new(());

pub(super) async fn saved_owner() -> Result<Option<u32>, String> {
    Ok(operation::load().await?.map(|viewer| viewer.id))
}

pub(super) async fn sync_lists(owner: u32, push: bool) -> Result<usize, String> {
    operation::sync(owner, push).await
}

async fn connect(token: Token) -> Result<(), String> {
    operation::sign_in(token).await?;
    let owner = saved_owner()
        .await?
        .ok_or("Could not reload the saved sign-in.")?;
    sync::connected(Some(owner), true);
    Ok(())
}

async fn forget() -> Result<(), String> {
    sync::connected(None, false);
    operation::forget().await
}

#[derive(Clone)]
struct Screen {
    cx: Context,
    area: ScrollAreaHandle,
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, area: ScrollAreaHandle) {
    Screen {
        cx: cx.clone(),
        area,
    }
    .load(ui, String::new());
}

impl Screen {
    fn show(&self, ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
        screen(ui, self.area, "AniList account", body);
    }

    fn load(&self, ui: &mut Ui, notice: String) {
        self.status(ui, "Checking saved sign-in…");
        let screen = self.clone();
        self.cx.task(
            ui,
            self.area.root,
            async {
                let _active = ACTIVE.lock().await;
                operation::load().await
            },
            move |ui, result| screen.profile(ui, result, &notice),
        );
    }

    fn run<T: Send + 'static>(
        &self,
        ui: &mut Ui,
        working: &str,
        work: impl Future<Output = Result<T, String>> + Send + 'static,
        done: impl FnOnce(&Self, &mut Ui, Result<T, String>) + 'static,
    ) {
        let Ok(active) = ACTIVE.try_lock() else {
            self.load(
                ui,
                "Another AniList operation was already running. Please try again.".into(),
            );
            return;
        };
        self.status(ui, working);
        let screen = self.clone();
        self.cx.task(
            ui,
            self.area.root,
            async move {
                let _active = active;
                work.await
            },
            move |ui, result| done(&screen, ui, result),
        );
    }

    fn status(&self, ui: &mut Ui, message: &str) {
        self.show(ui, |ui| {
            preference_panel(ui, "AniList", "Account status", |ui| summary(ui, message));
        });
    }

    fn profile(&self, ui: &mut Ui, result: Result<Option<Viewer>, String>, notice: &str) {
        self.show(ui, |ui| {
            if !notice.is_empty() {
                preference_panel(ui, "AniList", "Account status", |ui| summary(ui, notice));
            }
            match result {
                Ok(Some(viewer)) => {
                    self.connected(ui, &viewer);
                    return;
                }
                Ok(None) => (),
                Err(error) => {
                    preference_panel(ui, "Account status", "Could not load sign-in", |ui| {
                        summary(ui, &error);
                        row(ui, |ui| {
                            let screen = self.clone();
                            action(ui, "Retry", 92.0, move |ui| screen.load(ui, String::new()));
                            self.forget_button(ui);
                        });
                    });
                }
            }
            self.sign_in_form(ui);
            self.owner(ui);
        });
    }

    fn connected(&self, ui: &mut Ui, viewer: &Viewer) {
        let id = viewer.id;
        preference_panel(ui, "AniList profile", "", |ui| {
            row(ui, |ui| {
                if viewer.avatar.starts_with("https://") {
                    self.cx.artwork(ui, &viewer.avatar, 80.0, 80.0);
                }
                column(ui, |ui| {
                    styled_text_block(ui, &viewer.name, 21.0, |text| text.bold());
                    summary(ui, &format!("AniList #{id} · Connected"));
                });
            });
            row(ui, |ui| {
                for (caption, value) in [
                    ("Anime", viewer.anime_count.to_string()),
                    ("Episodes", viewer.episodes_watched.to_string()),
                    (
                        "Hours watched",
                        format!("{:.1}", viewer.minutes_watched as f64 / 60.0),
                    ),
                    ("Mean score", format!("{:.1} / 100", viewer.mean_score)),
                ] {
                    column(ui, |ui| {
                        summary(ui, caption);
                        styled_text_block(ui, &value, 18.0, |text| text.bold());
                    });
                }
            });
            summary(ui, "Anime statistics from the latest profile snapshot.");
            let screen = self.clone();
            action(ui, "Refresh profile", 142.0, move |ui| {
                screen.refresh(ui, id)
            });
        });
        preference_panel(ui, "Catalog library", "List synchronization", |ui| {
            summary(
                ui,
                "Sync uploads pending edits, then pulls your anime and manga lists. Pull only downloads lists and keeps pending edits.",
            );
            self.owner(ui);
            if let Some(notice) = sync::last_automatic_result(id) {
                summary(ui, &notice);
            }
            row(ui, |ui| {
                let screen = self.clone();
                action(ui, "Sync", 92.0, move |ui| screen.sync(ui, id, true));
                let screen = self.clone();
                action(ui, "Pull", 92.0, move |ui| screen.sync(ui, id, false));
            });
        });
        preference_panel(ui, "Account", "Sign-in security", |ui| {
            summary(
                ui,
                "Your sign-in is saved in this device’s credential manager. Forgetting it keeps your local libraries and pending edits.",
            );
            self.forget_button(ui);
        });
    }

    fn forget_button(&self, ui: &mut Ui) {
        let screen = self.clone();
        action(ui, "Forget sign-in…", 150.0, move |ui| {
            screen.confirm_forget(ui)
        });
    }

    fn sign_in_form(&self, ui: &mut Ui) {
        let (authorize, field, sign_in, notice) =
            preference_panel(ui, "Sign in", "Connect to AniList", |ui| {
                summary(
                    ui,
                    "Connect your account to sync your anime and manga lists when you’re ready.",
                );
                theme::text("1. Authorize in your browser").bold().build(ui);
                let authorize = action_button("Authorize in browser", 178.0).build(ui);
                theme::text("2. Paste the redirect URL or access token")
                    .bold()
                    .build(ui);
                let field = theme::input(400.0)
                    .placeholder("Access token or authorization redirect URL")
                    .secret(true)
                    .build(ui);
                let sign_in = action_button("Sign in", 92.0).build(ui);
                summary(
                    ui,
                    "Your sign-in is saved in this device’s credential manager.",
                );
                let notice = theme::text("").build(ui);
                (authorize, field, sign_in, notice)
            });
        let screen = self.clone();
        authorize.set_on_click(ui, move |ui| screen.authorize(ui, notice));
        let screen = self.clone();
        sign_in.set_on_click(ui, move |ui| {
            let input = Token::new(field.text());
            field.set_text(ui, "");
            match operation::access_token(&input) {
                Ok(token) => screen.run(
                    ui,
                    "Verifying your AniList sign-in…",
                    connect(token),
                    |screen, ui, result| {
                        screen.load(
                            ui,
                            match result {
                                Ok(()) => "AniList connected. Your first sync is scheduled.".into(),
                                Err(error) => error,
                            },
                        );
                    },
                ),
                Err(error) => Text::set_text(ui, notice, &error),
            }
        });
    }

    fn authorize(&self, ui: &mut Ui, notice: yoru::NodeId) {
        let url = format!(
            "https://anilist.co/api/v2/oauth/authorize?client_id={}&response_type=token",
            operation::CLIENT_ID,
        );
        let target = url.clone();
        self.cx.task(
            ui,
            notice,
            async move {
                tokio::task::spawn_blocking(move || {
                    #[cfg(target_os = "macos")]
                    let mut command = std::process::Command::new("open");
                    #[cfg(target_os = "windows")]
                    let mut command = {
                        let mut command = std::process::Command::new("rundll32.exe");
                        command.arg("url.dll,FileProtocolHandler");
                        command
                    };
                    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                    let mut command = std::process::Command::new("xdg-open");
                    command
                        .arg(target)
                        .status()
                        .is_ok_and(|status| status.success())
                })
                .await
                .unwrap_or(false)
            },
            move |ui, opened| {
                if !opened {
                    Text::set_text(
                        ui,
                        notice,
                        &format!("Could not open your browser. Visit {url}"),
                    );
                }
            },
        );
    }

    fn owner(&self, ui: &mut Ui) {
        let notice = theme::text("").build(ui);
        storage_task(
            &LIBRARY_IO,
            ui,
            &self.cx,
            notice,
            || Ok(Shelf::Catalog.load()?.owner_id),
            move |ui, result| match result {
                Ok(Some(owner)) => Text::set_text(
                    ui,
                    notice,
                    &format!("The catalog library is bound to AniList account #{owner}."),
                ),
                Ok(None) => (),
                Err(error) => Text::set_text(
                    ui,
                    notice,
                    &format!("Could not read the catalog library: {error}"),
                ),
            },
        );
    }

    fn refresh(&self, ui: &mut Ui, owner: u32) {
        self.run(
            ui,
            "Refreshing from AniList…",
            operation::refresh(owner),
            |screen, ui, result| match result {
                Ok(viewer) => screen.profile(
                    ui,
                    Ok(Some(viewer)),
                    "Live AniList profile. No titles were synced.",
                ),
                Err(error) => screen.load(ui, error),
            },
        );
    }

    fn sync(&self, ui: &mut Ui, owner: u32, push: bool) {
        let notice = if push {
            "Uploading pending edits, then pulling from AniList…"
        } else {
            "Pulling lists from AniList…"
        };
        self.run(ui, notice, sync::manual(owner, push), move |screen, ui, result| {
            let message = match result {
                Ok(count) if push => format!("Sync complete · {count} AniList entries received. Newer local edits may still be pending."),
                Ok(count) => format!("Pull complete · {count} AniList entries received. Pending local edits were kept."),
                Err(error) => error,
            };
            screen.cx.notifications.push(ui, "AniList", &message);
            screen.load(ui, message);
        });
    }

    fn confirm_forget(&self, ui: &mut Ui) {
        self.show(ui, |ui| preference_panel(ui, "Sign-in security", "Forget this device’s AniList sign-in?", |ui| {
            summary(ui, "This removes the saved sign-in from ZanUI and your credential manager. Local libraries, pending edits and library ownership remain unchanged.");
            row(ui, |ui| {
                let screen = self.clone();
                action(ui, "Forget sign-in", 140.0, move |ui| {
                    screen.run(ui, "Removing saved sign-in…", forget(), |screen, ui, result| {
                        let message = match result {
                            Ok(()) => {
                                screen.cx.notifications.clear(ui);
                                "Saved AniList sign-in removed.".into()
                            }
                            Err(error) => error,
                        };
                        screen.load(ui, message);
                    });
                });
                let screen = self.clone();
                action(ui, "Cancel", 88.0, move |ui| screen.load(ui, String::new()));
            });
        }));
    }
}
