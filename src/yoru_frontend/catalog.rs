use crate::yoru_frontend::theme;
use std::{future::Future, time::Duration};

use yoru::{
    NodeId, Ui,
    layout::StackLayout,
    raw_elements::frame::Frame,
    utils::{Color, Font, Size, TextAlign},
    widgets::Text,
};
use zanui::backend::{
    anilist::{ANILIST_CLIENT, RelationKind},
    cache::{AnimePage, Format, ImageType, MediaKind, SearchPage},
    settings::TitleLanguage,
};

use super::{Context, Route, action, heading, label, row};

pub(super) mod browser;
mod cards;
mod detail;
mod detail_hero;
mod feed;
mod home;
mod home_library;
mod home_picks;

pub(super) use home::{HomeState, media_buttons as home_media_buttons};
pub(super) use home_picks::has_home_picks;

pub(super) fn mount(ui: &mut Ui, cx: &Context, parent: NodeId, route: &Route) {
    ui.child_of(parent, |ui| match route {
        Route::Home => home::mount(ui, cx),
        Route::Discover => browser::mount(ui, cx, browser::Mode::Discover),
        Route::Search => browser::mount(ui, cx, browser::Mode::Search),
        Route::Detail(id) => detail::mount(ui, cx, *id),
        _ => (),
    });
}

pub(super) fn search(ui: &mut Ui, cx: &Context, query: &str) {
    let media = (cx.navigation.borrow().current() == Route::Home).then(|| cx.home.borrow().media());
    browser::search(ui, cx, query, media);
}

pub(super) fn search_as(ui: &mut Ui, cx: &Context, query: &str, media: MediaKind) {
    browser::search(ui, cx, query, Some(media));
}

fn slot(ui: &mut Ui) -> NodeId {
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
        |_| {},
    )
}

fn replace(ui: &mut Ui, id: NodeId, content: impl FnOnce(&mut Ui)) {
    if ui.clear_children(id) {
        ui.child_of(id, content);
    }
}

fn link(ui: &mut Ui, cx: &Context, title: &str, width: f32, route: Route) {
    let cx = cx.clone();
    action(ui, title, width, move |ui| cx.navigate(ui, route.clone()));
}

pub(super) fn wrapped(ui: &mut Ui, text: &str) {
    text_block(ui, text, 15.0);
}

fn text_block(ui: &mut Ui, text: &str, font_size: f32) {
    styled_text_block(ui, text, font_size, |text| text);
}

pub(super) fn styled_text_block(
    ui: &mut Ui,
    text: &str,
    font_size: f32,
    style: impl FnOnce(Text) -> Text,
) {
    measured_text_block(
        ui,
        text,
        font_size,
        style(theme::text(text).font_size(font_size)),
    );
}

fn measured_text_block(ui: &mut Ui, text: &str, font_size: f32, widget: Text) {
    // Auto height in this Yoru revision measures children, not text. Size the
    // frame from the shaped lines after Yoru has assigned the available width.
    let line_height = (font_size * 1.25).ceil() + 2.0;
    let root = ui.frame(Frame::new(
        Size::Fill,
        Size::Px(line_height),
        Color::rgba(0, 0, 0, 0),
    ));
    ui.child_of(root, |ui| {
        widget.height(Size::Fill).build(ui);
    });
    let text = text.to_owned();
    let mut last_viewport = None;
    let mut last_width = 0.0;
    ui.on_update(root, move |ui, id| {
        let viewport = ui.window_size().x();
        if last_viewport != Some(viewport) {
            last_viewport = Some(viewport);
            // Update callbacks run before layout. On mount or resize, check
            // again after this frame has computed the new text width.
            ui.after(id, Duration::from_millis(16), |ui, id| ui.repaint(id));
        }
        let Some(width) = ui.frame_mut(id).map(|frame| frame.geometry.size.x()) else {
            return;
        };
        if width <= 1.0 || last_width == width {
            return;
        }
        if let Some(layout) =
            ui.text_layout(&text, font_size, width, TextAlign::Left, Font::Default)
        {
            last_width = width;
            let height = Size::Px((layout.height().ceil() + 2.0).max(line_height));
            if let Some(mut frame) = ui.frame_mut(id)
                && frame.geometry.height != height
            {
                frame.geometry.height = height;
            }
        }
    });
}

fn title(page: &AnimePage, language: TitleLanguage) -> &str {
    language.select(
        &page.title,
        page.title_english.as_deref(),
        page.title_romaji.as_deref(),
        page.title_native.as_deref(),
    )
}

fn image_url(image: &ImageType) -> Option<&str> {
    match image {
        ImageType::ImageUrl(url) | ImageType::CachedImage(url) if !url.is_empty() => Some(url),
        _ => None,
    }
}

fn media_id(raw: usize) -> Option<u32> {
    u32::try_from(raw)
        .ok()
        .filter(|id| (1..=i32::MAX as u32).contains(id))
}

fn poster(ui: &mut Ui, cx: &Context, image: &ImageType, width: f32, height: f32) -> NodeId {
    if let Some(url) = image_url(image) {
        cx.artwork(ui, url, width, height)
    } else {
        let frame =
            ui.frame(Frame::new(Size::Px(width), Size::Px(height), theme::surface()).radius(7));
        ui.child_of(frame, |ui| {
            theme::text("No cover")
                .height(Size::Fill)
                .centered(true)
                .selectable(false)
                .build(ui);
        });
        frame
    }
}

fn format_name(format: Format) -> &'static str {
    match format {
        Format::Tv => "TV series",
        Format::TvShort => "TV short",
        Format::Movie => "Movie",
        Format::Special => "Special",
        Format::Ova => "OVA",
        Format::Ona => "ONA",
        Format::Music => "Music",
        Format::Manga => "Manga",
        Format::Novel => "Novel",
        Format::OneShot => "One-shot",
    }
}

fn kind_name(page: &AnimePage) -> &'static str {
    match page.media_type {
        Some(MediaKind::Anime) => "Anime",
        Some(MediaKind::Manga) => "Manga",
        None => "Media",
    }
}

enum Update<T> {
    Preview(T),
    Finished(Result<T, String>),
}

fn cache_first<T: Send + 'static>(
    ui: &mut Ui,
    cx: &Context,
    scope: NodeId,
    cached: impl Future<Output = Option<T>> + Send + 'static,
    fetch: impl Future<Output = Result<T, String>> + Send + 'static,
    mut apply: impl FnMut(&mut Ui, Update<T>) + 'static,
) {
    let context = cx.clone();
    cx.task(ui, scope, cached, move |ui, preview| {
        if let Some(preview) = preview {
            apply(ui, Update::Preview(preview));
        }
        context.task(
            ui,
            scope,
            async move {
                tokio::time::timeout(Duration::from_secs(40), fetch)
                    .await
                    .unwrap_or_else(|_| Err("AniList took too long to respond.".into()))
            },
            move |ui, result| apply(ui, Update::Finished(result)),
        );
    });
}

#[derive(Clone)]
enum PageTarget {
    Media(browser::Criteria),
    Related {
        id: u32,
        kind: RelationKind,
        include_adult: bool,
    },
    Recommendations {
        id: u32,
        include_adult: bool,
    },
}

impl PageTarget {
    async fn cached(self, page: i32) -> Option<SearchPage> {
        match self {
            Self::Media(criteria) => ANILIST_CLIENT.cached_media(&criteria.options(page)).await,
            Self::Related {
                id,
                kind,
                include_adult,
            } => {
                ANILIST_CLIENT
                    .cached_related_anime(id, kind, include_adult)
                    .await
            }
            Self::Recommendations { id, include_adult } => {
                ANILIST_CLIENT
                    .cached_recommendations(id, page, include_adult)
                    .await
            }
        }
    }

    async fn fetch(self, page: i32, force: bool) -> Result<SearchPage, String> {
        match self {
            Self::Media(criteria) if force => {
                ANILIST_CLIENT.refresh_media(&criteria.options(page)).await
            }
            Self::Media(criteria) => ANILIST_CLIENT.fetch_media(&criteria.options(page)).await,
            Self::Related {
                id,
                kind,
                include_adult,
            } => ANILIST_CLIENT.related_anime(id, kind, include_adult).await,
            Self::Recommendations { id, include_adult } => {
                ANILIST_CLIENT
                    .recommendations(id, page, include_adult)
                    .await
            }
        }
        .map_err(|error| error.to_string())
    }
}

thread_local! {
    /// Titles seen on cards this session, so a detail page can open with what is already known.
    static SEEN: std::cell::RefCell<std::collections::HashMap<u32, AnimePage>> = Default::default();
}

/// Remember what a card already shows; the detail page uses it until the full record arrives.
pub(super) fn remember(page: &AnimePage) {
    let Some(id) = media_id(page.id).filter(|&id| id > 0) else {
        return;
    };
    SEEN.with_borrow_mut(|seen| {
        if seen.len() > 800 {
            seen.clear();
        }
        seen.insert(id, page.clone());
    });
}

pub(super) fn recall(id: u32) -> Option<AnimePage> {
    SEEN.with_borrow(|seen| seen.get(&id).cloned())
}
