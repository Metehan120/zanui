use std::cell::Cell;

use crate::yoru_frontend::theme;
use yoru::{
    NodeId, Ui,
    layout::{Axis, Padding, StackLayout},
    raw_elements::frame::Frame,
    utils::{Color, Corners, Cursor, Font, Size, Vec2},
};
use zanui::backend::cache::{AnimePage, MediaKind, Season, Status};

use super::{
    Context, cards, detail::links, format_name, image_url, kind_name, poster, replace, slot,
    styled_text_block, title,
};
use crate::yoru_frontend::{CLEAR, accent, background, chrome, muted, rail_width};

mod artwork;
mod info;
mod tools;

const HERO_GAP: f32 = 24.0;

pub(super) fn page_padding(window: f32) -> Padding {
    Padding {
        top: 8.0,
        bottom: 24.0,
        ..Padding::symmetric(chrome::page_inset(window), 0.0)
    }
}

struct Geometry {
    width: f32,
    banner: f32,
    inset: f32,
    side_by_side: bool,
    cover: f32,
    facts: f32,
    tools: Option<f32>,
}

impl Geometry {
    fn new(width: f32, has_banner: bool, tools_width: f32) -> Self {
        let banner = if has_banner {
            (width * 0.23).clamp(140.0, 250.0)
        } else {
            0.0
        };
        let side_by_side = width >= 640.0;
        let inset = if has_banner && side_by_side {
            (width * 0.03).clamp(16.0, 44.0)
        } else {
            0.0
        };
        let cover = if side_by_side {
            (width * 0.22).clamp(160.0, 205.0)
        } else {
            width.min(150.0)
        };
        let content = if side_by_side {
            width - 2.0 * inset - cover - HERO_GAP
        } else {
            width
        };
        let tools =
            (content >= 900.0 && content >= tools_width + HERO_GAP + 400.0).then_some(tools_width);
        let facts = content - tools.map_or(0.0, |width| width + HERO_GAP);
        Self {
            width,
            banner,
            inset,
            side_by_side,
            cover,
            facts,
            tools,
        }
    }

    fn cover_top(&self) -> f32 {
        self.banner * 0.60
    }

    fn heading_offset(&self) -> f32 {
        if self.side_by_side {
            self.banner * 0.24
        } else {
            0.0
        }
    }

    fn title_size(&self) -> f32 {
        if self.facts < 480.0 { 28.0 } else { 34.0 }
    }

    fn body_inset(&self) -> f32 {
        (self.inset * 0.6).round()
    }
}

fn page_width(ui: &Ui) -> f32 {
    let window = ui.window_size().x();
    (window - rail_width(window) - 2.0 * chrome::page_inset(window)).max(1.0)
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, id: u32, page: &AnimePage, synopsis: &str) {
    let banner_url = page.banner.as_ref().and_then(image_url);
    let tools_width = tools::WIDE_WIDTH;
    let geometry = Geometry::new(page_width(ui), banner_url.is_some(), tools_width);
    let hero = ui.frame(Frame::new(Size::Fill, Size::Auto, CLEAR));
    let mut banner = None;
    let mut body = None;
    let mut cover = None;
    let mut cover_image = None;
    let mut content = None;
    let mut facts = None;
    let mut tools = None;
    let mut heading = None;
    let mut subtitle = None;
    let mut badges = None;
    let mut airing = None;
    let mut genres = None;
    ui.child_of(hero, |ui| {
        if let Some(url) = banner_url {
            let image = cx.artwork(ui, url, geometry.width, geometry.banner);
            artwork::Kind::Banner.install(ui, cx, image, page);
            if let Some(mut frame) = ui.frame_mut(image) {
                frame.style.radius = Corners::all(12.0);
                frame.geometry.clip = true;
            }
            // A child fades the lower half into the page, without altering cached pixels.
            let mut fade = None;
            ui.child_of(image, |ui| {
                let mut overlay = Frame::new(Size::Fill, Size::Px(geometry.banner * 0.52), CLEAR)
                    .at(Vec2::new(0.0, geometry.banner * 0.48))
                    .gradient(background(), 180.0)
                    .corners(0, 0, 12, 12);
                // In a single Yoru layer, images always paint after rectangles.
                overlay.geometry.layer = 1;
                fade = Some(ui.frame(overlay));
            });
            banner = fade.map(|fade| (image, fade));
        }
        body = Some(
            ui.stack(StackLayout::horizontal(Size::Fill, Size::Auto), |ui| {
                cover = Some(ui.stack(
                    StackLayout::vertical(Size::Px(geometry.cover), Size::Auto).gap(12.0),
                    |ui| {
                        let image =
                            poster(ui, cx, &page.image, geometry.cover, geometry.cover * 1.42);
                        if let Some(mut frame) = ui.frame_mut(image) {
                            frame.style.radius = Corners::all(10.0);
                        }
                        cover_image = Some(image);
                        cards::adult_badge(ui, image, page);
                        artwork::Kind::Poster.install(ui, cx, image, page);
                        ui.stack(
                            StackLayout::vertical(Size::Fill, Size::Auto).gap(4.0),
                            |ui| {
                                external_links(ui, cx, page);
                            },
                        );
                    },
                ));
                content = Some(ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(12.0),
                    |ui| {
                        facts = Some(ui.stack(
                            StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
                            |ui| {
                                heading = Some(slot(ui));
                                subtitle = info::mount(ui, cx, page);
                                badges =
                                    Some(Inline::new(ui, CHIP_HEIGHT, 8.0, 6.0, |ui, items| {
                                        items.push(badge(
                                            ui,
                                            status_name(page),
                                            accent(),
                                            theme::alpha(accent(), 26),
                                            theme::alpha(accent(), 64),
                                        ));
                                        if let Some(score) = page.average_score {
                                            items.push(badge(
                                                ui,
                                                &format!("{:.1} / 10", score as f32 / 10.0),
                                                theme::gold(),
                                                theme::alpha(theme::gold(), 26),
                                                theme::alpha(theme::gold(), 64),
                                            ));
                                        }
                                        for text in metadata(page) {
                                            items.push(inline_text(ui, &text, 14.0, |text| text));
                                        }
                                    }));
                                airing = info::airing(ui, page);
                                if !page.genres.is_empty() {
                                    genres = Some(Inline::new(
                                        ui,
                                        CHIP_HEIGHT,
                                        7.0,
                                        7.0,
                                        |ui, items| {
                                            for genre in &page.genres {
                                                items.push(badge(
                                                    ui,
                                                    genre,
                                                    accent(),
                                                    theme::surface().lerp(accent(), 0.09),
                                                    theme::border().lerp(accent(), 0.08),
                                                ));
                                            }
                                        },
                                    ));
                                }
                            },
                        ));
                        tools = Some(tools::mount(ui, cx, id, page));
                    },
                ));
            }),
        );
    });
    let heading = heading.unwrap();
    let name = title(page, cx.settings.borrow().title_language).to_owned();
    let mut title_size = None;

    let mut story_text = None;
    let story = ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |ui| {
        divider(ui);
        spacer(ui, 10.0);
        story_text = Some(ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(5.0),
            |ui| {
                section_heading(ui, "The story");
                styled_text_block(
                    ui,
                    if synopsis.is_empty() {
                        "No synopsis available yet."
                    } else {
                        synopsis
                    },
                    15.0,
                    |text| text.color(muted()),
                );
            },
        ));
    });

    // Resize the existing nodes: requests, loaded textures and button handlers stay in place.
    let (body, cover, cover_image, content, facts, tools, story_text) = (
        body.unwrap(),
        cover.unwrap(),
        cover_image.unwrap(),
        content.unwrap(),
        facts.unwrap(),
        tools.unwrap(),
        story_text.unwrap(),
    );
    let mut layout = move |ui: &mut Ui, g: &Geometry| {
        if title_size != Some(g.title_size()) {
            title_size = Some(g.title_size());
            replace(ui, heading, |ui| {
                styled_text_block(ui, &name, g.title_size(), |text| text.selectable(false));
            });
        }
        if let Some((image, fade)) = banner {
            if let Some(mut frame) = ui.frame_mut(image) {
                frame.geometry.width = Size::Px(g.width);
                frame.geometry.height = Size::Px(g.banner);
            }
            if let Some(mut frame) = ui.frame_mut(fade) {
                frame.geometry.offset = Vec2::new(0.0, g.banner * 0.48);
                frame.geometry.height = Size::Px(g.banner * 0.52);
            }
        }
        if let Some(mut stack) = ui.stack_mut(body) {
            stack.geometry.layer = 2;
            stack.geometry.offset = Vec2::new(g.inset, g.cover_top());
            stack.geometry.width = Size::Px(g.width - 2.0 * g.inset);
            stack.axis = if g.side_by_side {
                Axis::Horizontal
            } else {
                Axis::Vertical
            };
            stack.gap = if g.side_by_side { HERO_GAP } else { 16.0 };
        }
        set_stack_width(ui, cover, Size::Px(g.cover));
        if let Some(mut frame) = ui.frame_mut(cover_image) {
            frame.geometry.width = Size::Px(g.cover);
            frame.geometry.height = Size::Px(g.cover * 1.42);
        }
        if let Some(mut stack) = ui.stack_mut(content) {
            stack.axis = if g.tools.is_some() {
                Axis::Horizontal
            } else {
                Axis::Vertical
            };
            stack.gap = if g.tools.is_some() {
                HERO_GAP
            } else if g.side_by_side {
                8.0
            } else {
                16.0
            };
            stack.padding.top = g.heading_offset();
        }
        set_stack_width(ui, facts, Size::Px(g.facts));
        tools.layout(ui, g.tools, g.tools.unwrap_or(g.facts));
        for row in [
            subtitle.as_ref(),
            badges.as_ref(),
            airing.as_deref(),
            genres.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            row.layout(ui, g.facts);
        }
        let inset = g.body_inset();
        if let Some(mut stack) = ui.stack_mut(story) {
            stack.padding = Padding {
                top: 8.0,
                ..Padding::symmetric(inset, 0.0)
            };
        }
        set_stack_width(
            ui,
            story_text,
            Size::Px((g.width - 2.0 * inset).min(1220.0)),
        );
    };
    layout(ui, &geometry);
    let mut last_width = geometry.width;
    ui.on_update(hero, move |ui: &mut _, _| {
        let width = page_width(ui);
        if width != last_width {
            last_width = width;
            layout(ui, &Geometry::new(width, banner.is_some(), tools_width));
        }
    });
}

fn set_stack_width(ui: &mut Ui, node: NodeId, width: Size) {
    if let Some(mut stack) = ui.stack_mut(node) {
        stack.geometry.width = width;
    }
}

pub(super) fn section_heading(ui: &mut Ui, text: &str) {
    styled_text_block(ui, text, 23.0, |text| text.selectable(false));
}

pub(super) fn spacer(ui: &mut Ui, height: f32) {
    ui.frame(Frame::new(Size::Fill, Size::Px(height), CLEAR));
}

pub(super) fn section(
    ui: &mut Ui,
    has_banner: impl Fn() -> bool + 'static,
    build: impl FnOnce(&mut Ui),
) {
    let inset = move |ui: &Ui| Geometry::new(page_width(ui), has_banner(), 0.0).body_inset();
    let root = ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).padding(Padding::symmetric(inset(ui), 0.0)),
        build,
    );
    ui.on_update(root, move |ui, node| {
        let padding = inset(ui);
        if let Some(mut stack) = ui.stack_mut(node)
            && stack.padding.left != padding
        {
            stack.padding = Padding::symmetric(padding, 0.0);
        }
    });
}

pub(super) fn divider(ui: &mut Ui) {
    ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));
}

fn external_links(ui: &mut Ui, cx: &Context, page: &AnimePage) {
    let notice = slot(ui);
    for (label, url, anilist) in [
        ("View on AniList ↗", links::anilist(page), true),
        ("MyAnimeList ↗", links::mal(page), false),
    ] {
        let Some(url) = url else {
            continue;
        };
        let context = cx.clone();
        let target = url.clone();
        let link = theme::text(label)
            .font_size(12.0)
            .color(accent())
            .change_cursor(Cursor::Click)
            .selectable(false)
            .on_click(move |ui| links::open(ui, &context, notice, target.clone()));
        if anilist {
            let cx = cx.clone();
            link.on_mouse(move |ui, _, event| {
                if let Some(anchor) = links::context_anchor(event) {
                    let dialog = cx
                        .modals
                        .popover(ui, anchor, "AniList", Vec2::new(252.0, 242.0));
                    dialog
                        .body
                        .add(ui, |ui| links::anilist_actions(ui, &cx, &url));
                }
            })
            .build(ui);
        } else {
            link.build(ui);
        }
    }
}

const CHIP_HEIGHT: f32 = 32.0;

struct InlineItem {
    node: NodeId,
    width: Cell<f32>,
    text_height: Option<f32>,
}

struct Inline {
    root: NodeId,
    items: Vec<InlineItem>,
    height: f32,
    gap_x: f32,
    gap_y: f32,
    layout_width: Cell<f32>,
}

impl Inline {
    fn new(
        ui: &mut Ui,
        height: f32,
        gap_x: f32,
        gap_y: f32,
        build: impl FnOnce(&mut Ui, &mut Vec<InlineItem>),
    ) -> Self {
        let root = ui.frame(Frame::new(Size::Fill, Size::Auto, CLEAR));
        let mut items = Vec::new();
        ui.child_of(root, |ui| build(ui, &mut items));
        Self {
            root,
            items,
            height,
            gap_x,
            gap_y,
            layout_width: Cell::new(f32::INFINITY),
        }
    }

    fn layout(&self, ui: &mut Ui, width: f32) {
        self.layout_width.set(width);
        let (mut x, mut y) = (0.0, 0.0);
        for item in &self.items {
            let item_width = item.width.get();
            if x > 0.0 && x + item_width > width {
                x = 0.0;
                y += self.height + self.gap_y;
            }
            if let Some(height) = item.text_height {
                if let Some(mut text) = ui.text_mut(item.node) {
                    text.geometry.offset = Vec2::new(x, y + (self.height - height) / 2.0);
                    text.geometry.width = Size::Px(item_width);
                }
            } else if let Some(mut frame) = ui.frame_mut(item.node) {
                frame.geometry.offset = Vec2::new(x, y);
            }
            x += item_width + self.gap_x;
        }
        // Ensure the row reserves space even when it wraps just before a paint.
        if let Some(mut root) = ui.frame_mut(self.root) {
            root.geometry.height = Size::Px(y + self.height);
        }
    }
}

fn text_width(ui: &mut Ui, text: &str, size: f32) -> f32 {
    ui.text_width(text, size, Font::Default)
        .unwrap_or_else(|| text.chars().count() as f32 * size * 0.65)
        .ceil()
        + 2.0
}

fn inline_text(
    ui: &mut Ui,
    value: &str,
    size: f32,
    style: impl FnOnce(yoru::widgets::Text) -> yoru::widgets::Text,
) -> InlineItem {
    let width = text_width(ui, value, size);
    let height = (size * 1.25).ceil() + 2.0;
    let node = style(
        theme::text(value)
            .font_size(size)
            .color(muted())
            .selectable(false),
    )
    .width(Size::Px(width))
    .height(Size::Px(height))
    .build(ui);
    InlineItem {
        node,
        width: Cell::new(width),
        text_height: Some(height),
    }
}

fn badge(
    ui: &mut Ui,
    text: &str,
    foreground: Color,
    background: Color,
    border: Color,
) -> InlineItem {
    let width = text_width(ui, text, 11.0) + 18.0;
    let node = ui.frame(
        Frame::new(Size::Px(width), Size::Px(CHIP_HEIGHT), background)
            .radius(6)
            .border(1.0, border),
    );
    ui.child_of(node, |ui| {
        theme::text(text)
            .font_size(11.0)
            .color(foreground)
            .at(Vec2::new(0.0, 8.0))
            .height(Size::Px(16.0))
            .centered(true)
            .selectable(false)
            .build(ui);
    });
    InlineItem {
        node,
        width: Cell::new(width),
        text_height: None,
    }
}

pub(super) fn status_name(page: &AnimePage) -> &'static str {
    match page.status {
        Some(Status::Ended) => "Finished",
        Some(Status::Airing) if page.media_type == Some(MediaKind::Manga) => "Publishing",
        Some(Status::Airing) => "Airing now",
        Some(Status::Suspended) => "Hiatus",
        Some(Status::Upcoming) => "Upcoming",
        Some(Status::Cancelled) => "Cancelled",
        None => "Unknown status",
    }
}

pub(super) fn metadata(page: &AnimePage) -> Vec<String> {
    let mut facts = vec![
        page.format
            .map_or_else(|| kind_name(page), format_name)
            .to_owned(),
    ];
    let mut count = |total: Option<i32>, unit: &str| {
        if let Some(total) = total.filter(|total| *total > 0) {
            facts.push(format!("·  {total} {unit}"));
        }
    };
    if page.media_type == Some(MediaKind::Manga) {
        count(page.chapters, "chapters");
        count(page.volumes, "volumes");
    } else {
        let season = page.season.map(|season| match season {
            Season::Winter => "Winter",
            Season::Spring => "Spring",
            Season::Summer => "Summer",
            Season::Fall => "Fall",
        });
        match (season, page.season_year) {
            (Some(season), Some(year)) => facts.push(format!("·  {season} {year}")),
            (Some(season), None) => facts.push(format!("·  {season}")),
            (None, Some(year)) => facts.push(format!("·  {year}")),
            (None, None) => (),
        }
        for (total, unit) in [
            (page.episodes, "episodes"),
            (page.duration_minutes, "min/ep"),
        ] {
            if let Some(total) = total.filter(|total| *total > 0) {
                facts.push(format!("·  {total} {unit}"));
            }
        }
    }
    facts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hero_places_cover_over_banner_and_reserves_room_for_facts() {
        let compact = Geometry::new(620.0, true, 476.0);
        assert!(!compact.side_by_side);
        assert_eq!(compact.facts, 620.0);
        assert_eq!(compact.heading_offset(), 0.0);
        assert_eq!(compact.title_size(), 34.0);
        assert_eq!(Geometry::new(460.0, false, 476.0).title_size(), 28.0);
        let desktop = Geometry::new(960.0, true, 476.0);
        assert!(desktop.side_by_side && desktop.inset > 0.0);
        assert!(desktop.cover_top() + desktop.heading_offset() < desktop.banner);
        assert!(desktop.tools.is_none());
        assert!(Geometry::new(1180.0, true, 476.0).tools.is_none());
        let wide = Geometry::new(1400.0, true, 476.0);
        assert!(wide.tools.is_some());
        assert!(wide.facts >= 400.0);
        let without_art = Geometry::new(1088.0, false, 476.0);
        assert_eq!(without_art.cover_top(), 0.0);
        assert_eq!(without_art.inset, 0.0);
    }

    #[test]
    fn manga_facts_show_chapters_and_volumes_instead_of_broadcast_metadata() {
        let page = AnimePage {
            media_type: Some(MediaKind::Manga),
            chapters: Some(80),
            volumes: Some(8),
            episodes: Some(12),
            season_year: Some(2026),
            ..Default::default()
        };
        assert_eq!(metadata(&page), ["Manga", "·  80 chapters", "·  8 volumes"]);
    }
}
