use yoru::{
    NodeId, Ui,
    layout::StackLayout,
    raw_elements::frame::Frame,
    utils::{Size, Vec2},
};
use zanui::backend::cache::{AnimePage, MediaKind};

use super::super::{Context, Route, slot};
use crate::yoru_frontend::{
    CLEAR, chrome::DetailIcon, controls::detail_action, i18n::tr, people, workspace,
};

mod staff;

const GAP: f32 = 8.0;

pub(super) struct Tools {
    root: NodeId,
    row: NodeId,
    quick: NodeId,
    actions: Vec<NodeId>,
}

impl Tools {
    pub(super) fn preferred_width(&self, ui: &mut Ui) -> f32 {
        self.actions
            .iter()
            .filter_map(|&node| ui.wanted_size(node))
            .map(|size| size.x() + GAP)
            .sum::<f32>()
            - GAP
            + 2.0
    }

    pub(super) fn layout(&self, ui: &mut Ui, column_width: Option<f32>, width: f32) {
        if let Some(mut root) = ui.stack_mut(self.root) {
            root.geometry.width = column_width.map_or(Size::Fill, Size::Px);
            root.padding.top = if column_width.is_some() { 10.0 } else { 0.0 };
        }
        let mut row = ActionRow::default();
        for &node in &self.actions {
            let size = ui.wanted_size(node).unwrap_or(Vec2::ZERO);
            let offset = row.place(size, width);
            if let Some(mut frame) = ui.frame_mut(node) {
                frame.geometry.offset = offset;
            }
        }
        if let Some(mut frame) = ui.frame_mut(self.row) {
            frame.geometry.height = Size::Px(row.height());
        }
        // The quick rating row only fits when every action stays on one line.
        if let Some(mut quick) = ui.stack_mut(self.quick) {
            quick.visible = row.y == 0.0;
        }
    }
}

#[derive(Default)]
struct ActionRow {
    x: f32,
    y: f32,
    line_height: f32,
}

impl ActionRow {
    fn place(&mut self, size: Vec2, available: f32) -> Vec2 {
        if self.x > 0.0 && self.x + size.x() > available {
            self.y += self.line_height + GAP;
            self.x = 0.0;
            self.line_height = 0.0;
        }
        let offset = Vec2::new(self.x, self.y);
        self.x += size.x() + GAP;
        self.line_height = self.line_height.max(size.y());
        offset
    }

    fn height(&self) -> f32 {
        self.y + self.line_height
    }
}

pub(super) fn mount(ui: &mut Ui, cx: &Context, id: u32, page: &AnimePage) -> Tools {
    let mut row = None;
    let mut library = None;
    let mut quick = None;
    let mut actions = Vec::new();
    let root = ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(2.0),
        |ui| {
            let frame = ui.frame(Frame::new(Size::Fill, Size::Auto, CLEAR));
            row = Some(frame);
            ui.child_of(frame, |ui| {
                if page.media_type == Some(MediaKind::Manga) {
                    actions.push(read_menu(ui, cx, id));
                }
                let lib = ui.frame(Frame::new(Size::Auto, Size::Auto, CLEAR));
                library = Some(lib);
                actions.push(lib);
                let cast = cx.clone();
                let action = detail_action(
                    ui,
                    tr("meet_the_characters"),
                    DetailIcon::Characters,
                    false,
                    true,
                );
                action.set_on_click(ui, move |ui| people::open_cast(ui, &cast, id));
                actions.push(action.root);
                let staff = cx.clone();
                let action = detail_action(
                    ui,
                    tr("view_staff_info"),
                    DetailIcon::Characters,
                    false,
                    true,
                );
                action.set_on_click(ui, move |ui| staff::open(ui, &staff, id));
                actions.push(action.root);
            });
            quick = Some(slot(ui));
        },
    );
    let quick = quick.unwrap();
    workspace::mount_detail_add(ui, cx, library.unwrap(), quick, page);
    Tools {
        root,
        row: row.unwrap(),
        quick,
        actions,
    }
}

fn read_menu(ui: &mut Ui, cx: &Context, id: u32) -> NodeId {
    let button = detail_action(ui, tr("read_manga"), DetailIcon::Library, true, true);
    let cx = cx.clone();
    button.set_on_click(ui, move |ui| {
        let Some(anchor) = ui.frame_mut(button.root).map(|frame| frame.geometry.area()) else {
            return;
        };
        let width = ui
            .frame_mut(button.root)
            .map_or(184.0, |frame| frame.geometry.size.x())
            .max(184.0);
        let menu = cx.modals.menu(ui, anchor, Vec2::new(width, 96.0));
        menu.body.add(ui, |ui| {
            for (label, route) in [
                (tr("read_local_manga"), Route::Reader(id)),
                (tr("read_online_manga"), Route::OnlineReader(id)),
            ] {
                let (cx, host) = (cx.clone(), cx.modals.clone());
                crate::yoru_frontend::action(ui, label, width - 16.0, move |ui| {
                    host.close(ui);
                    cx.navigate(ui, route);
                });
            }
        });
    });
    button.root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_actions_wrap_individually_and_keep_the_tallest_item() {
        let mut row = ActionRow::default();
        assert_eq!(row.place(Vec2::new(100.0, 38.0), 252.0), Vec2::ZERO);
        assert_eq!(
            row.place(Vec2::new(142.0, 42.0), 252.0),
            Vec2::new(108.0, 0.0)
        );
        assert_eq!(
            row.place(Vec2::new(130.0, 38.0), 252.0),
            Vec2::new(0.0, 50.0)
        );
        assert_eq!(row.height(), 88.0);
    }
}
