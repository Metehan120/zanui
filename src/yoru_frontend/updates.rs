//! Asks once a day for a newer ZanUI or policy, and the controls for that in Settings.

use std::time::Duration;

use yoru::{
    NodeId, Ui,
    layout::{Align, StackLayout},
    utils::Size,
    widgets::ToggleHandle,
};
use zanui::{
    backend::settings::Updates,
    policies::{self, Policies},
    updates::{self, Version},
};

use super::{
    Context,
    catalog::styled_text_block,
    i18n::tr,
    modal,
    notifications::Kind,
    theme,
    workspace::{self, fitted_button},
};

const INSTALLED: &str = env!("CARGO_PKG_VERSION");
/// Starting ZanUI has more important requests to make first.
const DELAY: Duration = Duration::from_secs(5);
const INTERVAL: i64 = 24 * 60 * 60;

fn newer(latest: Version) -> bool {
    updates::parse(INSTALLED).is_some_and(|installed| latest > installed)
}

/// Whether a check that is on, or not, was last made more than a day ago.
fn due(on: bool, checked_at: i64, now: i64) -> bool {
    // A time in the future is from a clock that was wrong.
    on && !(0..INTERVAL).contains(&now.saturating_sub(checked_at))
}

fn available(version: Version) -> String {
    tr("updates_available").replace("{version}", &updates::name(version))
}

/// Call at startup. Asks at most once a day, and mentions each version once.
pub(super) fn start(ui: &mut Ui, cx: &Context) {
    let now = chrono::Utc::now().timestamp();
    let saved = cx.settings.borrow().updates;
    let version = due(saved.check, saved.checked_at, now);
    let policies = due(saved.check_policies, saved.policies_checked_at, now);
    if !version && !policies {
        return;
    }
    let scope = cx.navigation.borrow().parent;
    let shown = cx.clone();
    let check = async move {
        tokio::time::sleep(DELAY).await;
        ask(version, policies).await
    };
    cx.task(ui, scope, check, move |ui, (latest, policies)| {
        match latest {
            Some(Ok(latest)) => {
                let announced = shown.settings.borrow().updates.announced;
                remember(&shown, latest);
                if newer(latest) && latest > announced {
                    announce(ui, &shown, scope, latest);
                }
            }
            Some(Err(error)) => log::info!("could not check for updates: {error}"),
            None => {}
        }
        mention(ui, &shown, policies);
    });
}

type Answer<T> = Option<Result<T, String>>;

/// Asks only for what is wanted.
async fn ask(version: bool, policies: bool) -> (Answer<Version>, Answer<Policies>) {
    let version = async {
        if version {
            Some(updates::latest().await)
        } else {
            None
        }
    };
    let policies = async {
        if policies {
            Some(policies::latest().await)
        } else {
            None
        }
    };
    futures_util::join!(version, policies)
}

fn mention(ui: &mut Ui, cx: &Context, policies: Answer<Policies>) {
    match policies {
        Some(Ok(policies)) => {
            change(cx, |updates| {
                updates.policies_checked_at = chrono::Utc::now().timestamp();
            });
            super::policies::notify(ui, cx, policies);
        }
        Some(Err(error)) => log::info!("could not check for policy changes: {error}"),
        None => {}
    }
}

fn remember(cx: &Context, latest: Version) {
    change(cx, |updates| {
        updates.checked_at = chrono::Utc::now().timestamp();
        updates.announced = latest;
    });
}

/// Changes and saves these settings. False if they could not be saved.
pub(super) fn change(cx: &Context, change: impl FnOnce(&mut Updates)) -> bool {
    let before = cx.settings.borrow().clone();
    let mut after = before.clone();
    change(&mut after.updates);
    workspace::save_settings(cx, &before, &after)
        .inspect_err(|error| log::warn!("could not save the update settings: {error}"))
        .is_ok()
}

fn announce(ui: &mut Ui, cx: &Context, scope: NodeId, version: Version) {
    let context = cx.clone();
    cx.notifications.push_with_action(
        ui,
        Kind::Update,
        &available(version),
        tr("updates_installed").replace("{version}", INSTALLED),
        tr("updates_download"),
        move |ui| download(ui, &context, scope),
    );
}

fn download(ui: &mut Ui, cx: &Context, scope: NodeId) {
    super::policies::open(ui, cx, scope, "updates", updates::DOWNLOAD);
}

#[derive(Clone, Copy)]
enum Status {
    Unknown,
    Checking,
    Latest,
    Available(Version),
    Failed,
}

/// The installed version with a button to look for a newer one.
pub(super) fn version_row(ui: &mut Ui, cx: &Context) {
    let row = empty_row(ui);
    let known = cx.settings.borrow().updates.announced;
    let status = if newer(known) {
        Status::Available(known)
    } else {
        Status::Unknown
    };
    render(ui, cx, row, status);
}

/// The current policies with a button to look for newer ones, also if the daily check is off.
pub(super) fn policies_row(ui: &mut Ui, cx: &Context) {
    let row = empty_row(ui);
    render_policies(ui, cx, row, None, true);
}

fn empty_row(ui: &mut Ui) -> NodeId {
    ui.stack(
        StackLayout::horizontal(Size::Fill, Size::Auto)
            .gap(12.0)
            .align(Align::Center),
        |_| {},
    )
}

fn describe(ui: &mut Ui, title: &str, detail: Option<&str>) {
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(3.0),
        |ui| {
            styled_text_block(ui, title, 14.0, |text| text.bold());
            if let Some(detail) = detail {
                styled_text_block(ui, detail, 13.0, |text| text.color(theme::muted()));
            }
        },
    );
}

fn render(ui: &mut Ui, cx: &Context, row: NodeId, status: Status) {
    ui.clear_children(row);
    ui.child_of(row, |ui| {
        let detail = match status {
            Status::Unknown => None,
            Status::Checking => Some(tr("updates_checking").to_owned()),
            Status::Latest => Some(tr("updates_latest").to_owned()),
            Status::Available(version) => Some(available(version)),
            Status::Failed => Some(tr("updates_failed").to_owned()),
        };
        describe(ui, &format!("ZanUI {INSTALLED}"), detail.as_deref());
        let cx = cx.clone();
        match status {
            Status::Checking => {}
            Status::Available(_) => {
                fitted_button(ui, tr("updates_download"), move |ui| download(ui, &cx, row))
            }
            _ => fitted_button(ui, tr("updates_check_now"), move |ui| check(ui, &cx, row)),
        }
    });
}

fn check(ui: &mut Ui, cx: &Context, row: NodeId) {
    render(ui, cx, row, Status::Checking);
    let shown = cx.clone();
    cx.task(ui, row, updates::latest(), move |ui, latest| {
        let status = match latest {
            Ok(latest) => {
                remember(&shown, latest);
                if newer(latest) {
                    Status::Available(latest)
                } else {
                    Status::Latest
                }
            }
            Err(error) => {
                log::info!("could not check for updates: {error}");
                Status::Failed
            }
        };
        render(ui, &shown, row, status);
    });
}

fn render_policies(ui: &mut Ui, cx: &Context, row: NodeId, detail: Option<&str>, ready: bool) {
    ui.clear_children(row);
    ui.child_of(row, |ui| {
        let current = super::policies::known(cx);
        let title = format!(
            "{} v{} · {} v{}",
            tr("terms"),
            current.terms,
            tr("privacy_policy"),
            current.privacy
        );
        describe(ui, &title, detail);
        if ready {
            let cx = cx.clone();
            fitted_button(ui, tr("updates_check_now"), move |ui| {
                check_policies(ui, &cx, row)
            });
        }
    });
}

fn check_policies(ui: &mut Ui, cx: &Context, row: NodeId) {
    render_policies(ui, cx, row, Some(tr("updates_checking")), false);
    let shown = cx.clone();
    cx.task(ui, row, policies::latest(), move |ui, policies| {
        let detail = match &policies {
            Ok(policies) if super::policies::is_news(policies, &shown) => "updates_legal_changed",
            Ok(_) => "updates_legal_same",
            Err(_) => "updates_legal_failed",
        };
        // What changed opens in its own dialog.
        mention(ui, &shown, Some(policies));
        render_policies(ui, &shown, row, Some(tr(detail)), true);
    });
}

/// Asks before policy changes are no longer looked for, as people could miss them.
pub(super) fn confirm_policies_off(ui: &mut Ui, cx: &Context, toggle: &ToggleHandle) {
    let dialog = cx
        .modals
        .show_wide(ui, tr("updates_legal_off_title"), 440.0, 300.0);
    dialog.body.add(ui, |ui| {
        styled_text_block(ui, tr("updates_legal_off_body"), 14.0, |text| text);
    });
    let (cx, toggle) = (cx.clone(), toggle.clone());
    ui.child_of(dialog.footer, |ui| {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto).gap(8.0),
            |ui| {
                let host = cx.modals.clone();
                modal::primary(tr("updates_legal_keep"), 120.0)
                    .on_click(move |ui| host.close(ui))
                    .build(ui);
                modal::danger(tr("updates_legal_off"), 120.0)
                    .on_click(move |ui| {
                        cx.modals.close(ui);
                        if change(&cx, |updates| updates.check_policies = false) {
                            toggle.set_on(ui, false);
                        }
                    })
                    .build(ui);
            },
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_once_a_day_unless_turned_off() {
        let now = 1_800_000_000;
        assert!(due(true, 0, now));
        assert!(!due(true, now - INTERVAL + 1, now));
        assert!(due(true, now - INTERVAL, now));
        assert!(due(true, now + 60, now));
        assert!(!due(false, 0, now));
    }

    #[test]
    fn only_later_versions_are_updates() {
        let installed = updates::parse(INSTALLED).expect("the package version is a plain version");
        assert!(!newer(installed));
        assert!(!newer([0, 0, 0]));
        assert!(newer([installed[0], installed[1], installed[2] + 1]));
    }
}
