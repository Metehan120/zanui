use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use yoru::{
    Ui,
    layout::StackLayout,
    utils::{Font, Size, Span},
    widgets::Text,
};

use super::{Context, description_source, links, slot};
use crate::yoru_frontend::{i18n::tr, theme};

const FONT_SIZE: f32 = 15.0;

pub(in crate::yoru_frontend::catalog) fn mount(ui: &mut Ui, cx: &Context, raw: &str) {
    let mut paragraphs = paragraphs(raw);
    if paragraphs.is_empty() {
        paragraphs.push(vec![Span::new(tr("no_synopsis_available_yet"))]);
    }
    ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |ui| {
        let notice = slot(ui);
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(10.0),
            |ui| {
                for spans in paragraphs {
                    let text: String = spans.iter().map(|span| span.text.as_str()).collect();
                    let cx = cx.clone();
                    super::super::measured_text_block(
                        ui,
                        &text,
                        FONT_SIZE,
                        Text::rich(spans)
                            .font_size(FONT_SIZE)
                            .color(theme::muted())
                            .on_link(move |ui, url| links::open(ui, &cx, notice, url.to_owned())),
                    );
                }
            },
        );
    });
}

#[derive(Default)]
struct Style {
    strong: usize,
    italic: usize,
    strike: usize,
    link: Option<String>,
}

impl Style {
    fn span(&self, text: impl Into<String>) -> Span {
        let mut span = Span::new(text);
        if self.strong > 0 {
            span = span.bold();
        }
        if self.italic > 0 {
            span = span.italic();
        }
        if self.strike > 0 {
            span = span.strikethrough();
        }
        if let Some(url) = &self.link {
            span = span.link(url.as_str()).color(theme::accent()).underline();
        }
        span
    }
}

fn web_link(raw: &str) -> Option<String> {
    let rest = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty()
        && !host.contains('@')
        && !raw
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\'))
    .then(|| raw.to_owned())
}

fn paragraphs(raw: &str) -> Vec<Vec<Span>> {
    let mut blocks = Vec::new();
    let mut spans = Vec::new();
    let mut lists = Vec::<Option<u64>>::new();
    let mut style = Style::default();
    let flush = |blocks: &mut Vec<Vec<Span>>, spans: &mut Vec<Span>| {
        if spans.iter().any(|span| !span.text.trim().is_empty()) {
            blocks.push(std::mem::take(spans));
        } else {
            spans.clear();
        }
    };
    let source = description_source(raw, true);
    for event in Parser::new_ext(&source, Options::ENABLE_STRIKETHROUGH) {
        match event {
            Event::Text(text) => spans.push(style.span(text.into_string())),
            Event::Code(text) => spans.push(style.span(text.into_string()).font(Font::Monospace)),
            Event::HardBreak => spans.push(Span::new("\n")),
            Event::SoftBreak => spans.push(Span::new(" ")),
            Event::Start(Tag::Strong | Tag::Heading { .. }) => style.strong += 1,
            Event::End(TagEnd::Strong | TagEnd::Heading(_)) => {
                style.strong = style.strong.saturating_sub(1);
                if matches!(event, Event::End(TagEnd::Heading(_))) {
                    flush(&mut blocks, &mut spans);
                }
            }
            Event::Start(Tag::Emphasis) => style.italic += 1,
            Event::End(TagEnd::Emphasis) => style.italic = style.italic.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => style.strike += 1,
            Event::End(TagEnd::Strikethrough) => style.strike = style.strike.saturating_sub(1),
            Event::Start(Tag::Link { dest_url, .. }) => style.link = web_link(&dest_url),
            Event::End(TagEnd::Link) => style.link = None,
            Event::Start(Tag::List(first)) => lists.push(first),
            Event::End(TagEnd::List(_)) => {
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                flush(&mut blocks, &mut spans);
                let indent = "  ".repeat(lists.len().saturating_sub(1));
                let marker = if let Some(Some(number)) = lists.last_mut() {
                    let prefix = format!("{number}. ");
                    *number = number.saturating_add(1);
                    prefix
                } else {
                    "•  ".into()
                };
                spans.push(Span::new(indent + &marker));
            }
            Event::End(TagEnd::Paragraph | TagEnd::Item) => flush(&mut blocks, &mut spans),
            _ => (),
        }
    }
    flush(&mut blocks, &mut spans);
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    use yoru::utils::Weight;

    #[test]
    fn story_preserves_emphasis_lists_and_safe_links_but_not_spoilers() {
        let parsed = paragraphs(
            "<i>Intro</i> **bold** ~!hidden!~<br><br>3. [Source](https://anilist.co)\n4. [File](file:///tmp/x)",
        );
        assert_eq!(parsed.len(), 3);
        assert!(
            parsed[0]
                .iter()
                .any(|span| span.text == "Intro" && span.italic)
        );
        assert!(
            parsed[0]
                .iter()
                .any(|span| span.text == "bold" && span.weight == Some(Weight::BOLD))
        );
        assert!(!parsed[0].iter().any(|span| span.text == "hidden"));
        assert_eq!(parsed[1][0].text, "3. ");
        assert_eq!(parsed[1][1].link.as_deref(), Some("https://anilist.co"));
        assert!(parsed[2][1].link.is_none());
    }
}
