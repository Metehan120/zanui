//! Explicit UI keys backed by the same embedded language packs as egui.

use std::{collections::HashMap, sync::OnceLock};
use zanui::backend::settings::UiLanguage;

type Pack = HashMap<String, String>;

// Storage and network work runs on worker threads, so the language is process-wide. Tests run
// in parallel and some switch languages, so there each test thread keeps its own.
#[cfg(not(test))]
mod current {
    use super::UiLanguage;
    use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

    static LANGUAGE: AtomicU8 = AtomicU8::new(0);

    pub(super) fn get() -> UiLanguage {
        UiLanguage::ALL[usize::from(LANGUAGE.load(Relaxed)).min(UiLanguage::ALL.len() - 1)]
    }

    pub(super) fn replace(language: UiLanguage) -> UiLanguage {
        let index = UiLanguage::ALL
            .iter()
            .position(|l| *l == language)
            .unwrap_or(0);
        let previous = LANGUAGE.swap(index as u8, Relaxed);
        UiLanguage::ALL[usize::from(previous).min(UiLanguage::ALL.len() - 1)]
    }
}

#[cfg(test)]
mod current {
    use super::UiLanguage;
    use std::cell::Cell;

    thread_local! {
        static LANGUAGE: Cell<UiLanguage> = const { Cell::new(UiLanguage::English) };
    }

    pub(super) fn get() -> UiLanguage {
        LANGUAGE.get()
    }

    pub(super) fn replace(language: UiLanguage) -> UiLanguage {
        LANGUAGE.replace(language)
    }
}

/// Set the language before building or remounting retained widgets.
pub(super) fn apply(language: UiLanguage) -> bool {
    current::replace(language) != language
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
    translate(current::get(), key)
}

pub(super) fn translate(language: UiLanguage, key: &'static str) -> &'static str {
    pack(language)
        .get(key)
        .or_else(|| pack(UiLanguage::English).get(key))
        .map_or(key, String::as_str)
}

/// Fill positional `{}` placeholders, or indexed `{0}`/`{1}` ones, of a pack template.
pub(super) fn fill(template: &str, values: &[&str]) -> String {
    if template.contains("{0}") {
        return values
            .iter()
            .enumerate()
            .fold(template.to_owned(), |out, (at, value)| {
                out.replace(&format!("{{{at}}}"), value)
            });
    }
    let mut out = String::new();
    let mut values = values.iter();
    let mut rest = template;
    while let Some(at) = rest.find("{}") {
        out.push_str(&rest[..at]);
        out.push_str(values.next().copied().unwrap_or_default());
        rest = &rest[at + 2..];
    }
    out.push_str(rest);
    out
}

/// Full month name for a zero-based month.
pub(super) fn month_long(month0: u32) -> &'static str {
    const KEYS: [&str; 12] = [
        "calendar_january",
        "calendar_february",
        "calendar_march",
        "calendar_april",
        "calendar_may",
        "calendar_june",
        "calendar_july",
        "calendar_august",
        "calendar_september",
        "calendar_october",
        "calendar_november",
        "calendar_december",
    ];
    tr(KEYS[month0 as usize % 12])
}

pub(super) fn month_short(month0: u32) -> &'static str {
    const KEYS: [&str; 12] = [
        "month_short_1",
        "month_short_2",
        "month_short_3",
        "month_short_4",
        "month_short_5",
        "month_short_6",
        "month_short_7",
        "month_short_8",
        "month_short_9",
        "month_short_10",
        "month_short_11",
        "month_short_12",
    ];
    tr(KEYS[month0 as usize % 12])
}

pub(super) fn weekday_short(day: chrono::Weekday) -> &'static str {
    tr(match day {
        chrono::Weekday::Mon => "week_mon",
        chrono::Weekday::Tue => "week_tue",
        chrono::Weekday::Wed => "week_wed",
        chrono::Weekday::Thu => "week_thu",
        chrono::Weekday::Fri => "week_fri",
        chrono::Weekday::Sat => "week_sat",
        chrono::Weekday::Sun => "week_sun",
    })
}

pub(super) fn weekday_long(day: chrono::Weekday) -> &'static str {
    tr(match day {
        chrono::Weekday::Mon => "calendar_weekday_monday",
        chrono::Weekday::Tue => "calendar_weekday_tuesday",
        chrono::Weekday::Wed => "calendar_weekday_wednesday",
        chrono::Weekday::Thu => "calendar_weekday_thursday",
        chrono::Weekday::Fri => "calendar_weekday_friday",
        chrono::Weekday::Sat => "calendar_weekday_saturday",
        chrono::Weekday::Sun => "calendar_weekday_sunday",
    })
}

/// Translate an AniList genre for display; the English name stays the filter and API value.
pub(super) fn genre_name(genre: &str) -> &str {
    tr(match genre {
        "Action" => "genre_action",
        "Adventure" => "genre_adventure",
        "Comedy" => "genre_comedy",
        "Drama" => "genre_drama",
        "Ecchi" => "genre_ecchi",
        "Fantasy" => "genre_fantasy",
        "Hentai" => "genre_hentai",
        "Horror" => "genre_horror",
        "Mahou Shoujo" => "genre_magical_girl",
        "Mecha" => "genre_mecha",
        "Music" => "music",
        "Mystery" => "genre_mystery",
        "Psychological" => "genre_psychological",
        "Romance" => "genre_romance",
        "Sci-Fi" => "genre_scifi",
        "Slice of Life" => "genre_slice_of_life",
        "Sports" => "genre_sports",
        "Supernatural" => "genre_supernatural",
        "Thriller" => "genre_thriller",
        _ => return genre,
    })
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
