use super::{
    Context, FIELD_WIDTH, action, column,
    palette::{palette_fields, read_palette},
    row,
};
use crate::yoru_frontend::{
    catalog::styled_text_block,
    i18n::{language_name, tr},
    jumps::{self, Jump},
    theme,
};
use std::{cell::Cell, fmt::Display, rc::Rc, time::Duration};
use yoru::{
    NodeId, Ui,
    layout::{GridLayout, StackLayout},
    raw_elements::frame::Frame,
    utils::{Size, Vec2},
    widgets::{Button, CheckboxHandle, DropdownHandle, ScrollAreaHandle, Text},
};
use zanui::backend::{
    cache::{ANIME_PAGE_CACHE, ClearScope, storage::APP_STORAGE},
    rate_limit::{MAX_REQUEST_INTERVAL, MIN_REQUEST_INTERVAL, set_request_interval},
    settings::{
        ContinueWatchingSort, DefaultAddMode, MotionPreference, NOTIFICATION_POPUP_SECONDS,
        PeriodicAction, Settings, SettingsStore, ThemeMode, TitleLanguage, UiLanguage,
    },
};

mod keyboard;
mod providers;

const TAB_WIDTH: f32 = 148.0;
const CATEGORIES: [(Jump, &str, &str, super::super::Route); 7] = {
    use super::super::Route;
    [
        (
            Jump::Appearance,
            "appearance",
            "your_space_your_style_fine_tune_the",
            Route::Settings,
        ),
        (
            Jump::Content,
            "content",
            "choose_the_titles_and_content_you_want",
            Route::Library,
        ),
        (
            Jump::MangaProviders,
            "manga_providers",
            "manga_plugins_local_only",
            Route::Library,
        ),
        (
            Jump::Shortcuts,
            "shortcuts",
            "customize_keyboard_shortcuts_for_search_and_navigation",
            Route::Settings,
        ),
        (
            Jump::Notifications,
            "notifications",
            "choose_which_activity_appears_in_your_notifications",
            Route::Settings,
        ),
        (
            Jump::StorageNetwork,
            "storage_network",
            "balance_fast_browsing_with_your_disk_space",
            Route::Statistics,
        ),
        (
            Jump::Advanced,
            "advanced",
            "manage_library_backups_and_diagnostic_controls",
            Route::Settings,
        ),
    ]
};

thread_local! {
    static SELECTED: Cell<Jump> = const { Cell::new(Jump::Appearance) };
}

fn save_bar(ui: &mut Ui) -> NodeId {
    let mut notice = None;
    column(ui, |ui| {
        notice = Some(
            theme::text("Changes are saved automatically.")
                .color(theme::muted())
                .width(Size::Fill)
                .wrap(yoru::utils::Wrap::Word)
                .build(ui),
        );
    });
    notice.expect("save bar mounted")
}

fn pane<T>(
    ui: &mut Ui,
    nodes: &mut Vec<(Jump, NodeId)>,
    active: Jump,
    category: Jump,
    body: impl FnOnce(&mut Ui) -> T,
) -> T {
    let &(_, label, description, route) = CATEGORIES
        .iter()
        .find(|item| item.0 == category)
        .expect("settings category");
    let selected = active == category;
    let mut result = None;
    // Keep handles (and unsaved edits) alive, but hidden panes must also take up
    // zero height: Yoru measures invisible nodes as well as visible ones.
    let node = ui.stack(
        StackLayout::vertical(Size::Fill, pane_height(selected))
            .gap(super::PAGE_GAP)
            .visible(selected),
        |ui| {
            column(ui, |ui| {
                row(ui, |ui| {
                    let icon = ui.frame(Frame::new(
                        Size::Px(20.0),
                        Size::Px(22.0),
                        theme::alpha(theme::surface(), 0),
                    ));
                    super::super::chrome::draw_icon(ui, icon, route, theme::accent());
                    styled_text_block(ui, tr(label), 19.0, |text| text.bold());
                });
                summary(ui, tr(description));
            });
            result = Some(body(ui));
        },
    );
    nodes.push((category, node));
    result.expect("settings pane mounted")
}

fn pane_height(selected: bool) -> Size {
    if selected { Size::Auto } else { Size::Px(0.0) }
}

fn category_navigation(
    ui: &mut Ui,
    cx: &Context,
    area: ScrollAreaHandle,
    nav: NodeId,
    panes: Vec<(Jump, NodeId)>,
    dropdowns: Vec<DropdownHandle>,
) {
    let mut tabs = Vec::with_capacity(CATEGORIES.len());
    ui.child_of(nav, |ui| {
        for (category, label, ..) in CATEGORIES {
            let tab = Button::new(tr(label), TAB_WIDTH, 34.0)
                .style(theme::segment(category == SELECTED.get()))
                .build(ui);
            tabs.push((category, tab));
        }
    });
    let buttons = tabs.clone();
    let select = Rc::new(move |ui: &mut Ui, category| {
        // Dropdowns own a separate popup root that hiding their pane cannot hide.
        for dropdown in &dropdowns {
            dropdown.close(ui);
        }
        if SELECTED.replace(category) != category {
            ui.blur();
        }
        for &(jump, pane) in &panes {
            let selected = jump == category;
            if let Some(mut pane) = ui.stack_mut(pane) {
                pane.visible = selected;
                pane.geometry.height = pane_height(selected);
            }
        }
        for &(jump, tab) in &tabs {
            tab.set_style(ui, theme::segment(jump == category));
        }
        area.scroll_to(ui, Vec2::ZERO);
    });
    // Install every target on the page, not on its (possibly hidden) pane.
    for (category, tab) in buttons {
        let select_jump = select.clone();
        jumps::register(ui, cx, category, nav, move |ui, _| {
            select_jump(ui, category)
        });
        let select_tab = select.clone();
        tab.set_on_click(ui, move |ui| select_tab(ui, category));
    }
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, area: ScrollAreaHandle) {
    let initial = cx.settings.borrow().clone();
    area.clear(ui);
    area.scroll_to(ui, Vec2::ZERO);
    area.add(ui, |ui| {
        theme::text(tr("settings")).font_size(24.0).bold().build(ui);
        let notice = save_bar(ui);
        let navigation = ui.grid(
            GridLayout::new(Size::Fill, Size::Auto)
                .min_cell(TAB_WIDTH)
                .gap(8.0),
            |_| {},
        );
        let panes = ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |_| {});
        let active = SELECTED.get();
        let mut nodes = Vec::with_capacity(CATEGORIES.len());
        let mut dropdowns = Vec::new();
        ui.child_of(panes, |ui| {
            let appearance = pane(ui, &mut nodes, active, Jump::Appearance, |ui| {
                let interface = preference_panel(ui, "", tr("interface"), |ui| {
                    let language = setting_row(
                        ui,
                        tr("interface_language"),
                        tr("changes_menus_and_controls_not_media_titles"),
                        |ui| dropdown(ui, UiLanguage::ALL, initial.ui_language, language_name),
                    );
                    divider(ui);
                    let theme_choice = setting_row(
                        ui,
                        tr("theme"),
                        tr("follow_your_device_or_choose_light_or"),
                        |ui| {
                            dropdown(ui, ThemeMode::ALL, initial.theme_mode, |mode| match mode {
                                ThemeMode::System => tr("system"),
                                ThemeMode::Light => tr("light"),
                                ThemeMode::Dark => tr("dark"),
                            })
                        },
                    );
                    divider(ui);
                    let motion = setting_row(
                        ui,
                        tr("motion"),
                        tr("reduced_skips_movement_and_decorative_animation_while"),
                        |ui| {
                            dropdown(ui, MotionPreference::ALL, initial.motion, |motion| {
                                match motion {
                                    MotionPreference::Full => tr("full"),
                                    MotionPreference::Reduced => tr("reduced"),
                                }
                            })
                        },
                    );
                    (language, theme_choice, motion)
                });
                let page = preference_panel(ui, "", tr("page_appearance"), |ui| {
                    summary(ui, tr("customize_translucent_page_surfaces_and_the_home"));
                    let glass = theme::checkbox(tr("glass_pages"), FIELD_WIDTH)
                        .checked(initial.glass_home_page)
                        .build(ui);
                    let spotlight = theme::checkbox(tr("spotlight"), FIELD_WIDTH)
                        .checked(initial.use_spotlight_banner_for_home_background)
                        .build(ui);
                    summary(ui, tr("use_the_first_spotlight_title_s_banner"));
                    let tint =
                        theme::checkbox(tr("show_glass_background_accent_tint"), FIELD_WIDTH)
                            .checked(initial.show_glass_background_accent_tint)
                            .build(ui);
                    (glass, spotlight, tint)
                });
                let colors = preference_panel(ui, "", "Custom colors", |ui| {
                    let custom = theme::checkbox("Use custom colors", FIELD_WIDTH)
                        .checked(initial.custom_theme)
                        .build(ui);
                    let palette = palette_fields(ui, cx, area.root, &custom, initial.theme_palette);
                    (custom, palette)
                });
                (interface, page, colors)
            });
            let (
                (language, theme_choice, motion),
                (glass, spotlight_background, accent_tint),
                (custom, palette),
            ) = appearance;
            let (title, sort, add_mode, adult) =
                pane(ui, &mut nodes, active, Jump::Content, |ui| {
                    preference_panel(ui, "", tr("content_preferences"), |ui| {
                        let title = setting_row(
                            ui,
                            tr("anime_title_language"),
                            "Falls back to the available title when a translation is missing.",
                            |ui| {
                                dropdown(
                                    ui,
                                    TitleLanguage::ALL,
                                    initial.title_language,
                                    TitleLanguage::label,
                                )
                            },
                        );
                        divider(ui);
                        let sort = setting_row(ui, "Continue watching order", "", |ui| {
                            dropdown(
                                ui,
                                ContinueWatchingSort::ALL,
                                initial.continue_watching_sort,
                                ContinueWatchingSort::label,
                            )
                        });
                        divider(ui);
                        let add_mode = setting_row(
                            ui,
                            tr("default_add_mode"),
                            tr("choose_how_future_additions_are_added_explicit"),
                            |ui| {
                                dropdown(
                                    ui,
                                    DefaultAddMode::ALL,
                                    initial.default_add_mode,
                                    DefaultAddMode::label,
                                )
                            },
                        );
                        divider(ui);
                        let adult = theme::checkbox("Allow adult titles", FIELD_WIDTH)
                            .checked(initial.enable_hentai)
                            .build(ui);
                        (title, sort, add_mode, adult)
                    })
                });
            let (request, (sync, periodic)) =
                pane(ui, &mut nodes, active, Jump::StorageNetwork, |ui| {
                    let request = preference_panel(ui, "", "Network pacing", |ui| {
                        setting_row(
                            ui,
                            "AniList request spacing (milliseconds)",
                            "Control how often ZanUI sends requests to AniList.",
                            |ui| {
                                let request = theme::input(FIELD_WIDTH).build(ui);
                                request.set_text(ui, &initial.request_interval_ms.to_string());
                                request
                            },
                        )
                    });
                    preference_panel(ui, "", "Cache storage", |ui| cache_controls(ui, cx, area));
                    let automatic = preference_panel(ui, "AniList", tr("automatic_sync"), |ui| {
                        sync_controls(ui, &initial)
                    });
                    (request, automatic)
                });
            let (popups, popup_seconds) = pane(ui, &mut nodes, active, Jump::Notifications, |ui| {
                preference_panel(ui, "", tr("notification_preferences"), |ui| {
                    summary(ui, tr("notifications_are_kept_for_this_session_changes"));
                    let popups = theme::checkbox(tr("show_notification_popups"), FIELD_WIDTH)
                        .checked(initial.show_notification_popups)
                        .build(ui);
                    divider(ui);
                    let seconds = setting_row(ui, tr("notification_popup_duration"), "", |ui| {
                        dropdown(
                            ui,
                            NOTIFICATION_POPUP_SECONDS,
                            initial.notification_popup_seconds,
                            |seconds| format!("{seconds}{}", tr("notification_seconds_suffix")),
                        )
                    });
                    (popups, seconds)
                })
            });

            dropdowns.extend(
                [
                    &language,
                    &theme_choice,
                    &motion,
                    &title,
                    &sort,
                    &add_mode,
                    &periodic,
                    &popup_seconds,
                ]
                .into_iter()
                .cloned(),
            );
            let context = cx.clone();
            let mut baseline = initial;
            let mut last_error: Option<String> = None;
            let mut failed: Option<Settings> = None;
            // `on_update` only attaches to frames, so watch from an empty one.
            let watcher = ui.frame(Frame::new(Size::Fill, Size::Px(0.0), theme::alpha(theme::surface(), 0)));
            ui.on_update(watcher, move |ui, _| {
                let min = MIN_REQUEST_INTERVAL.as_millis() as u64;
                let max = MAX_REQUEST_INTERVAL.as_millis() as u64;
                let Some(interval) = request
                    .text()
                    .trim()
                    .parse::<u64>()
                    .ok()
                    .filter(|n| (min..=max).contains(n))
                else {
                    let error = format!("Request spacing must be between {min} and {max} ms.");
                    if last_error.as_ref() != Some(&error) {
                        Text::set_text(ui, notice, &error);
                        last_error = Some(error);
                    }
                    return;
                };
                let theme_palette = match read_palette(&palette) {
                    Ok(palette) => palette,
                    Err(error) => {
                        if last_error.as_ref() != Some(&error) {
                            Text::set_text(ui, notice, &error);
                            last_error = Some(error);
                        }
                        return;
                    }
                };
                let mut next = Settings {
                    ui_language: selected(&language, UiLanguage::ALL, baseline.ui_language),
                    title_language: selected(&title, TitleLanguage::ALL, baseline.title_language),
                    continue_watching_sort: selected(
                        &sort,
                        ContinueWatchingSort::ALL,
                        baseline.continue_watching_sort,
                    ),
                    enable_hentai: adult.is_checked(),
                    default_add_mode: selected(
                        &add_mode,
                        DefaultAddMode::ALL,
                        baseline.default_add_mode,
                    ),
                    request_interval_ms: interval,
                    theme_mode: selected(&theme_choice, ThemeMode::ALL, baseline.theme_mode),
                    custom_theme: custom.is_checked(),
                    theme_palette,
                    motion: selected(&motion, MotionPreference::ALL, baseline.motion),
                    glass_home_page: glass.is_checked(),
                    use_spotlight_banner_for_home_background: spotlight_background.is_checked(),
                    show_glass_background_accent_tint: accent_tint.is_checked(),
                    show_notification_popups: popups.is_checked(),
                    notification_popup_seconds: selected(
                        &popup_seconds,
                        NOTIFICATION_POPUP_SECONDS,
                        baseline.notification_popup_seconds,
                    ),
                    ..baseline.clone()
                };
                read_sync_controls(&sync, &periodic, &mut next);
                if next == baseline || failed.as_ref() == Some(&next) {
                    return;
                }
                match commit(&context, &baseline, &next) {
                    Ok(_) => {
                        baseline = next;
                        last_error = None;
                        Text::set_text(ui, notice, "Settings saved.");
                    }
                    Err(error) => {
                        // Retry only after the controls change again.
                        failed = Some(next);
                        if last_error.as_ref() != Some(&error) {
                            Text::set_text(ui, notice, &error);
                            last_error = Some(error);
                        }
                    }
                }
            });
            pane(ui, &mut nodes, active, Jump::Shortcuts, |ui| {
                keyboard::mount(ui, cx)
            });
            pane(ui, &mut nodes, active, Jump::MangaProviders, |ui| {
                providers::mount(ui, cx)
            });
            pane(ui, &mut nodes, active, Jump::Advanced, |ui| {
                preference_panel(ui, "", "", |ui| super::backups::mount(ui, cx, area.root));
            });
        });
        category_navigation(ui, cx, area, navigation, nodes, dropdowns);
    });
}

pub(super) fn preference_panel<T>(
    ui: &mut Ui,
    eyebrow: &str,
    title: &str,
    body: impl FnOnce(&mut Ui) -> T,
) -> T {
    let panel = ui.frame(
        Frame::new(Size::Fill, Size::Auto, theme::surface())
            .border(1.0, theme::border())
            .radius(10),
    );
    let mut result = None;
    ui.child_of(panel, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto)
                .padding(14.0)
                .gap(10.0),
            |ui| {
                if !eyebrow.is_empty() || !title.is_empty() {
                    ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Auto).gap(3.0),
                        |ui| {
                            if !eyebrow.is_empty() {
                                theme::text(&eyebrow.to_uppercase())
                                    .font_size(11.0)
                                    .bold()
                                    .color(theme::accent())
                                    .build(ui);
                            }
                            if !title.is_empty() {
                                styled_text_block(ui, title, 18.0, |text| text.bold());
                            }
                        },
                    );
                }
                result = Some(body(ui));
            },
        );
    });
    result.expect("panel body mounted")
}

pub(super) fn summary(ui: &mut Ui, text: &str) {
    styled_text_block(ui, text, 13.0, |text| text.color(theme::muted()));
}

pub(super) fn sync_controls(ui: &mut Ui, settings: &Settings) -> (CheckboxHandle, DropdownHandle) {
    let edits = theme::checkbox(tr("sync_edits_automatically"), FIELD_WIDTH)
        .checked(settings.sync_after_edits)
        .build(ui);
    summary(ui, tr("uploads_pending_edits_3_seconds_after_your"));
    let periodic = choices(
        ui,
        tr("every_7_minutes_30_seconds"),
        PeriodicAction::ALL,
        settings.periodic_action,
        |action| match action {
            PeriodicAction::Nothing => tr("nothing"),
            PeriodicAction::Sync => tr("sync"),
            PeriodicAction::Pull => tr("pull"),
        },
    );
    summary(
        ui,
        tr("nothing_disables_periodic_work_sync_uploads_pending"),
    );
    (edits, periodic)
}

pub(super) fn read_sync_controls(
    edits: &CheckboxHandle,
    periodic: &DropdownHandle,
    settings: &mut Settings,
) {
    settings.sync_after_edits = edits.is_checked();
    settings.periodic_action = selected(periodic, PeriodicAction::ALL, settings.periodic_action);
}

pub(super) fn commit(cx: &Context, before: &Settings, after: &Settings) -> Result<bool, String> {
    let changed = save_changes(before, after)?;
    if changed {
        apply_changes(&mut cx.settings.borrow_mut(), before, after);
        if before.request_interval_ms != after.request_interval_ms {
            set_request_interval(Duration::from_millis(after.request_interval_ms));
        }
        super::sync::configure(&cx.settings.borrow());
        if before.ui_language != after.ui_language {
            cx.waker.request_redraw();
        }
    }
    Ok(changed)
}

fn divider(ui: &mut Ui) {
    ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));
}

fn setting_row<T>(
    ui: &mut Ui,
    title: &str,
    description: &str,
    control: impl FnOnce(&mut Ui) -> T,
) -> T {
    fn columns(window: f32) -> usize {
        let width = window
            - super::super::rail_width(window)
            - 2.0 * super::super::chrome::page_inset(window)
            - 28.0;
        if width >= 2.0 * FIELD_WIDTH + 16.0 {
            2
        } else {
            1
        }
    }
    let mut result = None;
    let mut count = columns(ui.window_size().x());
    let frame = ui.frame(Frame::new(
        Size::Fill,
        Size::Auto,
        theme::alpha(theme::surface(), 0),
    ));
    let mut grid = frame;
    ui.child_of(frame, |ui| {
        grid = ui.grid(
            GridLayout::new(Size::Fill, Size::Auto)
                .columns(count)
                .gap(16.0),
            |ui| {
                column(ui, |ui| {
                    styled_text_block(ui, title, 14.0, |text| text.bold());
                    if !description.is_empty() {
                        summary(ui, description);
                    }
                });
                result = Some(control(ui));
            },
        );
    });
    ui.on_update(frame, move |ui, _| {
        let next = columns(ui.window_size().x());
        if count != next {
            count = next;
            if let Some(mut grid) = ui.grid_mut(grid) {
                grid.columns = count;
            }
        }
    });
    result.expect("settings control mounted")
}

fn field_heading(ui: &mut Ui, text: &str) {
    theme::text(text).bold().build(ui);
}

fn cache_controls(ui: &mut Ui, cx: &Context, area: ScrollAreaHandle) {
    use std::{cell::Cell, rc::Rc};
    summary(
        ui,
        "Clear cached data without deleting either library or manga bookmarks.",
    );
    let notice = theme::text("Inspect cached payload or choose what to clear.").build(ui);
    let selected = Rc::new(Cell::new(None::<(ClearScope, &str)>));
    let busy = Rc::new(Cell::new(false));
    row(ui, |ui| {
        let cx = cx.clone();
        let busy = busy.clone();
        let selected = selected.clone();
        action(ui, "Inspect cache", 116.0, move |ui| {
            if busy.replace(true) {
                return;
            }
            selected.set(None);
            Text::set_text(ui, notice, "Checking cache usage…");
            let busy = busy.clone();
            cx.task(
                ui,
                area.root,
                async {
                    tokio::task::spawn_blocking(|| {
                        APP_STORAGE.size_bytes().map_err(|error| error.to_string())
                    })
                    .await
                    .map_err(|error| error.to_string())?
                },
                move |ui, result| {
                    busy.set(false);
                    let message = match result {
                        Ok(bytes) => format!(
                            "{:.1} MiB of cached payload. The database file may be larger.",
                            bytes as f64 / (1024.0 * 1024.0)
                        ),
                        Err(error) => error,
                    };
                    Text::set_text(ui, notice, &message);
                },
            );
        });
    });
    row(ui, |ui| {
        for (caption, scope, description) in [
            ("Clear images…", ClearScope::Images, "cached images"),
            ("Clear metadata…", ClearScope::Metadata, "cached metadata"),
            ("Clear both…", ClearScope::All, "images and metadata"),
        ] {
            let selected = selected.clone();
            let busy = busy.clone();
            action(ui, caption, 130.0, move |ui| {
                if !busy.get() {
                    selected.set(Some((scope, description)));
                    Text::set_text(
                        ui,
                        notice,
                        &format!("Clear {description}? Choose Confirm clear or Cancel."),
                    );
                }
            });
        }
    });
    row(ui, |ui| {
        let cx = cx.clone();
        let choice = selected.clone();
        let clearing = busy.clone();
        action(ui, "Confirm clear", 116.0, move |ui| {
            if clearing.get() {
                return;
            }
            let Some((scope, description)) = choice.take() else {
                return;
            };
            clearing.set(true);
            Text::set_text(ui, notice, &format!("Clearing {description}…"));
            let clearing = clearing.clone();
            cx.task(
                ui,
                area.root,
                async move {
                    tokio::task::spawn_blocking(move || {
                        ANIME_PAGE_CACHE
                            .clear_scope(scope)
                            .map_err(|error| error.to_string())
                    })
                    .await
                    .map_err(|error| error.to_string())?
                },
                move |ui, result| {
                    clearing.set(false);
                    let message =
                        result.map_or_else(|error| error, |()| format!("Cleared {description}."));
                    Text::set_text(ui, notice, &message);
                },
            );
        });
        action(ui, "Cancel", 74.0, move |ui| {
            if selected.take().is_some() {
                Text::set_text(ui, notice, "Cache unchanged.");
            }
        });
    });
}

fn choices<T: Copy + PartialEq, D: Display>(
    ui: &mut Ui,
    caption: &str,
    values: impl IntoIterator<Item = T>,
    value: T,
    name: impl Fn(T) -> D,
) -> DropdownHandle {
    let mut control = None;
    column(ui, |ui| {
        field_heading(ui, caption);
        control = Some(dropdown(ui, values, value, name));
    });
    control.expect("dropdown mounted")
}

fn dropdown<T: Copy + PartialEq, D: Display>(
    ui: &mut Ui,
    values: impl IntoIterator<Item = T>,
    value: T,
    name: impl Fn(T) -> D,
) -> DropdownHandle {
    let values: Vec<_> = values.into_iter().collect();
    let index = values.iter().position(|&v| v == value).unwrap_or(0);
    theme::dropdown(values.into_iter().map(|v| name(v).to_string()), FIELD_WIDTH)
        .selected(index)
        .build(ui)
}

fn selected<T: Copy>(
    handle: &DropdownHandle,
    values: impl IntoIterator<Item = T>,
    fallback: T,
) -> T {
    handle
        .selected()
        .and_then(|i| values.into_iter().nth(i))
        .unwrap_or(fallback)
}

fn save_changes(before: &Settings, after: &Settings) -> Result<bool, String> {
    if before == after {
        return Ok(false);
    }
    // Saving only fields changed in this screen preserves presets, bookmarks,
    // custom themes and other settings not represented by its controls.
    let store = SettingsStore::open()?;
    let mut disk = store.load()?;
    apply_changes(&mut disk, before, after);
    store.save(&disk)?;
    Ok(true)
}

fn apply_changes(target: &mut Settings, before: &Settings, after: &Settings) {
    macro_rules! update {
        ($($field:ident),+ $(,)?) => { $(
            if before.$field != after.$field { target.$field = after.$field; }
        )+ };
    }
    update!(
        ui_language,
        title_language,
        continue_watching_sort,
        enable_hentai,
        default_add_mode,
        request_interval_ms,
        theme_mode,
        custom_theme,
        theme_palette,
        motion,
        sync_after_edits,
        periodic_action,
        glass_home_page,
        use_spotlight_banner_for_home_background,
        show_glass_background_accent_tint,
        show_notification_popups,
        notification_popup_seconds,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_language_and_title_language_are_independent() {
        let before = Settings::default();
        let after = Settings {
            ui_language: UiLanguage::Japanese,
            ..before.clone()
        };
        let mut target = Settings {
            title_language: TitleLanguage::Romaji,
            ..before.clone()
        };
        apply_changes(&mut target, &before, &after);
        assert_eq!(target.ui_language, UiLanguage::Japanese);
        assert_eq!(target.title_language, TitleLanguage::Romaji);

        let after = Settings {
            title_language: TitleLanguage::English,
            ..before.clone()
        };
        apply_changes(&mut target, &before, &after);
        assert_eq!(target.ui_language, UiLanguage::Japanese);
        assert_eq!(target.title_language, TitleLanguage::English);
    }

    #[test]
    fn appearance_and_popup_edits_round_trip_through_the_shared_store() {
        let before = Settings::default();
        let after = Settings {
            glass_home_page: false,
            use_spotlight_banner_for_home_background: true,
            show_glass_background_accent_tint: false,
            show_notification_popups: true,
            notification_popup_seconds: *NOTIFICATION_POPUP_SECONDS.start(),
            ..before.clone()
        };
        let mut nonce = [0; 8];
        getrandom::fill(&mut nonce).unwrap();
        let dir = std::env::temp_dir().join(format!(
            "zanui-yoru-settings-{:x}",
            u64::from_le_bytes(nonce)
        ));
        let store = SettingsStore::at(dir.join("settings.rkyv"));
        let untouched = Settings {
            ui_language: UiLanguage::Japanese,
            interface_scale: 1.25,
            sync_after_edits: false,
            notify_sync_complete: false,
            ..before.clone()
        };
        store.save(&untouched).unwrap();
        let mut disk = store.load().unwrap();
        apply_changes(&mut disk, &before, &after);
        store.save(&disk).unwrap();
        let saved = store.load().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            saved,
            Settings {
                ui_language: untouched.ui_language,
                interface_scale: untouched.interface_scale,
                sync_after_edits: untouched.sync_after_edits,
                notify_sync_complete: untouched.notify_sync_complete,
                ..after
            }
        );
    }

    #[test]
    fn account_sync_save_only_merges_changed_sync_preferences() {
        let before = Settings {
            periodic_action: PeriodicAction::Nothing,
            ..Settings::default()
        };
        let after = Settings {
            periodic_action: PeriodicAction::Pull,
            ..before.clone()
        };
        let mut current = Settings {
            sync_after_edits: !before.sync_after_edits,
            show_notification_popups: !before.show_notification_popups,
            ..before.clone()
        };
        let expected = Settings {
            periodic_action: PeriodicAction::Pull,
            ..current.clone()
        };
        apply_changes(&mut current, &before, &after);
        assert_eq!(current, expected);
    }

    #[test]
    fn preference_edit_preserves_fields_not_changed_in_the_form() {
        let before = Settings::default();
        let after = Settings {
            title_language: TitleLanguage::Romaji,
            ..before.clone()
        };
        let mut disk = Settings {
            title_language: TitleLanguage::English,
            theme_mode: ThemeMode::Dark,
            favorite_studios: [42].into(),
            ..before.clone()
        };
        apply_changes(&mut disk, &before, &after);
        assert_eq!(disk.title_language, TitleLanguage::Romaji);
        assert_eq!(disk.theme_mode, ThemeMode::Dark);
        assert!(disk.favorite_studios.contains(&42));
    }
}
