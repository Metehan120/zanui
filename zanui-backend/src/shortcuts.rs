//! Portable shortcut storage. Command means Ctrl on Linux/Windows and ⌘ on macOS.
use egui::{Key, Modifiers};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    FocusSearch,
    QuickSwitcher,
    Home,
    Discover,
    Library,
    Characters,
    Statistics,
    Account,
    Search,
    Studios,
    Settings,
    Back,
    Forward,
    Refresh,
    NextPage,
    PreviousPage,
}
impl Action {
    pub const ALL: [Self; 16] = [
        Self::FocusSearch,
        Self::QuickSwitcher,
        Self::Home,
        Self::Discover,
        Self::Library,
        Self::Characters,
        Self::Statistics,
        Self::Account,
        Self::Search,
        Self::Studios,
        Self::Settings,
        Self::Back,
        Self::Forward,
        Self::Refresh,
        Self::NextPage,
        Self::PreviousPage,
    ];
    pub fn id(self) -> &'static str {
        match self {
            Self::FocusSearch => "focus_search",
            Self::QuickSwitcher => "quick_switcher",
            Self::Home => "home",
            Self::Discover => "discover",
            Self::Library => "library",
            Self::Characters => "characters",
            Self::Statistics => "statistics",
            Self::Account => "account",
            Self::Search => "search",
            Self::Studios => "studios",
            Self::Settings => "settings",
            Self::Back => "back",
            Self::Forward => "forward",
            Self::Refresh => "refresh",
            Self::NextPage => "next_page",
            Self::PreviousPage => "previous_page",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::FocusSearch => "Focus anime search",
            Self::QuickSwitcher => "Quick Switcher",
            Self::Home => "Home",
            Self::Discover => "Discover",
            Self::Library => "My library",
            Self::Characters => "Characters",
            Self::Statistics => "Statistics",
            Self::Account => "Account",
            Self::Search => "Search",
            Self::Studios => "Studios",
            Self::Settings => "Settings",
            Self::Back => "Back",
            Self::Forward => "Forward",
            Self::Refresh => "Refresh",
            Self::NextPage => "Next page",
            Self::PreviousPage => "Previous page",
        }
    }
    pub fn default_binding(self) -> Binding {
        let key = match self {
            Self::FocusSearch | Self::QuickSwitcher => "K",
            Self::Home => "1",
            Self::Discover => "2",
            Self::Library => "3",
            Self::Characters => "4",
            Self::Statistics => "5",
            Self::Account => "6",
            Self::Search => "7",
            Self::Studios => "8",
            Self::Settings => "9",
            Self::Back => "ArrowLeft",
            Self::Forward => "ArrowRight",
            Self::Refresh => "F5",
            Self::NextPage | Self::PreviousPage => "Tab",
        };
        let command = matches!(
            self,
            Self::FocusSearch | Self::QuickSwitcher | Self::NextPage | Self::PreviousPage
        );
        Binding {
            key: key.into(),
            command,
            alt: !command && self != Self::Refresh,
            shift: matches!(self, Self::FocusSearch | Self::PreviousPage),
        }
    }
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[serde(default)]
pub struct Binding {
    pub key: String,
    pub command: bool,
    pub alt: bool,
    pub shift: bool,
}
impl Default for Binding {
    fn default() -> Self {
        Self {
            key: String::new(),
            command: false,
            alt: false,
            shift: false,
        }
    }
}
impl Binding {
    pub fn key(&self) -> Option<Key> {
        let key = Key::from_name(&self.key)?;
        // Restrict persisted keys to a stable, small portable vocabulary.
        if matches!(
            key,
            Key::A
                | Key::B
                | Key::C
                | Key::D
                | Key::E
                | Key::F
                | Key::G
                | Key::H
                | Key::I
                | Key::J
                | Key::K
                | Key::L
                | Key::M
                | Key::N
                | Key::O
                | Key::P
                | Key::Q
                | Key::R
                | Key::S
                | Key::T
                | Key::U
                | Key::V
                | Key::W
                | Key::X
                | Key::Y
                | Key::Z
                | Key::Num0
                | Key::Num1
                | Key::Num2
                | Key::Num3
                | Key::Num4
                | Key::Num5
                | Key::Num6
                | Key::Num7
                | Key::Num8
                | Key::Num9
                | Key::ArrowLeft
                | Key::ArrowRight
                | Key::ArrowUp
                | Key::ArrowDown
                | Key::Tab
                | Key::F5
        ) {
            Some(key)
        } else {
            None
        }
    }
    pub fn valid(&self) -> bool {
        let Some(key) = self.key() else {
            return false;
        };
        (key == Key::F5 || self.command || self.alt)
            && !(self.command
                && matches!(
                    self.key.as_str(),
                    "Q" | "W" | "H" | "M" | "C" | "V" | "X" | "A" | "Z"
                ))
    }
    pub fn matches(&self, key: Key, modifiers: Modifiers) -> bool {
        self.key() == Some(key)
            && self.command == modifiers.command
            && self.alt == modifiers.alt
            && self.shift == modifiers.shift
            && (!modifiers.mac_cmd || self.command)
            && (!modifiers.ctrl || self.command)
    }
    pub fn label(&self) -> String {
        let mut parts = Vec::new();
        if self.command {
            parts.push(if cfg!(target_os = "macos") {
                "⌘"
            } else {
                "Ctrl"
            });
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        parts.push(&self.key);
        parts.join(" + ")
    }
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[serde(transparent)]
pub struct Shortcuts(pub BTreeMap<String, Option<Binding>>);
impl Default for Shortcuts {
    fn default() -> Self {
        Self(
            Action::ALL
                .into_iter()
                .map(|a| (a.id().into(), Some(a.default_binding())))
                .collect(),
        )
    }
}
impl Shortcuts {
    pub fn get(&self, action: Action) -> Option<&Binding> {
        self.0.get(action.id()).and_then(Option::as_ref)
    }
    pub fn label(&self, action: Action) -> String {
        self.get(action)
            .map(Binding::label)
            .unwrap_or_else(|| "Unbound".into())
    }
    pub fn set(&mut self, action: Action, binding: Option<Binding>) -> Result<(), String> {
        if let Some(binding) = &binding {
            if !binding.valid() {
                return Err("Use F5, or Command/Ctrl or Alt with a letter, digit, arrow or Tab. Escape, editing and OS-close combinations are reserved.".into());
            }
            if let Some(other) = Action::ALL
                .into_iter()
                .find(|a| *a != action && self.get(*a) == Some(binding))
            {
                return Err(format!("Already assigned to {}", other.label()));
            }
        }
        self.0.insert(action.id().into(), binding);
        Ok(())
    }
    pub fn normalize(&mut self) {
        let mut seen = Vec::new();
        self.0
            .retain(|id, _| Action::ALL.iter().any(|a| a.id() == id));
        for action in Action::ALL {
            if let Some(binding) = self.0.get_mut(action.id())
                && let Some(value) = binding
            {
                if !value.valid() || seen.contains(value) {
                    *binding = None;
                } else {
                    seen.push(value.clone());
                }
            }
        }
        // Defaults for missing actions must not displace saved bindings.
        for action in Action::ALL {
            self.0.entry(action.id().into()).or_insert_with(|| {
                let binding = action.default_binding();
                if seen.contains(&binding) {
                    None
                } else {
                    seen.push(binding.clone());
                    Some(binding)
                }
            });
        }
    }
    /// Consume one non-repeating key event only; never dispatch multiple actions in a frame.
    pub fn consume(&self, ctx: &egui::Context, typing: bool) -> Option<Action> {
        ctx.input_mut(|input| {
            let found = input.events.iter().enumerate().find_map(|(i, event)| {
                if let egui::Event::Key {
                    key,
                    modifiers,
                    pressed: true,
                    repeat: false,
                    ..
                } = event
                {
                    Action::ALL
                        .into_iter()
                        .find(|a| {
                            (!typing
                                || matches!(a, Action::FocusSearch | Action::QuickSwitcher)
                                || (*a == Action::Refresh && *key == Key::F5)
                                || (matches!(a, Action::NextPage | Action::PreviousPage)
                                    && *key == Key::Tab
                                    && modifiers.command))
                                && self.get(*a).is_some_and(|b| b.matches(*key, *modifiers))
                        })
                        .map(|a| (i, a))
                } else {
                    None
                }
            });
            found.map(|(i, action)| {
                input.events.remove(i);
                action
            })
        })
    }
}
