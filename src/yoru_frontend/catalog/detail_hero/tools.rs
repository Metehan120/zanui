use std::time::Duration;

use yoru::{
    NodeId, Ui,
    layout::{Axis, StackLayout},
    utils::Size,
};
use zanui::backend::{
    cache::{AnimePage, MediaKind},
    community,
};

use super::super::{Context, Route, action, label, link, replace, slot, styled_text_block};
use crate::yoru_frontend::{controls::Button, i18n::tr, muted, theme, workspace};

const GAP: f32 = 8.0;
const ADD_WIDTH: f32 = 156.0;
const CHARACTER_WIDTH: f32 = 168.0;
const STAFF_WIDTH: f32 = 140.0;
const PEOPLE_WIDTH: f32 = CHARACTER_WIDTH + GAP + STAFF_WIDTH;
pub(super) const WIDE_WIDTH: f32 = ADD_WIDTH + GAP + PEOPLE_WIDTH;

pub(super) struct Tools {
    root: NodeId,
    actions: NodeId,
    library: NodeId,
    people: NodeId,
}

impl Tools {
    pub(super) fn layout(&self, ui: &mut Ui, column_width: Option<f32>, width: f32) {
        if let Some(mut root) = ui.stack_mut(self.root) {
            root.geometry.width = column_width.map_or(Size::Fill, Size::Px);
            root.padding.top = if column_width.is_some() { 10.0 } else { 0.0 };
        }
        let inline = width >= WIDE_WIDTH;
        if let Some(mut actions) = ui.stack_mut(self.actions) {
            actions.axis = if inline {
                Axis::Horizontal
            } else {
                Axis::Vertical
            };
        }
        if let Some(mut library) = ui.stack_mut(self.library) {
            library.geometry.width = if inline {
                Size::Px(ADD_WIDTH)
            } else {
                Size::Fill
            };
        }
        if let Some(mut people) = ui.stack_mut(self.people) {
            people.axis = if width >= PEOPLE_WIDTH {
                Axis::Horizontal
            } else {
                Axis::Vertical
            };
        }
    }
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, id: u32, page: &AnimePage) -> Tools {
    let (mut actions, mut library, mut people) = (None, None, None);
    let root = ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(GAP),
        |ui| {
            if page.media_type == Some(MediaKind::Manga) {
                link(ui, cx, tr("read_manga"), 118.0, Route::Reader(id));
            }
            actions = Some(ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto).gap(GAP),
                |ui| {
                    library = Some(slot(ui));
                    people = Some(ui.stack(
                        StackLayout::horizontal(Size::Fill, Size::Auto).gap(GAP),
                        |ui| {
                            for (kind, width) in [
                                (People::Characters, CHARACTER_WIDTH),
                                (People::Staff, STAFF_WIDTH),
                            ] {
                                let cx = cx.clone();
                                Button::new(kind.button(), width, 38.0)
                                    .style(theme::glass_button())
                                    .on_click(move |ui| kind.open(ui, &cx, id))
                                    .build(ui);
                            }
                        },
                    ));
                },
            ));
            let cx = cx.clone();
            super::theme::text("My library ↗")
                .font_size(12.0)
                .color(muted())
                .selectable(false)
                .change_cursor(yoru::utils::Cursor::Click)
                .on_click(move |ui| cx.navigate(ui, Route::Library))
                .build(ui);
        },
    );
    let library = library.unwrap();
    workspace::mount_detail_add(ui, cx, library, page);
    Tools {
        root,
        actions: actions.unwrap(),
        library,
        people: people.unwrap(),
    }
}

#[derive(Clone, Copy)]
enum People {
    Characters,
    Staff,
}

impl People {
    fn button(self) -> &'static str {
        match self {
            Self::Characters => tr("meet_the_characters"),
            Self::Staff => tr("view_staff_info"),
        }
    }

    fn open(self, ui: &mut Ui, cx: &Context, id: u32) {
        let dialog = cx.modals.show(ui, None, self.button(), 540.0);
        dialog.body.add(ui, |ui| {
            let results = slot(ui);
            self.load(ui, cx, results, id, 1);
        });
    }

    fn load(self, ui: &mut Ui, cx: &Context, results: NodeId, id: u32, page: u32) {
        replace(ui, results, |ui| label(ui, "Loading AniList credits…"));
        let context = cx.clone();
        cx.task(
            ui,
            results,
            async move {
                tokio::time::timeout(Duration::from_secs(70), async move {
                    match self {
                        Self::Characters => {
                            let data = community::media_characters(id, page).await?;
                            Ok::<_, String>((
                                data.items
                                    .into_iter()
                                    .map(|person| (person.name, person.native_name))
                                    .collect::<Vec<_>>(),
                                data.has_next_page,
                            ))
                        }
                        Self::Staff => {
                            let data = community::media_staff(id).await?;
                            Ok((
                                data.into_iter()
                                    .map(|person| (person.name, person.role))
                                    .collect(),
                                false,
                            ))
                        }
                    }
                })
                .await
                .unwrap_or_else(|_| Err("The AniList request timed out.".into()))
            },
            move |ui, result| {
                replace(ui, results, |ui| match result {
                    Ok((entries, has_next)) => {
                        if entries.is_empty() {
                            label(ui, "No credits listed for this title.");
                        }
                        for (name, note) in entries {
                            ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |ui| {
                                styled_text_block(ui, &name, 15.0, |text| text.bold());
                                if !note.is_empty() && name != note {
                                    styled_text_block(ui, &note, 13.0, |text| text.color(muted()));
                                }
                            });
                        }
                        super::super::row(ui, |ui| {
                            if page > 1 {
                                let cx = context.clone();
                                action(ui, "Previous", 95.0, move |ui| {
                                    self.load(ui, &cx, results, id, page - 1)
                                });
                            }
                            if has_next {
                                let cx = context.clone();
                                action(ui, "Next", 76.0, move |ui| {
                                    self.load(ui, &cx, results, id, page + 1)
                                });
                            }
                        });
                    }
                    Err(error) => {
                        super::super::wrapped(ui, &error);
                        let cx = context.clone();
                        action(ui, "Retry", 84.0, move |ui| {
                            self.load(ui, &cx, results, id, page)
                        });
                    }
                });
            },
        );
    }
}
