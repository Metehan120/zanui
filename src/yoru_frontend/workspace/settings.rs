use super::{
    Context, FIELD_WIDTH,
    palette::{palette_fields, palette_focused, pick_color, read_palette},
    row,
};
use crate::yoru_frontend::{
    CLEAR,
    catalog::{self, styled_text_block},
    chrome,
    controls::{self, Button},
    fonts,
    i18n::{language_name, tr},
    jumps::{self, Jump},
    markdown, modal, motion, policies, sidebar, theme, updates,
};
use std::{
    cell::Cell,
    fmt::Display,
    rc::Rc,
    time::{Duration, Instant},
};
use yoru::{
    NodeId, Ui,
    layout::{Align, Axis, Padding, StackLayout},
    raw_elements::frame::Frame,
    utils::{Color, Cursor, Font, Icon, Size, Vec2},
    widgets::{
        CheckboxHandle, DropdownHandle, ScrollArea, ScrollAreaHandle, Slider, SliderStyle, Text,
        ToggleHandle,
    },
};
use zanui::backend::{
    rate_limit::{DEFAULT_REQUEST_INTERVAL, MAX_REQUEST_INTERVAL, set_request_interval},
    settings::{
        Accent, Backdrop, ContinueWatchingSort, CornerStyle, DefaultAddMode, Look,
        MotionPreference, NOTIFICATION_POPUP_SECONDS, Page, PeriodicAction, PosterSize, Settings,
        SettingsStore, SidebarMode, Spoilers, ThemeMode, TitleLanguage, UiLanguage,
    },
};

mod cache;
mod keyboard;
mod providers;
mod theme_editor;

/// The categories, in a list beside the page.
const NAV_WIDTH: f32 = 188.0;
const NAV_ICON_WIDTH: f32 = 46.0;
const NAV_GAP: f32 = 24.0;
/// Longer lines would part a setting from its control.
const MAX_WIDTH: f32 = 1040.0;
const CATEGORIES: [(Jump, &'static str, &'static str, Icon); 7] = [
    (
        Jump::Appearance,
        "appearance",
        "your_space_your_style_fine_tune_the",
        Icon::Palette,
    ),
    (
        Jump::Content,
        "content",
        "choose_the_titles_and_content_you_want",
        Icon::Film,
    ),
    (
        Jump::MangaProviders,
        "manga_providers",
        "manga_plugins_local_only",
        Icon::Plug,
    ),
    (
        Jump::Shortcuts,
        "shortcuts",
        "customize_keyboard_shortcuts_for_search_and_navigation",
        Icon::Keyboard,
    ),
    (
        Jump::Notifications,
        "notifications",
        "choose_which_activity_appears_in_your_notifications",
        Icon::Bell,
    ),
    (
        Jump::StorageNetwork,
        "storage_network",
        "balance_fast_browsing_with_your_disk_space",
        Icon::HardDrive,
    ),
    (
        Jump::Advanced,
        "advanced",
        "manage_library_backups_and_diagnostic_controls",
        Icon::Wrench,
    ),
];

/// Pages on the website, below the categories.
const LINKS: [(&str, &str, Icon); 2] = [
    ("terms", policies::TERMS, Icon::FileText),
    ("privacy_policy", policies::PRIVACY, Icon::Shield),
];

thread_local! {
    static SELECTED: Cell<Jump> = const { Cell::new(Jump::Appearance) };
    /// Where the page was scrolled to when it last saved. New colors, glass or language draw the
    /// whole page again right after that.
    static SAVED_AT: Cell<Option<(Instant, Vec2)>> = const { Cell::new(None) };
}

fn page_width(ui: &Ui) -> f32 {
    let window = ui.window_size().x();
    window - super::super::rail_width(window) - 2.0 * super::super::chrome::page_inset(window)
}

fn nav_width(ui: &Ui) -> f32 {
    if page_width(ui) < 700.0 {
        NAV_ICON_WIDTH
    } else {
        NAV_WIDTH
    }
}

fn content_width(ui: &Ui) -> f32 {
    (page_width(ui) - nav_width(ui) - NAV_GAP).clamp(1.0, MAX_WIDTH)
}

/// What wide windows leave free on each side of the settings, which sit in the middle of the
/// space beside the categories.
fn side_margin(ui: &Ui) -> f32 {
    ((page_width(ui) - nav_width(ui) - NAV_GAP - content_width(ui)) / 2.0).max(0.0)
}

/// Calls `apply` now and whenever the measured value changes.
fn follow<T: PartialEq + 'static>(
    ui: &mut Ui,
    frame: NodeId,
    measure: impl Fn(&Ui) -> T + 'static,
    apply: impl Fn(&mut Ui, &T) + 'static,
) {
    let mut last = measure(ui);
    apply(ui, &last);
    ui.on_update(frame, move |ui, _| {
        let next = measure(ui);
        if next != last {
            last = next;
            apply(ui, &last);
        }
    });
}

fn empty_frame(ui: &mut Ui) -> NodeId {
    ui.frame(Frame::new(Size::Fill, Size::Px(0.0), CLEAR))
}

fn pane<T>(
    ui: &mut Ui,
    nodes: &mut Vec<(Jump, NodeId)>,
    active: Jump,
    category: Jump,
    body: impl FnOnce(&mut Ui) -> T,
) -> T {
    let &(_, label, description, _) = CATEGORIES
        .iter()
        .find(|item| item.0 == category)
        .expect("settings category");
    let mut result = None;
    // Keep handles (and unsaved edits) alive; a hidden pane takes no room.
    let node = ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto)
            .gap(14.0)
            .visible(active == category),
        |ui| {
            super::library::page_header(ui, tr(label), tr(description));
            result = Some(body(ui));
        },
    );
    nodes.push((category, node));
    result.expect("settings pane mounted")
}

/// Settings that only matter while a switch is on, and only show then.
#[derive(Clone, Copy)]
struct Dependent(NodeId);

impl Dependent {
    fn mount<T>(ui: &mut Ui, shown: bool, body: impl FnOnce(&mut Ui) -> T) -> (Self, T) {
        let mut result = None;
        let node = ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto)
                .gap(ROW_GAP)
                .visible(shown),
            |ui| result = Some(body(ui)),
        );
        (Self(node), result.expect("dependent settings mounted"))
    }

    fn show(self, ui: &mut Ui, shown: bool) {
        if let Some(mut stack) = ui.stack_mut(self.0) {
            stack.visible = shown;
        }
    }

    fn follow(self, switch: &ToggleHandle) {
        switch.set_on_change(move |ui, on| self.show(ui, on));
    }
}

#[derive(Clone)]
struct NavItem {
    /// None for a link, which is never the selected one.
    category: Option<Jump>,
    root: NodeId,
    label: NodeId,
    icon: NodeId,
    active: Rc<Cell<bool>>,
}

impl NavItem {
    fn build(ui: &mut Ui, category: Option<Jump>, label: &'static str, icon: Icon) -> Self {
        let root = ui.frame(chrome::rail_row(NAV_WIDTH));
        let mut parts = None;
        ui.child_of(root, |ui| {
            let label = chrome::rail_label(tr(label), NAV_WIDTH - 49.0).build(ui);
            parts = Some((
                label,
                chrome::rail_icon(icon, theme::muted(), 14.5).build(ui),
            ));
        });
        let (label, icon) = parts.expect("navigation row builds its label");
        let item = Self {
            category,
            root,
            label,
            icon,
            active: Rc::default(),
        };
        if let Some(mut frame) = ui.frame_mut(root) {
            let (enter, leave) = (item.clone(), item.clone());
            frame.set_on_hover(move |ui, (mut style, _)| style.color = enter.paint(ui, true));
            frame.set_on_leave(move |ui, (mut style, _)| style.color = leave.paint(ui, false));
        }
        item.select(ui, SELECTED.get());
        item
    }

    fn paint(&self, ui: &mut Ui, hover: bool) -> Color {
        chrome::tab_content(ui, self.label, self.icon, self.active.get(), hover);
        chrome::tab_fill(self.active.get(), hover)
    }

    fn select(&self, ui: &mut Ui, category: Jump) {
        self.active.set(self.category == Some(category));
        let color = self.paint(ui, false);
        if let Some(mut frame) = ui.frame_mut(self.root) {
            frame.style.color = color;
        }
    }

    fn resize(&self, ui: &mut Ui, width: f32) {
        if let Some(mut frame) = ui.frame_mut(self.root) {
            frame.geometry.width = Size::Px(width);
        }
        if let Some(mut label) = ui.text_mut(self.label) {
            label.visible = width == NAV_WIDTH;
        }
    }
}

fn category_navigation(
    ui: &mut Ui,
    cx: &Context,
    area: ScrollAreaHandle,
    nav: NodeId,
    panes: Vec<(Jump, NodeId)>,
    dropdowns: Vec<DropdownHandle>,
) {
    let mut items = Vec::with_capacity(CATEGORIES.len());
    let mut links = Vec::with_capacity(LINKS.len());
    let mut watcher = nav;
    ui.child_of(nav, |ui| {
        for (category, label, _, icon) in CATEGORIES {
            let item = NavItem::build(ui, Some(category), label, icon);
            theme::tooltip(tr(label)).attach(ui, item.root);
            items.push(item);
        }
        divider(ui);
        for (label, url, icon) in LINKS {
            let item = NavItem::build(ui, None, label, icon);
            theme::tooltip(tr(label)).attach(ui, item.root);
            let cx = cx.clone();
            if let Some(mut frame) = ui.frame_mut(item.root) {
                frame.set_on_click(move |ui, _| {
                    policies::open(ui, &cx, nav, label, url);
                });
            }
            links.push(item);
        }
        watcher = empty_frame(ui);
    });
    let rows: Vec<_> = items.iter().chain(&links).cloned().collect();
    follow(ui, watcher, nav_width, move |ui, &width| {
        if let Some(mut nav) = ui.stack_mut(nav) {
            nav.geometry.width = Size::Px(width);
        }
        for row in &rows {
            row.resize(ui, width);
        }
    });
    let rows = items.clone();
    let select = Rc::new(move |ui: &mut Ui, category| {
        // Dropdowns own a separate popup root that hiding their pane cannot hide.
        for dropdown in &dropdowns {
            dropdown.close(ui);
        }
        if SELECTED.replace(category) != category {
            ui.blur();
        }
        for &(jump, pane) in &panes {
            if let Some(mut pane) = ui.stack_mut(pane) {
                pane.visible = jump == category;
            }
        }
        for row in &rows {
            row.select(ui, category);
        }
        area.scroll_to(ui, Vec2::ZERO);
    });
    // Install every target on the page, not on its (possibly hidden) pane.
    for item in items {
        let Some(category) = item.category else {
            continue;
        };
        let select_jump = select.clone();
        jumps::register(ui, cx, category, nav, move |ui, _| {
            select_jump(ui, category)
        });
        let select_item = select.clone();
        if let Some(mut frame) = ui.frame_mut(item.root) {
            frame.set_on_click(move |ui, _| select_item(ui, category));
        }
    }
}

/// Mounts the page: the categories stay in place while the settings beside them scroll.
pub(super) fn mount(ui: &mut Ui, cx: &Context, parent: NodeId) {
    let inset = chrome::page_inset(ui.window_size().x());
    ui.child_of(parent, |ui| {
        ui.stack(StackLayout::horizontal(Size::Fill, Size::Fill), |ui| {
            let mut nav = None;
            ui.stack(
                StackLayout::vertical(Size::Auto, Size::Fill)
                    .padding(Padding {
                        top: super::PAGE_TOP,
                        bottom: 0.0,
                        left: inset,
                        right: 0.0,
                    })
                    .gap(12.0),
                |ui| {
                    nav = Some(ui.stack(
                        StackLayout::vertical(Size::Px(nav_width(ui)), Size::Auto).gap(4.0),
                        |_| {},
                    ));
                },
            );
            ui.stack(StackLayout::vertical(Size::Fill, Size::Fill), |ui| {
                let notice = ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto)
                        .padding(Padding {
                            top: super::PAGE_TOP,
                            bottom: 0.0,
                            left: NAV_GAP,
                            right: inset,
                        })
                        .gap(8.0)
                        .visible(false),
                    |_| {},
                );
                let area = ScrollArea::new(Size::Fill, Size::Fill)
                    .padding(Padding {
                        top: super::PAGE_TOP,
                        bottom: 24.0,
                        left: NAV_GAP,
                        right: inset,
                    })
                    .scroll_bar(true)
                    .build(ui, |_| {});
                crate::yoru_frontend::drag_scroll::vertical(area.root);
                let nav = nav.expect("navigation column mounted");
                follow(ui, area.root, side_margin, move |ui, &margin| {
                    if let Some(mut content) = ui.stack_mut(area.content) {
                        content.padding.left = NAV_GAP + margin;
                    }
                    if let Some(mut notice) = ui.stack_mut(notice) {
                        notice.padding.left = NAV_GAP + margin;
                        notice.padding.right = inset + margin;
                    }
                });
                mount_panes(ui, &cx.clipped_to(area.root), area, nav, notice);
                if let Some((_, scroll)) = SAVED_AT
                    .take()
                    .filter(|(at, _)| at.elapsed() < Duration::from_secs(1))
                {
                    motion::after_layout(ui, area.root, move |ui, _| area.scroll_to(ui, scroll));
                }
            });
        });
    });
}

fn mount_panes(
    ui: &mut Ui,
    cx: &Context,
    area: ScrollAreaHandle,
    navigation: NodeId,
    notice: NodeId,
) {
    let initial = cx.settings.borrow().clone();
    area.add(ui, |ui| {
        let retry = Rc::new(Cell::new(false));
        let panes = ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |_| {});
        let active = SELECTED.get();
        let mut nodes = Vec::with_capacity(CATEGORIES.len());
        let mut dropdowns = Vec::new();
        ui.child_of(panes, |ui| {
            let sizer = empty_frame(ui);
            follow(ui, sizer, content_width, move |ui, &width| {
                if let Some(mut panes) = ui.stack_mut(panes) {
                    panes.geometry.width = Size::Px(width);
                }
            });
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
                    let accent =
                        setting_row(ui, tr("accent_color"), tr("accent_color_hint"), |ui| {
                            // Custom colors have an accent of their own.
                            let current = (!initial.custom_theme).then_some(initial.look.accent);
                            accent_dots(ui, cx, current, &initial)
                        });
                    divider(ui);
                    let fonts_context = cx.clone();
                    let font = match initial.look.font.as_str() {
                        "" => tr("font_system"),
                        name => name,
                    };
                    setting_row(ui, tr("font"), tr("font_hint"), |ui| {
                        action(ui, font, FIELD_WIDTH, move |ui| {
                            fonts::open(ui, &fonts_context)
                        })
                    });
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
                    divider(ui);
                    let scale = setting_row(
                        ui,
                        tr("interface_scale"),
                        tr("adjust_the_size_of_the_interface"),
                        |ui| {
                            slider(
                                ui,
                                Range {
                                    fraction: |scale: f32| {
                                        (scale - SCALE_MIN) / (SCALE_MAX - SCALE_MIN)
                                    },
                                    value: |fraction| {
                                        let raw = SCALE_MIN + fraction * (SCALE_MAX - SCALE_MIN);
                                        ((raw / SCALE_STEP).round() * SCALE_STEP)
                                            .clamp(SCALE_MIN, SCALE_MAX)
                                    },
                                    describe: |scale| format!("{scale:.2}×"),
                                    parse: None,
                                    default: 1.0,
                                },
                                initial.interface_scale,
                                |_, _| {},
                            )
                        },
                    );
                    (language, theme_choice, motion, scale, accent)
                });
                let shell = preference_panel(ui, "", tr("sidebar_and_start"), |ui| {
                    let mode = setting_row(ui, tr("sidebar"), tr("sidebar_hint"), |ui| {
                        dropdown(
                            ui,
                            SidebarMode::ALL.iter().copied(),
                            initial.look.sidebar,
                            |mode| match mode {
                                SidebarMode::Full => tr("sidebar_full"),
                                SidebarMode::Icons => tr("sidebar_icons"),
                                SidebarMode::Hover => tr("sidebar_hover"),
                            },
                        )
                    });
                    divider(ui);
                    let cx = cx.clone();
                    setting_row(ui, tr("sidebar_pages"), tr("sidebar_pages_hint"), |ui| {
                        action(ui, tr("sidebar_pages_choose"), FIELD_WIDTH, move |ui| {
                            sidebar::choose_pages(ui, &cx)
                        })
                    });
                    divider(ui);
                    let start = setting_row(ui, tr("start_page"), tr("start_page_hint"), |ui| {
                        dropdown(
                            ui,
                            Page::ALL.iter().copied(),
                            initial.look.start_page,
                            |page| chrome::route_label(sidebar::route(page)),
                        )
                    });
                    divider(ui);
                    let left_off = switch_row(
                        ui,
                        tr("scroll_left_off"),
                        tr("scroll_left_off_hint"),
                        !initial.look.back_to_top,
                    );
                    (mode, start, left_off)
                });
                let page = preference_panel(ui, "", tr("page_appearance"), |ui| {
                    let corners = setting_row(ui, tr("corners"), tr("corners_hint"), |ui| {
                        dropdown(
                            ui,
                            CornerStyle::ALL.iter().copied(),
                            initial.look.corners,
                            |style| match style {
                                CornerStyle::Sharp => tr("corners_sharp"),
                                CornerStyle::Soft => tr("corners_soft"),
                                CornerStyle::Round => tr("corners_round"),
                            },
                        )
                    });
                    divider(ui);
                    let posters =
                        setting_row(ui, tr("poster_size"), tr("poster_size_hint"), |ui| {
                            dropdown(
                                ui,
                                PosterSize::ALL.iter().copied(),
                                initial.look.poster_size,
                                |size| match size {
                                    PosterSize::Small => tr("size_small"),
                                    PosterSize::Medium => tr("size_medium"),
                                    PosterSize::Large => tr("size_large"),
                                },
                            )
                        });
                    divider(ui);
                    let artwork = switch_row(
                        ui,
                        tr("artwork_accent"),
                        tr("artwork_accent_hint"),
                        initial.look.artwork_accent,
                    );
                    divider(ui);
                    let always_merged = initial.look.merge_all_credits;
                    let all_credits = switch_row(
                        ui,
                        tr("merge_all_credits"),
                        tr("merge_all_credits_hint"),
                        always_merged,
                    );
                    let (by_library, credits) = Dependent::mount(ui, !always_merged, |ui| {
                        divider(ui);
                        switch_row(
                            ui,
                            tr("merge_credits"),
                            tr("merge_credits_hint"),
                            !initial.look.separate_credits,
                        )
                    });
                    all_credits.set_on_change(move |ui, on| by_library.show(ui, !on));
                    divider(ui);
                    let full_glass = switch_row(
                        ui,
                        tr("full_glass"),
                        tr("full_glass_hint"),
                        initial.glass_home_page
                            && initial.look.glass_dialogs
                            && initial.look.glass_sidebar,
                    );
                    divider(ui);
                    let glass = switch_row(
                        ui,
                        tr("glass_pages"),
                        tr("use_translucent_surfaces_on_pages_instead_of"),
                        initial.glass_home_page,
                    );
                    let (details, (spotlight, tint, glass_dialogs, glass_sidebar)) =
                        Dependent::mount(ui, initial.glass_home_page, |ui| {
                            divider(ui);
                            let spotlight = switch_row(
                                ui,
                                tr("use_spotlight_banner_for_home_background"),
                                tr("use_the_first_spotlight_title_s_banner"),
                                initial.use_spotlight_banner_for_home_background,
                            );
                            divider(ui);
                            let tint = switch_row(
                                ui,
                                tr("show_glass_background_accent_tint"),
                                tr("tint_the_glass_background_with_the_current"),
                                initial.show_glass_background_accent_tint,
                            );
                            divider(ui);
                            let dialogs = switch_row(
                                ui,
                                tr("glass_dialogs"),
                                tr("glass_dialogs_hint"),
                                initial.look.glass_dialogs,
                            );
                            divider(ui);
                            let sidebar = switch_row(
                                ui,
                                tr("glass_sidebar"),
                                tr("glass_sidebar_hint"),
                                initial.look.glass_sidebar,
                            );
                            (spotlight, tint, dialogs, sidebar)
                        });
                    let (solid, (fades, solid_bar)) =
                        Dependent::mount(ui, !initial.glass_home_page, |ui| {
                            divider(ui);
                            let fades = switch_row(
                                ui,
                                tr("shelf_fades"),
                                tr("shelf_fades_hint"),
                                initial.look.shelf_fades,
                            );
                            divider(ui);
                            let bar = switch_row(
                                ui,
                                tr("solid_top_bar"),
                                tr("solid_top_bar_hint"),
                                initial.look.solid_top_bar,
                            );
                            (fades, bar)
                        });
                    glass.set_on_change(move |ui, on| {
                        details.show(ui, on);
                        solid.show(ui, !on);
                    });
                    let every = [glass.clone(), glass_dialogs.clone(), glass_sidebar.clone()];
                    let all = every.clone();
                    full_glass.set_on_change(move |ui, on| {
                        for switch in &all {
                            switch.set_on(ui, on);
                        }
                        details.show(ui, on);
                        solid.show(ui, !on);
                    });
                    // It is only a shortcut, so it follows the others.
                    ui.on_update(full_glass.root, move |ui, _| {
                        let on = every.iter().all(ToggleHandle::is_on);
                        if full_glass.is_on() != on {
                            full_glass.set_on(ui, on);
                        }
                    });
                    divider(ui);
                    let cx = cx.clone();
                    setting_row(ui, tr("home_layout"), tr("home_layout_hint"), |ui| {
                        action(ui, tr("home_layout_customize"), FIELD_WIDTH, move |ui| {
                            crate::yoru_frontend::catalog::home_layout::open(ui, &cx)
                        })
                    });
                    (
                        glass,
                        spotlight,
                        tint,
                        glass_dialogs,
                        glass_sidebar,
                        fades,
                        solid_bar,
                        corners,
                        posters,
                        artwork,
                        all_credits,
                        credits,
                    )
                });
                let reader = preference_panel(ui, "", tr("reader_full_title"), |ui| {
                    let backdrop = setting_row(
                        ui,
                        tr("reader_full_backdrop"),
                        tr("reader_full_backdrop_hint"),
                        |ui| {
                            dropdown(
                                ui,
                                Backdrop::ALL.iter().copied(),
                                initial.look.reader_backdrop,
                                backdrop_label,
                            )
                        },
                    );
                    divider(ui);
                    let click = switch_row(
                        ui,
                        tr("reader_full_click"),
                        tr("reader_full_click_hint"),
                        !initial.look.reader_click_off,
                    );
                    divider(ui);
                    let number = switch_row(
                        ui,
                        tr("reader_full_number"),
                        tr("reader_full_number_hint"),
                        initial.look.reader_page_number,
                    );
                    (backdrop, click, number)
                });
                let colors = preference_panel(ui, "", tr("your_palette"), |ui| {
                    let custom = switch_row(
                        ui,
                        tr("use_custom_theme"),
                        tr("custom_colors_override_the_built_in_theme"),
                        initial.custom_theme,
                    );
                    let (details, palette) = Dependent::mount(ui, initial.custom_theme, |ui| {
                        divider(ui);
                        palette_fields(ui, cx, area.root, &custom, initial.theme_palette)
                    });
                    details.follow(&custom);
                    // Custom colors would hide the theme that was just picked.
                    let off = custom.clone();
                    interface.1.set_on_change(move |ui, _| {
                        if off.is_on() {
                            off.set_on(ui, false);
                            details.show(ui, false);
                        }
                    });
                    (custom, palette)
                });
                (interface, page, colors, shell, reader)
            });
            let (
                (language, theme_choice, motion, scale, picked_accent),
                (
                    glass,
                    spotlight_background,
                    accent_tint,
                    glass_dialogs,
                    glass_sidebar,
                    shelf_fades,
                    solid_top_bar,
                    corners,
                    posters,
                    artwork_accent,
                    merge_all_credits,
                    merge_credits,
                ),
                (custom, palette),
                (sidebar_mode, start_page, left_off),
                (backdrop, click_pages, page_number),
            ) = appearance;
            let (title, sort, add_mode, adult, marks, spoilers) =
                pane(ui, &mut nodes, active, Jump::Content, |ui| {
                    let (title, marks) = preference_panel(ui, "", tr("content_titles"), |ui| {
                        let title = setting_row(
                            ui,
                            tr("anime_title_language"),
                            tr("set_title_fallback"),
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
                        let marks = switch_row(
                            ui,
                            tr("library_marks"),
                            tr("library_marks_hint"),
                            initial.look.library_marks,
                        );
                        (title, marks)
                    });
                    let (sort, add_mode) = preference_panel(ui, "", tr("library"), |ui| {
                        let sort = setting_row(ui, tr("set_continue_order"), "", |ui| {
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
                        (sort, add_mode)
                    });
                    let (adult, spoilers) = preference_panel(ui, "", tr("content_hidden"), |ui| {
                        hidden_genres_row(ui, cx);
                        divider(ui);
                        let spoilers = setting_row(ui, tr("spoilers"), tr("spoilers_hint"), |ui| {
                            dropdown(
                                ui,
                                Spoilers::ALL.iter().copied(),
                                initial.look.spoilers,
                                spoilers_label,
                            )
                        });
                        divider(ui);
                        let adult = switch_row(
                            ui,
                            tr("adult_content"),
                            tr("show_the_hentai_category_and_adult_18"),
                            initial.enable_hentai,
                        );
                        let (handle, context) = (adult.clone(), cx.clone());
                        adult.set_on_change(move |ui, on| {
                            if on && !context.settings.borrow().over_18 {
                                // It stays off until that is confirmed.
                                handle.set_on(ui, false);
                                let handle = handle.clone();
                                confirm_adult(ui, &context, move |ui| handle.set_on(ui, true));
                            }
                        });
                        (adult, spoilers)
                    });
                    (title, sort, add_mode, adult, marks, spoilers)
                });
            let (request, (sync, periodic)) =
                pane(ui, &mut nodes, active, Jump::StorageNetwork, |ui| {
                    preference_panel(ui, "", tr("cache_storage"), |ui| {
                        cache::controls(ui, cx, area)
                    });
                    let request = preference_panel(ui, "", tr("network_pacing"), |ui| {
                        request_spacing(ui, initial.request_interval_ms)
                    });
                    preference_panel(ui, "", tr("updates"), |ui| {
                        let on = cx.settings.borrow().updates.check;
                        let toggle =
                            switch_row(ui, tr("updates_check"), tr("updates_check_hint"), on);
                        let (handle, context) = (toggle.clone(), cx.clone());
                        toggle.set_on_change(move |ui, on| {
                            if !updates::change(&context, |updates| updates.check = on) {
                                handle.set_on(ui, !on);
                            }
                        });
                        divider(ui);
                        updates::version_row(ui, cx);
                    });
                    let automatic = preference_panel(ui, "", tr("automatic_sync"), |ui| {
                        let edits = switch_row(
                            ui,
                            tr("sync_edits_automatically"),
                            tr("uploads_pending_edits_3_seconds_after_your"),
                            initial.sync_after_edits,
                        );
                        divider(ui);
                        let periodic = setting_row(
                            ui,
                            tr("every_7_minutes_30_seconds"),
                            tr("nothing_disables_periodic_work_sync_uploads_pending"),
                            |ui| periodic_choice(ui, initial.periodic_action),
                        );
                        (edits, periodic)
                    });
                    (request, automatic)
                });
            let (popups, popup_seconds, started, complete, episode, metadata) =
                pane(ui, &mut nodes, active, Jump::Notifications, |ui| {
                    let (popups, seconds) = preference_panel(ui, "", "", |ui| {
                        let popups = switch_row(
                            ui,
                            tr("show_notification_popups"),
                            tr("notifications_are_kept_for_this_session_changes"),
                            initial.show_notification_popups,
                        );
                        let (details, seconds) =
                            Dependent::mount(ui, initial.show_notification_popups, |ui| {
                                divider(ui);
                                setting_row(
                                    ui,
                                    tr("notification_popup_duration"),
                                    tr("notification_popup_duration_hint"),
                                    |ui| {
                                        dropdown(
                                            ui,
                                            NOTIFICATION_POPUP_SECONDS,
                                            initial.notification_popup_seconds,
                                            |seconds| {
                                                let unit = tr("notification_seconds_suffix");
                                                format!("{seconds}{unit}")
                                            },
                                        )
                                    },
                                )
                            });
                        details.follow(&popups);
                        (popups, seconds)
                    });
                    let events = preference_panel(ui, "", tr("notification_preferences"), |ui| {
                        let started = switch_row(
                            ui,
                            tr("workspace_sync_started"),
                            tr("sync_scheduled_notifications_are_always_shown"),
                            initial.notify_sync_started,
                        );
                        divider(ui);
                        let complete = switch_row(
                            ui,
                            tr("sync_completed"),
                            tr("sync_failures_and_essential_errors_are_always"),
                            initial.notify_sync_complete,
                        );
                        divider(ui);
                        let episode = switch_row(
                            ui,
                            tr("new_episode_aired"),
                            tr("choose_whether_new_episodes_appear_in_notifications"),
                            initial.notify_episode_aired,
                        );
                        divider(ui);
                        let metadata = switch_row(
                            ui,
                            tr("background_metadata_errors"),
                            tr("controls_background_refresh_errors_and_timeout_alerts"),
                            initial.notify_background_metadata_errors,
                        );
                        (started, complete, episode, metadata)
                    });
                    (popups, seconds, events.0, events.1, events.2, events.3)
                });
            let use_theme_file = pane(ui, &mut nodes, active, Jump::Advanced, |ui| {
                let use_theme_file = preference_panel(ui, "", tr("theme_file_title"), |ui| {
                    theme_editor::mount(ui, cx, area, initial.look.theme_file)
                });
                preference_panel(ui, "", tr("updates_legal_title"), |ui| {
                    let on = cx.settings.borrow().updates.check_policies;
                    let toggle = switch_row(ui, tr("updates_legal"), tr("updates_legal_hint"), on);
                    controls::warn_when_off(ui, &toggle);
                    let (handle, context) = (toggle.clone(), cx.clone());
                    toggle.set_on_change(move |ui, on| {
                        if !on {
                            // It stays on until that is confirmed.
                            handle.set_on(ui, true);
                            updates::confirm_policies_off(ui, &context, &handle);
                        } else if !updates::change(&context, |updates| {
                            updates.check_policies = true
                        }) {
                            handle.set_on(ui, false);
                        }
                    });
                    divider(ui);
                    updates::policies_row(ui, cx);
                });
                preference_panel(ui, "", tr("library_backups"), |ui| {
                    super::backups::mount(ui, cx, area.root)
                });
                summary(ui, tr("preferences_saved_locally_in_settings_archive"));
                use_theme_file
            });

            dropdowns.extend(
                [
                    &language,
                    &theme_choice,
                    &motion,
                    &corners,
                    &posters,
                    &sidebar_mode,
                    &start_page,
                    &title,
                    &sort,
                    &add_mode,
                    &spoilers,
                    &periodic,
                    &popup_seconds,
                ]
                .into_iter()
                .cloned(),
            );
            let context = cx.clone();
            let mut accent = initial.look.accent;
            let mut custom_accent = initial.look.custom_accent;
            let mut baseline = initial;
            let mut status = String::new();
            let mut failed: Option<(Settings, String)> = None;
            let watcher = empty_frame(ui);
            ui.on_update(watcher, move |ui, _| {
                if let Some((picked, color)) = picked_accent.take() {
                    accent = picked;
                    custom_accent = color.or(custom_accent);
                    // Custom colors would hide it, as they would a theme.
                    if custom.is_on() {
                        custom.set_on(ui, false);
                    }
                }
                // New colors draw the page again, so wait until the reader is done typing them.
                let palette_draft = if palette_focused(ui, &palette) {
                    Ok(baseline.theme_palette)
                } else {
                    read_palette(&palette)
                };
                let validation = palette_draft
                    .as_ref()
                    .err()
                    .filter(|_| custom.is_on())
                    .cloned();
                let mut next = Settings {
                    ui_language: selected(&language, UiLanguage::ALL, baseline.ui_language),
                    title_language: selected(&title, TitleLanguage::ALL, baseline.title_language),
                    continue_watching_sort: selected(
                        &sort,
                        ContinueWatchingSort::ALL,
                        baseline.continue_watching_sort,
                    ),
                    enable_hentai: adult.is_on(),
                    default_add_mode: selected(
                        &add_mode,
                        DefaultAddMode::ALL,
                        baseline.default_add_mode,
                    ),
                    request_interval_ms: request.get(),
                    theme_mode: selected(&theme_choice, ThemeMode::ALL, baseline.theme_mode),
                    custom_theme: custom.is_on()
                        && (baseline.custom_theme || palette_draft.is_ok()),
                    theme_palette: palette_draft.unwrap_or(baseline.theme_palette),
                    motion: selected(&motion, MotionPreference::ALL, baseline.motion),
                    interface_scale: scale.get(),
                    show_frame_times: baseline.show_frame_times,
                    glass_home_page: glass.is_on(),
                    use_spotlight_banner_for_home_background: spotlight_background.is_on(),
                    show_glass_background_accent_tint: accent_tint.is_on(),
                    notify_sync_started: started.is_on(),
                    notify_sync_complete: complete.is_on(),
                    notify_episode_aired: episode.is_on(),
                    notify_background_metadata_errors: metadata.is_on(),
                    show_notification_popups: popups.is_on(),
                    notification_popup_seconds: selected(
                        &popup_seconds,
                        NOTIFICATION_POPUP_SECONDS,
                        baseline.notification_popup_seconds,
                    ),
                    look: Look {
                        accent,
                        custom_accent,
                        artwork_accent: artwork_accent.is_on(),
                        shelf_fades: shelf_fades.is_on(),
                        solid_top_bar: solid_top_bar.is_on(),
                        glass_dialogs: glass_dialogs.is_on(),
                        glass_sidebar: glass_sidebar.is_on(),
                        separate_credits: !merge_credits.is_on(),
                        merge_all_credits: merge_all_credits.is_on(),
                        back_to_top: !left_off.is_on(),
                        corners: selected(
                            &corners,
                            CornerStyle::ALL.iter().copied(),
                            baseline.look.corners,
                        ),
                        poster_size: selected(
                            &posters,
                            PosterSize::ALL.iter().copied(),
                            baseline.look.poster_size,
                        ),
                        sidebar: selected(
                            &sidebar_mode,
                            SidebarMode::ALL.iter().copied(),
                            baseline.look.sidebar,
                        ),
                        start_page: selected(
                            &start_page,
                            Page::ALL.iter().copied(),
                            baseline.look.start_page,
                        ),
                        reader_backdrop: selected(
                            &backdrop,
                            Backdrop::ALL.iter().copied(),
                            baseline.look.reader_backdrop,
                        ),
                        reader_click_off: !click_pages.is_on(),
                        reader_page_number: page_number.is_on(),
                        library_marks: marks.is_on(),
                        theme_file: use_theme_file.is_on(),
                        spoilers: selected(
                            &spoilers,
                            Spoilers::ALL.iter().copied(),
                            baseline.look.spoilers,
                        ),
                        ..baseline.look.clone()
                    },
                    ..baseline.clone()
                };
                next.sync_after_edits = sync.is_on();
                next.periodic_action =
                    selected(&periodic, PeriodicAction::ALL, baseline.periodic_action);
                let retry_requested = retry.replace(false);
                let had_failure = failed.is_some();
                if next == baseline {
                    failed = None;
                } else if retry_requested || failed.as_ref().is_none_or(|(draft, _)| draft != &next)
                {
                    match commit(&context, &baseline, &next) {
                        Ok(_) => {
                            SAVED_AT.set(Some((Instant::now(), area.scroll(ui))));
                            if baseline.show_notification_popups && !next.show_notification_popups {
                                context.notifications.dismiss_popup(ui);
                            }
                            if baseline.interface_scale != next.interface_scale {
                                crate::yoru_frontend::apply_interface_scale(
                                    ui,
                                    next.interface_scale,
                                );
                            }
                            baseline = next;
                            failed = None;
                        }
                        Err(error) => failed = Some((next, error)),
                    }
                }
                let message = failed
                    .as_ref()
                    .map(|(_, error)| error.as_str())
                    .or(validation.as_deref())
                    .unwrap_or_default();
                if status == message && had_failure == failed.is_some() {
                    return;
                }
                status = message.to_owned();
                ui.clear_children(notice);
                if let Some(mut notice) = ui.stack_mut(notice) {
                    notice.visible = !message.is_empty();
                }
                ui.child_of(notice, |ui| {
                    styled_text_block(ui, message, 13.0, |text| text.color(theme::gold()));
                    if failed.is_some() {
                        let retry = retry.clone();
                        button(ui, tr("retry_saving_settings"), move |_| retry.set(true));
                    }
                });
            });
            pane(ui, &mut nodes, active, Jump::Shortcuts, |ui| {
                keyboard::mount(ui, cx)
            });
            pane(ui, &mut nodes, active, Jump::MangaProviders, |ui| {
                providers::mount(ui, cx)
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
    let panel = ui.frame(super::super::page::card(Size::Fill, Size::Auto));
    let mut result = None;
    ui.child_of(panel, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto)
                .padding(16.0)
                .gap(ROW_GAP),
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
                                styled_text_block(ui, title, 16.0, |text| text.bold());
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
    field_heading(ui, tr("every_7_minutes_30_seconds"));
    let periodic = periodic_choice(ui, settings.periodic_action);
    summary(
        ui,
        tr("nothing_disables_periodic_work_sync_uploads_pending"),
    );
    (edits, periodic)
}

fn periodic_choice(ui: &mut Ui, value: PeriodicAction) -> DropdownHandle {
    dropdown(ui, PeriodicAction::ALL, value, |action| match action {
        PeriodicAction::Nothing => tr("nothing"),
        PeriodicAction::Sync => tr("sync"),
        PeriodicAction::Pull => tr("pull"),
    })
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
        markdown::set_spoilers(cx.settings.borrow().look.spoilers);
        if before.ui_language != after.ui_language {
            cx.waker.request_redraw();
        }
    }
    Ok(changed)
}

const SCALE_MIN: f32 = 0.8;
const SCALE_MAX: f32 = 1.5;
const SCALE_STEP: f32 = 0.05;
// Dragging only previews the value. It is applied and saved once the slider rests.
const SETTLE: Duration = Duration::from_millis(350);
const SLIDER_VALUE: f32 = 58.0;
const SLIDER_INPUT: f32 = 88.0;
const SLIDER_RESET: f32 = 58.0;

/// How a setting maps to the 0 to 1 of its slider.
#[derive(Clone, Copy)]
struct Range<T> {
    fraction: fn(T) -> f32,
    value: fn(f32) -> T,
    describe: fn(T) -> String,
    /// Reads a typed value. Without it, the value is only a label.
    parse: Option<fn(&str) -> Option<T>>,
    default: T,
}

/// A slider with its value and a reset button, as wide as a dropdown. Returns the settled value.
/// `preview` also hears about the values in between.
fn slider<T: Copy + 'static>(
    ui: &mut Ui,
    range: Range<T>,
    initial: T,
    preview: impl Fn(&mut Ui, T) + 'static,
) -> Rc<Cell<T>> {
    let committed = Rc::new(Cell::new(initial));
    let current = Rc::new(Cell::new(initial));
    let generation = Rc::new(Cell::new(0u64));
    let preview = Rc::new(preview);
    let (mut typed, mut track) = (None, None);
    let row = ui.stack(
        StackLayout::horizontal(Size::Fill, Size::Auto)
            .gap(8.0)
            .align(Align::Center),
        |ui| {
            let text = (range.describe)(initial);
            let (value, width) = if range.parse.is_some() {
                let field = theme::input(SLIDER_INPUT).build(ui);
                field.set_text(ui, &text);
                typed = Some(field.clone());
                (Value::Field(field), SLIDER_INPUT)
            } else {
                let label = theme::text(&text)
                    .font_size(13.0)
                    .width(Size::Px(SLIDER_VALUE))
                    .selectable(false)
                    .build(ui);
                (Value::Label(label), SLIDER_VALUE)
            };
            let (settled, current) = (committed.clone(), current.clone());
            let (preview, generation) = (preview.clone(), generation.clone());
            let change = Rc::new(move |ui: &mut Ui, next: T| {
                value.set(ui, &(range.describe)(next));
                current.set(next);
                preview(ui, next);
                let ticket = generation.get() + 1;
                generation.set(ticket);
                let (settled, generation) = (settled.clone(), generation.clone());
                ui.after(value.node(), SETTLE, move |_, _| {
                    if generation.get() == ticket {
                        settled.set(next);
                    }
                });
            });
            let drag = change.clone();
            // The width given to a slider is its track; the whole is a knob wider.
            let knob = SliderStyle::default().knob_size;
            let slider = Slider::new(FIELD_WIDTH - width - SLIDER_RESET - 16.0 - knob)
                .value((range.fraction)(initial).clamp(0.0, 1.0))
                .style(SliderStyle {
                    track: theme::border().lerp(theme::muted(), 0.25),
                    fill: theme::accent(),
                    knob: theme::foreground(),
                    ..SliderStyle::default()
                })
                .on_change(move |ui, position| drag(ui, (range.value)(position)))
                .build(ui);
            track = Some(slider.clone());
            action(ui, tr("reset"), SLIDER_RESET, move |ui| {
                slider.set_value(ui, (range.fraction)(range.default).clamp(0.0, 1.0));
                change(ui, range.default);
            });
        },
    );
    if let (Some(parse), Some(field), Some(slider)) = (range.parse, typed, track) {
        let show = preview.clone();
        field.set_on_change(move |ui, text| {
            if let Some(next) = parse(text) {
                show(ui, next);
            }
        });
        let settled = committed.clone();
        let input = field.clone();
        // Takes what was typed, or puts the value back if it can't be read.
        let accept = Rc::new(move |ui: &mut Ui| {
            let text = input.text();
            // The text is rounded, so without an edit the value has to stay as it is.
            if text != (range.describe)(current.get())
                && let Some(next) = parse(&text)
            {
                current.set(next);
                // A slider that was still settling must not undo this.
                generation.set(generation.get() + 1);
                settled.set(next);
                slider.set_value(ui, (range.fraction)(next).clamp(0.0, 1.0));
            }
            input.set_text(ui, &(range.describe)(current.get()));
            preview(ui, current.get());
        });
        let submit = accept.clone();
        field.set_on_submit(move |ui, _| submit(ui));
        let mut editing = false;
        ui.on_update(row, move |ui, _| {
            let focused = ui.focused() == Some(field.root);
            if std::mem::replace(&mut editing, focused) && !focused {
                accept(ui);
            }
        });
    }
    committed
}

/// Shows the value of a slider.
#[derive(Clone)]
enum Value {
    Label(NodeId),
    Field(yoru::widgets::TextInputHandle),
}

impl Value {
    fn node(&self) -> NodeId {
        match self {
            Self::Label(label) => *label,
            Self::Field(field) => field.root,
        }
    }

    fn set(&self, ui: &mut Ui, text: &str) {
        match self {
            Self::Label(label) => Text::set_text(ui, *label, text),
            Self::Field(field) => field.set_text(ui, text),
        }
    }
}

/// Splits "1,5 GiB" into 1.5 and "gib".
fn number_and_unit(text: &str) -> Option<(f64, String)> {
    let text = text.trim().to_lowercase().replace(',', ".");
    let end = text
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(text.len());
    let number = text[..end].parse().ok()?;
    Some((number, text[end..].trim().to_owned()))
}

fn parse_request_interval(text: &str) -> Option<u64> {
    let (number, unit) = number_and_unit(text)?;
    let ms = match unit.as_str() {
        "" | "ms" => number,
        "s" => number * 1000.0,
        _ => return None,
    };
    Some(ms.min(f64::from(max_request_interval())).round() as u64)
}

const REQUEST_STEP: f32 = 50.0;

fn request_spacing(ui: &mut Ui, initial: u64) -> Rc<Cell<u64>> {
    let rate = |ms: u64| {
        let rate = 60_000_u64
            .checked_div(ms)
            .map_or_else(|| "∞".to_owned(), |rate| rate.to_string());
        tr("set_requests_per_minute").replace("{count}", &rate)
    };
    setting_row(
        ui,
        tr("anilist_request_spacing"),
        tr("set_request_spacing_hint"),
        |ui| {
            let note = Rc::new(Cell::new(None));
            let target = note.clone();
            let request = slider(
                ui,
                Range {
                    // Squared, to leave room for the short intervals that people pick from.
                    fraction: |ms: u64| (ms as f32 / max_request_interval()).sqrt(),
                    value: |fraction| {
                        let raw = fraction * fraction * max_request_interval();
                        ((raw / REQUEST_STEP).round() * REQUEST_STEP) as u64
                    },
                    describe: |ms| format!("{ms} ms"),
                    parse: Some(parse_request_interval),
                    default: DEFAULT_REQUEST_INTERVAL.as_millis() as u64,
                },
                initial,
                move |ui, ms| {
                    if let Some(note) = target.get() {
                        Text::set_text(ui, note, &rate(ms));
                    }
                },
            );
            note.set(Some(
                theme::text(&rate(initial))
                    .font_size(12.0)
                    .color(theme::muted())
                    .selectable(false)
                    .build(ui),
            ));
            request
        },
    )
}

fn max_request_interval() -> f32 {
    MAX_REQUEST_INTERVAL.as_millis() as f32
}

/// A button that stands out on a settings card.
pub(super) fn action(ui: &mut Ui, title: &str, width: f32, click: impl FnMut(&mut Ui) + 'static) {
    Button::new(title, width, 34.0)
        .style(theme::raised_button())
        .on_click(click)
        .build(ui);
}

/// Like `action`, as wide as its title needs in the current language.
pub(super) fn button(ui: &mut Ui, title: &str, click: impl FnMut(&mut Ui) + 'static) {
    let width = title_width(ui, title);
    action(ui, title, width, click);
}

fn title_width(ui: &mut Ui, title: &str) -> f32 {
    ui.text_width(title, 13.0, Font::Default)
        .unwrap_or_else(|| title.chars().count() as f32 * 8.0)
        .ceil()
        + 28.0
}

fn divider(ui: &mut Ui) {
    ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));
}

const ROW_GAP: f32 = 12.0;

fn describe(ui: &mut Ui, title: &str, description: &str) {
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(3.0),
        |ui| {
            styled_text_block(ui, title, 14.0, |text| text.bold());
            if !description.is_empty() {
                styled_text_block(ui, description, 12.0, |text| text.color(theme::muted()));
            }
        },
    );
}

/// A setting with its control at the right edge, or below it where the page is narrow.
pub(in crate::yoru_frontend) fn backdrop_label(backdrop: Backdrop) -> &'static str {
    match backdrop {
        Backdrop::Black => tr("backdrop_black"),
        Backdrop::Gray => tr("backdrop_gray"),
        Backdrop::Theme => tr("backdrop_theme"),
    }
}

fn setting_row<T>(
    ui: &mut Ui,
    title: &str,
    description: &str,
    control: impl FnOnce(&mut Ui) -> T,
) -> T {
    let mut result = None;
    let frame = ui.frame(Frame::new(Size::Fill, Size::Auto, CLEAR));
    let mut line = frame;
    ui.child_of(frame, |ui| {
        line = ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto).gap(ROW_GAP),
            |ui| {
                describe(ui, title, description);
                // One column for the whole control, however many widgets it has.
                ui.stack(
                    StackLayout::vertical(Size::Px(FIELD_WIDTH), Size::Auto).gap(6.0),
                    |ui| result = Some(control(ui)),
                );
            },
        );
    });
    follow(
        ui,
        frame,
        |ui| content_width(ui) >= 480.0,
        move |ui, &wide| {
            if let Some(mut line) = ui.stack_mut(line) {
                line.axis = if wide {
                    Axis::Horizontal
                } else {
                    Axis::Vertical
                };
                line.align = if wide { Align::Center } else { Align::Start };
            }
        },
    );
    result.expect("settings control mounted")
}

fn spoilers_label(spoilers: Spoilers) -> &'static str {
    tr(match spoilers {
        Spoilers::Hidden => "spoilers_hidden",
        Spoilers::Completed => "spoilers_completed",
        Spoilers::Shown => "spoilers_shown",
    })
}

/// Says how many genres are hidden, on the button that opens their dialog.
fn hidden_genres_row(ui: &mut Ui, cx: &Context) {
    let place = setting_row(ui, tr("hidden_genres"), tr("hidden_genres_about"), |ui| {
        ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |_| {})
    });
    draw_hidden_genres(ui, cx, place);
}

fn draw_hidden_genres(ui: &mut Ui, cx: &Context, place: NodeId) {
    let title = match cx.settings.borrow().look.hidden_genres.len() {
        0 => tr("hidden_genres_none").to_owned(),
        count => tr("hidden_genres_count").replace("{count}", &count.to_string()),
    };
    ui.clear_children(place);
    let cx = cx.clone();
    ui.child_of(place, |ui| {
        action(ui, &title, FIELD_WIDTH, move |ui| {
            let again = cx.clone();
            catalog::choose_hidden_genres(ui, &cx, move |ui| {
                draw_hidden_genres(ui, &again, place);
            });
        });
    });
}

/// Asks whether the user is an adult, and calls `confirmed` if they say so.
fn confirm_adult(ui: &mut Ui, cx: &Context, mut confirmed: impl FnMut(&mut Ui) + 'static) {
    let dialog = cx
        .modals
        .show_wide(ui, tr("adult_confirm_title"), 440.0, 300.0);
    dialog.body.add(ui, |ui| {
        styled_text_block(ui, tr("adult_confirm_body"), 14.0, |text| text);
    });
    let host = cx.modals.clone();
    ui.child_of(dialog.footer, |ui| {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto).gap(8.0),
            |ui| {
                let cancelled = host.clone();
                modal::cancel(ui, move |ui| cancelled.close(ui));
                let width = title_width(ui, tr("adult_confirm_yes"));
                modal::primary(tr("adult_confirm_yes"), width)
                    .on_click(move |ui| {
                        host.close(ui);
                        confirmed(ui);
                    })
                    .build(ui);
            },
        );
    });
}

/// A setting that is on or off.
fn switch_row(ui: &mut Ui, title: &str, description: &str, on: bool) -> ToggleHandle {
    let mut handle = None;
    ui.stack(
        StackLayout::horizontal(Size::Fill, Size::Auto)
            .gap(ROW_GAP * 2.0)
            .align(Align::Center),
        |ui| {
            describe(ui, title, description);
            handle = Some(controls::switch(ui, on));
        },
    );
    handle.expect("switch mounted")
}

const DOT: f32 = 24.0;

/// An accent that was clicked, with its color if it is not a preset.
type PickedAccent = (Accent, Option<[u8; 3]>);

/// A color to click for each preset, and one to pick. Returns the last click, for the caller to take.
fn accent_dots(
    ui: &mut Ui,
    cx: &Context,
    current: Option<Accent>,
    settings: &Settings,
) -> Rc<Cell<Option<PickedAccent>>> {
    let picked = Rc::new(Cell::new(None));
    ui.stack(
        StackLayout::horizontal(Size::Fill, Size::Auto).gap(5.0),
        |ui| {
            let own = settings.look.custom_accent;
            for &accent in Accent::ALL {
                let color = theme::accent_color(accent, own)
                    .unwrap_or_else(|| theme::own_accent(settings.theme_mode));
                let unset = accent == Accent::Custom && own.is_none();
                let chosen = current == Some(accent);
                let ring = if chosen { theme::foreground() } else { CLEAR };
                let mut frame = Frame::new(Size::Px(DOT), Size::Px(DOT), CLEAR)
                    .border(2.0, ring)
                    .circle();
                frame.cursor = Some(Cursor::Click);
                if !chosen {
                    let hover = theme::alpha(theme::foreground(), 110);
                    frame.set_on_hover(move |_, (mut style, _)| style.border_color = hover);
                    frame.set_on_leave(|_, (mut style, _)| style.border_color = CLEAR);
                }
                let picked = picked.clone();
                let cx = cx.clone();
                frame.set_on_click(move |ui, (_, geometry)| {
                    if accent != Accent::Custom {
                        return picked.set(Some((accent, None)));
                    }
                    let [r, g, b, _] = color;
                    let picked = picked.clone();
                    let title = tr("accent_custom");
                    let anchor = geometry.area();
                    pick_color(ui, &cx, anchor, title, [r, g, b], move |_, color| {
                        picked.set(Some((accent, Some(color))));
                    });
                });
                let dot = ui.frame(frame);
                ui.child_of(dot, |ui| {
                    if unset {
                        theme::icon(Icon::Plus, 16.0, theme::muted())
                            .at(Vec2::splat(4.0))
                            .build(ui);
                        return;
                    }
                    let size = DOT - 8.0;
                    ui.frame(
                        Frame::new(Size::Px(size), Size::Px(size), theme::rgba(color))
                            .at(Vec2::splat(4.0))
                            .circle(),
                    );
                });
                theme::tooltip(tr(theme::accent_name(accent))).attach(ui, dot);
            }
        },
    );
    picked
}

fn field_heading(ui: &mut Ui, text: &str) {
    theme::text(text).bold().build(ui);
}

fn dropdown<T: Copy + PartialEq, D: Display>(
    ui: &mut Ui,
    values: impl IntoIterator<Item = T>,
    value: T,
    name: impl Fn(T) -> D,
) -> DropdownHandle {
    let values: Vec<_> = values.into_iter().collect();
    let index = values.iter().position(|&v| v == value).unwrap_or(0);
    let names = values.into_iter().map(|v| name(v).to_string());
    theme::dropdown_on(names, FIELD_WIDTH, theme::raised_button())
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
    SettingsStore::open()?.update(|disk| {
        apply_changes(disk, before, after);
        Ok(true)
    })
}

fn apply_changes(target: &mut Settings, before: &Settings, after: &Settings) {
    macro_rules! update {
        ($($field:ident),+ $(,)?) => { $(
            if before.$field != after.$field { target.$field = after.$field; }
        )+ };
    }
    update!(
        seen_policies,
        updates,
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
        interface_scale,
        sync_after_edits,
        periodic_action,
        glass_home_page,
        use_spotlight_banner_for_home_background,
        show_glass_background_accent_tint,
        home_layout,
        notify_sync_started,
        notify_sync_complete,
        notify_episode_aired,
        notify_background_metadata_errors,
        show_notification_popups,
        notification_popup_seconds,
    );
    macro_rules! update_look {
        ($($field:ident),+ $(,)?) => { $(
            if before.look.$field != after.look.$field {
                target.look.$field.clone_from(&after.look.$field);
            }
        )+ };
    }
    update_look!(
        accent,
        custom_accent,
        artwork_accent,
        corners,
        font,
        poster_size,
        shelf_fades,
        solid_top_bar,
        glass_dialogs,
        glass_sidebar,
        separate_credits,
        merge_all_credits,
        theme_file,
        sidebar,
        hidden_pages,
        start_page,
        back_to_top,
        reader_compact,
        reader_backdrop,
        reader_click_off,
        reader_page_number,
        reader_tips_seen,
        provider_adult_titles,
        online_progress_off,
        library_marks,
        spoilers,
        hidden_genres,
    );
    target.update_over_18();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_request_intervals_are_read_and_limited() {
        for (text, ms) in [
            ("725", Some(725)),
            (" 725 MS ", Some(725)),
            ("1,5 s", Some(1500)),
            ("0", Some(0)),
            ("99999", Some(10_000)),
            ("", None),
            ("-5", None),
            ("5 min", None),
        ] {
            assert_eq!(parse_request_interval(text), ms, "{text}");
        }
    }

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
        let store = SettingsStore::at(dir.join("settings.toml"));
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
    fn look_edits_do_not_undo_each_other() {
        let before = Settings::default();
        let mut disk = before.clone();
        let mut dialog = before.clone();
        dialog.look.hidden_pages = [Page::Studios].into();
        dialog.look.font = "Inter".into();
        apply_changes(&mut disk, &before, &dialog);
        // The page still has the settings from before the dialog.
        let mut page = before.clone();
        page.look.corners = CornerStyle::Round;
        page.look.start_page = Page::Library;
        apply_changes(&mut disk, &before, &page);
        assert_eq!(
            disk.look,
            Look {
                corners: CornerStyle::Round,
                start_page: Page::Library,
                ..dialog.look
            }
        );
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
