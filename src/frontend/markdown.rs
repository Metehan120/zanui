use std::sync::{Arc, LazyLock};

use eframe::egui;
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use regex::Regex;

use super::{ACCENT, MUTED, data::plain_text};

static SITE_NAMES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:MAL Rewrite|MyAnimeList|Crunchyroll|Funimation|MAL|Anime News Network|VIZ Media|MangaHelpers|Netflix|Amazon Prime|Amazon|Yen Press|MAPPA CHANNEL|Kodansha USA)\b")
        .unwrap()
});

fn site_hint(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name.to_ascii_lowercase().as_str() {
        "crunchyroll" => (
            "https://www.crunchyroll.com",
            "Legal anime streaming platform",
        ),
        "mal rewrite" => (
            "https://myanimelist.net",
            "A MyAnimeList community writing project",
        ),
        "myanimelist" | "mal" => (
            "https://myanimelist.net",
            "An anime and manga tracking database",
        ),
        "anime news network" => (
            "https://www.animenewsnetwork.com",
            "An anime industry based news website",
        ),
        "viz media" => ("https://www.viz.com/", "An manga an book shopping website"),
        "mangahelpers" => (
            "https://mangahelpers.com",
            "An online community resource, forum, and news hub",
        ),
        "netflix" => ("https://www.netflix.com", "A legal streaming platform"),
        "amazon prime" | "amazon" => ("https://www.primevideo.com", "Legal streaming platform"),
        "yen press" => (
            "https://yenpress.com/",
            "American manga, graphic novel and light novel publisher",
        ),
        "mappa channel" => ("https://www.mappa.co.jp/", "Anime Studio"),
        "kodansha usa" => (
            "https://kodansha.us/",
            "Publishing and entertainment company",
        ),
        _ => return None,
    })
}

fn replace_outdated(text: &str) -> &str {
    if text.eq_ignore_ascii_case("funimation") {
        "Crunchyroll"
    } else {
        text
    }
}

fn link_hint(destination: &str, label: &str) -> Option<String> {
    let (url, hint) = site_hint(label)?;
    (destination == url).then(|| hint.to_owned())
}

static URLS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:[a-z][a-z0-9+.-]*://|www\.)[^\s<>]+").unwrap());

fn annotate_sites(text: &str) -> String {
    // Match the viewer's enabled syntax and edit only source ranges of ordinary text.
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_DEFINITION_LIST;
    let mut protected_depth = 0usize;
    let mut output = String::with_capacity(text.len());
    let mut copied = 0;
    for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Link { .. } | Tag::Image { .. } | Tag::CodeBlock(_)) => {
                protected_depth += 1;
            }
            Event::End(TagEnd::Link | TagEnd::Image | TagEnd::CodeBlock) => {
                protected_depth -= 1;
            }
            Event::Text(_) if protected_depth == 0 => {
                let raw = &text[range.clone()];
                let urls: Vec<_> = URLS.find_iter(raw).map(|url| url.range()).collect();
                for name in SITE_NAMES.find_iter(raw) {
                    if urls
                        .iter()
                        .any(|url| url.start < name.end() && name.start() < url.end)
                    {
                        continue;
                    }
                    let start = range.start + name.start();
                    let end = range.start + name.end();
                    let label = replace_outdated(name.as_str());
                    let (url, hint) = site_hint(label).unwrap();
                    output.push_str(&text[copied..start]);
                    output.push_str(&format!("[{label}]({url} \"{hint}\")"));
                    copied = end;
                }
            }
            _ => {}
        }
    }
    output.push_str(&text[copied..]);
    output
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Anime(u32),
    Manga(u32),
    Character(u32),
}

pub(super) fn take_navigation(ctx: &egui::Context) -> Option<Target> {
    ctx.data_mut(|data| {
        let id = egui::Id::unique("markdown-navigation");
        let target = data.get_temp::<Target>(id);
        data.remove::<Target>(id);
        target
    })
}

/// Preserve Markdown whitespace while translating AniList's common HTML markup.
pub fn source(description: &str) -> String {
    let mut output = String::with_capacity(description.len());
    let mut remaining = description;
    let mut code_ticks = 0;
    while !remaining.is_empty() {
        if remaining.starts_with('`') {
            let count = remaining.bytes().take_while(|&byte| byte == b'`').count();
            if code_ticks == 0 {
                code_ticks = count;
            } else if code_ticks == count {
                code_ticks = 0;
            }
            output.push_str(&remaining[..count]);
            remaining = &remaining[count..];
            continue;
        }
        if code_ticks == 0 {
            if remaining.starts_with('<')
                && let Some(end) = remaining.find('>')
            {
                let tag = remaining[1..end].trim().to_ascii_lowercase();
                let replacement = match tag.as_str() {
                    "br" | "br/" | "br /" => Some("  \n"),
                    "p" | "/p" | "div" | "/div" => Some("\n\n"),
                    "b" | "/b" | "strong" | "/strong" => Some("**"),
                    "i" | "/i" | "em" | "/em" => Some("*"),
                    "s" | "/s" | "del" | "/del" => Some("~~"),
                    _ => None,
                };
                if let Some(replacement) = replacement {
                    output.push_str(replacement);
                    remaining = &remaining[end + 1..];
                    continue;
                }
            }
            if remaining.starts_with('&')
                && let Some(end) = remaining.find(';').filter(|end| *end <= 18)
            {
                let entity = &remaining[..=end];
                let decoded = plain_text(entity);
                output.push_str(if decoded.is_empty() { " " } else { &decoded });
                remaining = &remaining[end + 1..];
                continue;
            }
        }
        let ch = remaining.chars().next().unwrap();
        output.push(ch);
        remaining = &remaining[ch.len_utf8()..];
    }
    let replaced = annotate_sites(&output);
    replaced.trim().to_owned()
}

#[derive(Clone)]
struct PreparedSource {
    original: Arc<str>,
    markdown: Arc<str>,
}

/// Keep only the current description; width changes require reflow, not parsing
/// AniList HTML and site annotations again.
pub(super) fn cached_source(ctx: &egui::Context, description: &str) -> Arc<str> {
    let id = egui::Id::unique("prepared-description-source");
    if let Some(prepared) = ctx.data(|data| data.get_temp::<PreparedSource>(id))
        && prepared.original.as_ref() == description
    {
        return prepared.markdown;
    }
    let markdown: Arc<str> = source(description).into();
    ctx.data_mut(|data| {
        data.insert_temp(
            id,
            PreparedSource {
                original: description.into(),
                markdown: Arc::clone(&markdown),
            },
        )
    });
    markdown
}

pub fn show(ui: &mut egui::Ui, cache: &mut CommonMarkCache, text: &str) {
    cache.set_link_hover_text(Some(link_hint));
    cache.set_link_text_size(None);
    cache.set_link_frame(None);
    let command_count = ui.ctx().output(|output| output.commands.len());
    ui.scope(|ui| {
        ui.style_mut().override_font_id = Some(egui::FontId::proportional(15.0));
        let visuals = ui.visuals_mut();
        visuals.override_text_color = None;
        visuals.widgets.noninteractive.fg_stroke.color = MUTED();
        visuals.hyperlink_color = ACCENT();
        CommonMarkViewer::new()
            .explicit_image_uri_scheme(true)
            .show(ui, cache, text);
    });

    // Only intercept commands emitted by this description, not unrelated links.
    let mut navigation = None;
    ui.ctx().output_mut(|output| {
        let mut index = 0;
        output.commands.retain(|command| {
            let keep = index < command_count
                || match command {
                    egui::OutputCommand::OpenUrl(url) => {
                        if !safe_link(&url.url) {
                            false
                        } else if let Some(target) = internal_target(&url.url) {
                            navigation.get_or_insert(target);
                            false
                        } else {
                            true
                        }
                    }
                    _ => true,
                };
            index += 1;
            keep
        });
    });
    if let Some(target) = navigation {
        ui.ctx()
            .data_mut(|data| data.insert_temp(egui::Id::unique("markdown-navigation"), target));
    }
}

fn internal_target(url: &str) -> Option<Target> {
    let url = reqwest::Url::parse(url).ok()?;
    if !matches!(url.host_str(), Some("anilist.co" | "www.anilist.co"))
        || !matches!(
            (url.scheme(), url.port_or_known_default()),
            ("https", Some(443)) | ("http", Some(80))
        )
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let mut segments = url.path_segments()?;
    let kind = segments.next()?;
    let raw_id = segments.next()?;
    if !raw_id.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let id = raw_id
        .parse::<u32>()
        .ok()
        .filter(|id| *id > 0 && *id <= i32::MAX as u32)?;
    match kind {
        "anime" => Some(Target::Anime(id)),
        "manga" => Some(Target::Manga(id)),
        "character" => Some(Target::Character(id)),
        _ => None,
    }
}

fn safe_link(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
    })
}
