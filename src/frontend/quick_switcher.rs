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
        let page = if let Some(index) = previous {
            let old = self.pages.remove(index);
            // A card or library entry can carry less metadata than the details we already have.
            if old.fetched_at > page.fetched_at
                || (old.is_adult == Some(true) && page.is_adult.is_none())
            {
                old
            } else {
                Arc::clone(page)
            }
        } else {
            Arc::clone(page)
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
            | Self::Page(View::Library | View::Detail) => Icon::Library,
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

    if !query.is_empty() {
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
    }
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

        let mut chosen = None;
        let modal = egui::Modal::new(id)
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
                let query = egui::Frame::new()
                    .fill(SIDEBAR())
                    .stroke(Stroke::new(
                        1.0,
                        if ctx.memory(|memory| memory.has_focus(search_id)) {
                            BORDER().lerp_to_gamma(ACCENT(), 0.3)
                        } else {
                            BORDER()
                        },
                    ))
                    .corner_radius(9)
                    .inner_margin(egui::Margin::symmetric(11, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (rect, _) =
                                ui.allocate_exact_size(vec2(16.0, 16.0), egui::Sense::hover());
                            widgets::icon(ui.painter(), rect, Icon::Search, MUTED());
                            ui.add_sized(
                                [ui.available_width(), 24.0],
                                search_field(
                                    &mut switcher.query,
                                    tr!(jump_to_a_page_or_search_titles),
                                )
                                .id(search_id)
                                .frame(egui::Frame::NONE)
                                .margin(egui::Margin::ZERO),
                            )
                        })
                        .inner
                    })
                    .inner;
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
                if search_now && !switcher.query.trim().is_empty() {
                    chosen = Some((Destination::Search(media), None));
                } else if enter {
                    chosen = switcher.results.get(switcher.selected).map(Match::choice);
                }
                ui.add_space(9.0);
                // Leave room for the separator, wrapped keycaps, and panel padding.
                let results_height =
                    (viewport.bottom() - ui.next_widget_position().y - 86.0).clamp(32.0, 360.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .min_scrolled_height(32.0)
                    .max_height(results_height)
                    .show(ui, |ui| {
                        let mut group = "";
                        for (index, item) in switcher.results.iter().enumerate() {
                            let next_group = item.destination.group();
                            if group != next_group {
                                if index != 0 {
                                    ui.add_space(6.0);
                                }
                                ui.label(
                                    RichText::new(next_group).size(11.0).strong().color(MUTED()),
                                );
                                group = next_group;
                            }
                            let selected = index == switcher.selected;
                            let row = widgets::picker_row(
                                ui,
                                &item.label,
                                item.destination.icon(),
                                selected,
                            );
                            if selected && (rebuilt || up || down) {
                                row.scroll_to_me(None);
                            }
                            if row.clicked() {
                                chosen = Some(item.choice());
                            }
                        }
                    });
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
            });
        if let Some((Destination::Search(_), correction)) = &mut chosen {
            self.query = correction
                .take()
                .unwrap_or_else(|| std::mem::take(&mut switcher.query));
        }
        if chosen.is_some() || modal.should_close() {
            self.online_titles.disarm(search_id);
            self.quick_switcher = None;
            ctx.memory_mut(|memory| memory.surrender_focus(search_id));
        }
        match chosen.map(|(destination, _)| destination) {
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
mod tests {
    use super::*;
    use zanui::backend::{
        cache::MediaKind,
        shortcuts::{Action, Shortcuts},
    };

    #[test]
    fn palette_stays_anchored_and_fits_compact_windows() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(360.0, 420.0));
        for palette in [
            zanui::backend::settings::ThemePalette::default(),
            zanui::backend::settings::ThemePalette::light(),
        ] {
            let mut app = Zanui::empty(Arc::new(tokio::runtime::Runtime::new().unwrap()));
            app.quick_switcher = Some(Switcher::default());
            let ctx = egui::Context::default();
            super::super::theme::apply_palette(&ctx, &palette);
            let mut frame = |events| {
                super::super::tests::run_pass(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events,
                        ..Default::default()
                    },
                    |ctx| app.draw_quick_switcher(ctx),
                )
            };
            let bounds = |output: egui::FullOutput| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Rect(rect)
                            if rect.corner_radius == egui::CornerRadius::same(16) =>
                        {
                            Some(rect.rect)
                        }
                        _ => None,
                    })
                    .expect("palette panel")
            };
            let check_search_alignment = |output: &egui::FullOutput, label: &str| {
                let field = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Rect(rect)
                            if rect.corner_radius == egui::CornerRadius::same(9) =>
                        {
                            Some(rect.rect)
                        }
                        _ => None,
                    })
                    .expect("search field");
                let text = output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == label => Some(text),
                        _ => None,
                    })
                    .expect("search text");
                let text_y = text.pos.y + text.galley.size().y * 0.5;
                assert!(
                    (text_y - field.center().y).abs() <= 2.0,
                    "{label}: {text_y} vs {}",
                    field.center().y
                );
            };
            frame(vec![]);
            let initial = frame(vec![]);
            check_search_alignment(&initial, "Jump to a page or search titles…");
            frame(vec![egui::Event::Text("Cowboy Bebop".into())]);
            let filtered = frame(vec![]);
            check_search_alignment(&filtered, "Cowboy Bebop");
            let (initial, filtered) = (bounds(initial), bounds(filtered));
            assert!(screen.contains_rect(initial), "{initial:?}");
            assert!(screen.contains_rect(filtered), "{filtered:?}");
            assert!(
                (initial.top() - filtered.top()).abs() < 1.0,
                "{initial:?} vs {filtered:?}"
            );
        }
    }

    #[test]
    fn local_matching_prefers_title_prefixes_but_includes_aliases() {
        let mut library = Library::default();
        library.add(&AnimePage {
            id: 1,
            title: "Bebop".into(),
            ..Default::default()
        });
        library.add(&AnimePage {
            id: 2,
            title: "Cowboy Bebop".into(),
            ..Default::default()
        });
        library.add(&AnimePage {
            id: 3,
            title: "Another title".into(),
            title_romaji: Some("Bebop alias".into()),
            ..Default::default()
        });
        let destinations = |query| {
            matches(
                &library,
                query,
                TitleLanguage::Preferred,
                BrowseMedia::Anime,
                None,
            )
            .into_iter()
            .map(|row| row.destination)
            .collect::<Vec<_>>()
        };
        let pages = destinations("");
        assert_eq!(&pages[..2], [Destination::UpNext, Destination::MyLists]);
        assert_eq!(pages[2..], navigation::PAGE_ORDER.map(Destination::Page));
        assert_eq!(
            destinations("  BEBOP "),
            [
                Destination::Title(1),
                Destination::Title(2),
                Destination::Title(3),
                Destination::Search(BrowseMedia::Anime),
                Destination::Search(BrowseMedia::Manga),
            ]
        );
        assert_eq!(destinations("lists")[0], Destination::MyLists);
        assert_eq!(
            destinations("statistics")[0],
            Destination::Page(View::Statistics)
        );
        assert_eq!(
            destinations("missing"),
            [
                Destination::Search(BrowseMedia::Anime),
                Destination::Search(BrowseMedia::Manga)
            ]
        );
    }

    #[test]
    fn typo_matches_rank_after_literal_hits_and_use_aliases() {
        let mut library = Library::default();
        for (id, title, alias) in [
            (1, "Cowboy Bebop", None),
            (2, "Bbeop Stories", None),
            (3, "Another title", Some("Space Bebop")),
        ] {
            library.add(&AnimePage {
                id,
                title: title.into(),
                title_romaji: alias.map(str::to_owned),
                ..Default::default()
            });
        }
        let results = matches(
            &library,
            "bbeop",
            TitleLanguage::Preferred,
            BrowseMedia::Anime,
            None,
        );
        assert_eq!(results[0].destination, Destination::Title(2));
        assert!(
            results
                .iter()
                .any(|item| item.destination == Destination::Title(1))
        );
        assert!(
            results
                .iter()
                .any(|item| item.destination == Destination::Title(3))
        );
        assert_eq!(
            TypoQuery::new("cowbo bebob")
                .unwrap()
                .distance("cowboy bebop"),
            Some(2)
        );
        assert_eq!(
            TypoQuery::new("bebopp").unwrap().distance("cowboy bebop"),
            Some(1)
        );
        assert!(TypoQuery::new("beb").is_none());
        assert_eq!(
            TypoQuery::new("galaxy").unwrap().distance("cowboy bebop"),
            None
        );
    }

    #[test]
    fn autocomplete_caps_prefix_rows_and_keeps_local_matches_first() {
        let mut library = Library::default();
        library.add(&AnimePage {
            id: 1,
            title: "Home in Space".into(),
            ..Default::default()
        });
        let suggestions = Suggestions {
            literal: [
                ["Home A", "Home B", "Home C", "Home D"]
                    .map(str::to_owned)
                    .into(),
                ["Home E", "Home F"].map(str::to_owned).into(),
            ],
            typos: [None, None],
        };
        let rows = matches(
            &library,
            "home",
            TitleLanguage::Preferred,
            BrowseMedia::Manga,
            Some(&suggestions),
        );
        assert_eq!(rows.len(), 9);
        assert_eq!(rows[0].destination, Destination::Page(View::Home));
        assert_eq!(rows[1].destination, Destination::Title(1));
        for (row, (title, media)) in rows[2..7].iter().zip([
            ("Home A", BrowseMedia::Manga),
            ("Home B", BrowseMedia::Manga),
            ("Home C", BrowseMedia::Manga),
            ("Home D", BrowseMedia::Manga),
            ("Home E", BrowseMedia::Anime),
        ]) {
            assert_eq!(row.completion(), Some(title));
            assert_eq!(
                row.choice(),
                (Destination::Search(media), Some(title.into()))
            );
        }
        assert_eq!(
            rows[7].choice(),
            (Destination::Search(BrowseMedia::Manga), None)
        );
        assert_eq!(
            rows[8].choice(),
            (Destination::Search(BrowseMedia::Anime), None)
        );
    }

    #[test]
    fn async_suggestions_keep_the_selected_raw_search() {
        let library = Library::default();
        let input = "cowoby bebop";
        let source = MatchSource {
            jumps: recent_test_app().jump_source(),
            library_revision: 0,
            library_len: 0,
            language: TitleLanguage::Preferred,
            media: BrowseMedia::Anime,
            allow_adult: false,
            recent_revision: 0,
            suggestions_token: None,
            online_token: None,
        };
        let title = AnimePage {
            id: 1,
            title: "Cowboy Bebop".into(),
            media_type: Some(MediaKind::Anime),
            ..Default::default()
        };
        let suggestions = Suggestions {
            literal: [vec![], vec![]],
            typos: title_match::corrections(
                [&title],
                input,
                &TypoQuery::new(input).unwrap(),
                source.language,
                source.media,
            )
            .labels(),
        };
        let rows =
            |suggestions| matches(&library, input, source.language, source.media, suggestions);

        for (selected, media) in [BrowseMedia::Anime, BrowseMedia::Manga]
            .into_iter()
            .enumerate()
        {
            let mut switcher = Switcher::default();
            switcher.replace_results(rows(None), source, true);
            switcher.selected = selected;
            switcher.replace_results(
                rows(Some(&suggestions)),
                MatchSource {
                    suggestions_token: Some(1),
                    ..source
                },
                false,
            );

            assert_eq!(switcher.results[0].completion(), Some("Cowboy Bebop"));
            assert_eq!(switcher.selected, selected + 1);
            assert_eq!(
                switcher.results[switcher.selected].choice(),
                (Destination::Search(media), None)
            );
        }
    }

    #[test]
    fn online_suggestions_keep_raw_search_selected_on_arrival_and_removal() {
        let library = Library::default();
        let source = MatchSource {
            jumps: recent_test_app().jump_source(),
            library_revision: 0,
            library_len: 0,
            language: TitleLanguage::Preferred,
            media: BrowseMedia::Anime,
            allow_adult: false,
            recent_revision: 0,
            suggestions_token: Some(1),
            online_token: None,
        };
        let raw_rows = || {
            matches(
                &library,
                "cowoby bebop",
                source.language,
                source.media,
                None,
            )
        };
        let titles = ["Cowboy Bebop", "B", "C", "D", "E", "F"].map(str::to_owned);

        for (selected, media) in [BrowseMedia::Anime, BrowseMedia::Manga]
            .into_iter()
            .enumerate()
        {
            let mut switcher = Switcher::default();
            switcher.replace_results(raw_rows(), source, true);
            switcher.selected = selected;
            let mut results = raw_rows();
            results.splice(..0, online_rows(&titles, media));
            switcher.replace_results(
                results,
                MatchSource {
                    online_token: Some(1),
                    ..source
                },
                false,
            );

            assert_eq!(switcher.results.len(), 7);
            assert_eq!(switcher.results[0].label, "Cowboy Bebop · AniList");
            assert_eq!(
                switcher.results[0].choice(),
                (Destination::Search(media), Some(titles[0].clone()))
            );
            assert_eq!(switcher.selected, selected + 5);
            assert_eq!(
                switcher.results[switcher.selected].choice(),
                (Destination::Search(media), None)
            );

            switcher.replace_results(raw_rows(), source, false);
            assert_eq!(switcher.results.len(), 2);
            assert_eq!(switcher.selected, selected);
        }
    }

    #[test]
    fn palette_search_waits_for_confirmation_then_uses_normal_search() {
        use super::super::List;
        use data::Request;

        for direct in [false, true] {
            let mut app = Zanui::empty(Arc::new(tokio::runtime::Runtime::new().unwrap()));
            app.view = View::Discover;
            if direct {
                app.discover_filters.media = BrowseMedia::Manga;
            }
            app.quick_switcher = Some(Switcher::default());
            let ctx = egui::Context::default();
            let mut frame = |events| {
                super::super::tests::run_pass(
                    &ctx,
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        app.draw_quick_switcher(ctx);
                    },
                );
                (app.view, app.listings[&List::Search].request.clone())
            };
            let key = |key, modifiers| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            };
            frame(vec![]);
            frame(vec![]);
            assert_eq!(
                frame(vec![egui::Event::Text("  Pluto  ".into())]),
                (View::Discover, None)
            );
            let modifiers = if direct {
                Modifiers {
                    command: true,
                    ctrl: true,
                    ..Default::default()
                }
            } else {
                assert_eq!(
                    frame(vec![key(Key::ArrowDown, Modifiers::NONE)]),
                    (View::Discover, None)
                );
                Modifiers::NONE
            };
            let (view, request) = frame(vec![key(Key::Enter, modifiers)]);
            assert_eq!(view, View::Search);
            let Some(Request::Search(spec)) = request else {
                panic!("expected a search request")
            };
            assert_eq!(spec.media, BrowseMedia::Manga);
            assert_eq!(spec.query, "Pluto");
            assert_eq!(app.submitted_query, "Pluto");
            assert!(app.quick_switcher.is_none());
        }
    }

    fn recent_test_app() -> Zanui {
        Zanui::empty(Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        ))
    }

    #[test]
    fn recents_deduplicate_and_keep_only_the_latest_valid_ids() {
        let mut recents = RecentlyViewed::default();
        for id in 0..=5 {
            recents.record(&Arc::new(AnimePage {
                id,
                ..Default::default()
            }));
        }
        let ids =
            |recents: &RecentlyViewed| recents.pages.iter().map(|page| page.id).collect::<Vec<_>>();
        assert_eq!(ids(&recents), [5, 4, 3]);
        for id in [4, 4, 0] {
            recents.record(&Arc::new(AnimePage {
                id,
                ..Default::default()
            }));
        }
        assert_eq!(ids(&recents), [4, 5, 3]);
    }

    #[test]
    fn restoration_and_refresh_do_not_promote_recent_titles() {
        use super::super::Message;

        let mut app = recent_test_app();
        let ctx = egui::Context::default();
        let ids = |app: &Zanui| {
            app.recently_viewed
                .pages
                .iter()
                .map(|page| page.id)
                .collect::<Vec<_>>()
        };
        app.follow_markdown_link(&ctx, super::super::markdown::Target::Manga(42));
        app.open_full(
            &ctx,
            Arc::new(AnimePage {
                id: 84,
                ..Default::default()
            }),
        );
        assert_eq!(ids(&app), [84, 42]);

        app.go_back(&ctx); // The previously pending detail request is resumed.
        let detail = app.detail.as_ref().unwrap();
        assert!(detail.loading);
        let generation = detail.generation;
        let mut page = (*detail.page).clone();
        page.title = "Refined manga title".into();
        app.accept(Message::CachedDetail {
            generation,
            page: page.clone(),
        });
        assert_eq!(app.recently_viewed.pages[1].title, "Refined manga title");
        page.title_english = Some("English manga title".into());
        app.accept(Message::Detail {
            generation,
            result: Ok(page),
        });
        assert_eq!(
            app.recently_viewed
                .rows(TitleLanguage::English, false)
                .nth(1)
                .unwrap()
                .label,
            "English manga title · Manga"
        );

        app.reload_current_view(&ctx);
        assert_eq!(ids(&app), [84, 42]);
        app.go_forward(&ctx);
        assert_eq!(ids(&app), [84, 42]);
        app.go_back(&ctx);
        let reopened = Arc::clone(&app.detail.as_ref().unwrap().page);
        app.open_full(&ctx, reopened);
        assert_eq!(ids(&app), [42, 84]);
        assert!(ids(&recent_test_app()).is_empty());
    }

    #[test]
    fn empty_switcher_reopens_a_nonlibrary_manga_without_prefetching() {
        let mut app = recent_test_app();
        let ctx = egui::Context::default();
        let manga = Arc::new(AnimePage {
            id: 42,
            title: "Pluto".into(),
            media_type: Some(MediaKind::Manga),
            ..Default::default()
        });
        app.open_full(&ctx, Arc::clone(&manga));
        app.open_full(
            &ctx,
            Arc::new(AnimePage {
                id: 84,
                ..Default::default()
            }),
        );
        app.visit(View::Home);
        assert!(app.workspace.library.entry(42).is_none());
        let generation = app.detail_generation;
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let frame = |app: &mut Zanui, events| {
            super::super::tests::run_pass(
                &ctx,
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.shortcuts(ctx);
                    app.draw_quick_switcher(ctx);
                },
            );
        };
        frame(
            &mut app,
            vec![key(
                Key::K,
                Modifiers {
                    ctrl: true,
                    command: true,
                    ..Modifiers::NONE
                },
            )],
        );
        frame(&mut app, vec![]);
        let switcher = app.quick_switcher.as_ref().unwrap();
        assert_eq!(switcher.results[0].destination, Destination::Recent(84));
        assert_eq!(switcher.results[1].label, "Pluto · Manga");
        assert_eq!(switcher.results[2].destination, Destination::UpNext);

        frame(&mut app, vec![egui::Event::Text("pluto".into())]);
        assert!(
            app.quick_switcher
                .as_ref()
                .unwrap()
                .results
                .iter()
                .all(|row| !matches!(row.destination, Destination::Recent(_)))
        );
        app.quick_switcher.as_mut().unwrap().query = "  ".into();
        frame(&mut app, vec![]);
        assert_eq!(app.detail_generation, generation);
        assert!(
            app.listings
                .values()
                .all(|listing| listing.request.is_none())
        );

        frame(&mut app, vec![key(Key::ArrowDown, Modifiers::NONE)]);
        frame(&mut app, vec![key(Key::Enter, Modifiers::NONE)]);
        assert!(app.quick_switcher.is_none());
        assert_eq!(app.view, View::Detail);
        assert_eq!(app.detail_generation, generation + 1);
        assert!(Arc::ptr_eq(&app.detail.as_ref().unwrap().page, &manga));
        assert_eq!(app.recently_viewed.pages[0].id, 42);
        app.go_back(&ctx);
        assert_eq!(app.view, View::Home);
    }

    #[test]
    fn switcher_default_does_not_override_a_saved_binding() {
        let switcher_key = Action::QuickSwitcher.default_binding();
        let mut custom = Shortcuts::default();
        custom.0.remove(Action::QuickSwitcher.id());
        custom.set(Action::FocusSearch, None).unwrap();
        custom
            .set(Action::Home, Some(switcher_key.clone()))
            .unwrap();
        custom.normalize();
        assert_eq!(custom.get(Action::Home), Some(&switcher_key));
        assert!(custom.get(Action::QuickSwitcher).is_none());
        assert!(custom.get(Action::FocusSearch).is_none());
    }

    #[test]
    fn keyboard_jump_scrolls_to_the_calendar_and_back_restores_the_origin() {
        let mut app = recent_test_app();
        app.view = View::Library;
        let ctx = egui::Context::default();
        super::super::configure_style(&ctx);
        ctx.global_style_mut(|style| style.scroll_animation = egui::style::ScrollAnimation::none());
        let render = |app: &mut Zanui, events| {
            super::super::tests::run_ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(1200.0, 620.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.draw(ui),
            )
        };
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        render(
            &mut app,
            vec![key(
                Key::K,
                Modifiers {
                    ctrl: true,
                    command: true,
                    ..Default::default()
                },
            )],
        );
        render(&mut app, vec![egui::Event::Text("calendar".into())]);
        assert_eq!(
            app.quick_switcher.as_ref().unwrap().results[0].destination,
            Destination::Jump(Jump::AiringCalendar)
        );
        render(&mut app, vec![key(Key::Enter, Modifiers::NONE)]);
        assert_eq!(app.view, View::Home);
        assert_eq!(app.history.len(), 1);
        assert!(app.quick_switcher.is_none());
        assert_eq!(
            super::super::jumps::pending(&ctx),
            Some(Jump::AiringCalendar)
        );
        let calendar = |output: egui::FullOutput| {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Airing Calendar" => {
                    Some((text.pos + text.galley.size() * 0.5, shape.clip_rect))
                }
                _ => None,
            })
        };
        let initial = calendar(render(&mut app, vec![]));
        let visible = |heading: Option<(egui::Pos2, egui::Rect)>| {
            heading.is_some_and(|(pos, clip)| clip.contains(pos))
        };
        assert!(!visible(initial));
        assert!(
            (0..4).any(|_| visible(calendar(render(&mut app, vec![])))),
            "calendar heading did not scroll into view"
        );
        assert!(super::super::jumps::pending(&ctx).is_none());
        app.jump_to(&ctx, Jump::Trending);
        assert_eq!(
            app.history.len(),
            1,
            "a same-page jump should not push history"
        );
        render(&mut app, vec![]);
        app.go_back(&ctx);
        assert_eq!(app.view, View::Library);
    }

    #[test]
    fn keyboard_opens_selects_and_dismisses_the_switcher() {
        let mut app = Zanui::empty(Arc::new(tokio::runtime::Runtime::new().unwrap()));
        let ctx = egui::Context::default();
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let mut render = |events| {
            super::super::tests::run_pass(
                &ctx,
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.shortcuts(ctx);
                    app.draw_quick_switcher(ctx);
                },
            );
            (
                app.quick_switcher.is_some(),
                app.view,
                app.workspace.collection.is_my_lists(),
            )
        };
        let shortcut = Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        assert!(render(vec![key(Key::K, shortcut)]).0);
        assert!(
            !render(vec![
                egui::Event::Key {
                    key: Key::K,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: shortcut,
                },
                key(Key::Escape, Modifiers::NONE),
            ])
            .0
        );
        assert!(render(vec![key(Key::K, shortcut)]).0);
        assert!(render(vec![key(Key::ArrowDown, Modifiers::NONE)]).0);
        assert_eq!(
            render(vec![key(Key::Enter, Modifiers::NONE)]),
            (false, View::Library, true)
        );
    }
}
