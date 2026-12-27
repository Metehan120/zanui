//! AniList input policy for Yoru's native Markdown widget.

use std::{borrow::Cow, cell::Cell, ops::Range, rc::Rc, sync::LazyLock};

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use regex::Regex;
use yoru::{
    Ui,
    layout::StackLayout,
    utils::{Color, Size},
    widgets::{Markdown, MarkdownStyle},
};

use zanui::backend::{
    library::{self, ListStatus},
    settings::Spoilers,
};

use crate::yoru_frontend::{i18n::tr, theme};

thread_local! {
    static SPOILERS: Cell<Spoilers> = const { Cell::new(Spoilers::Hidden) };
}

pub(in crate::yoru_frontend) fn set_spoilers(spoilers: Spoilers) {
    SPOILERS.set(spoilers);
}

/// Whether spoilers about this title are readable from the start.
fn spoilers_shown(title: Option<u32>) -> bool {
    match SPOILERS.get() {
        Spoilers::Hidden => false,
        Spoilers::Shown => true,
        Spoilers::Completed => title.is_some_and(|id| {
            library::statuses().is_some_and(|statuses| {
                matches!(
                    statuses.get(&id),
                    Some(ListStatus::Completed | ListStatus::Repeating)
                )
            })
        }),
    }
}

/// A short text without room for a checkbox, such as a name.
pub(in crate::yoru_frontend) fn short(raw: &str) -> Cow<'_, str> {
    if has_spoilers(raw) && spoilers_shown(None) {
        Cow::Owned(reveal_spoilers(raw))
    } else {
        hide_spoilers(raw)
    }
}

pub(in crate::yoru_frontend) fn hide_spoilers(mut rest: &str) -> Cow<'_, str> {
    let Some(start) = rest.find("~!") else {
        return Cow::Borrowed(rest);
    };
    let mut safe = rest[..start].to_owned();
    rest = &rest[start..];
    let mut depth = 0;
    // Remove the content before Markdown sees it, including nested and unclosed spoilers.
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("~!") {
            if depth == 0 {
                // Do not let a Markdown reference definition turn this into a link.
                safe.push_str(r"\[Spoiler hidden\]");
            }
            depth += 1;
            rest = after;
        } else if let Some(after) = rest.strip_prefix("!~").filter(|_| depth > 0) {
            depth -= 1;
            rest = after;
        } else {
            let ch = rest.chars().next().unwrap();
            if depth == 0 {
                safe.push(ch);
            }
            rest = &rest[ch.len_utf8()..];
        }
    }
    Cow::Owned(safe)
}

fn has_spoilers(raw: &str) -> bool {
    raw.contains("~!")
}

/// The text with its spoilers readable, for a reader who asked for them.
fn reveal_spoilers(raw: &str) -> String {
    raw.replace("~!", "").replace("!~", "")
}

/// Draws a text under a "Show spoilers" checkbox if it has any. `title` is what it is about.
pub(in crate::yoru_frontend) fn with_spoilers(
    ui: &mut Ui,
    raw: &str,
    title: Option<u32>,
    draw: impl Fn(&mut Ui, &str) + 'static,
) {
    if !has_spoilers(raw) {
        return draw(ui, raw);
    }
    let shown = spoilers_shown(title);
    let raw = raw.to_owned();
    let draw = Rc::new(draw);
    let column = |gap| StackLayout::vertical(Size::Fill, Size::Auto).gap(gap);
    ui.stack(column(8.0), |ui| {
        let body = Rc::new(Cell::new(None));
        let (target, redraw, text) = (body.clone(), draw.clone(), raw.clone());
        theme::checkbox(tr("show_spoilers"), 260.0)
            .checked(shown)
            .on_change(move |ui, shown| {
                let Some(body) = target.get() else {
                    return;
                };
                ui.clear_children(body);
                ui.child_of(body, |ui| {
                    if shown {
                        redraw(ui, &reveal_spoilers(&text));
                    } else {
                        redraw(ui, &text);
                    }
                });
            })
            .build(ui);
        body.set(Some(ui.stack(column(0.0), |ui| {
            if shown {
                draw(ui, &reveal_spoilers(&raw));
            } else {
                draw(ui, &raw);
            }
        })));
    });
}

pub(in crate::yoru_frontend) fn description_source(raw: &str, rich: bool) -> String {
    static MARKUP: LazyLock<Regex> = LazyLock::new(|| {
        // Require a tag name followed by whitespace or a closing delimiter, so angle-bracket
        // Markdown destinations and autolinks are not mistaken for HTML tags.
        Regex::new(r"(?is)(?P<br><\s*br\s*/?\s*>|</\s*(?:p|div|li)\s*>)|<!--.*?-->|</?[a-z][a-z0-9-]*(?:\s+[^<>]*?)?\s*/?>")
            .expect("AniList description markup pattern")
    });
    MARKUP
        .replace_all(&hide_spoilers(raw), |caps: &regex::Captures<'_>| {
            if caps.name("br").is_some() {
                "\n\n"
            } else if rich {
                match caps[0].to_ascii_lowercase().as_str() {
                    "<b>" | "</b>" | "<strong>" | "</strong>" => "**",
                    "<i>" | "</i>" | "<em>" | "</em>" => "*",
                    _ => "",
                }
            } else {
                ""
            }
        })
        .into_owned()
}

pub(in crate::yoru_frontend) fn is_web_link(raw: &str) -> bool {
    let Some(rest) = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
    else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    !authority.is_empty()
        && !authority.contains('@')
        && !raw
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
        && reqwest::Url::parse(raw).is_ok_and(|url| url.has_host())
}

pub(in crate::yoru_frontend) fn widget(source: &str, text: Color) -> Markdown {
    Markdown::new(source)
        .width(Size::Fill)
        .style(MarkdownStyle {
            text,
            muted: theme::muted(),
            link: theme::accent(),
            code_text: theme::foreground(),
            code_background: theme::surface(),
            quote_background: theme::surface().lerp(theme::foreground(), 0.06),
            rule: theme::border(),
            ..MarkdownStyle::default()
        })
}

const OPTIONS: Options = Options::ENABLE_STRIKETHROUGH.union(Options::ENABLE_TASKLISTS);

struct Label {
    range: Range<usize>,
    depth: usize,
    text: String,
}

// Keep Markdown structure intact. Only replace rejected links and images with literal labels;
// Yoru otherwise styles them as clickable. The callback must still check the destination.
pub(in crate::yoru_frontend) fn source(raw: &str, allow_links: bool) -> Option<String> {
    let source = description_source(raw, true);
    let mut output = String::new();
    let mut copied = 0;
    let mut label: Option<Label> = None;
    let mut has_content = false;
    for (event, range) in Parser::new_ext(&source, OPTIONS).into_offset_iter() {
        match &event {
            Event::Text(text) | Event::Code(text) => has_content |= !text.trim().is_empty(),
            Event::Rule | Event::TaskListMarker(_) => has_content = true,
            _ => {}
        }
        if let Some(current) = label.as_mut() {
            match event {
                Event::Start(Tag::Link { .. } | Tag::Image { .. }) => current.depth += 1,
                Event::End(TagEnd::Link | TagEnd::Image) => {
                    current.depth -= 1;
                    if current.depth == 0 {
                        output.push_str(&source[copied..current.range.start]);
                        output.push_str(&current.text);
                        copied = current.range.end;
                        label = None;
                    }
                }
                Event::Text(text) | Event::Code(text) => {
                    for ch in text.chars() {
                        if ch.is_ascii_punctuation() {
                            current.text.push('\\');
                        }
                        current.text.push(ch);
                    }
                }
                Event::HardBreak | Event::SoftBreak => current.text.push(' '),
                _ => {}
            }
        } else if match event {
            Event::Start(Tag::Image { .. }) => true,
            Event::Start(Tag::Link { dest_url, .. }) => !allow_links || !is_web_link(&dest_url),
            _ => false,
        } {
            label = Some(Label {
                range,
                depth: 1,
                text: String::new(),
            });
        }
    }
    if !has_content {
        return None;
    }
    if copied == 0 {
        return Some(source);
    }
    output.push_str(&source[copied..]);
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn destinations(markdown: &str) -> Vec<String> {
        Parser::new_ext(markdown, OPTIONS)
            .filter_map(|event| match event {
                Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                    Some(dest_url.into_string())
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn revealed_spoilers_keep_their_text_and_lose_their_marks() {
        let raw = "Before ~!outer ~!inner!~ secret!~ after";
        assert!(has_spoilers(raw));
        let shown = reveal_spoilers(raw);
        assert_eq!(shown, "Before outer inner secret after");
        assert!(!has_spoilers(&shown));
    }

    #[test]
    fn native_source_keeps_structure_and_hides_nested_and_unclosed_spoilers() {
        let markdown = source(
            "<i>Intro</i> **bold** ~!outer\n~!inner!~ secret!~<br><br>3. ~~item~~\n   - nested\n\n> quote\n\n~!unfinished",
            true,
        )
        .unwrap();
        assert_eq!(markdown.matches("Spoiler hidden").count(), 2);
        for hidden in ["outer", "inner", "secret", "unfinished"] {
            assert!(!markdown.contains(hidden));
        }
        let events: Vec<_> = Parser::new_ext(&markdown, OPTIONS).collect();
        for tag in [
            Tag::Emphasis,
            Tag::Strong,
            Tag::Strikethrough,
            Tag::List(Some(3)),
            Tag::List(None),
            Tag::BlockQuote(None),
        ] {
            assert!(events.contains(&Event::Start(tag)));
        }
    }

    #[test]
    fn native_source_retains_web_links_and_keeps_unsafe_links_and_images_inert() {
        let markdown = source(
            "[Site](<https://anilist.co>) <https://example.org> [ref][safe]\n\n\
             [File](file:///tmp/x) [script](javascript&#58;alert%281%29) \
             [relative](/anime/1) ![**cover**](https://example.org/a.png) \
             [![linked cover](https://example.org/b.png)](https://anilist.co)\n\n\
             [safe]: http://example.net\n",
            true,
        )
        .unwrap();
        assert_eq!(
            destinations(&markdown),
            [
                "https://anilist.co",
                "https://example.org",
                "http://example.net",
                "https://anilist.co"
            ]
        );
        for label in ["File", "script", "relative", "cover", "linked cover"] {
            assert!(markdown.contains(label));
        }
    }

    #[test]
    fn character_source_keeps_formatting_but_does_not_activate_links() {
        let markdown = source("**名前**<br>[site](https://anilist.co) ~!秘密!~", false).unwrap();
        assert!(markdown.starts_with("**名前**\n\nsite "));
        assert!(markdown.contains("Spoiler hidden"));
        assert!(!markdown.contains("秘密"));
        assert!(destinations(&markdown).is_empty());
    }

    #[test]
    fn native_source_handles_empty_descriptions_and_spoiler_reference_collisions() {
        assert!(source(" \n<br><p></p>", true).is_none());
        let markdown = source("~!hidden!~\n\n[Spoiler hidden]: https://example.org", true).unwrap();
        assert!(destinations(&markdown).is_empty());
        assert!(!markdown.contains("~!"));
    }

    #[test]
    fn web_link_policy_rejects_non_web_and_ambiguous_destinations() {
        for rejected in [
            "https:///anilist.co",
            "https://?host=anilist.co",
            "https://@anilist.co",
            "https://anilist.co@other.example",
            "https://anilist.co:99999",
            "https://anilist.co/a b",
            "https://anilist.co/\nx",
            "https://anilist.co\\x",
            "//anilist.co",
            "mailto:user@example.org",
            "javascript:alert(1)",
            "file:///tmp/x",
        ] {
            assert!(!is_web_link(rejected), "accepted {rejected:?}");
        }
        assert!(is_web_link("https://anilist.co/anime/1?x=a%20b#story"));
        assert!(is_web_link("http://example.org"));
    }
}
