pub(super) mod catalog_controls;
pub(super) mod confirmation;
mod controls;
mod effects;
pub(super) mod favorite;
mod icons;
pub(super) mod library_add;
pub(super) mod listing_feedback;
mod metadata;
mod panels;
pub(super) mod progress_stepper;
mod scroll_fade;
mod scrollbar;

pub(in crate::frontend) use controls::{
    ComboBoxRipple, background_scroll_source, button, button_press_effect, card_target,
    clamped_heading, clamped_link, context_menu, menu_button, ripple_button,
};
pub use controls::{
    action, action_animated, clamped_text, icon_button, navigation, secondary, segmented, slider,
    tertiary,
};
pub use effects::{
    arrival_opacity, card_hover, finish_page_transition, loading_bar, loading_shimmer,
    page_opacity, paint_backdrop, vertical_fades,
};
pub use icons::{Icon, icon};
pub use panels::{
    badge, contextual_panel, divider, glass_panel, match_background, page_header, panel,
    quiet_label,
};

pub(super) use controls::{action_width, primary};
pub(super) use effects::{animate_bool, gradient, reduced_motion};
pub(super) use metadata::{fact, metadata, metadata_fields};
pub(super) use panels::{
    adaptive_cover_width, adult_badge, eyebrow, key_hint, picker_row, pill, toolbar_panel,
};
pub(super) use scroll_fade::horizontal_fades;
pub(super) use scrollbar::{proximity_style, remember_scrollbar};

#[cfg(test)]
mod tests;
