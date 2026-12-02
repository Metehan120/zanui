use std::cell::Cell;
use zanui::backend::settings::UiLanguage;

thread_local! {
    static LANGUAGE: Cell<UiLanguage> = const { Cell::new(UiLanguage::English) };
}

pub(super) fn language() -> UiLanguage {
    LANGUAGE.get()
}

// Scope translations to one app's UI pass, including detached egui panels.
pub(super) fn with_language<T>(language: UiLanguage, run: impl FnOnce() -> T) -> T {
    struct Reset(UiLanguage);
    impl Drop for Reset {
        fn drop(&mut self) {
            LANGUAGE.set(self.0);
        }
    }
    let _reset = Reset(LANGUAGE.replace(language));
    run()
}

pub(super) mod pack {
    include!(concat!(env!("OUT_DIR"), "/language_packs.rs"));
}

pub(super) fn language_name(language: UiLanguage) -> &'static str {
    match language {
        UiLanguage::English => pack::language_name!(en),
        UiLanguage::Turkish => pack::language_name!(tr),
        UiLanguage::Japanese => pack::language_name!(ja),
    }
}

macro_rules! tr {
    ($key:ident $(,)?) => {
        match $crate::frontend::i18n::language() {
            zanui::backend::settings::UiLanguage::English => $crate::frontend::i18n::pack::$key!(en),
            zanui::backend::settings::UiLanguage::Turkish => $crate::frontend::i18n::pack::$key!(tr),
            zanui::backend::settings::UiLanguage::Japanese => $crate::frontend::i18n::pack::$key!(ja),
        }
    };
    ($key:ident; $($args:tt)+) => {
        match $crate::frontend::i18n::language() {
            zanui::backend::settings::UiLanguage::English => format!($crate::frontend::i18n::pack::$key!(en), $($args)+),
            zanui::backend::settings::UiLanguage::Turkish => format!($crate::frontend::i18n::pack::$key!(tr), $($args)+),
            zanui::backend::settings::UiLanguage::Japanese => format!($crate::frontend::i18n::pack::$key!(ja), $($args)+),
        }
    };
}

pub(super) use tr;

pub(crate) const DEFAULT_WINDOW_TITLE: &str = pack::window_title!(en);

pub(super) fn window_title(locale: UiLanguage) -> &'static str {
    with_language(locale, || tr!(window_title))
}
