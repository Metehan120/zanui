//! Native character and studio discovery backed by AniList's shared catalog cache.

use crate::yoru_frontend::theme;
use std::{cell::RefCell, collections::BTreeSet, rc::Rc, time::Duration};

use pulldown_cmark::{Event, Parser, TagEnd};
use yoru::{
    NodeId, Ui,
    layout::{Align, Axis, GridLayout, StackLayout},
    raw_elements::frame::Frame,
    utils::{Cursor, Size, Span, Vec2},
    widgets::{ScrollArea, ScrollAreaHandle, Text},
};
use zanui::backend::{
    cache::{ImageType, MediaKind},
    community::{self, Character, CharacterPage},
    settings::{Settings, SettingsStore},
    studios::{self, StudioAnimeSort, StudioCatalog, StudioPage},
};

use crate::yoru_frontend::controls::Button;

use super::{CLEAR, Context, Route, action, action_button, heading, i18n::tr, label, motion, row};

const APPEARANCES_PER_PAGE: usize = 20;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(70);

#[derive(Clone, Copy)]
enum Kind {
    Characters,
    Studios,
}

impl Kind {
    fn title(self) -> &'static str {
        match self {
            Self::Characters => tr("characters"),
            Self::Studios => tr("studios"),
        }
    }

    fn favorites(self, settings: &Settings) -> &BTreeSet<u32> {
        match self {
            Self::Characters => &settings.favorite_characters,
            Self::Studios => &settings.favorite_studios,
        }
    }

    fn favorites_mut(self, settings: &mut Settings) -> &mut BTreeSet<u32> {
        match self {
            Self::Characters => &mut settings.favorite_characters,
            Self::Studios => &mut settings.favorite_studios,
        }
    }
}

#[derive(Clone)]
struct Listing {
    source: Source,
    page: u32,
}

#[derive(Clone)]
enum Source {
    Search(String),
    Favorites,
}

#[derive(Clone)]
enum Request {
    List(Listing),
    Character(u32),
    Studio { id: u32, page: u32 },
}

enum Data {
    Characters(Listing, CharacterPage),
    Studios(Listing, StudioPage),
    Character(Character),
    Studio(StudioCatalog, u32),
}

impl Request {
    async fn fetch(
        self,
        kind: Kind,
        favorites: Vec<u32>,
        include_adult: bool,
    ) -> Result<Data, String> {
        match self {
            Self::List(list) => match kind {
                Kind::Characters => {
                    let page = match &list.source {
                        Source::Search(query) => community::characters(query, list.page).await?,
                        Source::Favorites if favorites.is_empty() => CharacterPage::default(),
                        Source::Favorites => {
                            community::favorite_characters(&favorites, list.page, false).await?
                        }
                    };
                    Ok(Data::Characters(list, page))
                }
                Kind::Studios => {
                    let page = match &list.source {
                        Source::Search(query) => studios::search_studios(query, list.page).await?,
                        Source::Favorites if favorites.is_empty() => StudioPage::default(),
                        Source::Favorites => {
                            studios::favorite_studios(&favorites, list.page, false).await?
                        }
                    };
                    Ok(Data::Studios(list, page))
                }
            },
            Self::Character(id) => community::character(id).await.map(Data::Character),
            Self::Studio { id, page } => {
                studios::studio_catalog(id, page as i32, include_adult, StudioAnimeSort::Popular)
                    .await
                    .map(|catalog| Data::Studio(catalog, page))
            }
        }
    }
}

#[derive(Clone)]
struct Browser {
    cx: Context,
    kind: Kind,
    scroll: ScrollAreaHandle,
    listing: Rc<RefCell<Listing>>,
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, parent: NodeId, route: &Route) {
    let kind = match route {
        Route::Characters => Kind::Characters,
        Route::Studios => Kind::Studios,
        _ => return,
    };
    ui.child_of(parent, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Fill).gap(10.0),
            |ui| {
                heading(ui, kind.title());

                let toolbar = ui.stack(
                    StackLayout::horizontal(Size::Fill, Size::Auto)
                        .align(Align::Center)
                        .gap(8.0),
                    |_| {},
                );
                let scroll = ScrollArea::new(Size::Fill, Size::Fill)
                    .scroll_bar(true)
                    .padding(8.0)
                    .build(ui, |_| {});
                crate::yoru_frontend::drag_scroll::vertical(scroll.root);
                let listing = Listing {
                    source: Source::Search(String::new()),
                    page: 1,
                };
                let browser = Browser {
                    cx: cx.clipped_to(scroll.root),
                    kind,
                    scroll,
                    listing: Rc::new(RefCell::new(listing.clone())),
                };

                ui.child_of(toolbar, |ui| {
                    let placeholder = match kind {
                        Kind::Characters => tr("search_all_characters"),
                        Kind::Studios => tr("search_studios"),
                    };
                    let submit = browser.clone();
                    let search = theme::input(208.0)
                        .placeholder(placeholder)
                        .on_submit(move |ui, query| submit.search(ui, query))
                        .build(ui);
                    let (page, input) = (browser.clone(), search.clone());
                    action(ui, tr("search"), 78.0, move |ui| {
                        page.search(ui, &input.text())
                    });
                    let (page, input) = (browser.clone(), search.clone());
                    action(ui, "Browse", 80.0, move |ui| {
                        input.set_text(ui, "");
                        page.search(ui, "");
                    });
                    let page = browser.clone();
                    action(ui, tr("favorites"), 96.0, move |ui| {
                        search.set_text(ui, "");
                        page.load(
                            ui,
                            Request::List(Listing {
                                source: Source::Favorites,
                                page: 1,
                            }),
                        );
                    });
                });
                browser.load(ui, Request::List(listing));
            },
        );
    });
}

impl Browser {
    fn screen(&self, ui: &mut Ui, draw: impl FnOnce(&mut Ui)) -> NodeId {
        self.scroll.clear(ui);
        self.scroll.scroll_to(ui, Vec2::ZERO);
        let mut scope = None;
        self.scroll.add(ui, |ui| {
            scope = Some(ui.stack(StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0), draw));
        });
        scope.expect("scroll area builds a screen")
    }

    fn search(&self, ui: &mut Ui, query: &str) {
        self.load(
            ui,
            Request::List(Listing {
                source: Source::Search(query.trim().to_owned()),
                page: 1,
            }),
        );
    }

    fn load(&self, ui: &mut Ui, request: Request) {
        if let Request::List(list) = &request {
            *self.listing.borrow_mut() = list.clone();
        }
        let (favorites, include_adult) = {
            let settings = self.cx.settings.borrow();
            let favorites = if matches!(
                &request,
                Request::List(Listing {
                    source: Source::Favorites,
                    ..
                })
            ) {
                self.kind.favorites(&settings).iter().copied().collect()
            } else {
                Vec::new()
            };
            (favorites, settings.enable_hentai)
        };
        let scope = self.screen(ui, |ui| {
            label(ui, "Loading from AniList…");
            if !matches!(&request, Request::List(_)) {
                self.back(ui);
            }
        });
        let kind = self.kind;
        let pending = request.clone();
        let browser = self.clone();
        self.cx.task(
            ui,
            scope,
            async move {
                tokio::time::timeout(
                    REQUEST_TIMEOUT,
                    pending.fetch(kind, favorites, include_adult),
                )
                .await
                .map_err(|_| tr("the_request_timed_out_after_70_seconds").to_owned())?
            },
            move |ui, result| {
                // A new search, page, or detail replaces this request's node.
                if !ui.clear_children(scope) {
                    return;
                }
                ui.child_of(scope, |ui| match result {
                    Ok(Data::Characters(list, page)) => browser.characters(ui, list, page),
                    Ok(Data::Studios(list, page)) => browser.studios(ui, list, page),
                    Ok(Data::Character(character)) => browser.character(ui, Rc::new(character), 1),
                    Ok(Data::Studio(catalog, page)) => browser.studio(ui, catalog, page),
                    Err(error) => {
                        heading(ui, "Could not load from AniList");
                        browser.paragraph(ui, &error);
                        row(ui, |ui| {
                            let retry = browser.clone();
                            let list_page = match &request {
                                Request::List(list) if list.page > 1 => Some(list.clone()),
                                _ => None,
                            };
                            let detail = !matches!(&request, Request::List(_));
                            action(ui, tr("retry"), 82.0, move |ui| {
                                retry.load(ui, request.clone())
                            });
                            if let Some(list) = list_page {
                                browser.list_page(ui, tr("previous_page"), &list, list.page - 1);
                            } else if detail {
                                browser.back(ui);
                            }
                        });
                    }
                });
            },
        );
    }

    fn back(&self, ui: &mut Ui) {
        let browser = self.clone();
        action(ui, tr("back"), 140.0, move |ui| {
            let list = browser.listing.borrow().clone();
            browser.load(ui, Request::List(list));
        });
    }

    fn list_heading(&self, ui: &mut Ui, list: &Listing, empty: bool) {
        let title = match &list.source {
            Source::Search(query) if query.is_empty() => {
                format!("Popular {}", self.kind.title().to_lowercase())
            }
            Source::Search(query) => format!("Results for “{query}”"),
            Source::Favorites => format!("Favorite {}", self.kind.title().to_lowercase()),
        };
        heading(ui, &title);
        if empty {
            label(
                ui,
                match &list.source {
                    Source::Favorites if list.page == 1 => {
                        "No favorites yet. Open an item to add it."
                    }
                    _ => "No results on this page.",
                },
            );
        }
    }

    fn list_page(&self, ui: &mut Ui, title: &str, list: &Listing, page: u32) {
        let browser = self.clone();
        let request = Request::List(Listing {
            source: list.source.clone(),
            page,
        });
        action(ui, title, 134.0, move |ui| {
            browser.load(ui, request.clone())
        });
    }

    fn list_pager(&self, ui: &mut Ui, list: &Listing, next: bool) {
        pager(ui, list.page, next, |ui, title, page| {
            self.list_page(ui, title, list, page)
        });
    }

    fn characters(&self, ui: &mut Ui, list: Listing, page: CharacterPage) {
        self.list_heading(ui, &list, page.items.is_empty());
        self.list_pager(ui, &list, page.has_next_page);
        let can_page = list.page > 1 || page.has_next_page;
        let has_items = !page.items.is_empty();
        cards(ui, 186.0, page.items, |ui, character| {
            let browser = self.clone();
            self.item(
                ui,
                &character.name,
                &character.native_name,
                Some(&character.image),
                Some(character.favourites),
                tr("open"),
                move |ui| browser.load(ui, Request::Character(character.id)),
            );
        });
        if has_items && can_page {
            self.list_pager(ui, &list, page.has_next_page);
        }
    }

    fn studios(&self, ui: &mut Ui, list: Listing, page: StudioPage) {
        self.list_heading(ui, &list, page.items.is_empty());
        self.list_pager(ui, &list, page.has_next_page);
        let can_page = list.page > 1 || page.has_next_page;
        let has_items = !page.items.is_empty();
        cards(ui, 245.0, page.items, |ui, studio| {
            let browser = self.clone();
            self.item(
                ui,
                &studio.name,
                studio_kind(studio.is_animation_studio),
                None,
                Some(studio.favourites),
                tr("open_this_studio"),
                move |ui| {
                    browser.load(
                        ui,
                        Request::Studio {
                            id: studio.id,
                            page: 1,
                        },
                    );
                },
            );
        });
        if has_items && can_page {
            self.list_pager(ui, &list, page.has_next_page);
        }
    }

    fn character(&self, ui: &mut Ui, character: Rc<Character>, page: u32) {
        self.back(ui);
        let mut axis = hero_axis(ui);
        let body = panel(ui, axis, |ui| {
            self.cx.artwork(ui, character.image.trim(), 176.0, 250.0);
            super::column(ui, |ui| {
                detail_name(ui, &character.name);
                if character.native_name != character.name && !character.native_name.is_empty() {
                    label(ui, &character.native_name);
                }
                self.favorite(ui, character.id, character.favourites);
            });
        });
        ui.on_update(body, move |ui, id| {
            let next = hero_axis(ui);
            if axis != next
                && let Some(mut stack) = ui.stack_mut(id)
            {
                stack.axis = next;
                axis = next;
            }
        });
        let facts = ui.frame(surface());
        ui.child_of(facts, |ui| {
            ui.grid(
                GridLayout::new(Size::Fill, Size::Auto)
                    .min_cell(110.0)
                    .padding(14.0)
                    .gap(12.0),
                |ui| {
                    for (key, value) in [
                        (tr("preview_gender"), &character.gender),
                        (tr("preview_age"), &character.age),
                        (tr("preview_blood_type"), &character.blood_type),
                    ] {
                        let value = if value.trim().is_empty() {
                            "—"
                        } else {
                            value
                        };
                        Text::rich([
                            Span::new(format!("{key}: ")).color(theme::muted()),
                            Span::new(value).bold().color(theme::foreground()),
                        ])
                        .font_size(13.0)
                        .build(ui);
                    }
                },
            );
        });
        heading(ui, tr("about"));
        let description = description(&character.description);
        self.paragraph(
            ui,
            if description.is_empty() {
                tr("no_description_available_yet")
            } else {
                &description
            },
        );
        heading(ui, tr("related_titles"));
        if character.media.is_empty() {
            label(ui, tr("no_related_titles_yet"));
            return;
        }
        let start = (page as usize - 1) * APPEARANCES_PER_PAGE;
        let end = (start + APPEARANCES_PER_PAGE).min(character.media.len());
        let next = end < character.media.len();
        let appearances_pager = |ui: &mut Ui| {
            pager(ui, page, next, |ui, title, page| {
                let (browser, character) = (self.clone(), Rc::clone(&character));
                action(ui, title, 134.0, move |ui| {
                    browser.screen(ui, |ui| browser.character(ui, Rc::clone(&character), page));
                });
            });
        };
        appearances_pager(ui);
        let language = self.cx.settings.borrow().title_language;
        cards(ui, 186.0, &character.media[start..end], |ui, entry| {
            let title = language.select(
                &entry.title,
                entry.title_english.as_deref(),
                entry.title_romaji.as_deref(),
                entry.title_native.as_deref(),
            );
            let kind = match entry.media_type {
                Some(MediaKind::Anime) => tr("anime"),
                Some(MediaKind::Manga) => tr("manga"),
                None => "",
            };
            self.title_item(ui, entry.id, title, kind, &entry.image);
        });
        if page > 1 || next {
            appearances_pager(ui);
        }
    }

    fn studio(&self, ui: &mut Ui, catalog: StudioCatalog, page: u32) {
        let studio = catalog.studio;
        self.back(ui);
        panel(ui, Axis::Vertical, |ui| {
            detail_name(ui, &studio.name);
            label(ui, studio_kind(studio.is_animation_studio));
            self.favorite(ui, studio.id, studio.favourites);
        });
        heading(ui, "Anime · Main studio credits");
        if catalog.page.items.is_empty() {
            label(ui, tr("no_matching_titles_on_this_page_there"));
        }
        let next = catalog.page.has_next_page;
        let has_items = !catalog.page.items.is_empty();
        let catalog_pager = |ui: &mut Ui| {
            pager(ui, page, next, |ui, title, page| {
                let (browser, id) = (self.clone(), studio.id);
                action(ui, title, 134.0, move |ui| {
                    browser.load(ui, Request::Studio { id, page })
                });
            });
        };
        catalog_pager(ui);
        let language = self.cx.settings.borrow().title_language;
        cards(ui, 176.0, catalog.page.items, |ui, entry| {
            let title = language.select(
                &entry.title,
                entry.title_english.as_deref(),
                entry.title_romaji.as_deref(),
                entry.title_native.as_deref(),
            );
            let image = match &entry.image {
                ImageType::ImageUrl(url) | ImageType::CachedImage(url) => url,
                _ => "",
            };
            if let Ok(id) = u32::try_from(entry.id) {
                self.title_item(ui, id, title, tr("anime"), image);
            }
        });
        if has_items && (page > 1 || next) {
            catalog_pager(ui);
        }
    }

    fn title_item(&self, ui: &mut Ui, id: u32, title: &str, kind: &str, image: &str) {
        let cx = self.cx.clone();
        self.item(
            ui,
            title,
            kind,
            Some(image),
            None,
            tr("open_title"),
            move |ui| {
                cx.navigate(ui, Route::Detail(id));
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn item(
        &self,
        ui: &mut Ui,
        title: &str,
        subtitle: &str,
        image: Option<&str>,
        count: Option<u32>,
        open_label: &str,
        open: impl Fn(&mut Ui) + 'static,
    ) {
        let glass = self.cx.settings.borrow().glass_home_page;
        let mut shell = surface();
        if glass {
            shell.style.color = theme::alpha(theme::rail(), 85);
            shell.style.border_color = theme::alpha(theme::foreground(), 24);
        }
        let open = Rc::new(open);
        let click = Rc::clone(&open);
        shell.cursor = Some(Cursor::Click);
        let card = ui.frame(shell.clip(true));
        if let Some(mut shell) = ui.frame_mut(card) {
            shell.set_on_click(move |ui, _| {
                let click = click.clone();
                super::drag_scroll::click(ui, card, move |ui| click(ui));
            });
        }
        ui.child_of(card, |ui| {
            // Keep the outline below the button's own hover target.
            let outline = ui.frame(Frame::new(Size::Fill, Size::Fill, CLEAR).radius(12));
            motion::poster_hover(ui, outline, &self.cx.settings);
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto)
                    .padding(if image.is_some() { 12.0 } else { 16.0 })
                    .gap(6.0),
                |ui| {
                    if let Some(image) = image {
                        let poster = self.cx.artwork(ui, image.trim(), 160.0, 216.0);
                        if let Some(mut frame) = ui.frame_mut(poster) {
                            frame.geometry.width = Size::Fill;
                            frame.style.radius = 10_u32.into();
                        }
                    }
                    theme::text(title)
                        .bold()
                        .height(Size::Px(22.0))
                        .max_lines(1)
                        .ellipsis()
                        .selectable(false)
                        .build(ui);
                    let subtitle = if image.is_some() && subtitle == title {
                        ""
                    } else {
                        subtitle
                    };
                    theme::text(subtitle)
                        .font_size(12.0)
                        .color(if image.is_none() {
                            theme::accent()
                        } else {
                            theme::muted()
                        })
                        .max_lines(1)
                        .ellipsis()
                        .selectable(false)
                        .build(ui);
                    if let Some(count) = count {
                        theme::text(&format!("♥ {count} AniList favorites"))
                            .font_size(11.0)
                            .color(theme::gold())
                            .selectable(false)
                            .build(ui);
                    }
                    action_button(open_label, 118.0)
                        .on_click(move |ui| open(ui))
                        .build(ui);
                },
            );
        });
    }

    fn paragraph(&self, ui: &mut Ui, text: &str) {
        super::catalog::wrapped(ui, text);
    }

    fn favorite(&self, ui: &mut Ui, id: u32, count: u32) {
        favorite_count(ui, count);
        let kind = self.kind;
        let saved = kind.favorites(&self.cx.settings.borrow()).contains(&id);
        let button = Button::new(favorite_action(saved), 164.0, 36.0)
            .style(theme::button())
            .build(ui);
        let status = theme::text("").build(ui);
        let browser = self.clone();
        button.set_on_click(ui, move |ui| {
            let saved = !kind.favorites(&browser.cx.settings.borrow()).contains(&id);
            let result = (|| {
                // Update only this ID, keeping settings written by other screens.
                let store = SettingsStore::open()?;
                let mut disk = store.load()?;
                set_favorite(kind.favorites_mut(&mut disk), id, saved);
                store.save(&disk)
            })();
            match result {
                Ok(()) => {
                    set_favorite(
                        kind.favorites_mut(&mut browser.cx.settings.borrow_mut()),
                        id,
                        saved,
                    );
                    let mut listing = browser.listing.borrow_mut();
                    if matches!(&listing.source, Source::Favorites) {
                        listing.page = 1;
                    }
                    button.set_text(ui, favorite_action(saved));

                    Text::set_text(
                        ui,
                        status,
                        if saved {
                            "Saved locally."
                        } else {
                            "Removed from favorites."
                        },
                    );
                }
                Err(error) => {
                    Text::set_text(ui, status, &format!("Could not save favorite: {error}"))
                }
            }
        });
    }
}

fn surface() -> Frame {
    Frame::new(Size::Fill, Size::Auto, theme::surface())
        .radius(12)
        .border(1.0, theme::border())
}

fn cards<T>(
    ui: &mut Ui,
    minimum: f32,
    items: impl IntoIterator<Item = T>,
    mut card: impl FnMut(&mut Ui, T),
) {
    ui.grid(
        GridLayout::new(Size::Fill, Size::Auto)
            .min_cell(minimum)
            .gap(14.0),
        |ui| {
            for item in items {
                card(ui, item);
            }
        },
    );
}

fn hero_axis(ui: &Ui) -> Axis {
    let width = ui.window_size().x();
    if width - super::rail_width(width) >= 550.0 {
        Axis::Horizontal
    } else {
        Axis::Vertical
    }
}

fn detail_name(ui: &mut Ui, title: &str) {
    super::catalog::styled_text_block(ui, title, 26.0, Text::bold);
}

fn panel(ui: &mut Ui, axis: Axis, content: impl FnOnce(&mut Ui)) -> NodeId {
    let frame = ui.frame(surface());
    let mut body = frame;
    ui.child_of(frame, |ui| {
        body = ui.stack(
            StackLayout::new(axis, Size::Fill, Size::Auto)
                .padding(12.0)
                .gap(8.0),
            content,
        );
    });
    body
}

fn favorite_count(ui: &mut Ui, count: u32) {
    theme::text(&format!("♥ {count} AniList favorites"))
        .font_size(12.0)
        .color(theme::gold())
        .build(ui);
}

fn pager(ui: &mut Ui, page: u32, next: bool, mut button: impl FnMut(&mut Ui, &str, u32)) {
    row(ui, |ui| {
        if page > 1 {
            button(ui, tr("previous_page"), page - 1);
        }
        if next && page < i32::MAX as u32 {
            button(ui, tr("next_page"), page + 1);
        }
        label(ui, &format!("Page {page}"));
    });
}

fn studio_kind(animation: bool) -> &'static str {
    if animation {
        tr("animation_studio")
    } else {
        tr("producer")
    }
}

fn set_favorite(ids: &mut BTreeSet<u32>, id: u32, saved: bool) {
    if saved {
        ids.insert(id);
    } else {
        ids.remove(&id);
    }
}

fn favorite_action(saved: bool) -> &'static str {
    if saved {
        tr("remove_local_favorite")
    } else {
        tr("save_local_favorite")
    }
}

fn description(source: &str) -> String {
    // Hide AniList spoilers before parsing markdown, including malformed unclosed spans.
    let mut safe = String::new();
    let mut rest = source;
    let mut depth = 0;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("~!") {
            if depth == 0 {
                safe.push_str("[Spoiler hidden]");
            }
            depth += 1;
            rest = after;
        } else if let Some(after) = rest.strip_prefix("!~").filter(|_| depth > 0) {
            depth -= 1;
            rest = after;
        } else {
            let ch = rest.chars().next().unwrap();
            if depth == 0 {
                safe.push(ch);
            }
            rest = &rest[ch.len_utf8()..];
        }
    }
    let mut plain = String::new();
    for event in Parser::new(&safe) {
        match event {
            Event::Text(text) | Event::Code(text) => plain.push_str(&text),
            Event::SoftBreak | Event::HardBreak => plain.push('\n'),
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item) => {
                plain.push_str("\n\n")
            }
            Event::Html(tag) | Event::InlineHtml(tag)
                if ["<br>", "<br/>", "<br />"]
                    .iter()
                    .any(|br| tag.trim().eq_ignore_ascii_case(br)) =>
            {
                plain.push('\n')
            }
            _ => {}
        }
    }
    plain.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::description;

    #[test]
    fn character_description_is_plain_and_hides_spoilers() {
        assert_eq!(
            description("**名前**<br>~!outer ~!inner!~ secret!~ Visible\n\n~!unfinished"),
            "名前\n[Spoiler hidden] Visible\n\n[Spoiler hidden]"
        );
    }
}
