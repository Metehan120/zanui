//! Shared shell dimensions and navigation.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use yoru::{
    NodeId, TaskId, Ui,
    layout::{Align, StackLayout},
    raw_elements::frame::Frame,
    states::SharedState,
    utils::{Color, Cursor, Icon, Size, Vec2, Wrap},
    widgets::{Panel, Text},
};

use zanui::backend::settings::{MotionPreference, Settings};

use super::{
    CLEAR, Context, Route, i18n::tr, modal, motion, notifications::Notifications, sidebar, theme,
};

thread_local! {
    /// The signed-in AniList account shown on the sidebar's account row.
    static PROFILE: RefCell<Option<(String, Option<String>)>> = const { RefCell::new(None) };
}

/// Remember who is signed in (name and avatar URL), and show it on the account row.
pub(super) fn set_profile(ui: &mut Ui, cx: &Context, profile: Option<(String, Option<String>)>) {
    // Re-publishing the same account must not rebuild the avatar, which would fade in again.
    if PROFILE.with(|slot| slot.replace(profile.clone())) == profile {
        return;
    }
    let nav = cx.navigation.borrow();
    if let Some(tab) = nav.tabs.iter().find(|tab| tab.route == Route::Account) {
        tab.show_profile(ui, cx, profile.as_ref());
    }
}

pub(super) fn route_label(route: Route) -> &'static str {
    tr(match route {
        Route::Home => "home",
        Route::Discover => "discover",
        Route::Search => "search",
        Route::Calendar => "week_heading",
        Route::Library => "my_library",
        Route::ManualLibrary => "manual_library",
        Route::Characters => "characters",
        Route::Studios | Route::Studio(_) => "studios",
        Route::Statistics => "statistics",
        Route::Account => "account_sync",
        Route::Settings => "settings",
        Route::Detail(_) | Route::ManualDetail(_) => "title_details",
        Route::Reader(_) | Route::OnlineReader(_) | Route::ManualReader(_) => "manga_reader",
    })
}

/// Returns the words beside the badge.
pub(super) fn logo(ui: &mut Ui) -> NodeId {
    let mut words = None;
    ui.stack(
        StackLayout::horizontal(Size::Fill, Size::Px(48.0))
            .gap(8.0)
            .align(Align::Center),
        |ui| {
            let fill = theme::logo();
            let badge =
                ui.frame(Frame::new(Size::Px(32.0), Size::Px(32.0), fill).radius(theme::radius(9)));
            ui.child_of(badge, |ui| {
                theme::text("Z")
                    .font_size(22.0)
                    .height(Size::Fill)
                    .centered(true)
                    .color(theme::on_color(fill))
                    .selectable(false)
                    .build(ui);
            });
            words = Some(ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto).gap(2.0),
                |ui| {
                    theme::text("ZANUI")
                        .font_size(20.0)
                        .bold()
                        .selectable(false)
                        .build(ui);
                    theme::text(tr("a_little_more_anime"))
                        .font_size(10.0)
                        .color(theme::muted())
                        .width(Size::Fill)
                        .wrap(Wrap::None)
                        .ellipsis()
                        .selectable(false)
                        .build(ui);
                },
            ));
        },
    );
    words.expect("logo mounted")
}

pub(super) fn page_inset(window_width: f32) -> f32 {
    if window_width < 1100.0 { 20.0 } else { 32.0 }
}

/// How a row of the sidebar is laid out.
#[derive(Clone, Copy)]
pub(super) enum TabShape {
    Full {
        width: f32,
    },
    /// Laid out for the wide sidebar, but starting as wide as its icon.
    Narrow {
        width: f32,
        /// Whether the row never gets wide enough for its label, which a tooltip then shows.
        captioned: bool,
    },
}

impl TabShape {
    fn width(self) -> f32 {
        match self {
            Self::Full { width } | Self::Narrow { width, .. } => width,
        }
    }
}

pub(super) struct Tab {
    route: Route,
    root: NodeId,
    label: NodeId,
    icon: NodeId,
    mark: NodeId,
    active: Rc<Cell<bool>>,
    hovered: Rc<Cell<bool>>,
    animation: Rc<Cell<Option<TaskId>>>,
    mark_animation: Rc<Cell<Option<TaskId>>>,
    avatar: Cell<Option<NodeId>>,
    avatar_x: f32,
    settings: SharedState<Settings>,
}

impl Tab {
    /// The row and its label.
    pub(super) fn nodes(&self) -> [NodeId; 2] {
        [self.root, self.label]
    }

    pub(super) fn build(ui: &mut Ui, cx: &Context, route: Route, shape: TabShape) -> Self {
        let width = shape.width();
        let narrow = matches!(shape, TabShape::Narrow { .. });
        let settings = cx.settings.clone();
        let context = cx.clone();
        let cx = cx.clone();
        let title = route_label(route);
        let mut frame = rail_row(width);
        frame.set_on_click(move |ui, _| cx.navigate(ui, route));
        let root = ui.frame(frame);
        let mut children = None;
        ui.child_of(root, |ui| {
            let account = route == Route::Account;
            let label_x = if account && !narrow { 40.0 } else { 43.0 };
            let label = rail_label(title, width - label_x - 6.0)
                .font_size(if account { 12.0 } else { 13.0 })
                .at(Vec2::new(label_x, 10.5))
                .build(ui);
            let icon = rail_icon(
                route_icon(route),
                theme::muted(),
                if account && !narrow { 8.0 } else { 14.5 },
            )
            .build(ui);
            let mark = ui.frame(
                Frame::new(Size::Px(3.0), Size::Px(0.0), CLEAR)
                    .at(Vec2::new(0.0, 19.5))
                    .radius(2),
            );
            children = Some((label, icon, mark));
        });
        let (label, icon, mark) = children.expect("rail button exists");
        let active = Rc::new(Cell::new(false));
        let hovered = Rc::new(Cell::new(false));
        let animation = Rc::new(Cell::new(None));
        if let Some(mut frame) = ui.frame_mut(root) {
            let (active, hovered) = (active.clone(), hovered.clone());
            let (animation, settings) = (animation.clone(), settings.clone());
            let update = move |ui: &mut Ui, hover, from| {
                hovered.set(hover);
                tab_content(ui, label, icon, active.get(), hover);
                let to = tab_fill(active.get(), hover);
                let reduced = settings.borrow().motion == MotionPreference::Reduced;
                if motion::rail_tint(ui, root, &animation, from, to, reduced) {
                    from
                } else {
                    to
                }
            };
            let enter = update.clone();
            frame.set_on_hover(move |ui, (mut style, _)| {
                sidebar::entered();
                style.color = enter(ui, true, style.color)
            });
            frame.set_on_leave(move |ui, (mut style, geometry)| {
                style.color = update(ui, false, style.color);
                sidebar::left(ui, *geometry);
            });
        }
        let captioned = matches!(
            shape,
            TabShape::Narrow {
                captioned: true,
                ..
            }
        );
        if captioned
            || route == Route::Account
            || ui
                .text_width(title, 13.0, yoru::utils::Font::Default)
                .is_some_and(|text| text > width - 49.0)
        {
            theme::tooltip(title).attach(ui, root);
        }
        let tab = Self {
            route,
            root,
            label,
            icon,
            mark,
            active,
            hovered,
            animation,
            mark_animation: Rc::default(),
            avatar: Cell::new(None),
            // Centered under the icons of the narrow sidebar.
            avatar_x: if narrow { 11.0 } else { 8.0 },
            settings,
        };
        if route == Route::Account {
            let profile = PROFILE.with(|slot| slot.borrow().clone());
            tab.show_profile(ui, &context, profile.as_ref());
        }
        tab
    }

    /// Swap the generic account icon and caption for the signed-in user's avatar and name.
    fn show_profile(&self, ui: &mut Ui, cx: &Context, profile: Option<&(String, Option<String>)>) {
        if let Some(old) = self.avatar.take() {
            ui.remove_element(old);
        }
        if let Some(mut icon) = ui.text_mut(self.icon) {
            icon.visible = profile.is_none();
        }
        Text::set_text(
            ui,
            self.label,
            profile.map_or_else(|| route_label(Route::Account), |(name, _)| name.as_str()),
        );
        let Some((name, avatar)) = profile else {
            return;
        };
        let mut node = None;
        ui.child_of(self.root, |ui| {
            node = Some(match avatar {
                Some(url) => {
                    let art = cx.artwork(ui, url.trim(), 24.0, 24.0);
                    if let Some(mut frame) = ui.frame_mut(art) {
                        frame.geometry.offset = Vec2::new(self.avatar_x, 7.0);
                        frame.style.radius = 12_u32.into();
                    }
                    art
                }
                None => {
                    let disc = ui.frame(
                        Frame::new(
                            Size::Px(24.0),
                            Size::Px(24.0),
                            theme::alpha(theme::app_accent(), 32),
                        )
                        .at(Vec2::new(self.avatar_x, 7.0))
                        .radius(12),
                    );
                    ui.child_of(disc, |ui| {
                        let initial = name
                            .chars()
                            .next()
                            .map(|c| c.to_uppercase().to_string())
                            .unwrap_or_else(|| "?".into());
                        theme::text(&initial)
                            .font_size(13.0)
                            .bold()
                            .color(theme::app_accent())
                            .width(Size::Px(24.0))
                            .centered(true)
                            .at(Vec2::new(0.0, 4.0))
                            .selectable(false)
                            .build(ui);
                    });
                    disc
                }
            });
        });
        self.avatar.set(node);
    }

    pub(super) fn select(&self, ui: &mut Ui, route: Route) {
        let active = route == self.route;
        if self.active.replace(active) == active {
            return;
        }
        let hovered = self.hovered.get();
        let to = tab_fill(active, hovered);
        let from = ui.frame_mut(self.root).map_or(to, |tab| tab.style.color);
        let reduced = self.settings.borrow().motion == MotionPreference::Reduced;
        if !motion::rail_tint(ui, self.root, &self.animation, from, to, reduced)
            && let Some(mut tab) = ui.frame_mut(self.root)
        {
            tab.style.color = to;
        }
        if !motion::rail_mark(ui, self.mark, &self.mark_animation, active, reduced)
            && let Some(mut mark) = ui.frame_mut(self.mark)
        {
            mark.style.color = if active { theme::app_accent() } else { CLEAR };
        }
        tab_content(ui, self.label, self.icon, active, hovered);
    }
}

/// The bell, as a labeled row of the narrow sidebar if it gets a shape.
pub(super) fn notification_button(
    ui: &mut Ui,
    history: &Notifications,
    host: &modal::Host,
    row: Option<TabShape>,
) -> [NodeId; 2] {
    let icon_x = if row.is_some() { 14.5 } else { 10.5 };
    let width = row.map_or(38.0, TabShape::width);
    let mut label = None;
    let root = Panel::new(Size::Px(width), Size::Px(39.0), CLEAR)
        .radius(theme::control_radius())
        .clip(true)
        .change_cursor(Cursor::Click)
        .build(ui, |ui| {
            rail_icon(Icon::Bell, theme::foreground(), icon_x).build(ui);
            if row.is_some() {
                label = Some(rail_label(tr("notifications"), width - 49.0).build(ui));
            }
            let badge = ui.frame(
                Frame::new(Size::Px(6.0), Size::Px(6.0), theme::app_accent())
                    .at(Vec2::new(icon_x + 18.5, 5.0))
                    .radius(3),
            );
            history.attach_label(ui, badge, |ui, label, unread| {
                if let Some(mut frame) = ui.frame_mut(label) {
                    frame.visible = unread > 0;
                }
            });
        });
    if let Some(mut frame) = ui.frame_mut(root) {
        frame.set_on_hover(|_, (mut style, _)| {
            sidebar::entered();
            style.color = theme::alpha(theme::app_accent(), 22)
        });
        frame.set_on_leave(|ui, (mut style, geometry)| {
            style.color = CLEAR;
            sidebar::left(ui, *geometry);
        });
        let open = history.clone();
        let host = host.clone();
        frame.set_on_click(move |ui, (_, geometry)| open.show_history(ui, &host, geometry.area()));
    }
    if !matches!(
        row,
        Some(TabShape::Narrow {
            captioned: false,
            ..
        })
    ) {
        theme::tooltip(tr("notifications")).attach(ui, root);
    }
    [root, label.unwrap_or(root)]
}

pub(super) fn rail_row(width: f32) -> Frame {
    let mut frame = Frame::new(Size::Px(width), Size::Px(39.0), CLEAR)
        .radius(theme::control_radius())
        .clip(true);
    frame.cursor = Some(Cursor::Click);
    frame
}

pub(super) fn rail_label(title: &str, width: f32) -> Text {
    theme::text(title)
        .color(theme::muted())
        .font_size(13.0)
        .width(Size::Px(width.max(1.0)))
        .height(Size::Px(18.0))
        .at(Vec2::new(43.0, 10.5))
        .wrap(Wrap::None)
        .ellipsis()
        .selectable(false)
}

pub(super) fn rail_icon(icon: Icon, color: Color, x: f32) -> Text {
    theme::icon(icon, 17.0, color).at(Vec2::new(x, 11.0))
}

pub(super) fn tab_fill(active: bool, hovered: bool) -> Color {
    match (active, hovered) {
        (true, _) => theme::surface().lerp(theme::app_accent(), 0.10),
        (false, true) => theme::surface(),
        (false, false) => CLEAR,
    }
}

pub(super) fn tab_content(ui: &mut Ui, label: NodeId, icon: NodeId, active: bool, hover: bool) {
    let color = if active || hover {
        theme::foreground()
    } else {
        theme::muted()
    };
    if let Some(mut label) = ui.text_mut(label) {
        label.style.color = color;
    }
    if let Some(mut icon) = ui.text_mut(icon) {
        icon.style.color = if active { theme::app_accent() } else { color };
    }
}

pub(super) fn route_icon(route: Route) -> Icon {
    match route {
        Route::Home => Icon::House,
        Route::Discover => Icon::Globe,
        Route::Search => Icon::Search,
        Route::Calendar => Icon::Calendar,
        Route::Library => Icon::Bookmark,
        Route::ManualLibrary => Icon::FolderOpen,
        Route::Characters => Icon::Users,
        Route::Studios | Route::Studio(_) => Icon::Building,
        Route::Statistics => Icon::ChartColumn,
        Route::Account => Icon::User,
        Route::Settings => Icon::Settings,
        Route::Detail(_) | Route::ManualDetail(_) => Icon::Info,
        Route::Reader(_) | Route::OnlineReader(_) | Route::ManualReader(_) => Icon::FileText,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::yoru_frontend::i18n;
    use zanui::backend::settings::UiLanguage;

    #[test]
    fn shell_routes_use_pack_captions() {
        assert_eq!(route_label(Route::Library), "My library");
        i18n::apply(UiLanguage::Turkish);
        assert_eq!(route_label(Route::Calendar), "Yayın Takvimi");
        i18n::apply(UiLanguage::Japanese);
        assert_eq!(route_label(Route::Account), "アカウントと同期");
    }
}
