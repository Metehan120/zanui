use std::{collections::HashSet, hash::Hash};

/// Keep existing rows and append the first occurrence of each new ID, in order.
pub(super) fn append_unique_by<T, U, K: Eq + Hash>(
    items: &mut Vec<T>,
    incoming: Vec<U>,
    existing_key: impl FnMut(&T) -> K,
    mut incoming_key: impl FnMut(&U) -> K,
    convert: impl FnMut(U) -> T,
) {
    if incoming.is_empty() {
        return;
    }
    let mut seen = HashSet::with_capacity(items.len() + incoming.len());
    seen.extend(items.iter().map(existing_key));
    items.extend(
        incoming
            .into_iter()
            .filter(|item| seen.insert(incoming_key(item)))
            .map(convert),
    );
}

/// Refresh the speculative suffix without promoting any of it to the confirmed prefix.
pub(super) fn stage_cached_append<T: Clone>(items: &mut Vec<T>, preview_base: &mut Option<Vec<T>>) {
    if let Some(base) = preview_base {
        items.clone_from(base);
    } else {
        *preview_base = Some(items.clone());
    }
}

/// Discard a speculative suffix on success; failures leave the preview and its base intact.
pub(super) fn prepare_final_merge<T>(
    items: &mut Vec<T>,
    preview_base: &mut Option<Vec<T>>,
    replace: bool,
) {
    if replace {
        items.clear();
        *preview_base = None;
    } else if let Some(base) = preview_base.take() {
        *items = base;
    }
}
