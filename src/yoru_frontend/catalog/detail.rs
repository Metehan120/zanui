use crate::yoru_frontend::{
    i18n::tr,
    jumps::{Anchor, Jump, Sections},
    theme,
};
use std::{cell::Cell, rc::Rc, sync::LazyLock};

use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use regex::Regex;
use yoru::{NodeId, Ui, utils::Size, widgets::ScrollArea};
use zanui::backend::{
    anilist::ANILIST_CLIENT,
    cache::{AnimePage, MediaKind},
};

use super::{
    Context, PageTarget, Route, Update, action, cache_first, detail_hero, feed, image_url, label,
    link, media_id, replace, slot, styled_text_block, wrapped,
};

pub(super) mod links;
mod relations;
pub(super) mod story;

#[derive(Clone)]
struct Detail {
    context: Context,
    id: u32,
    scroll: NodeId,
    request: NodeId,
    notice: NodeId,
    overview: NodeId,
    related: NodeId,
    has_banner: Rc<Cell<bool>>,
    rendered: Rc<Cell<Option<(u64, bool)>>>,
    loading: Rc<Cell<bool>>,
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, id: u32) {
    let scroll = ScrollArea::new(Size::Fill, Size::Fill)
        .padding(detail_hero::page_padding(ui.window_size().x()))
        .scroll_bar(true)
        .build(ui, |_| {});
    crate::yoru_frontend::drag_scroll::vertical(scroll.root);
    ui.on_update(scroll.root, move |ui, _| {
        let padding = detail_hero::page_padding(ui.window_size().x());
        if let Some(mut content) = ui.stack_mut(scroll.content)
            && content.padding.left != padding.left
        {
            content.padding = padding;
        }
    });
    scroll.add(ui, |ui| {
        if media_id(id as usize).is_none() {
            label(ui, "This AniList ID is invalid.");
            return;
        }
        let detail = Detail {
            context: cx.clipped_to(scroll.root),
            id,
            scroll: scroll.root,
            request: slot(ui),
            overview: slot(ui),
            notice: slot(ui),
            related: slot(ui),
            has_banner: Rc::default(),
            rendered: Rc::new(Cell::new(None)),
            loading: Rc::default(),
        };
        detail.load(ui, false);
        cx.refresh_action(ui, move |ui| detail.load(ui, true));
    });
}

impl Detail {
    fn load(&self, ui: &mut Ui, force: bool) {
        if self.loading.replace(true) {
            return;
        }
        // Only announce a blank page; cached details replace this as soon as they arrive.
        if self.rendered.get().is_none() {
            // Open with whatever a card already showed, then fill in the rest.
            if let Some(known) = super::recall(self.id) {
                self.show(ui, &known, false);
                replace(ui, self.notice, |ui| label(ui, "Loading full details…"));
            } else {
                replace(ui, self.notice, |ui| label(ui, "Loading title…"));
            }
        } else {
            ui.clear_children(self.notice);
        }
        replace(ui, self.request, |ui| {
            let request = slot(ui);
            let id = self.id;
            let view = self.clone();
            cache_first(
                ui,
                &self.context,
                request,
                async move { ANILIST_CLIENT.cached_media_by_id(id).await },
                async move {
                    if force {
                        ANILIST_CLIENT.refresh_media_by_id(id).await
                    } else {
                        ANILIST_CLIENT.get_media_by_id(id).await
                    }
                    .map_err(|error| error.to_string())
                },
                move |ui, update| match update {
                    Update::Preview(page) => {
                        view.show(ui, &page, false);
                        ui.clear_children(view.notice);
                    }
                    Update::Finished(Ok(page)) => {
                        view.loading.set(false);
                        view.show(ui, &page, force);
                        ui.clear_children(view.notice);
                    }
                    Update::Finished(Err(error)) => {
                        view.loading.set(false);
                        replace(ui, view.notice, |ui| {
                            let prefix = if view.rendered.get().is_some() {
                                "Could not refresh cached details"
                            } else {
                                "Could not load this title"
                            };
                            wrapped(ui, &format!("{prefix}: {error}"));
                            let view = view.clone();
                            action(ui, "Retry", 84.0, move |ui| view.load(ui, force));
                        });
                    }
                },
            );
        });
    }

    fn show(&self, ui: &mut Ui, page: &AnimePage, force: bool) {
        let allow_adult = self.context.settings.borrow().enable_hentai;
        let blocked = page.is_adult == Some(true) && !allow_adult;
        if !blocked {
            let mut recent = self.context.recent.borrow_mut();
            recent.retain(|old| old.id != page.id);
            recent.insert(0, page.clone());
            recent.truncate(3);
        }
        let previous = self.rendered.replace(Some((page.fetched_at, blocked)));
        if !force && previous == Some((page.fetched_at, blocked)) {
            return;
        }
        self.has_banner
            .set(page.banner.as_ref().and_then(image_url).is_some());
        let mut sections = Sections::new(self.scroll, 0.0, detail_hero::PAGE_TOP - 12.0);
        sections.track(self.request);
        let overview_anchor = sections.next();
        sections.track(self.overview);
        sections.track(self.notice);
        replace(ui, self.overview, |ui| {
            if blocked {
                wrapped(ui, "This title is hidden by your adult-content setting.");
                link(ui, &self.context, "Settings", 108.0, Route::Settings);
            } else {
                let hero = detail_hero::mount(ui, &self.context, self.id, page);
                // The synopsis is the second child of `overview` (an 8 px gap).
                let mut overview = overview_anchor.sections(8.0);
                overview.track(hero);
                overview.mark(ui, &self.context, Jump::DetailStory);
            }
        });
        if blocked {
            let mut jumps = self.context.jumps.borrow_mut();
            for jump in [
                Jump::DetailStory,
                Jump::DetailRelations,
                Jump::DetailRecommendations,
            ] {
                jumps.remove(jump);
            }
            ui.clear_children(self.related);
        } else if previous.is_none_or(|(_, was_blocked)| was_blocked) {
            replace(ui, self.related, |ui| {
                related(
                    ui,
                    &self.context,
                    sections.next(),
                    self.id,
                    allow_adult,
                    page.media_type,
                    self.has_banner.clone(),
                )
            });
        }
    }
}

fn related(
    ui: &mut Ui,
    cx: &Context,
    anchor: Anchor,
    id: u32,
    include_adult: bool,
    media_type: Option<MediaKind>,
    has_banner: Rc<Cell<bool>>,
) {
    let banner = has_banner.clone();
    detail_hero::section(
        ui,
        move || banner.get(),
        |ui| {
            let scroll = anchor.viewport();
            let mut sections = anchor.sections(0.0);
            let anchor = sections.next();
            let connections = sections.track(slot(ui));
            relations::mount(ui, cx, connections, anchor, id, include_adult, has_banner);

            sections.track(detail_hero::spacer(ui, 28.0));
            sections.mark(ui, cx, Jump::DetailRecommendations);
            detail_hero::section_heading(ui, tr("you_might_also_like"));
            section_note(
                ui,
                if media_type == Some(MediaKind::Manga) {
                    tr("community_picks_for_your_next_read_ranked")
                } else {
                    tr("community_picks_for_your_next_watch_ranked")
                },
            );
            detail_hero::spacer(ui, 16.0);
            let results = slot(ui);
            feed::mount(
                ui,
                cx,
                results,
                scroll,
                PageTarget::Recommendations { id, include_adult },
                false,
            );
        },
    );
}

fn section_note(ui: &mut Ui, note: &str) {
    styled_text_block(ui, note, 13.0, |text| text.color(theme::muted()));
}

fn description_source(raw: &str, rich: bool) -> std::borrow::Cow<'_, str> {
    static MARKUP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?is)(?P<break><\s*br\s*/?\s*>|</\s*(?:p|div|li)\s*>)|</?[a-z][^<>]*>|(?P<spoiler>~!.*?!~)")
            .expect("AniList description markup pattern")
    });
    MARKUP.replace_all(raw, |caps: &regex::Captures<'_>| {
        if caps.name("break").is_some() {
            "\n\n"
        } else if caps.name("spoiler").is_some() {
            "[Spoiler hidden]"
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
}

pub(super) fn description(raw: &str) -> String {
    let plain = description_source(raw, false);
    let mut output = String::new();
    let mut lists = Vec::new();
    for event in Parser::new(&plain) {
        match event {
            Event::Text(text) | Event::Code(text) => output.push_str(&text),
            Event::HardBreak | Event::SoftBreak => output.push('\n'),
            Event::Start(Tag::List(start)) => lists.push(start),
            Event::Start(Tag::Item) => {
                if !output.is_empty() && !output.ends_with('\n') {
                    output.push('\n');
                }
                for _ in 1..lists.len() {
                    output.push_str("  ");
                }
                if let Some(Some(number)) = lists.last_mut() {
                    output.push_str(&format!("{number}. "));
                    *number = number.saturating_add(1);
                } else {
                    output.push_str("• ");
                }
            }
            Event::End(TagEnd::List(_)) => {
                lists.pop();
                if lists.is_empty() && !output.ends_with("\n\n") {
                    output.push('\n');
                }
            }
            Event::End(TagEnd::Item) if !output.ends_with('\n') => output.push('\n'),
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_)) => output.push_str("\n\n"),
            _ => (),
        }
    }
    output.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synopsis_keeps_list_markers() {
        assert_eq!(
            description("Intro\n\n- First\n- Second"),
            "Intro\n\n• First\n• Second"
        );
        assert_eq!(description("3. Third\n4. Fourth"), "3. Third\n4. Fourth");
    }

    #[test]
    fn synopsis_preserves_paragraphs_and_hides_spoilers() {
        assert_eq!(
            description("<b>A &amp; B</b><br/>*Second* ~!secret!~"),
            "A & B\n\nSecond [Spoiler hidden]"
        );
    }
}
