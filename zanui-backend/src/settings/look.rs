use std::collections::BTreeSet;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A choice that is saved by name. A name this version does not know reads as the default, so
/// that it cannot make the settings unreadable.
macro_rules! choice {
    ($(#[$meta:meta])* $name:ident { $($(#[$inner:meta])* $variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $name { $($(#[$inner])* $variant),+ }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$variant),+];

            fn name(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }

            fn parse(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|choice| choice.name() == name)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.name())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let name = String::deserialize(deserializer)?;
                Ok(Self::parse(&name).unwrap_or_default())
            }
        }
    };
}

choice! {
    /// The accent color used with a built-in theme.
    Accent {
        /// The theme's own.
        #[default]
        Theme => "theme",
        Blue => "blue",
        Purple => "purple",
        Pink => "pink",
        Red => "red",
        Orange => "orange",
        Yellow => "yellow",
        Green => "green",
        /// `Look::custom_accent`.
        Custom => "custom",
    }
}

choice! {
    CornerStyle {
        Sharp => "sharp",
        #[default]
        Soft => "soft",
        Round => "round",
    }
}

choice! {
    PosterSize {
        Small => "small",
        #[default]
        Medium => "medium",
        Large => "large",
    }
}

choice! {
    SidebarMode {
        #[default]
        Full => "full",
        /// Icons only.
        Icons => "icons",
        /// Icons that widen into the full sidebar while the mouse is over them.
        Hover => "hover",
    }
}

choice! {
    /// A page the app can start on. All but Home can be left out of the sidebar.
    Page {
        #[default]
        Home => "home",
        Discover => "discover",
        Search => "search",
        Characters => "characters",
        Studios => "studios",
        Calendar => "calendar",
        Library => "library",
        ManualLibrary => "manual_library",
        Statistics => "statistics",
    }
}

choice! {
    /// What is around the page while the reader is fullscreen.
    Backdrop {
        #[default]
        Black => "black",
        Gray => "gray",
        /// The theme's background.
        Theme => "theme",
    }
}

choice! {
    /// When the spoilers in a text are readable from the start.
    Spoilers {
        #[default]
        Hidden => "hidden",
        /// In what is about a title the user completed.
        Completed => "completed",
        Shown => "shown",
    }
}

/// More than AniList has.
const MAX_HIDDEN_GENRES: usize = 64;
const MAX_FONT_NAME: usize = 128;

/// How the app looks beyond the colors of its theme.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub accent: Accent,
    /// The color picked for `Accent::Custom`, kept while a preset is used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_accent: Option<[u8; 3]>,
    /// Pages of a title take their accent from its poster.
    pub artwork_accent: bool,
    pub corners: CornerStyle,
    /// An installed font family. Empty for the system's.
    pub font: String,
    pub poster_size: PosterSize,
    /// Cards fade out at the edges of a Home shelf. Only without glass pages.
    pub shelf_fades: bool,
    /// Home's top bar has the sidebar's color. Only without glass pages.
    pub solid_top_bar: bool,
    /// Dialogs, menus and notifications blur what is behind them. Only with glass pages.
    pub glass_dialogs: bool,
    /// The sidebar blurs the page it widens over. Only with glass pages.
    pub glass_sidebar: bool,
    /// A title in the library keeps two buttons for its cast and staff instead of one.
    pub separate_credits: bool,
    /// The cast and the staff share a button on every title page, whatever `separate_credits` says.
    pub merge_all_credits: bool,
    /// `zanui_theme.json` beside the settings decides the colors, corners, borders and font.
    pub theme_file: bool,
    pub sidebar: SidebarMode,
    #[serde(deserialize_with = "known_pages")]
    pub hidden_pages: BTreeSet<Page>,
    pub start_page: Page,
    /// Going back shows the top of a page instead of where it was left.
    pub back_to_top: bool,
    /// The reader's controls are a narrow rail of icons.
    pub reader_compact: bool,
    pub reader_backdrop: Backdrop,
    /// Clicking beside the middle of a fullscreen page does not turn it.
    pub reader_click_off: bool,
    /// The page number stays on a fullscreen page.
    pub reader_page_number: bool,
    /// The fullscreen controls were explained once.
    pub reader_tips_seen: bool,
    /// Whether providers may list adult titles. Needs `Settings::enable_hentai` too.
    pub provider_adult_titles: bool,
    /// Reading an online chapter leaves the library alone.
    pub online_progress_off: bool,
    /// Cards of titles in the library look different.
    pub library_marks: bool,
    pub spoilers: Spoilers,
    /// AniList's names of genres that only show up in a search by title.
    pub hidden_genres: BTreeSet<String>,
}

impl Look {
    pub(super) fn normalize(&mut self) {
        self.font = self.font.trim().chars().take(MAX_FONT_NAME).collect();
        self.hidden_pages.remove(&Page::Home);
        while self.hidden_genres.len() > MAX_HIDDEN_GENRES {
            self.hidden_genres.pop_last();
        }
    }
}

fn known_pages<'de, D: Deserializer<'de>>(deserializer: D) -> Result<BTreeSet<Page>, D::Error> {
    let names = Vec::<String>::deserialize(deserializer)?;
    Ok(names.iter().filter_map(|name| Page::parse(name)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    #[test]
    fn over_18_lasts_until_every_adult_setting_is_off() {
        let over_18 = |adult_content, provider_titles| {
            let mut settings = Settings {
                enable_hentai: adult_content,
                over_18: true,
                ..Settings::default()
            };
            settings.look.provider_adult_titles = provider_titles;
            settings.normalized().over_18
        };
        assert!(over_18(true, true));
        assert!(over_18(true, false));
        assert!(over_18(false, true));
        assert!(!over_18(false, false));
        // Turned on before ZanUI asked.
        let older: Settings = toml::from_str("enable_hentai = true").unwrap();
        assert!(older.normalized().over_18);
    }

    #[test]
    fn look_survives_saving_and_ignores_names_it_does_not_know() {
        let look = Look {
            accent: Accent::Custom,
            custom_accent: Some([40, 10, 120]),
            artwork_accent: true,
            corners: CornerStyle::Round,
            font: "DejaVu Serif".into(),
            poster_size: PosterSize::Large,
            shelf_fades: true,
            solid_top_bar: true,
            glass_dialogs: true,
            glass_sidebar: true,
            separate_credits: true,
            merge_all_credits: true,
            theme_file: true,
            back_to_top: true,
            sidebar: SidebarMode::Hover,
            hidden_pages: [Page::Studios, Page::Statistics].into(),
            start_page: Page::Library,
            reader_compact: true,
            reader_backdrop: Backdrop::Gray,
            reader_click_off: true,
            reader_page_number: true,
            reader_tips_seen: true,
            provider_adult_titles: true,
            online_progress_off: true,
            library_marks: true,
            spoilers: Spoilers::Completed,
            hidden_genres: ["Horror".into()].into(),
        };
        let settings = Settings {
            look: look.clone(),
            ..Settings::default()
        };
        let text = toml::to_string(&settings).unwrap();
        assert_eq!(toml::from_str::<Settings>(&text).unwrap().look, look);

        let mut newer: Look = toml::from_str(
            r#"accent = "ultraviolet"
               corners = "sharp"
               hidden_pages = ["home", "podcasts", "search"]
               start_page = "podcasts""#,
        )
        .unwrap();
        newer.normalize();
        assert_eq!(
            newer,
            Look {
                corners: CornerStyle::Sharp,
                hidden_pages: [Page::Search].into(),
                ..Look::default()
            }
        );
    }
}
