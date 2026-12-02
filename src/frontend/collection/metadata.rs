//! Shared title, navigation metadata and recorded-value helpers.

use zanui::backend::{
    cache::MediaKind,
    library::{Entry, Library, ListStatus},
    settings::TitleLanguage,
};

pub(in crate::frontend) fn title(entry: &Entry, language: TitleLanguage) -> &str {
    language.select(
        &entry.title,
        entry.title_english.as_deref(),
        entry.title_romaji.as_deref(),
        entry.title_native.as_deref(),
    )
}

#[cfg(test)]
pub(super) fn status_counts(library: &Library) -> [usize; 6] {
    status_counts_for(library, None)
}

pub(super) fn status_counts_for(library: &Library, kind: Option<MediaKind>) -> [usize; 6] {
    let mut counts = [0; 6];
    for entry in library
        .entries
        .iter()
        .filter(|entry| kind.is_none_or(|kind| entry.media_kind == kind))
    {
        if let Some(index) = status_index(entry.status) {
            counts[index] += 1;
        }
    }
    counts
}

pub(super) fn status_index(status: ListStatus) -> Option<usize> {
    ListStatus::ALL
        .iter()
        .position(|candidate| *candidate == status)
}

pub(super) fn recorded_progress(entry: &Entry) -> u32 {
    entry
        .progress_total()
        .filter(|n| *n > 0)
        .map_or(entry.progress, |total| entry.progress.min(total))
}

pub(super) fn recorded_volumes(entry: &Entry) -> u32 {
    if !entry.is_manga() {
        return 0;
    }
    entry
        .volumes
        .filter(|n| *n > 0)
        .map_or(entry.volume_progress, |total| {
            entry.volume_progress.min(total)
        })
}

pub(super) fn status_label(status: ListStatus, kind: Option<MediaKind>) -> &'static str {
    crate::frontend::data::library_status_label(status, kind)
}

pub(super) fn valid_score(score: f32) -> f32 {
    if score.is_finite() && (0.0..=10.0).contains(&score) {
        score
    } else {
        0.0
    }
}
