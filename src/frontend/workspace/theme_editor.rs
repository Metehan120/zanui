use crate::frontend::i18n::tr;
use crate::frontend::widgets::ComboBoxRipple;
use eframe::egui;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TextFormat {
    Hex,
    Rgba,
}

impl TextFormat {
    fn label(self) -> &'static str {
        match self {
            Self::Hex => "Hex",
            Self::Rgba => "RGBA",
        }
    }

    fn format(self, [r, g, b, a]: [u8; 4]) -> String {
        match self {
            Self::Hex => format!("#{r:02X}{g:02X}{b:02X}{a:02X}"),
            Self::Rgba => format!("rgba({r}, {g}, {b}, {a})"),
        }
    }
}

#[derive(Clone)]
struct EditorState {
    format: TextFormat,
    draft: String,
    color: [u8; 4],
    invalid_reported: bool,
}

impl EditorState {
    fn new(color: [u8; 4]) -> Self {
        Self {
            format: TextFormat::Hex,
            draft: TextFormat::Hex.format(color),
            color,
            invalid_reported: false,
        }
    }

    fn sync(&mut self, color: [u8; 4]) {
        if self.color != color {
            self.color = color;
            self.draft = self.format.format(color);
        }
    }

    fn invalid_transition(&mut self) -> bool {
        let invalid = parse_color(&self.draft).is_none();
        let newly_invalid = invalid && !self.invalid_reported;
        self.invalid_reported = invalid;
        newly_invalid
    }

    fn commit(&mut self, color: &mut [u8; 4]) {
        if let Some(parsed) = parse_color(&self.draft) {
            *color = parsed;
            self.color = parsed;
        }
    }
}

/// Returns whether the color changed and whether the draft just became invalid.
/// Labels must be unique within the caller's UI ID scope.
pub(super) fn color_editor(ui: &mut egui::Ui, label: &str, color: &mut [u8; 4]) -> (bool, bool) {
    let id = ui.make_persistent_id(label);
    let mut state = ui
        .data(|data| data.get_temp::<EditorState>(id))
        .unwrap_or_else(|| EditorState::new(*color));
    state.sync(*color);
    let before = *color;

    ui.push_id(id, |ui| {
        ui.vertical(|ui| {
            ui.add(egui::Label::new(label).wrap_mode(egui::TextWrapMode::Extend));
            // Size against the whole row, not the space left after the picker:
            // horizontal_wrapped can then move the text box to its own line.
            let text_width = ui.available_width().clamp(1.0, 260.0);
            ui.horizontal_wrapped(|ui| {
                let swatch = ui.color_edit_button_srgba_unmultiplied(color);
                ui.painter().rect_stroke(
                    swatch.rect,
                    ui.visuals().widgets.inactive.corner_radius,
                    egui::Stroke::new(1.0, ui.visuals().text_color().gamma_multiply(0.6)),
                    egui::StrokeKind::Inside,
                );
                if swatch.changed() {
                    state.sync(*color);
                }

                let previous_format = state.format;
                egui::ComboBox::from_id_salt("format")
                    .selected_text(state.format.label())
                    .width(75.0)
                    .show_ui_with_ripple(ui, |ui| {
                        ui.selectable_value(&mut state.format, TextFormat::Hex, "Hex");
                        ui.selectable_value(&mut state.format, TextFormat::Rgba, "RGBA");
                    });
                if state.format != previous_format {
                    // A format selection also ends the previous editing session.
                    // Invalid drafts stay visible so they can still be corrected.
                    if let Some(parsed) = parse_color(&state.draft) {
                        *color = parsed;
                        state.color = parsed;
                        state.draft = state.format.format(parsed);
                    }
                }

                let response = ui
                    .add(
                        egui::TextEdit::singleline(&mut state.draft)
                            .id(id.with("draft"))
                            .desired_width(text_width)
                            .hint_text(match state.format {
                                TextFormat::Hex => "#RRGGBBAA",
                                TextFormat::Rgba => "rgba(r, g, b, a)",
                            }),
                    )
                    .on_hover_text(tr!(hex_rrggbb_or_rrggbbaa_rgba_integer_channels));
                let enter = ui.input(|input| input.key_pressed(egui::Key::Enter));
                if response.lost_focus() || (response.has_focus() && enter) {
                    state.commit(color);
                }
            });

            if parse_color(&state.draft).is_none() {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    tr!(use_rrggbb_rrggbbaa_rgba_r_g_b),
                );
            }
        });
    });

    let newly_invalid = state.invalid_transition();
    ui.data_mut(|data| data.insert_temp(id, state));
    (*color != before, newly_invalid)
}

fn parse_color(text: &str) -> Option<[u8; 4]> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('#') {
        return parse_hex(hex);
    }
    let channels = if let Some(body) = text.strip_prefix("rgba(") {
        body.strip_suffix(')')?
    } else {
        text
    };
    parse_rgba(channels)
}

fn parse_hex(hex: &str) -> Option<[u8; 4]> {
    if !matches!(hex.len(), 6 | 8) {
        return None;
    }
    let mut color = [0, 0, 0, 255];
    for (channel, pair) in color.iter_mut().zip(hex.as_bytes().chunks_exact(2)) {
        *channel = hex_digit(pair[0])? * 16 + hex_digit(pair[1])?;
    }
    Some(color)
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn parse_rgba(channels: &str) -> Option<[u8; 4]> {
    let mut parts = channels.split(',');
    let mut color = [0; 4];
    for channel in &mut color {
        let part = parts.next()?.trim();
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        *channel = part.parse().ok()?;
    }
    parts.next().is_none().then_some(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_hex_with_optional_alpha() {
        for (text, expected) in [
            ("#000000", [0, 0, 0, 255]),
            ("#FFFFFF", [255; 4]),
            (" #aB12ef80 \n", [171, 18, 239, 128]),
            ("#12345600", [18, 52, 86, 0]),
            ("#123456FF", [18, 52, 86, 255]),
        ] {
            assert_eq!(parse_color(text), Some(expected), "{text:?}");
        }
    }

    #[test]
    fn accepts_rgba_with_byte_alpha_and_whitespace() {
        for (text, expected) in [
            ("rgba(0, 255, 128, 0)", [0, 255, 128, 0]),
            (" rgba( 255 , 0 , 1 , 255 ) ", [255, 0, 1, 255]),
            ("1, 2, 3, 1", [1, 2, 3, 1]),
            ("0,0,0,128", [0, 0, 0, 128]),
        ] {
            assert_eq!(parse_color(text), Some(expected), "{text:?}");
        }
    }

    #[test]
    fn rejects_invalid_incomplete_and_out_of_range_input() {
        for text in [
            "",
            "#",
            "#123",
            "#12345",
            "#1234567",
            "#123456789",
            "#GG0000",
            "#é0000",
            "123456",
            "rgb(1,2,3)",
            "rgba(1,2,3)",
            "rgba(1,2,3,4",
            "rgba(1,2,3,4))",
            "rgba(1,2,3,4)junk",
            "1,2,3",
            "1,2,3,4,5",
            "1,2,3,4,",
            "1,,3,4",
            "256,0,0,0",
            "0,256,0,0",
            "0,0,256,0",
            "0,0,0,256",
            "-1,0,0,0",
            "+1,0,0,0",
            "0,0,0,0.5",
            "0,0,0,1.0",
            "0,0,0,9999999999999999999999999",
            "１,2,3,4",
        ] {
            assert_eq!(parse_color(text), None, "{text:?}");
        }
    }

    #[test]
    fn both_formats_round_trip_alpha_boundaries() {
        for alpha in [0, 1, 127, 128, 254, 255] {
            let color = [12, 34, 255, alpha];
            for format in [TextFormat::Hex, TextFormat::Rgba] {
                assert_eq!(parse_color(&format.format(color)), Some(color));
            }
        }
    }

    #[test]
    fn drafts_survive_frames_but_follow_external_changes() {
        let mut state = EditorState::new([1, 2, 3, 4]);
        state.draft = "#12".into();
        state.sync([1, 2, 3, 4]);
        assert_eq!(state.draft, "#12");
        state.sync([5, 6, 7, 8]);
        assert_eq!(state.draft, "#05060708");
        state.format = TextFormat::Rgba;
        state.sync([0, 0, 0, 0]);
        assert_eq!(state.draft, "rgba(0, 0, 0, 0)");
    }

    #[test]
    fn editor_reports_invalid_draft_only_on_transition_across_frames() {
        let ctx = egui::Context::default();
        let mut color = [1, 2, 3, 255];
        let mut reports = Vec::new();
        for draft in ["#1", "#12", "#123456", "#bad"] {
            crate::frontend::tests::run_pass(&ctx, egui::RawInput::default(), |ctx| {
                ctx.root_ui(|ui| {
                    let id = ui.make_persistent_id("Accent");
                    let mut state = ui
                        .data(|data| data.get_temp::<EditorState>(id))
                        .unwrap_or_else(|| EditorState::new(color));
                    state.draft = draft.into();
                    ui.data_mut(|data| data.insert_temp(id, state));
                    reports.push(color_editor(ui, "Accent", &mut color).1);
                });
            });
        }
        assert_eq!(reports, [true, false, false, true]);
        assert_eq!(color, [1, 2, 3, 255]);
    }

    #[test]
    fn invalid_draft_notifies_once_until_corrected() {
        let mut state = EditorState::new([1, 2, 3, 4]);
        assert!(!state.invalid_transition());
        state.draft = "#1".into();
        assert!(state.invalid_transition());
        state.draft = "#12".into();
        assert!(!state.invalid_transition());
        state.draft = "#123456".into();
        assert!(!state.invalid_transition());
        state.draft = "invalid".into();
        assert!(state.invalid_transition());
    }

    #[test]
    fn commit_preserves_invalid_drafts_and_only_applies_valid_colors() {
        let mut color = [1, 2, 3, 4];
        let mut state = EditorState::new(color);
        state.draft = "rgba(1,".into();
        state.commit(&mut color);
        assert_eq!(color, [1, 2, 3, 4]);
        assert_eq!(state.draft, "rgba(1,");
        state.draft = "rgba(9, 8, 7, 0)".into();
        state.commit(&mut color);
        assert_eq!(color, [9, 8, 7, 0]);
        state.sync(color);
        assert_eq!(state.draft, "rgba(9, 8, 7, 0)");
    }
}
