use crate::yoru_frontend::i18n::tr;
use yoru::Ui;

use super::{
    BrowserState, Context, Criteria, MediaKind, Mode, Route, SEASONS, SORTS, STATUSES, formats,
    state_for,
};

const HISTORY_LIMIT: usize = 8;

impl BrowserState {
    pub(super) fn set_draft(&mut self, criteria: Criteria) {
        self.year_input = criteria
            .year
            .map_or_else(String::new, |year| year.to_string());
        self.draft = criteria;
    }

    pub(super) fn apply_search(&mut self, allow_adult: bool) {
        self.draft.query = self.draft.query.trim().into();
        self.draft.tag = self.draft.tag.trim().into();
        self.draft.normalize_adult(allow_adult);
        self.applied = self.draft.clone();
        self.recent.retain(|previous| previous != &self.applied);
        self.recent.insert(0, self.applied.clone());
        self.recent.truncate(HISTORY_LIMIT);
    }
}

impl Criteria {
    pub(in crate::yoru_frontend) fn history_query(&self) -> &str {
        &self.query
    }

    pub(in crate::yoru_frontend) fn history_summary(&self) -> String {
        let mut parts = vec![
            if self.kind == MediaKind::Manga {
                tr("manga")
            } else {
                tr("anime")
            }
            .into(),
        ];
        if let Some(year) = self.year {
            parts.push(year.to_string());
        }
        if let Some(genre) = self.genre {
            parts.push(crate::yoru_frontend::i18n::genre_name(genre).into());
        }
        if !self.tag.is_empty() {
            parts.push(tr("history_tag").replace("{tag}", &self.tag));
        }
        for value in [
            option_label(formats(self.kind), self.format),
            option_label(STATUSES, self.status),
            option_label(SEASONS, self.season),
            option_label(SORTS, self.sort),
        ]
        .into_iter()
        .flatten()
        {
            parts.push(value.into());
        }
        if self.minimum_score > 0 {
            parts.push(format!("{}%+", self.minimum_score));
        }
        if self.include_adult {
            parts.push(tr("history_includes_adult").into());
        }
        parts.join(" · ")
    }
}

fn option_label<T: PartialEq>(
    choices: &[(&'static str, Option<T>)],
    value: Option<T>,
) -> Option<&'static str> {
    let value = value?;
    choices
        .iter()
        .find_map(|(key, choice)| (choice.as_ref() == Some(&value)).then(|| tr(key)))
}

pub(in crate::yoru_frontend) fn recent_searches(cx: &Context) -> Vec<Criteria> {
    let allow_adult = cx.settings.borrow().enable_hentai;
    state_for(cx, Mode::Search)
        .borrow()
        .recent
        .iter()
        .filter(|criteria| {
            allow_adult || (!criteria.include_adult && criteria.genre != Some("Hentai"))
        })
        .cloned()
        .collect()
}

pub(in crate::yoru_frontend) fn clear_history(cx: &Context) {
    state_for(cx, Mode::Search).borrow_mut().recent.clear();
}

pub(in crate::yoru_frontend) fn restore_search(ui: &mut Ui, cx: &Context, mut criteria: Criteria) {
    criteria.normalize_adult(cx.settings.borrow().enable_hentai);
    let already_searching = cx.navigation.borrow().current() == Route::Search;
    {
        let state = state_for(cx, Mode::Search);
        let mut state = state.borrow_mut();
        state.set_draft(criteria);
        state.restore_requested = already_searching;
    }
    ui.blur();
    if !already_searching {
        cx.navigate(ui, Route::Search);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::yoru_frontend::catalog::browser::Order;

    #[test]
    fn history_deduplicates_normalized_criteria_and_bounds_entries() {
        let mut state = BrowserState::new(Criteria::for_mode(Mode::Search));
        for index in 0..10 {
            state.draft.query = format!("Title {index}");
            state.apply_search(false);
        }
        state.draft.query = " Title 4 ".into();
        state.apply_search(false);
        assert_eq!(state.recent.len(), HISTORY_LIMIT);
        assert_eq!(state.recent[0].query, "Title 4");
        assert_eq!(
            state
                .recent
                .iter()
                .filter(|criteria| criteria.query == "Title 4")
                .count(),
            1
        );
        state.draft.kind = MediaKind::Manga;
        state.apply_search(false);
        assert_eq!(state.recent[0].query, state.recent[1].query);
        assert_ne!(state.recent[0].kind, state.recent[1].kind);
    }

    #[test]
    fn restoring_history_replaces_the_full_draft_but_not_the_applied_search() {
        let original = Criteria::for_mode(Mode::Search);
        let mut state = BrowserState::new(original.clone());
        let mut historical = Criteria::feed(MediaKind::Manga, Order::Relevance, true);
        historical.query = "Berserk".into();
        historical.tag = "Dark Fantasy".into();
        historical.year = Some(1990);
        historical.minimum_score = 80;
        state.set_draft(historical.clone());
        assert!(state.draft == historical);
        assert_eq!(state.year_input, "1990");
        assert!(state.applied == original);
        assert!(state.recent.is_empty());
    }
}
