use crate::yoru_frontend::cancel;
use crate::yoru_frontend::i18n::tr;
use crate::yoru_frontend::theme;
use std::{future::Future, time::Duration};

use yoru::{
    NodeId, Ui, layout::StackLayout, raw_elements::frame::Frame, utils::Size, widgets::Text,
};
use zanui::backend::{
    anilist::{ANILIST_CLIENT, RelationKind},
    cache::{
        AnimePage, Format, MediaKind, SearchPage,
        storage::{CACHE_TTL, SEARCH_CACHE_TTL, now},
    },
    settings::TitleLanguage,
};

use super::{
    Context, Route, action, label,
    parts::{self, Parts, Update},
    row,
};

pub(super) mod browser;
mod cards;
pub(super) use cards::{
    grid as poster_grid, grid_placeholders as poster_placeholders, in_grid as posters,
    refresh_library_marks, set_poster_size,
};
mod detail;
mod detail_hero;
mod feed;
mod hidden_genres;
pub(super) use hidden_genres::choose as choose_hidden_genres;
mod home;
pub(super) mod home_layout;
mod home_library;
mod home_picks;
pub(super) mod up_next;

pub(super) use detail::links::{open as open_link, open_reporting as open_link_reporting};
pub(super) use detail_hero::portrait;
pub(super) use home::HomeState;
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
    let route = cx.navigation.borrow().current();
    browser::search(ui, cx, query, Some(browser::search_media(cx, route)));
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

// Clearing children alone leaves the slot in its parent's gap calculation.
fn optional_slot(ui: &mut Ui) -> NodeId {
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto)
            .gap(8.0)
            .visible(false),
        |_| {},
    )
}

fn hide_slot(ui: &mut Ui, id: NodeId) {
    if let Some(mut slot) = ui.stack_mut(id) {
        slot.visible = false;
    }
}

fn show_slot(ui: &mut Ui, id: NodeId, content: impl FnOnce(&mut Ui)) {
    if let Some(mut slot) = ui.stack_mut(id) {
        slot.visible = true;
    }
    replace(ui, id, content);
}

pub(super) fn replace(ui: &mut Ui, id: NodeId, content: impl FnOnce(&mut Ui)) {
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
    wrapping(ui, style(theme::text(text).font_size(font_size)));
}

/// A text as wide as its parent and as high as its wrapped lines; Yoru measures it.
pub(super) fn wrapping(ui: &mut Ui, widget: Text) {
    widget.width(Size::Fill).height(Size::Auto).build(ui);
}

fn title(page: &AnimePage, language: TitleLanguage) -> &str {
    language.select(
        &page.title,
        page.title_english.as_deref(),
        page.title_romaji.as_deref(),
        page.title_native.as_deref(),
    )
}

fn media_id(raw: usize) -> Option<u32> {
    u32::try_from(raw)
        .ok()
        .filter(|id| (1..=i32::MAX as u32).contains(id))
}

fn poster(ui: &mut Ui, cx: &Context, url: Option<&str>, width: f32, height: f32) -> NodeId {
    if let Some(url) = url {
        cx.artwork(ui, url, width, height)
    } else {
        let frame = ui.frame(
            Frame::new(Size::Px(width), Size::Px(height), theme::surface())
                .radius(theme::radius(7)),
        );
        ui.child_of(frame, |ui| {
            theme::text(tr("no_cover"))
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
        Format::Tv => tr("tv_series"),
        Format::TvShort => tr("tv_short"),
        Format::Movie => tr("movie"),
        Format::Special => tr("special"),
        Format::Ova => "OVA",
        Format::Ona => "ONA",
        Format::Music => tr("music"),
        Format::Manga => tr("manga"),
        Format::Novel => tr("novel"),
        Format::OneShot => tr("one_shot"),
    }
}

fn kind_name(page: &AnimePage) -> &'static str {
    match page.media_type {
        Some(MediaKind::Anime) => tr("anime"),
        Some(MediaKind::Manga) => tr("manga"),
        None => tr("media"),
    }
}

fn cache_first<T: Send + 'static>(
    ui: &mut Ui,
    cx: &Context,
    scope: NodeId,
    cached: impl Future<Output = Option<T>> + Send + 'static,
    fetch: impl Future<Output = Result<T, String>> + Send + 'static,
    apply: impl FnMut(&mut Ui, Update<T>) + 'static,
) {
    load_with_preview(ui, cx, scope, cached, fetch, |_| false, apply);
}

/// `cache_first` for a fetch that shows what it has before it is done.
fn cache_then_parts<T, F>(
    ui: &mut Ui,
    cx: &Context,
    scope: NodeId,
    cached: impl Future<Output = Option<T>> + Send + 'static,
    fetch: impl FnOnce(Parts<T>) -> F + 'static,
    mut apply: impl FnMut(&mut Ui, Update<T>) + 'static,
) where
    T: Send + 'static,
    F: Future<Output = Result<T, String>> + Send + 'static,
{
    let context = cx.clone();
    let mut stop = cancel::PAGE.listen();
    cx.task(ui, scope, cached, move |ui, preview| {
        if let Some(preview) = preview {
            apply(ui, Update::Preview(preview));
        }
        let fetch = move |parts| {
            let fetch = fetch(parts);
            async move {
                stop.guard(async {
                    tokio::time::timeout(Duration::from_secs(40), fetch)
                        .await
                        .unwrap_or_else(|_| Err(tr("anilist_took_too_long").into()))
                })
                .await
            }
        };
        parts::load(ui, &context, scope, fetch, apply);
    });
}

fn load_with_preview<T: Send + 'static>(
    ui: &mut Ui,
    cx: &Context,
    scope: NodeId,
    cached: impl Future<Output = Option<T>> + Send + 'static,
    fetch: impl Future<Output = Result<T, String>> + Send + 'static,
    is_final: impl FnOnce(&T) -> bool + 'static,
    mut apply: impl FnMut(&mut Ui, Update<T>) + 'static,
) {
    let context = cx.clone();
    let mut stop = cancel::PAGE.listen();
    cx.task(ui, scope, cached, move |ui, preview| {
        if let Some(preview) = preview {
            if is_final(&preview) {
                apply(ui, Update::Finished(Ok(preview)));
                return;
            }
            apply(ui, Update::Preview(preview));
        }
        context.task(
            ui,
            scope,
            async move {
                stop.guard(async {
                    tokio::time::timeout(Duration::from_secs(40), fetch)
                        .await
                        .unwrap_or_else(|_| Err(tr("anilist_took_too_long").into()))
                })
                .await
            },
            move |ui, result| apply(ui, Update::Finished(result)),
        );
    });
}

fn metadata_is_fresh(fetched_at: u64, current: u64, ttl: Duration) -> bool {
    current
        .checked_sub(fetched_at)
        .is_some_and(|age| age < ttl.as_secs())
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
    fn load(
        &self,
        ui: &mut Ui,
        cx: &Context,
        scope: NodeId,
        page: i32,
        force: bool,
        apply: impl FnMut(&mut Ui, Update<SearchPage>) + 'static,
    ) {
        let ttl = match self {
            Self::Media(criteria) if criteria.options(page).search.is_some() => SEARCH_CACHE_TTL,
            _ => CACHE_TTL,
        };
        let hidden = hidden_genres::of(&cx.settings.borrow());
        load_with_preview(
            ui,
            cx,
            scope,
            self.clone().cached(page, hidden.clone()),
            self.clone().fetch(page, force, hidden),
            move |data| !force && metadata_is_fresh(data.fetched_at, now(), ttl),
            apply,
        );
    }

    async fn cached(self, page: i32, hidden: Vec<&'static str>) -> Option<SearchPage> {
        match self {
            Self::Media(criteria) => {
                ANILIST_CLIENT
                    .cached_media(&criteria.options_without(page, &hidden))
                    .await
            }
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

    async fn fetch(
        self,
        page: i32,
        force: bool,
        hidden: Vec<&'static str>,
    ) -> Result<SearchPage, String> {
        match self {
            Self::Media(criteria) if force => {
                ANILIST_CLIENT
                    .refresh_media(&criteria.options_without(page, &hidden))
                    .await
            }
            Self::Media(criteria) => {
                ANILIST_CLIENT
                    .fetch_media(&criteria.options_without(page, &hidden))
                    .await
            }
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

/// The poster of a title seen this session.
pub(super) fn seen_poster(id: u32) -> Option<String> {
    SEEN.with_borrow(|seen| seen.get(&id)?.image.clone())
}

pub(super) fn recall(id: u32) -> Option<AnimePage> {
    SEEN.with_borrow(|seen| seen.get(&id).cloned())
}

#[cfg(test)]
mod metadata_tests {
    use super::*;

    #[test]
    fn listing_cache_respects_expiry_and_rejects_future_timestamps() {
        assert!(metadata_is_fresh(1000, 1449, CACHE_TTL));
        assert!(!metadata_is_fresh(1000, 1450, CACHE_TTL));
        assert!(metadata_is_fresh(1000, 1450, SEARCH_CACHE_TTL));
        assert!(!metadata_is_fresh(1001, 1000, CACHE_TTL));
    }
}
