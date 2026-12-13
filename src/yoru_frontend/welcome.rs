use std::{cell::Cell, rc::Rc};

use yoru::{NodeId, Ui, widgets::Text};
use zanui::backend::settings::{Settings, SettingsStore, ThemeMode, TitleLanguage, UiLanguage};

use super::{Context, Route, action, catalog::styled_text_block, i18n, modal, row, theme};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Preferences {
    ui_language: UiLanguage,
    title_language: TitleLanguage,
    theme_mode: ThemeMode,
    custom_theme: bool,
    enable_hentai: bool,
    glass_home_page: bool,
}

impl Preferences {
    fn read(settings: &Settings) -> Self {
        Self {
            ui_language: settings.ui_language,
            title_language: settings.title_language,
            theme_mode: settings.theme_mode,
            custom_theme: settings.custom_theme,
            enable_hentai: settings.enable_hentai,
            glass_home_page: settings.glass_home_page,
        }
    }

    fn write_changes(self, initial: Self, settings: &mut Settings) {
        macro_rules! update {
            ($($field:ident),+ $(,)?) => { $(
                if self.$field != initial.$field {
                    settings.$field = self.$field;
                }
            )+ };
        }
        update!(ui_language, title_language, enable_hentai, glass_home_page);
        if (self.theme_mode, self.custom_theme) != (initial.theme_mode, initial.custom_theme) {
            settings.theme_mode = self.theme_mode;
            settings.custom_theme = self.custom_theme;
        }
    }
}

fn save(store: &SettingsStore, initial: Preferences, draft: Preferences) -> Result<(), String> {
    let mut settings = store.load()?;
    draft.write_changes(initial, &mut settings);
    settings.onboarding_complete = true;
    store.save(&settings)
}

#[derive(Clone, Copy)]
enum Step {
    Welcome = 1,
    Preferences,
    Account,
}

#[derive(Clone)]
struct Wizard {
    cx: Context,
    initial: Preferences,
    draft: Rc<Cell<Preferences>>,
}

/// Call at the end of setup, in place of the initial route mount. The wizard
/// mounts Home (or opens Account) after the completion write succeeds.
pub(super) fn show(ui: &mut Ui, cx: &Context) -> bool {
    let initial = {
        let settings = cx.settings.borrow();
        if settings.onboarding_complete {
            return false;
        }
        Preferences::read(&settings)
    };
    Wizard {
        cx: cx.clone(),
        initial,
        draft: Rc::new(Cell::new(initial)),
    }
    .present(ui, Step::Welcome, None);
    true
}

impl Wizard {
    fn edit(&self, edit: impl FnOnce(&mut Preferences)) {
        let mut draft = self.draft.get();
        edit(&mut draft);
        self.draft.set(draft);
    }

    fn present(&self, ui: &mut Ui, step: Step, error: Option<&str>) {
        // Preview the selected language in the wizard without changing the app's
        // locale or settings until the completion write succeeds.
        let draft = self.draft.get();
        let tr = |key| i18n::translate(draft.ui_language, key);
        let dialog = self.cx.modals.show(ui, None, tr("welcome"), 536.0);
        // Host::cancel checks this for Escape, the backdrop, and the close button.
        dialog.busy.set(true);
        let saving = Rc::new(Cell::new(false));
        let mut status = dialog.footer;
        ui.child_of(dialog.footer, |ui| {
            status = theme::text(
                &tr("step_current_of_3").replace("{current}", &(step as u8).to_string()),
            )
            .color(theme::muted())
            .selectable(false)
            .build(ui);
            row(ui, |ui| {
                let back = match step {
                    Step::Welcome => None,
                    Step::Preferences => Some(Step::Welcome),
                    Step::Account => Some(Step::Preferences),
                };
                if let Some(back) = back {
                    let wizard = self.clone();
                    let saving = saving.clone();
                    action(ui, tr("back"), 88.0, move |ui| {
                        if !saving.get() {
                            wizard.present(ui, back, None);
                        }
                    });
                }
                let next = match step {
                    Step::Welcome => Some(Step::Preferences),
                    Step::Preferences => Some(Step::Account),
                    Step::Account => None,
                };
                if let Some(next) = next {
                    let wizard = self.clone();
                    modal::primary(tr("text_continue"), 160.0)
                        .on_click(move |ui| wizard.present(ui, next, None))
                        .build(ui);
                } else {
                    let wizard = self.clone();
                    let saving = saving.clone();
                    let scope = dialog.body.root;
                    modal::primary(tr("continue_locally"), 180.0)
                        .on_click(move |ui| wizard.finish(ui, scope, status, &saving, false))
                        .build(ui);
                }
            });
        });
        dialog.body.add(ui, |ui| match step {
            Step::Welcome => {
                heading(ui, tr("welcome_to_your_next_obsession"));
                paragraph(ui, tr("keep_your_anime_manga_and_progress_close"));
                paragraph(ui, tr("local_first_no_account_required"));
                let wizard = self.clone();
                picker(
                    ui,
                    &dialog,
                    tr("interface_language"),
                    UiLanguage::ALL,
                    draft.ui_language,
                    i18n::language_name,
                    move |ui, language| {
                        wizard.edit(|draft| draft.ui_language = language);
                        wizard.present(ui, Step::Welcome, None);
                    },
                );
            }
            Step::Preferences => self.preferences(ui, &dialog, draft),
            Step::Account => {
                heading(ui, tr("connect_anilist_optional"));
                paragraph(ui, tr("keep_your_anime_and_manga_lists_in"));
                paragraph(ui, tr("your_preferences_stay_on_this_device_you"));
                if let Some(error) = error {
                    paragraph(ui, &format!("{}: {error}", tr("settings")));
                }
                let wizard = self.clone();
                let scope = dialog.body.root;
                action(ui, tr("connect_to_anilist"), 220.0, move |ui| {
                    wizard.finish(ui, scope, status, &saving, true);
                });
            }
        });
    }

    fn preferences(&self, ui: &mut Ui, dialog: &modal::Dialog, draft: Preferences) {
        let tr = |key| i18n::translate(draft.ui_language, key);
        heading(ui, tr("make_zanui_yours"));
        paragraph(ui, tr("you_can_change_these_later_in_settings"));

        let wizard = self.clone();
        picker(
            ui,
            dialog,
            tr("theme"),
            ThemeMode::ALL
                .into_iter()
                .map(Some)
                .chain(self.initial.custom_theme.then_some(None)),
            (!draft.custom_theme).then_some(draft.theme_mode),
            |mode| {
                tr(match mode {
                    Some(ThemeMode::System) => "system",
                    Some(ThemeMode::Light) => "light",
                    Some(ThemeMode::Dark) => "dark",
                    None => "custom",
                })
            },
            move |_, mode| {
                wizard.edit(|draft| {
                    draft.theme_mode = mode.unwrap_or(wizard.initial.theme_mode);
                    draft.custom_theme = mode.is_none();
                });
            },
        );

        let wizard = self.clone();
        picker(
            ui,
            dialog,
            tr("title_language"),
            TitleLanguage::ALL,
            draft.title_language,
            |language| {
                tr(match language {
                    TitleLanguage::Preferred => "anilist_default",
                    TitleLanguage::English => "english",
                    TitleLanguage::Romaji => "japanese_romaji",
                    TitleLanguage::Native => "japanese_native",
                })
            },
            move |_, language| wizard.edit(|draft| draft.title_language = language),
        );

        let wizard = self.clone();
        theme::checkbox(tr("glass_pages"), dialog.field_width)
            .checked(draft.glass_home_page)
            .on_change(move |_, checked| wizard.edit(|draft| draft.glass_home_page = checked))
            .build(ui);
        heading(ui, tr("adult_content"));
        paragraph(ui, tr("text_18_only_adult_results_still_require_opting"));
        let wizard = self.clone();
        theme::checkbox(
            tr("show_hentai_category_and_adult_content_filters"),
            dialog.field_width,
        )
        .checked(draft.enable_hentai)
        .on_change(move |_, checked| wizard.edit(|draft| draft.enable_hentai = checked))
        .build(ui);
    }

    fn finish(
        &self,
        ui: &mut Ui,
        scope: NodeId,
        status: NodeId,
        saving: &Cell<bool>,
        account: bool,
    ) {
        if saving.replace(true) {
            return;
        }
        let initial = self.initial;
        let draft = self.draft.get();
        Text::set_text(ui, status, i18n::translate(draft.ui_language, "saving"));
        let wizard = self.clone();
        self.cx.task(
            ui,
            scope,
            async move {
                tokio::task::spawn_blocking(move || save(&SettingsStore::open()?, initial, draft))
                    .await
                    .map_err(|error| error.to_string())?
            },
            move |ui, result| match result {
                Ok(()) => {
                    let cx = &wizard.cx;
                    {
                        let mut settings = cx.settings.borrow_mut();
                        draft.write_changes(initial, &mut settings);
                        settings.onboarding_complete = true;
                    }
                    cx.modals.close(ui);
                    // The existing on-draw refresh applies the saved theme and
                    // locale to the retained shell after the modal has closed.
                    if account {
                        cx.navigate(ui, Route::Account);
                    } else {
                        cx.mount(ui);
                    }
                }
                Err(error) => wizard.present(ui, Step::Account, Some(&error)),
            },
        );
    }
}

fn picker<T: Copy + PartialEq + 'static>(
    ui: &mut Ui,
    dialog: &modal::Dialog,
    caption: &str,
    options: impl IntoIterator<Item = T>,
    selected: T,
    label: impl Fn(T) -> &'static str,
    mut on_change: impl FnMut(&mut Ui, T) + 'static,
) {
    heading(ui, caption);
    let options: Vec<_> = options.into_iter().collect();
    let index = options
        .iter()
        .position(|&value| value == selected)
        .unwrap_or(0);
    let dropdown = theme::dropdown(options.iter().copied().map(label), dialog.field_width)
        .selected(index)
        .build(ui);
    dropdown.set_on_change(move |ui, index| {
        if let Some(&value) = options.get(index) {
            on_change(ui, value);
        }
    });
    dialog.track_dropdown(&dropdown);
}

fn heading(ui: &mut Ui, text: &str) {
    styled_text_block(ui, text, 16.0, |text| text.bold());
}

fn paragraph(ui: &mut Ui, text: &str) {
    styled_text_block(ui, text, 14.0, |text| text.color(theme::muted()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completing_welcome_persists_choices_without_overwriting_other_settings() {
        let path = std::env::temp_dir().join(format!("zanui-yoru-welcome-{}", std::process::id()));
        let store = SettingsStore::at(path.join("settings.rkyv"));
        let startup = Settings {
            custom_theme: true,
            ..Settings::default()
        };
        let initial = Preferences::read(&startup);
        let draft = Preferences {
            ui_language: UiLanguage::Turkish,
            title_language: TitleLanguage::English,
            enable_hentai: true,
            ..initial
        };
        // A setting outside the wizard can differ from what was loaded at startup.
        let disk = Settings {
            show_frame_times: true,
            ..startup
        };
        store.save(&disk).unwrap();
        save(&store, initial, draft).unwrap();
        let saved = store.load().unwrap();
        std::fs::remove_dir_all(path).unwrap();
        assert_eq!(
            saved,
            Settings {
                onboarding_complete: true,
                ui_language: UiLanguage::Turkish,
                title_language: TitleLanguage::English,
                enable_hentai: true,
                ..disk
            }
        );
    }

    #[test]
    fn unchanged_welcome_choices_preserve_settings_loaded_from_disk() {
        let initial = Preferences::read(&Settings::default());
        let mut disk = Settings {
            ui_language: UiLanguage::Japanese,
            custom_theme: true,
            ..Settings::default()
        };
        let expected = disk.clone();
        initial.write_changes(initial, &mut disk);
        assert_eq!(disk, expected);
    }
}
