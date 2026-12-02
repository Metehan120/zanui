use crate::frontend::i18n::tr;
use anilist_moe::{
    endpoints::media::FetchMediaOptions,
    enums::media::{MediaFormat, MediaSeason, MediaSort, MediaStatus, MediaType},
};
use eframe::egui;
use zanui::backend::cache::MediaKind;

// The filter values and AniList query keys stay independent of their display text.
pub(in crate::frontend) fn filter_label(label: &str) -> &str {
    match label {
        "All formats" => tr!(all_formats),
        "TV series" => tr!(tv_series),
        "TV short" => tr!(tv_short),
        "Movie" => tr!(movie),
        "Special" => tr!(special),
        "Music" => tr!(music),
        "Manga" => tr!(collection_manga),
        "Novel" => tr!(novel),
        "One-shot" => tr!(one_shot),
        "Any airing status" => tr!(any_airing_status),
        "Airing now" => tr!(airing_now),
        "Any publication status" => tr!(any_publication_status),
        "Publishing" => tr!(publishing),
        "Finished" => tr!(finished),
        "Not yet aired" => tr!(not_yet_aired),
        "Not yet published" => tr!(not_yet_published),
        "On hiatus" => tr!(on_hiatus),
        "Cancelled" => tr!(cancelled),
        _ => label,
    }
}

/// Browse/search selection, stored with the filters so history restores it too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BrowseMedia {
    #[default]
    Anime,
    Manga,
}

impl BrowseMedia {
    pub const ALL: [Self; 2] = [Self::Anime, Self::Manga];

    pub fn label(self) -> &'static str {
        match self {
            Self::Anime => tr!(anime),
            Self::Manga => tr!(collection_manga),
        }
    }

    pub fn noun(self) -> &'static str {
        match self {
            Self::Anime => tr!(media_anime),
            Self::Manga => tr!(media_manga),
        }
    }

    pub fn media_type(self) -> MediaType {
        match self {
            Self::Anime => MediaType::Anime,
            Self::Manga => MediaType::Manga,
        }
    }

    pub fn formats(self) -> &'static [(Option<MediaFormat>, &'static str)] {
        match self {
            Self::Anime => &[
                (None, "All formats"),
                (Some(MediaFormat::Tv), "TV series"),
                (Some(MediaFormat::TvShort), "TV short"),
                (Some(MediaFormat::Movie), "Movie"),
                (Some(MediaFormat::Ova), "OVA"),
                (Some(MediaFormat::Ona), "ONA"),
                (Some(MediaFormat::Special), "Special"),
                (Some(MediaFormat::Music), "Music"),
            ],
            Self::Manga => &[
                (None, "All formats"),
                (Some(MediaFormat::Manga), "Manga"),
                (Some(MediaFormat::Novel), "Novel"),
                (Some(MediaFormat::OneShot), "One-shot"),
            ],
        }
    }

    pub fn statuses(self) -> &'static [(Option<MediaStatus>, &'static str)] {
        match self {
            Self::Anime => &[
                (None, "Any airing status"),
                (Some(MediaStatus::Releasing), "Airing now"),
                (Some(MediaStatus::Finished), "Finished"),
                (Some(MediaStatus::NotYetReleased), "Not yet aired"),
                (Some(MediaStatus::Hiatus), "On hiatus"),
                (Some(MediaStatus::Cancelled), "Cancelled"),
            ],
            Self::Manga => &[
                (None, "Any publication status"),
                (Some(MediaStatus::Releasing), "Publishing"),
                (Some(MediaStatus::Finished), "Finished"),
                (Some(MediaStatus::NotYetReleased), "Not yet published"),
                (Some(MediaStatus::Hiatus), "On hiatus"),
                (Some(MediaStatus::Cancelled), "Cancelled"),
            ],
        }
    }

    pub fn format(self, format: Option<MediaFormat>) -> Option<MediaFormat> {
        format.filter(|format| {
            self.formats()
                .iter()
                .any(|(item, _)| item == &Some(*format))
        })
    }

    pub fn sort(self, sort: MediaSort) -> MediaSort {
        match (self, sort) {
            (Self::Manga, MediaSort::Episodes) => MediaSort::Chapters,
            (Self::Manga, MediaSort::EpisodesDesc) => MediaSort::ChaptersDesc,
            (Self::Anime, MediaSort::Chapters | MediaSort::Volumes) => MediaSort::Episodes,
            (Self::Anime, MediaSort::ChaptersDesc | MediaSort::VolumesDesc) => {
                MediaSort::EpisodesDesc
            }
            _ => sort,
        }
    }

    pub fn length_sort(self) -> (MediaSort, &'static str) {
        match self {
            Self::Anime => (MediaSort::EpisodesDesc, tr!(most_episodes)),
            Self::Manga => (MediaSort::ChaptersDesc, tr!(most_chapters)),
        }
    }

    pub(super) fn apply_year(self, options: &mut FetchMediaOptions<'_>, year: Option<i32>) {
        match self {
            Self::Anime => options.season_year = year,
            // Manga has publication dates, not anime season years. AniList's
            // fuzzy-date prefix also includes records with an unknown month/day.
            Self::Manga => options.start_date_like = year.map(|year| format!("{year}%").into()),
        }
    }
}

impl From<MediaKind> for BrowseMedia {
    fn from(kind: MediaKind) -> Self {
        match kind {
            MediaKind::Anime => Self::Anime,
            MediaKind::Manga => Self::Manga,
        }
    }
}

/// Always-visible, keyboard-focusable selection for browse/search toolbars.
pub fn media_selector(ui: &mut egui::Ui, media: &mut BrowseMedia) -> bool {
    let mut next = *media;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for value in BrowseMedia::ALL {
            if crate::frontend::widgets::segmented(ui, value.label(), *media == value).clicked() {
                next = value;
            }
        }
    });
    std::mem::replace(media, next) != next
}

pub(in crate::frontend) fn season_label(season: MediaSeason) -> &'static str {
    match season {
        MediaSeason::Winter => tr!(winter),
        MediaSeason::Spring => tr!(spring),
        MediaSeason::Summer => tr!(summer),
        MediaSeason::Fall => tr!(fall),
        _ => tr!(unknown),
    }
}

pub(in crate::frontend) fn genre_label(genre: &str) -> &str {
    match genre {
        "Action" => tr!(genre_action),
        "Adventure" => tr!(genre_adventure),
        "Comedy" => tr!(genre_comedy),
        "Drama" => tr!(genre_drama),
        "Fantasy" => tr!(genre_fantasy),
        "Horror" => tr!(genre_horror),
        "Mahou Shoujo" => tr!(genre_magical_girl),
        "Mecha" => tr!(genre_mecha),
        "Mystery" => tr!(genre_mystery),
        "Psychological" => tr!(genre_psychological),
        "Romance" => tr!(genre_romance),
        "Sci-Fi" => tr!(genre_scifi),
        "Slice of Life" => tr!(genre_slice_of_life),
        "Sports" => tr!(genre_sports),
        "Supernatural" => tr!(genre_supernatural),
        "Thriller" => tr!(genre_thriller),
        "Music" => tr!(music),
        _ => genre,
    }
}
