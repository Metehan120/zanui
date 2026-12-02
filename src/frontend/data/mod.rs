use super::i18n::tr;
mod media;
mod requests;
mod text;
mod titles;

pub use media::{BrowseMedia, media_selector};
pub(super) use media::{filter_label, genre_label, season_label};
pub use requests::{BrowseFilters, Feed, Request, SearchSpec};
pub use text::plain_text;
pub use titles::{anime_title, set_title_language, title_language};

use zanui::backend::{
    cache::{AnimePage, Format, ImageType, Status},
    library::Entry,
};

pub(super) fn nonzero_media_id(id: usize) -> Option<u32> {
    u32::try_from(id).ok().filter(|&id| id != 0)
}

pub(super) fn entry_artwork(url: &str) -> ImageType {
    if url.trim().is_empty() {
        ImageType::Missing
    } else {
        ImageType::ImageUrl(url.to_owned())
    }
}

pub(super) fn entry_page(entry: &Entry) -> AnimePage {
    AnimePage {
        id: entry.media_id as usize,
        title: entry.title.clone(),
        title_english: entry.title_english.clone(),
        title_romaji: entry.title_romaji.clone(),
        title_native: entry.title_native.clone(),
        image: entry_artwork(&entry.image),
        duration_minutes: i32::try_from(entry.duration_minutes)
            .ok()
            .filter(|n| *n > 0),
        media_type: Some(entry.media_kind),
        episodes: entry.episodes.and_then(|n| i32::try_from(n).ok()),
        chapters: entry.chapters.and_then(|n| i32::try_from(n).ok()),
        volumes: entry.volumes.and_then(|n| i32::try_from(n).ok()),
        genres: entry.genres.clone(),
        ..Default::default()
    }
}

pub fn anilist_url(page: &zanui::backend::cache::AnimePage) -> String {
    let kind = if page.media_type == Some(zanui::backend::cache::MediaKind::Manga) {
        "manga"
    } else {
        "anime"
    };
    format!("https://anilist.co/{kind}/{}", page.id)
}

pub(super) fn checked_anilist_url(raw: &str) -> Option<reqwest::Url> {
    if raw
        .bytes()
        .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control() || byte == b'\\')
    {
        return None;
    }
    let (_, rest) = raw.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    // The URL parser can normalize away empty userinfo.
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let url = reqwest::Url::parse(raw).ok()?;
    (url.scheme() == "https"
        && matches!(url.host_str(), Some("anilist.co" | "www.anilist.co"))
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

pub const GENRES: &[&str] = &[
    "Action",
    "Adventure",
    "Comedy",
    "Drama",
    "Ecchi",
    "Fantasy",
    "Hentai",
    "Horror",
    "Mahou Shoujo",
    "Mecha",
    "Music",
    "Mystery",
    "Psychological",
    "Romance",
    "Sci-Fi",
    "Slice of Life",
    "Sports",
    "Supernatural",
    "Thriller",
];

pub fn format_label(format: Option<Format>) -> &'static str {
    match format {
        Some(Format::Tv) => tr!(tv_series),
        Some(Format::TvShort) => tr!(tv_short),
        Some(Format::Movie) => tr!(movie),
        Some(Format::Special) => tr!(special),
        Some(Format::Ova) => "OVA",
        Some(Format::Ona) => "ONA",
        Some(Format::Music) => tr!(music),
        Some(Format::Manga) => tr!(manga),
        Some(Format::Novel) => tr!(novel),
        Some(Format::OneShot) => tr!(one_shot),
        None => tr!(anime),
    }
}

pub fn media_format_label(
    format: Option<Format>,
    media: Option<zanui::backend::cache::MediaKind>,
) -> &'static str {
    if format.is_none() && media == Some(zanui::backend::cache::MediaKind::Manga) {
        tr!(manga)
    } else {
        format_label(format)
    }
}

pub fn media_status_label(
    status: Option<Status>,
    media: Option<zanui::backend::cache::MediaKind>,
) -> &'static str {
    match (media, status) {
        (Some(zanui::backend::cache::MediaKind::Manga), Some(Status::Airing)) => tr!(publishing),
        (Some(zanui::backend::cache::MediaKind::Manga), Some(Status::Upcoming)) => {
            tr!(not_yet_published)
        }
        (_, Some(Status::Ended)) => tr!(finished),
        (_, Some(Status::Airing)) => tr!(airing_now),
        (_, Some(Status::Suspended)) => tr!(on_hiatus),
        (_, Some(Status::Upcoming)) => tr!(not_yet_aired),
        (_, Some(Status::Cancelled)) => tr!(cancelled),
        (_, None) => tr!(unknown),
    }
}

#[cfg(test)]
mod tests;

pub(super) fn library_status_label(
    status: zanui::backend::library::ListStatus,
    kind: Option<zanui::backend::cache::MediaKind>,
) -> &'static str {
    use zanui::backend::{cache::MediaKind::Manga, library::ListStatus::*};
    match (kind, status) {
        (Some(Manga), Watching) => tr!(library_reading),
        (Some(Manga), Repeating) => tr!(library_rereading),
        (Some(Manga), Planned) => tr!(plan_to_read),
        (None, Watching) => tr!(library_watching_reading),
        (None, Repeating) => tr!(library_repeating_rereading),
        (_, Watching) => tr!(library_watching),
        (_, Repeating) => tr!(library_repeating),
        (_, Planned) => tr!(library_planned),
        (_, Completed) => tr!(library_completed),
        (_, Paused) => tr!(library_paused),
        (_, Dropped) => tr!(library_dropped),
    }
}
