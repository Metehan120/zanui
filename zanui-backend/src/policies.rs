//! The current versions of the ToS and Privacy Policy, and what changed in each.

use std::{collections::BTreeMap, sync::LazyLock};

use serde::Deserialize;

const LATEST: &str = "https://zanuiapp.moe/policies.json";
/// The characters shown of a summary.
const SUMMARY: usize = 300;

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Policies {
    pub terms: Policy,
    pub privacy: Policy,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Policy {
    pub version: u32,
    /// Summaries by version, then by language.
    #[serde(default)]
    changes: BTreeMap<u32, BTreeMap<String, String>>,
}

impl Policy {
    /// What changed after version `seen`, in English where `language` is missing.
    pub fn changes_since(&self, seen: u32, language: &str) -> Vec<(u32, String)> {
        self.changes
            .iter()
            .filter(|(version, _)| (seen + 1..=self.version).contains(version))
            .filter_map(|(version, texts)| {
                let text = texts.get(language).or_else(|| texts.get("en"))?;
                let text = text.chars().filter(|char| !char.is_control());
                Some((*version, text.take(SUMMARY).collect()))
            })
            .collect()
    }
}

/// The file on the website as it was when this ZanUI was built, for when that can't be reached.
pub static BUILT_IN: LazyLock<Policies> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../website/policies.json"))
        .expect("website/policies.json is valid")
});

/// The policies on the website now.
pub async fn latest() -> Result<Policies, String> {
    let body = super::updates::get(LATEST).await?;
    serde_json::from_slice(&body).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_those_after_the_version_last_seen() {
        let policy: Policy = serde_json::from_str(
            r#"{"version": 3, "changes": {
                "2": {"en": "Two\n", "tr": "İki"},
                "3": {"en": "Three"},
                "4": {"en": "Not yet"}
            }}"#,
        )
        .unwrap();
        let changes = |seen, language| policy.changes_since(seen, language);
        assert_eq!(changes(1, "tr"), [(2, "İki".into()), (3, "Three".into())]);
        assert_eq!(changes(2, "en"), [(3, "Three".into())]);
        assert_eq!(changes(1, "en")[0].1, "Two");
        assert!(changes(3, "en").is_empty());
    }

    #[test]
    fn the_file_matches_the_pages() {
        for (policy, page) in [
            (&BUILT_IN.terms, include_str!("../../website/terms.html")),
            (
                &BUILT_IN.privacy,
                include_str!("../../website/privacy.html"),
            ),
        ] {
            let current = policy.version;
            assert!(page.contains(&format!(">Version {current}. Last updated ")));
            let versions: Vec<_> = policy.changes.keys().copied().collect();
            assert_eq!(versions, (2..=current).collect::<Vec<_>>());
            for (version, texts) in &policy.changes {
                assert!(
                    ["en", "tr", "ja"]
                        .iter()
                        .all(|&tag| texts.contains_key(tag))
                );
                let row = page
                    .lines()
                    .find(|line| line.contains(&format!("<dt>Version {version}</dt>")))
                    .expect("the version is in the history");
                assert!(row.contains(&format!(". {}</dd>", texts["en"])));
            }
        }
    }
}
