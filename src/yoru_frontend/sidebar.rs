//! The sidebar: the pages it lists, and its narrow form, which can widen under the mouse.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use yoru::{
    NodeId, TaskId, Ui,
    input::MouseKind,
    layout::{Align, Padding, StackLayout},
    raw_elements::{Geometry, frame::Frame},
    utils::{Backdrop, Color, Ease, Size, Vec2},
    widgets::ScrollArea,
};
use zanui::backend::settings::{MotionPreference, Page, SidebarMode};

use super::{
    CLEAR, Context, Route, chrome, controls, i18n::tr, label, modal, motion, quiet, theme,
    workspace,
};

const NARROW: f32 = 72.0;
const NARROW_INSET: f32 = 13.0;
/// The height of a line of words in the narrow sidebar.
const WORD: f32 = 16.0;
/// Over everything on a page, and under the top bar's popup and the dialogs.
const LAYER: u16 = 82;
const WIDEN: Duration = Duration::from_millis(150);
/// Crossing the sidebar must not open it.
const OPEN_DELAY: Duration = Duration::from_millis(90);
const CLOSE_DELAY: Duration = Duration::from_millis(60);

const EXPLORE: [Page; 6] = [
    Page::Home,
    Page::Discover,
    Page::Search,
    Page::Characters,
    Page::Studios,
    Page::Calendar,
];
const COLLECTION: [Page; 3] = [Page::Library, Page::ManualLibrary, Page::Statistics];

thread_local! {
    static MODE: Cell<SidebarMode> = const { Cell::new(SidebarMode::Full) };
    static NARROW_RAIL: RefCell<Option<Rc<Rail>>> = const { RefCell::new(None) };
    static POINTER: Cell<Option<Vec2>> = const { Cell::new(None) };
    /// Counts how often something in the sidebar got the mouse.
    static ENTERED: Cell<u64> = const { Cell::new(0) };
}

pub(super) fn set_mode(mode: SidebarMode) {
    MODE.set(mode);
}

/// The width the sidebar takes from the page.
pub(super) fn width(window: f32) -> f32 {
    match MODE.get() {
        SidebarMode::Full => full_width(window),
        SidebarMode::Icons | SidebarMode::Hover => NARROW,
    }
}

fn full_width(window: f32) -> f32 {
    if window < 1100.0 { 176.0 } else { 208.0 }
}

pub(super) fn route(page: Page) -> Route {
    match page {
        Page::Home => Route::Home,
        Page::Discover => Route::Discover,
        Page::Search => Route::Search,
        Page::Characters => Route::Characters,
        Page::Studios => Route::Studios,
        Page::Calendar => Route::Calendar,
        Page::Library => Route::Library,
        Page::ManualLibrary => Route::ManualLibrary,
        Page::Statistics => Route::Statistics,
    }
}

/// Fills the empty `root`, which is `width` wide.
pub(super) fn build(ui: &mut Ui, cx: &Context, root: NodeId) {
    cx.navigation.borrow_mut().tabs.clear();
    NARROW_RAIL.take();
    let full = full_width(ui.window_size().x());
    let hidden = cx.settings.borrow().look.hidden_pages.clone();
    let groups = [("explore", &EXPLORE[..]), ("your_collection", &COLLECTION)].map(
        |(title, pages)| -> (_, Vec<_>) {
            let shown = pages.iter().filter(|page| !hidden.contains(page));
            (title, shown.map(|&page| route(page)).collect())
        },
    );
    ui.child_of(root, |ui| match MODE.get() {
        SidebarMode::Full => build_full(ui, cx, full, &groups),
        mode => build_narrow(ui, cx, full, &groups, mode),
    });
}

type Groups = [(&'static str, Vec<Route>); 2];

fn add_tab(ui: &mut Ui, cx: &Context, route: Route, shape: chrome::TabShape) -> [NodeId; 2] {
    let tab = chrome::Tab::build(ui, cx, route, shape);
    let nodes = tab.nodes();
    cx.navigation.borrow_mut().tabs.push(tab);
    nodes
}

fn build_full(ui: &mut Ui, cx: &Context, width: f32, groups: &Groups) {
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Fill)
            .padding(16.0)
            .gap(8.0),
        |ui| {
            chrome::logo(ui);
            let width = width - 32.0;
            let tab = |ui: &mut Ui, route, width| {
                add_tab(ui, cx, route, chrome::TabShape::Full { width });
            };
            ui.frame(Frame::new(Size::Fill, Size::Px(12.0), CLEAR));
            page_list(ui, true, |ui| {
                for (index, (title, routes)) in groups.iter().enumerate() {
                    if routes.is_empty() {
                        continue;
                    }
                    if index > 0 {
                        ui.frame(Frame::new(Size::Fill, Size::Px(12.0), CLEAR));
                    }
                    quiet(ui, tr(title));
                    for &route in routes {
                        tab(ui, route, width);
                    }
                }
            });
            ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));
            tab(ui, Route::Settings, width);
            ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Auto).gap(4.0),
                |ui| {
                    tab(ui, Route::Account, width - 42.0);
                    chrome::notification_button(ui, &cx.notifications, &cx.modals, None);
                },
            );
            quiet(ui, tr("data_artwork_by_anilist"));
        },
    );
}

/// Everything keeps its place while the sidebar widens over the page; only the words appear.
fn build_narrow(ui: &mut Ui, cx: &Context, full: f32, groups: &Groups, mode: SidebarMode) {
    let mut frame = Frame::new(Size::Px(NARROW), Size::Fill, theme::rail())
        .clip(true)
        .block_input(true);
    frame.geometry.layer = LAYER;
    frame.set_on_hover(|_, _| entered());
    frame.set_on_leave(|ui, (_, geometry)| left(ui, *geometry));
    let panel = ui.frame(frame);
    let shape = chrome::TabShape::Narrow {
        width: full - 2.0 * NARROW_INSET,
        captioned: mode == SidebarMode::Icons,
    };
    let mut rows = Vec::new();
    let mut words = Vec::new();
    let mut lines = Vec::new();
    let mut spacer = None;
    let mut logo = None;
    ui.child_of(panel, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Fill)
                .padding(Padding {
                    top: 16.0,
                    bottom: 16.0,
                    left: NARROW_INSET,
                    right: NARROW_INSET,
                })
                .gap(8.0),
            |ui| {
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).padding(Padding {
                        top: 0.0,
                        bottom: 0.0,
                        // Centers the badge over the icons.
                        left: 5.0,
                        right: 0.0,
                    }),
                    |ui| logo = Some(chrome::logo(ui)),
                );
                spacer = Some(ui.frame(Frame::new(Size::Fill, Size::Px(12.0), CLEAR)));
                page_list(ui, false, |ui| {
                    for (index, (title, routes)) in groups.iter().enumerate() {
                        if routes.is_empty() {
                            continue;
                        }
                        if index > 0 {
                            ui.frame(Frame::new(Size::Fill, Size::Px(12.0), CLEAR));
                        }
                        let [line, text] = word(ui, tr(title));
                        lines.push(line);
                        words.push(text);
                        for &route in routes {
                            rows.push(add_tab(ui, cx, route, shape));
                        }
                    }
                });
                ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));
                rows.push(chrome::notification_button(
                    ui,
                    &cx.notifications,
                    &cx.modals,
                    Some(shape),
                ));
                rows.push(add_tab(ui, cx, Route::Settings, shape));
                rows.push(add_tab(ui, cx, Route::Account, shape));
                let [line, text] = word(ui, tr("data_artwork_by_anilist"));
                lines.push(line);
                words.push(text);
            },
        );
    });
    let spacer = spacer.expect("sidebar spacer mounted");
    // Without room for everything, the icons matter more than the words between them.
    let needed = full_height(groups);
    let mut last = None;
    ui.on_update(panel, move |ui, panel| {
        let Some(height) = ui.frame_mut(panel).map(|panel| panel.geometry.size.y()) else {
            return;
        };
        let tight = mode == SidebarMode::Icons || height < needed;
        if height <= 0.0 || last.replace(tight) == Some(tight) {
            return;
        }
        let sized = lines.iter().map(|&line| (line, WORD));
        for (node, height) in sized.chain([(spacer, 12.0)]) {
            if let Some(mut frame) = ui.frame_mut(node) {
                frame.geometry.height = Size::Px(if tight { 0.0 } else { height });
            }
        }
    });
    let rail = Rail {
        panel,
        rows,
        words,
        logo: logo.expect("sidebar logo mounted"),
        full,
        width: Cell::new(NARROW),
        open: Cell::new(false),
        task: Cell::new(None),
    };
    rail.set_width(ui, NARROW);
    if mode == SidebarMode::Hover {
        NARROW_RAIL.set(Some(Rc::new(rail)));
    }
}

/// The height at which the narrow sidebar shows everything without scrolling.
fn full_height(groups: &Groups) -> f32 {
    const ROW: f32 = 39.0;
    let shown: Vec<_> = groups.iter().map(|(_, routes)| routes.len()).collect();
    let titles = shown.iter().filter(|&&count| count > 0).count() as f32;
    let pages = shown.iter().sum::<usize>() as f32;
    let list = titles * (WORD + 4.0) + pages * (ROW + 4.0) + (titles - 1.0).max(0.0) * 16.0 - 4.0;
    // The logo, the space under it, the line, three rows and the credit, 8 apart.
    32.0 + 48.0 + 12.0 + list + 1.0 + 3.0 * ROW + WORD + 7.0 * 8.0
}

/// The scrolling part of the sidebar. Rows fade out at an edge that hides more of them.
fn page_list(ui: &mut Ui, scroll_bar: bool, build: impl FnOnce(&mut Ui)) {
    const FADE: f32 = 36.0;
    let root = ui.frame(Frame::new(Size::Fill, Size::Fill, CLEAR).clip(true));
    let mut nodes = None;
    ui.child_of(root, |ui| {
        let list = ScrollArea::new(Size::Fill, Size::Fill)
            .gap(4.0)
            .scroll_bar(scroll_bar)
            .build(ui, build);
        // Solid at the outer edge. Yoru's 0° points up.
        let edges = [180.0, 0.0].map(|angle| {
            let clear = theme::alpha(theme::rail(), 0);
            let mut edge = Frame::new(Size::Fill, Size::Px(FADE), clear).gradient(clear, angle);
            edge.visible = false;
            ui.frame(edge)
        });
        nodes = Some((list.root, edges));
    });
    let (list, [top, bottom]) = nodes.expect("sidebar list mounted");
    ui.on_update(root, move |ui, _| {
        let Some((above, end, height)) = ui.frame_mut(list).map(|list| {
            let g = &list.geometry;
            (g.scroll.y(), g.max_scroll().y(), g.size.y())
        }) else {
            return;
        };
        for (node, hidden, y) in [(top, above, 0.0), (bottom, end - above, height - FADE)] {
            let opacity = ((hidden / FADE).clamp(0.0, 1.0) * 255.0) as u8;
            let color = theme::alpha(theme::rail(), opacity);
            let offset = Vec2::new(0.0, y);
            if let Some(mut edge) = ui.frame_mut(node)
                && (edge.style.color != color || edge.geometry.offset != offset)
            {
                edge.visible = opacity > 0;
                edge.style.color = color;
                edge.geometry.offset = offset;
            }
        }
    });
}

/// A line of text that only shows in the wide sidebar, and the frame that keeps its room.
fn word(ui: &mut Ui, text: &str) -> [NodeId; 2] {
    let line = ui.frame(Frame::new(Size::Fill, Size::Px(WORD), CLEAR));
    let mut node = line;
    ui.child_of(line, |ui| {
        node = ui.frame(Frame::new(Size::Fill, Size::Fill, CLEAR).clip(true));
        ui.child_of(node, |ui| quiet(ui, text));
    });
    [line, node]
}

struct Rail {
    panel: NodeId,
    /// Each with its label.
    rows: Vec<[NodeId; 2]>,
    words: Vec<NodeId>,
    logo: NodeId,
    full: f32,
    width: Cell<f32>,
    open: Cell<bool>,
    /// The running animation, or the wait before it.
    task: Cell<Option<TaskId>>,
}

impl Rail {
    fn set_width(&self, ui: &mut Ui, width: f32) {
        self.width.set(width);
        let amount = (width - NARROW) / (self.full - NARROW);
        let (fill, glass) = theme::floating(theme::Floating::Sidebar);
        if let Some(mut panel) = ui.frame_mut(self.panel) {
            panel.geometry.width = Size::Px(width);
            // The narrow one is over nothing, so it is solid and costs nothing.
            panel.style.color = theme::rail().lerp(fill, amount);
            panel.backdrop = glass
                .filter(|_| amount > 0.0)
                .map(|glass| Box::new(Backdrop::blur(glass.blur * amount)));
            panel.style.shadow = (amount > 0.0).then(|| yoru::raw_elements::frame::Shadow {
                offset: Vec2::new(4.0, 0.0),
                blur: 24.0,
                color: Color::rgba(0, 0, 0, (90.0 * amount) as u8),
            });
        }
        for &[row, label] in &self.rows {
            if let Some(mut label) = ui.text_mut(label) {
                label.visible = amount > 0.0;
            }
            if let Some(mut row) = ui.frame_mut(row) {
                row.geometry.width = Size::Px(width - 2.0 * NARROW_INSET);
            }
        }
        let shown = amount > 0.5;
        for &word in &self.words {
            if let Some(mut word) = ui.frame_mut(word) {
                word.visible = shown;
            }
        }
        if let Some(mut logo) = ui.stack_mut(self.logo) {
            logo.visible = shown;
        }
    }

    fn aim(self: &Rc<Self>, ui: &mut Ui, open: bool, delay: Duration, reduced: bool) {
        if self.open.replace(open) == open {
            return;
        }
        if let Some(task) = self.task.take() {
            ui.cancel(task);
        }
        let rail = self.clone();
        self.task
            .set(Some(ui.after(self.panel, delay, move |ui, _| {
                rail.task.take();
                let (from, to) = (rail.width.get(), if open { rail.full } else { NARROW });
                if reduced || from == to {
                    rail.set_width(ui, to);
                    return;
                }
                let moving = rail.clone();
                rail.task.set(Some(ui.animate(
                    rail.panel,
                    WIDEN,
                    Ease::Linear,
                    move |ui, _, t| {
                        moving.set_width(ui, from + (to - from) * motion::smoothstep(t));
                    },
                )));
            })));
    }
}

/// Follows the mouse for the sidebar that widens under it.
pub(super) fn install(ui: &mut Ui, cx: &Context) {
    let context = cx.clone();
    let pressed = Cell::new(false);
    ui.on_mouse_event(move |ui, event| {
        POINTER.set(Some(event.cursor));
        match event.kind {
            MouseKind::Press(_) => pressed.set(true),
            MouseKind::Release(_) => pressed.set(false),
            _ => {}
        }
        let Some(rail) = NARROW_RAIL.with_borrow(Clone::clone) else {
            return;
        };
        let over = (0.0..rail.width.get()).contains(&event.cursor.x());
        let open = over
            && (rail.open.get()
                || !pressed.get()
                    && !context.modals.is_open()
                    && !context.navigation.borrow().current().is_reader());
        let reduced = context.settings.borrow().motion == MotionPreference::Reduced;
        let delay = if open { OPEN_DELAY } else { CLOSE_DELAY };
        rail.aim(ui, open, delay, reduced);
    });
    let settings = cx.settings.clone();
    ui.on_window_focus(move |ui, focused| {
        if !focused && let Some(rail) = NARROW_RAIL.with_borrow(Clone::clone) {
            let reduced = settings.borrow().motion == MotionPreference::Reduced;
            rail.aim(ui, false, CLOSE_DELAY, reduced);
        }
    });
}

/// Something in the sidebar got the mouse.
pub(super) fn entered() {
    ENTERED.set(ENTERED.get() + 1);
}

/// Something in the sidebar lost the mouse. If nothing else there gets it, although its last known
/// position is still here, then it left the window, which sends no event of its own.
pub(super) fn left(ui: &mut Ui, geometry: Geometry) {
    let Some(rail) = NARROW_RAIL.with_borrow(Clone::clone) else {
        return;
    };
    let last = (ENTERED.get(), POINTER.get());
    if !last.1.is_some_and(|pointer| geometry.contains(pointer)) {
        return;
    }
    ui.after(rail.panel, CLOSE_DELAY, move |ui, _| {
        if (ENTERED.get(), POINTER.get()) == last {
            rail.aim(ui, false, Duration::ZERO, controls::reduced_motion());
        }
    });
}

/// The dialog that chooses which pages the sidebar lists. Home always stays.
pub(super) fn choose_pages(ui: &mut Ui, cx: &Context) {
    let dialog = cx.modals.show(ui, None, tr("sidebar_pages"), 480.0);
    let hidden = Rc::new(RefCell::new(cx.settings.borrow().look.hidden_pages.clone()));
    dialog.body.add(ui, |ui| {
        label(ui, tr("sidebar_pages_hint"));
        for &page in EXPLORE.iter().chain(&COLLECTION) {
            if page == Page::Home {
                continue;
            }
            ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Auto)
                    .gap(10.0)
                    .align(Align::Center),
                |ui| {
                    let state = hidden.clone();
                    let shown = !hidden.borrow().contains(&page);
                    controls::switch(ui, shown).set_on_change(move |_, on| {
                        let mut hidden = state.borrow_mut();
                        if on {
                            hidden.remove(&page);
                        } else {
                            hidden.insert(page);
                        }
                    });
                    theme::icon(chrome::route_icon(route(page)), 16.0, theme::muted()).build(ui);
                    theme::text(chrome::route_label(route(page)))
                        .max_lines(1)
                        .ellipsis()
                        .selectable(false)
                        .build(ui);
                },
            );
        }
    });
    ui.child_of(dialog.footer, |ui| {
        let notice = ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |_| {});
        let cx = cx.clone();
        modal::primary(tr("apply_changes"), 140.0)
            .on_click(move |ui| {
                let before = cx.settings.borrow().clone();
                let mut after = before.clone();
                after.look.hidden_pages = hidden.borrow().clone();
                match workspace::save_settings(&cx, &before, &after) {
                    Ok(_) => cx.modals.close(ui),
                    Err(error) => {
                        ui.clear_children(notice);
                        ui.child_of(notice, |ui| label(ui, &error));
                    }
                }
            })
            .build(ui);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_is_listed_once_and_narrow_modes_give_the_page_more_room() {
        let listed: Vec<_> = EXPLORE.iter().chain(&COLLECTION).collect();
        assert_eq!(listed.len(), Page::ALL.len());
        assert!(Page::ALL.iter().all(|page| listed.contains(&page)));
        for window in [960.0, 1280.0] {
            set_mode(SidebarMode::Full);
            assert_eq!(width(window), full_width(window));
            for mode in [SidebarMode::Icons, SidebarMode::Hover] {
                set_mode(mode);
                assert!(width(window) < full_width(window));
            }
        }
        set_mode(SidebarMode::Full);
    }
}
