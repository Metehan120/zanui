//! First-launch setup: three steps beside a small ZanUI that shows each choice right away.

use std::{cell::Cell, rc::Rc};

use yoru::{
    NodeId, Ui,
    layout::{Align, Padding, StackLayout},
    raw_elements::frame::Frame,
    utils::{Color, Cursor, Font, Icon, Size, Vec2},
    widgets::{ButtonStyle, Text},
};
use zanui::backend::settings::{
    Accent, Settings, SettingsStore, ThemeMode, ThemePalette, TitleLanguage, UiLanguage,
};

use super::{
    CLEAR, Context, Route,
    catalog::styled_text_block,
    controls::{Button, compact_button},
    i18n::{self, tr},
    mascot, modal, policies, theme,
};

/// The choices setup asks for. The rest keeps its default until it is changed in Settings.
#[derive(Clone, Copy, PartialEq)]
struct Preferences {
    ui_language: UiLanguage,
    title_language: TitleLanguage,
    theme_mode: ThemeMode,
    custom_theme: bool,
    accent: Accent,
    enable_hentai: bool,
}

impl Preferences {
    fn read(settings: &Settings) -> Self {
        Self {
            ui_language: settings.ui_language,
            title_language: settings.title_language,
            theme_mode: settings.theme_mode,
            custom_theme: settings.custom_theme,
            accent: settings.look.accent,
            enable_hentai: settings.enable_hentai,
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
        update!(ui_language, title_language, enable_hentai);
        if (self.theme_mode, self.custom_theme) != (initial.theme_mode, initial.custom_theme) {
            settings.theme_mode = self.theme_mode;
            settings.custom_theme = self.custom_theme;
        }
        if self.accent != initial.accent {
            settings.look.accent = self.accent;
        }
        settings.update_over_18();
    }
}

fn save(store: &SettingsStore, initial: Preferences, draft: Preferences) -> Result<(), String> {
    store.update(|settings| {
        draft.write_changes(initial, settings);
        settings.onboarding_complete = true;
        settings.seen_policies = policies::built_in();
        Ok(())
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Welcome = 1,
    Preferences,
    Account,
}

const STEPS: [Step; 3] = [Step::Welcome, Step::Preferences, Step::Account];

#[derive(Clone)]
struct Wizard {
    cx: Context,
    initial: Preferences,
    draft: Rc<Cell<Preferences>>,
    reached: Rc<Cell<usize>>,
    step: Rc<Cell<Step>>,
    /// The colors the shell behind this page was drawn in.
    shell: ThemePalette,
}

/// The choices beside the preview, which only a window with room for both shows.
const COLUMN: f32 = 490.0;
const COLUMN_GAP: f32 = 32.0;
const PREVIEW: Vec2 = Vec2::new(290.0, 420.0);

/// Call at the end of setup, in place of the initial route mount. The wizard
/// mounts Home after the completion write succeeds.
pub(super) fn show(ui: &mut Ui, cx: &Context) -> bool {
    let (initial, shell) = {
        let settings = cx.settings.borrow();
        if settings.onboarding_complete {
            return false;
        }
        let shell = theme::resolve(&settings, theme::system_light());
        (Preferences::read(&settings), shell)
    };
    let wizard = Wizard {
        cx: cx.clone(),
        initial,
        draft: Rc::new(Cell::new(initial)),
        reached: Rc::default(),
        step: Rc::new(Cell::new(Step::Welcome)),
        shell,
    };
    wizard.present(ui, Step::Welcome, None);
    wizard.follow_system(ui);
    true
}

impl Wizard {
    fn edit(&self, edit: impl FnOnce(&mut Preferences)) {
        let mut draft = self.draft.get();
        edit(&mut draft);
        self.draft.set(draft);
    }

    /// Changes a choice and shows what it does right away.
    fn choose(&self, ui: &mut Ui, step: Step, edit: impl FnOnce(&mut Preferences)) {
        self.edit(edit);
        self.preview_choices(ui, self.draft.get());
        self.present(ui, step, None);
    }

    /// Takes over the desktop's theme once it is known, and whenever it changes. The shell does so
    /// on its own, but not while a dialog like this one is open.
    fn follow_system(&self, ui: &mut Ui) {
        let wizard = self.clone();
        let mut drawn = theme::system_light();
        let hook = Rc::new(Cell::new(None));
        let own = hook.clone();
        hook.set(Some(ui.add_on_draw(move |ui| {
            if wizard.cx.settings.borrow().onboarding_complete {
                if let Some(hook) = own.take() {
                    ui.remove_on_draw(hook);
                }
                return;
            }
            // Drawing the last step again would lose a token that was already pasted.
            let step = wizard.step.get();
            if drawn == theme::system_light() || step == Step::Account {
                return;
            }
            drawn = theme::system_light();
            wizard.choose(ui, step, |_| {});
        })));
    }

    /// Puts choices on screen without saving them.
    fn preview_choices(&self, ui: &mut Ui, choices: Preferences) {
        let mut settings = self.cx.settings.borrow().clone();
        choices.write_changes(self.initial, &mut settings);
        i18n::apply(settings.ui_language);
        if theme::apply(theme::resolve(&settings, theme::system_light())) {
            ui.set_scroll_bar_color(theme::scroll_bar());
        }
    }

    fn present(&self, ui: &mut Ui, step: Step, error: Option<&str>) {
        self.step.set(step);
        let index = step as usize - 1;
        self.reached.set(self.reached.get().max(index));
        let dialog = self.cx.modals.page(ui, 880.0, 660.0);
        // Host::cancel checks this for Escape and the backdrop.
        dialog.busy.set(true);
        let saving = Rc::new(Cell::new(false));

        ui.child_of(dialog.leading.expect("page has a header"), |ui| {
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto).gap(14.0),
                |ui| {
                    self.header(ui, step);
                    ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));
                },
            );
        });

        let mut status = dialog.footer;
        ui.child_of(dialog.footer, |ui| {
            ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Auto)
                    .gap(12.0)
                    .align(Align::Center)
                    .padding(Padding {
                        top: 8.0,
                        ..Padding::ZERO
                    }),
                |ui| {
                    if step != Step::Welcome {
                        let wizard = self.clone();
                        let saving = saving.clone();
                        let back = STEPS[index - 1];
                        Button::new(tr("back"), 88.0, 38.0)
                            .style(theme::button())
                            .on_click(move |ui| {
                                if !saving.get() {
                                    wizard.present(ui, back, None);
                                }
                            })
                            .build(ui);
                    }
                    ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |ui| {
                        let note = match step {
                            Step::Welcome => tr("local_first_no_account_required"),
                            Step::Preferences => tr("you_can_change_these_later_in_settings"),
                            Step::Account => "",
                        };
                        status = theme::text(note)
                            .font_size(12.0)
                            .color(theme::muted())
                            .width(Size::Fill)
                            .selectable(false)
                            .build(ui);
                    });
                    if step == Step::Welcome {
                        self.policy_links(ui, dialog.body.root);
                    }
                    let wizard = self.clone();
                    if step == Step::Account {
                        let saving = saving.clone();
                        let scope = dialog.body.root;
                        modal::primary(tr("continue_locally"), 180.0)
                            .on_click(move |ui| wizard.finish(ui, scope, status, &saving))
                            .build(ui);
                    } else {
                        let next = STEPS[index + 1];
                        modal::primary(tr("text_continue"), 160.0)
                            .on_click(move |ui| wizard.present(ui, next, None))
                            .build(ui);
                    }
                },
            );
        });

        let scope = dialog.body.root;
        dialog.body.add(ui, |ui| {
            ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Auto)
                    .gap(COLUMN_GAP)
                    .padding(Padding {
                        top: 10.0,
                        ..Padding::ZERO
                    }),
                |ui| {
                    ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Auto).gap(18.0),
                        |ui| match step {
                            Step::Welcome => self.intro(ui),
                            Step::Preferences => self.preferences(ui),
                            Step::Account => self.account(ui, scope, status, &saving, error),
                        },
                    );
                    let preview = preview(ui, self.draft.get().title_language);
                    let fits = |room: f32| room >= COLUMN + COLUMN_GAP + PREVIEW.x();
                    if let Some(mut preview) = ui.frame_mut(preview) {
                        preview.visible = fits(dialog.field_width);
                    }
                    ui.on_update(preview, move |ui, preview| {
                        let room = ui
                            .frame_mut(scope)
                            .map_or(0.0, |body| body.geometry.size.x());
                        // It has no size before the first layout.
                        if room > 0.0
                            && let Some(mut preview) = ui.frame_mut(preview)
                            && preview.visible != fits(room)
                        {
                            preview.visible = fits(room);
                        }
                    });
                },
            );
        });
    }

    fn policy_links(&self, ui: &mut Ui, scope: NodeId) {
        let style = ButtonStyle {
            font_size: 12.0,
            ..modal::close_style()
        };
        ui.stack(StackLayout::horizontal(Size::Auto, Size::Auto), |ui| {
            for (name, url) in [
                ("terms", policies::TERMS),
                ("privacy_policy", policies::PRIVACY),
            ] {
                let cx = self.cx.clone();
                compact_button(ui, tr(name), style, move |ui| {
                    policies::open(ui, &cx, scope, name, url)
                });
            }
        });
    }

    /// The name on the left, and the steps, which can be gone back to, on the right.
    fn header(&self, ui: &mut Ui, step: Step) {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .gap(10.0)
                .align(Align::Center),
            |ui| {
                mascot::badge(ui, 30.0, Vec2::ZERO);
                theme::text("ZanUI")
                    .font_size(18.0)
                    .bold()
                    .width(Size::Fill)
                    .selectable(false)
                    .build(ui);
                for (target, name) in
                    STEPS
                        .into_iter()
                        .zip([tr("welcome"), tr("preferences"), "AniList"])
                {
                    let active = target == step;
                    let available = target as usize - 1 <= self.reached.get();
                    let width = ui.text_width(name, 13.0, Font::Default).unwrap_or(80.0) + 28.0;
                    let mut style = ButtonStyle {
                        font_size: 13.0,
                        ..theme::segment(active)
                    };
                    if available && !active {
                        style.text = theme::foreground();
                        style.hover = theme::control_hover();
                    }
                    let mut button = Button::new(name, width, 32.0).style(style);
                    if available && !active {
                        let wizard = self.clone();
                        button = button.on_click(move |ui| wizard.present(ui, target, None));
                    }
                    button.build(ui);
                }
            },
        );
    }

    fn intro(&self, ui: &mut Ui) {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
            |ui| {
                styled_text_block(ui, tr("your_next_story_starts_here"), 32.0, |text| {
                    text.bold()
                });
                styled_text_block(ui, tr("welcome_lead"), 15.0, |text| {
                    text.color(theme::muted())
                });
            },
        );
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(14.0),
            |ui| {
                for (icon, name, detail) in [
                    (
                        Icon::Search,
                        tr("intro_discover"),
                        tr("find_anime_and_manga_to_explore"),
                    ),
                    (
                        Icon::Check,
                        tr("track"),
                        tr("keep_your_library_and_progress_close"),
                    ),
                    (Icon::FileText, tr("read_manga"), tr("welcome_read_hint")),
                ] {
                    feature(ui, icon, name, detail);
                }
            },
        );
        let wizard = self.clone();
        let chosen = self.draft.get().ui_language;
        choice(ui, tr("interface_language"), |ui| {
            chips(
                ui,
                UiLanguage::ALL
                    .iter()
                    .map(|&language| (language, i18n::language_name(language))),
                Some(chosen),
                move |ui, language| {
                    wizard.choose(ui, Step::Welcome, |draft| draft.ui_language = language)
                },
            );
        });
    }

    fn preferences(&self, ui: &mut Ui) {
        let draft = self.draft.get();
        styled_text_block(ui, tr("make_zanui_yours"), 26.0, |text| text.bold());
        choice(ui, tr("theme"), |ui| {
            let wizard = self.clone();
            let modes = ThemeMode::ALL
                .into_iter()
                .map(|mode| {
                    let name = match mode {
                        ThemeMode::System => "system",
                        ThemeMode::Light => "light",
                        ThemeMode::Dark => "dark",
                    };
                    (Some(mode), tr(name))
                })
                .chain(self.initial.custom_theme.then(|| (None, tr("custom"))));
            chips(
                ui,
                modes,
                Some((!draft.custom_theme).then_some(draft.theme_mode)),
                move |ui, mode| {
                    wizard.choose(ui, Step::Preferences, |draft| {
                        draft.theme_mode = mode.unwrap_or(wizard.initial.theme_mode);
                        draft.custom_theme = mode.is_none();
                    })
                },
            );
        });
        choice(ui, tr("accent_color"), |ui| self.accents(ui, draft));
        choice(ui, tr("title_language"), |ui| {
            let wizard = self.clone();
            chips(
                ui,
                TitleLanguage::ALL.iter().map(|&language| {
                    let name = match language {
                        TitleLanguage::Preferred => "anilist_default",
                        TitleLanguage::English => "english",
                        TitleLanguage::Romaji => "japanese_romaji",
                        TitleLanguage::Native => "japanese_native",
                    };
                    (language, tr(name))
                }),
                Some(draft.title_language),
                move |ui, language| {
                    wizard.choose(ui, Step::Preferences, |draft| {
                        draft.title_language = language
                    })
                },
            );
        });
        choice(ui, tr("adult_content"), |ui| {
            let wizard = self.clone();
            let checkbox =
                theme::checkbox(tr("show_hentai_category_and_adult_content_filters"), COLUMN)
                    .checked(draft.enable_hentai)
                    .build(ui);
            let handle = checkbox.clone();
            checkbox.set_on_change(move |ui, checked| {
                let over_18 = wizard.cx.settings.borrow().over_18;
                if !checked || over_18 {
                    return wizard.edit(|draft| draft.enable_hentai = checked);
                }
                // It stays off until that is confirmed.
                handle.set_checked(ui, false);
                let wizard = wizard.clone();
                modal::ask_over(
                    ui,
                    tr("adult_confirm_title"),
                    tr("adult_confirm_body"),
                    tr("adult_confirm_yes"),
                    move |ui| {
                        wizard.edit(|draft| draft.enable_hentai = true);
                        wizard.present(ui, Step::Preferences, None);
                    },
                );
            });
        });
    }

    /// The preset accent colors. Picking one turns a custom palette off, as in Settings.
    fn accents(&self, ui: &mut Ui, draft: Preferences) {
        const DOT: f32 = 30.0;
        ui.stack(
            StackLayout::horizontal(Size::Auto, Size::Auto).gap(6.0),
            |ui| {
                for &accent in Accent::ALL {
                    if accent == Accent::Custom {
                        continue;
                    }
                    let color = theme::accent_color(accent, None)
                        .unwrap_or_else(|| theme::own_accent(draft.theme_mode));
                    let chosen = !draft.custom_theme && draft.accent == accent;
                    let ring = if chosen { theme::foreground() } else { CLEAR };
                    let mut frame = Frame::new(Size::Px(DOT), Size::Px(DOT), CLEAR)
                        .border(2.0, ring)
                        .circle();
                    frame.cursor = Some(Cursor::Click);
                    if !chosen {
                        let hover = theme::alpha(theme::foreground(), 110);
                        frame.set_on_hover(move |_, (mut style, _)| style.border_color = hover);
                        frame.set_on_leave(|_, (mut style, _)| style.border_color = CLEAR);
                    }
                    let wizard = self.clone();
                    frame.set_on_click(move |ui, _| {
                        wizard.choose(ui, Step::Preferences, |draft| {
                            draft.accent = accent;
                            draft.custom_theme = false;
                        })
                    });
                    let dot = ui.frame(frame);
                    ui.child_of(dot, |ui| {
                        let size = Size::Px(DOT - 10.0);
                        ui.frame(
                            Frame::new(size, size, theme::rgba(color))
                                .at(Vec2::splat(5.0))
                                .circle(),
                        );
                    });
                    theme::tooltip(tr(theme::accent_name(accent))).attach(ui, dot);
                }
            },
        );
    }

    fn account(
        &self,
        ui: &mut Ui,
        scope: NodeId,
        status: NodeId,
        saving: &Rc<Cell<bool>>,
        error: Option<&str>,
    ) {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(6.0),
            |ui| {
                styled_text_block(ui, tr("connect_anilist_optional"), 26.0, |text| text.bold());
                styled_text_block(ui, tr("keep_your_anime_and_manga_lists_in"), 14.0, |text| {
                    text.color(theme::muted())
                });
                if let Some(error) = error {
                    styled_text_block(ui, &format!("{}: {error}", tr("settings")), 14.0, |text| {
                        text.color(theme::gold())
                    });
                }
            },
        );
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
            |ui| {
                let (wizard, saving) = (self.clone(), saving.clone());
                super::workspace::embedded_sign_in(ui, &self.cx, move |ui| {
                    let (wizard, saving) = (wizard.clone(), saving.clone());
                    let cx = wizard.cx.clone();
                    cx.clone().task(
                        ui,
                        scope,
                        super::workspace::account_viewer(),
                        move |ui, viewer| {
                            if let Some(viewer) = viewer {
                                super::chrome::set_profile(
                                    ui,
                                    &cx,
                                    Some(super::workspace::account_profile(&viewer)),
                                );
                            }
                            wizard.finish(ui, scope, status, &saving);
                        },
                    );
                });
                styled_text_block(
                    ui,
                    tr("your_token_is_stored_in_your_system"),
                    12.0,
                    |text| text.color(theme::muted()),
                );
            },
        );
    }

    fn finish(&self, ui: &mut Ui, scope: NodeId, status: NodeId, saving: &Cell<bool>) {
        if saving.replace(true) {
            return;
        }
        let initial = self.initial;
        let draft = self.draft.get();
        Text::set_text(ui, status, tr("saving"));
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
                    // The shell behind this page still has the old colors and language. With those
                    // back in place, the on-draw refresh sees the change and draws it again.
                    theme::apply(wizard.shell);
                    i18n::apply(initial.ui_language);
                    let cx = &wizard.cx;
                    {
                        let mut settings = cx.settings.borrow_mut();
                        draft.write_changes(initial, &mut settings);
                        settings.onboarding_complete = true;
                        settings.seen_policies = policies::built_in();
                    }
                    cx.modals.close(ui);
                    cx.mount(ui);
                }
                Err(error) => wizard.present(ui, Step::Account, Some(&error)),
            },
        );
    }
}

/// A small ZanUI in the chosen colors, language and title language.
fn preview(ui: &mut Ui, titles: TitleLanguage) -> NodeId {
    const RAIL: f32 = 56.0;
    let (width, height) = (PREVIEW.x(), PREVIEW.y());
    let window = ui.frame(
        Frame::new(Size::Px(width), Size::Px(height), theme::background())
            .radius(theme::radius(14))
            .border(theme::border_width(), theme::border())
            .clip(true),
    );
    ui.child_of(window, |ui| {
        // Rounded like the window on the left only.
        let (rail, inside) = (theme::rail(), height - 2.0);
        block(ui, Vec2::splat(1.0), Vec2::new(RAIL, inside), rail, 13);
        let half = RAIL / 2.0;
        block(
            ui,
            Vec2::new(half, 1.0),
            Vec2::new(half + 1.0, inside),
            rail,
            0,
        );
        mascot::badge(ui, 26.0, Vec2::new(15.0, 14.0));
        let pages = [
            Route::Home,
            Route::Discover,
            Route::Search,
            Route::Characters,
            Route::Calendar,
            Route::Library,
        ];
        for (index, page) in pages.into_iter().enumerate() {
            let y = 58.0 + 38.0 * index as f32;
            let color = if index == 0 {
                let fill = theme::surface().lerp(theme::accent(), 0.14);
                block(ui, Vec2::new(11.0, y), Vec2::splat(34.0), fill, 8);
                theme::accent()
            } else {
                theme::muted()
            };
            theme::icon(super::chrome::route_icon(page), 16.0, color)
                .at(Vec2::new(20.0, y + 9.0))
                .build(ui);
        }

        let left = RAIL + 14.0;
        let inner = width - left - 14.0;
        let field = Vec2::new(inner, 26.0);
        outlined(ui, Vec2::new(left, 14.0), field, theme::surface(), 8);
        theme::icon(Icon::Search, 12.0, theme::muted())
            .at(Vec2::new(left + 9.0, 20.5))
            .build(ui);

        // The spotlight, with a title that follows the title language.
        let card = Vec2::new(left, 54.0);
        let size = Vec2::new(inner, 116.0);
        outlined(ui, card, size, theme::surface(), 10);
        cover(ui, card + Vec2::splat(10.0), Vec2::new(66.0, 96.0), 0.85);
        let text = card + Vec2::new(86.0, 10.0);
        let room = inner - 96.0;
        theme::text(match titles {
            TitleLanguage::English => "Frieren: Beyond Journey’s End",
            TitleLanguage::Preferred | TitleLanguage::Romaji => "Sousou no Frieren",
            TitleLanguage::Native => "葬送のフリーレン",
        })
        .font_size(13.0)
        .bold()
        .width(Size::Px(room))
        .height(Size::Px(36.0))
        .max_lines(2)
        .ellipsis()
        .selectable(false)
        .at(text)
        .build(ui);
        let line = theme::alpha(theme::muted(), 90);
        for (y, part) in [(42.0, 1.0), (52.0, 0.7)] {
            let size = Vec2::new(room * part, 5.0);
            block(ui, text + Vec2::new(0.0, y), size, line, 2);
        }
        let button = Vec2::new(58.0, 20.0);
        block(ui, text + Vec2::new(0.0, 72.0), button, theme::accent(), 6);

        theme::text(tr("continue_reading"))
            .font_size(13.0)
            .bold()
            .width(Size::Px(inner))
            .max_lines(1)
            .ellipsis()
            .selectable(false)
            .at(Vec2::new(left, 184.0))
            .build(ui);
        let poster = Vec2::new((inner - 16.0) / 3.0, 88.0);
        for index in 0..6 {
            let (column, row) = ((index % 3) as f32, (index / 3) as f32);
            let at = Vec2::new(
                left + column * (poster.x() + 8.0),
                208.0 + row * (poster.y() + 26.0),
            );
            let strength = [0.55, 0.3, 0.7, 0.4, 0.75, 0.25][index];
            cover(ui, at, poster, strength);
            let name = Vec2::new(poster.x() * 0.75, 5.0);
            block(ui, at + Vec2::new(0.0, poster.y() + 7.0), name, line, 2);
        }
    });
    window
}

fn block(ui: &mut Ui, at: Vec2, size: Vec2, color: Color, radius: u32) {
    ui.frame(
        Frame::new(Size::Px(size.x()), Size::Px(size.y()), color)
            .at(at)
            .radius(theme::radius(radius)),
    );
}

fn outlined(ui: &mut Ui, at: Vec2, size: Vec2, color: Color, radius: u32) {
    ui.frame(
        Frame::new(Size::Px(size.x()), Size::Px(size.y()), color)
            .at(at)
            .radius(theme::radius(radius))
            .border(theme::border_width(), theme::border()),
    );
}

/// Stands in for artwork.
fn cover(ui: &mut Ui, at: Vec2, size: Vec2, strength: f32) {
    let top = theme::surface().lerp(theme::accent(), strength);
    let bottom = theme::surface().lerp(theme::accent(), strength * 0.25);
    ui.frame(
        Frame::new(Size::Px(size.x()), Size::Px(size.y()), top)
            .gradient(bottom, 180.0)
            .at(at)
            .radius(theme::radius(7)),
    );
}

/// An icon on a square in a light shade of its color.
pub(super) fn tile(ui: &mut Ui, icon: Icon, size: f32, color: Color) {
    let glyph = (size * 0.48).round();
    let tile = ui.frame(
        Frame::new(
            Size::Px(size),
            Size::Px(size),
            theme::surface().lerp(color, 0.12),
        )
        .radius(theme::radius(10)),
    );
    ui.child_of(tile, |ui| {
        theme::icon(icon, glyph, color)
            .at(Vec2::splat((size - glyph) / 2.0))
            .build(ui);
    });
}

/// An icon tile with a name and one line about it.
pub(super) fn feature(ui: &mut Ui, icon: Icon, name: &str, detail: &str) {
    ui.stack(
        StackLayout::horizontal(Size::Fill, Size::Auto)
            .gap(14.0)
            .align(Align::Center),
        |ui| {
            tile(ui, icon, 38.0, theme::accent());
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto).gap(2.0),
                |ui| {
                    styled_text_block(ui, name, 14.0, |text| text.bold());
                    styled_text_block(ui, detail, 13.0, |text| text.color(theme::muted()));
                },
            );
        },
    );
}

fn choice(ui: &mut Ui, title: &str, content: impl FnOnce(&mut Ui)) {
    ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
        |ui| {
            styled_text_block(ui, title, 14.0, |text| text.bold());
            content(ui);
        },
    );
}

/// Single-choice buttons that wrap to the next row.
fn chips<T: Copy + PartialEq + 'static>(
    ui: &mut Ui,
    options: impl Iterator<Item = (T, &'static str)>,
    selected: Option<T>,
    on_pick: impl Fn(&mut Ui, T) + 'static,
) {
    let on_pick = Rc::new(on_pick);
    let mut rows = vec![Vec::new()];
    let mut used = 0.0;
    for (value, name) in options {
        let width = ui.text_width(name, 13.0, Font::Default).unwrap_or(80.0) + 32.0;
        if used > 0.0 && used + width > COLUMN {
            rows.push(Vec::new());
            used = 0.0;
        }
        rows.last_mut()
            .expect("a row exists")
            .push((value, name, width));
        used += width + 8.0;
    }
    for row in rows {
        ui.stack(
            StackLayout::horizontal(Size::Auto, Size::Auto).gap(8.0),
            |ui| {
                for (value, name, width) in row {
                    let chosen = selected == Some(value);
                    let style = if chosen {
                        theme::segment(true)
                    } else {
                        theme::button()
                    };
                    let mut button = Button::new(name, width, 34.0).style(ButtonStyle {
                        font_size: 13.0,
                        ..style
                    });
                    if !chosen {
                        let pick = on_pick.clone();
                        button = button.on_click(move |ui| pick(ui, value));
                    }
                    button.build(ui);
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completing_welcome_persists_choices_without_overwriting_other_settings() {
        let path = std::env::temp_dir().join(format!("zanui-yoru-welcome-{}", std::process::id()));
        let store = SettingsStore::at(path.join("settings.toml"));
        let startup = Settings {
            custom_theme: true,
            ..Settings::default()
        };
        let initial = Preferences::read(&startup);
        let draft = Preferences {
            ui_language: UiLanguage::Turkish,
            title_language: TitleLanguage::English,
            accent: Accent::Purple,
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
                seen_policies: policies::built_in(),
                ui_language: UiLanguage::Turkish,
                title_language: TitleLanguage::English,
                enable_hentai: true,
                over_18: true,
                look: zanui::backend::settings::Look {
                    accent: Accent::Purple,
                    ..disk.look.clone()
                },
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
