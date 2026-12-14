use std::{cell::RefCell, rc::Rc};

use yoru::{
    NodeId, Ui,
    input::{ElementState, Key, NamedKey},
    layout::{Align, StackLayout},
    raw_elements::frame::Frame,
    utils::{Color, Cursor, Size, Vec2, Wrap},
    widgets::{ScrollAreaHandle, TextInputStyle},
};
use zanui::backend::{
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
    Search(MediaKind),
}

impl Destination {
    fn group(self) -> &'static str {
        tr(match self {
            Self::Page(_) | Self::Section(_) => "navigate",
            Self::Recent(_) => "quick_switcher_recently_viewed",
            Self::Title(_) => "your_library",
            Self::Search(_) => "search_anilist",
        })
    }

    fn icon(self) -> Route {
        match self {
            Self::Page(route) => route,
            Self::Section(jump) => jump.icon(),
            Self::Recent(_) | Self::Title(_) => Route::Library,
            Self::Search(_) => Route::Search,
        }
    }
}

type Choice = (String, Destination);

#[derive(Default)]
struct Model {
    library: Library,
    query: String,
    choices: Vec<Choice>,
    selected: usize,
}

pub(super) fn open(ui: &mut Ui, cx: &Context) {
    let (dialog, input) = cx.modals.command_palette(ui, tr("quick_switcher"));
    let model = Rc::new(RefCell::new(Model::default()));
    let mut controls = None;
    let keyboard = Rc::new(RefCell::new(None::<Screen>));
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
                    && let Some(screen) = keys.borrow().as_ref()
                {
                    match key.logical_key {
                        Key::Named(NamedKey::ArrowUp) => screen.step(ui, -1),
                        Key::Named(NamedKey::ArrowDown) => screen.step(ui, 1),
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
                    (shortcut, tr("search")),
                ] {
                    let width = ui
                        .text_width(key, 11.0, yoru::utils::Font::Default)
                        .unwrap_or(40.0)
                        + 18.0;
                    let chip = ui.frame(
                        Frame::new(Size::Px(width), Size::Px(28.0), theme::background())
                            .radius(5)
                            .border(1.0, theme::border()),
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
    field.set_on_change(move |ui, query| {
        changed.model.borrow_mut().query = query.trim().to_owned();
        changed.refresh(ui, true);
    });
    let submitted = screen.clone();
    field.set_on_submit(move |ui, _| {
        let choice = {
            let model = submitted.model.borrow();
            if ui.shortcut() && !model.query.is_empty() {
                Some(Destination::Search(
                    catalog::browser::title_scope(&submitted.cx).0,
                ))
            } else {
                model
                    .choices
                    .get(model.selected)
                    .map(|(_, destination)| *destination)
            }
        };
        if let Some(destination) = choice {
            submitted.activate(ui, destination);
        }
    });
    *keyboard.borrow_mut() = Some(screen.clone());
    let root = field.root;
    field.focus(ui);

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
            if let Some(library) = library {
                screen.model.borrow_mut().library = library;
                screen.refresh(ui, false);
            }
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
    fn refresh(&self, ui: &mut Ui, reset: bool) {
        let mut model = self.model.borrow_mut();
        let old = model
            .choices
            .get(model.selected)
            .map(|(_, destination)| *destination);
        let settings = self.cx.settings.borrow();
        let (query, language) = (model.query.to_lowercase(), settings.title_language);
        let mut rows = Vec::new();
        if query.is_empty() {
            for page in self
                .cx
                .recent
                .borrow()
                .iter()
                .filter(|page| settings.enable_hentai || page.is_adult != Some(true))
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
                    catalog::has_home_picks(&model.library),
                )
                .into_iter()
                .map(|(jump, label)| (label, Destination::Section(jump))),
            );
            rows.extend(titles(&model.library, language, &query));
            rows.push((
                format!("Search anime for ‘{}’", model.query),
                Destination::Search(MediaKind::Anime),
            ));
            rows.push((
                format!("Search manga for ‘{}’", model.query),
                Destination::Search(MediaKind::Manga),
            ));
        }
        model.selected = if reset {
            0
        } else {
            old.and_then(|old| rows.iter().position(|(_, dest)| *dest == old))
                .unwrap_or(0)
        };
        model.choices = rows;
        drop(settings);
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
        for (index, (text, &destination)) in model
            .choices
            .iter()
            .map(|(text, dest)| (text, dest))
            .enumerate()
        {
            let screen = self.clone();
            let group = destination.group();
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
                    text,
                    destination,
                    model.selected == index,
                    y,
                    move |ui| screen.activate(ui, destination),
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

    fn activate(&self, ui: &mut Ui, destination: Destination) {
        let query = self.model.borrow().query.clone();
        self.cx.modals.close(ui);
        match destination {
            Destination::Page(route) => self.cx.navigate(ui, route),
            Destination::Section(jump) => jump.activate(ui, &self.cx),
            Destination::Recent(id) | Destination::Title(id) => {
                self.cx.navigate(ui, Route::Detail(id))
            }
            Destination::Search(media) => catalog::search_as(ui, &self.cx, &query, media),
        }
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
        .radius(7)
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
                let icon = ui.frame(Frame::new(Size::Px(15.0), Size::Px(15.0), CLEAR));
                chrome::draw_icon(ui, icon, destination.icon(), theme::muted());
                theme::text(text)
                    .width(Size::Fill)
                    .font_size(13.0)
                    .wrap(Wrap::None)
                    .ellipsis()
                    .selectable(false)
                    .build(ui);
                marker = theme::text("›")
                    .width(Size::Px(10.0))
                    .font_size(18.0)
                    .color(if active { theme::accent() } else { CLEAR })
                    .selectable(false)
                    .build(ui);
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

fn titles(library: &Library, language: TitleLanguage, query: &str) -> impl Iterator<Item = Choice> {
    let typo = TypoQuery::new(query);
    let mut rows: Vec<_> = library
        .entries
        .iter()
        .filter_map(|entry| {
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
