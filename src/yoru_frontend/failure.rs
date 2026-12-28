//! What to show when something doesn't load: what is missing, why in plain words, and a way to try again.

use std::{cell::RefCell, rc::Rc};

use yoru::{
    NodeId, Ui,
    layout::{Align, Padding, StackLayout},
    utils::{Icon, Size, TextAlign},
    widgets::{ButtonStyle, Panel},
};

use super::{
    catalog::replace,
    controls::{compact_button, detail_action},
    i18n::tr,
    theme,
};

/// Why AniList didn't answer. It is told from the text, since most requests only pass that on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cause {
    Unreachable,
    Slow,
    Busy,
    Down,
    Missing,
    /// Not from AniList, or nothing known. The error speaks for itself.
    Other,
}

impl Cause {
    fn of(error: &str) -> Self {
        let starts = |prefixes: &[&str]| prefixes.iter().any(|prefix| error.starts_with(prefix));
        if error == tr("anilist_took_too_long") {
            Self::Slow
        } else if starts(&["Network error:", "Transport error:"]) {
            if error.contains("timed out") {
                Self::Slow
            } else {
                Self::Unreachable
            }
        } else if starts(&["Rate limit exceeded", "Burst limit exceeded"]) {
            Self::Busy
        } else if starts(&["Server error:", "AniList is unavailable:"]) {
            Self::Down
        } else if error == "Not found" {
            Self::Missing
        } else {
            Self::Other
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Unreachable => Icon::WifiOff,
            Self::Slow | Self::Busy => Icon::Clock,
            Self::Down => Icon::Server,
            Self::Missing => Icon::Search,
            Self::Other => Icon::CircleAlert,
        }
    }

    fn reason(self) -> Option<&'static str> {
        Some(match self {
            Self::Unreachable => tr("failure_unreachable"),
            Self::Slow => tr("failure_slow"),
            Self::Busy => tr("failure_busy"),
            Self::Down => tr("failure_down"),
            Self::Missing => tr("failure_missing"),
            Self::Other => return None,
        })
    }
}

/// The error in plain words, or as it is if there are none for it.
pub(super) fn reason(error: &str) -> &str {
    Cause::of(error).reason().unwrap_or(error)
}

/// Takes the place of everything that would have been there.
pub(super) fn page(ui: &mut Ui, what: &str, error: &str, more: impl FnOnce(&mut Ui)) {
    let cause = Cause::of(error);
    super::page::empty(ui, cause.icon(), what, reason(error), |ui| {
        ui.stack(
            StackLayout::horizontal(Size::Auto, Size::Auto)
                .align(Align::Center)
                .padding(Padding::symmetric(0.0, 6.0))
                .gap(8.0),
            more,
        );
        if cause != Cause::Other {
            details(ui, error);
        }
    });
}

/// The exact error, for a bug report, once someone asks for it.
fn details(ui: &mut Ui, error: &str) {
    let slot = ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).align(Align::Center),
        |_| {},
    );
    let error: Rc<str> = error.into();
    let style = ButtonStyle {
        background: theme::alpha(theme::surface(), 0),
        text: theme::muted(),
        border_width: 0.0,
        font_size: 12.0,
        ..theme::button()
    };
    ui.child_of(slot, |ui| {
        compact_button(ui, tr("details"), style, move |ui| {
            let error = Rc::clone(&error);
            replace(ui, slot, |ui| {
                theme::text(&error)
                    .font_size(12.0)
                    .color(theme::muted())
                    .width(Size::Fill)
                    .height(Size::Auto)
                    .align(TextAlign::Center)
                    .build(ui);
            });
        });
    });
}

/// A line among things that did load, or in the place of a single part of a page.
pub(super) fn note(ui: &mut Ui, what: &str, error: &str, more: impl FnOnce(&mut Ui)) {
    Panel::new(Size::Fill, Size::Auto, theme::card_fill())
        .radius(theme::radius(12))
        .border(theme::border_width(), theme::border())
        .build(ui, |ui| {
            ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Auto)
                    .align(Align::Center)
                    .padding(Padding::symmetric(14.0, 10.0))
                    .gap(12.0),
                |ui| {
                    theme::icon(Cause::of(error).icon(), 20.0, theme::gold()).build(ui);
                    ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Auto).gap(2.0),
                        |ui| {
                            line(ui, what, true);
                            line(ui, reason(error), false);
                        },
                    );
                    more(ui);
                },
            );
        });
}

fn line(ui: &mut Ui, text: &str, strong: bool) {
    let mut text = theme::text(text).width(Size::Fill).height(Size::Auto);
    text = if strong {
        text.font_size(14.0).bold()
    } else {
        text.font_size(13.0).color(theme::muted())
    };
    text.build(ui);
}

/// The button for `page` and `note`; it stands out where it is the only thing to do.
pub(super) fn retry(ui: &mut Ui, emphasis: bool, f: impl FnMut(&mut Ui) + 'static) {
    let button = detail_action(ui, tr("retry"), Icon::RotateCcw, emphasis, true);
    let again: Again = Rc::new(RefCell::new(f));
    let click = Rc::clone(&again);
    button.set_on_click(ui, move |ui| (click.borrow_mut())(ui));
    RETRIES.with_borrow_mut(|retries| {
        retries.retain(|(button, _)| ui.root_of(*button).is_some());
        retries.push((button.root, again));
    });
}

type Again = Rc<RefCell<dyn FnMut(&mut Ui)>>;

thread_local! {
    static RETRIES: RefCell<Vec<(NodeId, Again)>> = const { RefCell::new(Vec::new()) };
}

/// Presses every Retry button inside `area`, for a refresh that doesn't load that part again.
pub(super) fn retry_all(ui: &mut Ui, area: NodeId) {
    let mut inside = vec![area];
    let mut next = 0;
    while let Some(&node) = inside.get(next) {
        inside.extend_from_slice(ui.children(node));
        next += 1;
    }
    let failed: Vec<_> = RETRIES.with_borrow(|retries| {
        let here = retries.iter().filter(|(button, _)| inside.contains(button));
        here.cloned().collect()
    });
    for (button, again) in failed {
        // An earlier one may have replaced it.
        if ui.root_of(button).is_some() {
            (again.borrow_mut())(ui);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anilist_moe::errors::AniListError;

    #[test]
    fn anilist_errors_are_told_apart_by_their_text() {
        let of = |error: AniListError| Cause::of(&error.to_string());
        let message = || String::from("x");
        assert_eq!(
            of(AniListError::Transport { message: message() }),
            Cause::Unreachable
        );
        assert_eq!(
            of(AniListError::Transport {
                message: "operation timed out".into()
            }),
            Cause::Slow
        );
        assert_eq!(of(AniListError::RateLimitSimple), Cause::Busy);
        assert_eq!(of(AniListError::BurstLimit), Cause::Busy);
        assert_eq!(
            of(AniListError::RateLimit {
                limit: 30,
                remaining: 0,
                reset_at: 1,
                retry_after: 60
            }),
            Cause::Busy
        );
        assert_eq!(
            of(AniListError::ServerError {
                status: 502,
                message: message()
            }),
            Cause::Down
        );
        assert_eq!(
            of(AniListError::Maintenance { message: message() }),
            Cause::Down
        );
        assert_eq!(of(AniListError::NotFound), Cause::Missing);
        assert_eq!(Cause::of(tr("anilist_took_too_long")), Cause::Slow);
    }

    #[test]
    fn an_unknown_error_is_shown_as_it_is() {
        assert_eq!(reason("The library is locked"), "The library is locked");
    }
}
