//! The editor for `zanui_theme.json`.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};

use yoru::{
    NodeId, Ui,
    input::{ElementState, Key},
    layout::StackLayout,
    utils::Size,
    widgets::{ScrollAreaHandle, TextInputHandle, TextInputStyle, ToggleHandle},
};

use super::{
    Context, Dependent, SAVED_AT, button, content_width, divider, empty_frame, follow, row,
    switch_row, title_width,
};
use crate::yoru_frontend::{
    catalog::{self, styled_text_block},
    controls::Button,
    i18n::tr,
    modal, theme,
    theme_file::{self, Status},
    workspace::set_notice,
};

mod guide;

const FONT_SIZE: f32 = 13.0;
/// How Yoru spaces the lines of a multi-line field.
const LINE: f32 = FONT_SIZE * 1.25;
/// The editor grows with the text between these. The page scrolls, so it rarely has to.
const LINES: (usize, usize) = (12, 64);
/// The panel's padding on both sides.
const PADDING: f32 = 32.0;
/// The buttons that stay beside each other when not all fit in one row.
const BUTTONS: [&[&str]; 3] = [
    &["theme_file_save", "theme_file_undo", "theme_file_fresh"],
    &["theme_file_import", "save_as"],
    &["theme_file_guide", "theme_file_folder"],
];
/// More than the gap between two buttons.
const BUTTON_GAP: f32 = 12.0;

/// The switch, and the editor while it is on.
pub(super) fn mount(ui: &mut Ui, cx: &Context, area: ScrollAreaHandle, on: bool) -> ToggleHandle {
    let toggle = switch_row(ui, tr("theme_file_use"), tr("theme_file_hint"), on);
    let (details, ()) = Dependent::mount(ui, on, |ui| {
        divider(ui);
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(10.0),
            |ui| editor(ui, cx, area),
        );
    });
    details.follow(&toggle);
    toggle
}

#[derive(Clone)]
struct Editor {
    field: TextInputHandle,
    status: NodeId,
    lines: Rc<Cell<usize>>,
}

// `Font::Monospace` takes about eight times as long to lay out, on every move of a selection.
fn style(lines: usize) -> TextInputStyle {
    let style = theme::input_style();
    TextInputStyle {
        height: (lines as f32 * LINE).ceil() + style.padding,
        font_size: FONT_SIZE,
        caret_height: 16.0,
        ..style
    }
}

fn line_count(text: &str) -> usize {
    // One more, so that there is room to go on writing.
    (text.split('\n').count() + 1).clamp(LINES.0, LINES.1)
}

impl Editor {
    /// Makes room for the text and says how it is doing.
    fn update(&self, ui: &mut Ui, text: &str) {
        let lines = line_count(text);
        if self.lines.replace(lines) != lines {
            self.field.set_style(ui, style(lines));
        }
        let (message, problem) = if theme_file::draft().is_some() {
            match theme_file::check(text) {
                Ok(()) => (tr("theme_file_unsaved").to_owned(), false),
                Err(error) => (error, true),
            }
        } else {
            match theme_file::status() {
                Status::Off => (String::new(), false),
                Status::Used => (tr("theme_file_used").into(), false),
                Status::Missing => (tr("theme_file_missing").into(), true),
                Status::Failed(error) => (tr("theme_file_failed").replace("{error}", &error), true),
            }
        };
        let color = if problem {
            theme::gold()
        } else {
            theme::muted()
        };
        ui.clear_children(self.status);
        ui.child_of(self.status, |ui| {
            styled_text_block(ui, &message, 13.0, |text| text.color(color))
        });
    }

    fn set(&self, ui: &mut Ui, text: &str) {
        self.field.set_text(ui, text);
        self.update(ui, text);
    }

    /// Another text to go on with, not saved yet.
    fn replace(&self, ui: &mut Ui, text: &str) {
        theme_file::set_draft((text != theme_file::text()).then(|| text.to_owned()));
        self.set(ui, text);
    }

    fn save(&self, ui: &mut Ui, cx: &Context, area: ScrollAreaHandle) {
        let text = self.field.text();
        match theme_file::save(&text) {
            Ok(()) => {
                // The new look draws the page again.
                SAVED_AT.set(Some((Instant::now(), area.scroll(ui))));
                self.update(ui, &text);
                cx.waker.request_redraw();
            }
            Err(error) => {
                theme_file::set_draft(Some(text));
                ui.clear_children(self.status);
                ui.child_of(self.status, |ui| {
                    styled_text_block(ui, &error, 13.0, |text| text.color(theme::gold()))
                });
            }
        }
    }
}

fn editor(ui: &mut Ui, cx: &Context, area: ScrollAreaHandle) {
    let saved = theme_file::text();
    let text = theme_file::draft().unwrap_or_else(|| saved.clone());
    let lines = line_count(&text);
    let keyboard = Rc::new(RefCell::new(None::<Editor>));
    let (keys, context) = (keyboard.clone(), cx.clone());
    // Together, since even an empty frame would get a gap of its own.
    let (field, changes) = tight(ui, |ui| {
        let field = theme::input(content_width(ui) - PADDING)
            .multiline(true)
            .style(style(lines))
            .on_key(move |ui, _, key| {
                let s =
                    matches!(&key.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("s"));
                if s && key.state == ElementState::Pressed
                    && !key.repeat
                    && ui.shortcut()
                    && !ui.shift()
                    && let Some(editor) = keys.borrow().as_ref()
                {
                    editor.save(ui, &context, area);
                }
            })
            .build(ui);
        let watcher = empty_frame(ui);
        let resized = field.clone();
        let width = |ui: &Ui| content_width(ui) - PADDING;
        follow(ui, watcher, width, move |ui, &width| {
            resized.set_width(ui, width)
        });
        (field, empty_frame(ui))
    });
    let editor = Editor {
        field: field.clone(),
        status: ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |_| {}),
        lines: Rc::new(Cell::new(lines)),
    };
    editor.set(ui, &text);
    *keyboard.borrow_mut() = Some(editor.clone());

    let typing = editor.clone();
    field.set_on_change(move |ui, text| {
        let changed = text != theme_file::text();
        theme_file::set_draft(changed.then(|| text.to_owned()));
        typing.update(ui, text);
    });
    let (submit, context) = (editor.clone(), cx.clone());
    field.set_on_submit(move |ui, _| submit.save(ui, &context, area));

    // The file can also be changed by something else, or only be there in a moment.
    let shown = editor.clone();
    let mut last = (saved, theme_file::status());
    ui.on_update(changes, move |ui, _| {
        if theme_file::is_still(&last.0, &last.1) {
            return;
        }
        last = (theme_file::text(), theme_file::status());
        match theme_file::draft() {
            Some(draft) => shown.update(ui, &draft),
            None if shown.field.text() == last.0 => shown.update(ui, &last.0),
            None => shown.set(ui, &last.0),
        }
    });

    tight(ui, |ui| {
        let notice = ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |_| {});
        let rows = rows(ui);
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
            |ui| {
                for groups in rows {
                    row(ui, |ui| {
                        for group in groups {
                            match group {
                                0 => edit_buttons(ui, cx, area, &editor),
                                1 => file_buttons(ui, cx, &editor, notice),
                                _ => link_buttons(ui, cx, notice),
                            }
                        }
                    });
                }
            },
        );
    });
}

/// Which of the `BUTTONS` go in which row.
fn rows(ui: &mut Ui) -> Vec<Vec<usize>> {
    let room = content_width(ui) - PADDING;
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut used = 0.0;
    for (group, titles) in BUTTONS.into_iter().enumerate() {
        let width: f32 = titles
            .iter()
            .map(|title| title_width(ui, tr(title)) + BUTTON_GAP)
            .sum();
        match rows.last_mut() {
            Some(row) if used + width <= room => {
                row.push(group);
                used += width;
            }
            _ => {
                rows.push(vec![group]);
                used = width;
            }
        }
    }
    rows
}

fn tight<T>(ui: &mut Ui, body: impl FnOnce(&mut Ui) -> T) -> T {
    let mut result = None;
    ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |ui| {
        result = Some(body(ui));
    });
    result.expect("stack built")
}

/// Writes what is in the editor to a file of the user's choice. The theme in use stays as it is.
fn save_as(ui: &mut Ui, cx: &Context, editor: &Editor, notice: NodeId, busy: &Rc<Cell<bool>>) {
    if busy.get() {
        return;
    }
    let text = editor.field.text();
    // Nobody could use a file with a mistake in it.
    if let Err(error) = theme_file::check(&text) {
        set_notice(ui, notice, &error);
        return;
    }
    busy.set(true);
    let busy = busy.clone();
    cx.task(
        ui,
        notice,
        async move {
            let file = rfd::AsyncFileDialog::new()
                .set_title(tr("export_theme_json"))
                .add_filter("JSON", &["json"])
                .set_file_name(theme_file::NAME)
                .save_file()
                .await;
            let Some(file) = file else {
                return Ok(false);
            };
            // The dialog has already asked whether to replace a file.
            file.write(text.as_bytes()).await.map(|()| true)
        },
        move |ui, result: std::io::Result<bool>| {
            busy.set(false);
            let message = match result {
                Ok(true) => tr("palette_exported").into(),
                Ok(false) => String::new(),
                Err(error) => tr("palette_export_failed").replace("{error}", &error.to_string()),
            };
            set_notice(ui, notice, &message);
        },
    );
}

/// Puts a file of the user's choice in the editor. It is not used before it is saved.
fn import(ui: &mut Ui, cx: &Context, editor: &Editor, notice: NodeId, busy: &Rc<Cell<bool>>) {
    if busy.replace(true) {
        return;
    }
    let (busy, editor) = (busy.clone(), editor.clone());
    cx.task(
        ui,
        notice,
        async {
            let file = rfd::AsyncFileDialog::new()
                .set_title(tr("theme_file_import_title"))
                .add_filter("JSON", &["json"])
                .pick_file()
                .await;
            let Some(file) = file else {
                return Ok(None);
            };
            let path = file.path().to_owned();
            tokio::task::spawn_blocking(move || theme_file::import(&path).map(Some))
                .await
                .map_err(|error| error.to_string())?
        },
        move |ui, result: Result<Option<String>, String>| {
            busy.set(false);
            let message = match result {
                Ok(Some(text)) => {
                    // A mistake in it shows below the editor, where it can be fixed.
                    editor.replace(ui, &text);
                    String::new()
                }
                Ok(None) => String::new(),
                Err(error) => tr("palette_open_failed").replace("{error}", &error),
            };
            set_notice(ui, notice, &message);
        },
    );
}

fn file_buttons(ui: &mut Ui, cx: &Context, editor: &Editor, notice: NodeId) {
    // Only one dialog at a time.
    let busy = Rc::new(Cell::new(false));
    let (into, context, one) = (editor.clone(), cx.clone(), busy.clone());
    button(ui, tr("theme_file_import"), move |ui| {
        import(ui, &context, &into, notice, &one)
    });
    let (from, context) = (editor.clone(), cx.clone());
    button(ui, tr("save_as"), move |ui| {
        save_as(ui, &context, &from, notice, &busy)
    });
}

fn edit_buttons(ui: &mut Ui, cx: &Context, area: ScrollAreaHandle, editor: &Editor) {
    let title = tr("theme_file_save");
    let width = title_width(ui, title);
    let (save, context) = (editor.clone(), cx.clone());
    // As high as the buttons beside it.
    Button::new(title, width, 34.0)
        .style(modal::primary_style())
        .without_press_ink()
        .on_click(move |ui| save.save(ui, &context, area))
        .build(ui);
    let undo = editor.clone();
    button(ui, tr("theme_file_undo"), move |ui| {
        theme_file::set_draft(None);
        undo.set(ui, &theme_file::text());
    });
    let (fresh, context) = (editor.clone(), cx.clone());
    button(ui, tr("theme_file_fresh"), move |ui| {
        let text = theme_file::fresh(&context.settings.borrow());
        // Nothing would be lost.
        if fresh.field.text() == text {
            fresh.replace(ui, &text);
        } else {
            ask_to_start_over(ui, &context, &fresh, text);
        }
    });
}

fn ask_to_start_over(ui: &mut Ui, cx: &Context, editor: &Editor, text: String) {
    let dialog = cx
        .modals
        .show_wide(ui, tr("theme_file_fresh_title"), 440.0, 300.0);
    dialog.body.add(ui, |ui| {
        styled_text_block(ui, tr("theme_file_fresh_body"), 14.0, |text| {
            text.color(theme::muted())
        });
    });
    ui.child_of(dialog.footer, |ui| {
        row(ui, |ui| {
            let title = tr("theme_file_fresh");
            let width = title_width(ui, title);
            let (host, editor) = (cx.modals.clone(), editor.clone());
            modal::danger(title, width)
                .on_click(move |ui| {
                    host.close(ui);
                    editor.replace(ui, &text);
                })
                .build(ui);
            let host = cx.modals.clone();
            modal::cancel(ui, move |ui| host.close(ui));
        });
    });
}

fn link_buttons(ui: &mut Ui, cx: &Context, notice: NodeId) {
    let context = cx.clone();
    button(ui, tr("theme_file_guide"), move |ui| {
        guide::open(ui, &context)
    });
    let context = cx.clone();
    button(
        ui,
        tr("theme_file_folder"),
        move |ui| match theme_file::path() {
            Ok(mut path) => {
                path.pop();
                catalog::open_link(ui, &context, notice, path.display().to_string());
            }
            Err(error) => context.notifications.push(ui, theme_file::NAME, error),
        },
    );
}
