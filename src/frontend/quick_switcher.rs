use crate::frontend::i18n::tr;

use std::sync::Arc;

use eframe::egui::{self, Key, Modifiers, RichText, Stroke, vec2};
use zanui::backend::{cache::AnimePage, library::Library, settings::TitleLanguage};

use super::{
    ACCENT, BORDER, MUTED, TEXT, View, Zanui,
    collection::{Section, library_title},
    data::{self, BrowseMedia},
    jumps::{Jump, JumpSource},
    navigation,
    theme::SIDEBAR,
    title_match::{
        self, DiskLookup, Suggestions, TypoQuery, literal_rank, other_media, title_aliases,
        typo_distance,
    },
    widgets::{self, Icon, catalog_controls::search_field},
};

const RECENT_LIMIT: usize = 3;

#[derive(Default)]
pub(super) struct RecentlyViewed {
    pages: Vec<Arc<AnimePage>>,
    revision: u64,
}

impl RecentlyViewed {
    pub(super) fn record(&mut self, page: &Arc<AnimePage>) {
        if page.id == 0 {
            return;
        }
        let previous = self.pages.iter().position(|old| old.id == page.id);
        let page = match previous.map(|index| self.pages.remove(index)) {
            // A card or library entry can carry less metadata than the details we already have.
            Some(old)
                if old.fetched_at > page.fetched_at
                    || (old.is_adult == Some(true) && page.is_adult.is_none()) =>
            {
                old
            }
            _ => Arc::clone(page),
        };
        self.pages.insert(0, page);
        self.pages.truncate(RECENT_LIMIT);
        self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn update(&mut self, page: &Arc<AnimePage>) {
        if let Some(old) = self.pages.iter_mut().find(|old| old.id == page.id) {
            *old = Arc::clone(page);
            self.revision = self.revision.wrapping_add(1);
        }
    }

    fn rows(&self, language: TitleLanguage, allow_adult: bool) -> impl Iterator<Item = Match> + '_ {
        self.pages
            .iter()
            .filter(move |page| allow_adult || page.is_adult != Some(true))
            .map(move |page| {
                let title = language.select(
                    &page.title,
                    page.title_english.as_deref(),
                    page.title_romaji.as_deref(),
                    page.title_native.as_deref(),
                );
                let media = page.media_type.map(BrowseMedia::from).unwrap_or_default();
                Match {
                    label: format!("{title} · {}", media.label()),
                    destination: Destination::Recent(page.id),
                    correction: None,
                }
            })
    }

    fn page(&self, id: usize, allow_adult: bool) -> Option<Arc<AnimePage>> {
        self.pages
            .iter()
            .find(|page| page.id == id && (allow_adult || page.is_adult != Some(true)))
            .cloned()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Destination {
    UpNext,
    MyLists,
    Page(View),
    Jump(Jump),
    Title(u32),
    Recent(usize),
    Search(BrowseMedia),
}

impl Destination {
    fn group(self) -> &'static str {
        match self {
            Self::UpNext | Self::MyLists | Self::Page(_) => tr!(navigate),
            Self::Jump(_) => tr!(quick_switcher_jump_to),
            Self::Title(_) => tr!(your_library),
            Self::Recent(_) => tr!(quick_switcher_recently_viewed),
            Self::Search(_) => tr!(search_anilist),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Page(View::Home) => Icon::Home,
            Self::Page(View::Discover | View::Studios) => Icon::Discover,
            Self::Page(View::Characters) => Icon::Characters,
            Self::Page(View::Statistics) => Icon::Statistics,
            Self::Page(View::Account) => Icon::Account,
            Self::Page(View::Settings) => Icon::Settings,
            Self::Page(View::Search) | Self::Search(_) => Icon::Search,
            Self::UpNext | Self::Jump(_) => Icon::Right,
            Self::MyLists
            | Self::Title(_)
            | Self::Recent(_)
            | Self::Page(View::Library | View::ManualLibrary | View::Detail) => Icon::Library,
        }
    }
}

struct Match {
    label: String,
    destination: Destination,
    correction: Option<String>,
}

impl Match {
    fn completion(&self) -> Option<&str> {
        self.correction.as_deref().or_else(|| {
            matches!(self.destination, Destination::Title(_)).then_some(self.label.as_str())
        })
    }

    fn choice(&self) -> (Destination, Option<String>) {
        (self.destination, self.correction.clone())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct MatchSource {
    jumps: JumpSource,
    library_revision: u64,
    library_len: usize,
    language: TitleLanguage,
    media: BrowseMedia,
    allow_adult: bool,
    recent_revision: u64,
    suggestions_token: Option<u64>,
    online_token: Option<u64>,
}

#[derive(Default)]
pub(super) struct Switcher {
    query: String,
    typed_query: bool,
    results: Vec<Match>,
    selected: usize,
    requested_focus: bool,
    source: Option<MatchSource>,
    disk_lookup: DiskLookup,
}

impl Switcher {
    fn replace_results(&mut self, results: Vec<Match>, source: MatchSource, query_changed: bool) {
        // Background updates can shift a row without changing what Enter should do.
        self.selected = if !query_changed
            && self.source.is_some_and(|old| {
                old.suggestions_token != source.suggestions_token
                    || old.online_token != source.online_token
                    || old.recent_revision != source.recent_revision
                    || old.jumps != source.jumps
            })
            && let Some(selected) = self.results.get(self.selected)
        {
            results
                .iter()
                .position(|row| {
                    row.destination == selected.destination && row.correction == selected.correction
                })
                .unwrap_or_default()
        } else {
            0
        };
        self.results = results;
        self.source = Some(source);
    }

    fn draw_query(&mut self, ui: &mut egui::Ui, search_id: egui::Id) -> egui::Response {
        let border = if ui.memory(|memory| memory.has_focus(search_id)) {
            BORDER().lerp_to_gamma(ACCENT(), 0.3)
        } else {
            BORDER()
        };
        egui::Frame::new()
            .fill(SIDEBAR())
            .stroke(Stroke::new(1.0, border))
            .corner_radius(9)
            .inner_margin(egui::Margin::symmetric(11, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), egui::Sense::hover());
                    widgets::icon(ui.painter(), rect, Icon::Search, MUTED());
                    ui.add_sized(
                        [ui.available_width(), 24.0],
                        search_field(&mut self.query, tr!(jump_to_a_page_or_search_titles))
                            .id(search_id)
                            .frame(egui::Frame::NONE)
                            .margin(egui::Margin::ZERO),
                    )
                })
                .inner
            })
            .inner
    }

    fn draw_results(
        &self,
        ui: &mut egui::Ui,
        viewport_bottom: f32,
        scroll_to_selection: bool,
    ) -> Option<(Destination, Option<String>)> {
        // Leave room for the separator, wrapped keycaps, and panel padding.
        let height = (viewport_bottom - ui.next_widget_position().y - 86.0).clamp(32.0, 360.0);
        egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .min_scrolled_height(32.0)
            .max_height(height)
            .show(ui, |ui| {
                let mut group = "";
                let mut clicked = None;
                for (index, item) in self.results.iter().enumerate() {
                    let next_group = item.destination.group();
                    if group != next_group {
                        if index != 0 {
                            ui.add_space(6.0);
                        }
                        ui.label(RichText::new(next_group).size(11.0).strong().color(MUTED()));
                        group = next_group;
                    }
                    let selected = index == self.selected;
                    let row =
                        widgets::picker_row(ui, &item.label, item.destination.icon(), selected);
                    if selected && scroll_to_selection {
                        row.scroll_to_me(None);
                    }
                    if row.clicked() {
                        clicked = Some(item.choice());
                    }
                }
                clicked
            })
            .inner
    }
}

fn matches(
    library: &Library,
    input: &str,
    language: TitleLanguage,
    media: BrowseMedia,
    suggestions: Option<&Suggestions>,
) -> Vec<Match> {
    let input = input.trim();
    let query = input.to_lowercase();
    let mut results: Vec<_> = [
        (tr!(quick_switcher_up_next), Destination::UpNext),
        (tr!(collection_my_lists), Destination::MyLists),
    ]
    .into_iter()
    .chain(
        navigation::PAGE_ORDER
            .into_iter()
            .map(|view| (navigation::label(view), Destination::Page(view))),
    )
    .filter(|(label, destination)| {
        if query.is_empty() || label.to_lowercase().contains(&query) {
            return true;
        }
        if super::i18n::language() == zanui::backend::settings::UiLanguage::English {
            return false;
        }
        let english =
            super::i18n::with_language(zanui::backend::settings::UiLanguage::English, || {
                match destination {
                    Destination::UpNext => "Up Next",
                    Destination::MyLists => "My Lists",
                    Destination::Page(view) => navigation::label(*view),
                    _ => "",
                }
            });
        english.to_lowercase().contains(&query)
    })
    .map(|(label, destination)| Match {
        label: label.into(),
        destination,
        correction: None,
    })
    .collect();

    if query.is_empty() {
        return results;
    }
    let typo = TypoQuery::new(&query);
    let mut titles = Vec::new();
    for entry in &library.entries {
        if entry.media_id == 0 {
            continue;
        }
        let label = library_title(entry, language);
        let key = label.to_lowercase();
        let aliases = title_aliases(
            label,
            [
                Some(entry.title.as_str()),
                entry.title_english.as_deref(),
                entry.title_romaji.as_deref(),
                entry.title_native.as_deref(),
            ]
            .into_iter()
            .flatten(),
        );
        let Some(rank) = literal_rank(&query, &key, &aliases).or_else(|| {
            typo.as_ref()
                .and_then(|typo| typo_distance(typo, &key, &aliases))
                .map(|distance| 3 + distance)
        }) else {
            continue;
        };
        titles.push((rank, key, entry.media_id, label));
    }
    titles.sort_unstable();
    results.extend(titles.into_iter().take(30).map(|(_, _, id, label)| Match {
        label: label.into(),
        destination: Destination::Title(id),
        correction: None,
    }));
    if let Some(suggestions) = suggestions {
        let allow_typos = results.is_empty();
        results.extend(suggestion_rows(suggestions, media, allow_typos));
    }
    results.extend([media, other_media(media)].into_iter().map(|media| Match {
        label: tr!(search_for_input; media.noun(), input = input),
        destination: Destination::Search(media),
        correction: None,
    }));
    results
}

fn suggestion_rows(
    suggestions: &Suggestions,
    preferred: BrowseMedia,
    allow_typos: bool,
) -> impl Iterator<Item = Match> {
    let media = [preferred, other_media(preferred)];
    let literal = suggestions
        .literal
        .iter()
        .zip(media)
        .flat_map(|(titles, media)| {
            titles.iter().map(move |title| Match {
                label: format!("{title} · {}", media.label()),
                destination: Destination::Search(media),
                correction: Some(title.clone()),
            })
        });
    let typos = suggestions
        .typos
        .iter()
        .zip(media)
        .filter_map(move |(title, media)| {
            let title = title.as_ref().filter(|_| allow_typos)?;
            Some(Match {
                label: tr!(did_you_mean_title; media.label(), title = title),
                destination: Destination::Search(media),
                correction: Some(title.clone()),
            })
        });
    literal.chain(typos).take(5)
}

fn online_rows(titles: &[String], media: BrowseMedia) -> impl Iterator<Item = Match> {
    titles.iter().take(5).map(move |title| Match {
        label: format!("{title} · AniList"),
        destination: Destination::Search(media),
        correction: Some(title.clone()),
    })
}

impl Zanui {
    pub(super) fn draw_quick_switcher(&mut self, ctx: &egui::Context) {
        if self.quick_switcher.is_none() {
            return;
        }
        let media = self.topbar_search_media();
        let jumps = self.jump_source();
        let switcher = self.quick_switcher.as_mut().unwrap();
        let id = egui::Id::unique("quick-switcher");
        let search_id = id.with("query");
        let language = data::title_language(ctx);
        let library = &self.workspace.library;
        let recently_viewed = &self.recently_viewed;
        let allow_adult = self.workspace.enable_hentai;
        let clearing_metadata = self.refreshing_cache
            && self.cache_clear_scope != zanui::backend::cache::ClearScope::Images;
        let viewport = ctx.content_rect();
        let width = (viewport.width() - 64.0).clamp(1.0, 520.0);
        let top = (viewport.height() * 0.11).clamp(12.0, 96.0);

        let mut modal = egui::Modal::new(id)
            .area(
                egui::Modal::default_area(id)
                    .anchor(egui::Align2::CENTER_TOP, vec2(0.0, top))
                    // The viewport-sized results below keep the palette in bounds.
                    // Constraining it again uses the previous frame's height.
                    .constrain(false),
            )
            .frame(widgets::panel().corner_radius(16).inner_margin(16))
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr!(quick_switcher))
                            .size(19.0)
                            .strong()
                            .color(TEXT()),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button(RichText::new("Esc").small().color(MUTED()))
                            .on_hover_text(tr!(close_quick_switcher))
                            .clicked()
                        {
                            ui.close();
                        }
                    });
                });
                ui.add_space(7.0);
                if !switcher.requested_focus && ui.is_visible() {
                    ctx.memory_mut(|memory| memory.request_focus(search_id));
                    switcher.requested_focus = true;
                }
                let mut completed = false;
                if ctx.memory(|memory| memory.has_focus(search_id))
                    && let Some(title) = switcher
                        .results
                        .get(switcher.selected)
                        .and_then(Match::completion)
                    && ctx.input_mut(|input| title_match::consume_plain_key(input, Key::Tab))
                {
                    switcher.query = title.to_owned();
                    title_match::move_completion_caret(ctx, search_id, &switcher.query);
                    completed = true;
                }
                let (enter_pressed, search_now, up, down, enter) = ctx.input_mut(|input| {
                    (
                        input.key_pressed(Key::Enter),
                        input.consume_key(Modifiers::COMMAND, Key::Enter),
                        input.consume_key(Modifiers::NONE, Key::ArrowUp),
                        input.consume_key(Modifiers::NONE, Key::ArrowDown),
                        input.consume_key(Modifiers::NONE, Key::Enter),
                    )
                });
                let query = switcher.draw_query(ui, search_id);
                let empty_query = switcher.query.trim().is_empty();
                let suggestions = if clearing_metadata || empty_query {
                    None
                } else {
                    Some(switcher.disk_lookup.suggestions(
                        ctx,
                        &self.runtime,
                        &self.disk_titles,
                        &switcher.query,
                        language,
                        media,
                        allow_adult,
                        true,
                        title_match::listings_stamp(&self.listings),
                        || {
                            self.listings
                                .values()
                                .flat_map(|listing| listing.items.iter())
                                .cloned()
                                .collect()
                        },
                    ))
                };
                let old_online_token = switcher.source.and_then(|old| old.online_token);
                let mut source = MatchSource {
                    jumps,
                    library_revision: self.workspace.library_revision(),
                    library_len: library.entries.len(),
                    language,
                    media,
                    allow_adult,
                    recent_revision: if empty_query {
                        recently_viewed.revision
                    } else {
                        0
                    },
                    suggestions_token: suggestions.map(|(token, _, _)| token),
                    online_token: old_online_token,
                };
                let query_changed = completed || query.changed();
                if query_changed {
                    switcher.typed_query = !completed && query.has_focus();
                }
                let local_changed = query_changed || switcher.source != Some(source);
                let local_matches =
                    || {
                        let mut rows = matches(
                            library,
                            &switcher.query,
                            language,
                            media,
                            suggestions.map(|(_, matches, _)| matches),
                        );
                        if empty_query {
                            rows.splice(..0, recently_viewed.rows(language, allow_adult));
                        } else {
                            let sections = jumps.matching(&switcher.query).into_iter().map(
                                |(target, label)| Match {
                                    label,
                                    destination: Destination::Jump(target),
                                    correction: None,
                                },
                            );
                            rows.splice(..0, sections);
                        }
                        rows
                    };
                let local_rows = local_changed.then(&local_matches);
                // When an online token is displayed, the only local rows are the raw actions.
                let only_raw = local_rows.as_ref().map_or_else(
                    || old_online_token.is_some() || switcher.results.len() == 2,
                    |rows| rows.len() == 2,
                );
                let online_eligible = switcher.typed_query
                    && only_raw
                    && suggestions.is_some_and(|(_, _, settled_miss)| settled_miss);
                let online = if online_eligible && query.has_focus() && !enter_pressed {
                    self.online_titles
                        .result(
                            ctx,
                            &self.runtime,
                            &self.disk_titles,
                            search_id,
                            &switcher.query,
                            language,
                            media,
                        )
                        .filter(|(_, titles)| !titles.is_empty())
                } else {
                    self.online_titles.disarm(search_id);
                    None
                };
                // Keep unchanged rows actionable during Enter or a click that moves focus.
                let keep_online =
                    online_eligible && !local_changed && (enter_pressed || !query.has_focus());
                if !keep_online {
                    source.online_token = online.map(|(token, _)| token);
                }
                let rebuilt = local_changed || source.online_token != old_online_token;
                if rebuilt {
                    let mut results = local_rows.unwrap_or_else(local_matches);
                    if let Some((_, titles)) = online {
                        results.splice(..0, online_rows(titles, media));
                    }
                    switcher.replace_results(results, source, query_changed);
                }
                if up {
                    switcher.selected = switcher.selected.saturating_sub(1);
                } else if down {
                    switcher.selected =
                        (switcher.selected + 1).min(switcher.results.len().saturating_sub(1));
                }
                let can_complete = switcher
                    .results
                    .get(switcher.selected)
                    .and_then(Match::completion)
                    .is_some_and(|title| title != switcher.query);
                if can_complete {
                    title_match::keep_completion_focus(ctx, search_id);
                }
                let keyboard_choice = if search_now && !switcher.query.trim().is_empty() {
                    Some((Destination::Search(media), None))
                } else if enter {
                    switcher.results.get(switcher.selected).map(Match::choice)
                } else {
                    None
                };
                ui.add_space(9.0);
                let clicked = switcher.draw_results(ui, viewport.bottom(), rebuilt || up || down);
                ui.add_space(4.0);
                ui.separator();
                let search_key = if cfg!(target_os = "macos") {
                    "⌘Enter"
                } else {
                    "Ctrl+Enter"
                };
                ui.horizontal_wrapped(|ui| {
                    widgets::key_hint(ui, "↑ ↓", tr!(select));
                    widgets::key_hint(ui, "Enter", tr!(open));
                    if can_complete {
                        widgets::key_hint(ui, "Tab", tr!(fill));
                    }
                    widgets::key_hint(
                        ui,
                        search_key,
                        if media == BrowseMedia::Anime {
                            tr!(search_anime)
                        } else {
                            tr!(search_manga)
                        },
                    );
                });
                clicked.or(keyboard_choice)
            });
        if let Some((Destination::Search(_), correction)) = &mut modal.inner {
            self.query = correction
                .take()
                .unwrap_or_else(|| std::mem::take(&mut switcher.query));
        }
        if modal.inner.is_some() || modal.should_close() {
            self.online_titles.disarm(search_id);
            self.quick_switcher = None;
            ctx.memory_mut(|memory| memory.surrender_focus(search_id));
        }
        match modal.inner.map(|(destination, _)| destination) {
            Some(Destination::Title(id)) => {
                if let Some(entry) = self.workspace.library.entry(id) {
                    self.open_full(ctx, Arc::new(data::entry_page(entry)));
                }
            }
            Some(Destination::Recent(id)) => {
                if let Some(page) = self.recently_viewed.page(id, allow_adult) {
                    self.open_full(ctx, page);
                }
            }
            Some(Destination::Search(media)) => self.submit_title_search(ctx, media),
            Some(Destination::Jump(target)) => self.jump_to(ctx, target),
            Some(Destination::Page(view)) => {
                self.navigate(ctx, view);
                if view == View::Library {
                    self.workspace.collection.set_section(Section::Titles);
                }
            }
            Some(destination @ (Destination::UpNext | Destination::MyLists)) => {
                self.navigate(ctx, View::Library);
                self.workspace.collection.set_section(match destination {
                    Destination::UpNext => Section::UpNext,
                    _ => Section::MyLists,
                });
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests;
