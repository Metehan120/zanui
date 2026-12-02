use super::super::i18n::tr;
use anilist_moe::{
    endpoints::media::FetchMediaOptions,
    enums::media::{MediaFormat, MediaSeason, MediaSort, MediaStatus},
};

use super::BrowseMedia;

use zanui::backend::{
    anilist::{ANILIST_CLIENT, RelationKind},
    cache::{
        SearchPage,
        storage::{CACHE_TTL, SEARCH_CACHE_TTL},
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Feed {
    #[default]
    Trending,
    Popular,
    TopRated,
    Upcoming,
}

impl Feed {
    pub const ALL: [Self; 4] = [
        Self::Trending,
        Self::Popular,
        Self::TopRated,
        Self::Upcoming,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Trending => tr!(feed_trending),
            Self::Popular => tr!(feed_popular),
            Self::TopRated => tr!(feed_top_rated),
            Self::Upcoming => tr!(feed_upcoming),
        }
    }

    pub fn sort(self) -> MediaSort {
        match self {
            Self::Trending => MediaSort::TrendingDesc,
            Self::TopRated => MediaSort::ScoreDesc,
            Self::Popular | Self::Upcoming => MediaSort::PopularityDesc,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchSpec {
    pub media: BrowseMedia,
    pub query: String,
    pub genre: String,
    pub tag: String,
    pub format: Option<MediaFormat>,
    pub status: Option<MediaStatus>,
    pub season: Option<MediaSeason>,
    pub year: Option<i32>,
    pub sort: MediaSort,
    pub minimum_score: i32,
    pub include_adult: bool,
}

impl Default for SearchSpec {
    fn default() -> Self {
        Self {
            media: BrowseMedia::Anime,
            query: String::new(),
            genre: String::new(),
            tag: String::new(),
            format: None,
            status: None,
            season: None,
            year: None,
            sort: MediaSort::SearchMatch,
            minimum_score: 0,
            include_adult: false,
        }
    }
}

impl From<&str> for SearchSpec {
    fn from(query: &str) -> Self {
        Self {
            query: query.into(),
            ..Default::default()
        }
    }
}

impl SearchSpec {
    pub fn for_media(media: BrowseMedia) -> Self {
        Self {
            media,
            ..Self::default()
        }
    }

    pub fn set_media(&mut self, media: BrowseMedia) {
        self.media = media;
        self.format = media.format(self.format);
        self.sort = media.sort(self.sort);
        if media == BrowseMedia::Manga {
            self.season = None;
        }
    }

    pub fn disable_adult(&mut self) {
        self.include_adult = false;
        if self.genre == "Hentai" {
            self.genre.clear();
        }
    }

    pub fn options(mut self, page: i32) -> FetchMediaOptions<'static> {
        self.set_media(self.media);
        let has_query = !self.query.trim().is_empty();
        let sort = if !has_query && self.sort == MediaSort::SearchMatch {
            MediaSort::PopularityDesc
        } else {
            self.sort
        };
        let mut options = FetchMediaOptions {
            search: has_query.then(|| self.query.trim().to_owned().into()),
            media_type: Some(self.media.media_type()),
            genre: (!self.genre.is_empty()).then(|| self.genre.into()),
            tag: (!self.tag.trim().is_empty()).then(|| self.tag.trim().to_owned().into()),
            format: self.format,
            status: self.status,
            season: self.season,
            sort: Some(vec![sort].into()),
            average_score_greater: (self.minimum_score > 0).then_some(self.minimum_score - 1),
            is_adult: (!self.include_adult).then_some(false),
            page: Some(page),
            per_page: Some(24),
            ..Default::default()
        };
        self.media.apply_year(&mut options, self.year);
        options
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrowseFilters {
    pub media: BrowseMedia,
    pub format: Option<MediaFormat>,
    pub status: Option<MediaStatus>,
    pub sort: Option<MediaSort>,
    pub minimum_score: i32,
}

impl BrowseFilters {
    pub fn for_media(media: BrowseMedia) -> Self {
        Self {
            media,
            ..Self::default()
        }
    }

    pub fn set_media(&mut self, media: BrowseMedia) {
        self.media = media;
        self.format = media.format(self.format);
        self.sort = self.sort.map(|sort| media.sort(sort));
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Browse {
        feed: Feed,
        filters: BrowseFilters,
        genre: Option<String>,
        season: Option<MediaSeason>,
        year: Option<i32>,
        include_adult: bool,
    },
    Search(SearchSpec),
    Recommendations {
        id: u32,
        include_adult: bool,
    },
    Related {
        id: u32,
        kind: RelationKind,
        include_adult: bool,
    },
}

impl Request {
    /// Browse/search requests carry explicit media; ID-based requests remain neutral.
    pub fn media(&self) -> Option<BrowseMedia> {
        match self {
            Self::Browse { filters, .. } => Some(filters.media),
            Self::Search(spec) => Some(spec.media),
            Self::Recommendations { .. } | Self::Related { .. } => None,
        }
    }

    pub fn adult_allowed(mut self, allowed: bool) -> Self {
        if !allowed {
            match &mut self {
                Self::Search(spec) => spec.disable_adult(),
                Self::Recommendations { include_adult, .. }
                | Self::Related { include_adult, .. } => *include_adult = false,
                Self::Browse {
                    genre,
                    include_adult,
                    ..
                } => {
                    *include_adult = false;
                    if genre.as_deref() == Some("Hentai") {
                        *genre = None;
                    }
                }
            }
        }
        self
    }

    pub fn feed(feed: Feed) -> Self {
        Self::feed_for(feed, BrowseMedia::Anime)
    }

    pub fn feed_for(feed: Feed, media: BrowseMedia) -> Self {
        Self::Browse {
            feed,
            filters: BrowseFilters::for_media(media),
            genre: None,
            season: None,
            year: None,
            include_adult: false,
        }
    }

    pub fn cache_ttl(&self) -> std::time::Duration {
        match self {
            Self::Search(search) if !search.query.trim().is_empty() => SEARCH_CACHE_TTL,
            Self::Search(_) => CACHE_TTL,
            Self::Browse { .. } | Self::Recommendations { .. } | Self::Related { .. } => CACHE_TTL,
        }
    }

    /// Cache-only preview; expired records remain usable while load revalidates.
    pub async fn cached(self, page: i32) -> Option<SearchPage> {
        match self {
            Self::Related {
                id,
                kind,
                include_adult,
            } => {
                ANILIST_CLIENT
                    .cached_related_anime(id, kind, include_adult)
                    .await
            }
            Self::Recommendations { id, include_adult } => {
                ANILIST_CLIENT
                    .cached_recommendations(id, page, include_adult)
                    .await
            }
            request => ANILIST_CLIENT.cached_media(&request.options(page)).await,
        }
    }

    pub async fn load(self, page: i32) -> Result<SearchPage, String> {
        if let Self::Related {
            id,
            kind,
            include_adult,
        } = self
        {
            return ANILIST_CLIENT
                .related_anime(id, kind, include_adult)
                .await
                .map_err(|error| error.to_string());
        }
        if let Self::Recommendations { id, include_adult } = self {
            return ANILIST_CLIENT
                .recommendations(id, page, include_adult)
                .await
                .map_err(|error| error.to_string());
        }
        ANILIST_CLIENT
            .fetch_media(&self.options(page))
            .await
            .map_err(|error| error.to_string())
    }

    /// Force a public browse/search page without invalidating unrelated queries.
    pub async fn refresh(self, page: i32) -> Result<SearchPage, String> {
        match self {
            Self::Browse { .. } | Self::Search(_) => ANILIST_CLIENT
                .refresh_media(&self.options(page))
                .await
                .map_err(|error| error.to_string()),
            request => request.load(page).await,
        }
    }

    pub(super) fn options(self, page: i32) -> FetchMediaOptions<'static> {
        if let Self::Search(search) = self {
            return search.options(page);
        }
        let Self::Browse {
            feed,
            filters,
            genre,
            season,
            year,
            include_adult,
        } = self
        else {
            unreachable!("search was handled above")
        };
        let media = filters.media;
        let mut options = FetchMediaOptions {
            media_type: Some(media.media_type()),
            sort: Some(vec![media.sort(filters.sort.unwrap_or_else(|| feed.sort()))].into()),
            status: if feed == Feed::Upcoming {
                Some(MediaStatus::NotYetReleased)
            } else {
                filters.status
            },
            format: media.format(filters.format),
            average_score_greater: (filters.minimum_score > 0).then_some(filters.minimum_score - 1),
            genre: genre.map(Into::into),
            season: if media == BrowseMedia::Anime {
                season
            } else {
                None
            },
            is_adult: (!include_adult).then_some(false),
            page: Some(page),
            per_page: Some(24),
            ..Default::default()
        };
        media.apply_year(&mut options, year);
        options
    }
}
