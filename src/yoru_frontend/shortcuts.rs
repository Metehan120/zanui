//! Adapt Yoru's window key events to the portable backend bindings.
use crate::yoru_frontend::i18n::tr;

use yoru::{
    NodeId, Ui,
    input::{ElementState, Key, KeyCode, NamedKey, PhysicalKey},
    states::{State, StateId},
};
use zanui::backend::shortcuts::{Action, Binding, Shortcuts};

use super::{Context, Route, switcher};

pub(super) type CaptureSlot = StateId;

pub(super) fn capture_slot<'a>(ui: &'a mut Ui<'_>, id: CaptureSlot) -> State<'a, Option<Capture>> {
    ui.state_mut(id).expect("window shortcut capture state")
}
type Record = Box<dyn FnMut(&mut Ui, Binding) -> bool>;

pub(super) struct Capture {
    scope: NodeId,
    record: Record,
}

impl Capture {
    pub(super) fn new(
        scope: NodeId,
        record: impl FnMut(&mut Ui, Binding) -> bool + 'static,
    ) -> Self {
        Self {
            scope,
            record: Box::new(record),
        }
    }
}

#[derive(Default)]
struct AltKeys {
    left: bool,
    right: bool,
    alt_graph: bool,
}

impl AltKeys {
    // Yoru exposes Shift and the platform shortcut modifier but not Alt on Linux/Windows.
    fn update(&mut self, physical: PhysicalKey, logical: &Key, pressed: bool) {
        match physical {
            PhysicalKey::Code(KeyCode::AltLeft) => self.left = pressed,
            PhysicalKey::Code(KeyCode::AltRight) => {
                self.right = pressed;
                self.alt_graph = pressed && *logical == Key::Named(NamedKey::AltGraph);
            }
            _ => {}
        }
    }
}

pub(super) fn install(ui: &mut Ui, cx: &Context) {
    let alt = ui.add_state(AltKeys::default()).id;
    ui.on_window_focus(move |ui, focused| {
        if !focused {
            *ui.state_mut(alt).expect("window Alt key state") = AltKeys::default();
        }
    });
    let cx = cx.clone();
    ui.on_keyboard_event(move |ui, event| {
        let pressed = event.state == ElementState::Pressed;
        let (tracked_alt, alt_graph) = {
            let mut alt = ui.state_mut::<AltKeys>(alt).expect("window Alt key state");
            alt.update(event.physical_key, &event.logical_key, pressed);
            (alt.left || alt.right, alt.alt_graph)
        };
        if !pressed || event.repeat {
            return;
        }
        let escape = event.logical_key == Key::Named(NamedKey::Escape);
        let command = ui.shortcut();
        let shift = ui.shift();
        let alt = if cfg!(target_os = "macos") {
            ui.word_jump()
        } else {
            tracked_alt
        };
        // Don't reinterpret AltGr text or a macOS Control-only chord as a binding.
        let supported_modifiers = !alt_graph && (!ui.ctrl() || command);
        let binding = || Binding {
            key: key_name(&event.key_without_modifiers).unwrap_or_default(),
            command,
            alt,
            shift,
        };
        let capture = capture_slot(ui, cx.shortcut_capture).take();
        if let Some(mut active) = capture
            && ui.root_of(active.scope).is_some()
        {
            if escape {
                cx.modals.cancel(ui);
            } else if !supported_modifiers
                || is_modifier(event.physical_key, &event.logical_key)
                || !(active.record)(ui, binding())
            {
                *capture_slot(ui, cx.shortcut_capture) = Some(active);
            }
            return;
        }
        if cx.modals.is_open() {
            if escape {
                cx.modals.cancel(ui);
            }
            return;
        }
        let route = cx.navigation.borrow().current();
        if !supported_modifiers
            || matches!(
                route,
                Route::Reader(_) | Route::OnlineReader(_) | Route::ManualReader(_)
            )
        {
            return;
        }
        // Yoru doesn't expose whether a focused node accepts text. Conservatively
        // apply the same typing exceptions as egui to any focused node.
        let typing = ui.focused().is_some();
        let action = matching_action(&cx.settings.borrow().shortcuts, &binding(), typing);
        if let Some(action) = action {
            dispatch(ui, &cx, action);
        } else if escape
            && !typing
            && !command
            && !alt
            && !shift
            && ui.selected_text().is_none()
            && matches!(
                route,
                Route::Detail(_)
                    | Route::ManualDetail(_)
                    | Route::Characters
                    | Route::Studios
                    | Route::Studio(_)
            )
        {
            cx.back(ui);
        }
    });
}

fn is_modifier(physical: PhysicalKey, logical: &Key) -> bool {
    matches!(
        physical,
        PhysicalKey::Code(KeyCode::MetaLeft | KeyCode::MetaRight)
    ) || matches!(
        logical,
        Key::Named(
            NamedKey::Alt
                | NamedKey::AltGraph
                | NamedKey::Control
                | NamedKey::Shift
                | NamedKey::Meta
        )
    )
}

fn key_name(key: &Key) -> Option<String> {
    Some(
        match key {
            Key::Character(text)
                if text.len() == 1 && text.as_bytes()[0].is_ascii_alphanumeric() =>
            {
                return Some(text.to_ascii_uppercase());
            }
            Key::Named(NamedKey::ArrowLeft) => "ArrowLeft",
            Key::Named(NamedKey::ArrowRight) => "ArrowRight",
            Key::Named(NamedKey::ArrowUp) => "ArrowUp",
            Key::Named(NamedKey::ArrowDown) => "ArrowDown",
            Key::Named(NamedKey::Tab) => "Tab",
            Key::Named(NamedKey::F5) => "F5",
            _ => return None,
        }
        .into(),
    )
}

fn same_chord(a: &Binding, b: &Binding) -> bool {
    a.command == b.command
        && a.alt == b.alt
        && a.shift == b.shift
        && a.portable_key()
            .is_some_and(|key| Some(key) == b.portable_key())
}

pub(super) fn assign(
    shortcuts: &mut Shortcuts,
    action: Action,
    binding: Option<Binding>,
) -> Result<(), String> {
    // egui's key names (e.g. "Left") and the default names ("ArrowLeft")
    // can denote the same key even when their stored strings differ.
    if let Some(binding) = &binding
        && binding.valid()
        && let Some(other) = Action::ALL.into_iter().find(|other| {
            *other != action
                && shortcuts
                    .get(*other)
                    .is_some_and(|saved| same_chord(saved, binding))
        })
    {
        return Err(tr("shortcut_assigned").replace("{action}", other.label()));
    }
    shortcuts.set(action, binding)
}

fn matching_action(shortcuts: &Shortcuts, key: &Binding, typing: bool) -> Option<Action> {
    if !key.valid() {
        return None;
    }
    Action::ALL.into_iter().find(|action| {
        (!typing
            || matches!(action, Action::FocusSearch | Action::QuickSwitcher)
            || (*action == Action::Refresh && key.key == "F5")
            || (matches!(action, Action::NextPage | Action::PreviousPage)
                && key.key == "Tab"
                && key.command))
            && shortcuts
                .get(*action)
                .is_some_and(|binding| same_chord(binding, key))
    })
}

fn dispatch(ui: &mut Ui, cx: &Context, action: Action) {
    match action {
        Action::FocusSearch => {
            if let Some(bar) = cx.navigation.borrow().topbar.as_ref() {
                bar.search.focus(ui);
            }
        }
        Action::QuickSwitcher => switcher::open(ui, cx),
        Action::Back => cx.back(ui),
        Action::Forward => cx.forward(ui),
        Action::Refresh => cx.refresh(ui),
        Action::NextPage | Action::PreviousPage => {
            let route = {
                let nav = cx.navigation.borrow();
                cycle_page(&nav.history[..=nav.cursor], action == Action::PreviousPage)
            };
            cx.navigate(ui, route);
        }
        _ => {
            if let Some(route) = route_for(action) {
                cx.navigate(ui, route);
            }
        }
    }
}

fn route_for(action: Action) -> Option<Route> {
    Some(match action {
        Action::Home => Route::Home,
        Action::Discover => Route::Discover,
        Action::Library => Route::Library,
        Action::Characters => Route::Characters,
        Action::Statistics => Route::Statistics,
        Action::Account => Route::Account,
        Action::Search => Route::Search,
        Action::Studios => Route::Studios,
        Action::Settings => Route::Settings,
        _ => return None,
    })
}

// Follow Yoru's rail, including its Calendar and Manual Library routes.
const PAGE_ORDER: [Route; 11] = [
    Route::Home,
    Route::Discover,
    Route::Search,
    Route::Characters,
    Route::Studios,
    Route::Calendar,
    Route::Library,
    Route::ManualLibrary,
    Route::Statistics,
    Route::Settings,
    Route::Account,
];

fn cycle_page(history: &[Route], previous: bool) -> Route {
    let base = history
        .iter()
        .rev()
        .find_map(|route| PAGE_ORDER.iter().position(|page| page == route))
        .unwrap_or(0);
    let offset = if previous { PAGE_ORDER.len() - 1 } else { 1 };
    PAGE_ORDER[(base + offset) % PAGE_ORDER.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_defaults_dispatch_and_require_the_exact_modifiers() {
        let shortcuts = Shortcuts::default();
        for action in Action::ALL {
            let binding = action.default_binding();
            assert_eq!(matching_action(&shortcuts, &binding, false), Some(action));
            let wrong = Binding {
                alt: !binding.alt,
                ..binding
            };
            assert_eq!(matching_action(&shortcuts, &wrong, false), None);
        }
        assert_eq!(route_for(Action::Settings), Some(Route::Settings));
        assert_eq!(route_for(Action::Library), Some(Route::Library));
        assert_eq!(route_for(Action::Back), None);
    }

    #[test]
    fn typing_keeps_only_the_shared_exceptions() {
        let mut shortcuts = Shortcuts::default();
        for action in Action::ALL {
            let expected = matches!(
                action,
                Action::FocusSearch
                    | Action::QuickSwitcher
                    | Action::Refresh
                    | Action::NextPage
                    | Action::PreviousPage
            )
            .then_some(action);
            assert_eq!(
                matching_action(&shortcuts, &action.default_binding(), true),
                expected
            );
        }
        let custom = Binding {
            key: "R".into(),
            command: true,
            ..Binding::default()
        };
        assign(&mut shortcuts, Action::Refresh, Some(custom.clone())).unwrap();
        assert_eq!(
            matching_action(&shortcuts, &custom, false),
            Some(Action::Refresh)
        );
        assert_eq!(matching_action(&shortcuts, &custom, true), None);
    }

    #[test]
    fn rebound_and_unbound_actions_and_egui_key_aliases() {
        let mut shortcuts = Shortcuts::default();
        let alt_left = Action::Back.default_binding();
        let egui_left = Binding {
            key: "Left".into(),
            ..alt_left.clone()
        };
        assert!(assign(&mut shortcuts, Action::Forward, Some(egui_left.clone())).is_err());
        assign(&mut shortcuts, Action::Back, None).unwrap();
        assert_eq!(matching_action(&shortcuts, &alt_left, false), None);
        assign(&mut shortcuts, Action::Forward, Some(egui_left)).unwrap();
        assert!(assign(&mut shortcuts, Action::Back, Some(alt_left.clone())).is_err());
        assert_eq!(
            matching_action(&shortcuts, &alt_left, false),
            Some(Action::Forward)
        );
        assert_eq!(
            matching_action(&shortcuts, &Action::Forward.default_binding(), false),
            None
        );
        let reserved = Binding {
            key: "W".into(),
            command: true,
            ..Binding::default()
        };
        assert!(assign(&mut shortcuts, Action::Forward, Some(reserved)).is_err());
    }

    #[test]
    fn maps_winit_keys_and_tracks_alt_sides_and_alt_graph() {
        for (key, expected) in [
            (Key::Character("k".into()), Some("K")),
            (Key::Character("9".into()), Some("9")),
            (Key::Character("é".into()), None),
            (Key::Named(NamedKey::ArrowRight), Some("ArrowRight")),
            (Key::Named(NamedKey::Tab), Some("Tab")),
            (Key::Named(NamedKey::Escape), None),
        ] {
            assert_eq!(key_name(&key).as_deref(), expected);
        }
        let mut alt = AltKeys::default();
        let left = PhysicalKey::Code(KeyCode::AltLeft);
        let right = PhysicalKey::Code(KeyCode::AltRight);
        alt.update(left, &Key::Named(NamedKey::Alt), true);
        alt.update(right, &Key::Named(NamedKey::AltGraph), true);
        alt.update(left, &Key::Named(NamedKey::Alt), false);
        assert!(!alt.left && alt.right && alt.alt_graph);
        alt.update(right, &Key::Named(NamedKey::Alt), false);
        assert!(!alt.left && !alt.right && !alt.alt_graph);
    }

    #[test]
    fn cycles_the_yoru_rail_with_wrap_and_detail_origin() {
        use Route::*;
        assert_eq!(cycle_page(&[Home], true), Account);
        assert_eq!(cycle_page(&[Account], false), Home);
        assert_eq!(cycle_page(&[Studios], false), Calendar);
        assert_eq!(cycle_page(&[Library], false), ManualLibrary);
        assert_eq!(
            cycle_page(&[Home, Search, Detail(1), Detail(2)], false),
            Characters
        );
        assert_eq!(cycle_page(&[Detail(1)], false), Discover);
        assert_eq!(
            cycle_page(&[ManualLibrary, ManualDetail(1)], false),
            Statistics
        );
    }
}
