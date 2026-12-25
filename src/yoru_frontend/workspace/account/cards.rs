use super::{Screen, action, preference_panel, row, summary, theme};
use crate::yoru_frontend::{
    Route,
    catalog::styled_text_block,
    chrome, column,
    controls::Button,
    drag_scroll,
    i18n::tr,
    page, rail_width,
    workspace::{LIBRARY_IO, library::Shelf, settings, storage_task, sync},
};
use yoru::{
    NodeId, Ui,
    layout::{Axis, GridLayout, Padding, StackLayout},
    raw_elements::frame::Frame,
    utils::{Cursor, Icon, Size, Vec2, Wrap},
    widgets::{Collapsible, CollapsibleStyle, Text},
};
use zanui::backend::{cache::storage::now, community::Viewer};

const GAP: f32 = page::GAP;
const WIDE: f32 = 680.0;
const INSET: f32 = page::GAP;
const AVATAR: f32 = 88.0;
const OVERLAP: f32 = 32.0;

pub(super) fn connected(ui: &mut Ui, screen: &Screen, profile: &super::operation::Profile) {
    let viewer = &*profile.viewer;
    if let Some(warning) = &profile.storage_warning {
        preference_panel(ui, "AniList", tr("acct_session_only"), |ui| {
            summary(ui, warning)
        });
    }
    hero(ui, screen, viewer);
    columns(
        ui,
        0.65,
        |ui| sync_card(ui, screen, viewer.id),
        |ui| {
            preference_panel(ui, "", tr("sign_in_security"), |ui| {
                inset(ui, false, |ui| {
                    fact(
                        ui,
                        tr("secure_storage"),
                        tr("remembered_on_this_device"),
                        true,
                    );
                    summary(ui, tr("your_token_is_stored_in_this_device"));
                });
                summary(ui, tr("signing_out_keeps_your_local_library_and"));
                screen.forget_button(ui);
            });
            sync_help(ui);
        },
    );
}

/// What the sync buttons do, closed until it is asked for.
fn sync_help(ui: &mut Ui) {
    let panel = ui.frame(
        Frame::new(Size::Fill, Size::Auto, theme::surface())
            .border(1.0, theme::border())
            .radius(theme::radius(10)),
    );
    let style = CollapsibleStyle {
        header: transparent(),
        hover: theme::alpha(theme::accent(), 20),
        text: theme::foreground(),
        chevron: theme::muted(),
        radius: theme::radius(10),
        height: 48.0,
        gap: 10.0,
        padding: Padding {
            top: 4.0,
            ..Padding::all(INSET)
        },
        ..CollapsibleStyle::default()
    };
    ui.child_of(panel, |ui| {
        Collapsible::new(tr("how_list_sync_works"), Size::Fill)
            .style(style)
            .build(ui, |ui| {
                for (name, about) in [
                    ("sync", "sync_help_sync_about"),
                    ("pull", "sync_help_pull_about"),
                    ("sync_help_removed", "sync_help_removed_about"),
                    ("sync_help_removing", "sync_help_removing_about"),
                    ("sync_help_excluded", "sync_help_excluded_about"),
                    ("sync_help_favorites", "sync_help_favorites_about"),
                ] {
                    ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Auto).gap(2.0),
                        |ui| {
                            styled_text_block(ui, tr(name), 13.0, |text| text.bold());
                            summary(ui, tr(about));
                        },
                    );
                }
            });
    });
}

pub(super) fn signed_out(ui: &mut Ui, screen: &Screen) {
    columns(
        ui,
        0.60,
        |ui| {
            screen.sign_in_form(ui);
            screen.owner(ui);
        },
        |ui| {
            preference_panel(ui, "", tr("your_list_together"), |ui| {
                summary(ui, tr("a_connected_library_that_stays_yours"));
                for (route, title, detail) in [
                    (
                        Route::Library,
                        "anime_and_manga",
                        "bring_both_anilist_lists_together_in_one",
                    ),
                    (
                        Route::Account,
                        "local_edits_preserved",
                        "pending_edits_are_preserved_on_pull_and",
                    ),
                    (
                        Route::Home,
                        "account_view_local_first",
                        "your_library_remains_on_this_device_when",
                    ),
                ] {
                    row(ui, |ui| {
                        theme::icon(chrome::route_icon(route), 18.0, theme::accent()).build(ui);
                        column(ui, |ui| {
                            styled_text_block(ui, tr(title), 14.0, |text| text.bold());
                            summary(ui, tr(detail));
                        });
                    });
                }
            });
            preference_panel(ui, "", tr("how_sign_in_works"), |ui| {
                summary(ui, tr("authorize_zanui_on_anilist_then_paste_the"));
                summary(ui, tr("account_view_your_token_is_stored_in_your_system"));
            });
        },
    );
}

fn hero(ui: &mut Ui, screen: &Screen, viewer: &Viewer) {
    preference_panel(ui, "", "", |ui| {
        let has_banner = viewer.banner.starts_with("https://");
        let mut banner = None;
        if has_banner {
            let height = banner_height(page_width(ui));
            let slot = ui.frame(Frame::new(
                Size::Fill,
                Size::Px(height - OVERLAP),
                transparent(),
            ));
            ui.child_of(slot, |ui| {
                let image = screen
                    .cx
                    .artwork(ui, &viewer.banner, page_width(ui), height);
                if let Some(mut frame) = ui.frame_mut(image) {
                    frame.geometry.width = Size::Fill;
                    frame.style.radius = theme::radius(10).into();
                }
                banner = Some(image);
            });
            let image = banner.expect("profile banner mounted");
            on_width(ui, slot, move |ui, width| {
                let height = banner_height(width);
                if let Some(mut frame) = ui.frame_mut(slot) {
                    frame.geometry.height = Size::Px(height - OVERLAP);
                }
                if let Some(mut frame) = ui.frame_mut(image) {
                    frame.geometry.height = Size::Px(height);
                }
            });
        }
        row(ui, |ui| {
            let mut ring =
                Frame::new(Size::Px(AVATAR), Size::Px(AVATAR), theme::surface()).radius(44);
            ring.geometry.layer = 1;
            let avatar = ui.frame(ring);
            ui.child_of(avatar, |ui| {
                let url = if viewer.avatar.starts_with("https://") {
                    &viewer.avatar
                } else {
                    ""
                };
                let image = screen.cx.artwork(ui, url, AVATAR - 8.0, AVATAR - 8.0);
                if let Some(mut frame) = ui.frame_mut(image) {
                    frame.geometry.offset = Vec2::new(4.0, 4.0);
                    frame.style.radius = 40.into();
                    frame.style.color = theme::rail();
                }
            });
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto)
                    .gap(4.0)
                    .padding(Padding {
                        top: if has_banner { OVERLAP - 8.0 } else { 0.0 },
                        ..Padding::ZERO
                    }),
                |ui| {
                    styled_text_block(ui, &viewer.name, 21.0, |text| text.bold());
                    summary(ui, &format!("AniList #{}", viewer.id));
                    styled_text_block(ui, tr("connected_to_anilist"), 13.0, |text| {
                        text.color(theme::accent())
                    });
                },
            );
        });
        divider(ui);
        let stats = [
            ("account_view_anime", viewer.anime_count.to_string()),
            ("episodes", viewer.episodes_watched.to_string()),
            (
                "hours_watched",
                format!("{:.1}", viewer.minutes_watched as f64 / 60.0),
            ),
            ("mean_score", format!("{:.1} / 100", viewer.mean_score)),
        ];
        let count = |width| {
            if width >= 520.0 {
                4
            } else if width >= 260.0 {
                2
            } else {
                1
            }
        };
        let slot = ui.frame(Frame::new(Size::Fill, Size::Auto, transparent()));
        let mut grid = slot;
        ui.child_of(slot, |ui| {
            grid = ui.grid(
                GridLayout::new(Size::Fill, Size::Auto)
                    .columns(count(page_width(ui) - 2.0 * INSET))
                    .gap(GAP),
                |ui| {
                    for (label, value) in stats {
                        fact(ui, tr(label), &value, false);
                    }
                },
            );
        });
        on_width(ui, slot, move |ui, width| {
            if let Some(mut grid) = ui.grid_mut(grid) {
                grid.columns = count(width - 2.0 * INSET);
            }
        });
        summary(ui, tr("anime_profile_snapshot_from_the_latest_successful"));
        if let Some(url) = profile_url(&viewer.site_url) {
            let link = theme::text(tr("open_profile"))
                .width(Size::Auto)
                .color(theme::accent())
                .selectable(false)
                .change_cursor(Cursor::Click)
                .build(ui);
            let notice = super::notice_text(ui);
            let screen = screen.clone();
            if let Some(mut text) = ui.text_mut(link) {
                text.set_on_click(move |ui, _| {
                    let (screen, url) = (screen.clone(), url.clone());
                    drag_scroll::click(ui, link, move |ui| screen.open_in_browser(ui, notice, url));
                });
            }
        }
    });
}

fn profile_url(raw: &str) -> Option<String> {
    let authority = raw.strip_prefix("https://")?.split('/').next()?;
    if !matches!(authority, "anilist.co" | "www.anilist.co")
        || raw
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control() || b == b'\\')
    {
        return None;
    }
    let url = reqwest::Url::parse(raw).ok()?;
    let name = url.path().strip_prefix("/user/")?.trim_end_matches('/');
    (!name.is_empty() && !name.contains('/') && url.query().is_none() && url.fragment().is_none())
        .then(|| url.into())
}

/// Sync in one click, with the other ways to do it in a menu, as in the library.
fn sync_buttons(ui: &mut Ui, screen: &Screen, owner: u32) {
    ui.stack(
        StackLayout::horizontal(Size::Fill, Size::Auto).gap(4.0),
        |ui| {
            let push = screen.clone();
            action(ui, tr("sync"), 112.0, move |ui| {
                push.sync(ui, owner, true, false)
            });
            let menu = Button::new("", 38.0, theme::ACTION_HEIGHT)
                .icon(Icon::ChevronDown)
                .style(theme::button())
                .build(ui);
            let screen = screen.clone();
            menu.set_on_click(ui, move |ui| {
                let chosen = screen.clone();
                screen.cx.modals.choose(
                    ui,
                    menu.root,
                    200.0,
                    [
                        tr("sync_with_removed"),
                        tr("pull_from_anilist"),
                        tr("pull_with_removed"),
                    ],
                    move |ui, index| match index {
                        0 => chosen.sync(ui, owner, true, true),
                        1 => chosen.sync(ui, owner, false, false),
                        _ => chosen.sync(ui, owner, false, true),
                    },
                );
            });
        },
    );
}

fn sync_card(ui: &mut Ui, screen: &Screen, owner: u32) {
    preference_panel(ui, "AniList", tr("list_synchronization"), |ui| {
        summary(ui, tr("anime_and_manga_are_synchronized_together"));
        inset(ui, false, |ui| snapshot(ui, screen, owner));
        if let Some(progress) = sync::progress(owner) {
            summary(ui, &progress.message());
        }
        if let Some(notice) = sync::last_automatic_result(owner) {
            summary(ui, &notice);
        }
        sync_buttons(ui, screen, owner);
        divider(ui);
        inset(ui, true, |ui| {
            styled_text_block(ui, tr("automatic_sync"), 17.0, |text| text.bold());
            let mut before = screen.cx.settings.borrow().clone();
            let (edits, periodic) = settings::sync_controls(ui, &before);
            // Preferences save as they change; the notice only takes space when it has news.
            let notice = ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |_| {});
            let watcher = ui.frame(Frame::new(Size::Fill, Size::Px(0.0), transparent()));
            let cx = screen.cx.clone();
            let mut failed: Option<zanui::backend::settings::Settings> = None;
            ui.on_update(watcher, move |ui, _| {
                let mut next = before.clone();
                settings::read_sync_controls(&edits, &periodic, &mut next);
                if next == before || failed.as_ref() == Some(&next) {
                    return;
                }
                let message = match settings::commit(&cx, &before, &next) {
                    Ok(_) => {
                        before = next;
                        failed = None;
                        tr("acct_sync_prefs_saved").to_owned()
                    }
                    Err(error) => {
                        failed = Some(next);
                        error
                    }
                };
                ui.clear_children(notice);
                ui.child_of(notice, |ui| summary(ui, &message));
            });
        });
    });
}

fn snapshot(ui: &mut Ui, screen: &Screen, viewer: u32) {
    let columns = |page| {
        let card = match left_width(page, 0.65) {
            Size::Px(width) => width,
            _ => page,
        };
        if card - 4.0 * INSET >= 400.0 { 3 } else { 1 }
    };
    let root = ui.frame(Frame::new(Size::Fill, Size::Auto, transparent()));
    let mut fields = None;
    let mut grid = root;
    ui.child_of(root, |ui| {
        grid = ui.grid(
            GridLayout::new(Size::Fill, Size::Auto)
                .columns(columns(page_width(ui)))
                .gap(GAP),
            |ui| {
                fields = Some((
                    fact(
                        ui,
                        tr("account_view_status"),
                        tr("acct_checking_library"),
                        true,
                    ),
                    fact(ui, tr("last_successful_pull"), "—", false),
                    fact(ui, tr("pending"), "—", false),
                ));
            },
        );
    });
    on_width(ui, root, move |ui, width| {
        if let Some(mut grid) = ui.grid_mut(grid) {
            grid.columns = columns(width);
        }
    });
    let (status, last, pending) = fields.expect("sync status mounted");
    let notice = status_text(ui, "", false);
    storage_task(
        &LIBRARY_IO,
        ui,
        &screen.cx,
        status,
        || {
            let library = Shelf::Catalog.load()?;
            let pending = library
                .entries
                .iter()
                .filter(|entry| entry.pending_sync())
                .count();
            Ok((library.owner_id, library.last_synced, pending))
        },
        move |ui, result| match result {
            Ok((owner, last_synced, count)) => {
                let label = if owner.is_some_and(|id| id != viewer) {
                    tr("acct_other_owner")
                } else if count > 0 {
                    tr("local_edits_pending")
                } else if last_synced.is_some() {
                    tr("no_pending_edits")
                } else {
                    tr("not_synced_yet")
                };
                Text::set_text(ui, status, label);
                Text::set_text(
                    ui,
                    last,
                    &last_synced.map_or_else(|| tr("never").into(), relative_time),
                );
                Text::set_text(
                    ui,
                    pending,
                    &tr("count_edits").replace("{count}", &count.to_string()),
                );
                if let Some(owner) = owner {
                    Text::set_text(
                        ui,
                        notice,
                        &tr("acct_library_bound").replace("{owner}", &owner.to_string()),
                    );
                }
            }
            Err(error) => {
                Text::set_text(ui, status, tr("sync_needs_attention"));
                Text::set_text(ui, notice, &error);
            }
        },
    );
}

fn relative_time(timestamp: u64) -> String {
    let age = now().saturating_sub(timestamp);
    let (key, count) = match age {
        0..=59 => return tr("just_now").into(),
        60..=3599 => ("count_minutes_ago", age / 60),
        3600..=86399 => ("count_hours_ago", age / 3600),
        _ => ("count_days_ago", age / 86400),
    };
    tr(key).replace("{count}", &count.to_string())
}

fn fact(ui: &mut Ui, label: &str, value: &str, accent: bool) -> NodeId {
    let mut node = None;
    column(ui, |ui| {
        styled_text_block(ui, &label.to_uppercase(), 11.0, |text| {
            text.bold().color(theme::muted())
        });
        node = Some(status_text(ui, value, accent));
    });
    node.expect("fact mounted")
}

fn status_text(ui: &mut Ui, value: &str, accent: bool) -> NodeId {
    theme::text(value)
        .width(Size::Fill)
        .height(Size::Auto)
        .wrap(Wrap::Word)
        .bold()
        .color(if accent {
            theme::accent()
        } else {
            theme::foreground()
        })
        .build(ui)
}

fn inset(ui: &mut Ui, accent: bool, body: impl FnOnce(&mut Ui)) {
    let border = if accent {
        theme::alpha(theme::accent(), 110)
    } else {
        theme::border()
    };
    let frame = ui.frame(
        Frame::new(Size::Fill, Size::Auto, theme::background())
            .border(1.0, border)
            .radius(theme::radius(8)),
    );
    ui.child_of(frame, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto)
                .padding(INSET)
                .gap(8.0),
            body,
        );
    });
}

pub(super) fn step(ui: &mut Ui, number: &str, label: &str) {
    ui.stack(
        StackLayout::horizontal(Size::Fill, Size::Auto)
            .gap(8.0)
            .align(yoru::layout::Align::Center),
        |ui| {
            let badge =
                ui.frame(Frame::new(Size::Px(24.0), Size::Px(24.0), theme::accent()).radius(12));
            ui.child_of(badge, |ui| {
                theme::text(number)
                    .width(Size::Fill)
                    .font_size(13.0)
                    .bold()
                    .align(yoru::utils::TextAlign::Center)
                    .at(Vec2::new(0.0, 3.0))
                    .color(theme::on_color(theme::accent()))
                    .build(ui);
            });
            styled_text_block(ui, label, 14.0, |text| text.bold());
        },
    );
}

pub(super) fn divider(ui: &mut Ui) {
    ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));
}

fn columns(ui: &mut Ui, ratio: f32, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui)) {
    let root = ui.frame(Frame::new(Size::Fill, Size::Auto, transparent()));
    let width = page_width(ui);
    let mut nodes = None;
    ui.child_of(root, |ui| {
        let mut first = root;
        let stack = ui.stack(
            StackLayout::new(axis(width), Size::Fill, Size::Auto).gap(GAP),
            |ui| {
                first = ui.stack(
                    StackLayout::vertical(left_width(width, ratio), Size::Auto).gap(GAP),
                    left,
                );
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(GAP),
                    right,
                );
            },
        );
        nodes = Some((stack, first));
    });
    let (stack, first) = nodes.expect("account columns mounted");
    on_width(ui, root, move |ui, width| {
        if let Some(mut layout) = ui.stack_mut(stack) {
            layout.axis = axis(width);
        }
        if let Some(mut layout) = ui.stack_mut(first) {
            layout.geometry.width = left_width(width, ratio);
        }
    });
}

fn axis(width: f32) -> Axis {
    if width >= WIDE {
        Axis::Horizontal
    } else {
        Axis::Vertical
    }
}

fn left_width(width: f32, ratio: f32) -> Size {
    if width >= WIDE {
        Size::Px((width - GAP) * ratio)
    } else {
        Size::Fill
    }
}

fn transparent() -> yoru::utils::Color {
    yoru::utils::Color::rgba(0, 0, 0, 0)
}

fn page_width(ui: &Ui) -> f32 {
    let window = ui.window_size().x();
    (window - rail_width(window) - 2.0 * chrome::page_inset(window)).max(1.0)
}

fn banner_height(width: f32) -> f32 {
    ((width - 2.0 * INSET) * 0.18).clamp(72.0, 140.0)
}

fn on_width(ui: &mut Ui, scope: NodeId, mut update: impl FnMut(&mut Ui, f32) + 'static) {
    let mut last = page_width(ui);
    ui.on_update(scope, move |ui: &mut _, _| {
        let width = page_width(ui);
        if width != last {
            last = width;
            update(ui, width);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_columns_stack_below_the_reference_breakpoint() {
        assert!(matches!(axis(679.0), Axis::Vertical));
        assert_eq!(left_width(679.0, 0.65), Size::Fill);
        assert!(matches!(axis(680.0), Axis::Horizontal));
        assert_eq!(left_width(816.0, 0.65), Size::Px(520.0));
        assert_eq!(banner_height(280.0), 72.0);
        assert_eq!(banner_height(1024.0), 140.0);
    }

    #[test]
    fn open_profile_only_accepts_https_anilist_user_pages() {
        let profile = "https://anilist.co/user/Reader/";
        assert_eq!(profile_url(profile).as_deref(), Some(profile));
        for raw in [
            "http://anilist.co/user/Reader/",
            "https://anilist.co.example.org/user/Reader/",
            "https://evil.example@anilist.co/user/Reader/",
            "https://anilist.co/user/",
            "https://anilist.co/user/Reader/../anime/1",
            "https://anilist.co/user/Reader?redirect=https://example.org",
        ] {
            assert!(profile_url(raw).is_none(), "unexpected URL: {raw}");
        }
    }
}
