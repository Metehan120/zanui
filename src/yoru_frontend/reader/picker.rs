//! The dialogs that jump to a chapter or a page.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use yoru::{
    NodeId, Ui,
    layout::{Align, StackLayout},
    raw_elements::frame::Frame,
    utils::{Size, Vec2},
    widgets::TextInputStyle,
};

use super::{Active, CLEAR, Pick, Reader, sources, theme, tr};
use crate::yoru_frontend::{action, action_button, modal, motion};

const ROW: f32 = sources::ENTRY_HEIGHT + 2.0;
const CELL: f32 = 50.0;
const GAP: f32 = 6.0;
const COLUMNS: usize = 8;
const PAGES_WIDTH: f32 = COLUMNS as f32 * (CELL + GAP) + 44.0;

pub(super) struct ChapterRow {
    pub(super) name: String,
    pub(super) detail: String,
    pub(super) pick: Pick,
    pub(super) current: bool,
}

impl ChapterRow {
    fn number(&self) -> Option<u32> {
        match self.pick {
            Pick::Local(number) => Some(number),
            Pick::Remote(_) => None,
        }
    }

    fn matches(&self, query: &str) -> bool {
        match self.number() {
            Some(number) if query.bytes().all(|b| b.is_ascii_digit()) => {
                number.to_string().starts_with(query)
            }
            _ => self.name.to_lowercase().contains(query),
        }
    }
}

/// The rows to show for what was typed, and whether it is a chapter number without a link.
fn find(rows: &[ChapterRow], query: &str) -> (Vec<usize>, Option<u32>) {
    let query = query.trim().to_lowercase();
    let mut found: Vec<_> = (0..rows.len())
        .filter(|&index| rows[index].matches(&query))
        .collect();
    let local = rows.iter().any(|row| row.number().is_some());
    let typed = query.parse::<u32>().ok().filter(|_| local);
    let exact = |index: &usize| typed.is_some() && rows[*index].number() == typed;
    // Enter opens the first one, so the very number goes before those that begin with it.
    found.sort_by_key(|index| !exact(index));
    let missing = typed.filter(|_| !found.first().is_some_and(exact));
    (found, missing)
}

/// Scrolls so that something at `top` is in the middle.
fn reveal(ui: &mut Ui, scroll: NodeId, top: f32) {
    motion::after_layout(ui, scroll, move |ui, scroll| {
        let Some(height) = ui.frame_mut(scroll).map(|frame| frame.geometry.size.y()) else {
            return;
        };
        ui.set_scroll(scroll, Vec2::new(0.0, (top - height * 0.5).max(0.0)));
    });
}

impl Reader {
    /// The list of chapters, which narrows down to what is typed.
    pub(super) fn chapter_dialog(&self, ui: &mut Ui) {
        let rows = Rc::new(self.chapter_rows());
        let host = self.0.borrow().cx.modals.clone();
        if rows.is_empty() {
            self.0.borrow_mut().note = tr("select_a_chapter_or_use_local_chapter").into();
            self.status(ui);
            return;
        }
        let (dialog, leading) = host.command_palette(ui, tr("select_chapter"));
        let body = dialog.body;
        let query = Rc::new(RefCell::new(String::new()));
        let draw = {
            let (r, rows, host, query) = (self.clone(), rows.clone(), host.clone(), query.clone());
            move |ui: &mut Ui| {
                let (found, missing) = find(&rows, &query.borrow());
                body.clear(ui);
                body.add(ui, |ui| {
                    ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Auto).gap(2.0),
                        |ui| {
                            if let Some(number) = missing {
                                let name = tr("reader_card_unlinked")
                                    .replace("{chapter}", &number.to_string());
                                let (r, host) = (r.clone(), host.clone());
                                sources::entry(ui, &name, "", false, move |ui| {
                                    host.close(ui);
                                    r.open_gap(ui, number);
                                });
                            } else if found.is_empty() {
                                sources::hint(ui, tr("no_matches_this_time"));
                            }
                            for index in found {
                                let row = &rows[index];
                                let (r, host, pick) = (r.clone(), host.clone(), row.pick.clone());
                                sources::entry(
                                    ui,
                                    &row.name,
                                    &row.detail,
                                    row.current,
                                    move |ui| {
                                        host.close(ui);
                                        r.open_pick(ui, pick.clone());
                                    },
                                );
                            }
                        },
                    );
                });
            }
        };
        draw(ui);
        if let Some(current) = rows.iter().position(|row| row.current) {
            reveal(ui, body.root, (current as f32 + 0.5) * ROW);
        }
        let mut field = None;
        ui.child_of(leading, |ui| {
            let (r, submit_host, submit_rows) = (self.clone(), host.clone(), rows.clone());
            field = Some(
                theme::input(dialog.field_width)
                    .placeholder(tr("reader_find_chapter"))
                    .style(TextInputStyle {
                        height: 44.0,
                        ..theme::input_style()
                    })
                    .on_change(move |ui, text| {
                        if query.replace(text.to_owned()) != text {
                            draw(ui);
                            ui.set_scroll(body.root, Vec2::ZERO);
                        }
                    })
                    .on_submit(move |ui, text| {
                        if text.trim().is_empty() {
                            return;
                        }
                        let (found, missing) = find(&submit_rows, text);
                        if let Some(number) = missing {
                            submit_host.close(ui);
                            r.open_gap(ui, number);
                        } else if let Some(&index) = found.first() {
                            submit_host.close(ui);
                            r.open_pick(ui, submit_rows[index].pick.clone());
                        }
                    })
                    .build(ui),
            );
        });
        field.expect("chapter search mounted").focus(ui);
        ui.child_of(dialog.footer, |ui| {
            let text = tr("reader_find_chapter_hint").replace("{count}", &rows.len().to_string());
            sources::hint(ui, &text);
        });
    }

    /// Every page as a numbered tile, and a box to type one.
    pub(super) fn page_dialog(&self, ui: &mut Ui) {
        let (count, current, host) = {
            let s = self.0.borrow();
            (
                s.active.as_ref().map_or(0, Active::count),
                s.page,
                s.cx.modals.clone(),
            )
        };
        if count == 0 {
            self.0.borrow_mut().note = tr("select_a_chapter_or_use_local_chapter").into();
            self.status(ui);
            return;
        }
        let name = format!("{} {} / {count}", tr("reader_page_2"), current + 1);
        let dialog = host.show_wide(ui, &name, PAGES_WIDTH, 520.0);
        dialog.body.add(ui, |ui| {
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto).gap(GAP),
                |ui| {
                    for start in (0..count).step_by(COLUMNS) {
                        ui.stack(
                            StackLayout::horizontal(Size::Fill, Size::Auto).gap(GAP),
                            |ui| {
                                for page in start..(start + COLUMNS).min(count) {
                                    let (r, host) = (self.clone(), host.clone());
                                    let number = (page + 1).to_string();
                                    let tile = if page == current {
                                        modal::primary(&number, CELL)
                                    } else {
                                        action_button(&number, CELL)
                                    };
                                    tile.on_click(move |ui| {
                                        host.close(ui);
                                        r.jump_to(ui, page);
                                    })
                                    .build(ui);
                                }
                            },
                        );
                    }
                },
            );
        });
        let row = (current / COLUMNS) as f32 + 0.5;
        // The dialog takes the size of its tiles in a layout of its own first.
        let settled = Cell::new(false);
        let scroll = dialog.body.root;
        motion::after_layout(ui, scroll, move |ui, scroll| {
            if !settled.replace(true) {
                reveal(ui, scroll, row * (theme::ACTION_HEIGHT + GAP));
                ui.repaint(scroll);
            }
        });
        let mut field = None;
        ui.child_of(dialog.footer, |ui| {
            ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Auto)
                    .gap(8.0)
                    .align(Align::Center),
                |ui| {
                    let (r, input_host) = (self.clone(), host.clone());
                    field = Some(
                        theme::input(180.0)
                            .placeholder(tr("reader_go_to_page"))
                            .on_submit(move |ui, value| {
                                let page = value.trim().parse::<usize>().ok();
                                let page = page.and_then(|page| page.checked_sub(1));
                                if let Some(page) = page.filter(|&page| page < count) {
                                    input_host.close(ui);
                                    r.jump_to(ui, page);
                                }
                            })
                            .build(ui),
                    );
                    ui.frame(Frame::new(Size::Fill, Size::Px(1.0), CLEAR));
                    let host = host.clone();
                    action(ui, tr("cancel"), 88.0, move |ui| host.close(ui));
                },
            );
        });
        field.expect("page box mounted").focus(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_number_opens_that_chapter_before_those_that_begin_with_it() {
        let rows: Vec<_> = [2, 10, 20, 21]
            .map(|number| ChapterRow {
                name: format!("Chapter {number}"),
                detail: String::new(),
                pick: Pick::Local(number),
                current: false,
            })
            .into();
        assert_eq!(find(&rows, ""), (vec![0, 1, 2, 3], None));
        assert_eq!(find(&rows, "2"), (vec![0, 2, 3], None));
        assert_eq!(find(&rows, " 21 "), (vec![3], None));
        assert_eq!(find(&rows, "1"), (vec![1], Some(1)));
        assert_eq!(find(&rows, "chapter 10"), (vec![1], None));
        assert_eq!(find(&rows, "x"), (vec![], None));
    }
}
