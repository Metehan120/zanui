//! Portable shortcut storage. Command means Ctrl on Linux/Windows and ⌘ on macOS.
#[cfg(feature = "egui")]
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
// Keep accepting aliases already allowed in saved bindings, without egui at runtime.
fn portable_key(name: &str) -> Option<&str> {
    match name.as_bytes() {
        [letter @ (b'A'..=b'Z' | b'a'..=b'z')] | [b'K', b'e', b'y', letter @ b'A'..=b'Z'] => {
            let index = (letter.to_ascii_uppercase() - b'A') as usize;
            Some(&"ABCDEFGHIJKLMNOPQRSTUVWXYZ"[index..index + 1])
        }
        [b'0'..=b'9']
        | [b'D', b'i', b'g', b'i', b't', b'0'..=b'9']
        | [b'N', b'u', b'm', b'p', b'a', b'd', b'0'..=b'9'] => Some(&name[name.len() - 1..]),
        _ => match name {
            "Tab" | "F5" => Some(name),
            "ArrowLeft" | "Left" | "⏴" => Some("ArrowLeft"),
            "ArrowRight" | "Right" | "⏵" => Some("ArrowRight"),
            "ArrowUp" | "Up" | "⏶" => Some("ArrowUp"),
            "ArrowDown" | "Down" | "⏷" => Some("ArrowDown"),
            _ => None,
        },
    }
}

impl Binding {
    pub fn portable_key(&self) -> Option<&str> {
        portable_key(&self.key)
    }

    #[cfg(feature = "egui")]
    pub fn key(&self) -> Option<Key> {
        Key::from_name(self.portable_key()?)
    }

    pub fn valid(&self) -> bool {
        self.portable_key().is_some()
            && (self.key == "F5" || self.command || self.alt)
            && !(self.command
                && matches!(
                    self.key.as_str(),
                    "Q" | "W" | "H" | "M" | "C" | "V" | "X" | "A" | "Z"
                ))
    }
    #[cfg(feature = "egui")]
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
    #[cfg(feature = "egui")]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_validation_keeps_saved_key_aliases() {
        for key in [
            "B",
            "b",
            "KeyB",
            "7",
            "Digit7",
            "Numpad7",
            "Left",
            "ArrowLeft",
            "⏴",
            "Tab",
        ] {
            assert!(
                Binding {
                    key: key.into(),
                    alt: true,
                    ..Binding::default()
                }
                .valid(),
                "{key}"
            );
        }
        for key in ["Escape", "F6", "keyb", "NumpadEnter"] {
            assert!(
                !Binding {
                    key: key.into(),
                    alt: true,
                    ..Binding::default()
                }
                .valid(),
                "{key}"
            );
        }
        assert!(
            Binding {
                key: "F5".into(),
                ..Binding::default()
            }
            .valid()
        );
    }
}
