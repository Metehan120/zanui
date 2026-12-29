//! What the page area says when it has no page to show, with the ways out of it.

use yoru::{
    Ui,
    layout::{Align, Justify, Padding, StackLayout},
    raw_elements::frame::Frame,
    utils::{Font, Icon, Size, TextAlign},
    widgets::Panel,
};
use zanui::backend::local_manga::SourceKind;

use super::{Active, CLEAR, Placeholder, Reader, Request, State, provider_preferences, theme, tr};
use crate::yoru_frontend::{
    controls::{ButtonHandle, detail_action},
    modal,
};

const TEXT_WIDTH: f32 = 460.0;

/// A place beyond the linked chapters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Gap {
    /// A chapter without a link.
    Unlinked(u32),
    /// Behind the last chapter there is.
    End,
}

/// The gap after `chapter`, which has no linked chapter after it.
pub(super) fn after(chapter: u32, total: Option<u32>) -> Gap {
    match chapter.checked_add(1) {
        Some(next) if total.is_none_or(|total| next <= total) => Gap::Unlinked(next),
        _ => Gap::End,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Card {
    Loading,
    PickOnline,
    /// No chapter is linked at all.
    Empty,
    /// `behind` is the open chapter that this one follows.
    Unlinked {
        chapter: u32,
        behind: Option<u32>,
    },
    End {
        chapter: u32,
    },
    /// The linked folder or archive is gone.
    Moved {
        chapter: u32,
    },
    PageFailed,
}

impl State {
    pub(super) fn card(&self) -> Option<Card> {
        let open = match &self.active {
            Some(Active::Local { chapter, .. }) => Some(*chapter),
            _ => None,
        };
        match (self.gap, open) {
            (Some(Gap::Unlinked(chapter)), behind) => {
                return Some(Card::Unlinked { chapter, behind });
            }
            (Some(Gap::End), Some(chapter)) => return Some(Card::End { chapter }),
            _ => {}
        }
        if self.active.is_some() {
            if self.view.as_ref().is_some_and(|view| view.has(self.page)) {
                return None;
            }
            return Some(match open {
                Some(chapter) if self.source_gone => Card::Moved { chapter },
                _ if self.failed.contains_key(&self.page) && self.flight.is_none() => {
                    Card::PageFailed
                }
                _ => Card::Loading,
            });
        }
        Some(if self.manga.is_none() {
            if self.work {
                Card::Loading
            } else {
                Card::PageFailed
            }
        } else if self.start_online {
            Card::PickOnline
        } else {
            Card::Empty
        })
    }
}

impl Reader {
    pub(super) fn placeholder(&self, ui: &mut Ui) -> Placeholder {
        let mut frame = Frame::new(Size::Fill, Size::Fill, CLEAR);
        frame.geometry.layer = 2;
        let frame = ui.frame(frame);
        let mut content = frame;
        ui.child_of(frame, |ui| {
            content = ui.stack(
                StackLayout::vertical(Size::Fill, Size::Fill)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .gap(12.0)
                    .padding(Padding::symmetric(16.0, 24.0)),
                |_| {},
            );
        });
        Placeholder { frame, content }
    }

    pub(super) fn draw_card(&self, ui: &mut Ui, card: Option<Card>) {
        let (frame, content) = {
            let s = self.0.borrow();
            let p = &s.nodes.as_ref().unwrap().placeholder;
            (p.frame, p.content)
        };
        if let Some(mut frame) = ui.frame_mut(frame) {
            frame.visible = card.is_some();
        }
        ui.clear_children(content);
        let Some(card) = card else { return };
        let local = {
            let s = self.0.borrow();
            s.manga.is_some() && !s.start_online
        };
        let fullscreen = self.fullscreen();
        let numbered = |key, chapter: u32| tr(key).replace("{chapter}", &chapter.to_string());
        let (heading, detail) = match card {
            Card::Loading => (
                tr("loading_page").to_owned(),
                if local {
                    tr("preparing_your_local_chapter")
                } else {
                    ""
                },
            ),
            Card::PickOnline => (
                tr("your_next_chapter_awaits").to_owned(),
                tr("select_a_chapter_to_begin"),
            ),
            Card::Empty => (
                tr("reader_card_empty").to_owned(),
                tr("reader_card_empty_hint"),
            ),
            Card::Unlinked { chapter, .. } => (
                numbered("reader_card_unlinked", chapter),
                tr("reader_card_unlinked_hint"),
            ),
            Card::End { .. } => (tr("reader_card_end").to_owned(), ""),
            Card::Moved { chapter } => (
                numbered("reader_card_moved", chapter),
                tr("reader_card_moved_hint"),
            ),
            Card::PageFailed => (
                tr("page_unavailable").to_owned(),
                tr("try_loading_this_page_again"),
            ),
        };
        let body = |ui: &mut Ui| {
            theme::text(&heading)
                .bold()
                .font_size(18.0)
                .width(Size::Auto)
                .selectable(false)
                .build(ui);
            if !detail.is_empty() {
                theme::text(detail)
                    .font_size(13.0)
                    .color(theme::muted())
                    .width(Size::Px(TEXT_WIDTH))
                    .height(Size::Auto)
                    .align(TextAlign::Center)
                    .selectable(false)
                    .build(ui);
            }
            let link = match card {
                Card::Empty => {
                    let next = self.0.borrow().link_number.trim().parse().unwrap_or(1);
                    Some(next)
                }
                Card::Unlinked { chapter, .. } | Card::Moved { chapter } => Some(chapter),
                _ => None,
            };
            if let Some(chapter) = link {
                buttons(ui, |ui| self.link_buttons(ui, chapter, card));
            }
            buttons(ui, |ui| self.way_buttons(ui, card));
        };
        ui.child_of(content, |ui| {
            if !fullscreen {
                return body(ui);
            }
            // The words must stay readable on a backdrop that is not the theme's.
            Panel::new(Size::Auto, Size::Auto, theme::surface())
                .radius(theme::radius(12))
                .border(theme::border_width(), theme::border())
                .build(ui, |ui| {
                    ui.stack(
                        StackLayout::vertical(Size::Auto, Size::Auto)
                            .align(Align::Center)
                            .gap(12.0)
                            .padding(24.0),
                        body,
                    );
                });
        });
    }

    fn link_buttons(&self, ui: &mut Ui, chapter: u32, card: Card) {
        self.even_button(
            ui,
            tr("discover_chapters"),
            Icon::Search,
            card == Card::Empty,
            Self::pick_discovery,
        );
        self.even_button(
            ui,
            tr("reader_link_folder"),
            Icon::FolderOpen,
            card != Card::Empty,
            move |r, ui| r.link_chapter(ui, chapter, SourceKind::Folder),
        );
        self.even_button(
            ui,
            tr("reader_link_archive"),
            Icon::FileText,
            false,
            move |r, ui| r.link_chapter(ui, chapter, SourceKind::Cbz),
        );
    }

    /// The buttons that do not link anything.
    fn way_buttons(&self, ui: &mut Ui, card: Card) {
        let (manual, linked) = {
            let s = self.0.borrow();
            let linked = s
                .manga
                .as_ref()
                .is_some_and(|manga| !manga.chapters.is_empty());
            (s.media.manual, linked)
        };
        match card {
            Card::PickOnline => {
                self.even_button(
                    ui,
                    tr("read_online_manga"),
                    Icon::Globe,
                    true,
                    Self::show_sources,
                );
            }
            Card::PageFailed => {
                self.even_button(ui, tr("retry"), Icon::RotateCcw, true, Self::retry);
            }
            Card::Moved { .. } => {
                self.even_button(ui, tr("retry"), Icon::RotateCcw, false, Self::retry);
                self.even_button(
                    ui,
                    tr("reader_remove_link"),
                    Icon::Unlink,
                    false,
                    Self::remove_current,
                );
            }
            Card::Unlinked {
                behind: Some(chapter),
                ..
            }
            | Card::End { chapter } => {
                let title = tr("reader_back_to_chapter").replace("{chapter}", &chapter.to_string());
                self.even_button(ui, &title, Icon::ArrowLeft, false, |r, ui| {
                    r.step(ui, false);
                });
            }
            Card::Unlinked { behind: None, .. } if linked => {
                self.even_button(
                    ui,
                    tr("select_chapter"),
                    Icon::List,
                    false,
                    Self::chapter_dialog,
                );
            }
            _ => {}
        }
        let links = matches!(
            card,
            Card::Empty | Card::Unlinked { .. } | Card::Moved { .. }
        );
        if links && !manual {
            self.even_button(
                ui,
                tr("read_online_manga"),
                Icon::Globe,
                false,
                Self::read_online,
            );
        }
    }

    pub(super) fn card_button(
        &self,
        ui: &mut Ui,
        title: &str,
        icon: Icon,
        emphasis: bool,
        f: impl Fn(&Self, &mut Ui) + 'static,
    ) {
        let button = detail_action(ui, title, icon, emphasis, true);
        self.on_card_button(ui, button, f);
    }

    /// As wide as the others on the card, so that a row of three has one in the middle.
    fn even_button(
        &self,
        ui: &mut Ui,
        title: &str,
        icon: Icon,
        emphasis: bool,
        f: impl Fn(&Self, &mut Ui) + 'static,
    ) {
        let button = detail_action(ui, title, icon, emphasis, true);
        let titles = [
            title,
            tr("discover_chapters"),
            tr("reader_link_folder"),
            tr("reader_link_archive"),
            tr("read_online_manga"),
        ];
        let width = titles
            .into_iter()
            .filter_map(|title| ui.text_width(title, 13.0, Font::Default))
            .fold(0.0, f32::max)
            .ceil()
            + 52.0;
        let style = if emphasis {
            modal::primary_style()
        } else {
            theme::glass_button()
        };
        button.set_size(ui, width, theme::ACTION_HEIGHT, style);
        self.on_card_button(ui, button, f);
    }

    fn on_card_button(
        &self,
        ui: &mut Ui,
        button: ButtonHandle,
        f: impl Fn(&Self, &mut Ui) + 'static,
    ) {
        let r = self.clone();
        let root = button.root;
        button.set_on_click(ui, move |ui| {
            r.0.borrow_mut().anchor = Some(root);
            f(&r, ui);
        });
    }

    /// Opens the online sources, where they were left if this title was read online before.
    pub(super) fn read_online(&self, ui: &mut Ui) {
        let request = {
            let s = self.0.borrow();
            s.preferences
                .online_resume
                .get(&s.media.key)
                .cloned()
                .map_or(Request::Providers, |saved| {
                    Request::Resume(
                        saved,
                        provider_preferences::title_filter(&s.cx.settings.borrow()),
                    )
                })
        };
        self.show_sources(ui);
        self.browse_task(ui, request);
    }
}

fn buttons(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    ui.stack(
        StackLayout::horizontal(Size::Auto, Size::Auto).gap(8.0),
        content,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chapter_after_the_last_link_is_offered_until_the_title_ends() {
        assert_eq!(after(7, None), Gap::Unlinked(8));
        assert_eq!(after(7, Some(8)), Gap::Unlinked(8));
        assert_eq!(after(8, Some(8)), Gap::End);
        assert_eq!(after(9, Some(8)), Gap::End);
        assert_eq!(after(u32::MAX, None), Gap::End);
    }
}
