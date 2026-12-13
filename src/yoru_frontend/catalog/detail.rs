use crate::yoru_frontend::theme;
use std::{cell::Cell, rc::Rc, sync::LazyLock};

use pulldown_cmark::{Event, Parser, TagEnd};
use regex::Regex;
use yoru::{
    NodeId, Ui,
    layout::StackLayout,
    raw_elements::frame::Frame,
    utils::{Color, Size},
    widgets::ScrollArea,
};
use zanui::backend::{
    anilist::{ANILIST_CLIENT, RelationKind},
    cache::{AnimePage, MediaKind},
    settings::TitleLanguage,
};

use super::{
    Context, Listing, PageTarget, Route, Update, action, cache_first, detail_hero, feed,
    format_name, heading, kind_name, label, link, media_id, poster, replace, show_page, slot,
    styled_text_block, title, wrapped,
};

#[derive(Clone)]
struct Detail {
    context: Context,
    id: u32,
    scroll: NodeId,
    request: NodeId,
    notice: NodeId,
    overview: NodeId,
    related: NodeId,
    rendered: Rc<Cell<Option<(u64, bool)>>>,
    loading: Rc<Cell<bool>>,
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, id: u32) {
    let scroll = ScrollArea::new(Size::Fill, Size::Fill)
        .padding(detail_hero::PAGE_PADDING)
        .scroll_bar(true)
        .build(ui, |_| {});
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
            notice: slot(ui),
            overview: slot(ui),
            related: slot(ui),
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
        replace(ui, self.notice, |ui| {
            label(
                ui,
                if self.rendered.get().is_some() {
                    "Checking AniList…"
                } else {
                    "Loading title…"
                },
            );
        });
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
                        replace(ui, view.notice, |ui| {
                            label(ui, "Showing cached details while checking AniList…")
                        });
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
        let previous = self.rendered.replace(Some((page.fetched_at, blocked)));
        if !force && previous == Some((page.fetched_at, blocked)) {
            return;
        }
        replace(ui, self.overview, |ui| {
            if blocked {
                wrapped(ui, "This title is hidden by your adult-content setting.");
                link(ui, &self.context, "Settings", 108.0, Route::Settings);
            } else {
                detail_hero::mount(
                    ui,
                    &self.context,
                    self.id,
                    page,
                    &description(&page.description),
                );
            }
        });
        if blocked {
            ui.clear_children(self.related);
        } else if previous.is_none_or(|(_, was_blocked)| was_blocked) {
            replace(ui, self.related, |ui| {
                related(
                    ui,
                    &self.context,
                    self.scroll,
                    self.id,
                    allow_adult,
                    page.media_type,
                )
            });
        }
    }
}

fn related(
    ui: &mut Ui,
    cx: &Context,
    scroll: NodeId,
    id: u32,
    include_adult: bool,
    kind: Option<MediaKind>,
) {
    ui.frame(Frame::new(
        Size::Fill,
        Size::Px(16.0),
        Color::rgba(0, 0, 0, 0),
    ));
    detail_hero::divider(ui);
    heading(ui, "Prequels & sequels");
    label(ui, "Direct story connections from AniList");
    for (kind, name) in [
        (RelationKind::Prequel, "prequels"),
        (RelationKind::Sequel, "sequels"),
    ] {
        let results = slot(ui);
        show_page(
            ui,
            cx,
            results,
            PageTarget::Related {
                id,
                kind,
                include_adult,
            },
            Listing::Connections(name),
            false,
        );
    }

    ui.frame(Frame::new(
        Size::Fill,
        Size::Px(12.0),
        Color::rgba(0, 0, 0, 0),
    ));
    heading(ui, "You might also like");
    label(
        ui,
        if kind == Some(MediaKind::Manga) {
            "Community picks for your next read, ranked by AniList"
        } else {
            "Community picks for your next watch, ranked by AniList"
        },
    );
    let results = slot(ui);
    feed::mount(
        ui,
        cx,
        results,
        scroll,
        PageTarget::Recommendations { id, include_adult },
        false,
    );
}

pub(super) fn connection_card(
    ui: &mut Ui,
    cx: &Context,
    page: &AnimePage,
    language: TitleLanguage,
    kind: &str,
) {
    let panel = ui.frame(
        Frame::new(Size::Fill, Size::Auto, theme::surface())
            .border(1.0, theme::border())
            .radius(10),
    );
    ui.child_of(panel, |ui| {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .padding(12.0)
                .gap(12.0),
            |ui| {
                poster(ui, cx, &page.image, 72.0, 103.0);
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(4.0),
                    |ui| {
                        label(
                            ui,
                            if kind == "prequels" {
                                "Prequel"
                            } else {
                                "Sequel"
                            },
                        );
                        styled_text_block(ui, title(page, language), 16.0, |text| text.bold());
                        label(ui, page.format.map_or_else(|| kind_name(page), format_name));
                        if let Some(id) = media_id(page.id) {
                            link(ui, cx, "View details", 112.0, Route::Detail(id));
                        }
                    },
                );
            },
        );
    });
}

pub(super) fn description(raw: &str) -> String {
    static MARKUP: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?is)(?P<break><\s*br\s*/?\s*>|</\s*(?:p|div|li)\s*>)|</?[a-z][^<>]*>|(?P<spoiler>~!.*?!~)")
            .expect("AniList description markup pattern")
    });
    let plain = MARKUP.replace_all(raw, |caps: &regex::Captures<'_>| {
        if caps.name("break").is_some() {
            "\n\n"
        } else if caps.name("spoiler").is_some() {
            "[Spoiler hidden]"
        } else {
            ""
        }
    });
    let mut output = String::new();
    for event in Parser::new(&plain) {
        match event {
            Event::Text(text) | Event::Code(text) => output.push_str(&text),
            Event::HardBreak | Event::SoftBreak => output.push('\n'),
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item) => {
                output.push_str("\n\n")
            }
            _ => (),
        }
    }
    output.trim().to_owned()
}

pub(super) fn open_anilist(ui: &mut Ui, cx: &Context, notice: NodeId, id: u32, kind: MediaKind) {
    let path = match kind {
        MediaKind::Anime => "anime",
        MediaKind::Manga => "manga",
    };
    let url = format!("https://anilist.co/{path}/{id}");
    cx.task(
        ui,
        notice,
        async move {
            tokio::task::spawn_blocking(move || {
                #[cfg(target_os = "macos")]
                let mut command = std::process::Command::new("open");
                #[cfg(target_os = "windows")]
                let mut command = {
                    let mut command = std::process::Command::new("rundll32.exe");
                    command.arg("url.dll,FileProtocolHandler");
                    command
                };
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                let mut command = std::process::Command::new("xdg-open");
                command
                    .arg(&url)
                    .status()
                    .is_ok_and(|status| status.success())
                    .then_some(())
                    .ok_or(url)
            })
            .await
        },
        move |ui, result| {
            replace(ui, notice, |ui| match result {
                Ok(Ok(())) => (),
                Ok(Err(url)) => wrapped(
                    ui,
                    &format!("Could not open your browser. AniList page: {url}"),
                ),
                Err(error) => wrapped(ui, &format!("Could not open AniList: {error}")),
            });
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synopsis_preserves_paragraphs_and_hides_spoilers() {
        assert_eq!(
            description("<b>A &amp; B</b><br/>*Second* ~!secret!~"),
            "A & B\n\nSecond [Spoiler hidden]"
        );
    }
}
