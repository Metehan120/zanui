use std::cell::Cell;

use yoru::{
    utils::Color,
    widgets::{
        ButtonStyle, Checkbox, CheckboxStyle, Dropdown, DropdownStyle, Text, TextInput,
        TextInputStyle,
    },
};
use zanui::backend::settings::{Settings, ThemeMode, ThemePalette};

thread_local! {
    static PALETTE: Cell<ThemePalette> = Cell::new(ThemePalette::default());
}

pub(super) fn builtin(mode: ThemeMode, system_light: bool) -> ThemePalette {
    match mode {
        ThemeMode::Light => ThemePalette::light(),
        ThemeMode::System if system_light => ThemePalette::light(),
        ThemeMode::System | ThemeMode::Dark => ThemePalette::default(),
    }
}

pub(super) fn resolve(settings: &Settings, system_light: bool) -> ThemePalette {
    if settings.custom_theme {
        settings.theme_palette
    } else {
        builtin(settings.theme_mode, system_light)
    }
}

pub(super) fn apply(next: ThemePalette) -> bool {
    PALETTE.with(|palette| palette.replace(next) != next)
}

pub(super) fn rgba([r, g, b, a]: [u8; 4]) -> Color {
    Color::rgba(r, g, b, a)
}

macro_rules! colors {
    ($($name:ident => $field:ident),+ $(,)?) => {$(
        pub(super) fn $name() -> Color {
            PALETTE.with(|p| rgba(p.get().$field))
        }
    )+};
}

colors! {
    background => background,
    rail => sidebar,
    surface => surface,
    foreground => text,
    muted => muted,
    accent => accent,
    logo => logo,
    border => border,
    gold => gold,
}

pub(super) fn alpha(color: Color, opacity: u8) -> Color {
    let [r, g, b, a] = color.get_color();
    let byte = |value: f32| (value * 255.0).round() as u8;
    Color::rgba(
        byte(r),
        byte(g),
        byte(b),
        (a * f32::from(opacity)).round() as u8,
    )
}

pub(super) fn on_color(color: Color) -> Color {
    let [r, g, b, _] = color.get_color();
    let linear = |value: f32| {
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    if 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b) > 0.179 {
        Color::rgb(15, 19, 24)
    } else {
        Color::rgb(255, 255, 255)
    }
}

pub(super) fn text(value: &str) -> Text {
    Text::new(value)
        .font_size(14.0)
        .color(foreground())
        .selection_color(selection())
}

pub(super) fn button() -> ButtonStyle {
    ButtonStyle {
        background: surface(),
        hover: surface().lerp(accent(), 0.07),
        text: foreground(),
        border_color: border(),
        border_width: 1.0,
        font_size: 13.0,
        ..ButtonStyle::default()
    }
}

fn selection() -> Color {
    surface().lerp(accent(), 0.21)
}

pub(super) fn input_style() -> TextInputStyle {
    TextInputStyle {
        height: 34.0,
        background: rail(),
        text: foreground(),
        placeholder: muted(),
        caret: foreground(),
        selection: selection(),
        focus: accent(),
        border_color: border(),
        border_width: 1.0,
        focus_width: 1.0,
        font_size: 14.0,
        ..TextInputStyle::default()
    }
}

pub(super) fn input(width: f32) -> TextInput {
    TextInput::new(width).style(input_style())
}

pub(super) fn checkbox(label: &str, width: f32) -> Checkbox {
    Checkbox::new(label, width).style(CheckboxStyle {
        empty: surface(),
        edge: border(),
        checked: surface().lerp(accent(), 0.17),
        checked_edge: accent(),
        mark: foreground(),
        text: foreground(),
        box_size: 18.0,
        edge_width: 1.0,
        font_size: 14.0,
        ..CheckboxStyle::default()
    })
}

pub(super) fn dropdown<T: Into<String>>(
    options: impl IntoIterator<Item = T>,
    width: f32,
) -> Dropdown {
    Dropdown::new(options, width).style(DropdownStyle {
        background: surface(),
        hover: surface().lerp(accent(), 0.07),
        list: alpha(surface(), 242),
        selected: surface().lerp(accent(), 0.17),
        selected_text: foreground(),
        text: foreground(),
        placeholder: muted(),
        border_color: border(),
        font_size: 13.0,
        height: 34.0,
        ..DropdownStyle::default()
    })
}

#[cfg(target_os = "linux")]
pub(super) mod portal {
    use ashpd::desktop::settings::{ColorScheme, Settings};
    use futures_util::StreamExt;
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };

    pub(in crate::yoru_frontend) struct Monitor(tokio::task::JoinHandle<()>);

    impl Monitor {
        pub(in crate::yoru_frontend) fn start(
            runtime: &tokio::runtime::Runtime,
            light: Arc<AtomicBool>,
            waker: yoru::Waker,
        ) -> Self {
            Self(runtime.spawn(async move {
                let publish = |scheme| {
                    let next = scheme == ColorScheme::PreferLight;
                    if light.swap(next, Ordering::Relaxed) != next {
                        waker.request_redraw();
                    }
                };
                loop {
                    let connect = async {
                        let settings = Settings::new().await?;
                        let changes = settings.receive_color_scheme_changed().await?;
                        let initial = settings.color_scheme().await?;
                        Ok::<_, ashpd::Error>((settings, changes, initial))
                    };
                    if let Ok(Ok((_settings, mut changes, initial))) =
                        tokio::time::timeout(Duration::from_secs(10), connect).await
                    {
                        publish(initial);
                        while let Some(scheme) = changes.next().await {
                            publish(scheme);
                        }
                    }
                    publish(ColorScheme::NoPreference);
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
            }))
        }
    }

    impl Drop for Monitor {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_modes_follow_system_only_when_requested() {
        assert_eq!(builtin(ThemeMode::System, false), ThemePalette::default());
        assert_eq!(builtin(ThemeMode::System, true), ThemePalette::light());
        assert_eq!(builtin(ThemeMode::Light, false), ThemePalette::light());
        assert_eq!(builtin(ThemeMode::Dark, true), ThemePalette::default());
    }

    #[test]
    fn saved_palette_overrides_system_and_keeps_independent_logo_and_alpha() {
        let palette = ThemePalette {
            accent: [30, 40, 50, 80],
            logo: [183, 200, 210, 250],
            ..ThemePalette::light()
        };
        let settings = Settings {
            custom_theme: true,
            theme_palette: palette,
            ..Settings::default()
        };
        assert!(apply(resolve(&settings, false)));
        assert!(!apply(resolve(&settings, true)));
        assert_eq!(accent().get_color(), rgba(palette.accent).get_color());
        assert_eq!(logo().get_color(), rgba(palette.logo).get_color());
        assert_eq!(
            input_style().text.get_color(),
            rgba(palette.text).get_color()
        );
    }
}
