use std::cell::{Cell, RefCell};

use super::theme_file::{Colors, Glass, Ink, ThemeFile};
use yoru::{
    utils::{Backdrop, Color, Icon},
    widgets::{
        ButtonStyle, Checkbox, CheckboxStyle, Dropdown, DropdownStyle, PasswordInput, Text,
        TextInput, TextInputStyle, Tooltip, TooltipStyle,
    },
};
use zanui::backend::settings::{Accent, CornerStyle, Settings, ThemeMode, ThemePalette};

thread_local! {
    static PALETTE: Cell<ThemePalette> = Cell::new(ThemePalette::default());
    static GLASS_CONTROLS: Cell<bool> = const { Cell::new(false) };
    /// For the sidebar, and for everything else that floats.
    static FLOATING_GLASS: Cell<(bool, bool)> = const { Cell::new((false, false)) };
    /// Replaces the accent on the current page, but not on the sidebar and the top bar.
    static PAGE_ACCENT: Cell<Option<[u8; 4]>> = const { Cell::new(None) };
    /// Whether the desktop is light. Known shortly after the start, and can change.
    static SYSTEM_LIGHT: Cell<bool> = const { Cell::new(false) };
    static CORNERS: Cell<CornerStyle> = const { Cell::new(CornerStyle::Soft) };
    /// Goes before everything else while it is there.
    static FILE: RefCell<Option<ThemeFile>> = const { RefCell::new(None) };
}

/// True if that changed the file. The palette follows with the next `apply`.
pub(super) fn set_file(file: Option<ThemeFile>) -> bool {
    FILE.with_borrow_mut(|current| {
        let changed = *current != file;
        *current = file;
        changed
    })
}

/// Runs `f` as if there was no theme file.
pub(super) fn without_file<T>(f: impl FnOnce() -> T) -> T {
    let (file, palette) = (FILE.take(), PALETTE.get());
    let result = f();
    FILE.set(file);
    PALETTE.set(palette);
    result
}

fn from_file<T>(value: impl FnOnce(&ThemeFile) -> Option<T>) -> Option<T> {
    FILE.with_borrow(|file| file.as_ref().and_then(value))
}

fn file_color(color: impl FnOnce(&Colors) -> Option<Ink>) -> Option<Color> {
    from_file(|file| color(&file.colors)).map(|ink| rgba(ink.0))
}

/// The font family of the theme file, if it has one. Empty for the system's.
pub(super) fn font() -> Option<String> {
    from_file(|file| file.font.clone())
}

pub(super) fn border_width() -> f32 {
    from_file(|file| file.border_width).unwrap_or(1.0)
}

pub(super) fn set_system_light(light: bool) {
    SYSTEM_LIGHT.set(light);
}

pub(super) fn system_light() -> bool {
    SYSTEM_LIGHT.get()
}

pub(super) fn builtin(mode: ThemeMode, system_light: bool) -> ThemePalette {
    match mode {
        ThemeMode::Light => ThemePalette::light(),
        ThemeMode::System if system_light => ThemePalette::light(),
        ThemeMode::System | ThemeMode::Dark => ThemePalette::default(),
    }
}

pub(super) fn resolve(settings: &Settings, system_light: bool) -> ThemePalette {
    let palette = resolve_settings(settings, system_light);
    from_file(|file| Some(file.palette(palette))).unwrap_or(palette)
}

fn resolve_settings(settings: &Settings, system_light: bool) -> ThemePalette {
    if settings.custom_theme {
        return settings.theme_palette;
    }
    let mut palette = builtin(settings.theme_mode, system_light);
    if let Some(color) = accent_color(settings.look.accent, settings.look.custom_accent) {
        palette.accent = readable(color, &palette);
        palette.logo = color;
    }
    palette
}

/// The color of a preset, or the one picked. `None` for the theme's own.
pub(super) fn accent_color(accent: Accent, custom: Option<[u8; 3]>) -> Option<[u8; 4]> {
    let [r, g, b] = match accent {
        Accent::Theme => return None,
        Accent::Blue => [110, 178, 255],
        Accent::Purple => [178, 150, 255],
        Accent::Pink => [255, 141, 196],
        Accent::Red => [255, 124, 124],
        Accent::Orange => [255, 164, 97],
        Accent::Yellow => [240, 208, 95],
        Accent::Green => [137, 214, 112],
        Accent::Custom => custom?,
    };
    Some([r, g, b, 255])
}

pub(super) fn accent_name(accent: Accent) -> &'static str {
    match accent {
        Accent::Theme => "accent_theme",
        Accent::Blue => "accent_blue",
        Accent::Purple => "accent_purple",
        Accent::Pink => "accent_pink",
        Accent::Red => "accent_red",
        Accent::Orange => "accent_orange",
        Accent::Yellow => "accent_yellow",
        Accent::Green => "accent_green",
        Accent::Custom => "accent_custom",
    }
}

/// The accent the current theme has without a preset.
pub(super) fn own_accent(mode: ThemeMode) -> [u8; 4] {
    let light = on_color(background()).get_color()[0] < 0.5;
    builtin(mode, light).accent
}

/// WCAG AA for text, which the accent often is.
const ACCENT_CONTRAST: f32 = 4.5;

/// The color, moved toward white or black until text in it reads on the theme's surfaces.
fn readable(color: [u8; 4], palette: &ThemePalette) -> [u8; 4] {
    let behind = [palette.background, palette.surface].map(luminance);
    let end = if behind[0] > 0.179 { 0.0 } else { 255.0 };
    let toward = |step: u8| {
        let amount = f32::from(step) / 20.0;
        let mix = |value: u8| (f32::from(value) + (end - f32::from(value)) * amount).round() as u8;
        [mix(color[0]), mix(color[1]), mix(color[2]), 255]
    };
    (0..20)
        .map(toward)
        .find(|&color| {
            let ink = luminance(color);
            behind.iter().all(|&behind| {
                (ink.max(behind) + 0.05) / (ink.min(behind) + 0.05) >= ACCENT_CONTRAST
            })
        })
        .unwrap_or_else(|| toward(20))
}

fn luminance(color: [u8; 4]) -> f32 {
    let linear = |value: u8| {
        let value = f32::from(value) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color[0]) + 0.7152 * linear(color[1]) + 0.0722 * linear(color[2])
}

/// Gives the page an accent of its own, or takes it away. True if that changed the accent.
pub(super) fn set_page_accent(color: Option<[u8; 3]>) -> bool {
    let next = color.map(|[r, g, b]| readable([r, g, b, 255], &PALETTE.get()));
    PAGE_ACCENT.replace(next) != next
}

pub(super) fn accent() -> Color {
    PAGE_ACCENT.get().map_or_else(app_accent, rgba)
}

pub(super) fn set_corners(corners: CornerStyle) {
    CORNERS.set(corners);
}

/// A corner radius in the chosen style. Circles and thin bars keep their own.
pub(super) fn radius(soft: u32) -> u32 {
    if let Some(radius) = from_file(|file| file.radius(soft)) {
        return radius;
    }
    match CORNERS.get() {
        CornerStyle::Sharp => 0,
        CornerStyle::Soft => soft,
        CornerStyle::Round => (soft * 7 / 4).min(28),
    }
}

pub(super) fn control_radius() -> u32 {
    radius(8)
}

pub(super) fn apply(next: ThemePalette) -> bool {
    PALETTE.with(|palette| palette.replace(next) != next)
}

pub(super) fn palette() -> ThemePalette {
    PALETTE.get()
}

pub(super) fn bytes(color: Color) -> [u8; 4] {
    color
        .get_color()
        .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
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
    app_accent => accent,
    logo => logo,
    gold => gold,
}

/// Yoru draws borders as crisp, fully opaque pixels, which read harsher than
/// the antialiased egui strokes. In dark themes, ease them toward the background.
pub(super) fn border() -> Color {
    if let Some(color) = file_color(|colors| colors.border) {
        return color;
    }
    let palette = PALETTE.with(|p| p.get());
    let edge = rgba(palette.border);
    let background = rgba(palette.background);
    if background.get_color()[0] < 0.5 {
        edge.lerp(background, 0.4)
    } else {
        edge
    }
}

/// One color serves every scrollbar in the window, so it has to show on the
/// reader's black page as well as on the theme's own surfaces.
pub(super) fn scroll_bar() -> Color {
    file_color(|colors| colors.scroll_bar).unwrap_or_else(|| alpha(muted(), 200))
}

/// For what deletes something.
pub(super) fn danger() -> Color {
    file_color(|colors| colors.danger).unwrap_or(Color::rgb(245, 115, 115))
}

/// Covers the page behind a dialog.
pub(super) fn dim() -> Color {
    file_color(|colors| colors.dim).unwrap_or(Color::rgba(0, 0, 0, 96))
}

/// Under what floats above the page.
pub(super) fn shadow() -> Color {
    file_color(|colors| colors.shadow).unwrap_or(Color::rgba(0, 0, 0, 48))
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

pub(super) fn icon(icon: Icon, size: f32, color: Color) -> Text {
    Text::icon(icon, size).color(color)
}

pub(super) const ACTION_HEIGHT: f32 = 38.0;

pub(super) fn set_glass_controls(glass: bool) -> bool {
    GLASS_CONTROLS.replace(glass) != glass
}

/// What floats over the page.
#[derive(Clone, Copy)]
pub(super) enum Floating {
    Dialog,
    Menu,
    Notification,
    /// While it widens over the page.
    Sidebar,
}

pub(super) fn set_floating_glass(settings: &Settings) {
    let (pages, look) = (settings.glass_home_page, &settings.look);
    FLOATING_GLASS.set((pages && look.glass_sidebar, pages && look.glass_dialogs));
}

/// What it is filled with and, if it is glass, what that does to the page behind it.
pub(super) fn floating(kind: Floating) -> (Color, Option<Backdrop>) {
    let glass = from_file(|file| Some(file.glass)).unwrap_or_default();
    let (sidebar, others) = FLOATING_GLASS.get();
    let solid = alpha(surface(), 255);
    let (blur, on, color) = match kind {
        Floating::Dialog => (glass.dialogs, others, solid),
        Floating::Menu => (glass.menus, others, solid),
        Floating::Notification => (glass.notifications, others, solid),
        Floating::Sidebar => (glass.sidebar, sidebar, rail()),
    };
    let blur = blur.unwrap_or(Glass::BLUR);
    if blur == 0 || !on {
        return (color, None);
    }
    let opacity = glass.opacity.unwrap_or(Glass::OPACITY);
    let fill = alpha(color, (opacity * 255 / 100) as u8);
    (fill, Some(Backdrop::blur(blur as f32)))
}

/// What cards on a page are filled with. Not for what floats over it, see `floating`.
pub(super) fn card_fill() -> Color {
    if let Some(color) = file_color(|colors| colors.card) {
        color
    } else if GLASS_CONTROLS.get() {
        alpha(rail(), 170)
    } else {
        surface()
    }
}

pub(super) fn control_hover() -> Color {
    surface().lerp(accent(), 0.07)
}

/// The button of the theme file, if it has a color of its own.
fn file_button() -> Option<ButtonStyle> {
    let background = file_color(|colors| colors.button)?;
    Some(ButtonStyle {
        background,
        hover: file_color(|colors| colors.button_hover)
            .unwrap_or_else(|| background.lerp(accent(), 0.07)),
        ..plain_button()
    })
}

pub(super) fn button() -> ButtonStyle {
    if GLASS_CONTROLS.get() {
        glass_button()
    } else {
        solid_button()
    }
}

fn solid_button() -> ButtonStyle {
    file_button().unwrap_or_else(plain_button)
}

fn plain_button() -> ButtonStyle {
    ButtonStyle {
        background: surface(),
        hover: file_color(|colors| colors.button_hover).unwrap_or_else(control_hover),
        text: foreground(),
        border_color: border(),
        border_width: border_width(),
        radius: control_radius(),
        font_size: 13.0,
        ..ButtonStyle::default()
    }
}

pub(super) fn glass_button() -> ButtonStyle {
    if let Some(button) = file_button() {
        return button;
    }
    ButtonStyle {
        background: alpha(rail(), 85),
        hover: file_color(|colors| colors.button_hover).unwrap_or_else(|| alpha(rail(), 110)),
        ..solid_button()
    }
}

/// A button that stands out on a card, whose color is that of a plain button.
pub(super) fn raised_button() -> ButtonStyle {
    if let Some(button) = file_button() {
        return button;
    }
    let background = surface().lerp(foreground(), 0.06);
    ButtonStyle {
        background,
        hover: background.lerp(accent(), 0.12),
        border_color: border().lerp(muted(), 0.18),
        ..solid_button()
    }
}

pub(super) fn disabled_button(style: ButtonStyle) -> ButtonStyle {
    ButtonStyle {
        text: alpha(muted(), 155),
        hover: style.background,
        border_color: alpha(style.border_color, 112),
        ..style
    }
}

pub(super) fn segment(selected: bool) -> ButtonStyle {
    let fill = surface().lerp(accent(), 0.14);
    ButtonStyle {
        background: if selected { fill } else { alpha(fill, 0) },
        hover: if selected { fill } else { alpha(fill, 0) },
        border_color: alpha(
            border().lerp(accent(), 0.23),
            if selected { 255 } else { 0 },
        ),
        text: if selected { accent() } else { muted() },
        ..solid_button()
    }
}

pub(super) fn tooltip(value: &str) -> Tooltip {
    Tooltip::new(value).style(TooltipStyle {
        background: alpha(surface(), 242),
        text: foreground(),
        border_color: border(),
        radius: control_radius(),
        ..TooltipStyle::default()
    })
}

fn selection() -> Color {
    file_color(|colors| colors.selection).unwrap_or_else(|| surface().lerp(accent(), 0.21))
}

pub(super) fn input_style() -> TextInputStyle {
    TextInputStyle {
        height: 34.0,
        background: file_color(|colors| colors.input).unwrap_or_else(rail),
        text: foreground(),
        placeholder: muted(),
        caret: foreground(),
        selection: selection(),
        focus: accent(),
        border_color: border(),
        border_width: border_width(),
        focus_width: 1.0,
        radius: control_radius(),
        font_size: 14.0,
        ..TextInputStyle::default()
    }
}

pub(super) fn input(width: f32) -> TextInput {
    TextInput::new(width).style(input_style())
}

pub(super) fn password_input(width: f32) -> PasswordInput {
    PasswordInput::new(width).style(input_style())
}

pub(super) fn checkbox(label: &str, width: f32) -> Checkbox {
    Checkbox::new(label, width).style(CheckboxStyle {
        empty: surface(),
        edge: border().lerp(muted(), 0.5),
        checked: surface().lerp(accent(), 0.17),
        checked_edge: accent(),
        mark: foreground(),
        text: foreground(),
        box_size: 18.0,
        edge_width: 1.0,
        radius: radius(CheckboxStyle::default().radius),
        font_size: 14.0,
        ..CheckboxStyle::default()
    })
}

pub(super) fn dropdown<T: Into<String>>(
    options: impl IntoIterator<Item = T>,
    width: f32,
) -> Dropdown {
    dropdown_on(options, width, button())
}

pub(super) fn dropdown_on<T: Into<String>>(
    options: impl IntoIterator<Item = T>,
    width: f32,
    control: ButtonStyle,
) -> Dropdown {
    Dropdown::new(options, width).style(DropdownStyle {
        background: control.background,
        hover: control.hover,
        list: alpha(surface(), 255),
        selected: surface().lerp(accent(), 0.17),
        selected_text: foreground(),
        text: foreground(),
        border_color: border(),
        placeholder: muted(),
        font_size: 13.0,
        height: 34.0,
        radius: control_radius(),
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
    fn every_accent_preset_reads_on_both_themes_and_leaves_custom_colors_alone() {
        for (mode, plain) in [
            (ThemeMode::Dark, ThemePalette::default()),
            (ThemeMode::Light, ThemePalette::light()),
        ] {
            for &accent in Accent::ALL {
                let mut settings = Settings {
                    theme_mode: mode,
                    ..Settings::default()
                };
                settings.look.accent = accent;
                settings.look.custom_accent = Some([40, 10, 120]);
                let palette = resolve(&settings, false);
                assert_eq!(palette == plain, accent == Accent::Theme, "{accent:?}");
                for behind in [palette.background, palette.surface] {
                    let (a, b) = (luminance(palette.accent), luminance(behind));
                    assert!((a.max(b) + 0.05) / (a.min(b) + 0.05) >= ACCENT_CONTRAST);
                }
                settings.custom_theme = true;
                assert_eq!(resolve(&settings, false), settings.theme_palette);
            }
        }
    }

    #[test]
    fn artwork_accent_stays_on_the_page() {
        apply(ThemePalette::default());
        let shell = app_accent().get_color();
        assert!(set_page_accent(Some([40, 10, 120])));
        assert!(!set_page_accent(Some([40, 10, 120])));
        assert_ne!(accent().get_color(), shell);
        assert_eq!(app_accent().get_color(), shell);
        assert!(set_page_accent(None));
        assert_eq!(accent().get_color(), shell);
    }

    #[test]
    fn scroll_bar_shows_on_theme_surfaces_and_the_black_reader() {
        let luminance = |color: Color| {
            let [r, g, b, _] = color.get_color();
            let linear = |v: f32| ((v + 0.055) / 1.055).powf(2.4);
            0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
        };
        for palette in [ThemePalette::default(), ThemePalette::light()] {
            apply(palette);
            let bar = scroll_bar();
            let opacity = bar.get_color()[3];
            for behind in [background(), surface(), Color::rgb(0, 0, 0)] {
                let (a, b) = (luminance(behind.lerp(muted(), opacity)), luminance(behind));
                let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(contrast > 2.0, "contrast {contrast}");
            }
        }
        apply(ThemePalette::default());
    }

    #[test]
    fn only_what_floats_is_glass_and_only_if_asked_for() {
        let mut settings = Settings::default();
        settings.look.glass_dialogs = true;
        settings.glass_home_page = false;
        set_floating_glass(&settings);
        assert_eq!(floating(Floating::Dialog).1, None);
        settings.glass_home_page = true;
        set_floating_glass(&settings);
        assert_eq!(
            floating(Floating::Dialog).1,
            Some(Backdrop::blur(Glass::BLUR as f32))
        );
        let file = r#"{"glass": {"menus": 0, "dialogs": 9, "opacity": 100}}"#;
        set_file(Some(serde_json::from_str(file).unwrap()));
        assert_eq!(floating(Floating::Menu).1, None);
        assert_eq!(
            floating(Floating::Dialog),
            (alpha(surface(), 255), Some(Backdrop::blur(9.0)))
        );
        assert_eq!(floating(Floating::Sidebar), (rail(), None));
        settings.look.glass_sidebar = true;
        set_floating_glass(&settings);
        assert!(floating(Floating::Sidebar).1.is_some());
        set_file(None);
        FLOATING_GLASS.set((false, false));
    }

    #[test]
    fn glass_and_disabled_controls_match_the_context_without_losing_semantic_ink() {
        set_glass_controls(false);
        assert_eq!(button().background, surface());
        set_glass_controls(true);
        assert_eq!(button().background, alpha(rail(), 85));
        assert_eq!(button().hover, alpha(rail(), 110));
        let disabled = disabled_button(button());
        assert_eq!(disabled.hover, disabled.background);
        assert_eq!(segment(false).background.get_color()[3], 0.0);
        assert_eq!(segment(true).text, accent());
        set_glass_controls(false);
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
