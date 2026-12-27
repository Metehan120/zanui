use yoru::{
    NodeId, Ui,
    layout::StackLayout,
    mutable::TextMut,
    raw_elements::frame::Frame,
    utils::{Icon, Size, Vec2},
};
use zanui::backend::cache::{AnimePage, MediaKind};

use super::{
    super::{Context, Route, slot, title},
    TOOLS_COLUMN,
};
use crate::yoru_frontend::{
    CLEAR,
    controls::detail_action,
    i18n::tr,
    people, theme,
    workspace::{self, Credits},
};

mod staff;
mod streaming;

const GAP: f32 = 8.0;
/// The width buttons share when they go in pairs, unless a label needs more.
const PAIRED: f32 = 172.0;
const ARROW: f32 = 28.0;

pub(super) struct Tools {
    root: NodeId,
    row: NodeId,
    quick: NodeId,
    actions: Vec<NodeId>,
}

impl Tools {
    /// The width the actions take as they are now.
    pub(super) fn row_width(&self, ui: &mut Ui) -> f32 {
        self.actions
            .iter()
            .filter_map(|&node| action_size(ui, node))
            .map(|size| size.x() + GAP)
            .sum()
    }

    /// The width of one line, with each button as wide as its label needs.
    pub(super) fn line_width(&self, ui: &mut Ui) -> f32 {
        let buttons = self.buttons(ui);
        let widths = buttons
            .iter()
            .map(|&button| natural_width(ui, button) + GAP);
        widths.sum::<f32>() - GAP + 2.0
    }

    fn buttons(&self, ui: &mut Ui) -> Vec<NodeId> {
        let mut buttons = Vec::new();
        for &action in &self.actions {
            if action_size(ui, action).is_some() {
                find_buttons(ui, action, &mut buttons);
            }
        }
        buttons
    }

    pub(super) fn layout(&self, ui: &mut Ui, column_width: Option<f32>, width: f32) {
        if let Some(mut root) = ui.stack_mut(self.root) {
            root.geometry.width = column_width.map_or(Size::Fill, Size::Px);
            root.padding.top = if column_width.is_some() { 10.0 } else { 0.0 };
        }
        // Without room for one line, the buttons share a width and go in pairs.
        let pairs = self.line_width(ui) > width + 2.0;
        let width = if pairs {
            width.min(TOOLS_COLUMN)
        } else {
            width
        };
        for button in self.buttons(ui) {
            let natural = natural_width(ui, button);
            // The arrow beside "Add" keeps its size.
            let shared = if pairs && natural > ARROW {
                PAIRED
            } else {
                0.0
            };
            set_width(ui, button, natural.max(shared));
        }
        let mut row = ActionRow::default();
        for &node in &self.actions {
            let Some(size) = action_size(ui, node) else {
                continue;
            };
            let offset = row.place(size, width);
            if let Some(mut frame) = ui.frame_mut(node) {
                frame.geometry.offset = offset;
            }
        }
        if let Some(mut frame) = ui.frame_mut(self.row) {
            frame.geometry.height = Size::Px(row.height());
        }
        // Below the title, the quick rating row only fits when every action stays on one line.
        if let Some(mut quick) = ui.stack_mut(self.quick) {
            quick.visible = column_width.is_some() || row.y == 0.0;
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
    let mut credits = None;
    let mut actions = Vec::new();
    let root = ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(2.0),
        |ui| {
            let frame = ui.frame(Frame::new(Size::Fill, Size::Auto, CLEAR));
            row = Some(frame);
            ui.child_of(frame, |ui| {
                if page.media_type == Some(MediaKind::Manga) {
                    actions.push(read_button(ui, cx, id));
                }
                let lib = ui.frame(Frame::new(Size::Auto, Size::Auto, CLEAR));
                library = Some(lib);
                actions.push(lib);
                if page.media_type != Some(MediaKind::Manga) {
                    let watch = cx.clone();
                    let action = detail_action(ui, tr("where_to_watch"), Icon::Play, false, true);
                    let name = title(page, cx.settings.borrow().title_language).to_owned();
                    action.set_on_click(ui, move |ui| streaming::open(ui, &watch, id, &name));
                    actions.push(action.root);
                }
                let cast = cx.clone();
                let button = detail_action(ui, tr("meet_the_characters"), Icon::Users, false, true);
                button.set_on_click(ui, move |ui| people::open_cast(ui, &cast, id));
                let staff = cx.clone();
                let other = detail_action(ui, tr("view_staff_info"), Icon::Users, false, true);
                other.set_on_click(ui, move |ui| staff::open(ui, &staff, id));
                let both = Credits {
                    separate: [button.root, other.root],
                    merged: credits_menu(ui, cx, id),
                };
                both.merge(ui, cx.settings.borrow().look.merge_all_credits);
                actions.extend(both.separate);
                actions.push(both.merged);
                credits = Some(both);
            });
            quick = Some(slot(ui));
        },
    );
    let quick = quick.unwrap();
    workspace::mount_detail_add(ui, cx, library.unwrap(), quick, credits.unwrap(), page);
    Tools {
        root,
        row: row.unwrap(),
        quick,
        actions,
    }
}

/// Opens a menu with the cast and the staff. Returns the button.
fn credits_menu(ui: &mut Ui, cx: &Context, id: u32) -> NodeId {
    let button = detail_action(ui, tr("characters_and_staff"), Icon::Users, false, true);
    let cx = cx.clone();
    button.set_on_click(ui, move |ui| {
        let width = ui
            .frame_mut(button.root)
            .map_or(0.0, |frame| frame.geometry.size.x())
            .max(200.0);
        let context = cx.clone();
        cx.modals.choose(
            ui,
            button.root,
            width,
            [tr("meet_the_characters"), tr("view_staff_info")],
            move |ui, index| match index {
                0 => people::open_cast(ui, &context, id),
                _ => staff::open(ui, &context, id),
            },
        );
    });
    button.root
}

/// The library action holds its buttons in rows; the others are buttons themselves.
fn find_buttons(ui: &mut Ui, node: NodeId, buttons: &mut Vec<NodeId>) {
    let children = ui.children(node).to_vec();
    if children.iter().any(|&child| ui.text_mut(child).is_some()) {
        buttons.push(node);
        return;
    }
    for child in children {
        find_buttons(ui, child, buttons);
    }
}

/// How wide a button was made. Its label keeps that width when the button is widened.
fn natural_width(ui: &mut Ui, button: NodeId) -> f32 {
    match label(ui, button).map(|label| label.geometry.width) {
        Some(Size::Px(width)) => width + 2.0 * theme::glass_button().padding,
        _ => 0.0,
    }
}

fn set_width(ui: &mut Ui, button: NodeId, width: f32) {
    let spare = width - natural_width(ui, button);
    if let Some(mut label) = label(ui, button) {
        label.geometry.offset = Vec2::new(
            theme::glass_button().padding + spare / 2.0,
            label.geometry.offset.y(),
        );
    }
    if let Some(mut frame) = ui.frame_mut(button) {
        frame.geometry.width = Size::Px(width);
    }
}

fn label<'a>(ui: &'a mut Ui<'_>, button: NodeId) -> Option<TextMut<'a>> {
    let label = *ui.children(button).first()?;
    ui.text_mut(label)
}

/// The size of an action, or `None` while it is hidden.
fn action_size(ui: &mut Ui, node: NodeId) -> Option<Vec2> {
    ui.frame_mut(node).filter(|frame| frame.visible)?;
    Some(ui.wanted_size(node).unwrap_or(Vec2::ZERO))
}

fn read_button(ui: &mut Ui, cx: &Context, id: u32) -> NodeId {
    let button = detail_action(ui, tr("read_manga"), Icon::FileText, true, true);
    let cx = cx.clone();
    button.set_on_click(ui, move |ui| cx.navigate(ui, Route::Reader(id)));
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
