use std::rc::Rc;

use yoru::{
    NodeId, Ui,
    input::{MouseButton, MouseKind},
    layout::{Axis, StackLayout},
    raw_elements::frame::Frame,
    utils::{Area, Size, Vec2},
    widgets::ScrollArea,
};
use zanui::backend::{
    anilist::ANILIST_CLIENT,
    cache::{AnimePage, MediaKind},
};

use super::super::{
    Context, Route, Update, action, cache_first,
    detail::{description, links},
    detail_hero::{metadata, status_name},
    media_id, replace, slot, styled_text_block, title, wrapped,
};
use crate::yoru_frontend::theme;

pub(in crate::yoru_frontend::catalog) fn install(
    ui: &mut Ui,
    cx: &Context,
    node: NodeId,
    page: &AnimePage,
) {
    if media_id(page.id).is_none() {
        return;
    }
    let cx = cx.clone();
    let page = Rc::new(page.clone());
    if let Some(mut frame) = ui.frame_mut(node) {
        let mut middle_press: Option<Vec2> = None;
        frame.set_on_mouse(move |ui, _, event| match event.kind {
            MouseKind::Press(MouseButton::Middle) => middle_press = Some(event.cursor),
            MouseKind::Move => {
                if middle_press.is_some_and(|start| moved(start, event.cursor)) {
                    middle_press = None;
                }
            }
            MouseKind::Release(MouseButton::Middle) => {
                if middle_press
                    .take()
                    .is_some_and(|start| !moved(start, event.cursor))
                    && links::released_inside(event, MouseButton::Middle)
                {
                    show(ui, &cx, &page);
                }
            }
            _ => {
                if let Some(anchor) = links::context_anchor(event) {
                    menu(ui, &cx, &page, anchor);
                }
            }
        });
    }
}

fn moved(start: Vec2, end: Vec2) -> bool {
    (end - start).abs().max_element() > 4.0
}

fn menu(ui: &mut Ui, cx: &Context, page: &Rc<AnimePage>, anchor: Area) {
    if hidden(cx, page) {
        return;
    }
    let Some(id) = media_id(page.id) else {
        return;
    };
    let manga = page.media_type == Some(MediaKind::Manga);
    const WIDTH: f32 = 196.0;
    let rows = if manga { 5.0 } else { 4.0 };
    let dialog = cx.modals.menu(ui, anchor, Vec2::new(WIDTH, rows * 42.0 + 16.0));
    dialog.body.add(ui, |ui| {
        let context = cx.clone();
        let preview_page = page.clone();
        action(ui, "Quick preview", WIDTH - 16.0, move |ui| {
            show(ui, &context, &preview_page)
        });
        detail_action(ui, cx, id, WIDTH - 16.0);
        if manga {
            let context = cx.clone();
            action(ui, "Read manga", WIDTH - 16.0, move |ui| {
                context.navigate(ui, Route::Reader(id))
            });
        }
        if let Some(url) = links::anilist(page) {
            links::anilist_actions(ui, cx, &url, WIDTH - 16.0);
        }
    });
}

fn show(ui: &mut Ui, cx: &Context, page: &AnimePage) {
    if hidden(cx, page) {
        return;
    }
    let Some(id) = media_id(page.id) else {
        return;
    };
    let dialog = cx.modals.show_wide(ui, "Quick preview", 760.0, ui.window_size().y() * 0.92);
    let mut context = cx.clone();
    context.clips.clear();
    let context = context.clipped_to(dialog.body.root);
    let mut body = None;
    let mut notice = None;
    dialog.body.add(ui, |ui| {
        body = Some(slot(ui));
        notice = Some(slot(ui));
    });
    let (body, notice) = (body.unwrap(), notice.unwrap());
    let width = dialog.field_width;
    replace(ui, body, |ui| overview(ui, &context, page, width));
    ui.child_of(dialog.footer, |ui| detail_action(ui, cx, id, 154.0));

    let view = context.clone();
    let mut cached_at = None;
    cache_first(
        ui,
        &context,
        body,
        async move { ANILIST_CLIENT.cached_media_by_id(id).await },
        async move {
            ANILIST_CLIENT
                .get_media_by_id(id)
                .await
                .map_err(|error| error.to_string())
        },
        move |ui, update| match update {
            Update::Preview(page) => {
                cached_at = Some((page.fetched_at, page.is_adult));
                replace(ui, body, |ui| overview(ui, &view, &page, width));
            }
            Update::Finished(Ok(page)) if cached_at != Some((page.fetched_at, page.is_adult)) => {
                replace(ui, body, |ui| overview(ui, &view, &page, width));
            }
            Update::Finished(Err(_)) => {
                replace(ui, notice, |ui| {
                    wrapped(
                        ui,
                        "Full preview details are unavailable. Showing available information.",
                    )
                });
            }
            Update::Finished(Ok(_)) => (),
        },
    );
}

fn overview(ui: &mut Ui, cx: &Context, page: &AnimePage, width: f32) {
    if hidden(cx, page) {
        wrapped(ui, "This title is hidden by your adult-content setting.");
        return;
    }
    let name = title(page, cx.settings.borrow().title_language);
    let (axis, cover_width) = if width >= 440.0 {
        (Axis::Horizontal, (width * 0.3).clamp(136.0, 220.0))
    } else {
        (Axis::Vertical, width.clamp(1.0, 136.0))
    };
    ui.stack(
        StackLayout::new(axis, Size::Fill, Size::Auto).gap(16.0),
        |ui| {
            let art = super::cover(ui, cx, &page.image, name, cover_width, 10);
            super::adult_badge(ui, art, page);
            // Side by side, the text column is capped at the cover's height; the synopsis scrolls.
            let column = if axis == Axis::Horizontal {
                Size::Px(cover_width * super::COVER_RATIO)
            } else {
                Size::Auto
            };
            ui.stack(
                StackLayout::vertical(Size::Fill, column).gap(8.0),
                |ui| {
                    styled_text_block(ui, name, 26.0, |text| text.bold());
                    ui.stack(
                        StackLayout::horizontal(Size::Fill, Size::Auto)
                            .align(yoru::layout::Align::Center)
                            .gap(10.0),
                        |ui| {
                            status_badge(ui, status_name(page));
                            if let Some(score) = page.average_score {
                                theme::text(&format!("★ {:.1} / 10", score as f32 / 10.0))
                                    .width(Size::Auto)
                                    .selectable(false)
                                    .font_size(14.0)
                                    .bold()
                                    .color(theme::gold())
                                    .selectable(false)
                                    .build(ui);
                            }
                        },
                    );
                    styled_text_block(ui, &metadata(page).join(" "), 14.0, |text| {
                        text.color(theme::muted())
                    });
                    if !page.genres.is_empty() {
                        styled_text_block(ui, &page.genres.join(" · "), 13.0, |text| {
                            text.color(theme::accent())
                        });
                    }
                    if axis == Axis::Horizontal {
                        ScrollArea::new(Size::Fill, Size::Fill)
                            .gap(8.0)
                            .scroll_bar(true)
                            .build(ui, |ui| synopsis(ui, page));
                    }
                },
            );
        },
    );
    if axis == Axis::Vertical {
        synopsis(ui, page);
    }
}

fn synopsis(ui: &mut Ui, page: &AnimePage) {
    ui.frame(Frame::new(Size::Fill, Size::Px(4.0), crate::yoru_frontend::CLEAR));
    theme::text("SYNOPSIS")
        .font_size(11.0)
        .bold()
        .color(theme::muted())
        .selectable(false)
        .build(ui);
    let synopsis = description(&page.description);
    wrapped(
        ui,
        if synopsis.is_empty() {
            "No synopsis in this preview. Open details for more."
        } else {
            &synopsis
        },
    );
}

fn status_badge(ui: &mut Ui, status: &str) {
    let ink = theme::accent();
    let width = 18.0 + status.chars().count() as f32 * 6.5;
    let chip = ui.frame(
        Frame::new(Size::Px(width), Size::Px(25.0), theme::alpha(ink, 26))
            .radius(6)
            .border(1.0, theme::alpha(ink, 64)),
    );
    ui.child_of(chip, |ui| {
        theme::text(status)
            .font_size(11.0)
            .color(ink)
            .at(Vec2::new(0.0, 5.0))
            .centered(true)
            .selectable(false)
            .build(ui);
    });
}

fn detail_action(ui: &mut Ui, cx: &Context, id: u32, width: f32) {
    let cx = cx.clone();
    action(ui, "View details", width, move |ui| {
        cx.navigate(ui, Route::Detail(id))
    });
}

fn hidden(cx: &Context, page: &AnimePage) -> bool {
    page.is_adult == Some(true) && !cx.settings.borrow().enable_hentai
}
