//! Shared shell dimensions and small, font-independent navigation icons.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use yoru::{
    states::SharedState,
    NodeId, TaskId, Ui,
    layout::{Align, StackLayout},
    raw_elements::frame::Frame,
    utils::{Color, Cursor, Size, Vec2, Wrap},
    widgets::{Panel, Text},
};

use zanui::backend::settings::{MotionPreference, Settings};

use super::{CLEAR, Context, Route, i18n::tr, modal, motion, notifications::Notifications, theme};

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
        Route::Detail(_) => "title_details",
        Route::Reader(_) | Route::OnlineReader(_) | Route::ManualReader(_) => "manga_reader",
    })
}

pub(super) fn logo(ui: &mut Ui) {
    ui.stack(
        StackLayout::horizontal(Size::Fill, Size::Px(48.0))
            .gap(8.0)
            .align(Align::Center),
        |ui| {
            let fill = theme::logo();
            let badge = ui.frame(Frame::new(Size::Px(32.0), Size::Px(32.0), fill).radius(9));
            ui.child_of(badge, |ui| {
                theme::text("Z")
                    .font_size(22.0)
                    .height(Size::Fill)
                    .centered(true)
                    .color(theme::on_color(fill))
                    .selectable(false)
                    .build(ui);
            });
            ui.stack(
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
            );
        },
    );
}

pub(super) fn page_inset(window_width: f32) -> f32 {
    if window_width < 1100.0 { 20.0 } else { 32.0 }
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
    settings: SharedState<Settings>,
}

impl Tab {
    pub(super) fn build(ui: &mut Ui, cx: &Context, route: Route, width: f32) -> Self {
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
            let label_x = if account { 40.0 } else { 43.0 };
            let label = rail_label(title, width - label_x - 6.0)
                .font_size(if account { 12.0 } else { 13.0 })
                .at(Vec2::new(label_x, 10.5))
                .build(ui);
            let icon = rail_icon(ui, if account { 8.0 } else { 14.5 });
            draw_icon(ui, icon, route, theme::muted());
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
                tab_content(ui, route, label, icon, active.get(), hover);
                let to = tab_fill(active.get(), hover);
                let reduced = settings.borrow().motion == MotionPreference::Reduced;
                if motion::rail_tint(ui, root, &animation, from, to, reduced) {
                    from
                } else {
                    to
                }
            };
            let enter = update.clone();
            frame
                .set_on_hover(move |ui, (mut style, _)| style.color = enter(ui, true, style.color));
            frame.set_on_leave(move |ui, (mut style, _)| {
                style.color = update(ui, false, style.color)
            });
        }
        if route == Route::Account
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
        if let Some(mut icon) = ui.frame_mut(self.icon) {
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
                        frame.geometry.offset = Vec2::new(8.0, 7.0);
                        frame.style.radius = 12_u32.into();
                    }
                    art
                }
                None => {
                    let disc = ui.frame(
                        Frame::new(
                            Size::Px(24.0),
                            Size::Px(24.0),
                            theme::alpha(theme::accent(), 32),
                        )
                        .at(Vec2::new(8.0, 7.0))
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
                            .color(theme::accent())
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
            mark.style.color = if active { theme::accent() } else { CLEAR };
        }
        tab_content(ui, self.route, self.label, self.icon, active, hovered);
    }
}

pub(super) fn notification_button(ui: &mut Ui, history: &Notifications, host: &modal::Host) {
    let root = Panel::new(Size::Px(38.0), Size::Px(39.0), CLEAR)
        .radius(theme::CONTROL_RADIUS)
        .clip(true)
        .change_cursor(Cursor::Click)
        .build(ui, |ui| {
            let icon = rail_icon(ui, 10.5);
            draw_glyph(ui, icon, theme::foreground(), bell_distance);
            let badge = ui.frame(
                Frame::new(Size::Px(6.0), Size::Px(6.0), theme::accent())
                    .at(Vec2::new(29.0, 5.0))
                    .radius(3),
            );
            history.attach_label(ui, badge, |ui, label, unread| {
                if let Some(mut frame) = ui.frame_mut(label) {
                    frame.visible = unread > 0;
                }
            });
        });
    if let Some(mut frame) = ui.frame_mut(root) {
        frame.set_on_hover(|_, (mut style, _)| style.color = theme::alpha(theme::accent(), 22));
        frame.set_on_leave(|_, (mut style, _)| style.color = CLEAR);
        let open = history.clone();
        let host = host.clone();
        frame.set_on_click(move |ui, (_, geometry)| open.show_history(ui, &host, geometry.area()));
    }
    theme::tooltip(tr("notifications")).attach(ui, root);
}

fn rail_row(width: f32) -> Frame {
    let mut frame = Frame::new(Size::Px(width), Size::Px(39.0), CLEAR)
        .radius(theme::CONTROL_RADIUS)
        .clip(true);
    frame.cursor = Some(Cursor::Click);
    frame
}

fn rail_label(title: &str, width: f32) -> Text {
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

fn rail_icon(ui: &mut Ui, x: f32) -> NodeId {
    ui.frame(Frame::new(Size::Px(17.0), Size::Px(17.0), CLEAR).at(Vec2::new(x, 11.0)))
}

fn tab_fill(active: bool, hovered: bool) -> Color {
    match (active, hovered) {
        (true, _) => theme::surface().lerp(theme::accent(), 0.10),
        (false, true) => theme::surface(),
        (false, false) => CLEAR,
    }
}

fn tab_content(ui: &mut Ui, route: Route, label: NodeId, icon: NodeId, active: bool, hover: bool) {
    let color = if active || hover {
        theme::foreground()
    } else {
        theme::muted()
    };
    if let Some(mut label) = ui.text_mut(label) {
        label.style.color = color;
    }
    draw_icon(
        ui,
        icon,
        route,
        if active { theme::accent() } else { color },
    );
}

// The egui sidebar uses normalized 1.5px strokes. Rasterize these tiny icons
// once per theme/selection change instead of depending on Unicode glyphs.
pub(super) fn draw_icon(ui: &mut Ui, node: NodeId, route: Route, color: Color) {
    draw_glyph(ui, node, color, |p| distance(route, p));
}

#[derive(Clone, Copy)]
pub(super) enum DetailIcon {
    Plus,
    Library,
    Characters,
    Heart,
    External,
}

impl DetailIcon {
    pub(super) fn draw(self, ui: &mut Ui, node: NodeId, color: Color) {
        match self {
            Self::Library => draw_icon(ui, node, Route::Library, color),
            Self::Characters => draw_icon(ui, node, Route::Characters, color),
            _ => draw_glyph(ui, node, color, |p| {
                let line = |path: &[(f32, f32)]| stroke(p, path);
                match self {
                    Self::Plus => {
                        line(&[(0.5, 0.15), (0.5, 0.85)]).min(line(&[(0.15, 0.5), (0.85, 0.5)]))
                    }
                    Self::External => line(&[(0.55, 0.14), (0.88, 0.14), (0.88, 0.47)])
                        .min(line(&[(0.88, 0.14), (0.38, 0.64)]))
                        .min(line(&[
                            (0.36, 0.17),
                            (0.14, 0.17),
                            (0.14, 0.87),
                            (0.83, 0.87),
                            (0.83, 0.64),
                        ])),
                    Self::Heart => line(&[
                        (0.5, 0.88),
                        (0.12, 0.49),
                        (0.08, 0.29),
                        (0.22, 0.15),
                        (0.39, 0.15),
                        (0.5, 0.3),
                        (0.61, 0.15),
                        (0.78, 0.15),
                        (0.92, 0.29),
                        (0.88, 0.49),
                        (0.5, 0.88),
                    ]),
                    Self::Library | Self::Characters => unreachable!(),
                }
            }),
        }
    }
}

pub(super) fn draw_spinner(ui: &mut Ui, node: NodeId, color: Color) {
    draw_glyph(ui, node, color, |p| {
        let p = p - Vec2::splat(0.5);
        let end = Vec2::new(0.23, 0.23);
        let length = |v: Vec2| v.x().hypot(v.y());
        if p.x() > p.y().abs() {
            length(p - end).min(length(p - Vec2::new(end.x(), -end.y())))
        } else {
            (length(p) - length(end)).abs()
        }
    });
}

fn draw_glyph(ui: &mut Ui, node: NodeId, color: Color, distance: impl Fn(Vec2) -> f32) {
    const SIDE: usize = 34;
    let [r, g, b, a] = color.get_color();
    let rgb = [r, g, b].map(|v| (v * 255.0).round() as u8);
    let mut rgba = Vec::with_capacity(SIDE * SIDE * 4);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let p = Vec2::new(
                (x as f32 + 0.5) / SIDE as f32,
                (y as f32 + 0.5) / SIDE as f32,
            );
            let d = distance(p);
            let coverage = (0.5 + (0.75 / 17.0 - d) * SIDE as f32).clamp(0.0, 1.0);
            rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], (a * coverage * 255.0).round() as u8]);
        }
    }
    ui.load_texture(node, rgba, SIDE as u32, SIDE as u32);
}

fn stroke(p: Vec2, points: &[(f32, f32)]) -> f32 {
    points
        .windows(2)
        .map(|pair| {
            let from = Vec2::new(pair[0].0, pair[0].1);
            let v = Vec2::new(pair[1].0, pair[1].1) - from;
            let d = p - from;
            let fraction =
                ((d.x() * v.x() + d.y() * v.y()) / (v.x() * v.x() + v.y() * v.y())).clamp(0.0, 1.0);
            let delta = d - v * fraction;
            delta.x().hypot(delta.y())
        })
        .fold(f32::INFINITY, f32::min)
}

fn bell_distance(p: Vec2) -> f32 {
    stroke(
        p,
        &[
            (0.17, 0.72),
            (0.27, 0.59),
            (0.29, 0.34),
            (0.35, 0.23),
            (0.50, 0.17),
            (0.65, 0.23),
            (0.71, 0.34),
            (0.73, 0.59),
            (0.83, 0.72),
            (0.17, 0.72),
        ],
    )
    .min(stroke(p, &[(0.42, 0.85), (0.50, 0.89), (0.58, 0.85)]))
}

fn distance(route: Route, p: Vec2) -> f32 {
    let line = |points: &[(f32, f32)]| stroke(p, points);
    let circle = |x: f32, y: f32, radius: f32| ((p.x() - x).hypot(p.y() - y) - radius).abs();
    match route {
        Route::Home => line(&[(0.1, 0.43), (0.5, 0.1), (0.9, 0.43)]).min(line(&[
            (0.23, 0.38),
            (0.23, 0.88),
            (0.43, 0.88),
            (0.43, 0.63),
            (0.63, 0.63),
            (0.63, 0.88),
            (0.8, 0.88),
            (0.8, 0.38),
        ])),
        Route::Discover => circle(0.5, 0.5, 0.42).min(line(&[
            (0.65, 0.28),
            (0.56, 0.58),
            (0.3, 0.72),
            (0.43, 0.42),
            (0.65, 0.28),
        ])),
        Route::Search => circle(0.43, 0.43, 0.29).min(line(&[(0.65, 0.65), (0.9, 0.9)])),
        Route::Calendar => line(&[
            (0.14, 0.25),
            (0.86, 0.25),
            (0.86, 0.84),
            (0.14, 0.84),
            (0.14, 0.25),
        ])
        .min(line(&[(0.14, 0.43), (0.86, 0.43)]))
        .min(line(&[(0.34, 0.13), (0.34, 0.31)]))
        .min(line(&[(0.66, 0.13), (0.66, 0.31)])),
        Route::Characters => circle(0.38, 0.29, 0.16)
            .min(line(&[
                (0.08, 0.86),
                (0.11, 0.65),
                (0.25, 0.55),
                (0.51, 0.55),
                (0.65, 0.65),
                (0.68, 0.86),
            ]))
            .min(line(&[(0.7, 0.2), (0.83, 0.29), (0.79, 0.43)]))
            .min(line(&[(0.77, 0.58), (0.9, 0.68), (0.93, 0.86)])),
        Route::Statistics => [(0.2, 0.58), (0.5, 0.22), (0.8, 0.4)]
            .into_iter()
            .map(|(x, top)| line(&[(x, 0.86), (x, top)]))
            .fold(f32::INFINITY, f32::min),
        Route::Settings => (0..8).fold(circle(0.5, 0.5, 0.25), |d, spoke| {
            let (s, c) = (spoke as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
            d.min(line(&[
                (0.5 + 0.31 * c, 0.5 + 0.31 * s),
                (0.5 + 0.46 * c, 0.5 + 0.46 * s),
            ]))
        }),
        Route::Account => circle(0.5, 0.3, 0.2).min(line(&[
            (0.12, 0.9),
            (0.15, 0.7),
            (0.33, 0.59),
            (0.67, 0.59),
            (0.85, 0.7),
            (0.88, 0.9),
        ])),
        _ => line(&[
            (0.15, 0.15),
            (0.15, 0.86),
            (0.35, 0.86),
            (0.35, 0.15),
            (0.15, 0.15),
        ])
        .min(line(&[(0.49, 0.15), (0.49, 0.86)]))
        .min(line(&[(0.65, 0.2), (0.85, 0.85)])),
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
