//! The dialog that picks the font of the interface from those installed.

use std::sync::{Arc, OnceLock};

use yoru::{
    NodeId, Ui,
    layout::{Align, StackLayout},
    raw_elements::frame::Frame,
    utils::{Cursor, Font, Icon, Size},
};

use super::{CLEAR, Context, i18n::tr, theme, workspace};

/// More rows would load a font each, for names nobody scrolls to.
const MAX_ROWS: usize = 60;

pub(super) fn family(name: &str) -> Font {
    if name.is_empty() {
        Font::Default
    } else {
        Font::named(name)
    }
}

/// The families the text engine finds, without the loaded fonts of the app itself.
fn installed() -> Arc<[String]> {
    static INSTALLED: OnceLock<Arc<[String]>> = OnceLock::new();
    let list = INSTALLED.get_or_init(|| {
        let mut fonts = fontdb::Database::new();
        fonts.load_system_fonts();
        let mut names: Vec<_> = fonts
            .faces()
            .filter_map(|face| Some(face.families.first()?.0.clone()))
            // Hidden families, by convention.
            .filter(|name| !name.starts_with('.'))
            .collect();
        names.sort_by_cached_key(|name| name.to_lowercase());
        names.dedup();
        names.into()
    });
    list.clone()
}

pub(super) fn open(ui: &mut Ui, cx: &Context) {
    let dialog = cx.modals.show(ui, None, tr("font_choose"), 480.0);
    let body = dialog.body.root;
    let context = cx.clone();
    dialog.body.add(ui, |ui| {
        let field = theme::input(dialog.field_width)
            .placeholder(tr("font_search"))
            .build(ui);
        let list = ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(2.0),
            |ui| note(ui, tr("font_loading")),
        );
        cx.task(
            ui,
            body,
            async {
                tokio::task::spawn_blocking(installed)
                    .await
                    .unwrap_or_default()
            },
            move |ui, names| {
                draw(ui, &context, list, &names, &field.text());
                field.set_on_change(move |ui, query| draw(ui, &context, list, &names, query));
            },
        );
    });
}

fn note(ui: &mut Ui, text: &str) {
    theme::text(text)
        .font_size(12.0)
        .color(theme::muted())
        .width(Size::Fill)
        .height(Size::Auto)
        .selectable(false)
        .build(ui);
}

fn matching<'a>(names: &'a [String], query: &str) -> Vec<&'a str> {
    let query = query.trim().to_lowercase();
    names
        .iter()
        .filter(|name| name.to_lowercase().contains(&query))
        .map(String::as_str)
        .collect()
}

fn draw(ui: &mut Ui, cx: &Context, list: NodeId, names: &[String], query: &str) {
    if !ui.clear_children(list) {
        return;
    }
    let current = cx.settings.borrow().look.font.clone();
    let found = matching(names, query);
    ui.child_of(list, |ui| {
        if query.trim().is_empty() {
            row(ui, cx, list, "", current.is_empty());
        } else if found.is_empty() {
            note(ui, tr("font_none"));
        }
        for name in found.iter().take(MAX_ROWS) {
            row(ui, cx, list, name, current == *name);
        }
        let more = found.len().saturating_sub(MAX_ROWS);
        if more > 0 {
            note(ui, &tr("font_more").replace("{count}", &more.to_string()));
        }
    });
}

fn row(ui: &mut Ui, cx: &Context, list: NodeId, name: &str, selected: bool) {
    let rest = if selected {
        theme::alpha(theme::accent(), 32)
    } else {
        CLEAR
    };
    let mut frame = Frame::new(Size::Fill, Size::Px(34.0), rest).radius(theme::control_radius());
    frame.cursor = Some(Cursor::Click);
    frame.set_on_hover(|_, (mut style, _)| style.color = theme::alpha(theme::accent(), 22));
    frame.set_on_leave(move |_, (mut style, _)| style.color = rest);
    let (cx, choice) = (cx.clone(), name.to_owned());
    frame.set_on_click(move |ui, _| {
        if let Err(error) = apply(ui, &cx, &choice)
            && ui.clear_children(list)
        {
            ui.child_of(list, |ui| note(ui, &error));
        }
    });
    let node = ui.frame(frame);
    ui.child_of(node, |ui| {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Fill)
                .padding(8.0)
                .align(Align::Center),
            |ui| {
                let title = if name.is_empty() {
                    tr("font_system")
                } else {
                    name
                };
                theme::text(title)
                    // The system's font, even while another one is the default.
                    .font(if name.is_empty() {
                        Font::SansSerif
                    } else {
                        Font::named(name)
                    })
                    .width(Size::Fill)
                    .max_lines(1)
                    .ellipsis()
                    .selectable(false)
                    .build(ui);
                if selected {
                    theme::icon(Icon::Check, 15.0, theme::accent()).build(ui);
                }
            },
        );
    });
}

fn apply(ui: &mut Ui, cx: &Context, name: &str) -> Result<(), String> {
    let before = cx.settings.borrow().clone();
    let mut after = before.clone();
    after.look.font = name.to_owned();
    workspace::save_settings(cx, &before, &after)?;
    cx.modals.close(ui);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_ignores_case_and_surrounding_space() {
        let names = ["DejaVu Sans", "Inter", "Noto Sans JP"].map(String::from);
        assert_eq!(matching(&names, " SANS "), ["DejaVu Sans", "Noto Sans JP"]);
        assert_eq!(matching(&names, "").len(), 3);
        assert!(matching(&names, "comic").is_empty());
    }
}
