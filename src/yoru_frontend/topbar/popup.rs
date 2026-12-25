use crate::yoru_frontend::i18n::tr;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use yoru::{
    NodeId, Ui,
    input::{ElementState, Key, KeyEvent, NamedKey},
    layout::{Align, StackLayout},
    raw_elements::frame::Frame,
    utils::{Cursor, Size, Vec2},
    widgets::TextInputHandle,
};

use super::suggest::{Draft, Lookup, Source};
use super::{Context, Route, button, muted, theme};
use crate::yoru_frontend::{catalog::browser, modal};

#[derive(Clone, Default)]
pub(super) struct Popup(Rc<RefCell<State>>);

#[derive(Default)]
struct State {
    lookup: Lookup,
    field: Option<TextInputHandle>,
    completed: Option<String>,
    recent_for: Option<String>,
    selected: Option<usize>,
    rendered: Option<(NodeId, Vec2, Content)>,
}

#[derive(PartialEq, Eq)]
enum Content {
    Suggestions(Source, Vec<String>, Option<usize>),
    Recent(Vec<browser::Criteria>),
}

impl Popup {
    pub(super) fn attach(&self, ui: &mut Ui, cx: &Context, field: &TextInputHandle) {
        self.0.borrow_mut().field = Some(field.clone());
        let popup = self.clone();
        let cx = cx.clone();
        let field = field.root;
        let hook = Rc::new(Cell::new(None));
        let remove = hook.clone();
        hook.set(Some(ui.add_on_draw(move |ui| {
            if let Some(root) = ui.root_of(field) {
                popup.update(ui, &cx, root);
            } else {
                popup.dismiss(ui);
                if let Some(hook) = remove.take() {
                    ui.remove_on_draw(hook);
                }
            }
        })));
    }

    pub(super) fn dismiss(&self, ui: &mut Ui) {
        let mut state = self.0.borrow_mut();
        state.completed = None;
        state.recent_for = None;
        state.selected = None;
        state.lookup.clear();
        state.remove_panel(ui);
    }

    pub(super) fn recent(&self, ui: &mut Ui) {
        let mut state = self.0.borrow_mut();
        let Some(field) = state.field.clone() else {
            return;
        };
        if state.recent_for.take().is_some() {
            state.remove_panel(ui);
            ui.blur();
        } else {
            state.recent_for = Some(field.text());
            field.focus(ui);
        }
    }

    pub(super) fn key(&self, ui: &mut Ui, cx: &Context, event: &KeyEvent) {
        if event.state != ElementState::Pressed || ui.shortcut() || ui.word_jump() || ui.shift() {
            return;
        }
        let choice = {
            let mut state = self.0.borrow_mut();
            let Some(field) = state.field.as_ref() else {
                return;
            };
            let input = field.text();
            // The field may have been edited since the last draw.
            if state.recent_for.is_some() || !state.lookup.matches(&draft(cx, &input)) {
                return;
            }
            let Some((_, rows)) = state.lookup.rows() else {
                return;
            };
            let selected = state.selected.filter(|index| *index < rows.len());
            match event.logical_key {
                Key::Named(NamedKey::Tab) if !event.repeat => {
                    Some(rows[selected.unwrap_or(0)].clone())
                }
                Key::Named(NamedKey::ArrowDown) => {
                    state.selected = Some(selected.map_or(0, |index| (index + 1) % rows.len()));
                    None
                }
                Key::Named(NamedKey::ArrowUp) => {
                    state.selected = Some(selected.map_or(rows.len() - 1, |index| {
                        (index + rows.len() - 1) % rows.len()
                    }));
                    None
                }
                _ => None,
            }
        };
        if let Some(choice) = choice {
            self.complete(ui, &choice);
        }
    }

    /// Fills the field with the highlighted title, if there is one, and returns it.
    pub(super) fn accept(&self, ui: &mut Ui, cx: &Context, input: &str) -> Option<String> {
        let title = self.0.borrow().highlighted(&draft(cx, input))?;
        self.complete(ui, &title);
        Some(title)
    }

    fn complete(&self, ui: &mut Ui, title: &str) {
        self.dismiss(ui);
        let mut state = self.0.borrow_mut();
        state.completed = Some(title.into());
        if let Some(field) = &state.field {
            field.set_text(ui, title);
            field.focus(ui);
        }
    }

    fn update(&self, ui: &mut Ui, cx: &Context, root: NodeId) {
        let field = self.0.borrow().field.clone().unwrap();
        if ui.focused() != Some(field.root)
            || cx.modals.is_open()
            || matches!(
                cx.navigation.borrow().current(),
                Route::Reader(_) | Route::OnlineReader(_) | Route::ManualReader(_)
            )
        {
            self.dismiss(ui);
            return;
        }
        let mut state = self.0.borrow_mut();
        let text = field.text();
        if state
            .recent_for
            .as_ref()
            .is_some_and(|saved| *saved != text)
        {
            state.recent_for = None;
        }
        if state.completed.as_ref().is_some_and(|saved| *saved != text) {
            state.completed = None;
        }
        let content = if state.completed.is_some() {
            None
        } else if state.recent_for.is_some() || text.trim().is_empty() {
            state.lookup.clear();
            let recent = browser::recent_searches(cx);
            (!recent.is_empty() || state.recent_for.is_some()).then_some(Content::Recent(recent))
        } else {
            let draft = draft(cx, &text);
            if !state.lookup.matches(&draft) {
                state.selected = None;
            }
            let popup = self.clone();
            state
                .lookup
                .update(ui, cx, field.root, draft, move |outcome| {
                    popup.0.borrow_mut().lookup.receive(outcome);
                });
            let found = state
                .lookup
                .rows()
                .map(|(source, rows)| (source, rows.to_vec()));
            if let Some((_, _, Content::Suggestions(_, shown, _))) = &state.rendered {
                match &found {
                    // Closing the list until the results are in would make it blink.
                    None if state.lookup.pending(shown) => return,
                    // The highlight stays on its title when a refresh reorders the rows.
                    Some((_, rows)) if rows != shown => {
                        let title = state.selected.and_then(|index| shown.get(index));
                        state.selected =
                            title.and_then(|title| rows.iter().position(|row| row == title));
                    }
                    _ => {}
                }
            }
            found.map(|(source, rows)| {
                let selected = state.selected.filter(|index| *index < rows.len());
                Content::Suggestions(source, rows, selected)
            })
        };
        let Some(content) = content else {
            state.remove_panel(ui);
            return;
        };
        let Some(anchor) = ui.frame_mut(field.root).map(|frame| frame.geometry.area()) else {
            return;
        };
        const WIDTH: f32 = 350.0;
        let width = WIDTH.min(ui.window_size().x() - 16.0).max(1.0);
        let position = Vec2::new(
            anchor
                .pos
                .x()
                .min(ui.window_size().x() - width - 8.0)
                .max(8.0),
            anchor.end().y() + 5.0,
        );
        if state
            .rendered
            .as_ref()
            .is_some_and(|(_, at, old)| *at == position && *old == content)
        {
            return;
        }
        state.remove_panel(ui);
        let mut panel = None;
        ui.child_of(root, |ui| {
            let mut frame = Frame::new(Size::Px(width), Size::Auto, modal::opaque_surface())
                .at(position)
                .radius(theme::radius(10))
                .border(1.0, theme::border())
                .block_input(true);
            // Above page content, below modal dialogs and the native dropdown.
            frame.geometry.layer = 90;
            let node = ui.frame(frame);
            panel = Some(node);
            ui.child_of(node, |ui| {
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto)
                        .padding(9.0)
                        .gap(4.0),
                    |ui| {
                        self.rows(ui, cx, &field, &content);
                    },
                );
            });
        });
        state.rendered = panel.map(|node| (node, position, content));
    }

    fn rows(&self, ui: &mut Ui, cx: &Context, field: &TextInputHandle, content: &Content) {
        match content {
            Content::Suggestions(source, rows, selected) => {
                caption(ui, source.heading());
                for (index, title) in rows.iter().enumerate() {
                    let popup = self.clone();
                    let choice = title.clone();
                    row(ui, title, None, *selected == Some(index), move |ui| {
                        popup.complete(ui, &choice)
                    });
                }
                caption(ui, tr("popup_hint"));
            }
            Content::Recent(recent) => {
                ui.stack(
                    StackLayout::horizontal(Size::Fill, Size::Auto).align(Align::Center),
                    |ui| {
                        caption(ui, tr("recent_searches"));
                        if !recent.is_empty() {
                            let cx = cx.clone();
                            let field = field.clone();
                            button(tr("clear"), 62.0)
                                .on_click(move |ui| {
                                    browser::clear_history(&cx);
                                    field.focus(ui);
                                })
                                .build(ui);
                        }
                    },
                );
                if recent.is_empty() {
                    caption(ui, tr("popup_no_recent"));
                } else {
                    for criteria in recent {
                        let cx = cx.clone();
                        let field = field.clone();
                        let restore = criteria.clone();
                        let title = criteria.history_query();
                        row(
                            ui,
                            if title.is_empty() {
                                tr("popup_filters_only")
                            } else {
                                title
                            },
                            Some(&criteria.history_summary()),
                            false,
                            move |ui| {
                                field.set_text(ui, restore.history_query());
                                browser::restore_search(ui, &cx, restore.clone());
                            },
                        );
                    }
                    caption(ui, tr("popup_restore_hint"));
                }
            }
        }
    }
}

impl State {
    fn highlighted(&self, draft: &Draft) -> Option<String> {
        // The field may have been edited since the last draw.
        if self.recent_for.is_some() || !self.lookup.matches(draft) {
            return None;
        }
        let (_, rows) = self.lookup.rows()?;
        rows.get(self.selected?).cloned()
    }

    fn remove_panel(&mut self, ui: &mut Ui) {
        if let Some((node, _, _)) = self.rendered.take() {
            ui.remove_element(node);
        }
    }
}

fn draft(cx: &Context, input: &str) -> Draft {
    let (kind, allow_adult) = browser::title_scope(cx);
    Draft {
        query: input.trim().into(),
        kind,
        language: cx.settings.borrow().title_language,
        allow_adult,
    }
}

fn caption(ui: &mut Ui, text: &str) {
    theme::text(text)
        .font_size(12.0)
        .color(muted())
        .width(Size::Fill)
        .selectable(false)
        .build(ui);
}

fn row(
    ui: &mut Ui,
    title: &str,
    summary: Option<&str>,
    selected: bool,
    mut click: impl FnMut(&mut Ui) + 'static,
) {
    let color = if selected {
        theme::alpha(theme::app_accent(), 46)
    } else {
        theme::surface()
    };
    let mut frame = Frame::new(Size::Fill, Size::Auto, color).radius(theme::radius(5));
    frame.set_on_click(move |ui, _| click(ui));
    let node = ui.frame(frame);
    ui.change_cursor(node, Cursor::Click);
    ui.child_of(node, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto)
                .padding(5.0)
                .gap(2.0),
            |ui| {
                theme::text(title)
                    .width(Size::Fill)
                    .font_size(14.0)
                    .max_lines(1)
                    .ellipsis()
                    .selectable(false)
                    .build(ui);
                if let Some(summary) = summary {
                    theme::text(summary)
                        .width(Size::Fill)
                        .font_size(11.0)
                        .color(muted())
                        .max_lines(2)
                        .ellipsis()
                        .selectable(false)
                        .build(ui);
                }
            },
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::{cache::MediaKind, settings::TitleLanguage};

    #[test]
    fn enter_takes_the_highlighted_title_and_otherwise_what_was_typed() {
        let draft = |query: &str| Draft {
            query: query.into(),
            kind: MediaKind::Anime,
            language: TitleLanguage::English,
            allow_adult: false,
        };
        let mut state = State {
            lookup: Lookup::with_rows(draft("the boxe"), &["The Boxer", "The Boxer 2"]),
            ..Default::default()
        };
        assert_eq!(state.highlighted(&draft("the boxe")), None);
        state.selected = Some(1);
        assert_eq!(
            state.highlighted(&draft("the boxe")).as_deref(),
            Some("The Boxer 2")
        );
        assert_eq!(state.highlighted(&draft("the box")), None);
        state.recent_for = Some("the boxe".into());
        assert_eq!(state.highlighted(&draft("the boxe")), None);
    }
}
