//! Explicit UI keys backed by the same embedded language packs as egui.

use std::{cell::Cell, collections::HashMap, sync::OnceLock};
use zanui::backend::settings::UiLanguage;

type Pack = HashMap<String, String>;

thread_local! {
    static LANGUAGE: Cell<UiLanguage> = const { Cell::new(UiLanguage::English) };
}

/// Set the language before building or remounting retained widgets.
pub(super) fn apply(language: UiLanguage) -> bool {
    LANGUAGE.replace(language) != language
}

fn pack(language: UiLanguage) -> &'static Pack {
    static ENGLISH: OnceLock<Pack> = OnceLock::new();
    static TURKISH: OnceLock<Pack> = OnceLock::new();
    static JAPANESE: OnceLock<Pack> = OnceLock::new();

    let (pack, source) = match language {
        UiLanguage::English => (&ENGLISH, include_str!("../../languages/en.language")),
        UiLanguage::Turkish => (&TURKISH, include_str!("../../languages/tr.language")),
        UiLanguage::Japanese => (&JAPANESE, include_str!("../../languages/ja.language")),
    };
    pack.get_or_init(|| serde_json::from_str(source).expect("build validated the language packs"))
}

/// Look up a pack key, not the English caption or text from application data.
pub(super) fn tr(key: &'static str) -> &'static str {
    translate(LANGUAGE.get(), key)
}

pub(super) fn translate(language: UiLanguage, key: &'static str) -> &'static str {
    pack(language)
        .get(key)
        .or_else(|| pack(UiLanguage::English).get(key))
        .map_or(key, String::as_str)
}

pub(super) fn language_name(language: UiLanguage) -> &'static str {
    translate(language, "language_name")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_changes_update_explicit_keys() {
        assert_eq!(tr("interface_language"), "Interface language");
        assert!(apply(UiLanguage::Turkish));
        assert_eq!(tr("interface_language"), "Arayüz dili");
        assert!(!apply(UiLanguage::Turkish));
        assert!(apply(UiLanguage::Japanese));
        assert_eq!(tr("interface_language"), "表示言語");
        assert!(apply(UiLanguage::English));
        assert_eq!(tr("interface_language"), "Interface language");
    }

    #[test]
    fn language_choices_display_endonyms() {
        assert_eq!(
            UiLanguage::ALL.map(language_name),
            ["English", "Türkçe", "日本語"]
        );
    }
}
