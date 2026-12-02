use eframe::egui::{
    Context, FontData, FontFamily, Id,
    epaint::text::{FontInsert, FontPriority, InsertFontFamily},
};
use zanui::backend::{cache::AnimePage, settings::TitleLanguage};

pub fn title_language(ctx: &Context) -> TitleLanguage {
    ctx.data(|data| data.get_temp(eframe::egui::Id::unique("anime-title-language")))
        .unwrap_or_default()
}

pub fn set_title_language(ctx: &Context, language: TitleLanguage) {
    ctx.data_mut(|data| data.insert_temp(Id::unique("anime-title-language"), language));
    // Synonyms and character names can contain CJK text in every title language.
    if ctx
        .data(|data| data.get_temp::<bool>(Id::unique("japanese-font-attempted")))
        .unwrap_or(false)
    {
        return;
    }
    ctx.add_font(bundled_fallback());
    // Keep the system fallback for glyphs outside the bundled Japanese subset.
    if let Some(bytes) = [
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/google-noto-sans-cjk-fonts/NotoSansCJK-Regular.ttc",
        "C:/Windows/Fonts/meiryo.ttc",
        "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
    ]
    .into_iter()
    .find_map(|path| std::fs::read(path).ok())
    {
        ctx.add_font(FontInsert::new(
            "system-cjk-fallback",
            FontData::from_owned(bytes),
            fallback_families(),
        ));
    }
    ctx.request_repaint();
    ctx.data_mut(|data| data.insert_temp(Id::unique("japanese-font-attempted"), true));
}

fn fallback_families() -> Vec<InsertFontFamily> {
    [FontFamily::Proportional, FontFamily::Monospace]
        .into_iter()
        .map(|family| InsertFontFamily {
            family,
            priority: FontPriority::Lowest,
        })
        .collect()
}

pub(super) fn bundled_fallback() -> FontInsert {
    FontInsert::new(
        "zanui-fallback",
        FontData::from_static(include_bytes!("../../../font/ZanUIFallback-Regular.otf")),
        fallback_families(),
    )
}

pub fn anime_title<'a>(ctx: &Context, page: &'a AnimePage) -> &'a str {
    title_language(ctx).select(
        &page.title,
        page.title_english.as_deref(),
        page.title_romaji.as_deref(),
        page.title_native.as_deref(),
    )
}
