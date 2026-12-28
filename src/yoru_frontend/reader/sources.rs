//! The dialog that links local chapters and picks online ones.

use std::{sync::Arc, time::Duration};

use yoru::{
    NodeId, Ui,
    layout::{Align, Justify, StackLayout},
    raw_elements::frame::Frame,
    utils::{Color, Cursor, Icon, Size},
    widgets::{Panel, Popover, PopoverStyle, Text},
};
use zanui::backend::{local_manga::SourceKind, manga_plugins::TitleFilter};

use super::{
    Active, Browse, CLEAR, Choice, LinkEdit, Reader, Request, discovery, label,
    provider_preferences, row, theme, tr,
};
use crate::yoru_frontend::{
    action,
    controls::Button,
    modal::{self, Dialog},
};

const WIDTH: f32 = 640.0;
const HEIGHT: f32 = 660.0;
pub(super) const ENTRY_HEIGHT: f32 = 42.0;
const ASK_WIDTH: f32 = 340.0;

pub(super) struct Open {
    dialog: Dialog,
    note: NodeId,
}

impl Open {
    pub(super) fn set_note(&self, ui: &mut Ui, note: &str) {
        if ui.root_of(self.note).is_some() {
            Text::set_text(ui, self.note, note);
        }
    }
}

fn title(ui: &mut Ui, text: &str) {
    theme::text(text)
        .bold()
        .font_size(15.0)
        .width(Size::Fill)
        .height(Size::Auto)
        .selectable(false)
        .build(ui);
}

pub(super) fn hint(ui: &mut Ui, text: &str) {
    theme::text(text)
        .font_size(13.0)
        .color(theme::muted())
        .width(Size::Fill)
        .height(Size::Auto)
        .selectable(false)
        .build(ui);
}

/// A titled box for one way to do something.
fn section(ui: &mut Ui, name: &str, about: &str, content: impl FnOnce(&mut Ui)) {
    Panel::new(
        Size::Fill,
        Size::Auto,
        theme::alpha(theme::background(), 110),
    )
    .radius(theme::radius(12))
    .border(theme::border_width(), theme::border())
    .build(ui, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto)
                .padding(16.0)
                .gap(10.0),
            |ui| {
                title(ui, name);
                if !about.is_empty() {
                    hint(ui, about);
                }
                content(ui);
            },
        );
    });
}

/// One thing to choose from a list.
pub(super) fn entry(
    ui: &mut Ui,
    name: &str,
    detail: &str,
    current: bool,
    click: impl Fn(&mut Ui) + 'static,
) {
    let resting = if current {
        theme::alpha(theme::accent(), 36)
    } else {
        CLEAR
    };
    let hovered: Color = if current {
        theme::alpha(theme::accent(), 60)
    } else {
        theme::control_hover()
    };
    let mut frame =
        Frame::new(Size::Fill, Size::Px(ENTRY_HEIGHT), resting).radius(theme::radius(8));
    frame.cursor = Some(Cursor::Click);
    frame.set_on_hover(move |_, (mut style, _)| style.color = hovered);
    frame.set_on_leave(move |_, (mut style, _)| style.color = resting);
    frame.set_on_click(move |ui, _| click(ui));
    let node = ui.frame(frame);
    ui.child_of(node, |ui| {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Fill)
                .padding(yoru::layout::Padding::symmetric(12.0, 0.0))
                .gap(12.0)
                .align(Align::Center),
            |ui| {
                let line = |text: &str| {
                    theme::text(text)
                        .font_size(13.0)
                        .width(Size::Fill)
                        .max_lines(1)
                        .ellipsis()
                        .selectable(false)
                };
                line(name).bold().build(ui);
                if !detail.is_empty() {
                    line(detail).color(theme::muted()).build(ui);
                }
                let (icon, color) = if current {
                    (Icon::Check, theme::accent())
                } else {
                    (Icon::ChevronRight, theme::muted())
                };
                theme::icon(icon, 15.0, color).build(ui);
            },
        );
    });
}

impl Reader {
    /// Draws the sources dialog for what is being chosen, or closes it.
    pub(super) fn panel(&self, ui: &mut Ui) {
        let (host, shown, open, status) = {
            let mut s = self.0.borrow_mut();
            let open = s.sources.take();
            (
                s.cx.modals.clone(),
                s.source_panel,
                open.filter(|open| ui.root_of(open.dialog.body.root).is_some()),
                s.status.clone(),
            )
        };
        if !shown {
            if open.is_some() {
                host.close(ui);
            }
            return;
        }
        let open = open.unwrap_or_else(|| {
            let dialog = host.show_wide(ui, tr("source"), WIDTH, HEIGHT);
            let mut note = dialog.footer;
            ui.child_of(dialog.footer, |ui| {
                ui.stack(
                    StackLayout::horizontal(Size::Fill, Size::Auto)
                        .gap(12.0)
                        .align(Align::Center),
                    |ui| {
                        note = theme::text(&status)
                            .font_size(13.0)
                            .color(theme::muted())
                            .width(Size::Fill)
                            .height(Size::Auto)
                            .build(ui);
                        let host = host.clone();
                        action(
                            ui,
                            tr("close").trim_end_matches(['×', ' ']),
                            88.0,
                            move |ui| host.close(ui),
                        );
                    },
                );
            });
            Open { dialog, note }
        });
        let body = open.dialog.body;
        self.0.borrow_mut().sources = Some(open);
        body.clear(ui);
        body.add(ui, |ui| self.sources_body(ui));
    }

    /// The dialog can be closed without the reader being told.
    pub(super) fn follow_sources(&self, ui: &mut Ui) {
        {
            let mut s = self.0.borrow_mut();
            let closed = s
                .sources
                .as_ref()
                .is_some_and(|open| ui.root_of(open.dialog.body.root).is_none());
            if !closed {
                return;
            }
            s.sources = None;
            s.source_panel = false;
        }
        self.focus_view(ui);
    }

    fn sources_body(&self, ui: &mut Ui) {
        let (browse, scan, manual) = {
            let s = self.0.borrow();
            (s.browse.clone(), s.discovery.clone(), s.media.manual)
        };
        if !manual {
            self.source_tabs(ui, browse.is_some());
        }
        match (browse, scan) {
            (Some(browse), _) => self.online_sources(ui, browse),
            (None, Some(scan)) => self.discovery_panel(ui, &scan),
            (None, None) => self.local_sources(ui),
        }
    }

    /// Asks below the button that was used, before a link is replaced or removed.
    pub(super) fn ask(&self, ui: &mut Ui, edit: LinkEdit) {
        self.stop_asking(ui);
        let (anchor, root, busy) = {
            let s = self.0.borrow();
            let root = s.nodes.as_ref().unwrap().root;
            let anchor = s.anchor.filter(|&node| ui.root_of(node).is_some());
            let busy = s.sources.as_ref().map(|open| open.dialog.busy.clone());
            (anchor.unwrap_or(root), root, busy)
        };
        // Escape must not close the dialog behind the question too.
        if let Some(busy) = &busy {
            busy.set(true);
        }
        let name = tr(if edit.selected.is_some() {
            "rd_replace_link"
        } else {
            "rd_unlink"
        });
        let about = tr("rd_unlink_body").replace("{chapter}", &edit.chapter.to_string());
        let r = self.clone();
        let popover = Popover::new(Size::Px(ASK_WIDTH), Size::Auto)
            .style(PopoverStyle {
                background: theme::surface(),
                border_color: theme::border(),
                border_width: theme::border_width(),
                radius: theme::radius(12),
                shadow: Color::rgba(0, 0, 0, 90),
            })
            .on_close(move |ui| {
                // Not before every handler of the same key has seen that it was open.
                let r = r.clone();
                ui.after(root, Duration::from_millis(30), move |ui, _| {
                    r.stop_asking(ui);
                });
            })
            .build(ui, |ui| {
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto)
                        .padding(16.0)
                        .gap(10.0),
                    |ui| {
                        title(ui, name);
                        hint(ui, &about);
                        ui.stack(
                            StackLayout::horizontal(Size::Fill, Size::Auto)
                                .gap(8.0)
                                .justify(Justify::End),
                            |ui| {
                                let r = self.clone();
                                action(ui, tr("cancel"), 82.0, move |ui| r.stop_asking(ui));
                                let r = self.clone();
                                modal::primary(tr("rd_confirm"), 96.0)
                                    .on_click(move |ui| {
                                        r.stop_asking(ui);
                                        r.edit_link(ui, edit.clone());
                                    })
                                    .build(ui);
                            },
                        );
                    },
                );
            });
        popover.open_below(ui, anchor);
        self.0.borrow_mut().asking = Some(popover);
    }

    fn stop_asking(&self, ui: &mut Ui) {
        let (popover, busy) = {
            let mut s = self.0.borrow_mut();
            let busy = s.sources.as_ref().map(|open| open.dialog.busy.clone());
            (s.asking.take(), busy)
        };
        if let Some(popover) = popover {
            popover.remove(ui);
            if let Some(busy) = busy {
                busy.set(false);
            }
        }
    }

    fn source_tabs(&self, ui: &mut Ui, online: bool) {
        let width = (WIDTH - 32.0 - 8.0) / 2.0 - 6.0;
        row(ui, |ui| {
            for (name, icon, tab) in [
                (tr("local_chapter_setup"), Icon::FolderOpen, false),
                (tr("read_online_manga"), Icon::Globe, true),
            ] {
                let r = self.clone();
                Button::new(name, width, theme::ACTION_HEIGHT)
                    .icon(icon)
                    .style(theme::segment(tab == online))
                    .on_click(move |ui| {
                        if tab == online {
                            return;
                        }
                        if !tab {
                            return r.browse(ui, None);
                        }
                        let open = match &r.0.borrow().active {
                            Some(Active::Online(release)) => {
                                release.browse_back.as_deref().cloned()
                            }
                            _ => None,
                        };
                        match open {
                            Some(chapters) => r.browse(ui, Some(chapters)),
                            None => r.browse_task(ui, Request::Providers),
                        }
                    })
                    .build(ui);
            }
        });
    }

    fn local_sources(&self, ui: &mut Ui) {
        let (chapters, number, conflicts, open) = {
            let s = self.0.borrow();
            let chapters: Vec<_> = s
                .manga
                .iter()
                .flat_map(|manga| &manga.chapters)
                .map(|(&chapter, source)| {
                    let name = source.path.file_name().unwrap_or(source.path.as_os_str());
                    (chapter, name.to_string_lossy().into_owned())
                })
                .collect();
            let open = match &s.active {
                Some(Active::Local { chapter, .. }) => Some(*chapter),
                _ => None,
            };
            (
                chapters,
                s.link_number.clone(),
                s.discovery_conflicts.clone(),
                open,
            )
        };
        section(ui, tr("discover_chapters"), tr("rd_folder_help"), |ui| {
            row(ui, |ui| {
                self.card_button(
                    ui,
                    tr("discover_chapters"),
                    Icon::Search,
                    true,
                    Self::pick_discovery,
                );
            });
            if !conflicts.is_empty() {
                discovery::conflicts_panel(ui, &conflicts);
            }
        });
        section(
            ui,
            tr("reader_source_link_one"),
            tr("reader_source_link_one_hint"),
            |ui| {
                ui.stack(
                    StackLayout::horizontal(Size::Fill, Size::Auto)
                        .align(Align::Center)
                        .gap(8.0),
                    |ui| {
                        let r = self.clone();
                        let input = theme::input(84.0)
                            .placeholder(tr("chapter"))
                            .on_change(move |_, value| {
                                r.0.borrow_mut().link_number = value.into();
                            })
                            .build(ui);
                        input.set_text(ui, &number);
                        self.card_button(
                            ui,
                            tr("reader_link_folder"),
                            Icon::FolderOpen,
                            false,
                            |r, ui| r.pick_link(ui, SourceKind::Folder),
                        );
                        self.card_button(
                            ui,
                            tr("reader_link_archive"),
                            Icon::FileText,
                            false,
                            |r, ui| r.pick_link(ui, SourceKind::Cbz),
                        );
                        if !chapters.is_empty() {
                            self.card_button(
                                ui,
                                tr("reader_remove_link"),
                                Icon::Unlink,
                                false,
                                Self::unlink,
                            );
                        }
                    },
                );
            },
        );
        if chapters.is_empty() {
            hint(ui, tr("reader_supported_chapter_sources"));
            return;
        }
        section(ui, tr("reader_source_linked"), "", |ui| {
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto).gap(2.0),
                |ui| {
                    for (chapter, file) in chapters {
                        let r = self.clone();
                        let name = tr("rd_chapter_n").replace("{chapter}", &chapter.to_string());
                        entry(ui, &name, &file, open == Some(chapter), move |ui| {
                            let busy = r.0.borrow().work;
                            if !busy {
                                r.local_chapter(ui, chapter, None);
                            }
                        });
                    }
                },
            );
            row(ui, |ui| {
                self.card_button(
                    ui,
                    tr("reload_chapters"),
                    Icon::RefreshCw,
                    false,
                    Self::reload,
                );
            });
        });
    }

    /// The way back to the step before.
    fn step_back(&self, ui: &mut Ui, name: &str, f: impl Fn(&Self, &mut Ui) + 'static) {
        row(ui, |ui| {
            self.card_button(ui, name, Icon::ArrowLeft, false, f)
        });
    }

    fn online_sources(&self, ui: &mut Ui, browse: Browse) {
        self.retry_row(ui);
        match browse {
            Browse::Providers(providers) => {
                let resume = {
                    let s = self.0.borrow();
                    s.preferences.online_resume.get(&s.media.key).cloned()
                };
                if let Some(saved) = resume {
                    section(ui, tr("resume_reading"), &saved.title, |ui| {
                        row(ui, |ui| {
                            self.card_button(
                                ui,
                                tr("resume_reading"),
                                Icon::Play,
                                true,
                                Self::read_online,
                            );
                        });
                    });
                }
                let about = if providers.is_empty() {
                    tr("rd_no_providers")
                } else {
                    ""
                };
                section(ui, tr("online_reader_pick_provider"), about, |ui| {
                    self.choices(ui, providers, None, |r, ui, provider| {
                        r.browse(ui, Some(Browse::Search(provider)));
                    });
                });
            }
            Browse::Search(provider) => {
                self.step_back(ui, tr("online_reader_pick_provider"), |r, ui| {
                    r.browse_task(ui, Request::Providers)
                });
                let filter =
                    provider_preferences::title_filter(&self.0.borrow().cx.settings.borrow());
                let filter = tr(match filter {
                    TitleFilter::AllAges => "rd_filter_all_ages",
                    TitleFilter::Teen => "rd_filter_all_ages_teen",
                    TitleFilter::Adult => "rd_filter_all_ages_teen_adult",
                });
                let about = tr("rd_search_in")
                    .replace("{provider}", &provider.label)
                    .replace("{filter}", filter);
                let name = {
                    let s = self.0.borrow();
                    s.manga.as_ref().map(|m| m.title.clone())
                };
                section(ui, tr("search"), &about, |ui| {
                    row(ui, |ui| {
                        let r = self.clone();
                        let p = provider.clone();
                        let input = theme::input(400.0)
                            .placeholder(tr("online_reader_search_hint"))
                            .on_submit(move |ui, query| r.search(ui, p.clone(), query))
                            .build(ui);
                        input.set_text(ui, &name.unwrap_or_default());
                        self.card_button(ui, tr("search"), Icon::Search, true, move |r, ui| {
                            r.search(ui, provider.clone(), &input.text());
                        });
                    });
                });
            }
            Browse::Titles { provider, titles } => {
                let p = provider.clone();
                self.step_back(ui, tr("search"), move |r, ui| {
                    r.browse(ui, Some(Browse::Search(p.clone())))
                });
                let about = if titles.is_empty() {
                    tr("online_reader_no_titles")
                } else {
                    &provider.label
                };
                section(ui, tr("online_reader_pick_title"), about, |ui| {
                    let provider = provider.clone();
                    self.choices(ui, titles, None, move |r, ui, title| {
                        r.browse_task(ui, Request::Releases(provider.clone(), title));
                    });
                });
            }
            Browse::Chapters {
                provider,
                title,
                chapters,
            } => {
                let p = provider.clone();
                self.step_back(ui, tr("search"), move |r, ui| {
                    r.browse(ui, Some(Browse::Search(p.clone())))
                });
                if chapters.is_empty() {
                    section(ui, &title.label, tr("online_reader_no_chapters"), |_| {});
                    return;
                }
                let open = match &self.0.borrow().active {
                    Some(Active::Online(release)) => Some(release.target.chapter_id.clone()),
                    _ => None,
                };
                let name = title.label.clone();
                section(ui, &name, tr("online_reader_pick_chapter"), |ui| {
                    let list = chapters.clone();
                    self.choices(ui, chapters, open, move |r, ui, chapter| {
                        r.browse_task(
                            ui,
                            Request::Resolve(
                                provider.clone(),
                                title.clone(),
                                list.clone(),
                                chapter,
                            ),
                        );
                    });
                });
            }
            Browse::Approve(release) => {
                let about = tr("rd_release_summary")
                    .replace("{title}", &release.target.title)
                    .replace("{label}", &release.label)
                    .replace("{count}", &release.pages.len().to_string());
                section(ui, &release.label, &about, |ui| {
                    let hosts: Vec<_> = release.pages.hosts().iter().cloned().collect();
                    label(
                        ui,
                        &format!("Allow page image requests to: {}", hosts.join(", ")),
                    );
                    row(ui, |ui| {
                        let back = release.browse_back.as_deref().cloned();
                        let approved = release.clone();
                        self.card_button(
                            ui,
                            tr("rd_allow_and_read"),
                            Icon::Check,
                            true,
                            move |r, ui| r.approve(ui, approved.clone()),
                        );
                        self.button(ui, tr("cancel"), 80.0, move |r, ui| {
                            r.browse(ui, back.clone());
                        });
                    });
                });
            }
        }
    }

    fn choices(
        &self,
        ui: &mut Ui,
        choices: Arc<[Choice]>,
        current: Option<String>,
        apply: impl Fn(&Self, &mut Ui, Choice) + Clone + 'static,
    ) {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(2.0),
            |ui| {
                for choice in choices.iter() {
                    let (r, apply, picked) = (self.clone(), apply.clone(), choice.clone());
                    let open = current.as_ref() == Some(&choice.id);
                    entry(ui, &choice.label, "", open, move |ui| {
                        apply(&r, ui, picked.clone());
                    });
                }
            },
        );
    }
}
