//! What a title's page shows while nothing is known about the title yet.

use std::time::Duration;

use yoru::{
    Ui,
    layout::{Align, Justify, StackLayout},
    raw_elements::frame::Frame,
    utils::{Size, TextAlign, Vec2},
};
use zanui::backend::settings::MotionPreference;

use super::{Context, replace, slot};
use crate::yoru_frontend::{CLEAR, i18n::tr, mascot, theme, topbar};

/// A saved title is there sooner, without this flashing up.
const DELAY: Duration = Duration::from_millis(150);
const STILL_MISO: f32 = 76.0;
/// The space above and below the page, so that there is nothing to scroll.
const AROUND: f32 = topbar::HEIGHT + 64.0;

pub(in crate::yoru_frontend::catalog) fn mount(ui: &mut Ui, cx: &Context) {
    let root = slot(ui);
    let cx = cx.clone();
    ui.after(root, DELAY, move |ui, root| {
        replace(ui, root, |ui| message(ui, &cx))
    });
}

fn message(ui: &mut Ui, cx: &Context) {
    let height = |ui: &Ui| (ui.window_size().y() - AROUND).max(160.0);
    let mut last = height(ui);
    let page = ui.frame(Frame::new(Size::Fill, Size::Px(last), CLEAR));
    ui.on_update(page, move |ui, page| {
        let height = height(ui);
        if height != last
            && let Some(mut page) = ui.frame_mut(page)
        {
            last = height;
            page.geometry.height = Size::Px(height);
        }
    });
    let still = cx.settings.borrow().motion == MotionPreference::Reduced;
    ui.child_of(page, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Fill)
                .align(Align::Center)
                .justify(Justify::Center)
                .gap(18.0),
            |ui| {
                if still {
                    mascot::badge(ui, STILL_MISO, Vec2::ZERO);
                } else {
                    mascot::running(ui, cx);
                }
                theme::text(tr("detail_on_the_way"))
                    .font_size(18.0)
                    .bold()
                    .width(Size::Fill)
                    .align(TextAlign::Center)
                    .selectable(false)
                    .build(ui);
            },
        );
    });
}
