use crate::yoru_frontend::i18n::tr;
use std::{cell::Cell, io::Read, path::Path, rc::Rc};
use yoru::{
    NodeId, Ui,
    raw_elements::frame::Frame,
    utils::Size,
    widgets::{CheckboxHandle, TextInputHandle},
};
use zanui::{
    backend::settings::ThemePalette,
    persistence::{json_payload, open_regular_import, seal_json, write_json_export},
};

use super::{Context, action, column, label, row};
use crate::yoru_frontend::theme;

macro_rules! colors {
    ($($field:ident => $label:literal),+ $(,)?) => {
        fn labels() -> Vec<&'static str> {
            vec![$(tr($label)),+]
        }
        const KEYS: &[&str] = &[$(stringify!($field)),+];

        fn channels(palette: ThemePalette) -> impl Iterator<Item = [u8; 4]> {
            [$(palette.$field),+].into_iter()
        }

        pub(super) fn read_palette(fields: &[Field]) -> Result<ThemePalette, String> {
            let mut values = fields.iter().zip(labels()).map(|(field, name)| {
                parse_color(&field.input.text()).ok_or_else(|| {
                    tr("invalid_palette_color").replace("{name}", name)
                })
            });
            Ok(ThemePalette { $($field: values.next().expect("all palette fields mounted")?,)+ })
        }
    };
}

colors! {
    background => "background",
    sidebar => "sidebar",
    surface => "palette_surface",
    text => "palette_text",
    muted => "palette_muted_text",
    accent => "accent",
    logo => "logo",
    border => "palette_border",
    gold => "highlights",
}

#[derive(Clone)]
pub(super) struct Field {
    input: TextInputHandle,
    swatch: NodeId,
}

pub(super) fn palette_fields(
    ui: &mut Ui,
    cx: &Context,
    scope: NodeId,
    custom: &CheckboxHandle,
    palette: ThemePalette,
) -> Vec<Field> {
    label(ui, tr("palette_intro"));
    let mut fields = Vec::new();
    let mut colors = channels(palette);
    for names in labels().chunks(3) {
        row(ui, |ui| {
            for name in names {
                let color = colors.next().expect("one color per label");
                column(ui, |ui| {
                    label(ui, name);
                    row(ui, |ui| {
                        let swatch = ui.frame(
                            Frame::new(Size::Px(34.0), Size::Px(34.0), theme::rgba(color))
                                .radius(8)
                                .border(1.0, theme::border()),
                        );
                        let input = theme::input(122.0).build(ui);
                        input.set_text(ui, &format_color(color));
                        input.set_on_change(move |ui, text| {
                            if let Some(color) = parse_color(text) {
                                set_swatch(ui, swatch, color);
                            }
                        });
                        fields.push(Field { input, swatch });
                    });
                });
            }
        });
    }
    row(ui, |ui| {
        for (caption, palette) in [
            (tr("palette_start_dark"), ThemePalette::default()),
            (tr("palette_start_light"), ThemePalette::light()),
        ] {
            let fields = fields.clone();
            action(ui, caption, 124.0, move |ui| {
                set_draft(ui, &fields, palette);
            });
        }
    });
    file_actions(ui, cx, scope, custom, &fields);
    fields
}

fn set_draft(ui: &mut Ui, fields: &[Field], palette: ThemePalette) {
    for (field, color) in fields.iter().zip(channels(palette)) {
        field.input.set_text(ui, &format_color(color));
        set_swatch(ui, field.swatch, color);
    }
}

const MAX_BYTES: u64 = 64 * 1024;

enum FileResult {
    Imported(ThemePalette),
    Exported,
    Cancelled,
}

fn file_actions(
    ui: &mut Ui,
    cx: &Context,
    scope: NodeId,
    custom: &CheckboxHandle,
    fields: &[Field],
) {
    let busy = Rc::new(Cell::new(false));
    super::with_notice(ui, |ui, notice| {
        row(ui, |ui| {
            for (caption, import) in [
                (tr("load_theme_json"), true),
                (tr("export_theme_json"), false),
            ] {
                let cx = cx.clone();
                let custom = custom.clone();
                let fields = fields.to_vec();
                let busy = busy.clone();
                action(ui, caption, 142.0, move |ui| {
                    if busy.get() {
                        return;
                    }
                    let export = match import {
                        true => None,
                        false => match read_palette(&fields).and_then(|palette| encode(&palette)) {
                            Ok(json) => Some(json),
                            Err(error) => {
                                super::set_notice(ui, notice, &error);
                                return;
                            }
                        },
                    };
                    busy.set(true);
                    let fields = fields.clone();
                    let custom = custom.clone();
                    let busy = busy.clone();
                    cx.task(
                        ui,
                        scope,
                        async move {
                            let dialog = rfd::AsyncFileDialog::new()
                                .set_title(caption)
                                .add_filter("JSON", &["json"]);
                            let file = if import {
                                dialog.pick_file().await
                            } else {
                                dialog.set_file_name("zanui-theme.json").save_file().await
                            };
                            let Some(file) = file else {
                                return Ok(FileResult::Cancelled);
                            };
                            let path = file.path().to_owned();
                            tokio::task::spawn_blocking(move || {
                                if let Some(json) = export {
                                    write_json_export(&path, &json, MAX_BYTES).map_err(
                                        |error| {
                                            tr("palette_export_failed")
                                                .replace("{error}", &error.to_string())
                                        },
                                    )?;
                                    Ok(FileResult::Exported)
                                } else {
                                    read_file(&path).map(FileResult::Imported)
                                }
                            })
                            .await
                            .map_err(|error| error.to_string())?
                        },
                        move |ui, result| {
                            busy.set(false);
                            let message = match result {
                                Ok(FileResult::Imported(palette)) => {
                                    set_draft(ui, &fields, palette);
                                    custom.set_checked(ui, true);
                                    tr("palette_loaded").into()
                                }
                                Ok(FileResult::Exported) => tr("palette_exported").into(),
                                Ok(FileResult::Cancelled) => tr("no_file_selected").into(),
                                Err(error) => error,
                            };
                            super::set_notice(ui, notice, &message);
                        },
                    );
                });
            }
            let fields = fields.to_vec();
            action(ui, tr("copy_theme_json"), 136.0, move |ui| {
                let message = match read_palette(&fields).and_then(|palette| encode(&palette)) {
                    Ok(json) if yoru::clipboard::set(&json) => tr("palette_copied").into(),
                    Ok(_) => tr("palette_copy_failed").into(),
                    Err(error) => error,
                };
                super::set_notice(ui, notice, &message);
            });
        });
    });
}

fn encode(palette: &ThemePalette) -> Result<String, String> {
    serde_json::to_string_pretty(palette)
        .map(|json| seal_json(&json))
        .map_err(|error| error.to_string())
}

fn read_file(path: &Path) -> Result<ThemePalette, String> {
    let mut bytes = Vec::new();
    open_regular_import(path)
        .map_err(|error| tr("palette_open_failed").replace("{error}", &error.to_string()))?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    decode(&bytes)
}

fn decode(bytes: &[u8]) -> Result<ThemePalette, String> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(tr("palette_too_large").into());
    }
    let value: serde_json::Value =
        serde_json::from_slice(json_payload(bytes)?).map_err(|error| error.to_string())?;
    let fields = value
        .as_object()
        .filter(|fields| !fields.is_empty())
        .ok_or(tr("palette_not_object"))?;
    if let Some(unknown) = fields.keys().find(|key| !KEYS.contains(&key.as_str())) {
        return Err(tr("palette_unknown_field").replace("{field}", unknown));
    }
    serde_json::from_value(value).map_err(|error| error.to_string())
}

fn set_swatch(ui: &mut Ui, node: NodeId, color: [u8; 4]) {
    if let Some(mut frame) = ui.frame_mut(node) {
        frame.borrow_mut_style().color = theme::rgba(color);
    }
}

fn format_color([r, g, b, a]: [u8; 4]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
}

fn parse_color(value: &str) -> Option<[u8; 4]> {
    let value = value.trim();
    if let Some(hex) = value.strip_prefix('#') {
        if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let color = u32::from_str_radix(hex, 16).ok()?;
        return Some(if hex.len() == 6 {
            (color << 8 | 255).to_be_bytes()
        } else {
            color.to_be_bytes()
        });
    }
    let channels = if let Some(body) = value.strip_prefix("rgba(") {
        body.strip_suffix(')')?
    } else {
        value
    };
    let mut parts = channels.split(',');
    let mut color = [0; 4];
    for channel in &mut color {
        let part = parts.next()?.trim();
        if !part.bytes().all(|byte| byte.is_ascii_digit()) {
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
    fn theme_json_checks_integrity_and_accepts_partial_palettes() {
        let palette = ThemePalette::light();
        let json = encode(&palette).unwrap();
        assert_eq!(decode(json.as_bytes()), Ok(palette));
        assert!(decode(json.replace("243", "244").as_bytes()).is_err());
        let partial = seal_json(r#"{"logo":[1,2,3,4]}"#);
        assert_eq!(
            decode(partial.as_bytes()),
            Ok(ThemePalette {
                logo: [1, 2, 3, 4],
                ..ThemePalette::default()
            })
        );
        assert!(decode(seal_json(r#"{"logo":[1,2,3,4],"typo":1}"#).as_bytes()).is_err());
    }

    #[test]
    fn color_drafts_accept_the_egui_formats_and_preserve_alpha() {
        let color = [10, 189, 121, 45];
        assert_eq!(parse_color(&format_color(color)), Some(color));
        assert_eq!(parse_color(" #0AbD79 "), Some([10, 189, 121, 255]));
        assert_eq!(parse_color("rgba(10, 189, 121, 45)"), Some(color));
        assert_eq!(parse_color("10, 189, 121, 45"), Some(color));
        for bad in [
            "#éAAAA",
            "#12",
            "#-FFFFF",
            "1,2,3,256",
            "1,2,3,4,5",
            "1,2,3,",
            "rgba(+1,2,3,4)",
        ] {
            assert_eq!(parse_color(bad), None, "{bad}");
        }
    }
}
