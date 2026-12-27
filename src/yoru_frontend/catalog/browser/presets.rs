use crate::yoru_frontend::i18n::tr;
use anilist_moe::enums::media::MediaSort;
use yoru::{NodeId, Ui};
use zanui::backend::settings::{
    DiscoverFeed, DiscoverPreset, MAX_FILTER_PRESET_NAME, MAX_FILTER_PRESETS,
    MAX_SEARCH_PRESET_TAG, SearchPreset, SettingsStore,
};

use super::{
    Browser, BrowserState, Criteria, GENRES, MediaKind, Mode, Order, SORTS, STATUSES, Settings,
    action, formats, label, modal, parse_year, replace, slot, wrapped,
};
use crate::yoru_frontend::{row, theme};

impl Browser {
    pub(super) fn saved_filters(&self, ui: &mut Ui) {
        let title = match self.mode {
            Mode::Search => tr("presets_saved_search"),
            Mode::Discover => tr("presets_saved_discover"),
        };
        let host = &self.context.modals;
        let dialog = host.show(ui, None, title, 390.0);
        let settings = self.context.settings.borrow();
        let presets = self.mode.preset_names(&settings);
        dialog.body.add(ui, |ui| {
            let notice = slot(ui);
            if presets.is_empty() {
                label(ui, tr("presets_none"));
            }
            for &(name, manga) in &presets {
                let media = if manga { tr("manga") } else { tr("anime") };
                wrapped(ui, &format!("{name} · {media}"));
                row(ui, |ui| {
                    let (view, apply_name) = (self.clone(), name.to_owned());
                    action(ui, tr("presets_apply"), 76.0, move |ui| {
                        view.apply_preset(ui, notice, &apply_name);
                    });
                    let (view, rename_name) = (self.clone(), name.to_owned());
                    action(ui, tr("presets_rename"), 76.0, move |ui| {
                        view.preset_name_dialog(ui, Some(rename_name.clone()));
                    });
                    let (view, name) = (self.clone(), name.to_owned());
                    action(ui, tr("presets_delete"), 76.0, move |ui| {
                        view.delete_preset_dialog(ui, name.clone());
                    });
                });
            }
        });
        ui.child_of(dialog.footer, |ui| {
            if presets.len() < MAX_FILTER_PRESETS {
                let view = self.clone();
                action(ui, tr("discover_save_current_filters"), 172.0, move |ui| {
                    view.preset_name_dialog(ui, None);
                });
            } else {
                wrapped(
                    ui,
                    &tr("presets_limit").replace("{count}", &MAX_FILTER_PRESETS.to_string()),
                );
            }
        });
    }

    fn preset_name_dialog(&self, ui: &mut Ui, target: Option<String>) {
        let (title, button) = if target.is_some() {
            (tr("presets_rename_title"), tr("save_name"))
        } else {
            (
                tr("discover_save_current_filters"),
                tr("presets_save_preset"),
            )
        };
        let dialog = self.context.modals.show(ui, None, title, 245.0);
        let mut input = None;
        dialog.body.add(ui, |ui| {
            label(ui, tr("discover_preset_name"));
            let field = theme::input(dialog.field_width)
                .placeholder(tr("presets_name_placeholder"))
                .build(ui);
            field.set_text(ui, target.as_deref().unwrap_or_default());
            field.focus(ui);
            input = Some(field);
        });
        let field = input.expect("preset name input mounted");
        ui.child_of(dialog.footer, |ui| {
            let notice = slot(ui);
            let view = self.clone();
            let submit = move |ui: &mut Ui, name: &str| {
                let result = if let Some(old_name) = &target {
                    view.persist(PresetEdit::Rename(old_name, name))
                } else {
                    view.state
                        .borrow()
                        .filters_to_save()
                        .and_then(|draft| view.persist(PresetEdit::Save(name, &draft)))
                };
                view.complete_preset_edit(ui, notice, result);
            };
            field.set_on_submit(submit.clone());
            row(ui, |ui| {
                modal::primary(button, 112.0)
                    .on_click(move |ui| submit(ui, &field.text()))
                    .build(ui);
                let view = self.clone();
                action(ui, tr("back"), 74.0, move |ui| view.saved_filters(ui));
            });
        });
    }

    fn delete_preset_dialog(&self, ui: &mut Ui, name: String) {
        let dialog = self
            .context
            .modals
            .show(ui, None, tr("presets_delete_title"), 220.0);
        dialog.body.add(ui, |ui| {
            wrapped(ui, &tr("presets_delete_body").replace("{name}", &name));
        });
        ui.child_of(dialog.footer, |ui| {
            let notice = slot(ui);
            row(ui, |ui| {
                let view = self.clone();
                modal::danger(tr("presets_delete"), 86.0)
                    .on_click(move |ui| {
                        let result = view.persist(PresetEdit::Delete(&name));
                        view.complete_preset_edit(ui, notice, result);
                    })
                    .build(ui);
                let view = self.clone();
                action(ui, tr("presets_keep"), 104.0, move |ui| {
                    view.saved_filters(ui)
                });
            });
        });
    }

    fn complete_preset_edit(&self, ui: &mut Ui, notice: NodeId, result: Result<(), String>) {
        match result {
            Ok(()) => self.saved_filters(ui),
            Err(error) => show_error(ui, notice, &error),
        }
    }

    fn apply_preset(&self, ui: &mut Ui, notice: NodeId, name: &str) {
        let criteria = self
            .mode
            .preset_criteria(&self.context.settings.borrow(), name);
        let Some(criteria) = criteria else {
            show_error(ui, notice, tr("presets_missing"));
            return;
        };
        self.state.borrow_mut().apply_preset(criteria);
        self.context.modals.close(ui);
        self.build_form(ui);
        self.submit(ui);
    }

    fn persist(&self, edit: PresetEdit<'_>) -> Result<(), String> {
        let store = SettingsStore::open().map_err(storage_error)?;
        let disk = edit_preset(&store, self.mode, edit)?;
        // Publish the active namespace only after the write succeeds.
        let mut settings = self.context.settings.borrow_mut();
        match self.mode {
            Mode::Search => settings.search_presets = disk.search_presets,
            Mode::Discover => settings.discover_presets = disk.discover_presets,
        }
        Ok(())
    }
}

fn show_error(ui: &mut Ui, notice: NodeId, error: &str) {
    replace(ui, notice, |ui| wrapped(ui, error));
}

impl BrowserState {
    fn filters_to_save(&self) -> Result<Criteria, String> {
        let Some(year) = parse_year(&self.year_input) else {
            return Err(tr("presets_year_invalid").into());
        };
        if year.is_some_and(|year| !(1900..=2100).contains(&year)) {
            return Err(tr("presets_year_range").into());
        }
        if self.draft.order == Order::Upcoming && self.draft.status.is_some() {
            return Err(tr("presets_upcoming_conflict").into());
        }
        let mut draft = self.draft.clone();
        draft.year = year;
        Ok(draft)
    }

    fn apply_preset(&mut self, mut criteria: Criteria) {
        criteria.query = std::mem::take(&mut self.draft.query);
        self.year_input = criteria
            .year
            .map_or_else(String::new, |year| year.to_string());
        self.draft = criteria;
    }
}

impl Mode {
    fn preset_names(self, settings: &Settings) -> Vec<(&str, bool)> {
        match self {
            Self::Search => settings
                .search_presets
                .iter()
                .map(|p| (p.name.as_str(), p.manga))
                .collect(),
            Self::Discover => settings
                .discover_presets
                .iter()
                .map(|p| (p.name.as_str(), p.manga))
                .collect(),
        }
    }

    fn preset_criteria(self, settings: &Settings, name: &str) -> Option<Criteria> {
        let (mut criteria, genre) = match self {
            Self::Search => {
                let p = settings.search_presets.iter().find(|p| p.name == name)?;
                let mut criteria = Criteria::feed(media(p.manga), Order::Relevance, false);
                criteria.tag = p.tag.clone();
                criteria.sort = p.sort;
                criteria.format = p.format;
                criteria.status = p.status;
                criteria.season = p.season;
                criteria.year = p.year;
                criteria.minimum_score = p.minimum_score;
                (criteria, &p.genre)
            }
            Self::Discover => {
                let p = settings.discover_presets.iter().find(|p| p.name == name)?;
                let order = match (p.feed, p.sort) {
                    (DiscoverFeed::Trending, Some(MediaSort::StartDateDesc)) => Order::Newest,
                    (DiscoverFeed::Trending, _) => Order::Trending,
                    (DiscoverFeed::Popular, _) => Order::Popular,
                    (DiscoverFeed::TopRated, _) => Order::TopRated,
                    (DiscoverFeed::Upcoming, _) => Order::Upcoming,
                };
                let mut criteria = Criteria::feed(media(p.manga), order, false);
                criteria.sort = p.sort.filter(|_| order != Order::Newest);
                criteria.format = p.format;
                criteria.status = p.status.filter(|_| order != Order::Upcoming);
                criteria.season = p.season;
                criteria.year = p.year;
                criteria.minimum_score = p.minimum_score;
                (criteria, &p.genre)
            }
        };
        criteria.genre = GENRES
            .iter()
            .copied()
            .find(|g| *g == genre && *g != "Hentai");
        criteria.format = criteria
            .format
            .filter(|f| formats(criteria.kind).iter().any(|(_, v)| *v == Some(*f)));
        criteria.status = criteria
            .status
            .filter(|s| STATUSES.iter().any(|(_, v)| *v == Some(*s)));
        criteria.season = criteria.season.filter(|s| {
            criteria.kind == MediaKind::Anime && super::SEASONS.iter().any(|(_, v)| *v == Some(*s))
        });
        criteria.sort = criteria
            .sort
            .map(|sort| match sort {
                MediaSort::ChaptersDesc | MediaSort::VolumesDesc => MediaSort::EpisodesDesc,
                other => other,
            })
            .filter(|s| SORTS.iter().any(|(_, v)| *v == Some(*s)));
        Some(criteria)
    }
}

fn media(manga: bool) -> MediaKind {
    if manga {
        MediaKind::Manga
    } else {
        MediaKind::Anime
    }
}

fn genre(criteria: &Criteria) -> String {
    criteria
        .genre
        .filter(|&genre| genre != "Hentai")
        .unwrap_or_default()
        .to_owned()
}

fn stored_sort(kind: MediaKind, sort: MediaSort) -> MediaSort {
    if kind == MediaKind::Manga && sort == MediaSort::EpisodesDesc {
        MediaSort::ChaptersDesc
    } else {
        sort
    }
}

fn save_search(name: String, criteria: &Criteria) -> SearchPreset {
    SearchPreset {
        name,
        manga: criteria.kind == MediaKind::Manga,
        genre: genre(criteria),
        tag: criteria
            .tag
            .trim()
            .chars()
            .take(MAX_SEARCH_PRESET_TAG)
            .collect(),
        format: criteria.format,
        status: criteria.status,
        sort: Some(stored_sort(
            criteria.kind,
            criteria.sort.unwrap_or_else(|| criteria.order.sort()),
        )),
        season: criteria.season,
        year: criteria.year,
        minimum_score: criteria.minimum_score,
    }
}

fn save_discover(name: String, criteria: &Criteria) -> DiscoverPreset {
    let feed = match criteria.order {
        Order::Popular => DiscoverFeed::Popular,
        Order::TopRated => DiscoverFeed::TopRated,
        Order::Upcoming => DiscoverFeed::Upcoming,
        Order::Trending | Order::Newest | Order::Relevance => DiscoverFeed::Trending,
    };
    // egui has no Newest chart; its Trending chart with an explicit sort is equivalent.
    let sort = criteria
        .sort
        .or_else(|| (criteria.order == Order::Newest).then_some(MediaSort::StartDateDesc));
    DiscoverPreset {
        name,
        manga: criteria.kind == MediaKind::Manga,
        feed,
        genre: genre(criteria),
        format: criteria.format,
        status: criteria.status,
        sort: sort.map(|sort| stored_sort(criteria.kind, sort)),
        season: criteria.season,
        year: criteria.year,
        minimum_score: criteria.minimum_score,
    }
}

enum PresetEdit<'a> {
    Save(&'a str, &'a Criteria),
    Rename(&'a str, &'a str),
    Delete(&'a str),
}

fn storage_error(error: String) -> String {
    tr("presets_save_failed").replace("{error}", &error)
}

fn edit_preset(
    store: &SettingsStore,
    mode: Mode,
    edit: PresetEdit<'_>,
) -> Result<Settings, String> {
    // A refused edit is not a storage error, so it is passed on as the value.
    let edited = store.update(|disk| {
        let mut next = disk.clone();
        let edited = match mode {
            Mode::Search => edit_list(&mut next.search_presets, edit, |p| &mut p.name, save_search),
            Mode::Discover => edit_list(
                &mut next.discover_presets,
                edit,
                |p| &mut p.name,
                save_discover,
            ),
        };
        Ok(edited.map(|()| {
            *disk = next.normalized();
            disk.clone()
        }))
    });
    edited.map_err(storage_error)?
}

fn edit_list<T>(
    presets: &mut Vec<T>,
    edit: PresetEdit<'_>,
    name: impl Fn(&mut T) -> &mut String,
    make: impl FnOnce(String, &Criteria) -> T,
) -> Result<(), String> {
    let (old, new) = match edit {
        PresetEdit::Save(new, _) => (None, Some(new)),
        PresetEdit::Rename(old, new) => (Some(old), Some(new)),
        PresetEdit::Delete(old) => (Some(old), None),
    };
    let index = old
        .map(|old| {
            presets
                .iter_mut()
                .position(|p| name(p) == old)
                .ok_or(tr("presets_missing"))
        })
        .transpose()?;
    let new = new
        .map(|new| {
            let new = new.trim();
            if new.is_empty() || new.chars().count() > MAX_FILTER_PRESET_NAME {
                return Err(
                    tr("presets_name_length").replace("{max}", &MAX_FILTER_PRESET_NAME.to_string())
                );
            }
            if presets
                .iter_mut()
                .enumerate()
                .any(|(i, p)| Some(i) != index && name(p) == new)
            {
                return Err(tr("presets_name_taken").into());
            }
            Ok(new)
        })
        .transpose()?;
    match edit {
        PresetEdit::Save(_, criteria) => {
            if presets.len() >= MAX_FILTER_PRESETS {
                return Err(
                    tr("presets_too_many").replace("{max}", &MAX_FILTER_PRESETS.to_string())
                );
            }
            presets.push(make(new.expect("save name").to_owned(), criteria));
        }
        PresetEdit::Rename(_, _) => {
            *name(&mut presets[index.expect("rename target")]) =
                new.expect("rename name").to_owned();
        }
        PresetEdit::Delete(_) => {
            presets.remove(index.expect("delete target"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use anilist_moe::enums::media::{MediaFormat, MediaSeason, MediaStatus};

    #[test]
    fn edits_survive_reopen_and_leave_other_namespaces_and_settings_untouched() {
        let mut nonce = [0; 8];
        getrandom::fill(&mut nonce).unwrap();
        let dir = std::env::temp_dir().join(format!(
            "zanui-yoru-presets-{:x}",
            u64::from_le_bytes(nonce)
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("settings.toml");
        let store = SettingsStore::at(path.clone());
        let initial = Settings {
            enable_hentai: true,
            ..Settings::default()
        };
        store.save(&initial).unwrap();
        let mut search = Criteria::for_mode(Mode::Search);
        search.tag = " Magic ".into();
        let discover = Criteria::feed(MediaKind::Manga, Order::Newest, false);
        edit_preset(&store, Mode::Search, PresetEdit::Save("  Picks  ", &search)).unwrap();
        edit_preset(&store, Mode::Discover, PresetEdit::Save("Picks", &discover)).unwrap();
        assert!(edit_preset(&store, Mode::Search, PresetEdit::Save("Picks", &search)).is_err());
        edit_preset(
            &store,
            Mode::Search,
            PresetEdit::Rename("Picks", "Magic picks"),
        )
        .unwrap();

        let store = SettingsStore::at(path);
        let settings = store.load().unwrap();
        assert_eq!(settings.search_presets[0].name, "Magic picks");
        assert_eq!(settings.search_presets[0].tag, "Magic");
        assert_eq!(settings.discover_presets[0].name, "Picks");
        let criteria = Mode::Discover.preset_criteria(&settings, "Picks").unwrap();
        assert!(criteria.kind == MediaKind::Manga && criteria.order == Order::Newest);
        assert_eq!(
            criteria.options(1).sort.as_deref(),
            Some(&[MediaSort::StartDateDesc][..])
        );
        assert!(settings.enable_hentai);

        edit_preset(&store, Mode::Discover, PresetEdit::Delete("Picks")).unwrap();
        let disk = store.load().unwrap();
        assert!(disk.discover_presets.is_empty());
        assert_eq!(disk.search_presets, settings.search_presets);
        assert!(disk.enable_hentai);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn search_apply_keeps_current_title_and_restores_safe_media_filters() {
        let preset = SearchPreset {
            name: "manga".into(),
            manga: true,
            genre: "Hentai".into(),
            format: Some(MediaFormat::Tv),
            status: Some(MediaStatus::Releasing),
            season: Some(MediaSeason::Fall),
            year: Some(2023),
            sort: Some(MediaSort::ChaptersDesc),
            tag: "Time Skip".into(),
            minimum_score: 75,
        };
        let settings = Settings {
            search_presets: vec![preset],
            ..Settings::default()
        };
        let mut state = BrowserState::new(Criteria::for_mode(Mode::Search));
        state.draft.query = "  new title  ".into();
        state.applied.query = "old title".into();
        state.draft.include_adult = true;
        state.year_input = "invalid year".into();
        state.apply_preset(Mode::Search.preset_criteria(&settings, "manga").unwrap());
        assert_eq!(state.draft.query, "  new title  ");
        assert_eq!(state.year_input, "2023");
        let options = state.draft.options(1);
        assert_eq!(options.search.as_deref(), Some("new title"));
        assert_eq!(options.tag.as_deref(), Some("Time Skip"));
        assert_eq!(options.start_date_like.as_deref(), Some("2023%"));
        assert_eq!(options.status, Some(MediaStatus::Releasing));
        assert_eq!(
            options.sort.as_deref(),
            Some(&[MediaSort::ChaptersDesc][..])
        );
        assert_eq!(options.average_score_greater, Some(74));
        assert_eq!(options.genre, None);
        assert_eq!(options.format, None);
        assert_eq!(options.season, None);
        assert_eq!(options.is_adult, Some(false));
    }

    #[test]
    fn names_are_validated_within_the_active_list_and_rename_works_at_capacity() {
        let mut presets = Vec::new();
        let criteria = Criteria::for_mode(Mode::Search);
        fn edit(presets: &mut Vec<SearchPreset>, change: PresetEdit<'_>) -> Result<(), String> {
            edit_list(presets, change, |p| &mut p.name, save_search)
        }
        for number in 0..MAX_FILTER_PRESETS {
            edit(
                &mut presets,
                PresetEdit::Save(&number.to_string(), &criteria),
            )
            .unwrap();
        }
        assert!(edit(&mut presets, PresetEdit::Save("overflow", &criteria)).is_err());
        assert!(edit(&mut presets, PresetEdit::Rename("0", "1")).is_err());
        assert!(edit(&mut presets, PresetEdit::Rename("0", "   ")).is_err());
        let max_name = "あ".repeat(MAX_FILTER_PRESET_NAME);
        assert!(
            edit(
                &mut presets,
                PresetEdit::Rename("0", &format!("{max_name}あ"))
            )
            .is_err()
        );
        edit(&mut presets, PresetEdit::Rename("0", &max_name)).unwrap();
        assert_eq!(presets[0].name, max_name);
    }
}
