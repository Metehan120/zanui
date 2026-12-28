use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use yoru::{
    NodeId, Ui,
    input::{ElementState, Key, NamedKey},
    layout::{Align, StackLayout},
    raw_elements::frame::Frame,
    utils::{Color, Cursor, Icon, Size, Vec2, Wrap},
    widgets::{ScrollAreaHandle, TextInputHandle, TextInputStyle},
};
use zanui::backend::{
    anilist,
    cache::MediaKind,
    library::{Entry, Library, LibraryStore, ListStatus},
    settings::TitleLanguage,
};

use crate::title_matching::{TypoQuery, literal_rank, title_aliases, typo_distance};

use super::{
    CLEAR, Context, PAGES, Route, catalog, chrome,
    i18n::tr,
    jumps::{self, Jump},
    theme,
    topbar::suggest::{Draft, Lookup, Source},
};

const ROW_HEIGHT: f32 = 36.0;
const ROW_GAP: f32 = 4.0;
const GROUP_HEIGHT: f32 = 20.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Destination {
    Page(Route),
    Section(Jump),
    Recent(u32),
    Title(u32),
    Suggestion(MediaKind, Source),
    /// The first title AniList finds, without going through the search page.
    Top(MediaKind),
    Search(MediaKind),
}

impl Destination {
    fn group(self) -> &'static str {
        tr(match self {
            Self::Suggestion(_, source) => return source.heading(),
            Self::Page(_) | Self::Section(_) => "navigate",
            Self::Recent(_) => "quick_switcher_recently_viewed",
            Self::Title(_) => "your_library",
            Self::Top(_) | Self::Search(_) => "search_anilist",
        })
    }

    fn icon(self) -> Route {
        match self {
            Self::Page(route) => route,
            Self::Section(jump) => jump.icon(),
            Self::Recent(_) | Self::Title(_) => Route::Library,
            Self::Top(_) | Self::Search(_) | Self::Suggestion(..) => Route::Search,
        }
    }
}

type Choice = (String, Destination);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Scope {
    preferred: MediaKind,
    language: TitleLanguage,
    adult_enabled: bool,
    search_allows_adult: bool,
}

impl Scope {
    fn read(cx: &Context) -> Self {
        let (preferred, search_allows_adult) = catalog::browser::title_scope(cx);
        let settings = cx.settings.borrow();
        Self {
            preferred,
            language: settings.title_language,
            adult_enabled: settings.enable_hentai,
            search_allows_adult,
        }
    }

    fn media(self) -> [MediaKind; 2] {
        use MediaKind::{Anime, Manga};
        [
            self.preferred,
            if self.preferred == Anime {
                Manga
            } else {
                Anime
            },
        ]
    }

    fn drafts(self, query: &str) -> [Draft; 2] {
        self.media().map(|kind| Draft {
            query: query.to_owned(),
            kind,
            language: self.language,
            // Switching search media resets the topbar's adult-only filters.
            allow_adult: kind == self.preferred && self.search_allows_adult,
        })
    }
}

struct Model {
    scope: Scope,
    library: Library,
    library_loaded: bool,
    query: String,
    typed: bool,
    lookups: [Lookup; 2],
    has_local_matches: bool,
    suggestions: Vec<Choice>,
    choices: Vec<Choice>,
    selected: usize,
    /// Whether the selection was moved since the last edit. Until then it stays on the first row.
    moved: bool,
    /// Which top result for the query is on its way, to open it.
    opening: Option<MediaKind>,
}

type SuggestionRows<'a> = Option<(Source, &'a [String])>;

impl Model {
    fn new(scope: Scope) -> Self {
        Self {
            scope,
            library: Library::default(),
            library_loaded: false,
            query: String::new(),
            typed: false,
            lookups: Default::default(),
            has_local_matches: false,
            suggestions: Vec::new(),
            choices: Vec::new(),
            selected: 0,
            moved: false,
            opening: None,
        }
    }

    fn set_query(&mut self, text: &str, typed: bool) -> bool {
        let query = text.trim();
        if self.query == query && self.typed == typed {
            return false;
        }
        if self.query != query {
            self.query = query.to_owned();
            self.lookups.iter_mut().for_each(Lookup::clear);
            self.moved = false;
            self.opening = None;
        }
        self.typed = typed;
        true
    }

    fn local_status(&self, drafts: &[Draft; 2]) -> [Option<bool>; 2] {
        std::array::from_fn(|i| {
            let lookup = &self.lookups[i];
            lookup
                .matches(&drafts[i])
                .then(|| lookup.local_exact())
                .flatten()
        })
    }

    fn matching_rows(&self, drafts: &[Draft; 2]) -> [SuggestionRows<'_>; 2] {
        std::array::from_fn(|i| {
            let lookup = &self.lookups[i];
            lookup.matches(&drafts[i]).then(|| lookup.rows()).flatten()
        })
    }

    fn online_allowed(&self, drafts: &[Draft; 2]) -> bool {
        self.library_loaded
            && fallback_allowed(
                self.typed,
                self.has_local_matches,
                self.local_status(drafts),
                self.matching_rows(drafts),
            )
    }

    fn title_suggestions(&self) -> Vec<Choice> {
        if self.query.is_empty() {
            return Vec::new();
        }
        let drafts = self.scope.drafts(&self.query);
        let local = self.local_status(&drafts);
        let rows = self.matching_rows(&drafts);
        let allow_online = self.library_loaded
            && fallback_allowed(self.typed, self.has_local_matches, local, rows);
        let exact = self.scope.media().into_iter().enumerate();
        exact
            .filter_map(|(i, kind)| {
                let lookup = &self.lookups[i];
                let (source, title) = lookup
                    .matches(&drafts[i])
                    .then(|| lookup.exact_title())
                    .flatten()?;
                (source != Source::Online || (i == 0 && allow_online))
                    .then(|| (title.to_owned(), Destination::Suggestion(kind, source)))
            })
            .chain(collect_suggestions(
                self.scope.media(),
                rows,
                self.library_loaded && !self.has_local_matches && local.iter().all(Option::is_some),
                allow_online,
            ))
            .take(5)
            .collect()
    }

    /// The media behind a suggestion.
    fn suggested(&self, (title, destination): &Choice) -> Option<u32> {
        let Destination::Suggestion(kind, _) = destination else {
            return None;
        };
        let index = self.scope.media().iter().position(|media| media == kind)?;
        self.lookups[index].id_of(title)
    }

    /// Suggestions that are not already listed from the library.
    fn new_suggestions(&self, listed: &[Choice]) -> Vec<Choice> {
        let known = |id| {
            listed
                .iter()
                .any(|(_, row)| matches!(row, Destination::Title(old) if *old == id))
        };
        self.suggestions
            .iter()
            .filter(|&choice| !self.suggested(choice).is_some_and(known))
            .cloned()
            .collect()
    }
}

fn fallback_allowed(
    typed: bool,
    has_local_matches: bool,
    local: [Option<bool>; 2],
    rows: [SuggestionRows<'_>; 2],
) -> bool {
    // Both cache lookups must finish; an exact preferred-media match needs no fallback.
    typed
        && !has_local_matches
        && matches!(local, [Some(false), Some(_)])
        && rows
            .into_iter()
            .flatten()
            .all(|(source, _)| source == Source::Online)
}

fn collect_suggestions(
    media: [MediaKind; 2],
    rows: [SuggestionRows<'_>; 2],
    allow_correction: bool,
    allow_online: bool,
) -> Vec<Choice> {
    let wanted = if rows
        .into_iter()
        .flatten()
        .any(|(source, _)| source == Source::Cached)
    {
        Source::Cached
    } else if allow_correction
        && rows
            .into_iter()
            .flatten()
            .any(|(source, _)| source == Source::Correction)
    {
        Source::Correction
    } else if allow_online {
        Source::Online
    } else {
        return Vec::new();
    };
    rows.into_iter()
        .zip(media)
        .enumerate()
        .filter_map(|(i, (row, kind))| {
            let (source, titles) = row?;
            (source == wanted && (source != Source::Online || i == 0)).then_some((kind, titles))
        })
        .flat_map(|(kind, titles)| {
            titles
                .iter()
                .map(move |title| (title.clone(), Destination::Suggestion(kind, wanted)))
        })
        .take(5)
        .collect()
}

fn completion((title, destination): &Choice) -> Option<&str> {
    matches!(
        destination,
        Destination::Title(_) | Destination::Suggestion(..)
    )
    .then_some(title)
}

fn search_query<'a>((title, destination): &'a Choice, input: &'a str) -> &'a str {
    if matches!(destination, Destination::Suggestion(..)) {
        title
    } else {
        input
    }
}

fn selection_after_refresh(old: Option<&Choice>, rows: &[Choice], reset: bool) -> usize {
    if reset {
        return 0;
    }
    old.and_then(|old| rows.iter().position(|row| row == old))
        .unwrap_or(0)
}

fn media_label(media: MediaKind) -> &'static str {
    tr(match media {
        MediaKind::Anime => "anime",
        MediaKind::Manga => "manga",
    })
}

/// Opens the best match by name. Left out where the suggestions already start with it.
fn top_result(query: &str, kind: MediaKind, suggestions: &[Choice]) -> Option<Choice> {
    let shown = suggestions.iter().any(|(title, destination)| {
        matches!(destination, Destination::Suggestion(media, source)
            if *media == kind
                && (*source == Source::Online || title.to_lowercase() == query.to_lowercase()))
    });
    // What AniList is asked for.
    let searchable = (3..=80).contains(&query.chars().take(81).count());
    (searchable && !shown).then(|| {
        (
            fill_search(tr("quick_switcher_top_result"), query, kind),
            Destination::Top(kind),
        )
    })
}

fn fill_search(text: &str, query: &str, kind: MediaKind) -> String {
    let media = tr(match kind {
        MediaKind::Anime => "media_anime",
        MediaKind::Manga => "media_manga",
    });
    text.replacen("{}", media, 1).replace("{input}", query)
}

fn raw_searches(query: &str, media: [MediaKind; 2]) -> [Choice; 2] {
    media.map(|kind| {
        (
            fill_search(tr("search_for_input"), query, kind),
            Destination::Search(kind),
        )
    })
}

pub(super) fn open(ui: &mut Ui, cx: &Context) {
    let (dialog, input) = cx.modals.command_palette(ui, tr("quick_switcher"));
    let model = Rc::new(RefCell::new(Model::new(Scope::read(cx))));
    let mut controls = None;
    let keyboard = Rc::new(RefCell::new(None::<(Screen, TextInputHandle)>));
    let keys = keyboard.clone();
    ui.child_of(input, |ui| {
        let search = theme::input(dialog.field_width)
            .placeholder(tr("jump_to_a_page_or_search_titles"))
            .style(TextInputStyle {
                height: 44.0,
                ..theme::input_style()
            })
            .on_key(move |ui, _, key| {
                if key.state == ElementState::Pressed
                    && let Some((screen, field)) = keys.borrow().as_ref()
                {
                    match key.logical_key {
                        Key::Named(NamedKey::ArrowUp) => screen.step(ui, -1),
                        Key::Named(NamedKey::ArrowDown) => screen.step(ui, 1),
                        Key::Named(NamedKey::Tab)
                            if !key.repeat && !ui.shortcut() && !ui.word_jump() && !ui.shift() =>
                        {
                            screen.complete(ui, field);
                        }
                        _ => (),
                    }
                }
            })
            .build(ui);
        controls = Some(search);
    });
    let field = controls.expect("switcher controls mounted");
    ui.child_of(dialog.footer, |ui| {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .gap(8.0)
                .align(Align::Center),
            |ui| {
                let shortcut = if cfg!(target_os = "macos") {
                    "⌘Enter"
                } else {
                    "Ctrl+Enter"
                };
                for (key, caption) in [
                    ("↑ ↓", tr("select")),
                    ("Enter", tr("open")),
                    ("Tab", tr("fill")),
                    (shortcut, tr("search")),
                ] {
                    let width = ui
                        .text_width(key, 11.0, yoru::utils::Font::Default)
                        .unwrap_or(40.0)
                        + 18.0;
                    let chip = ui.frame(
                        Frame::new(Size::Px(width), Size::Px(28.0), theme::background())
                            .radius(theme::radius(5))
                            .border(theme::border_width(), theme::border()),
                    );
                    ui.child_of(chip, |ui| {
                        theme::text(key)
                            .font_size(11.0)
                            .at(Vec2::new(0.0, 7.0))
                            .centered(true)
                            .selectable(false)
                            .build(ui);
                    });
                    theme::text(caption)
                        .font_size(11.0)
                        .color(theme::muted())
                        .selectable(false)
                        .build(ui);
                }
            },
        );
    });

    let screen = Screen {
        cx: cx.clone(),
        model,
        results: dialog.body,
        rows: Default::default(),
    };
    screen.refresh(ui, true);
    let changed = screen.clone();
    field.set_on_change(move |ui, query| changed.set_query(ui, query, true));
    let submitted = screen.clone();
    field.set_on_submit(move |ui, _| {
        let choice = {
            let model = submitted.model.borrow();
            if ui.shortcut() && !model.query.is_empty() {
                Some((
                    String::new(),
                    Destination::Search(Scope::read(&submitted.cx).preferred),
                ))
            } else {
                model.choices.get(model.selected).cloned()
            }
        };
        if let Some(choice) = choice {
            submitted.activate(ui, &choice);
        }
    });
    *keyboard.borrow_mut() = Some((screen.clone(), field.clone()));
    let root = field.root;
    field.focus(ui);

    let suggest = screen.clone();
    let hook = Rc::new(Cell::new(None));
    let cleanup = hook.clone();
    hook.set(Some(ui.add_on_draw(move |ui| {
        if ui.root_of(root).is_some() {
            suggest.update_suggestions(ui, root);
        } else if let Some(hook) = cleanup.take() {
            ui.remove_on_draw(hook);
        }
    })));

    cx.task(
        ui,
        root,
        async {
            tokio::task::spawn_blocking(|| LibraryStore::open()?.load())
                .await
                .ok()
                .and_then(Result::ok)
        },
        move |ui, library| {
            let mut model = screen.model.borrow_mut();
            model.library = library.unwrap_or_default();
            model.library_loaded = true;
            drop(model);
            screen.refresh(ui, false);
        },
    );
}

#[derive(Clone)]
struct Screen {
    cx: Context,
    model: Rc<RefCell<Model>>,
    results: ScrollAreaHandle,
    rows: Rc<RefCell<Vec<RowView>>>,
}

struct RowView {
    root: NodeId,
    marker: NodeId,
    selected: Rc<std::cell::Cell<bool>>,
    y: f32,
}

impl Screen {
    fn set_query(&self, ui: &mut Ui, text: &str, typed: bool) {
        let mut model = self.model.borrow_mut();
        if !model.set_query(text, typed) {
            return;
        }
        drop(model);
        self.refresh(ui, true);
    }

    fn complete(&self, ui: &mut Ui, field: &TextInputHandle) {
        let title = {
            let model = self.model.borrow();
            let Some(choice) = model.choices.get(model.selected) else {
                return;
            };
            if !self.is_current(&model, choice) {
                return;
            }
            completion(choice)
                .filter(|title| *title != model.query)
                .map(str::to_owned)
        };
        if let Some(title) = title {
            // Yoru's programmatic edit moves the caret to the end without firing on_change.
            field.set_text(ui, &title);
            field.focus(ui);
            self.set_query(ui, &field.text(), false);
        }
    }

    fn update_suggestions(&self, ui: &mut Ui, root: NodeId) {
        if self.model.borrow().scope != Scope::read(&self.cx) {
            self.refresh(ui, false);
        }
        let mut model = self.model.borrow_mut();
        if model.query.is_empty() {
            return;
        }
        let drafts = model.scope.drafts(&model.query);
        let allow_online = model.online_allowed(&drafts) && ui.focused() == Some(root);
        for (index, draft) in drafts.into_iter().enumerate() {
            let state = self.model.clone();
            model.lookups[index].update_with_fallback(
                ui,
                &self.cx,
                root,
                draft,
                index == 0 && allow_online,
                move |outcome| state.borrow_mut().lookups[index].receive(outcome),
            );
        }
        if model.suggestions != model.title_suggestions() {
            drop(model);
            self.refresh(ui, false);
        }
    }

    fn refresh(&self, ui: &mut Ui, reset: bool) {
        let mut model = self.model.borrow_mut();
        let old = model.choices.get(model.selected).cloned();
        model.scope = Scope::read(&self.cx);
        let scope = model.scope;
        let (query, language) = (model.query.to_lowercase(), scope.language);
        let mut rows = Vec::new();
        if query.is_empty() {
            for page in self
                .cx
                .recent
                .borrow()
                .iter()
                .filter(|page| scope.adult_enabled || page.is_adult != Some(true))
            {
                let title = language.select(
                    &page.title,
                    page.title_english.as_deref(),
                    page.title_romaji.as_deref(),
                    page.title_native.as_deref(),
                );
                if let Ok(id) = u32::try_from(page.id) {
                    rows.push((title.to_owned(), Destination::Recent(id)));
                }
            }
        }
        for (route, name) in PAGES {
            let label = chrome::route_label(route);
            if label.to_lowercase().contains(&query) || name.to_lowercase().contains(&query) {
                rows.push((label.to_owned(), Destination::Page(route)));
            }
        }
        if !query.is_empty() {
            let active = |kind| {
                model.library.entries.iter().any(|entry| {
                    entry.media_kind == kind
                        && (1..=i32::MAX as u32).contains(&entry.media_id)
                        && matches!(entry.status, ListStatus::Watching | ListStatus::Repeating)
                })
            };
            rows.extend(
                jumps::matching(
                    &self.cx,
                    &query,
                    active(MediaKind::Anime),
                    active(MediaKind::Manga),
                    !model.library.entries.is_empty(),
                    catalog::has_home_picks(&model.library, &self.cx.settings.borrow()),
                )
                .into_iter()
                .map(|(jump, label)| (label, Destination::Section(jump))),
            );
            rows.extend(titles(
                &model.library,
                language,
                &query,
                scope.adult_enabled,
            ));
        }
        model.has_local_matches = !rows.is_empty();
        model.suggestions = model.title_suggestions();
        rows.extend(model.new_suggestions(&rows));
        if !query.is_empty() {
            rows.extend(raw_searches(&model.query, scope.media()));
            rows.extend(
                scope
                    .media()
                    .into_iter()
                    .filter_map(|kind| top_result(&model.query, kind, &model.suggestions)),
            );
        }
        model.selected = selection_after_refresh(old.as_ref(), &rows, reset || !model.moved);
        model.choices = rows;
        drop(model);
        self.draw(ui);
        if reset {
            self.results.scroll_to(ui, Vec2::ZERO);
        }
    }

    fn draw(&self, ui: &mut Ui) {
        self.results.clear(ui);
        let model = self.model.borrow();
        let mut rows = self.rows.borrow_mut();
        rows.clear();
        let mut last_group = None;
        let mut y = 0.0;
        for (index, choice) in model.choices.iter().enumerate() {
            let (text, destination) = choice;
            let destination = *destination;
            let screen = self.clone();
            let clicked = choice.clone();
            let group = destination.group();
            let label = match destination {
                Destination::Suggestion(kind, _) => {
                    std::borrow::Cow::Owned(format!("{text} · {}", media_label(kind)))
                }
                Destination::Top(kind) if model.opening == Some(kind) => {
                    tr("quick_switcher_finding").into()
                }
                _ => std::borrow::Cow::Borrowed(text.as_str()),
            };
            self.results.add(ui, |ui| {
                if last_group != Some(group) {
                    theme::text(group)
                        .height(Size::Px(GROUP_HEIGHT))
                        .font_size(11.0)
                        .color(theme::muted())
                        .selectable(false)
                        .build(ui);
                    last_group = Some(group);
                    y += GROUP_HEIGHT + ROW_GAP;
                }
                rows.push(build_row(
                    ui,
                    &label,
                    destination,
                    model.selected == index,
                    y,
                    move |ui| screen.activate(ui, &clicked),
                ));
                y += ROW_HEIGHT + ROW_GAP;
            });
        }
    }

    fn step(&self, ui: &mut Ui, delta: isize) {
        let (previous, selected) = {
            let mut model = self.model.borrow_mut();
            if model.choices.is_empty() {
                return;
            }
            let previous = model.selected;
            model.moved = true;
            model.selected =
                (previous as isize + delta).rem_euclid(model.choices.len() as isize) as usize;
            (previous, model.selected)
        };
        let rows = self.rows.borrow();
        rows[previous].select(ui, false);
        let row = &rows[selected];
        row.select(ui, true);
        let scroll = self.results.scroll(ui);
        let height = ui
            .frame_mut(self.results.root)
            .map_or(0.0, |frame| frame.geometry.size.y());
        let y = reveal_row(scroll.y(), height, if selected == 0 { 0.0 } else { row.y });
        if y != scroll.y() {
            self.results.scroll_to(ui, Vec2::new(0.0, y));
        }
    }

    fn is_current(&self, model: &Model, choice: &Choice) -> bool {
        match choice.1 {
            Destination::Suggestion(..) => {
                model.scope == Scope::read(&self.cx) && model.title_suggestions().contains(choice)
            }
            Destination::Title(_) | Destination::Recent(_) => model.scope == Scope::read(&self.cx),
            _ => true,
        }
    }

    fn activate(&self, ui: &mut Ui, choice: &Choice) {
        let model = self.model.borrow();
        if !self.is_current(&model, choice) {
            return;
        }
        let query = search_query(choice, &model.query).to_owned();
        let suggested = model.suggested(choice);
        drop(model);
        if let Destination::Top(kind) = choice.1 {
            self.open_top(ui, query, kind);
            return;
        }
        self.cx.modals.close(ui);
        match choice.1 {
            Destination::Page(route) => self.cx.navigate(ui, route),
            Destination::Section(jump) => jump.activate(ui, &self.cx),
            Destination::Recent(id) | Destination::Title(id) => {
                self.cx.navigate(ui, Route::Detail(id))
            }
            Destination::Search(media)
            | Destination::Top(media)
            | Destination::Suggestion(media, _) => match suggested {
                Some(id) => self.cx.navigate(ui, Route::Detail(id)),
                None => catalog::search_as(ui, &self.cx, &query, media),
            },
        }
    }

    /// Asks AniList for the title and opens it, unless the switcher closes or the query changes
    /// before that. Without a result, the search page says why.
    fn open_top(&self, ui: &mut Ui, query: String, kind: MediaKind) {
        if self.model.borrow_mut().opening.replace(kind) == Some(kind) {
            return;
        }
        self.draw(ui);
        let screen = self.clone();
        let search = query.clone();
        self.cx.task(
            ui,
            self.results.root,
            async move { anilist::title_suggestions(&search, kind).await },
            move |ui, found| {
                {
                    let model = screen.model.borrow();
                    if model.opening != Some(kind) || model.query != query {
                        return;
                    }
                }
                let id = found
                    .ok()
                    .and_then(|titles| u32::try_from(titles.first()?.id).ok());
                screen.cx.modals.close(ui);
                match id {
                    Some(id) => screen.cx.navigate(ui, Route::Detail(id)),
                    None => catalog::search_as(ui, &screen.cx, &query, kind),
                }
            },
        );
    }
}

fn row_fill(selected: bool) -> Color {
    if selected {
        theme::surface().lerp(theme::accent(), 0.14)
    } else {
        CLEAR
    }
}

impl RowView {
    fn select(&self, ui: &mut Ui, selected: bool) {
        self.selected.set(selected);
        if let Some(mut frame) = ui.frame_mut(self.root) {
            let style = frame.borrow_mut_style();
            style.color = row_fill(selected);
            style.border_color = if selected {
                theme::alpha(theme::accent(), 160)
            } else {
                CLEAR
            };
        }
        if let Some(mut marker) = ui.text_mut(self.marker) {
            // Keep the label width stable while the selection moves between rows.
            marker.style.color = if selected { theme::accent() } else { CLEAR };
        }
    }
}

fn build_row(
    ui: &mut Ui,
    text: &str,
    destination: Destination,
    active: bool,
    y: f32,
    mut activate: impl FnMut(&mut Ui) + 'static,
) -> RowView {
    let selected = Rc::new(std::cell::Cell::new(active));
    let mut frame = Frame::new(Size::Fill, Size::Px(ROW_HEIGHT), row_fill(active))
        .radius(theme::radius(7))
        .border(
            1.0,
            if active {
                theme::alpha(theme::accent(), 160)
            } else {
                CLEAR
            },
        );
    frame.cursor = Some(Cursor::Click);
    let enter = selected.clone();
    frame.set_on_hover(move |_, (mut style, _)| {
        style.color = if enter.get() {
            row_fill(true)
        } else {
            theme::control_hover()
        };
    });
    let leave = selected.clone();
    frame.set_on_leave(move |_, (mut style, _)| style.color = row_fill(leave.get()));
    frame.set_on_click(move |ui, _| activate(ui));
    let root = ui.frame(frame);
    let mut marker = root;
    ui.child_of(root, |ui| {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Fill)
                .padding(yoru::layout::Padding::symmetric(10.0, 0.0))
                .gap(9.0)
                .align(Align::Center),
            |ui| {
                theme::icon(chrome::route_icon(destination.icon()), 15.0, theme::muted()).build(ui);
                theme::text(text)
                    .width(Size::Fill)
                    .font_size(13.0)
                    .wrap(Wrap::None)
                    .ellipsis()
                    .selectable(false)
                    .build(ui);
                let color = if active { theme::accent() } else { CLEAR };
                marker = theme::icon(Icon::ChevronRight, 14.0, color).build(ui);
            },
        );
    });
    let row = RowView {
        root,
        marker,
        selected,
        y,
    };
    row.select(ui, active);
    row
}

fn reveal_row(scroll: f32, height: f32, top: f32) -> f32 {
    if top < scroll {
        top
    } else if height >= ROW_HEIGHT && top + ROW_HEIGHT > scroll + height {
        top + ROW_HEIGHT - height
    } else {
        scroll
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use MediaKind::{Anime, Manga};
    use zanui::backend::cache::AnimePage;

    fn scope() -> Scope {
        Scope {
            preferred: Manga,
            language: TitleLanguage::English,
            adult_enabled: true,
            search_allows_adult: true,
        }
    }

    #[test]
    fn searches_follow_preferred_media_and_suggestions_follow_its_adult_filter() {
        let mut scope = scope();
        let [preferred, other] = scope.drafts("Trigun");
        assert_eq!(preferred.kind, Manga);
        assert!(preferred.allow_adult);
        assert_eq!(other.kind, Anime);
        assert!(!other.allow_adult);
        scope.search_allows_adult = false;
        assert!(
            scope
                .drafts("Trigun")
                .iter()
                .all(|draft| !draft.allow_adult)
        );
        let [manga, anime] = raw_searches("Trigun", scope.media());
        assert!(matches!(manga.1, Destination::Search(Manga)));
        assert!(matches!(anime.1, Destination::Search(Anime)));
    }

    #[test]
    fn cached_matches_beat_corrections_and_can_accompany_library_matches() {
        let manga = ["Frieren".into()];
        let anime = ["Frieren: Beyond Journey’s End".into()];
        let mixed = [
            Some((Source::Correction, manga.as_slice())),
            Some((Source::Cached, anime.as_slice())),
        ];
        let cached = collect_suggestions([Manga, Anime], mixed, true, false);
        assert_eq!(cached.len(), 1);
        assert!(matches!(
            cached[0].1,
            Destination::Suggestion(Anime, Source::Cached)
        ));
        assert_eq!(completion(&cached[0]), Some(anime[0].as_str()));
        assert_eq!(
            collect_suggestions([Manga, Anime], mixed, false, false).len(),
            1
        );
        let correction = [mixed[0], None];
        let choices = collect_suggestions([Manga, Anime], correction, true, false);
        assert!(matches!(
            choices[0].1,
            Destination::Suggestion(Manga, Source::Correction)
        ));
        assert_eq!(search_query(&choices[0], "frierne"), "Frieren");
        assert!(collect_suggestions([Manga, Anime], correction, false, false).is_empty());
    }

    #[test]
    fn anilist_is_only_a_typed_preferred_media_fallback_after_local_misses() {
        let settled = [Some(false); 2];
        let titles = ["Trigun".to_owned()];
        let online = Some((Source::Online, titles.as_slice()));
        assert!(fallback_allowed(true, false, settled, [online, None]));
        assert!(!fallback_allowed(
            true,
            false,
            [Some(false), None],
            [None; 2]
        ));
        assert!(!fallback_allowed(
            true,
            false,
            [Some(true), Some(false)],
            [None; 2]
        ));
        assert!(!fallback_allowed(false, false, settled, [online, None]));
        assert!(!fallback_allowed(true, true, settled, [online, None]));
        assert!(!fallback_allowed(
            true,
            false,
            settled,
            [None, Some((Source::Correction, titles.as_slice()))]
        ));
        let choices = collect_suggestions([Manga, Anime], [online; 2], true, true);
        assert_eq!(choices.len(), 1);
        assert!(matches!(
            choices[0].1,
            Destination::Suggestion(Manga, Source::Online)
        ));
    }

    #[test]
    fn completion_fills_the_title_and_is_not_treated_as_typing_or_an_explicit_search() {
        let mut model = Model::new(scope());
        assert!(model.set_query("  trigun stmpede  ", true));
        let suggestion = (
            "Trigun Stampede".to_owned(),
            Destination::Suggestion(Anime, Source::Online),
        );
        let raw = raw_searches(&model.query, scope().media());
        assert_eq!(completion(&raw[0]), None);
        assert_eq!(search_query(&raw[0], &model.query), "trigun stmpede");
        assert!(model.set_query(completion(&suggestion).unwrap(), false));
        assert_eq!(model.query, "Trigun Stampede");
        assert!(!model.typed);
        assert!(model.title_suggestions().is_empty());
    }

    #[test]
    fn the_top_result_is_offered_until_a_suggestion_already_names_it() {
        let suggestion =
            |title: &str, kind, source| [(title.to_owned(), Destination::Suggestion(kind, source))];
        let offered = |query, rows: &[Choice]| top_result(query, Anime, rows).is_some();
        assert!(offered("trigun", &[]));
        assert!(!offered("tr", &[]));
        // A manga of the same name does not stand in for the anime, or the other way around.
        let anime = suggestion("Trigun", Anime, Source::Online);
        assert!(top_result("trigun", Manga, &anime).is_some());
        assert!(offered(
            "trigun",
            &suggestion("Trigun Stampede", Anime, Source::Cached)
        ));
        assert!(offered(
            "trigun",
            &suggestion("Trigun", Manga, Source::Cached)
        ));
        assert!(!offered(
            "trigun",
            &suggestion("Trigun", Anime, Source::Cached)
        ));
        assert!(!offered(
            "trigun",
            &suggestion("Trigun Stampede", Anime, Source::Online)
        ));
    }

    #[test]
    fn background_updates_keep_the_selected_action_not_just_its_media() {
        let first = (
            "Trigun".to_owned(),
            Destination::Suggestion(Manga, Source::Cached),
        );
        let second = (
            "Trigun Maximum".to_owned(),
            Destination::Suggestion(Manga, Source::Cached),
        );
        let rows = [first, second.clone()];
        assert_eq!(selection_after_refresh(Some(&second), &rows, false), 1);
        assert_eq!(selection_after_refresh(Some(&second), &rows, true), 0);
    }

    #[test]
    fn library_titles_keep_fuzzy_aliases_and_hide_known_adult_entries() {
        let mut entry = Entry::from_page(&AnimePage {
            id: 1,
            title: "Sousou no Frieren".into(),
            title_english: Some("Beyond Journey’s End".into()),
            ..Default::default()
        });
        let mut adult = entry.clone();
        adult.media_id = 2;
        adult.genres = vec!["Hentai".into()];
        entry.media_kind = Manga;
        let library = Library {
            entries: vec![entry, adult],
            ..Default::default()
        };
        let matches: Vec<_> =
            titles(&library, TitleLanguage::English, "sousou no frierne", false).collect();
        assert_eq!(matches.len(), 1);
        assert!(matches!(matches[0].1, Destination::Title(1)));
        assert_eq!(completion(&matches[0]), Some("Beyond Journey’s End"));
        assert_eq!(
            titles(&library, TitleLanguage::English, "sousou no frierne", true).count(),
            2
        );
    }

    #[test]
    fn keyboard_selection_scrolls_only_enough_to_reveal_the_row() {
        assert_eq!(reveal_row(64.0, 180.0, 50.0), 50.0);
        assert_eq!(reveal_row(64.0, 180.0, 120.0), 64.0);
        assert_eq!(reveal_row(64.0, 180.0, 240.0), 96.0);
        assert_eq!(reveal_row(0.0, 0.0, 240.0), 0.0);
    }
}

fn entry_title(entry: &Entry, language: TitleLanguage) -> &str {
    language.select(
        &entry.title,
        entry.title_english.as_deref(),
        entry.title_romaji.as_deref(),
        entry.title_native.as_deref(),
    )
}

fn titles(
    library: &Library,
    language: TitleLanguage,
    query: &str,
    allow_adult: bool,
) -> impl Iterator<Item = Choice> {
    let typo = TypoQuery::new(query);
    let mut rows: Vec<_> = library
        .entries
        .iter()
        .filter_map(|entry| {
            if entry.media_id == 0
                || (!allow_adult && entry.genres.iter().any(|genre| genre == "Hentai"))
            {
                return None;
            }
            let title = entry_title(entry, language);
            let key = title.to_lowercase();
            let aliases = title_aliases(
                title,
                std::iter::once(entry.title.as_str())
                    .chain(entry.title_english.as_deref())
                    .chain(entry.title_romaji.as_deref())
                    .chain(entry.title_native.as_deref()),
            );
            let rank = literal_rank(query, &key, &aliases).or_else(|| {
                typo_distance(typo.as_ref()?, &key, &aliases).map(|distance| 3 + distance)
            })?;
            Some((rank, key, title.to_owned(), entry.media_id))
        })
        .collect();
    rows.sort_unstable();
    rows.into_iter()
        .take(12)
        .map(|(_, _, title, id)| (title, Destination::Title(id)))
}
