use yoru::{Ui, layout::StackLayout, utils::Size};

use super::{Context, links, slot};
use crate::yoru_frontend::{drag_scroll, i18n::tr, markdown, theme};

pub(in crate::yoru_frontend::catalog) fn mount(ui: &mut Ui, cx: &Context, id: u32, raw: &str) {
    let cx = cx.clone();
    markdown::with_spoilers(ui, raw, Some(id), move |ui, raw| draw(ui, &cx, raw));
}

fn draw(ui: &mut Ui, cx: &Context, raw: &str) {
    let Some(source) = markdown::source(raw, true) else {
        return super::styled_text_block(ui, tr("no_synopsis_available_yet"), 15.0, |text| {
            text.color(theme::muted())
        });
    };
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(10.0),
        |ui| {
            let notice = slot(ui);
            let handle = markdown::widget(&source, theme::muted()).build(ui);
            let root = handle.root;
            let cx = cx.clone();
            handle.set_on_link(move |ui, url| {
                if markdown::is_web_link(url) {
                    let (cx, url) = (cx.clone(), url.to_owned());
                    drag_scroll::click(ui, root, move |ui| links::open(ui, &cx, notice, url));
                }
            });
        },
    );
}
