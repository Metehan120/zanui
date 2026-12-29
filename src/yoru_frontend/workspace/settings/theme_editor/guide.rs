//! How to write a theme and everything it can set, in a dialog. `THEME.md` says the same for the web.

use yoru::{
    Ui,
    layout::StackLayout,
    utils::Size,
    widgets::{Markdown, MarkdownStyle},
};

use crate::yoru_frontend::{Context, catalog::styled_text_block, i18n::tr, theme};

const WIDTH: f32 = 620.0;
const HEIGHT: f32 = 620.0;
const NAME_WIDTH: f32 = 160.0;
const NUMBER_WIDTH: f32 = 16.0;

const STEPS: [&str; 5] = [
    "theme_howto_look",
    "theme_howto_change",
    "theme_howto_check",
    "theme_howto_save",
    "theme_howto_back",
];
/// A whole theme, to copy and play with.
const EXAMPLE: &str = r##"{
  "base": "dark",
  "colors": {
    "background": "#101014",
    "accent": "#FF8DC4",
    "card": "#FFFFFF10"
  },
  "radius": { "control": 4, "card": 6 }
}"##;

struct Section {
    title: &'static str,
    hint: &'static str,
    /// Names as they are in the file, and what they are for.
    names: &'static [(&'static str, &'static str)],
}

const SECTIONS: [Section; 5] = [
    Section {
        title: "theme_guide_general",
        hint: "theme_guide_general_hint",
        names: &[
            ("base", "theme_guide_base"),
            ("border_width", "theme_guide_border"),
            ("font", "theme_guide_font"),
            ("help", "theme_guide_help"),
        ],
    },
    Section {
        title: "theme_guide_colors",
        hint: "theme_guide_colors_hint",
        names: &[
            ("background", "theme_guide_background"),
            ("sidebar", "theme_guide_sidebar"),
            ("surface", "theme_guide_surface"),
            ("text, muted", "theme_guide_text"),
            ("accent", "theme_guide_accent"),
            ("logo", "theme_guide_logo"),
            ("gold", "theme_guide_gold"),
            ("border", "theme_guide_border_color"),
        ],
    },
    Section {
        title: "theme_guide_more",
        hint: "theme_guide_more_hint",
        names: &[
            ("card", "theme_guide_card"),
            ("button, button_hover", "theme_guide_button"),
            ("input", "theme_guide_input"),
            ("selection", "theme_guide_selection"),
            ("scroll_bar", "theme_guide_scroll_bar"),
            ("danger", "theme_guide_danger"),
            ("dim", "theme_guide_dim"),
            ("shadow", "theme_guide_shadow"),
        ],
    },
    Section {
        title: "theme_guide_radius",
        hint: "theme_guide_radius_hint",
        names: &[
            ("small", "theme_guide_small"),
            ("control", "theme_guide_control"),
            ("card", "theme_guide_card_radius"),
            ("dialog", "theme_guide_dialog"),
            ("window", "theme_guide_window"),
        ],
    },
    Section {
        title: "theme_guide_glass",
        hint: "theme_guide_glass_hint",
        names: &[
            ("dialogs", "theme_guide_glass_dialogs"),
            ("menus", "theme_guide_glass_menus"),
            ("notifications", "theme_guide_glass_notifications"),
            ("sidebar", "theme_guide_glass_sidebar"),
            ("opacity", "theme_guide_glass_opacity"),
        ],
    },
];

pub(super) fn open(ui: &mut Ui, cx: &Context) {
    let dialog = cx
        .modals
        .show_wide(ui, tr("theme_file_guide"), WIDTH, HEIGHT);
    dialog.body.add(ui, |ui| {
        ui.stack(column(22.0), |ui| {
            ui.stack(column(8.0), tutorial);
            for part in &SECTIONS {
                ui.stack(column(8.0), |ui| section(ui, part));
            }
        });
    });
}

fn column(gap: f32) -> StackLayout {
    StackLayout::vertical(Size::Fill, Size::Auto).gap(gap)
}

fn tutorial(ui: &mut Ui) {
    for (number, step) in (1..).zip(STEPS) {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto).gap(8.0),
            |ui| {
                theme::text(&format!("{number}."))
                    .font_size(13.0)
                    .color(theme::accent())
                    .width(Size::Px(NUMBER_WIDTH))
                    .selectable(false)
                    .build(ui);
                styled_text_block(ui, tr(step), 13.0, |text| text);
            },
        );
    }
    styled_text_block(ui, tr("theme_howto_example"), 12.0, |text| {
        text.color(theme::muted())
    });
    Markdown::new(&format!("```json\n{EXAMPLE}\n```"))
        .width(Size::Fill)
        .style(MarkdownStyle {
            code_text: theme::foreground(),
            // The dialog itself has the color of the surface.
            code_background: theme::surface().lerp(theme::foreground(), 0.06),
            ..MarkdownStyle::default()
        })
        .build(ui);
}

fn section(ui: &mut Ui, section: &Section) {
    ui.stack(column(3.0), |ui| {
        styled_text_block(ui, tr(section.title), 15.0, |text| text.bold());
        styled_text_block(ui, tr(section.hint), 12.0, |text| {
            text.color(theme::muted())
        });
    });
    for (name, about) in section.names {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto).gap(12.0),
            |ui| {
                // Can be selected, to copy it into the editor.
                theme::text(name)
                    .font_size(13.0)
                    .color(theme::accent())
                    .width(Size::Px(NAME_WIDTH))
                    .build(ui);
                styled_text_block(ui, tr(about), 13.0, |text| text);
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::yoru_frontend::theme_file;
    use std::collections::BTreeSet;

    #[test]
    fn the_example_works() {
        assert_eq!(theme_file::check(EXAMPLE), Ok(()));
    }

    #[test]
    fn the_guide_names_everything_a_theme_can_set() {
        let theme: serde_json::Value =
            serde_json::from_str(&theme_file::fresh(&Default::default())).unwrap();
        let mut set = BTreeSet::new();
        for (name, value) in theme.as_object().unwrap() {
            match value.as_object() {
                Some(inner) => set.extend(inner.keys().map(|key| (name.as_str(), key.as_str()))),
                None => _ = set.insert(("", name.as_str())),
            }
        }
        let places = ["", "colors", "colors", "radius", "glass"];
        let told: BTreeSet<_> = SECTIONS
            .iter()
            .zip(places)
            .flat_map(|(section, place)| {
                let names = section
                    .names
                    .iter()
                    .flat_map(|(names, _)| names.split(", "));
                names.map(move |name| (place, name))
            })
            .collect();
        assert_eq!(told, set);
    }
}
