use crate::yoru_frontend::theme;
use yoru::{
    NodeId, Ui,
    layout::{Align, Padding, StackLayout},
    utils::{Cursor, Font, Size},
    widgets::{Button, ButtonHandle, ButtonStyle, TextInputHandle, TextInputStyle},
};

use super::{Context, Navigation, PAGES, Route, accent, background, catalog, muted};

pub(super) const HEIGHT: f32 = 64.0;

pub(super) struct TopBar {
    root: NodeId,
    back: ButtonHandle,
    forward: ButtonHandle,
    crumbs: NodeId,
    home_media: NodeId,
    pub(super) refresh: NodeId,
    pub(super) search: TextInputHandle,
}

impl TopBar {
    pub(super) fn build(ui: &mut Ui, cx: &Context, root: NodeId) -> Self {
        let mut bar = None;
        ui.child_of(root, |ui| {
            ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Fill)
                    .padding(Padding::symmetric(16.0, 0.0))
                    .gap(8.0)
                    .align(Align::Center),
                |ui| {
                    let nav = cx.clone();
                    let back = button("‹ Back", 70.0)
                        .on_click(move |ui| nav.back(ui))
                        .build(ui);
                    let nav = cx.clone();
                    let forward = button("Forward ›", 86.0)
                        .on_click(move |ui| nav.forward(ui))
                        .build(ui);
                    let refresh = ui.stack(StackLayout::horizontal(Size::Auto, Size::Auto), |_| {});
                    let crumbs = ui.stack(
                        StackLayout::horizontal(Size::Fill, Size::Auto)
                            .gap(6.0)
                            .align(Align::Center),
                        |_| {},
                    );
                    let home_media = ui.stack(
                        StackLayout::horizontal(Size::Auto, Size::Auto).gap(4.0),
                        |_| {},
                    );
                    let nav = cx.clone();
                    let search = theme::input(192.0)
                        .placeholder("Search titles…")
                        .style(TextInputStyle {
                            height: 36.0,
                            ..theme::input_style()
                        })
                        .on_submit(move |ui, query| catalog::search(ui, &nav, query))
                        .build(ui);
                    let nav = cx.clone();
                    let field = search.clone();
                    button("Search", 74.0)
                        .on_click(move |ui| catalog::search(ui, &nav, &field.text()))
                        .build(ui);
                    bar = Some(Self {
                        root,
                        back,
                        forward,
                        crumbs,
                        home_media,
                        refresh,
                        search,
                    });
                },
            );
        });
        bar.expect("top bar frame exists")
    }

    pub(super) fn update(&self, ui: &mut Ui, cx: &Context, nav: &Navigation) {
        let route = nav.current();
        let visible = !matches!(route, Route::Reader(_) | Route::ManualReader(_));
        if let Some(mut frame) = ui.frame_mut(self.root) {
            frame.visible = visible;
            frame.geometry.height = Size::Px(if visible { HEIGHT } else { 0.0 });
        }
        ui.clear_children(self.refresh);
        ui.clear_children(self.home_media);
        let placeholder = if route == Route::Home {
            ui.child_of(self.home_media, |ui| catalog::home_media_buttons(ui, cx));
            match cx.home.borrow().media() {
                zanui::backend::cache::MediaKind::Manga => "Search manga…",
                _ => "Search anime…",
            }
        } else {
            "Search titles…"
        };
        self.search.set_placeholder(ui, placeholder);
        if !visible {
            return;
        }
        for (button, enabled) in [
            (self.back, nav.cursor > 0),
            (self.forward, nav.cursor + 1 < nav.history.len()),
        ] {
            button.set_style(ui, button_style(enabled));
            button.change_cursor(
                ui,
                if enabled {
                    Cursor::Click
                } else {
                    Cursor::Normal
                },
            );
        }
        ui.clear_children(self.crumbs);
        ui.child_of(self.crumbs, |ui| {
            if route != Route::Home {
                let home = cx.clone();
                crumb(
                    ui,
                    "Home",
                    Some(move |ui: &mut Ui| home.navigate(ui, Route::Home)),
                );
                separator(ui);
                if matches!(route, Route::Detail(_))
                    && let Some(index) = nav.history[..nav.cursor]
                        .iter()
                        .rposition(|route| !matches!(route, Route::Detail(_)))
                    && nav.history[index] != Route::Home
                {
                    let cx = cx.clone();
                    crumb(
                        ui,
                        route_label(nav.history[index]),
                        Some(move |ui: &mut Ui| cx.jump(ui, index)),
                    );
                    separator(ui);
                }
            }
            crumb(ui, route_label(route), None::<fn(&mut Ui)>);
        });
    }
}

fn separator(ui: &mut Ui) {
    theme::text("›")
        .font_size(15.0)
        .width(Size::Px(10.0))
        .color(muted())
        .selectable(false)
        .build(ui);
}

fn crumb(ui: &mut Ui, label: &str, click: Option<impl FnMut(&mut Ui) + 'static>) {
    let size = 13.0;
    let width = ui
        .text_width(label, size, Font::Default)
        .unwrap_or(label.chars().count() as f32 * 8.0);
    let text = theme::text(label)
        .font_size(size)
        .width(Size::Px(width.ceil() + 4.0))
        .selectable(false);
    if let Some(click) = click {
        text.color(accent())
            .change_cursor(Cursor::Click)
            .on_click(click)
            .build(ui);
    } else {
        text.build(ui);
    }
}

fn route_label(route: Route) -> &'static str {
    match route {
        Route::Detail(_) => "Title details",
        Route::Reader(_) | Route::ManualReader(_) => "Manga reader",
        _ => PAGES
            .iter()
            .find_map(|&(page, label)| (page == route).then_some(label))
            .unwrap_or(""),
    }
}

pub(super) fn button(text: &str, width: f32) -> Button {
    Button::new(text, width, 36.0).style(button_style(true))
}

fn button_style(enabled: bool) -> ButtonStyle {
    if enabled {
        theme::button()
    } else {
        ButtonStyle {
            background: background(),
            hover: background(),
            text: muted(),
            ..theme::button()
        }
    }
}
