//! Library filtering and deterministic ordering.

use crate::frontend::i18n::tr;
use std::sync::Arc;
use zanui::backend::{
    cache::MediaKind,
    library::{Library, ListStatus},
    settings::TitleLanguage,
};

use super::{
    CollectionUi,
    metadata::{recorded_progress, recorded_volumes, title, valid_score},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Sort {
    #[default]
    Title,
    Recent,
    Score,
    Progress,
    Volumes,
}

impl Sort {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Title => tr!(title_a_z),
            Self::Recent => tr!(recently_updated),
            Self::Score => tr!(highest_score),
            Self::Progress => tr!(most_episodes_chapters),
            Self::Volumes => tr!(most_volumes_read),
        }
    }
}

pub(super) struct IndexCache {
    media_kind: Option<MediaKind>,
    status: Option<ListStatus>,
    search: String,
    favorites_only: bool,
    sort: Sort,
    language: TitleLanguage,
    indices: Arc<Vec<usize>>,
}

impl CollectionUi {
    pub(in crate::frontend) fn invalidate_index_cache(&mut self) {
        self.index_cache = None;
        self.custom_lists.invalidate_title_cache();
    }

    pub(super) fn cached_indices(
        &mut self,
        library: &Library,
        language: TitleLanguage,
    ) -> Arc<Vec<usize>> {
        if let Some(cache) = &self.index_cache
            && cache.media_kind == self.media_kind
            && cache.status == self.status
            && cache.search == self.search
            && cache.favorites_only == self.favorites_only
            && cache.sort == self.sort
            && cache.language == language
        {
            return Arc::clone(&cache.indices);
        }

        let indices = Arc::new(self.filtered_indices(library, language));
        self.index_cache = Some(IndexCache {
            media_kind: self.media_kind,
            status: self.status,
            search: self.search.clone(),
            favorites_only: self.favorites_only,
            sort: self.sort,
            language,
            indices: Arc::clone(&indices),
        });
        indices
    }
    pub(super) fn has_filters(&self) -> bool {
        self.media_kind.is_some()
            || self.status.is_some()
            || !self.search.is_empty()
            || self.favorites_only
    }

    pub(super) fn clear_filters(&mut self) {
        self.media_kind = None;
        self.status = None;
        self.search.clear();
        self.favorites_only = false;
    }

    pub(super) fn filtered_indices(
        &self,
        library: &Library,
        language: TitleLanguage,
    ) -> Vec<usize> {
        let query = crate::frontend::title_match::TitleQuery::new(&self.search);
        let mut indices: Vec<_> = library
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                self.media_kind.is_none_or(|kind| kind == entry.media_kind)
                    && self.status.is_none_or(|status| status == entry.status)
                    && (!self.favorites_only || entry.favorite)
                    && query.entry_rank(entry).is_some()
            })
            .map(|(index, _)| index)
            .collect();
        indices.sort_by_cached_key(|&index| {
            let entry = &library.entries[index];
            (title(entry, language).to_lowercase(), entry.media_id)
        });
        // Stable sorts keep title/ID as deterministic tie-breakers.
        match self.sort {
            Sort::Title => {}
            Sort::Recent => {
                indices.sort_by_key(|&i| std::cmp::Reverse(library.entries[i].updated_at))
            }
            Sort::Score => indices.sort_by(|&a, &b| {
                valid_score(library.entries[b].score)
                    .total_cmp(&valid_score(library.entries[a].score))
            }),
            Sort::Progress => {
                indices.sort_by_key(|&i| std::cmp::Reverse(recorded_progress(&library.entries[i])))
            }
            Sort::Volumes => {
                indices.sort_by_key(|&i| std::cmp::Reverse(recorded_volumes(&library.entries[i])))
            }
        }
        indices
    }
}
