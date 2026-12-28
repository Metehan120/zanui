use std::cell::Cell;

use crate::yoru_frontend::theme;
use yoru::{
    NodeId, Ui,
    layout::{Align, Axis, Padding, StackLayout},
    raw_elements::frame::Frame,
    utils::{Color, Corners, Cursor, Font, Icon, Size, TextAlign, Vec2},
};
use zanui::backend::cache::{AnimePage, MediaKind, Season, Status};

use super::{
    Context, cards, detail::links, format_name, kind_name, poster, replace, slot,
    styled_text_block, title,
};
use crate::yoru_frontend::{
    CLEAR, accent, background, chrome,
    i18n::{self, tr},
    muted, rail_width,
};

mod artwork;
mod info;
mod placeholder;
pub(super) use placeholder::mount as placeholder;
mod tools;

const HERO_GAP: f32 = 24.0;
pub(super) const PAGE_TOP: f32 = 8.0;

pub(super) fn page_padding(window: f32) -> Padding {
    Padding {
        top: PAGE_TOP,
        bottom: 24.0,
        ..Padding::symmetric(chrome::page_inset(window), 0.0)
    }
}

/// The least width for the title and its facts beside the buttons.
const MIN_FACTS: f32 = 400.0;
/// Without room for one line of buttons beside the title, they wrap in a column this wide.
const TOOLS_COLUMN: f32 = 356.0;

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
        let cover = if width >= 640.0 {
            (width * 0.22).clamp(160.0, 205.0)
        } else {
            width.min(150.0)
        };
        Self::with_cover(width, has_banner, tools_width, cover)
    }

    fn with_cover(width: f32, has_banner: bool, tools_width: f32, cover: f32) -> Self {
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
        let content = if side_by_side {
            width - 2.0 * inset - cover - HERO_GAP
        } else {
            width
        };
        let tools = [tools_width, TOOLS_COLUMN]
            .into_iter()
            .find(|tools| side_by_side && content >= tools + HERO_GAP + MIN_FACTS);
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

pub(super) fn mount(ui: &mut Ui, cx: &Context, id: u32, page: &AnimePage) -> NodeId {
    let banner_url = page.banner.as_deref();
    let geometry = Geometry::new(page_width(ui), banner_url.is_some(), f32::INFINITY);
    let hero = ui.frame(Frame::new(Size::Fill, Size::Auto, CLEAR));
    let mut banner = None;
    let mut body = None;
    let mut cover = None;
    let mut cover_image = None;
    let mut content = None;
    let mut facts = None;
    let mut tools = None;
    let mut heading = None;
    let mut title_row = None;
    let mut subtitle = None;
    let mut badges = None;
    let mut airing = None;
    let mut genres = None;
    ui.child_of(hero, |ui| {
        if let Some(url) = banner_url {
            let image = cx.artwork(ui, url, geometry.width, geometry.banner);
            artwork::Kind::Banner.install(ui, cx, image, page);
            if let Some(mut frame) = ui.frame_mut(image) {
                frame.style.radius = Corners::from(theme::radius(12));
                frame.geometry.clip = true;
            }
            // A child fades the lower half into the page, without altering cached pixels.
            let mut fade = None;
            ui.child_of(image, |ui| {
                let mut overlay = Frame::new(Size::Fill, Size::Px(geometry.banner * 0.52), CLEAR)
                    .at(Vec2::new(0.0, geometry.banner * 0.48))
                    .gradient(background(), 180.0)
                    .corners(0, 0, theme::radius(12), theme::radius(12));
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
                        let image = poster(
                            ui,
                            cx,
                            page.image.as_deref(),
                            geometry.cover,
                            geometry.cover * 1.42,
                        );
                        if let Some(mut frame) = ui.frame_mut(image) {
                            frame.style.radius = Corners::from(theme::radius(10));
                        }
                        cover_image = Some(image);
                        cards::adult_badge(ui, image, page);
                        artwork::Kind::Poster.install(ui, cx, image, page);
                        ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |ui| {
                            external_links(ui, cx, page);
                        });
                    },
                ));
                content = Some(ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(12.0),
                    |ui| {
                        facts = Some(ui.stack(
                            StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
                            |ui| {
                                title_row = Some(ui.stack(
                                    StackLayout::vertical(Size::Fill, Size::Auto).gap(3.0),
                                    |ui| {
                                        heading = Some(slot(ui));
                                        subtitle = info::mount(ui, cx, page);
                                    },
                                ));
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
                                                    i18n::genre_name(genre),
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
    let title_row = title_row.unwrap();
    let inline_with_title = info::inline_with_title(page, &name);
    let mut title_size = None;

    let mut story_text = None;
    let story = ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |ui| {
        divider(ui);
        spacer(ui, 8.0);
        story_text = Some(ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(5.0),
            |ui| {
                section_heading(ui, tr("the_story"));
                super::detail::story::mount(ui, cx, id, &page.description);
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
    let mut last_layout = None;
    let mut layout = move |ui: &mut Ui| {
        let width = page_width(ui);
        // New buttons come without the shared width of a pair, which shows in the row's width.
        if last_layout == Some((width, tools.row_width(ui))) {
            return;
        }
        let tools_width = tools.line_width(ui);
        let has_banner = banner.is_some();
        let rows = [
            subtitle.as_ref(),
            badges.as_ref(),
            airing.as_deref(),
            genres.as_ref(),
        ];
        let initial = Geometry::new(width, has_banner, tools_width);
        let cover_width = if initial.side_by_side {
            grow_cover(
                initial.cover,
                (width * 0.26).clamp(initial.cover, 300.0),
                |cover| {
                    let facts = (width - 2.0 * initial.inset - cover - HERO_GAP).max(1.0);
                    let size = if facts < 480.0 { 28.0 } else { 34.0 };
                    let title_height = ui
                        .text_layout(&name, size, facts, TextAlign::Left, Font::Default)
                        .map_or(size * 1.25, |text| text.height());
                    title_height
                        + rows
                            .iter()
                            .flatten()
                            .map(|row| row.height_at(facts) + 8.0)
                            .sum::<f32>()
                        + 5.0
                },
            )
        } else {
            initial.cover
        };
        let g = Geometry::with_cover(width, has_banner, tools_width, cover_width);
        if title_size != Some(g.title_size()) {
            title_size = Some(g.title_size());
            replace(ui, heading, |ui| {
                styled_text_block(ui, &name, g.title_size(), |text| text.bold());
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
        last_layout = Some((width, tools.row_width(ui)));
        let mut extras_width = g.facts;
        if let Some(subtitle) = &subtitle {
            let title_width = (text_width(ui, &name, g.title_size()) * 1.07).ceil();
            let extras = subtitle.natural_width();
            let beside = inline_with_title && title_width + 14.0 + extras <= g.facts;
            if let Some(mut stack) = ui.stack_mut(title_row) {
                stack.axis = if beside {
                    Axis::Horizontal
                } else {
                    Axis::Vertical
                };
                stack.align = if beside { Align::Center } else { Align::Start };
                stack.gap = if beside { 14.0 } else { 3.0 };
            }
            set_stack_width(
                ui,
                heading,
                if beside {
                    Size::Px(title_width)
                } else {
                    Size::Fill
                },
            );
            if beside {
                extras_width = g.facts - title_width - 14.0;
            }
        }
        if let Some(subtitle) = &subtitle {
            subtitle.layout(ui, extras_width);
        }
        for row in [badges.as_ref(), airing.as_deref(), genres.as_ref()]
            .into_iter()
            .flatten()
        {
            row.layout(ui, g.facts);
        }
        let inset = g.body_inset();
        if let Some(mut stack) = ui.stack_mut(story) {
            stack.padding = Padding {
                top: 4.0,
                ..Padding::symmetric(inset, 0.0)
            };
        }
        set_stack_width(
            ui,
            story_text,
            Size::Px((g.width - 2.0 * inset).min(1220.0)),
        );
    };
    layout(ui);
    ui.on_update(hero, move |ui, _| layout(ui));
    hero
}

fn grow_cover(base: f32, limit: f32, mut metadata_height: impl FnMut(f32) -> f32) -> f32 {
    let mut cover = base;
    for _ in 0..8 {
        let next = (metadata_height(cover) / 1.42).clamp(base, limit);
        if next <= cover + 0.5 {
            break;
        }
        cover = next;
    }
    cover
}

fn set_stack_width(ui: &mut Ui, node: NodeId, width: Size) {
    if let Some(mut stack) = ui.stack_mut(node) {
        stack.geometry.width = width;
    }
}

pub(super) fn section_heading(ui: &mut Ui, text: &str) {
    styled_text_block(ui, text, 23.0, |text| text.selectable(false));
}

pub(super) fn spacer(ui: &mut Ui, height: f32) -> NodeId {
    ui.frame(Frame::new(Size::Fill, Size::Px(height), CLEAR))
}

pub(super) fn body_width(ui: &Ui, has_banner: bool) -> f32 {
    let width = page_width(ui);
    width - 2.0 * Geometry::new(width, has_banner, 0.0).body_inset()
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

/// Lets the portrait of a character be enlarged, copied and saved.
pub(in crate::yoru_frontend) fn portrait(
    ui: &mut Ui,
    cx: &Context,
    node: NodeId,
    url: &str,
    id: u32,
) {
    if url.starts_with("https://") {
        let name = format!("anilist-character-{id}");
        artwork::Kind::Portrait.install_url(ui, cx, node, url, name);
    }
}

pub(super) fn divider(ui: &mut Ui) {
    ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));
}

fn external_links(ui: &mut Ui, cx: &Context, page: &AnimePage) {
    let Some(url) = links::anilist(page) else {
        return;
    };
    let notice = slot(ui);
    let context = cx.clone();
    let target = url.clone();
    let cx = cx.clone();
    let caption = tr("view_on_anilist");
    let width = text_width(ui, caption, 12.0);
    let row = ui.frame(Frame::new(Size::Px(width + 17.0), Size::Px(20.0), CLEAR));
    ui.child_of(row, |ui| {
        theme::icon(Icon::ExternalLink, 12.0, accent())
            .at(Vec2::new(width + 3.0, 3.0))
            .build(ui);
        let node = theme::text(caption)
            .width(Size::Px(width + 17.0))
            .font_size(12.0)
            .color(accent())
            .change_cursor(Cursor::Click)
            .selectable(false)
            .on_mouse(move |ui, node, event| {
                if let Some(anchor) = links::context_anchor(event) {
                    let url = url.clone();
                    cx.modals.choose_at(
                        ui,
                        node,
                        anchor.pos,
                        204.0,
                        [tr("copy_anilist_link")],
                        move |ui, _| links::copy(ui, notice, &url),
                    );
                }
            })
            .build(ui);
        links::on_text_click(ui, node, move |ui, _| {
            links::open(ui, &context, notice, target.clone())
        });
    });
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

    fn natural_width(&self) -> f32 {
        self.items.iter().map(|item| item.width.get()).sum::<f32>()
            + self.gap_x * self.items.len().saturating_sub(1) as f32
    }

    fn height_at(&self, width: f32) -> f32 {
        let (mut x, mut height) = (0.0, self.height);
        for item in &self.items {
            if x > 0.0 && x + item.width.get() > width {
                x = 0.0;
                height += self.height + self.gap_y;
            }
            x += item.width.get() + self.gap_x;
        }
        height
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
            .radius(theme::radius(6))
            .border(theme::border_width(), border),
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
    tr(match (page.media_type, page.status) {
        (Some(MediaKind::Manga), Some(Status::Airing)) => "publishing",
        (Some(MediaKind::Manga), Some(Status::Upcoming)) => "not_yet_published",
        (_, Some(Status::Ended)) => "finished",
        (_, Some(Status::Airing)) => "airing_now",
        (_, Some(Status::Suspended)) => "on_hiatus",
        (_, Some(Status::Upcoming)) => "not_yet_aired",
        (_, Some(Status::Cancelled)) => "cancelled",
        (_, None) => "unknown",
    })
}

pub(super) fn metadata(page: &AnimePage) -> Vec<String> {
    let mut facts = vec![
        page.format
            .map_or_else(|| kind_name(page), format_name)
            .to_owned(),
    ];
    let mut count = |total: Option<i32>, key: &'static str| {
        if let Some(total) = total.filter(|total| *total > 0) {
            facts.push(tr(key).replace("{total}", &total.to_string()));
        }
    };
    if page.media_type == Some(MediaKind::Manga) {
        count(page.chapters, "metadata_chapters");
        count(page.volumes, "metadata_volumes");
    } else {
        let season = page.season.map(|season| match season {
            Season::Winter => tr("winter"),
            Season::Spring => tr("spring"),
            Season::Summer => tr("summer"),
            Season::Fall => tr("fall"),
        });
        match (season, page.season_year) {
            (Some(season), Some(year)) => facts.push(
                tr("metadata_season_year")
                    .replace("{season}", season)
                    .replace("{year}", &year.to_string()),
            ),
            (Some(season), None) => facts.push(format!("·  {season}")),
            (None, Some(year)) => facts.push(format!("·  {year}")),
            (None, None) => (),
        }
        if let Some(total) = page.episodes.filter(|total| *total > 0) {
            facts.push(tr("metadata_episodes").replace("{episodes}", &total.to_string()));
        }
        if let Some(total) = page.duration_minutes.filter(|total| *total > 0) {
            facts.push(tr("metadata_minutes_per_episode").replace("{minutes}", &total.to_string()));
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
        assert_eq!(Geometry::new(1144.0, true, 536.0).tools, Some(TOOLS_COLUMN));
        let wide = Geometry::new(1400.0, true, 476.0);
        assert!(wide.tools.is_some());
        assert!(wide.facts >= 400.0);
        let without_art = Geometry::new(1088.0, false, 476.0);
        assert_eq!(without_art.cover_top(), 0.0);
        assert_eq!(without_art.inset, 0.0);
    }

    #[test]
    fn adaptive_cover_is_bounded_and_does_not_shrink_after_wrapping() {
        assert_eq!(grow_cover(205.0, 300.0, |_| 900.0), 300.0);
        assert_eq!(
            grow_cover(205.0, 300.0, |cover| if cover <= 205.0 {
                355.0
            } else {
                60.0
            }),
            250.0
        );
        assert_eq!(grow_cover(205.0, 300.0, |_| 60.0), 205.0);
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
