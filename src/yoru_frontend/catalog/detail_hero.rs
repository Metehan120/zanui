use crate::yoru_frontend::theme;
use yoru::{
    NodeId, Ui,
    layout::{Axis, Padding, StackLayout},
    raw_elements::frame::Frame,
    utils::{Color, Corners, Cursor, Font, Size, Vec2},
};
use zanui::backend::cache::{AnimePage, MediaKind, Season, Status};

use super::{
    Context, Route, format_name, heading, image_url, kind_name, link, poster, slot,
    styled_text_block, title, wrapped,
};
use crate::yoru_frontend::{CLEAR, accent, background, muted, rail_width, workspace};

pub(super) const PAGE_PADDING: f32 = 16.0;
const HERO_GAP: f32 = 24.0;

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
    fn new(width: f32, has_banner: bool) -> Self {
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
        let tools = (content >= 900.0).then_some(328.0);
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

    fn body_inset(&self) -> f32 {
        (self.inset * 0.6).round()
    }
}

fn page_width(ui: &Ui) -> f32 {
    (ui.window_size().x() - rail_width(ui.window_size().x()) - 2.0 * PAGE_PADDING).max(1.0)
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, id: u32, page: &AnimePage, synopsis: &str) {
    let banner_url = page.banner.as_ref().and_then(image_url);
    let geometry = Geometry::new(page_width(ui), banner_url.is_some());
    let hero = ui.frame(Frame::new(Size::Fill, Size::Auto, CLEAR));
    let mut banner = None;
    let mut body = None;
    let mut cover = None;
    let mut cover_image = None;
    let mut content = None;
    let mut facts = None;
    let mut tools = None;
    let mut badges = None;
    let mut genres = None;
    let mut library = None;
    ui.child_of(hero, |ui| {
        if let Some(url) = banner_url {
            let image = cx.artwork(ui, url, geometry.width, geometry.banner);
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
                        if let Some(kind) = page.media_type {
                            ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |ui| {
                                let notice = slot(ui);
                                let cx = cx.clone();
                                theme::text("View on AniList ↗")
                                    .font_size(12.0)
                                    .color(accent())
                                    .change_cursor(Cursor::Click)
                                    .selectable(false)
                                    .on_click(move |ui| {
                                        super::detail::open_anilist(ui, &cx, notice, id, kind)
                                    })
                                    .build(ui);
                            });
                        }
                    },
                ));
                content = Some(ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(12.0),
                    |ui| {
                        facts = Some(ui.stack(
                            StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
                            |ui| {
                                let name = title(page, cx.settings.borrow().title_language);
                                styled_text_block(ui, name, 34.0, |text| {
                                    text.bold().selectable(false)
                                });
                                if let Some(alternate) = alternate_title(page, name) {
                                    styled_text_block(ui, alternate, 14.0, |text| {
                                        text.color(muted()).selectable(false)
                                    });
                                }
                                badges = Some(Inline::new(ui, |ui, items| {
                                    items.push(badge(
                                        ui,
                                        status_name(page),
                                        accent(),
                                        theme::alpha(accent(), 35),
                                    ));
                                    if let Some(score) = page.average_score {
                                        items.push(badge(
                                            ui,
                                            &format!("{:.1} / 10", score as f32 / 10.0),
                                            theme::gold(),
                                            theme::alpha(theme::gold(), 35),
                                        ));
                                    }
                                    for text in metadata(page) {
                                        let width = text_width(ui, &text, 14.0);
                                        let node = theme::text(&text)
                                            .width(Size::Px(width))
                                            .height(Size::Px(26.0))
                                            .font_size(14.0)
                                            .color(muted())
                                            .selectable(false)
                                            .build(ui);
                                        items.push(InlineItem {
                                            node,
                                            width,
                                            frame: false,
                                        });
                                    }
                                }));
                                if let Some((airing, time)) =
                                    page.next_airing.as_ref().and_then(|airing| {
                                        chrono::DateTime::from_timestamp(airing.airing_at, 0)
                                            .map(|time| (airing, time))
                                    })
                                {
                                    let time = time
                                        .with_timezone(&chrono::Local)
                                        .format("%a, %b %-d at %H:%M");
                                    styled_text_block(
                                        ui,
                                        &format!("Episode {} · {time}", airing.episode),
                                        14.0,
                                        |text| text.color(accent()),
                                    );
                                }
                                if !page.genres.is_empty() {
                                    genres = Some(Inline::new(ui, |ui, items| {
                                        for genre in &page.genres {
                                            items.push(badge(
                                                ui,
                                                genre,
                                                accent(),
                                                theme::alpha(accent(), 23),
                                            ));
                                        }
                                    }));
                                }
                            },
                        ));
                        tools = Some(ui.stack(
                            StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
                            |ui| {
                                if page.media_type == Some(MediaKind::Manga) {
                                    link(ui, cx, "Read manga", 118.0, Route::Reader(id));
                                }
                                library = Some(slot(ui));
                                link(ui, cx, "My library", 118.0, Route::Library);
                            },
                        ));
                    },
                ));
            }),
        );
    });
    workspace::mount_detail_add(ui, cx, library.unwrap(), page);

    let mut story_text = None;
    let story = ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
        |ui| {
            divider(ui);
            heading(ui, "The story");
            story_text = Some(ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
                |ui| {
                    wrapped(
                        ui,
                        if synopsis.is_empty() {
                            "No synopsis available yet."
                        } else {
                            synopsis
                        },
                    );
                    let mut extra = Vec::new();
                    if let Some(start) = &page.start_date {
                        let dates = match &page.end_date {
                            Some(end) if end != start => format!("{start} – {end}"),
                            _ => start.clone(),
                        };
                        extra.push(dates);
                    }
                    if let Some(source) = &page.source {
                        extra.push(format!("Source: {source}"));
                    }
                    if !page.studios.is_empty() {
                        extra.push(format!("Studios: {}", page.studios.join(", ")));
                    }
                    if !extra.is_empty() {
                        styled_text_block(ui, &extra.join(" · "), 13.0, |text| {
                            text.color(muted())
                        });
                    }
                },
            ));
        },
    );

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
    let layout = move |ui: &mut Ui, g: &Geometry| {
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
            stack.gap = if g.tools.is_some() { HERO_GAP } else { 12.0 };
            stack.padding.top = g.heading_offset();
        }
        set_stack_width(ui, facts, Size::Px(g.facts));
        if let Some(mut stack) = ui.stack_mut(tools) {
            stack.geometry.width = g.tools.map_or(Size::Fill, Size::Px);
            stack.padding.top = if g.tools.is_some() { 10.0 } else { 0.0 };
        }
        if let Some(badges) = &badges {
            badges.layout(ui, g.facts);
        }
        if let Some(genres) = &genres {
            genres.layout(ui, g.facts);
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
            layout(ui, &Geometry::new(width, banner.is_some()));
        }
    });
}

fn set_stack_width(ui: &mut Ui, node: NodeId, width: Size) {
    if let Some(mut stack) = ui.stack_mut(node) {
        stack.geometry.width = width;
    }
}

pub(super) fn divider(ui: &mut Ui) {
    ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));
}

fn alternate_title<'a>(page: &'a AnimePage, name: &str) -> Option<&'a str> {
    [
        page.title_english.as_deref(),
        page.title_romaji.as_deref(),
        page.title_native.as_deref(),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .find(|s| !s.is_empty() && *s != name.trim())
}

struct InlineItem {
    node: NodeId,
    width: f32,
    frame: bool,
}

struct Inline {
    root: NodeId,
    items: Vec<InlineItem>,
}

impl Inline {
    fn new(ui: &mut Ui, build: impl FnOnce(&mut Ui, &mut Vec<InlineItem>)) -> Self {
        let root = ui.frame(Frame::new(Size::Fill, Size::Auto, CLEAR));
        let mut items = Vec::new();
        ui.child_of(root, |ui| build(ui, &mut items));
        Self { root, items }
    }

    fn layout(&self, ui: &mut Ui, width: f32) {
        let (mut x, mut y) = (0.0, 0.0);
        for item in &self.items {
            if x > 0.0 && x + item.width > width {
                x = 0.0;
                y += 32.0;
            }
            if item.frame {
                if let Some(mut frame) = ui.frame_mut(item.node) {
                    frame.geometry.offset = Vec2::new(x, y);
                }
            } else if let Some(mut text) = ui.text_mut(item.node) {
                text.geometry.offset = Vec2::new(x, y + 4.0);
            }
            x += item.width + 7.0;
        }
        // Ensure the row reserves space even when it wraps just before a paint.
        if let Some(mut root) = ui.frame_mut(self.root) {
            root.geometry.height = Size::Px(y + 26.0);
        }
    }
}

fn text_width(ui: &mut Ui, text: &str, size: f32) -> f32 {
    ui.text_width(text, size, Font::Default)
        .unwrap_or_else(|| text.chars().count() as f32 * size * 0.65)
        .ceil()
        + 2.0
}

fn badge(ui: &mut Ui, text: &str, foreground: Color, background: Color) -> InlineItem {
    let width = text_width(ui, text, 11.0) + 18.0;
    let node = ui.frame(
        Frame::new(Size::Px(width), Size::Px(26.0), background)
            .radius(6)
            .border(1.0, theme::border()),
    );
    ui.child_of(node, |ui| {
        theme::text(text)
            .font_size(11.0)
            .color(foreground)
            .at(Vec2::new(0.0, 6.0))
            .height(Size::Px(16.0))
            .centered(true)
            .selectable(false)
            .build(ui);
    });
    InlineItem {
        node,
        width,
        frame: true,
    }
}

fn status_name(page: &AnimePage) -> &'static str {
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

fn metadata(page: &AnimePage) -> Vec<String> {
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
        let compact = Geometry::new(620.0, true);
        assert!(!compact.side_by_side);
        assert_eq!(compact.facts, 620.0);
        assert_eq!(compact.heading_offset(), 0.0);
        let desktop = Geometry::new(1088.0, true);
        assert!(desktop.side_by_side && desktop.inset > 0.0);
        assert!(desktop.cover_top() + desktop.heading_offset() < desktop.banner);
        assert!(desktop.tools.is_none());
        let wide = Geometry::new(1400.0, true);
        assert!(wide.tools.is_some());
        assert!(wide.facts >= 400.0);
        let without_art = Geometry::new(1088.0, false);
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
