//! Card commands are rendered here and applied once by the shell, never during layout.
use crate::frontend::widgets::menu_button;
use crate::frontend::{
    i18n::tr,
    widgets::library_add::{self, ChoiceLayout},
};
use std::{collections::HashMap, sync::Arc};

use eframe::egui;
use zanui::backend::{cache::AnimePage, library::Library, settings::DefaultAddMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Add { without_sync: bool },
    Preview,
    Details,
    ReadLocal,
    Characters,
    AniList,
    CopyAniListLink,
    Edit,
    Remove,
    Favorite(bool),
    ExcludeSync(bool),
}

#[derive(Clone)]
pub(super) struct Command {
    pub page: Arc<AnimePage>,
    pub action: Action,
    pub anchor: Option<egui::Rect>,
}

#[derive(Clone, Default)]
struct State {
    enabled: bool,
    revision: Option<u64>,
    entries: Arc<HashMap<u32, (bool, bool)>>,
}

fn state_id() -> egui::Id {
    egui::Id::unique("anime-card-menu-state")
}
fn command_id() -> egui::Id {
    egui::Id::unique("anime-card-menu-command")
}

pub(super) fn prepare(ctx: &egui::Context, library: &Library, revision: u64, enabled: bool) {
    ctx.data_mut(|data| {
        let state = data.get_temp_mut_or_default::<State>(state_id());
        state.enabled = enabled;
        if state.revision != Some(revision) {
            state.entries = Arc::new(
                library
                    .entries
                    .iter()
                    .map(|entry| (entry.media_id, (entry.favorite, entry.sync_disabled)))
                    .collect(),
            );
            state.revision = Some(revision);
        }
    });
}

pub(super) fn take(ctx: &egui::Context) -> Option<Command> {
    ctx.data_mut(|data| {
        let command = data.get_temp::<Command>(command_id());
        data.remove::<Command>(command_id());
        command
    })
}

pub(super) fn queue_characters(ctx: &egui::Context, page: Arc<AnimePage>) -> bool {
    let enabled = ctx
        .data(|data| data.get_temp::<State>(state_id()))
        .is_some_and(|state| state.enabled);
    if !enabled || !valid_id(page.id) {
        return false;
    }
    super::preview::queue(
        ctx,
        super::preview::Target::Cast {
            media_id: page.id as u32,
            title: super::data::anime_title(ctx, &page).to_owned(),
            entries: Arc::new(Vec::new()),
            page: 1,
            has_next_page: false,
        },
    );
    ctx.request_repaint();
    true
}

fn queue_action(ctx: &egui::Context, page: &AnimePage, action: Action) -> bool {
    queue_action_with(ctx, page.id, action, || page.clone())
}

fn queue_action_with(
    ctx: &egui::Context,
    id: usize,
    action: Action,
    page: impl FnOnce() -> AnimePage,
) -> bool {
    let state = ctx.data(|data| data.get_temp::<State>(state_id()));
    if !valid_id(id) || !state.is_some_and(|state| state.enabled) {
        return false;
    }
    let page = Arc::new(page());
    ctx.data_mut(|data| {
        data.insert_temp(
            command_id(),
            Command {
                page,
                action,
                anchor: None,
            },
        );
    });
    ctx.request_repaint();
    true
}

fn add_choices(ui: &mut egui::Ui) -> Option<Action> {
    let without_sync = library_add::choices(ui, ChoiceLayout::Menu)?;
    ui.close();
    Some(Action::Add { without_sync })
}

fn default_add_mode(ctx: &egui::Context) -> DefaultAddMode {
    ctx.data(|data| {
        data.get_temp::<DefaultAddMode>(egui::Id::unique("zanui-default-add-mode"))
            .unwrap_or_default()
    })
}

fn explicit_add_action(ctx: &egui::Context) -> (&'static str, Action) {
    let without_sync = default_add_mode(ctx) != DefaultAddMode::WithoutSync;
    let label = if without_sync {
        tr!(add_without_sync)
    } else {
        tr!(add_with_sync)
    };
    (label, Action::Add { without_sync })
}

fn default_add_action(ui: &mut egui::Ui, submenu: bool, measuring: bool) -> Option<Action> {
    let mode = default_add_mode(ui.ctx());
    if let Some(without_sync) = mode.without_sync() {
        return (ui.button(tr!(add_to_library)).clicked() && !measuring)
            .then_some(Action::Add { without_sync });
    }
    let mut selected = None;
    if submenu {
        ui.menu_button(tr!(add_to_library), |ui| selected = add_choices(ui));
    } else {
        let response = ui.button(tr!(add_to_library));
        if !measuring {
            egui::Popup::menu(&response).show(|ui| selected = add_choices(ui));
        }
    }
    selected
}

pub(super) fn library_actions(ui: &mut egui::Ui, page: &AnimePage) {
    library_actions_layout(ui, page, false);
}

/// Sizing-only widgets share the visible layout but cannot queue commands or open menus.
pub(super) fn measure_library_actions(ui: &mut egui::Ui, page: &AnimePage) {
    library_actions_layout(ui, page, true);
}

fn library_actions_layout(ui: &mut egui::Ui, page: &AnimePage, measuring: bool) {
    let state = ui
        .ctx()
        .data(|data| data.get_temp::<State>(state_id()))
        .unwrap_or_default();
    ui.add_space(8.0);
    ui.label(
        egui::RichText::new(tr!(edit_your_library))
            .small()
            .color(super::MUTED()),
    );
    ui.add_enabled_ui(!measuring && state.enabled && valid_id(page.id), |ui| {
        ui.horizontal_wrapped(|ui| {
            let item = |ui: &mut egui::Ui, label: &str, action| {
                let response = if matches!(action, Action::Favorite(_)) {
                    crate::frontend::widgets::button(ui, label)
                } else {
                    ui.button(label)
                };
                if !measuring
                    && response.clicked()
                    && queue_action(ui.ctx(), page, action)
                    && action == Action::Edit
                {
                    ui.ctx().data_mut(|data| {
                        if let Some(mut command) = data.get_temp::<Command>(command_id()) {
                            command.anchor = Some(response.rect);
                            data.insert_temp(command_id(), command);
                        }
                    });
                }
            };
            if let Some(&(favorite, excluded)) = state.entries.get(&(page.id as u32)) {
                item(ui, tr!(edit_library_entry), Action::Edit);
                item(
                    ui,
                    if favorite {
                        tr!(unfavorite)
                    } else {
                        tr!(favorite)
                    },
                    Action::Favorite(!favorite),
                );
                item(
                    ui,
                    if excluded {
                        tr!(include_in_sync)
                    } else {
                        tr!(exclude_from_sync)
                    },
                    Action::ExcludeSync(!excluded),
                );
                removal(ui, |ui| {
                    if ui.button(tr!(confirm_removal)).clicked() {
                        queue_action(ui.ctx(), page, Action::Remove);
                        ui.close();
                    }
                });
            } else {
                if let Some(action) = default_add_action(ui, false, measuring) {
                    queue_action(ui.ctx(), page, action);
                }
                let (label, action) = explicit_add_action(ui.ctx());
                item(ui, label, action);
            }
        });
    });
}

fn removal(ui: &mut egui::Ui, confirm: impl FnOnce(&mut egui::Ui)) {
    menu_button(ui, tr!(remove_from_library), |ui| {
        ui.set_max_width(
            260.0_f32
                .min(ui.ctx().content_rect().width() - 32.0)
                .max(1.0),
        );
        ui.label(tr!(remove_this_entry_and_its_local_rating));
        ui.label(tr!(this_does_not_delete_it_from_anilist));
        confirm(ui);
    });
}

pub(super) fn show(response: &egui::Response, page: &AnimePage) {
    show_with(response, page.id, page.media_type, || page.clone());
}

pub(super) fn show_entry(response: &egui::Response, entry: &zanui::backend::library::Entry) {
    show_with(
        response,
        entry.media_id as usize,
        Some(entry.media_kind),
        || super::data::entry_page(entry),
    );
}

fn show_with(
    response: &egui::Response,
    id: usize,
    kind: Option<zanui::backend::cache::MediaKind>,
    page: impl FnOnce() -> AnimePage,
) {
    let ctx = &response.ctx;
    let state = ctx
        .data(|data| data.get_temp::<State>(state_id()))
        .unwrap_or_default();
    super::widgets::context_menu(response, |ui| {
        ui.add_enabled_ui(state.enabled && valid_id(id), |ui| {
            let mut selected = None;
            let mut item = |ui: &mut egui::Ui, label: &str, action| {
                if ui.button(label).clicked() {
                    selected = Some(action);
                    ui.close();
                }
            };
            item(ui, tr!(preview), Action::Preview);
            item(ui, tr!(view_details), Action::Details);
            if kind == Some(zanui::backend::cache::MediaKind::Manga) {
                item(ui, tr!(read_local_manga), Action::ReadLocal);
            }
            item(ui, tr!(meet_the_characters), Action::Characters);
            item(ui, tr!(view_on_anilist), Action::AniList);
            item(ui, tr!(copy_anilist_link), Action::CopyAniListLink);
            ui.separator();
            if let Some(&(favorite, excluded)) = state.entries.get(&(id as u32)) {
                item(ui, tr!(edit_library_entry), Action::Edit);

                item(
                    ui,
                    if favorite {
                        tr!(unfavorite)
                    } else {
                        tr!(favorite)
                    },
                    Action::Favorite(!favorite),
                );
                item(
                    ui,
                    if excluded {
                        tr!(include_in_sync)
                    } else {
                        tr!(exclude_from_sync)
                    },
                    Action::ExcludeSync(!excluded),
                );
                removal(ui, |ui| {
                    if ui.button(tr!(confirm_removal)).clicked() {
                        selected = Some(Action::Remove);
                        ui.close();
                    }
                });
            } else if let Some(action) = default_add_action(ui, true, false) {
                selected = Some(action);
                ui.close();
            }
            if let Some(action) = selected {
                queue_action_with(ctx, id, action, page);
            }
        });
    });
}

pub(super) fn copy_anilist_link(ctx: &egui::Context, page: &AnimePage) {
    ctx.copy_text(super::data::anilist_url(page));
}

pub(super) fn valid_id(id: usize) -> bool {
    id > 0 && id <= i32::MAX as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::preview::NavigationResponse;

    #[test]
    fn card_menu_reuses_entries_until_the_library_revision_changes() {
        let ctx = egui::Context::default();
        let mut library = Library::default();
        let page = AnimePage {
            id: 42,
            ..Default::default()
        };
        library.add(&page);
        let state = || ctx.data(|data| data.get_temp::<State>(state_id()).unwrap());

        prepare(&ctx, &library, 0, true);
        let initial = state();
        assert!(initial.enabled);
        assert_eq!(initial.entries.get(&42), Some(&(false, false)));

        prepare(&ctx, &library, 0, false);
        let disabled = state();
        assert!(!disabled.enabled);
        assert!(Arc::ptr_eq(&initial.entries, &disabled.entries));

        let entry = library.entry_mut(42).unwrap();
        entry.favorite = true;
        entry.sync_disabled = true;
        prepare(&ctx, &library, 1, true);
        let edited = state();
        assert!(edited.enabled);
        assert!(!Arc::ptr_eq(&initial.entries, &edited.entries));
        assert_eq!(edited.entries.get(&42), Some(&(true, true)));
    }

    #[test]
    fn preview_library_commands_are_guarded_and_consumed_once() {
        let ctx = egui::Context::default();
        for enabled in [false, true] {
            prepare(&ctx, &Library::default(), 0, enabled);
            for id in [0, 42, i32::MAX as usize + 1] {
                let page = AnimePage {
                    id,
                    ..Default::default()
                };
                for action in [
                    Action::Add {
                        without_sync: false,
                    },
                    Action::Add { without_sync: true },
                    Action::Edit,
                    Action::Favorite(true),
                    Action::ExcludeSync(true),
                    Action::Remove,
                ] {
                    let queued = queue_action(&ctx, &page, action);
                    assert_eq!(queued, enabled && id == 42);
                    assert_eq!(
                        take(&ctx).map(|command| command.action),
                        queued.then_some(action)
                    );
                    assert!(take(&ctx).is_none());
                    assert!(crate::frontend::preview::take_request(&ctx).is_none());
                }
            }
        }
    }

    #[test]
    fn preview_inline_library_actions_select_once_without_navigation() {
        for (label, action, existing) in [
            (
                "Add to library",
                Action::Add {
                    without_sync: false,
                },
                false,
            ),
            ("Add to library", Action::Add { without_sync: true }, false),
            (
                "Add without sync",
                Action::Add { without_sync: true },
                false,
            ),
            ("Edit library entry…", Action::Edit, true),
            ("Favorite", Action::Favorite(true), true),
            ("Exclude from sync", Action::ExcludeSync(true), true),
        ] {
            for (mode, enabled, measuring) in [
                (DefaultAddMode::Ask, false, false),
                (DefaultAddMode::Ask, true, false),
                (DefaultAddMode::Sync, true, false),
                (DefaultAddMode::WithoutSync, true, false),
                (DefaultAddMode::WithoutSync, false, false),
                (DefaultAddMode::Ask, true, true),
                (DefaultAddMode::Sync, true, true),
                (DefaultAddMode::WithoutSync, true, true),
            ] {
                let (label, action) =
                    if label == "Add without sync" && mode == DefaultAddMode::WithoutSync {
                        (
                            "Add with sync",
                            Action::Add {
                                without_sync: false,
                            },
                        )
                    } else {
                        (label, action)
                    };
                let ctx = egui::Context::default();
                if mode != DefaultAddMode::Ask {
                    ctx.data_mut(|data| {
                        data.insert_temp(egui::Id::unique("zanui-default-add-mode"), mode);
                    });
                }
                crate::frontend::configure_style(&ctx);
                let page = AnimePage {
                    id: 42,
                    ..Default::default()
                };
                let mut library = Library::default();
                if existing {
                    library.add(&page);
                }
                prepare(&ctx, &library, 0, enabled);
                let render = |events| {
                    crate::frontend::tests::run_ui(
                        &ctx,
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(300.0, 600.0),
                            )),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            if measuring {
                                measure_library_actions(ui, &page);
                            } else {
                                library_actions(ui, &page);
                            }
                        },
                    )
                };
                let output = render(vec![]);
                let pos = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == label => {
                            Some(text.pos + text.galley.size() * 0.5)
                        }
                        _ => None,
                    })
                    .expect("inline library button");
                render(vec![egui::Event::PointerMoved(pos)]);
                for pressed in [true, false] {
                    let output = render(vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }]);
                    if pressed {
                        let has_ripple = output.shapes.iter().any(|shape| {
                            matches!(&shape.shape,
                                egui::Shape::Path(path) if path.closed && path.points.len() == 32
                                    && path.points[0].distance(pos + egui::vec2(3.0, 0.0)) < 0.05
                            )
                        });
                        assert_eq!(
                            has_ripple,
                            enabled && !measuring && matches!(action, Action::Favorite(_))
                        );
                    }
                }
                if label == "Add to library" && mode == DefaultAddMode::Ask {
                    assert!(take(&ctx).is_none(), "Ask must not add before a choice");
                    let output = render(vec![]);
                    let has_choices = output.shapes.iter().any(|shape| {
                        matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "Add with sync")
                    });
                    assert_eq!(has_choices, enabled && !measuring);
                    let choice_label = if action == (Action::Add { without_sync: true }) {
                        "Add without sync"
                    } else {
                        "Add with sync"
                    };
                    let choice = output
                        .shapes
                        .iter()
                        .rev()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Text(text) if text.galley.text() == choice_label => {
                                Some(text.pos + text.galley.size() * 0.5)
                            }
                            _ => None,
                        });
                    if enabled && !measuring {
                        let pos = choice.expect("Ask popup choice");
                        for pressed in [true, false] {
                            render(vec![
                                egui::Event::PointerMoved(pos),
                                egui::Event::PointerButton {
                                    pos,
                                    button: egui::PointerButton::Primary,
                                    pressed,
                                    modifiers: egui::Modifiers::NONE,
                                },
                            ]);
                        }
                    }
                }
                let action = if label == "Add to library" && mode != DefaultAddMode::Ask {
                    Action::Add {
                        without_sync: mode.without_sync().unwrap_or(false),
                    }
                } else {
                    action
                };
                let command = take(&ctx);
                if let Some(command) = &command {
                    assert_eq!(command.anchor.is_some(), action == Action::Edit);
                    if let Some(anchor) = command.anchor {
                        assert!(anchor.contains(pos));
                    }
                }
                assert_eq!(
                    command.map(|command| command.action),
                    (enabled && !measuring).then_some(action)
                );
                assert!(take(&ctx).is_none());
                assert!(crate::frontend::preview::take_request(&ctx).is_none());
            }
        }
    }

    #[test]
    fn card_menu_characters_queue_respects_readiness_and_valid_ids() {
        let ctx = egui::Context::default();
        for enabled in [false, true] {
            prepare(&ctx, &Library::default(), 0, enabled);
            for id in [0, 42, i32::MAX as usize + 1] {
                let queued = queue_characters(
                    &ctx,
                    Arc::new(AnimePage {
                        id,
                        ..Default::default()
                    }),
                );
                assert_eq!(queued, enabled && id == 42);
                let target = super::super::preview::take_request(&ctx);
                assert_eq!(target.is_some(), queued);
                if let Some(target) = target {
                    assert!(matches!(
                        target,
                        crate::frontend::preview::Target::Cast {
                            media_id: 42,
                            page: 1,
                            ..
                        }
                    ));
                }
                assert!(take(&ctx).is_none());
            }
        }
    }

    #[test]
    fn context_menu_builds_the_page_only_after_a_selection() {
        use std::cell::Cell;

        let ctx = egui::Context::default();
        prepare(&ctx, &Library::default(), 0, true);
        let built = Cell::new(0);
        let render = |events| {
            crate::frontend::tests::run_ui(
                &ctx,
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    let response =
                        ui.allocate_response(egui::vec2(180.0, 240.0), egui::Sense::click());
                    show_with(&response, 42, None, || {
                        built.set(built.get() + 1);
                        AnimePage {
                            id: 42,
                            ..Default::default()
                        }
                    });
                },
            )
        };
        let click = |pos, button| {
            render(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                render(vec![egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
        };
        render(vec![]);
        click(egui::pos2(60.0, 60.0), egui::PointerButton::Secondary);
        let menu = render(vec![]);
        assert_eq!(built.get(), 0);
        let details = menu
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "View details" => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("open card menu");
        click(details, egui::PointerButton::Primary);
        assert_eq!(built.get(), 1);
        assert_eq!(take(&ctx).unwrap().action, Action::Details);
    }

    #[test]
    fn card_menu_right_click_selects_once_without_navigation() {
        for mode in [
            DefaultAddMode::Ask,
            DefaultAddMode::Sync,
            DefaultAddMode::WithoutSync,
        ] {
            for (label, expected) in [
                (
                    "Add to library",
                    Action::Add {
                        without_sync: false,
                    },
                ),
                ("Add to library", Action::Add { without_sync: true }),
                ("Preview", Action::Preview),
                ("View details", Action::Details),
                ("Meet the characters", Action::Characters),
                ("View on AniList", Action::AniList),
                ("Copy AniList link", Action::CopyAniListLink),
                ("Edit library entry…", Action::Edit),
                ("Favorite", Action::Favorite(true)),
                ("Exclude from sync", Action::ExcludeSync(true)),
                ("Unfavorite", Action::Favorite(false)),
                ("Include in sync", Action::ExcludeSync(false)),
            ] {
                let ctx = egui::Context::default();
                crate::frontend::configure_style(&ctx);
                if mode != DefaultAddMode::Ask {
                    ctx.data_mut(|data| {
                        data.insert_temp(egui::Id::unique("zanui-default-add-mode"), mode);
                    });
                }
                let page = AnimePage {
                    id: 42,
                    ..Default::default()
                };
                let mut library = Library::default();
                if matches!(
                    expected,
                    Action::Edit | Action::Remove | Action::Favorite(_) | Action::ExcludeSync(_)
                ) {
                    let entry = library.add(&page);
                    entry.favorite = expected == Action::Favorite(false);
                    entry.sync_disabled = expected == Action::ExcludeSync(false);
                }
                prepare(&ctx, &library, 0, true);
                let mut navigated = false;
                let mut render = |events| {
                    crate::frontend::tests::run_ui(
                        &ctx,
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(600.0, 600.0),
                            )),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            let response = ui
                                .allocate_response(egui::vec2(180.0, 240.0), egui::Sense::click());
                            show(&response, &page);
                            navigated |= response.navigation_clicked();
                        },
                    )
                };
                render(vec![]);
                render(vec![]);
                let pos = egui::pos2(60.0, 60.0);
                render(vec![egui::Event::PointerMoved(pos)]);
                for pressed in [true, false] {
                    render(vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Secondary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }]);
                }
                let output = render(vec![]);
                assert!(output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::epaint::Shape::Text(text) if text.galley.text() == "Meet the characters")
            }));
                let has_remove = output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::epaint::Shape::Text(text) if text.galley.text() == "Remove from library")
            });
                assert_eq!(has_remove, library.entry(42).is_some());
                assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Text(text) if ["Add with sync", "Add without sync"].contains(&text.galley.text())
                )));
                let target = output
                    .shapes
                    .iter()
                    .find_map(|shape| {
                        if let egui::epaint::Shape::Text(text) = &shape.shape {
                            (text.galley.text() == label)
                                .then_some(text.pos + text.galley.size() * 0.5)
                        } else {
                            None
                        }
                    })
                    .expect("menu item must be visible after right click");
                assert!(take(&ctx).is_none());
                render(vec![egui::Event::PointerMoved(target)]);
                for pressed in [true, false] {
                    render(vec![egui::Event::PointerButton {
                        pos: target,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }]);
                }
                if label == "Add to library" && mode == DefaultAddMode::Ask {
                    assert!(
                        take(&ctx).is_none(),
                        "Ask submenu must not add before a choice"
                    );
                    let output = render(vec![]);
                    let choice_label = if expected == (Action::Add { without_sync: true }) {
                        "Add without sync"
                    } else {
                        "Add with sync"
                    };
                    let pos = output
                        .shapes
                        .iter()
                        .rev()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Text(text) if text.galley.text() == choice_label => {
                                Some(text.pos + text.galley.size() * 0.5)
                            }
                            _ => None,
                        })
                        .expect("Ask submenu choice");
                    for pressed in [true, false] {
                        render(vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ]);
                    }
                }
                let expected = if label == "Add to library" && mode != DefaultAddMode::Ask {
                    Action::Add {
                        without_sync: mode.without_sync().unwrap_or(false),
                    }
                } else {
                    expected
                };
                assert!(!navigated);
                let command = take(&ctx).expect("menu selection queues command");
                assert_eq!(command.action, expected);
                assert_eq!(command.page.id, 42);
                assert!(take(&ctx).is_none());
                assert!(crate::frontend::preview::take_request(&ctx).is_none());
            }
        }
    }
}
