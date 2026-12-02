//! Conversion from AniList response models into ZanUI catalog records.

use anilist_moe::{
    enums::media::{MediaFormat, MediaSeason, MediaSource, MediaStatus, MediaType},
    objects::{media::Media, responses::Page},
};

use crate::backend::cache::{
    AnimePage, Format, ImageType, MediaKind, NextAiring, SearchPage, Season, Status, StudioLink,
};

fn fuzzy_date(date: Option<anilist_moe::objects::common::FuzzyDate>) -> Option<String> {
    let date = date?;
    let year = i32::try_from(date.year?).ok().filter(|year| *year > 0)?;
    let Some(month) = date.month else {
        return Some(year.to_string());
    };
    let day = date.day.unwrap_or(1);
    let value = chrono::NaiveDate::from_ymd_opt(year, month, day)?;
    Some(
        value
            .format(if date.day.is_some() {
                "%b %-d, %Y"
            } else {
                "%b %Y"
            })
            .to_string(),
    )
}

fn source_label(source: MediaSource) -> Option<String> {
    Some(
        match source {
            MediaSource::Original => "Original",
            MediaSource::Manga => "Manga",
            MediaSource::LightNovel => "Light novel",
            MediaSource::VisualNovel => "Visual novel",
            MediaSource::VideoGame => "Video game",
            MediaSource::Other => "Other",
            MediaSource::Novel => "Novel",
            MediaSource::Doujinshi => "Doujinshi",
            MediaSource::Anime => "Anime",
            MediaSource::WebNovel => "Web novel",
            MediaSource::LiveAction => "Live action",
            MediaSource::Game => "Game",
            MediaSource::Comic => "Comic",
            MediaSource::MultimediaProject => "Multimedia project",
            MediaSource::PictureBook => "Picture book",
            _ => return None,
        }
        .to_owned(),
    )
}

pub(super) fn nonempty(value: Option<String>) -> Option<String> {
    value.filter(|text| !text.trim().is_empty())
}

impl From<Media> for AnimePage {
    fn from(media: Media) -> Self {
        let (preferred, title_romaji, title_english, title_native) = match media.title {
            Some(title) => (
                nonempty(title.user_preferred),
                nonempty(title.romaji),
                nonempty(title.english),
                nonempty(title.native),
            ),
            None => (None, None, None, None),
        };
        let title = preferred
            .or_else(|| title_english.clone())
            .or_else(|| title_romaji.clone())
            .or_else(|| title_native.clone())
            .unwrap_or_else(|| format!("Media {}", media.id));
        let image = media
            .cover_image
            .and_then(|image| {
                nonempty(image.extra_large)
                    .or_else(|| nonempty(image.large))
                    .or_else(|| nonempty(image.medium))
            })
            .map(ImageType::ImageUrl)
            .unwrap_or(ImageType::Missing);
        let media_type = match media.media_type {
            Some(MediaType::Anime) => Some(MediaKind::Anime),
            Some(MediaType::Manga) => Some(MediaKind::Manga),
            _ => None,
        };
        let url = nonempty(media.site_url).unwrap_or_else(|| match media_type {
            Some(MediaKind::Anime) => format!("https://anilist.co/anime/{}", media.id),
            Some(MediaKind::Manga) => format!("https://anilist.co/manga/{}", media.id),
            None => String::new(),
        });

        let mut studios = Vec::new();
        let mut studio_links = Vec::<StudioLink>::new();
        if let Some(connection) = media.studios {
            let candidates = connection
                .edges
                .unwrap_or_default()
                .into_iter()
                .filter(|edge| edge.is_main == Some(true))
                .filter_map(|edge| edge.node)
                .chain(
                    connection
                        .nodes
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|studio| studio.is_animation_studio == Some(true)),
                );
            for studio in candidates {
                let Some(name) = nonempty(studio.name) else {
                    continue;
                };
                if !studios.contains(&name) {
                    studios.push(name.clone());
                }
                if let Some(id) = studio.id.filter(|id| *id > 0 && *id <= i32::MAX as u32)
                    && !studio_links.iter().any(|link| link.name == name)
                {
                    studio_links.push(StudioLink {
                        id,
                        name,
                        is_animation_studio: studio.is_animation_studio.unwrap_or(false),
                    });
                }
            }
        }

        Self {
            title,
            id: media.id as usize,
            url,
            image,
            // AniList descriptions may contain HTML; keep it for the presentation layer.
            description: media.description.unwrap_or_default(),
            genres: media.genres.unwrap_or_default(),
            title_romaji,
            title_english,
            title_native,
            synonyms: media.synonyms.unwrap_or_default(),
            id_mal: media.id_mal,
            media_type,
            format: match media.format {
                Some(MediaFormat::Tv) => Some(Format::Tv),
                Some(MediaFormat::TvShort) => Some(Format::TvShort),
                Some(MediaFormat::Movie) => Some(Format::Movie),
                Some(MediaFormat::Special) => Some(Format::Special),
                Some(MediaFormat::Ova) => Some(Format::Ova),
                Some(MediaFormat::Ona) => Some(Format::Ona),
                Some(MediaFormat::Music) => Some(Format::Music),
                Some(MediaFormat::Manga) => Some(Format::Manga),
                Some(MediaFormat::Novel) => Some(Format::Novel),
                Some(MediaFormat::OneShot) => Some(Format::OneShot),
                _ => None,
            },
            status: match media.status {
                Some(MediaStatus::Finished) => Some(Status::Ended),
                Some(MediaStatus::Releasing) => Some(Status::Airing),
                Some(MediaStatus::Hiatus) => Some(Status::Suspended),
                Some(MediaStatus::NotYetReleased) => Some(Status::Upcoming),
                Some(MediaStatus::Cancelled) => Some(Status::Cancelled),
                _ => None,
            },
            banner: nonempty(media.banner_image).map(ImageType::ImageUrl),
            season: match media.season {
                Some(MediaSeason::Winter) => Some(Season::Winter),
                Some(MediaSeason::Spring) => Some(Season::Spring),
                Some(MediaSeason::Summer) => Some(Season::Summer),
                Some(MediaSeason::Fall) => Some(Season::Fall),
                _ => None,
            },
            season_year: media.season_year,
            episodes: media.episodes,
            duration_minutes: media.duration,
            chapters: media.chapters,
            volumes: media.volumes,
            average_score: media.average_score,
            mean_score: media.mean_score,
            popularity: media.popularity,
            favourites: media.favourites,
            is_adult: media.is_adult,
            updated_at: media.updated_at,
            next_airing: media.next_airing_episode.and_then(|next| {
                Some(NextAiring {
                    episode: u32::try_from(next.episode?)
                        .ok()
                        .filter(|episode| *episode > 0)?,
                    airing_at: i64::from(next.airing_at.filter(|time| *time > 0)?),
                })
            }),
            start_date: fuzzy_date(media.start_date),
            end_date: fuzzy_date(media.end_date),
            source: media.source.and_then(source_label),
            studios,
            studio_links,
            fetched_at: crate::backend::cache::storage::now(),
        }
    }
}

impl From<Page<Vec<Media>>> for SearchPage {
    fn from(page: Page<Vec<Media>>) -> Self {
        Self {
            fetched_at: crate::backend::cache::storage::now(),
            items: page.data.into_iter().map(AnimePage::from).collect(),
            has_next_page: page
                .page_info
                .and_then(|info| info.has_next_page)
                .unwrap_or(false),
        }
    }
}
