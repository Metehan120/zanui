//! The official services that have an anime. ZanUI only opens their page in the browser.

use std::time::Duration;

use yoru::{
    NodeId, Ui,
    layout::{Align, Justify, Padding, StackLayout},
    raw_elements::frame::Frame,
    utils::{Color, Cursor, Icon, Size, TextAlign, Vec2},
    widgets::Text,
};
use zanui::backend::community::{self, StreamingService};

use crate::yoru_frontend::{
    Context,
    catalog::{detail::links, replace, slot, styled_text_block},
    controls::Button,
    failure,
    i18n::tr,
    modal::close_style,
    page,
    skeleton::Skeleton,
    theme,
};

const PLACEHOLDERS: usize = 3;
const ROW_HEIGHT: f32 = 60.0;
const BADGE: f32 = 40.0;

pub(super) fn open(ui: &mut Ui, cx: &Context, id: u32, name: &str) {
    let dialog = cx.modals.card(ui, Vec2::new(460.0, 480.0));
    let leading = dialog.leading.expect("a card has room for its header");
    ui.child_of(leading, |ui| header(ui, cx, name));
    let footer = dialog.footer;
    ui.child_of(footer, |ui| {
        styled_text_block(ui, tr("where_to_watch_hint"), 12.0, |text| {
            text.color(theme::muted()).selectable(false)
        });
    });
    dialog.body.add(ui, |ui| {
        ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |ui| {
            let notice = slot(ui);
            let results = slot(ui);
            load(ui, cx, results, notice, footer, id);
        });
    });
}

fn header(ui: &mut Ui, cx: &Context, name: &str) {
    ui.stack(
        StackLayout::horizontal(Size::Fill, Size::Auto)
            .padding(Padding {
                bottom: 4.0,
                ..Padding::ZERO
            })
            .gap(12.0),
        |ui| {
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto).gap(2.0),
                |ui| {
                    line(tr("where_to_watch")).font_size(19.0).build(ui);
                    line(name).font_size(13.0).color(theme::muted()).build(ui);
                },
            );
            let host = cx.modals.clone();
            Button::new("", 28.0, 30.0)
                .icon(Icon::X)
                .style(close_style())
                .on_click(move |ui| host.cancel(ui))
                .build(ui);
        },
    );
}

fn load(ui: &mut Ui, cx: &Context, results: NodeId, notice: NodeId, footer: NodeId, id: u32) {
    replace(ui, results, |ui| placeholders(ui, cx));
    let context = cx.clone();
    cx.task(
        ui,
        results,
        async move {
            tokio::time::timeout(Duration::from_secs(70), community::media_streaming(id))
                .await
                .map_err(|_| tr("anilist_took_too_long").to_owned())?
        },
        move |ui, result| {
            // Nothing to open, so nothing to explain.
            if result.as_ref().is_ok_and(Vec::is_empty) {
                ui.clear_children(footer);
            }
            replace(ui, results, |ui| match result {
                Ok(services) if services.is_empty() => page::empty(
                    ui,
                    Icon::Play,
                    tr("where_to_watch_none"),
                    tr("where_to_watch_none_hint"),
                    |_| {},
                ),
                Ok(services) => {
                    list(ui, |ui| {
                        for service in services {
                            row(ui, &context, notice, service);
                        }
                    });
                }
                Err(error) => {
                    failure::page(ui, tr("anilist_load_failed"), &error, |ui| {
                        failure::retry(ui, true, move |ui| {
                            load(ui, &context, results, notice, footer, id)
                        })
                    });
                }
            });
        },
    );
}

fn list(ui: &mut Ui, rows: impl FnOnce(&mut Ui)) -> NodeId {
    ui.stack(StackLayout::vertical(Size::Fill, Size::Auto).gap(6.0), rows)
}

fn placeholders(ui: &mut Ui, cx: &Context) {
    let mut skeleton = Skeleton::default();
    let root = list(ui, |ui| {
        for _ in 0..PLACEHOLDERS {
            skeleton.block(ui, Size::Fill, ROW_HEIGHT, 12);
        }
    });
    skeleton.pulse(ui, root, &cx.settings, |_| true);
}

fn row(ui: &mut Ui, cx: &Context, notice: NodeId, service: StreamingService) {
    let brand = brand(&service.color).unwrap_or_else(theme::accent);
    let detail = detail(&service);
    // The page behind can be glass, but the dialog is not.
    let style = theme::raised_button();
    let shell = ui.frame(
        Frame::new(Size::Fill, Size::Px(ROW_HEIGHT), style.background)
            .border(theme::border_width(), theme::border())
            .radius(theme::radius(8)),
    );
    if let Some(mut frame) = ui.frame_mut(shell) {
        frame.cursor = Some(Cursor::Click);
        frame.set_on_hover(move |_, (mut frame, _)| {
            frame.color = style.background.lerp(brand, 0.10);
            frame.border_color = theme::border().lerp(brand, 0.65);
        });
        frame.set_on_leave(move |_, (mut frame, _)| {
            frame.color = style.background;
            frame.border_color = theme::border();
        });
        let (cx, url) = (cx.clone(), service.url);
        frame.set_on_click(move |ui, _| links::open(ui, &cx, notice, url.clone()));
    }
    ui.child_of(shell, |ui| {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Fill)
                .align(Align::Center)
                .padding(Padding {
                    top: 0.0,
                    bottom: 0.0,
                    left: 10.0,
                    right: 16.0,
                })
                .gap(12.0),
            |ui| {
                badge(ui, &service.name, brand);
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(1.0),
                    |ui| {
                        line(&service.name).font_size(15.0).bold().build(ui);
                        line(&detail)
                            .font_size(12.0)
                            .color(theme::muted())
                            .build(ui);
                    },
                );
                line(tr("where_to_watch_go"))
                    .width(Size::Auto)
                    .font_size(13.0)
                    .color(theme::accent())
                    .build(ui);
                theme::icon(Icon::ExternalLink, 14.0, theme::accent()).build(ui);
            },
        );
    });
}

/// One line that is no higher than its letters need, so that it centers.
fn line(text: &str) -> Text {
    theme::text(text)
        .width(Size::Fill)
        .height(Size::Auto)
        .max_lines(1)
        .ellipsis()
        .selectable(false)
}

/// The first letter of a service on its own color, in place of a logo.
fn badge(ui: &mut Ui, name: &str, color: Color) {
    let badge = ui.frame(
        Frame::new(Size::Px(BADGE), Size::Px(BADGE), color)
            .border(theme::border_width(), theme::alpha(theme::foreground(), 36))
            .radius(theme::radius(9)),
    );
    let letter: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
    ui.child_of(badge, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Fill).justify(Justify::Center),
            |ui| {
                line(&letter)
                    .font_size(17.0)
                    .bold()
                    .color(theme::on_color(color))
                    .align(TextAlign::Center)
                    .build(ui);
            },
        );
    });
}

/// What tells links to the same service apart, or else the site it leads to.
fn detail(service: &StreamingService) -> String {
    if !service.note.is_empty() {
        return service.note.clone();
    }
    let host = reqwest::Url::parse(&service.url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_default();
    host.strip_prefix("www.").unwrap_or(&host).to_owned()
}

/// A service's color as AniList writes it, such as `#F88B24`.
fn brand(hex: &str) -> Option<Color> {
    let hex = hex.strip_prefix('#').filter(|hex| hex.len() == 6)?;
    let value = u32::from_str_radix(hex, 16).ok()?;
    Some(Color::hex(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_to_the_same_service_can_be_told_apart() {
        let service = |note: &str| StreamingService {
            name: "YouTube".into(),
            url: "https://www.youtube.com/@muse".into(),
            color: String::new(),
            note: note.into(),
        };
        assert_eq!(detail(&service("Muse Asia")), "Muse Asia");
        assert_eq!(detail(&service("")), "youtube.com");
    }

    #[test]
    fn only_full_hex_colors_are_used() {
        assert_eq!(
            brand("#F88B24").map(|color| color.get_color()),
            Some(Color::rgb(0xF8, 0x8B, 0x24).get_color())
        );
        for color in ["", "F88B24", "#FFF", "#GGGGGG", "#F88B24FF"] {
            assert!(brand(color).is_none());
        }
    }
}
