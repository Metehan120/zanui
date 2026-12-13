use super::{
    Context, FIELD_WIDTH, action, column,
    palette::{palette_fields, read_palette},
    row, screen,
};
use crate::yoru_frontend::{action_button, catalog::styled_text_block, theme};
use std::{fmt::Display, time::Duration};
use yoru::{
    Ui,
    layout::StackLayout,
    raw_elements::frame::Frame,
    utils::Size,
    widgets::{DropdownHandle, ScrollAreaHandle, Text},
};
use zanui::backend::{
    cache::{ANIME_PAGE_CACHE, ClearScope, storage::APP_STORAGE},
    rate_limit::{MAX_REQUEST_INTERVAL, MIN_REQUEST_INTERVAL, set_request_interval},
    settings::{
        ContinueWatchingSort, DefaultAddMode, MotionPreference, PeriodicAction, Settings,
        SettingsStore, ThemeMode, TitleLanguage,
    },
};

pub(super) fn mount(ui: &mut Ui, cx: &Context, area: ScrollAreaHandle) {
    let initial = cx.settings.borrow().clone();
    screen(ui, area, "Settings", |ui| {
        summary(
            ui,
            "Customize ZanUI. Preferences are stored locally when you save.",
        );
        let (theme_choice, motion) = preference_panel(ui, "Appearance", "Interface", |ui| {
            summary(ui, "Choose a theme and how much animation to use.");
            let theme_choice = choices(
                ui,
                "Theme",
                ThemeMode::ALL,
                initial.theme_mode,
                ThemeMode::label,
            );
            let motion = choices(
                ui,
                "Motion",
                MotionPreference::ALL,
                initial.motion,
                MotionPreference::label,
            );
            summary(
                ui,
                "Reduced motion skips page and artwork fades and makes poster highlights instant.",
            );
            (theme_choice, motion)
        });
        let (custom, palette) = preference_panel(ui, "Appearance", "Custom colors", |ui| {
            let custom = theme::checkbox("Use custom colors", FIELD_WIDTH)
                .checked(initial.custom_theme)
                .build(ui);
            let palette = palette_fields(ui, cx, area.root, &custom, initial.theme_palette);
            (custom, palette)
        });
        let (title, sort, add_mode, adult) = preference_panel(
            ui,
            "Content",
            "Content preferences",
            |ui| {
                summary(
                    ui,
                    "Choose how titles appear, how your queue is ordered, and how titles are added.",
                );
                let title = choices(
                    ui,
                    "Anime title language",
                    TitleLanguage::ALL,
                    initial.title_language,
                    TitleLanguage::label,
                );
                let sort = choices(
                    ui,
                    "Continue watching order",
                    ContinueWatchingSort::ALL,
                    initial.continue_watching_sort,
                    ContinueWatchingSort::label,
                );
                let add_mode = choices(
                    ui,
                    "Default add to library",
                    DefaultAddMode::ALL,
                    initial.default_add_mode,
                    DefaultAddMode::label,
                );
                let adult = theme::checkbox("Allow adult titles", FIELD_WIDTH)
                    .checked(initial.enable_hentai)
                    .build(ui);
                (title, sort, add_mode, adult)
            },
        );
        let request = preference_panel(ui, "Storage & network", "Network pacing", |ui| {
            summary(ui, "Control how often ZanUI sends requests to AniList.");
            field_heading(ui, "AniList request spacing (milliseconds)");
            let request = theme::input(FIELD_WIDTH).build(ui);
            request.set_text(ui, &initial.request_interval_ms.to_string());
            request
        });
        preference_panel(ui, "Storage & network", "Cache storage", |ui| {
            cache_controls(ui, cx, area)
        });
        let (sync, periodic) = preference_panel(ui, "AniList", "Automatic sync (egui)", |ui| {
            summary(
                ui,
                "These settings apply in egui. In Yoru, use Sync or Pull from Account.",
            );
            let sync = theme::checkbox("Sync after edits", FIELD_WIDTH)
                .checked(initial.sync_after_edits)
                .build(ui);
            let periodic = choices(
                ui,
                "Periodic action",
                PeriodicAction::ALL,
                initial.periodic_action,
                PeriodicAction::label,
            );
            (sync, periodic)
        });
        let (save, notice) = preference_panel(ui, "Preferences", "Save settings", |ui| {
            let save = action_button("Save settings", 124.0).build(ui);
            let notice = theme::text("Changes apply when saved.")
                .color(theme::muted())
                .build(ui);
            (save, notice)
        });
        let settings = cx.settings.clone();
        let mut baseline = initial;
        save.set_on_click(ui, move |ui| {
            let min = MIN_REQUEST_INTERVAL.as_millis() as u64;
            let max = MAX_REQUEST_INTERVAL.as_millis() as u64;
            let Some(interval) = request
                .text()
                .trim()
                .parse::<u64>()
                .ok()
                .filter(|n| (min..=max).contains(n))
            else {
                Text::set_text(
                    ui,
                    notice,
                    &format!("Request spacing must be between {min} and {max} ms."),
                );
                return;
            };
            let theme_palette = match read_palette(&palette) {
                Ok(palette) => palette,
                Err(error) => {
                    Text::set_text(ui, notice, &error);
                    return;
                }
            };
            let next = Settings {
                title_language: selected(&title, TitleLanguage::ALL, baseline.title_language),
                continue_watching_sort: selected(
                    &sort,
                    ContinueWatchingSort::ALL,
                    baseline.continue_watching_sort,
                ),
                enable_hentai: adult.is_checked(),
                default_add_mode: selected(
                    &add_mode,
                    DefaultAddMode::ALL,
                    baseline.default_add_mode,
                ),
                request_interval_ms: interval,
                theme_mode: selected(&theme_choice, ThemeMode::ALL, baseline.theme_mode),
                custom_theme: custom.is_checked(),
                theme_palette,
                motion: selected(&motion, MotionPreference::ALL, baseline.motion),
                sync_after_edits: sync.is_checked(),
                periodic_action: selected(&periodic, PeriodicAction::ALL, baseline.periodic_action),
                ..baseline.clone()
            };
            match save_changes(&baseline, &next) {
                Ok(changed) => {
                    if changed {
                        apply_changes(&mut settings.borrow_mut(), &baseline, &next);
                        if baseline.request_interval_ms != next.request_interval_ms {
                            set_request_interval(Duration::from_millis(interval));
                        }
                        baseline = next;
                    }
                    Text::set_text(
                        ui,
                        notice,
                        if changed {
                            "Settings saved."
                        } else {
                            "No settings changed."
                        },
                    );
                }
                Err(error) => Text::set_text(ui, notice, &error),
            }
        });
        preference_panel(ui, "Advanced", "", |ui| {
            super::backups::mount(ui, cx, area.root)
        });
    });
}

pub(super) fn preference_panel<T>(
    ui: &mut Ui,
    eyebrow: &str,
    title: &str,
    body: impl FnOnce(&mut Ui) -> T,
) -> T {
    let panel = ui.frame(
        Frame::new(Size::Fill, Size::Auto, theme::surface())
            .border(1.0, theme::border())
            .radius(10),
    );
    let mut result = None;
    ui.child_of(panel, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto)
                .padding(14.0)
                .gap(10.0),
            |ui| {
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(3.0),
                    |ui| {
                        theme::text(&eyebrow.to_uppercase())
                            .font_size(11.0)
                            .bold()
                            .color(theme::accent())
                            .build(ui);
                        if !title.is_empty() {
                            styled_text_block(ui, title, 18.0, |text| text.bold());
                        }
                    },
                );
                result = Some(body(ui));
            },
        );
    });
    result.expect("panel body mounted")
}

pub(super) fn summary(ui: &mut Ui, text: &str) {
    styled_text_block(ui, text, 13.0, |text| text.color(theme::muted()));
}

fn field_heading(ui: &mut Ui, text: &str) {
    theme::text(text).bold().build(ui);
}

fn cache_controls(ui: &mut Ui, cx: &Context, area: ScrollAreaHandle) {
    use std::{cell::Cell, rc::Rc};
    summary(
        ui,
        "Clear cached data without deleting either library or manga bookmarks.",
    );
    let notice = theme::text("Inspect cached payload or choose what to clear.").build(ui);
    let selected = Rc::new(Cell::new(None::<(ClearScope, &str)>));
    let busy = Rc::new(Cell::new(false));
    row(ui, |ui| {
        let cx = cx.clone();
        let busy = busy.clone();
        let selected = selected.clone();
        action(ui, "Inspect cache", 116.0, move |ui| {
            if busy.replace(true) {
                return;
            }
            selected.set(None);
            Text::set_text(ui, notice, "Checking cache usage…");
            let busy = busy.clone();
            cx.task(
                ui,
                area.root,
                async {
                    tokio::task::spawn_blocking(|| {
                        APP_STORAGE.size_bytes().map_err(|error| error.to_string())
                    })
                    .await
                    .map_err(|error| error.to_string())?
                },
                move |ui, result| {
                    busy.set(false);
                    let message = match result {
                        Ok(bytes) => format!(
                            "{:.1} MiB of cached payload. The database file may be larger.",
                            bytes as f64 / (1024.0 * 1024.0)
                        ),
                        Err(error) => error,
                    };
                    Text::set_text(ui, notice, &message);
                },
            );
        });
    });
    row(ui, |ui| {
        for (caption, scope, description) in [
            ("Clear images…", ClearScope::Images, "cached images"),
            ("Clear metadata…", ClearScope::Metadata, "cached metadata"),
            ("Clear both…", ClearScope::All, "images and metadata"),
        ] {
            let selected = selected.clone();
            let busy = busy.clone();
            action(ui, caption, 130.0, move |ui| {
                if !busy.get() {
                    selected.set(Some((scope, description)));
                    Text::set_text(
                        ui,
                        notice,
                        &format!("Clear {description}? Choose Confirm clear or Cancel."),
                    );
                }
            });
        }
    });
    row(ui, |ui| {
        let cx = cx.clone();
        let choice = selected.clone();
        let clearing = busy.clone();
        action(ui, "Confirm clear", 116.0, move |ui| {
            if clearing.get() {
                return;
            }
            let Some((scope, description)) = choice.take() else {
                return;
            };
            clearing.set(true);
            Text::set_text(ui, notice, &format!("Clearing {description}…"));
            let clearing = clearing.clone();
            cx.task(
                ui,
                area.root,
                async move {
                    tokio::task::spawn_blocking(move || {
                        ANIME_PAGE_CACHE
                            .clear_scope(scope)
                            .map_err(|error| error.to_string())
                    })
                    .await
                    .map_err(|error| error.to_string())?
                },
                move |ui, result| {
                    clearing.set(false);
                    let message =
                        result.map_or_else(|error| error, |()| format!("Cleared {description}."));
                    Text::set_text(ui, notice, &message);
                },
            );
        });
        action(ui, "Cancel", 74.0, move |ui| {
            if selected.take().is_some() {
                Text::set_text(ui, notice, "Cache unchanged.");
            }
        });
    });
}

fn choices<T: Copy + PartialEq, D: Display>(
    ui: &mut Ui,
    caption: &str,
    values: impl IntoIterator<Item = T>,
    value: T,
    name: impl Fn(T) -> D,
) -> DropdownHandle {
    let values: Vec<_> = values.into_iter().collect();
    let index = values.iter().position(|&v| v == value).unwrap_or(0);
    let mut dropdown = None;
    column(ui, |ui| {
        field_heading(ui, caption);
        dropdown = Some(
            theme::dropdown(values.into_iter().map(|v| name(v).to_string()), FIELD_WIDTH)
                .selected(index)
                .build(ui),
        );
    });
    dropdown.expect("dropdown mounted")
}

fn selected<T: Copy>(
    handle: &DropdownHandle,
    values: impl IntoIterator<Item = T>,
    fallback: T,
) -> T {
    handle
        .selected()
        .and_then(|i| values.into_iter().nth(i))
        .unwrap_or(fallback)
}

fn save_changes(before: &Settings, after: &Settings) -> Result<bool, String> {
    if before == after {
        return Ok(false);
    }
    // Saving only fields changed in this screen preserves presets, bookmarks,
    // custom themes and other settings not represented by its controls.
    let store = SettingsStore::open()?;
    let mut disk = store.load()?;
    apply_changes(&mut disk, before, after);
    store.save(&disk)?;
    Ok(true)
}

fn apply_changes(target: &mut Settings, before: &Settings, after: &Settings) {
    macro_rules! update {
        ($($field:ident),+ $(,)?) => { $(
            if before.$field != after.$field { target.$field = after.$field; }
        )+ };
    }
    update!(
        title_language,
        continue_watching_sort,
        enable_hentai,
        default_add_mode,
        request_interval_ms,
        theme_mode,
        custom_theme,
        theme_palette,
        motion,
        sync_after_edits,
        periodic_action
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preference_edit_preserves_fields_not_changed_in_the_form() {
        let before = Settings::default();
        let after = Settings {
            title_language: TitleLanguage::Romaji,
            ..before.clone()
        };
        let mut disk = Settings {
            title_language: TitleLanguage::English,
            theme_mode: ThemeMode::Dark,
            favorite_studios: [42].into(),
            ..before.clone()
        };
        apply_changes(&mut disk, &before, &after);
        assert_eq!(disk.title_language, TitleLanguage::Romaji);
        assert_eq!(disk.theme_mode, ThemeMode::Dark);
        assert!(disk.favorite_studios.contains(&42));
    }
}
