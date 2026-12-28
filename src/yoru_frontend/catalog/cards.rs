use crate::yoru_frontend::i18n::tr;
use std::cell::Cell;
use yoru::{
    NodeId, Ui,
    layout::{GridLayout, Justify, StackLayout},
    raw_elements::frame::Frame,
    utils::{Color, Size, Vec2},
};
use zanui::backend::{
    cache::{AnimePage, MediaKind},
    settings::PosterSize,
};

mod hover;
mod library_mark;
mod placeholder;
mod preview;

pub(in crate::yoru_frontend) use library_mark::refresh as refresh_library_marks;
pub(super) use placeholder::mount as placeholders;
pub(super) use preview::install as install_context_menu;

use super::{
    Context, format_name,
    home::{open_on_click, space},
    kind_name, media_id, title,
};
use crate::yoru_frontend::{CLEAR, chrome::page_inset, page, rail_width, theme};

thread_local! {
    static POSTERS: Cell<PosterSize> = const { Cell::new(PosterSize::Medium) };
}

pub(in crate::yoru_frontend) fn set_poster_size(size: PosterSize) {
    POSTERS.set(size);
}

/// The width of a card on a shelf.
pub(super) fn shelf_width() -> f32 {
    match POSTERS.get() {
        PosterSize::Small => 152.0,
        PosterSize::Medium => 188.0,
        PosterSize::Large => 232.0,
    }
}

/// The least width of a card in a grid, which stretches its cards to fill the row.
pub(super) fn min_width() -> f32 {
    match POSTERS.get() {
        PosterSize::Small => 134.0,
        PosterSize::Medium => 162.0,
        PosterSize::Large => 212.0,
    }
}

pub(super) const GAP: f32 = 16.0;
const INSET: f32 = 11.0;
const COVER_RATIO: f32 = 1.42;
const TITLE_HEIGHT: f32 = 38.0;
const METADATA_HEIGHT: f32 = 16.0;
const CARD_CHROME: f32 = 2.0 * INSET + 10.0 + TITLE_HEIGHT + 3.0 + METADATA_HEIGHT + 3.0;
const BADGE_INSET: f32 = 8.0;

pub(super) fn height(width: f32) -> f32 {
    (width - INSET * 2.0) * COVER_RATIO + CARD_CHROME
}

fn available_width(window: f32) -> f32 {
    (window - rail_width(window) - 2.0 * page_inset(window)).max(min_width())
}

pub(super) fn grid_columns(window: f32) -> usize {
    ((available_width(window) + GAP) / (min_width() + GAP))
        .floor()
        .max(1.0) as usize
}

pub(super) fn initial_grid_width(window: f32) -> f32 {
    let available = available_width(window);
    let columns = grid_columns(window) as f32;
    (available - GAP * (columns - 1.0)) / columns
}

/// An empty grid as wide as the page, for `in_grid`.
pub(in crate::yoru_frontend) fn grid(ui: &mut Ui) -> NodeId {
    ui.grid(
        GridLayout::new(Size::Fill, Size::Auto)
            .min_cell(min_width())
            .gap(GAP),
        |_| {},
    )
}

pub(in crate::yoru_frontend) fn in_grid(
    ui: &mut Ui,
    cx: &Context,
    grid: NodeId,
    pages: &[AnimePage],
) {
    let width = initial_grid_width(ui.window_size().x());
    ui.child_of(grid, |ui| {
        for page in pages {
            mount(ui, cx, page, Size::Fill, width);
        }
    });
}

/// A grid with two rows of cards that have no title yet.
pub(in crate::yoru_frontend) fn grid_placeholders(ui: &mut Ui, cx: &Context) {
    let window = ui.window_size().x();
    let grid = grid(ui);
    ui.child_of(grid, |ui| {
        let count = grid_columns(window) * 2;
        placeholders(
            ui,
            cx,
            count,
            Size::Fill,
            initial_grid_width(window),
            |_| true,
        );
    });
}

pub(super) fn mount(
    ui: &mut Ui,
    cx: &Context,
    page: &AnimePage,
    width: Size,
    pixels: f32,
) -> NodeId {
    super::remember(page);
    let cover_width = pixels - INSET * 2.0;
    let card = shell(ui, width, pixels);
    if let Some(id) = media_id(page.id) {
        open_on_click(ui, card, cx, id);
    }
    install_context_menu(ui, cx, card, page);
    let name = title(page, cx.settings.borrow().title_language);
    let mut layout = None;
    ui.child_of(card, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Fill).padding(INSET),
            |ui| {
                let art = cover(ui, cx, page.image.as_deref(), name, cover_width, 7);
                if let Some(mut art) = ui.frame_mut(art) {
                    art.geometry.width = Size::Fill;
                }
                let score = badges(ui, art, page, cover_width);
                space(ui, 10.0);
                theme::text(name)
                    .max_lines(2)
                    .ellipsis()
                    .height(Size::Px(TITLE_HEIGHT))
                    .selectable(false)
                    .build(ui);
                space(ui, 3.0);
                theme::text(&metadata(page))
                    .font_size(11.0)
                    .height(Size::Px(METADATA_HEIGHT))
                    .max_lines(1)
                    .ellipsis()
                    .color(theme::muted())
                    .selectable(false)
                    .build(ui);
                layout = Some((art, score));
            },
        );
    });
    let Some((art, score)) = layout else {
        return card;
    };
    library_mark::install(ui, cx, card, page);
    if media_id(page.id).is_some() {
        hover::install(ui, cx, card, art, page.image.is_some());
    }
    if width == Size::Fill {
        let mut last = pixels;
        ui.on_update(card, move |ui, id| {
            let Some(mut frame) = ui.frame_mut(id) else {
                return;
            };
            let width = frame.geometry.size.x();
            if width <= 2.0 * INSET || (last - width).abs() < 0.5 {
                return;
            }
            last = width;
            frame.geometry.height = Size::Px(height(width));
            drop(frame);
            let cover = width - 2.0 * INSET;
            if let Some(mut art) = ui.frame_mut(art) {
                art.geometry.height = Size::Px(cover * COVER_RATIO);
            }
            if let Some((score, width)) = score
                && let Some(mut score) = ui.frame_mut(score)
            {
                score.geometry.offset = Vec2::new(cover - width - BADGE_INSET, BADGE_INSET);
            }
        });
    }
    card
}

/// The empty panel of a card.
fn shell(ui: &mut Ui, width: Size, pixels: f32) -> NodeId {
    ui.frame(page::card(width, Size::Px(height(pixels))).clip(true))
}

fn cover(
    ui: &mut Ui,
    cx: &Context,
    url: Option<&str>,
    title: &str,
    width: f32,
    radius: u32,
) -> NodeId {
    let radius = theme::radius(radius);
    let height = width * COVER_RATIO;
    let art = cx.artwork(ui, url.unwrap_or_default(), width, height);
    if let Some(mut frame) = ui.frame_mut(art) {
        frame.borrow_mut_style().radius = radius.into();
    }
    ui.child_of(art, |ui| {
        if url.is_none() {
            let initials: String = title
                .split_whitespace()
                .take(2)
                .filter_map(|word| word.chars().next().filter(|c| c.is_alphanumeric()))
                .collect();
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Fill).justify(Justify::Center),
                |ui| {
                    theme::text(&initials)
                        .font_size((width * 0.24).clamp(1.0, 32.0))
                        .color(theme::muted())
                        .centered(true)
                        .selectable(false)
                        .build(ui);
                },
            );
        }
        let mut edge = Frame::new(Size::Fill, Size::Fill, CLEAR)
            .radius(radius)
            .border(theme::border_width(), theme::border());
        edge.geometry.layer = 1;
        ui.frame(edge);
    });
    art
}

pub(super) fn adult_badge(ui: &mut Ui, art: NodeId, page: &AnimePage) {
    if page.is_adult == Some(true) {
        ui.child_of(art, |ui| {
            let ink = Color::rgb(255, 153, 153);
            badge(
                ui,
                "18+",
                BADGE_INSET,
                36.0,
                ink,
                Color::rgba(0, 0, 0, 220),
                theme::alpha(ink, 77),
            );
        });
    }
}

fn badges(ui: &mut Ui, art: NodeId, page: &AnimePage, cover_width: f32) -> Option<(NodeId, f32)> {
    adult_badge(ui, art, page);
    let mut score = None;
    ui.child_of(art, |ui| {
        if let Some(average) = page.average_score {
            let text = format!("{:.1}", average as f32 / 10.0);
            let width = if text.len() > 3 { 42.0 } else { 36.0 };
            let x = cover_width - width - BADGE_INSET;
            score = Some((
                badge(
                    ui,
                    &text,
                    x,
                    width,
                    theme::gold(),
                    theme::surface(),
                    theme::border(),
                ),
                width,
            ));
        }
    });
    score
}

fn metadata(page: &AnimePage) -> String {
    let mut fields = vec![
        page.format
            .map_or_else(|| kind_name(page), format_name)
            .to_owned(),
    ];
    let manga = page.media_type == Some(MediaKind::Manga);
    if !manga && let Some(year) = page.season_year {
        fields.push(year.to_string());
    }
    let mut count = |count: Option<i32>, unit: &str| {
        if let Some(count) = count.filter(|&count| count > 0) {
            fields.push(format!("{count} {unit}"));
        }
    };
    if manga {
        count(page.chapters, tr("card_chapters_short"));
        count(page.volumes, tr("card_volumes_short"));
    } else {
        count(page.episodes, tr("card_episodes_short"));
    }
    fields.join(" · ")
}

fn badge(
    ui: &mut Ui,
    text: &str,
    x: f32,
    width: f32,
    ink: Color,
    fill: Color,
    edge: Color,
) -> NodeId {
    let mut frame = Frame::new(Size::Px(width), Size::Px(24.0), fill)
        .at(Vec2::new(x, BADGE_INSET))
        .radius(theme::radius(5))
        .border(theme::border_width(), edge);
    frame.geometry.layer = 2;
    let node = ui.frame(frame);
    ui.child_of(node, |ui| {
        theme::text(text)
            .font_size(12.0)
            .color(ink)
            .at(Vec2::new(0.0, 4.0))
            .centered(true)
            .selectable(false)
            .build(ui);
    });
    node
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_metadata_uses_media_specific_totals() {
        let mut page = AnimePage {
            media_type: Some(MediaKind::Manga),
            chapters: Some(80),
            volumes: Some(8),
            season_year: Some(2026),
            episodes: Some(12),
            ..Default::default()
        };
        assert_eq!(metadata(&page), "Manga · 80 ch · 8 vol");
        page.media_type = Some(MediaKind::Anime);
        assert_eq!(metadata(&page), "Anime · 2026 · 12 ep");
    }

    #[test]
    fn result_cards_keep_a_consistent_cover_ratio_at_multiple_widths() {
        for &size in PosterSize::ALL {
            set_poster_size(size);
            for window in [960.0, 1099.0, 1100.0, 1280.0, 1920.0] {
                let width = initial_grid_width(window);
                assert!(width >= min_width());
                let ratio = (height(width) - CARD_CHROME) / (width - 2.0 * INSET);
                assert!((ratio - 1.42).abs() < 0.001);
            }
        }
        set_poster_size(PosterSize::Medium);
    }
}
