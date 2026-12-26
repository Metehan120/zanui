//! The dialog that chooses which sections Home shows, and in what order.

use std::{cell::Cell, rc::Rc};

use yoru::{
    NodeId, Ui,
    layout::{Align, StackLayout},
    utils::{Icon, Size},
};
use zanui::backend::settings::{HomeLayout, HomeSection};

use super::{Context, replace, slot, wrapped};
use crate::yoru_frontend::{
    controls::{self, Button},
    i18n::tr,
    modal, theme, workspace,
};

pub(in crate::yoru_frontend) fn open(ui: &mut Ui, cx: &Context) {
    let dialog = cx.modals.show(ui, None, tr("home_layout_customize"), 560.0);
    let draft = Rc::new(Cell::new(cx.settings.borrow().home_layout));
    let mut list = dialog.body.root;
    dialog.body.add(ui, |ui| {
        wrapped(ui, tr("home_layout_hint"));
        list = slot(ui);
        draw(ui, list, &draft);
    });
    ui.child_of(dialog.footer, |ui| {
        let notice = slot(ui);
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto).gap(8.0),
            |ui| {
                let (save, layout) = (cx.clone(), draft.clone());
                modal::primary(tr("apply_changes"), 140.0)
                    .on_click(move |ui| {
                        if let Err(error) = apply(ui, &save, layout.get()) {
                            replace(ui, notice, |ui| wrapped(ui, &error));
                        }
                    })
                    .build(ui);
                Button::new(tr("reset"), 90.0, theme::ACTION_HEIGHT)
                    .style(theme::raised_button())
                    .on_click(move |ui| {
                        draft.set(HomeLayout::default());
                        draw(ui, list, &draft);
                    })
                    .build(ui);
            },
        );
    });
}

fn apply(ui: &mut Ui, cx: &Context, layout: HomeLayout) -> Result<(), String> {
    let before = cx.settings.borrow().clone();
    let mut after = before.clone();
    after.home_layout = layout;
    workspace::save_settings(cx, &before, &after)?;
    cx.modals.close(ui);
    Ok(())
}

fn draw(ui: &mut Ui, list: NodeId, draft: &Rc<Cell<HomeLayout>>) {
    let layout = draft.get();
    let last = layout.sections().len() - 1;
    replace(ui, list, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(6.0),
            |ui| {
                for (index, &(section, shown)) in layout.sections().iter().enumerate() {
                    ui.stack(
                        StackLayout::horizontal(Size::Fill, Size::Auto)
                            .gap(8.0)
                            .align(Align::Center),
                        |ui| {
                            let state = draft.clone();
                            controls::switch(ui, shown).set_on_change(move |_, on| {
                                let mut layout = state.get();
                                layout.show(section, on);
                                state.set(layout);
                            });
                            theme::text(tr(name(section)))
                                .max_lines(1)
                                .ellipsis()
                                .selectable(false)
                                .build(ui);
                            arrow(ui, list, draft, Icon::ArrowUp, index, index.checked_sub(1));
                            let below = (index < last).then_some(index + 1);
                            arrow(ui, list, draft, Icon::ArrowDown, index, below);
                        },
                    );
                }
            },
        );
    });
}

fn arrow(
    ui: &mut Ui,
    list: NodeId,
    draft: &Rc<Cell<HomeLayout>>,
    icon: Icon,
    from: usize,
    to: Option<usize>,
) {
    let button = Button::new("", 34.0, 34.0).icon(icon);
    let Some(to) = to else {
        button
            .style(theme::disabled_button(theme::raised_button()))
            .disabled()
            .build(ui);
        return;
    };
    let draft = draft.clone();
    button
        .style(theme::raised_button())
        .on_click(move |ui| {
            let mut layout = draft.get();
            layout.swap(from, to);
            draft.set(layout);
            draw(ui, list, &draft);
        })
        .build(ui);
}

fn name(section: HomeSection) -> &'static str {
    match section {
        HomeSection::Spotlight => "home_layout_spotlight",
        HomeSection::Continue => "home_layout_continue",
        HomeSection::Trending => "feed_trending",
        HomeSection::Popular => "feed_popular",
        HomeSection::Upcoming => "feed_upcoming",
        HomeSection::Recommended => "recommended_for_you",
        HomeSection::Calendar => "week_heading",
    }
}
