use super::{
    Context, LIBRARY_IO, action,
    library::Shelf,
    row, screen,
    settings::{preference_panel, summary},
    storage_task, sync,
};
use crate::yoru_frontend::{action_button, i18n::tr, theme};
use operation::Profile;
use std::{cell::Cell, future::Future, rc::Rc, sync::Arc};
use tokio::sync::Mutex;
use yoru::{
    Ui,
    utils::Size,
    widgets::{ScrollAreaHandle, Text},
};
use zanui::backend::{account::Token, community::Viewer};

mod cards;
mod operation;

// Held by the operation, not its screen: navigating away only drops the paint
// callback. A remounted Account waits for the operation before reading sign-in.
pub(super) static ACTIVE: Mutex<()> = Mutex::const_new(());

/// The signed-in AniList account id, restoring the saved session without a network call.
pub(in crate::yoru_frontend) async fn session_owner() -> Option<u32> {
    let _active = ACTIVE.lock().await;
    operation::load().await.ok().flatten().map(|p| p.viewer.id)
}

/// Starts a manual sync or pull from outside the Account page. Progress and the
/// result reach the user through the sync notifications; `done` runs afterwards.
/// Returns false, without running `done`, if another AniList operation holds the lock.
pub(in crate::yoru_frontend) fn run_sync(
    ui: &mut Ui,
    cx: &Context,
    scope: yoru::NodeId,
    owner: u32,
    push: bool,
    with_removed: bool,
    done: impl FnOnce(&mut Ui) + 'static,
) -> bool {
    let Ok(active) = ACTIVE.try_lock() else {
        cx.notifications.push(
            ui,
            "AniList",
            "Another AniList operation was already running. Please try again.",
        );
        return false;
    };
    let snapshot = with_removed.then(|| operation::snapshot_removed(cx.runtime.handle(), owner));
    let notify = cx.clone();
    cx.task(
        ui,
        scope,
        async move {
            let _active = active;
            let restore = match snapshot {
                Some(snapshot) => super::completed(snapshot).await?,
                None => Removed::default(),
            };
            // A failure inside the sync itself is already reported by its own event.
            Ok::<_, String>(sync::manual(owner, push, restore).await)
        },
        move |ui, result| {
            if let Err(error) = result {
                notify.notifications.push(ui, "AniList", error);
            }
            done(ui);
        },
    );
    true
}

/// The signed-in profile for the sidebar, or `None` when signed out or unreadable.
pub(in crate::yoru_frontend) async fn saved_viewer() -> Option<Viewer> {
    let profile = {
        let _active = ACTIVE.lock().await;
        operation::load().await.ok().flatten()?
    };
    // Refresh on app startup even if Account is never opened. Keep the cached
    // profile when offline; don't block sign-out or sync on this network call.
    if profile.storage_warning.is_none() {
        let _ = operation::refresh(profile).await;
    }
    operation::current().map(|profile| (*profile.viewer).clone())
}

pub(super) fn current_sidebar_profile() -> Option<(String, Option<String>)> {
    operation::current().map(|profile| profile_of(&profile.viewer))
}

pub(in crate::yoru_frontend) fn profile_of(viewer: &Viewer) -> (String, Option<String>) {
    let avatar = viewer.avatar.trim();
    (
        viewer.name.clone(),
        (!avatar.is_empty()).then(|| avatar.to_owned()),
    )
}

pub(super) async fn saved_owner() -> Result<Option<u32>, String> {
    Ok(operation::load().await?.map(|profile| profile.viewer.id))
}

pub(super) use operation::Removed;

pub(super) async fn sync_lists(
    owner: u32,
    push: bool,
    restore: Removed,
    progress: impl Fn(sync::Progress),
) -> Result<usize, String> {
    operation::sync(owner, push, restore, progress).await
}

async fn connect(token: Token) -> Result<Profile, String> {
    let profile = operation::sign_in(token).await?;
    sync::connected(Some(profile.viewer.id), true);
    Ok(profile)
}

async fn forget() -> Result<(), String> {
    operation::sign_out();
    sync::connected(None, false);
    operation::forget().await.map_err(|error| format!(
        "Signed out for this session, but could not remove the saved sign-in: {error}"
    ))
}

#[derive(Clone)]
struct Screen {
    cx: Context,
    area: ScrollAreaHandle,
    refreshing: Rc<Cell<bool>>,
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, area: ScrollAreaHandle) {
    Screen {
        cx: cx.clone(),
        area,
        refreshing: Rc::default(),
    }
    .load(ui, String::new());
}

impl Screen {
    fn show(&self, ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
        if !self.refreshing.get() {
            self.cx.clear_refresh_action(ui);
        }
        screen(ui, self.area, tr("account"), body);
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

    fn run<T: Send + 'static, Work: Future<Output = Result<T, String>> + Send + 'static>(
        &self,
        ui: &mut Ui,
        working: &str,
        work: impl FnOnce() -> Work,
        done: impl FnOnce(&Self, &mut Ui, Result<T, String>) + 'static,
    ) {
        let Ok(active) = ACTIVE.try_lock() else {
            self.load(
                ui,
                "Another AniList operation was already running. Please try again.".into(),
            );
            return;
        };
        let work = work();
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

    fn profile(&self, ui: &mut Ui, result: Result<Option<Profile>, String>, notice: &str) {
        self.refreshing.set(false);
        self.show(ui, |ui| {
            if !notice.is_empty() {
                preference_panel(ui, "AniList", "Account status", |ui| summary(ui, notice));
            }
            match &result {
                Ok(Some(profile)) => crate::yoru_frontend::chrome::set_profile(
                    ui,
                    &self.cx,
                    Some(profile_of(&profile.viewer)),
                ),
                Ok(None) => crate::yoru_frontend::chrome::set_profile(ui, &self.cx, None),
                Err(_) => (),
            }
            match result {
                Ok(Some(profile)) => {
                    let screen = self.clone();
                    let refreshing = self.refreshing.clone();
                    let before = profile.clone();
                    self.cx.refresh_action(
                        ui,
                        move || refreshing.get(),
                        move |ui| screen.refresh(ui, before.clone()),
                    );
                    cards::connected(ui, self, &profile);
                    // The saved profile can be displayed while startup refreshes
                    // it. Remount this card only if a new snapshot arrives.
                    let watch = notice_text(ui);
                    let screen = self.clone();
                    let notice = notice.to_owned();
                    ui.on_update(watch, move |ui, _| {
                        if let Some(current) = operation::current()
                            && !Arc::ptr_eq(&profile.viewer, &current.viewer)
                        {
                            screen.profile(ui, Ok(Some(current)), &notice);
                        }
                    });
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
            cards::signed_out(ui, self);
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
            preference_panel(ui, "AniList", tr("connect_to_anilist"), |ui| {
                summary(ui, tr("connect_your_anime_and_manga_lists_without"));
                cards::divider(ui);
                cards::step(ui, "1", tr("authorize_in_your_browser"));
                summary(ui, tr("allow_zanui_access_on_anilist"));
                let authorize = action_button(tr("authorize_in_browser"), 178.0).build(ui);
                cards::divider(ui);
                cards::step(ui, "2", tr("paste_your_access_token_or_redirect_url"));
                let field = token_field(ui);
                let sign_in = action_button(tr("connect_to_anilist"), 178.0).build(ui);
                summary(
                    ui,
                    tr("only_profile_metadata_is_saved_in_account"),
                );
                let notice = notice_text(ui);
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
                    || connect(token),
                    |screen, ui, result| {
                        screen.load(
                            ui,
                            match result {
                                Ok(_) => "AniList connected. Your first sync is scheduled.".into(),
                                Err(error) => error,
                            },
                        );
                    },
                ),
                Err(error) => set_notice(ui, notice, &error),
            }
        });
    }

    fn authorize(&self, ui: &mut Ui, notice: yoru::NodeId) {
        let url = format!(
            "https://anilist.co/api/v2/oauth/authorize?client_id={}&response_type=token",
            operation::CLIENT_ID,
        );
        self.open_in_browser(ui, notice, url);
    }

    fn open_in_browser(&self, ui: &mut Ui, notice: yoru::NodeId, url: String) {
        open_browser(&self.cx, ui, notice, url);
    }

    fn owner(&self, ui: &mut Ui) {
        let notice = notice_text(ui);
        storage_task(
            &LIBRARY_IO,
            ui,
            &self.cx,
            notice,
            || Ok(Shelf::Catalog.load()?.owner_id),
            move |ui, result| match result {
                Ok(Some(owner)) => set_notice(
                    ui,
                    notice,
                    &format!("The catalog library is bound to AniList account #{owner}."),
                ),
                Ok(None) => (),
                Err(error) => set_notice(
                    ui,
                    notice,
                    &format!("Could not read the catalog library: {error}"),
                ),
            },
        );
    }

    fn refresh(&self, ui: &mut Ui, profile: Profile) {
        self.refreshing.set(true);
        self.run(
            ui,
            "Refreshing from AniList…",
            || operation::refresh(profile),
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

    fn sync(&self, ui: &mut Ui, owner: u32, push: bool, with_removed: bool) {
        self.run(ui, "Waiting to start the AniList operation…", || {
            let snapshot = with_removed.then(|| operation::snapshot_removed(self.cx.runtime.handle(), owner));
            async move {
                let restore = match snapshot {
                    Some(snapshot) => super::completed(snapshot).await?,
                    None => Removed::default(),
                };
                sync::manual(owner, push, restore).await
            }
        }, move |screen, ui, result| {
            let message = match result {
                Ok(count) if push => format!("Sync complete · {count} AniList entries received. Newer local edits may still be pending."),
                Ok(count) => format!("Pull complete · {count} AniList entries received. Pending local edits were kept."),
                Err(error) => error,
            };
            screen.load(ui, message);
        });
    }

    fn confirm_forget(&self, ui: &mut Ui) {
        let dialog = self
            .cx
            .modals
            .show_wide(ui, "Forget this device’s AniList sign-in?", 440.0, 260.0);
        dialog.body.add(ui, |ui| {
            summary(ui, "This signs you out and removes any saved sign-in from your credential manager. Local libraries, pending edits and library ownership remain unchanged.");
        });
        ui.child_of(dialog.footer, |ui| {
            row(ui, |ui| {
                let screen = self.clone();
                let host = self.cx.modals.clone();
                crate::yoru_frontend::modal::danger("Forget sign-in", 140.0)
                    .on_click(move |ui| {
                        host.close(ui);
                        screen.run(ui, "Removing saved sign-in…", forget, |screen, ui, result| {
                            let message = match result {
                                Ok(()) => "Signed out of AniList.".into(),
                                Err(error) => error,
                            };
                            screen.load(ui, message);
                        });
                    })
                    .build(ui);
                let host = self.cx.modals.clone();
                action(ui, "Cancel", 88.0, move |ui| host.close(ui));
            });
        });
    }
}

/// An empty status line takes no space until it has something to say.
fn notice_text(ui: &mut Ui) -> yoru::NodeId {
    theme::text("")
        .width(Size::Fill)
        .height(Size::Auto)
        .visible(false)
        .build(ui)
}

fn set_notice(ui: &mut Ui, node: yoru::NodeId, message: &str) {
    Text::set_text(ui, node, message);
    if let Some(mut text) = ui.text_mut(node) {
        text.visible = !message.is_empty();
    }
}

fn authorize_url() -> String {
    format!(
        "https://anilist.co/api/v2/oauth/authorize?client_id={}&response_type=token",
        operation::CLIENT_ID,
    )
}

fn open_browser(cx: &Context, ui: &mut Ui, notice: yoru::NodeId, url: String) {
    let target = url.clone();
    cx.task(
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
                set_notice(
                    ui,
                    notice,
                    &format!("Could not open your browser. Visit {url}"),
                );
            }
        },
    );
}

fn token_field(ui: &mut Ui) -> yoru::widgets::TextInputHandle {
    let mut field = None;
    // The toggle sits right beside the input it reveals.
    row(ui, |ui| {
        let input = theme::password_input(super::FIELD_WIDTH)
            .placeholder(tr("paste_token_or_authorization_url"))
            .build(ui);
        let reveal = input.clone();
        let mut shown = false;
        action(ui, tr("show_token"), 124.0, move |ui| {
            shown = !shown;
            reveal.set_secret(ui, !shown);
        });
        field = Some(input);
    });
    field.expect("token input mounted")
}

/// The sign-in steps for first-launch setup. A verified session is sufficient.
pub(in crate::yoru_frontend) fn embedded_sign_in(
    ui: &mut Ui,
    cx: &Context,
    connected: impl Fn(&mut Ui) + 'static,
) {
    cards::step(ui, "1", tr("authorize_in_your_browser"));
    summary(ui, tr("allow_zanui_access_on_anilist"));
    let authorize = action_button(tr("authorize_in_browser"), 178.0).build(ui);
    cards::divider(ui);
    cards::step(ui, "2", tr("paste_your_access_token_or_redirect_url"));
    let field = token_field(ui);
    let sign_in = action_button(tr("connect_to_anilist"), 178.0).build(ui);
    summary(
        ui,
        tr("only_profile_metadata_is_saved_in_account"),
    );
    let notice = notice_text(ui);
    let browser = cx.clone();
    authorize.set_on_click(ui, move |ui| {
        open_browser(&browser, ui, notice, authorize_url())
    });
    let cx = cx.clone();
    let connected = std::rc::Rc::new(connected);
    sign_in.set_on_click(ui, move |ui| {
        let input = Token::new(field.text());
        field.set_text(ui, "");
        let token = match operation::access_token(&input) {
            Ok(token) => token,
            Err(error) => return set_notice(ui, notice, &error),
        };
        let Ok(active) = ACTIVE.try_lock() else {
            return set_notice(
                ui,
                notice,
                "Another AniList operation was already running. Please try again.",
            );
        };
        set_notice(ui, notice, "Verifying your AniList sign-in…");
        let connected = connected.clone();
        let notifications = cx.notifications.clone();
        cx.task(
            ui,
            notice,
            async move {
                let _active = active;
                connect(token).await
            },
            move |ui, result| match result {
                Ok(profile) => {
                    if let Some(warning) = profile.storage_warning {
                        notifications.push(ui, "AniList", warning);
                    }
                    connected(ui);
                }
                Err(error) => set_notice(ui, notice, &error),
            },
        );
    });
}
