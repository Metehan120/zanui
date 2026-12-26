use crate::title_matching::TypoQuery;
use zanui::backend::library::Entry;

pub(super) struct TitleQuery {
    text: String,
    typo: Option<TypoQuery>,
}

impl TitleQuery {
    pub(super) fn new(input: &str) -> Self {
        let text = input.trim().to_lowercase();
        let typo = TypoQuery::new(&text);
        Self { text, typo }
    }

    fn rank(&self, entry: &Entry) -> Option<usize> {
        if self.text.is_empty() {
            return Some(0);
        }
        let mut best = None;
        for title in [
            Some(entry.title.as_str()),
            entry.title_english.as_deref(),
            entry.title_romaji.as_deref(),
            entry.title_native.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            let key = title.to_lowercase();
            if key.contains(&self.text) {
                return Some(0);
            }
            if let Some(distance) = self.typo.as_ref().and_then(|typo| typo.distance(&key)) {
                best = Some(best.map_or(distance, |old: usize| old.min(distance)));
            }
        }
        best
    }

    pub(super) fn ranked<'a>(&self, entries: impl Iterator<Item = &'a Entry>) -> Vec<&'a Entry> {
        let mut matching: Vec<_> = entries
            .filter_map(|entry| Some((self.rank(entry)?, entry)))
            .collect();
        // Preserve caller ordering for equally good matches.
        matching.sort_by_key(|&(rank, _)| rank);
        matching.into_iter().map(|(_, entry)| entry).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::cache::AnimePage;

    #[test]
    fn matches_all_stored_aliases_and_orders_literal_before_typos() {
        let alias = Entry::from_page(&AnimePage {
            title: "Neighbor".into(),
            title_english: Some("My Neighbor Totoro".into()),
            title_romaji: Some("Tonari no Totoro".into()),
            title_native: Some("となりのトトロ".into()),
            ..Default::default()
        });
        let exact = Entry::from_page(&AnimePage {
            title: "Totroo Stories".into(),
            ..Default::default()
        });
        for (query, expected) in [
            ("  NEIGHBr ", Some(1)),
            ("my neighbor", Some(0)),
            ("tonrai", Some(1)),
            ("となり", Some(0)),
            ("totroo", Some(1)),
            ("tro", None),
            ("not related", None),
        ] {
            assert_eq!(TitleQuery::new(query).rank(&alias), expected, "{query}");
        }
        let ranked = TitleQuery::new("Totroo").ranked([&alias, &exact].into_iter());
        assert_eq!(
            ranked
                .iter()
                .map(|entry| entry.title.as_str())
                .collect::<Vec<_>>(),
            ["Totroo Stories", "Neighbor"]
        );
    }
}
