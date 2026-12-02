//! Named destinations for the Quick Switcher. Scroll anchors belong to the page that renders them.
use super::{View, Zanui, data::BrowseMedia, i18n::tr, navigation};
use eframe::egui;
use zanui::backend::settings::UiLanguage;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsCategory {
    Appearance,
    Content,
    MangaProviders,
    Shortcuts,
    Notifications,
    StorageNetwork,
    Advanced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Jump {
    Spotlight,
    ContinueWatching,
    ContinueReading,
    Trending,
    Popular,
    Upcoming,
    HomeRecommendations,
    AiringCalendar,
    DiscoverFilters,
    SearchFilters,
    RecentSearches,
    StatisticsGenres,
    AccountSync,
    DetailStory,
    DetailRelations,
    DetailRecommendations,
    Settings(SettingsCategory),
}

const TARGETS: &[Jump] = &[
    Jump::Spotlight,
    Jump::ContinueWatching,
    Jump::ContinueReading,
    Jump::Trending,
    Jump::Popular,
    Jump::Upcoming,
    Jump::HomeRecommendations,
    Jump::AiringCalendar,
    Jump::DiscoverFilters,
    Jump::SearchFilters,
    Jump::RecentSearches,
    Jump::StatisticsGenres,
    Jump::AccountSync,
    Jump::DetailStory,
    Jump::DetailRelations,
    Jump::DetailRecommendations,
    Jump::Settings(SettingsCategory::Appearance),
    Jump::Settings(SettingsCategory::Content),
    Jump::Settings(SettingsCategory::MangaProviders),
    Jump::Settings(SettingsCategory::Shortcuts),
    Jump::Settings(SettingsCategory::Notifications),
    Jump::Settings(SettingsCategory::StorageNetwork),
    Jump::Settings(SettingsCategory::Advanced),
];

impl Jump {
    pub(super) fn view(self) -> View {
        match self {
            Self::Spotlight
            | Self::ContinueWatching
            | Self::ContinueReading
            | Self::Trending
            | Self::Popular
            | Self::Upcoming
            | Self::HomeRecommendations
            | Self::AiringCalendar => View::Home,
            Self::DiscoverFilters => View::Discover,
            Self::SearchFilters | Self::RecentSearches => View::Search,
            Self::StatisticsGenres => View::Statistics,
            Self::AccountSync => View::Account,
            Self::DetailStory | Self::DetailRelations | Self::DetailRecommendations => View::Detail,
            Self::Settings(_) => View::Settings,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Spotlight => tr!(in_the_spotlight),
            Self::ContinueWatching => tr!(quick_switcher_continue_watching),
            Self::ContinueReading => tr!(continue_reading),
            Self::Trending => tr!(feed_trending),
            Self::Popular => tr!(feed_popular),
            Self::Upcoming => tr!(feed_upcoming),
            Self::HomeRecommendations => tr!(recommended_for_you),
            Self::AiringCalendar => tr!(week_heading),
            Self::DiscoverFilters | Self::SearchFilters => tr!(filters),
            Self::RecentSearches => tr!(recent_searches),
            Self::StatisticsGenres => tr!(your_favorite_worlds),
            Self::AccountSync => tr!(list_synchronization),
            Self::DetailStory => tr!(the_story),
            Self::DetailRelations => tr!(prequels_sequels),
            Self::DetailRecommendations => tr!(you_might_also_like),
            Self::Settings(category) => match category {
                SettingsCategory::Appearance => tr!(appearance),
                SettingsCategory::Content => tr!(content),
                SettingsCategory::MangaProviders => tr!(manga_providers),
                SettingsCategory::Shortcuts => tr!(shortcuts),
                SettingsCategory::Notifications => tr!(notifications),
                SettingsCategory::StorageNetwork => tr!(storage_network),
                SettingsCategory::Advanced => tr!(advanced),
            },
        }
    }

    fn aliases(self) -> &'static str {
        match self {
            Self::Upcoming => "upcoming",
            Self::AiringCalendar => "schedule",
            Self::DiscoverFilters => "discover filters saved filters presets",
            Self::SearchFilters => "search filters",
            Self::RecentSearches => "search history",
            Self::StatisticsGenres => "genre statistics",
            Self::AccountSync => "account sync",
            Self::DetailStory => "synopsis description",
            Self::DetailRelations => "relations related titles franchise",
            Self::HomeRecommendations | Self::DetailRecommendations => "recommendations",
            Self::Settings(SettingsCategory::Appearance) => "theme language interface",
            Self::Settings(SettingsCategory::Shortcuts) => "keyboard shortcuts hotkeys keybindings",
            Self::Settings(SettingsCategory::StorageNetwork) => "cache storage network",
            Self::Settings(SettingsCategory::Advanced) => "backups diagnostics",
            _ => "",
        }
    }

    fn breadcrumb(self) -> String {
        format!("{} › {}", navigation::label(self.view()), self.label())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct JumpSource {
    view: View,
    available: u32,
}

impl JumpSource {
    pub(super) fn matching(self, input: &str) -> Vec<(Jump, String)> {
        let query = input.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let mut matches: Vec<_> = TARGETS
            .iter()
            .copied()
            .enumerate()
            .filter_map(|(index, target)| {
                if self.available & (1 << index) == 0 {
                    return None;
                }
                let matches = |label: &str, page: &str| {
                    let label = label.to_lowercase();
                    label.contains(&query)
                        || (query.contains(' ')
                            && format!("{} {label}", page.to_lowercase()).contains(&query))
                };
                let page = target.view();
                (matches(target.label(), navigation::label(page))
                    || target.aliases().contains(&query)
                    || super::i18n::with_language(UiLanguage::English, || {
                        matches(target.label(), navigation::label(page))
                    }))
                .then(|| (target, target.breadcrumb()))
            })
            .collect();
        matches.sort_by_key(|(target, _)| target.view() != self.view);
        matches
    }
}

fn id() -> egui::Id {
    egui::Id::unique("quick-switcher-section-jump")
}

pub(super) fn pending(ctx: &egui::Context) -> Option<Jump> {
    ctx.data(|data| data.get_temp(id()))
}

pub(super) fn clear(ctx: &egui::Context) {
    ctx.data_mut(|data| data.remove::<Jump>(id()));
}

pub(super) fn anchor(ui: &egui::Ui, target: Jump) {
    if pending(ui.ctx()) == Some(target) {
        clear(ui.ctx());
        if super::widgets::reduced_motion(ui.ctx()) {
            ui.scroll_to_cursor_animation(
                Some(egui::Align::Min),
                egui::style::ScrollAnimation::none(),
            );
        } else {
            ui.scroll_to_cursor(Some(egui::Align::Min));
        }
    }
}

impl Zanui {
    pub(super) fn jump_source(&self) -> JumpSource {
        let mut available = 0;
        for (index, target) in TARGETS.iter().copied().enumerate() {
            if self.jump_available(target) {
                available |= 1 << index;
            }
        }
        JumpSource {
            view: self.view,
            available,
        }
    }

    fn jump_available(&self, target: Jump) -> bool {
        match target.view() {
            View::Home => self.home_jump_available(target),
            View::Detail => self.detail_jump_available(target),
            View::Statistics => self.workspace.ready && !self.workspace.library.entries.is_empty(),

            View::Account => self.workspace.account_sync_visible(),
            View::Search if target == Jump::RecentSearches => !self.recent_searches.is_empty(),
            _ => true,
        }
    }

    pub(super) fn jump_to(&mut self, ctx: &egui::Context, target: Jump) {
        if !self.jump_available(target) {
            return;
        }
        let view = target.view();
        if self.view != view {
            self.navigate(ctx, view);
        }
        let media = match target {
            Jump::ContinueWatching | Jump::HomeRecommendations => Some(BrowseMedia::Anime),
            Jump::ContinueReading => Some(BrowseMedia::Manga),
            _ => None,
        };
        if let Some(media) = media {
            self.set_home_media(ctx, media);
        }
        ctx.data_mut(|data| data.insert_temp(id(), target));
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn jump_matches_current_page_first_and_hides_unavailable_sections() {
        let mut app = Zanui::empty(Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        ));
        app.view = View::Search;
        let source = app.jump_source();
        let find = |query| {
            source
                .matching(query)
                .into_iter()
                .map(|(target, _)| target)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            find("filters"),
            [Jump::SearchFilters, Jump::DiscoverFilters]
        );
        assert!(find("recent searches").is_empty());
        assert!(find("continue reading").is_empty());
        assert!(find("synopsis").is_empty());
        assert!(find("  ").is_empty());
        assert_eq!(
            super::super::i18n::with_language(UiLanguage::Japanese, || find("keyboard shortcuts")),
            [Jump::Settings(SettingsCategory::Shortcuts)]
        );

        let ctx = egui::Context::default();
        app.open_full(
            &ctx,
            Arc::new(zanui::backend::cache::AnimePage {
                id: 42,
                ..Default::default()
            }),
        );
        assert_eq!(
            app.jump_source().matching("recommendations")[0].0,
            Jump::DetailRecommendations
        );
    }

    #[test]
    fn settings_jump_selects_the_requested_category() {
        let mut app = Zanui::empty(Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        ));
        let ctx = egui::Context::default();
        let target = Jump::Settings(SettingsCategory::MangaProviders);
        app.jump_to(&ctx, target);
        assert_eq!(app.view, View::Settings);
        assert_eq!(pending(&ctx), Some(target));
        let mut category = None;
        super::super::tests::run_ui(&ctx, Default::default(), |ui| {
            app.workspace.settings(ui, None);
            category =
                ui.data(|data| data.get_temp::<usize>(ui.make_persistent_id("settings-category")));
        });
        assert_eq!(category, Some(6));
        assert_eq!(pending(&ctx), None);
    }
}
