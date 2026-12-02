//! Shared progress step buttons. Callers own layout, labels, and mutations.

use eframe::egui;

use super::{Icon, action, ripple_button};

#[derive(Clone, Copy)]
pub(in crate::frontend) enum Step {
    Decrement,
    Increment,
}

pub(in crate::frontend) enum StepButton<'a> {
    Inline(egui::Button<'a>),
    Action(&'a str),
}

impl Step {
    /// `total` is the known upper bound, or `None` for unknown progress totals.
    /// The action variant expects a dedicated child UI for its disabled styling.
    pub(in crate::frontend) fn show(
        self,
        ui: &mut egui::Ui,
        progress: u32,
        total: Option<u32>,
        button: StepButton<'_>,
    ) -> egui::Response {
        let enabled = match self {
            Self::Decrement => progress > 0,
            Self::Increment => progress < total.unwrap_or(u32::MAX),
        };
        match button {
            StepButton::Inline(button) => ui.add_enabled(enabled, ripple_button(button)),
            StepButton::Action(label) => {
                if !enabled {
                    ui.disable();
                }
                let icon = match self {
                    Self::Decrement => Icon::Minus,
                    Self::Increment => Icon::Plus,
                };
                action(ui, icon, label, false)
            }
        }
    }
}
