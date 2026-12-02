use super::*;
use anilist_moe::enums::media::{MediaFormat, MediaSeason, MediaSort, MediaStatus, MediaType};
use zanui::backend::{cache::storage::CACHE_TTL, settings::TitleLanguage};

#[test]
fn manga_anilist_links_use_canonical_media_routes_even_for_library_placeholders() {
    use zanui::backend::cache::{AnimePage, MediaKind};
    for (media_type, kind) in [
        (None, "anime"),
        (Some(MediaKind::Anime), "anime"),
        (Some(MediaKind::Manga), "manga"),
    ] {
        for url in [
            "",
            "https://example.com/untrusted",
            "https://anilist.co/anime/42",
        ] {
            assert_eq!(
                anilist_url(&AnimePage {
                    id: 42,
                    media_type,
                    url: url.into(),
                    ..Default::default()
                }),
                format!("https://anilist.co/{kind}/42")
            );
        }
    }
}

#[test]
fn checked_anilist_url_requires_the_expected_https_origin() {
    for valid in [
        "https://anilist.co/anime/42",
        "https://www.anilist.co/user/test",
        "https://AniList.CO:443/studio/42",
    ] {
        assert!(checked_anilist_url(valid).is_some(), "rejected {valid}");
    }
    for invalid in [
        "",
        "http://anilist.co/anime/42",
        "file:///tmp/anime",
        "//anilist.co/anime/42",
        "https:///anilist.co/anime/42",
        "https://anilist.co:444/anime/42",
        "https://anilist.co.example.com/anime/42",
        "https://example.com/anilist.co/anime/42",
        "https://anilist.co@example.com/anime/42",
        "https://user:secret@anilist.co/anime/42",
        "https://@anilist.co/anime/42",
        "https://ani\tlist.co/anime/42",
        "https://anilist.co\\anime/42",
    ] {
        assert!(checked_anilist_url(invalid).is_none(), "accepted {invalid}");
    }
}

#[test]
fn bundled_ui_font_has_japanese_and_turkish_glyphs() {
    let ctx = eframe::egui::Context::default();
    ctx.add_font(super::titles::bundled_fallback());
    let _ = crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
        ctx.root_ui(|ui| {
            eframe::egui::CentralPanel::default().show(ui, |ui| {
                ui.label("日本語");
            })
        });
    });
    assert!(ctx.fonts_mut(|fonts| {
        fonts.has_glyphs(
            &eframe::egui::FontId::proportional(14.0),
            "日本語の表示言語 · Türkçe: ığüşöçİ",
        )
    }));
}

#[test]
fn english_titles_still_install_fallbacks_for_japanese_synonyms() {
    let ctx = eframe::egui::Context::default();
    set_title_language(&ctx, TitleLanguage::English);
    assert_eq!(title_language(&ctx), TitleLanguage::English);
    let _ = crate::frontend::tests::run_pass(&ctx, Default::default(), |ctx| {
        ctx.root_ui(|ui| {
            eframe::egui::CentralPanel::default().show(ui, |ui| {
                ui.label("日本語 · 中文 · 한국어");
            })
        });
    });
    for family in [
        eframe::egui::FontFamily::Proportional,
        eframe::egui::FontFamily::Monospace,
    ] {
        let font = eframe::egui::FontId::new(11.0, family);
        assert!(ctx.fonts_mut(|fonts| fonts.has_glyphs(&font, "日本語")));
    }
    set_title_language(&ctx, TitleLanguage::Preferred);
    assert_eq!(title_language(&ctx), TitleLanguage::Preferred);
    assert!(
        ctx.data(|data| data.get_temp::<bool>(eframe::egui::Id::unique("japanese-font-attempted")))
            .unwrap()
    );
}

#[test]
fn only_search_results_use_the_fifteen_minute_ttl() {
    assert_eq!(Request::Search("Frieren".into()).cache_ttl().as_secs(), 900);
    for feed in Feed::ALL {
        assert_eq!(Request::feed(feed).cache_ttl().as_secs(), 450);
    }
}

#[test]
fn advanced_search_forwards_filters_and_keeps_page_identity() {
    let spec = SearchSpec {
        media: BrowseMedia::Anime,
        query: "  Frieren  ".into(),
        genre: "Fantasy".into(),
        tag: " Magic ".into(),
        format: Some(MediaFormat::Tv),
        status: Some(MediaStatus::Finished),
        season: Some(MediaSeason::Fall),
        year: Some(2023),
        sort: MediaSort::ScoreDesc,
        minimum_score: 80,
        include_adult: false,
    };
    let options = Request::Search(spec.clone()).options(3);
    assert_eq!(options.search.as_deref(), Some("Frieren"));
    assert_eq!(options.genre.as_deref(), Some("Fantasy"));
    assert_eq!(options.tag.as_deref(), Some("Magic"));
    assert_eq!(options.format, spec.format);
    assert_eq!(options.status, spec.status);
    assert_eq!(options.season, spec.season);
    assert_eq!(options.season_year, Some(2023));
    assert_eq!(options.average_score_greater, Some(79));
    assert_eq!(options.sort.as_deref(), Some(&[MediaSort::ScoreDesc][..]));
    assert_eq!(options.page, Some(3));
    assert_eq!(options.is_adult, Some(false));
}

#[test]
fn filter_only_search_uses_popularity_and_browse_ttl() {
    let spec = SearchSpec {
        genre: "Comedy".into(),
        ..Default::default()
    };
    let request = Request::Search(spec);
    assert_eq!(request.cache_ttl(), CACHE_TTL);
    let options = request.options(1);
    assert!(options.search.is_none());
    assert_eq!(
        options.sort.as_deref(),
        Some(&[MediaSort::PopularityDesc][..])
    );
    assert!(options.average_score_greater.is_none());
}

#[test]
fn browse_filters_are_forwarded() {
    let options = Request::Browse {
        feed: Feed::Upcoming,
        filters: Default::default(),
        genre: Some("Adventure".into()),
        season: Some(MediaSeason::Fall),
        year: Some(2026),
        include_adult: false,
    }
    .options(2);
    assert_eq!(options.status, Some(MediaStatus::NotYetReleased));
    assert_eq!(options.media_type, Some(MediaType::Anime));
    assert_eq!(options.genre.as_deref(), Some("Adventure"));
    assert_eq!(options.season_year, Some(2026));
    assert_eq!(options.page, Some(2));
    assert_eq!(options.is_adult, Some(false));
}

#[test]
fn advanced_discover_filters_are_forwarded_and_change_request_identity() {
    let request = Request::Browse {
        feed: Feed::TopRated,
        filters: BrowseFilters {
            format: Some(MediaFormat::Movie),
            status: Some(MediaStatus::Finished),
            sort: Some(MediaSort::FavouritesDesc),
            minimum_score: 75,
            ..Default::default()
        },
        genre: Some("Ecchi".into()),
        season: None,
        year: None,
        include_adult: false,
    };
    assert_ne!(request, Request::feed(Feed::TopRated));
    let options = request.clone().options(3);
    assert_eq!(options.format, Some(MediaFormat::Movie));
    assert_eq!(options.status, Some(MediaStatus::Finished));
    assert_eq!(
        options.sort.as_deref(),
        Some(&[MediaSort::FavouritesDesc][..])
    );
    assert_eq!(options.average_score_greater, Some(74));
    assert_eq!(options.genre.as_deref(), Some("Ecchi"));
    assert_eq!(options.page, Some(3));
    let Request::Browse { mut filters, .. } = request else {
        unreachable!()
    };
    filters.minimum_score = 0;
    let options = Request::Browse {
        feed: Feed::Upcoming,
        filters,
        genre: None,
        season: None,
        year: None,
        include_adult: false,
    }
    .options(1);
    assert_eq!(options.status, Some(MediaStatus::NotYetReleased));
    assert!(options.average_score_greater.is_none());
    assert_eq!(GENRES.len(), 19);
    assert!(GENRES.contains(&"Ecchi"));
}

#[test]
fn disabled_adult_preference_sanitizes_browse_requests() {
    let request = Request::Browse {
        feed: Feed::Popular,
        filters: Default::default(),
        genre: Some("Hentai".into()),
        season: None,
        year: None,
        include_adult: true,
    };
    let allowed = request.clone().adult_allowed(true).options(1);
    assert_eq!(allowed.genre.as_deref(), Some("Hentai"));
    assert_eq!(allowed.is_adult, None);
    let hidden = request.adult_allowed(false).options(1);
    assert!(hidden.genre.is_none());
    assert_eq!(hidden.is_adult, Some(false));
}

#[test]
fn adult_content_is_opt_in() {
    assert_eq!(
        Request::feed(Feed::Trending).options(1).is_adult,
        Some(false)
    );
    let options = Request::Browse {
        feed: Feed::Popular,
        filters: Default::default(),
        genre: None,
        season: None,
        year: None,
        include_adult: true,
    }
    .options(2);
    assert_eq!(options.is_adult, None);
    assert_eq!(options.page, Some(2));
}

#[test]
fn anime_and_manga_queries_have_distinct_request_and_backend_cache_identity() {
    let key = |options: anilist_moe::endpoints::media::FetchMediaOptions<'_>| {
        format!("query:{}", serde_json::to_string(&options).unwrap())
    };
    for feed in Feed::ALL {
        let anime = Request::feed_for(feed, BrowseMedia::Anime);
        let manga = Request::feed_for(feed, BrowseMedia::Manga);
        assert_ne!(anime, manga);
        assert_eq!(manga.media(), Some(BrowseMedia::Manga));
        for page in [1, 2] {
            assert_ne!(
                key(anime.clone().options(page)),
                key(manga.clone().options(page))
            );
            let options = manga.clone().options(page);
            assert_eq!(options.media_type, Some(MediaType::Manga));
            assert_eq!(options.page, Some(page));
            assert_eq!(options.is_adult, Some(false));
            assert_eq!(
                options.status,
                (feed == Feed::Upcoming).then_some(MediaStatus::NotYetReleased)
            );
        }
        assert_ne!(key(manga.clone().options(1)), key(manga.options(2)));
    }
    let anime = SearchSpec::from("Frieren");
    let mut manga = anime.clone();
    manga.set_media(BrowseMedia::Manga);
    assert_ne!(anime, manga);
    assert_ne!(key(anime.options(1)), key(manga.clone().options(1)));
    assert_eq!(Request::Search(manga).cache_ttl().as_secs(), 900);
}

#[test]
fn manga_search_uses_publication_year_formats_status_and_chapter_sort() {
    for format in [MediaFormat::Manga, MediaFormat::Novel, MediaFormat::OneShot] {
        let spec = SearchSpec {
            media: BrowseMedia::Manga,
            query: " Frieren ".into(),
            format: Some(format),
            status: Some(MediaStatus::Releasing),
            season: Some(MediaSeason::Fall),
            year: Some(2020),
            sort: MediaSort::ChaptersDesc,
            minimum_score: 80,
            ..Default::default()
        };
        let options = spec.options(3);
        assert_eq!(options.media_type, Some(MediaType::Manga));
        assert_eq!(options.search.as_deref(), Some("Frieren"));
        assert_eq!(options.format, Some(format));
        assert_eq!(options.status, Some(MediaStatus::Releasing));
        assert_eq!(
            options.sort.as_deref(),
            Some(&[MediaSort::ChaptersDesc][..])
        );
        assert!(options.season.is_none());
        assert!(options.season_year.is_none());
        assert_eq!(options.start_date_like.as_deref(), Some("2020%"));
        assert_eq!(options.average_score_greater, Some(79));
        assert_eq!(options.page, Some(3));
    }
}

#[test]
fn media_switch_clears_incompatible_filters_and_preserves_shared_filters() {
    let mut spec = SearchSpec {
        format: Some(MediaFormat::Tv),
        season: Some(MediaSeason::Spring),
        year: Some(2024),
        genre: "Fantasy".into(),
        tag: "Magic".into(),
        status: Some(MediaStatus::Hiatus),
        sort: MediaSort::EpisodesDesc,
        minimum_score: 75,
        include_adult: true,
        ..Default::default()
    };
    spec.set_media(BrowseMedia::Manga);
    assert_eq!(spec.media, BrowseMedia::Manga);
    assert_eq!(spec.format, None);
    assert_eq!(spec.season, None);
    assert_eq!(spec.sort, MediaSort::ChaptersDesc);
    assert_eq!(spec.year, Some(2024));
    assert_eq!(spec.genre, "Fantasy");
    assert_eq!(spec.tag, "Magic");
    assert_eq!(spec.status, Some(MediaStatus::Hiatus));
    assert_eq!(spec.minimum_score, 75);
    assert!(spec.include_adult);
    spec.format = Some(MediaFormat::Novel);
    spec.set_media(BrowseMedia::Anime);
    assert_eq!(spec.format, None);
    assert_eq!(spec.sort, MediaSort::EpisodesDesc);
    let options = spec.options(1);
    assert_eq!(options.season_year, Some(2024));
    assert!(options.start_date_like.is_none());
}

#[test]
fn manga_browse_sanitizes_stale_anime_filters_and_uses_publication_year() {
    let mut filters = BrowseFilters {
        format: Some(MediaFormat::Tv),
        sort: Some(MediaSort::EpisodesDesc),
        ..Default::default()
    };
    filters.set_media(BrowseMedia::Manga);
    assert_eq!(filters.format, None);
    assert_eq!(filters.sort, Some(MediaSort::ChaptersDesc));
    // Directly constructed filters are sanitized at the query boundary too.
    filters.format = Some(MediaFormat::Movie);
    filters.sort = Some(MediaSort::EpisodesDesc);
    let request = Request::Browse {
        feed: Feed::Popular,
        filters,
        genre: Some("Hentai".into()),
        season: Some(MediaSeason::Winter),
        year: Some(2025),
        include_adult: true,
    };
    let allowed = request.clone().adult_allowed(true).options(2);
    assert_eq!(allowed.media_type, Some(MediaType::Manga));
    assert_eq!(allowed.genre.as_deref(), Some("Hentai"));
    assert_eq!(allowed.is_adult, None);
    assert_eq!(allowed.start_date_like.as_deref(), Some("2025%"));
    assert!(allowed.format.is_none());
    assert!(allowed.season.is_none());
    assert!(allowed.season_year.is_none());
    assert_eq!(
        allowed.sort.as_deref(),
        Some(&[MediaSort::ChaptersDesc][..])
    );
    let hidden = request.adult_allowed(false).options(2);
    assert_eq!(hidden.media_type, Some(MediaType::Manga));
    assert!(hidden.genre.is_none());
    assert_eq!(hidden.is_adult, Some(false));
}

#[test]
fn manga_filter_only_search_keeps_browse_ttl_and_adult_opt_in() {
    let spec = SearchSpec {
        genre: "Hentai".into(),
        include_adult: true,
        ..SearchSpec::for_media(BrowseMedia::Manga)
    };
    let request = Request::Search(spec);
    assert_eq!(request.cache_ttl(), CACHE_TTL);
    let options = request.adult_allowed(false).options(1);
    assert_eq!(options.media_type, Some(MediaType::Manga));
    assert!(options.search.is_none());
    assert!(options.genre.is_none());
    assert_eq!(options.is_adult, Some(false));
    assert_eq!(
        options.sort.as_deref(),
        Some(&[MediaSort::PopularityDesc][..])
    );
}

#[test]
fn manga_labels_do_not_use_anime_airing_terminology() {
    use zanui::backend::cache::{Format, MediaKind, Status};
    let media = Some(MediaKind::Manga);
    assert_eq!(media_format_label(None, media), "Manga");
    assert_eq!(media_format_label(Some(Format::Novel), media), "Novel");
    assert_eq!(
        media_status_label(Some(Status::Airing), media),
        "Publishing"
    );
    assert_eq!(
        media_status_label(Some(Status::Upcoming), media),
        "Not yet published"
    );
    assert_eq!(BrowseMedia::Manga.statuses()[1].1, "Publishing");
}

#[test]
fn descriptions_are_readable_plain_text() {
    assert_eq!(
        plain_text("<p>A &amp; B<br/>hello &#x1F31F;</p><p>&quot;Next&quot; &#39;line&#39;</p>"),
        "A & B\n\nhello 🌟\n\n\"Next\" 'line'"
    );
    assert_eq!(plain_text("&unknown; &unfinished"), "&unknown; &unfinished");
    assert_eq!(
        plain_text("  first < BR class=x > second </DIV>\n \n third &bogus;  "),
        "first\n\nsecond\n\nthird &bogus;"
    );
    assert_eq!(plain_text("a<é>b</Li> c<unfinished"), "ab\n\nc");
    assert_eq!(plain_text(" \n<br>\r\n "), "");
}
