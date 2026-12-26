//! Tells people once when there is a newer ToS or Privacy Policy. The versions come from
//! `website/policies.json`, both as built into ZanUI and from the website.

use std::{rc::Rc, time::Duration};

use yoru::{
    NodeId, Ui,
    layout::{Align, StackLayout},
    utils::{Icon, Size},
};
use zanui::{
    backend::settings::{SeenPolicies, Settings, UiLanguage},
    policies::{BUILT_IN, Policies},
};

use super::{
    Context, catalog,
    catalog::styled_text_block,
    i18n::tr,
    modal,
    notifications::Kind,
    theme, welcome,
    workspace::{self, fitted_button},
};

pub(super) const TERMS: &str = "https://zanuiapp.moe/terms.html";
pub(super) const PRIVACY: &str = "https://zanuiapp.moe/privacy.html";

/// The desktop's theme is known by then, which an open dialog would not follow.
const DELAY: Duration = Duration::from_millis(800);

/// The versions this ZanUI came with. New profiles start with these as seen.
pub(super) fn built_in() -> SeenPolicies {
    versions(&BUILT_IN)
}

fn versions(policies: &Policies) -> SeenPolicies {
    SeenPolicies {
        terms: policies.terms.version,
        privacy: policies.privacy.version,
    }
}

/// The latest versions this ZanUI knows of.
pub(super) fn known(cx: &Context) -> SeenPolicies {
    latest_of(cx.settings.borrow().seen_policies, built_in())
}

fn latest_of(a: SeenPolicies, b: SeenPolicies) -> SeenPolicies {
    SeenPolicies {
        terms: a.terms.max(b.terms),
        privacy: a.privacy.max(b.privacy),
    }
}

pub(super) fn is_news(policies: &Policies, cx: &Context) -> bool {
    !changes(policies, cx).is_empty()
}

/// Shows what is new in `policies` once nothing else is open. True if there is something to show.
/// The welcome flow marks the built-in ones as seen, so don't call it with those before.
pub(super) fn notify(ui: &mut Ui, cx: &Context, policies: Policies) -> bool {
    let changed = is_news(&policies, cx);
    if changed {
        wait(ui, cx, Rc::new(policies));
    }
    changed
}

fn wait(ui: &mut Ui, cx: &Context, policies: Rc<Policies>) {
    let scope = cx.navigation.borrow().parent;
    let shown = cx.clone();
    let delay = async { tokio::time::sleep(DELAY).await };
    cx.task(ui, scope, delay, move |ui, ()| {
        // Don't take the place of something that was opened in the meantime.
        let reading = shown.navigation.borrow().current().is_reader();
        if reading || shown.modals.is_open() {
            wait(ui, &shown, policies);
        } else {
            show(ui, &shown, &policies);
        }
    });
}

struct Change {
    name: &'static str,
    icon: Icon,
    url: &'static str,
    version: u32,
    /// Those since the version last seen.
    summaries: Vec<(u32, String)>,
}

fn changes(policies: &Policies, cx: &Context) -> Vec<Change> {
    let settings = cx.settings.borrow();
    changes_since(policies, settings.seen_policies, settings.ui_language)
}

fn changes_since(policies: &Policies, seen: SeenPolicies, language: UiLanguage) -> Vec<Change> {
    let language = match language {
        UiLanguage::English => "en",
        UiLanguage::Turkish => "tr",
        UiLanguage::Japanese => "ja",
    };
    [
        ("terms", Icon::FileText, TERMS, &policies.terms, seen.terms),
        (
            "privacy_policy",
            Icon::Shield,
            PRIVACY,
            &policies.privacy,
            seen.privacy,
        ),
    ]
    .into_iter()
    .filter(|(.., policy, seen)| *seen < policy.version)
    .map(|(name, icon, url, policy, seen)| Change {
        name,
        icon,
        url,
        version: policy.version,
        summaries: policy.changes_since(seen, language),
    })
    .collect()
}

fn show(ui: &mut Ui, cx: &Context, policies: &Policies) {
    let changes = changes(policies, cx);
    // The same news can come from both sources.
    if changes.is_empty() {
        return;
    }
    let before = cx.settings.borrow().clone();
    let dialog = cx
        .modals
        .show_wide(ui, tr("policies_updated"), 440.0, 320.0);
    dialog.body.add(ui, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(16.0),
            |ui| {
                styled_text_block(ui, tr("policies_hint"), 13.0, |text| {
                    text.color(theme::muted())
                });
                for change in &changes {
                    row(ui, cx, dialog.body.root, change);
                }
            },
        );
    });
    ui.child_of(dialog.footer, |ui| {
        let host = cx.modals.clone();
        modal::primary(tr("policies_close"), 110.0)
            .on_click(move |ui| host.close(ui))
            .build(ui);
    });

    let after = Settings {
        seen_policies: latest_of(before.seen_policies, versions(policies)),
        ..before.clone()
    };
    // If this cannot be saved, the dialog comes back on the next start.
    if let Err(error) = workspace::save_settings(cx, &before, &after) {
        log::warn!("could not save which policies were shown: {error}");
    }
}

fn row(ui: &mut Ui, cx: &Context, scope: NodeId, change: &Change) {
    let summaries: Vec<_> = change
        .summaries
        .iter()
        .map(|(version, summary)| {
            tr("policies_change")
                .replace("{version}", &version.to_string())
                .replace("{summary}", summary)
        })
        .collect();
    let detail = if summaries.is_empty() {
        tr("policies_version").replace("{version}", &change.version.to_string())
    } else {
        summaries.join("\n")
    };
    ui.stack(
        StackLayout::horizontal(Size::Fill, Size::Auto)
            .gap(12.0)
            .align(Align::Center),
        |ui| {
            welcome::feature(ui, change.icon, tr(change.name), &detail);
            let cx = cx.clone();
            let (name, url) = (change.name, change.url);
            fitted_button(ui, tr("policies_read"), move |ui| {
                open(ui, &cx, scope, name, url)
            });
        },
    );
}

/// Opens a page in the browser. If that fails, a notification has the address.
pub(super) fn open(
    ui: &mut Ui,
    cx: &Context,
    scope: NodeId,
    name: &'static str,
    url: &'static str,
) {
    let notifications = cx.notifications.clone();
    catalog::open_link_reporting(ui, cx, scope, url.to_owned(), move |ui, error| {
        if let Some(error) = error {
            notifications.push_as(ui, Kind::Problem, tr(name), error);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_newer_policies_are_announced() {
        let names = |terms, privacy| {
            let seen = SeenPolicies { terms, privacy };
            changes_since(&BUILT_IN, seen, UiLanguage::English)
                .iter()
                .map(|change| change.name)
                .collect::<Vec<_>>()
        };
        let SeenPolicies { terms, privacy } = built_in();
        assert!(names(terms, privacy).is_empty());
        // Seen on the website before this version of ZanUI was installed.
        assert!(names(terms + 1, privacy + 1).is_empty());
        assert_eq!(names(terms - 1, privacy), ["terms"]);
        assert_eq!(names(terms, privacy - 1), ["privacy_policy"]);
        assert_eq!(names(terms - 1, privacy - 1), ["terms", "privacy_policy"]);
    }
}
