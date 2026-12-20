use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use yoru::{
    NodeId, Ui,
    layout::{Align, StackLayout},
    raw_elements::frame::Frame,
    utils::{Cursor, Font, Size, Vec2},
    widgets::{ButtonStyle, Slider, SliderStyle, Text},
};
use zanui::backend::settings::{
    INFINITE_CACHE_SIZE_GIB, MIN_CACHE_SIZE_GIB, Settings, SettingsStore, ThemeMode, TitleLanguage,
    UiLanguage, cache_size_bytes, normalize_cache_size_gib,
};

use super::{
    CLEAR, Context, Route,
    catalog::styled_text_block,
    controls::{Button, ButtonHandle},
    i18n, modal, theme,
};

#[derive(Clone, Copy, PartialEq)]
struct Preferences {
    ui_language: UiLanguage,
    title_language: TitleLanguage,
    theme_mode: ThemeMode,
    custom_theme: bool,
    enable_hentai: bool,
    glass_home_page: bool,
    spotlight_background: bool,
    glass_tint: bool,
    cache_size_gib: f64,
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
            spotlight_background: settings.use_spotlight_banner_for_home_background,
            glass_tint: settings.show_glass_background_accent_tint,
            cache_size_gib: settings.cache_size_gib,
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
        if self.spotlight_background != initial.spotlight_background {
            settings.use_spotlight_banner_for_home_background = self.spotlight_background;
        }
        if self.glass_tint != initial.glass_tint {
            settings.show_glass_background_accent_tint = self.glass_tint;
        }
        if self.cache_size_gib != initial.cache_size_gib {
            settings.cache_size_gib = normalize_cache_size_gib(self.cache_size_gib);
        }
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
    slide: Rc<Cell<usize>>,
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
        reached: Rc::default(),
        slide: Rc::default(),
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
        let tr = move |key| i18n::translate(draft.ui_language, key);
        let index = step as usize - 1;
        self.reached.set(self.reached.get().max(index));
        let tall = if step == Step::Welcome { 600.0 } else { 720.0 };
        let dialog = self.cx.modals.page(ui, 880.0, tall);
        // Host::cancel checks this for Escape and the backdrop.
        dialog.busy.set(true);
        let saving = Rc::new(Cell::new(false));
        let inner = dialog.field_width + 12.0;

        ui.child_of(dialog.leading.expect("page has a header"), |ui| {
            ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto).gap(10.0),
                |ui| {
                    self.header(ui, step, tr);
                },
            );
        });

        let mut status = dialog.footer;
        ui.child_of(dialog.footer, |ui| {
            ui.stack(
                StackLayout::horizontal(Size::Fill, Size::Auto)
                    .gap(12.0)
                    .align(Align::Center),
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
                    // Left side: the language choice with the step caption under it, as before.
                    ui.stack(
                        StackLayout::vertical(Size::Fill, Size::Auto).gap(6.0),
                        |ui| {
                            if step == Step::Welcome {
                                ui.stack(
                                    StackLayout::horizontal(Size::Fill, Size::Auto)
                                        .gap(10.0)
                                        .align(Align::Center),
                                    |ui| {
                                        label(ui, tr("interface_language"), 13.0, false);
                                        let wizard = self.clone();
                                        chips(
                                            ui,
                                            UiLanguage::ALL
                                                .iter()
                                                .map(|&l| i18n::language_name(l))
                                                .collect(),
                                            UiLanguage::ALL
                                                .iter()
                                                .position(|&l| l == draft.ui_language)
                                                .unwrap_or(0),
                                            inner,
                                            move |ui, index| {
                                                wizard.edit(|draft| {
                                                    draft.ui_language = UiLanguage::ALL[index]
                                                });
                                                wizard.present(ui, Step::Welcome, None);
                                            },
                                        );
                                    },
                                );
                            }
                            ui.stack(
                                StackLayout::horizontal(Size::Fill, Size::Auto)
                                    .gap(12.0)
                                    .align(Align::Center),
                                |ui| {
                                    status = label(
                                        ui,
                                        &if step == Step::Account {
                                            String::new()
                                        } else {
                                            tr("step_current_of_3")
                                                .replace("{current}", &(step as u8).to_string())
                                        },
                                        12.0,
                                        false,
                                    );
                                    if step == Step::Welcome && inner > 500.0 {
                                        label(
                                            ui,
                                            tr("local_first_no_account_required"),
                                            12.0,
                                            false,
                                        );
                                    }
                                },
                            );
                        },
                    );
                    if step != Step::Account {
                        let wizard = self.clone();
                        let next = STEPS[index + 1];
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
                },
            );
        });

        dialog.body.add(ui, |ui| match step {
            Step::Welcome => self.intro(ui, inner, draft.ui_language),
            Step::Preferences => self.preferences(ui, draft, inner),
            Step::Account => {
                eyebrow(ui, tr("account_view_your_list_your_way"));
                styled_text_block(ui, tr("connect_anilist_optional"), 19.0, |text| text.bold());
                paragraph(ui, tr("keep_your_anime_and_manga_lists_in"));
                if let Some(error) = error {
                    paragraph(ui, &format!("{}: {error}", tr("settings")));
                }
                let wizard = self.clone();
                let saving = saving.clone();
                let scope = dialog.body.root;
                panel(ui, 14.0, |ui| {
                    section(ui, tr("connect_to_anilist"));
                    styled_text_block(
                        ui,
                        tr("bring_your_anime_and_manga_lists_together"),
                        12.0,
                        |text| text.color(theme::muted()),
                    );
                    ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));
                    section(ui, tr("text_1_authorize_in_your_browser_2_paste"));
                    let cx = wizard.cx.clone();
                    super::workspace::embedded_sign_in(ui, &cx.clone(), move |ui| {
                        let (wizard, saving, cx) = (wizard.clone(), saving.clone(), cx.clone());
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
                                wizard.finish(ui, scope, status, &saving, false);
                            },
                        );
                    });
                    styled_text_block(
                        ui,
                        tr("your_token_is_stored_in_your_system"),
                        12.0,
                        |text| text.color(theme::muted()),
                    );
                });
                paragraph(ui, tr("your_preferences_stay_on_this_device_you"));
            }
        });
    }

    /// Brand row, step tabs and the progress bar.
    fn header(&self, ui: &mut Ui, step: Step, tr: impl Fn(&'static str) -> &'static str + Copy) {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .gap(8.0)
                .align(Align::Center),
            |ui| {
                styled_label(ui, "Z", 22.0, true, theme::accent());
                styled_label(ui, "zanui", 20.0, true, theme::foreground());
                label(ui, tr("setup"), 13.0, false);
            },
        );
        let index = step as usize - 1;
        let reached = self.reached.get();
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto).gap(6.0),
            |ui| {
                for (position, name) in [tr("welcome"), tr("preferences"), "AniList"]
                    .into_iter()
                    .enumerate()
                {
                    let active = position == index;
                    let available = position <= reached;
                    let marker = if position < reached && !active {
                        "✓".to_owned()
                    } else {
                        format!("{:02}", position + 1)
                    };
                    let caption = format!("{marker}  {name}");
                    let button_width = ui
                        .text_width(&caption, 12.0, Font::Default)
                        .unwrap_or(110.0)
                        + 28.0;
                    let style = ButtonStyle {
                        background: if active {
                            theme::surface().lerp(theme::accent(), 0.09)
                        } else {
                            CLEAR
                        },
                        hover: theme::control_hover(),
                        text: if available {
                            theme::accent()
                        } else {
                            theme::muted()
                        },
                        border_color: if active {
                            theme::alpha(theme::accent(), 70)
                        } else {
                            CLEAR
                        },
                        border_width: 1.0,
                        radius: 8,
                        font_size: 12.0,
                        ..theme::button()
                    };
                    let mut button = Button::new(&caption, button_width, 30.0).style(style);
                    if available && !active {
                        let wizard = self.clone();
                        let target = STEPS[position];
                        button = button.on_click(move |ui| wizard.present(ui, target, None));
                    }
                    button.build(ui);
                }
            },
        );
        let track = ui.frame(Frame::new(Size::Fill, Size::Px(3.0), theme::border()).radius(2));
        let mut fill = track;
        ui.child_of(track, |ui| {
            fill = ui.frame(Frame::new(Size::Px(1.0), Size::Px(3.0), theme::accent()).radius(2));
        });
        let fraction = (index + 1) as f32 / 3.0;
        ui.on_update(track, move |ui, track| {
            let Some(total) = ui.frame_mut(track).map(|frame| frame.geometry.size.x()) else {
                return;
            };
            if let Some(mut frame) = ui.frame_mut(fill)
                && (frame.geometry.size.x() - total * fraction).abs() > 0.5
            {
                frame.geometry.set_px(total * fraction, 3.0);
            }
        });
    }

    fn intro(&self, ui: &mut Ui, width: f32, language: UiLanguage) {
        let tr = move |key| i18n::translate(language, key);
        styled_text_block(ui, tr("your_next_story_starts_here"), 26.0, |text| {
            text.bold()
        });
        paragraph(ui, tr("make_yourself_at_home_let_s_get"));
        let features = [
            (
                "⌕",
                tr("intro_discover"),
                tr("find_anime_and_manga_to_explore"),
            ),
            ("✓", tr("track"), tr("keep_your_library_and_progress_close")),
            (
                "↻",
                tr("sync_optional"),
                tr("connect_anilist_whenever_you_re_ready"),
            ),
        ];
        let layout = if width < 580.0 {
            StackLayout::vertical(Size::Fill, Size::Auto).gap(10.0)
        } else {
            StackLayout::horizontal(Size::Fill, Size::Auto).gap(16.0)
        };
        ui.stack(layout, |ui| {
            for (icon, name, detail) in features {
                ui.stack(
                    StackLayout::horizontal(Size::Fill, Size::Auto).gap(10.0),
                    |ui| {
                        theme::text(icon)
                            .font_size(18.0)
                            .color(theme::accent())
                            .width(Size::Px(24.0))
                            .selectable(false)
                            .build(ui);
                        ui.stack(
                            StackLayout::vertical(Size::Fill, Size::Auto).gap(2.0),
                            |ui| {
                                styled_text_block(ui, name, 13.0, |text| text.bold());
                                styled_text_block(ui, detail, 12.0, |text| {
                                    text.color(theme::muted())
                                });
                            },
                        );
                    },
                );
            }
        });
        let card = ui.frame(
            Frame::new(
                Size::Fill,
                Size::Auto,
                theme::surface().lerp(theme::accent(), 0.05),
            )
            .radius(16)
            .border(1.0, theme::border()),
        );
        let mut content = card;
        ui.child_of(card, |ui| {
            content = ui.stack(
                StackLayout::vertical(Size::Fill, Size::Auto)
                    .padding(18.0)
                    .gap(8.0),
                |_| {},
            );
        });
        fill_slide(ui, content, self.slide.clone(), language);
    }

    fn preferences(&self, ui: &mut Ui, draft: Preferences, width: f32) {
        let tr = move |key| i18n::translate(draft.ui_language, key);
        let inner = width - 32.0;
        panel(ui, 16.0, |ui| {
            eyebrow(ui, tr("your_preferences"));
            styled_text_block(ui, tr("make_zanui_yours"), 18.0, |text| text.bold());
            small(ui, tr("you_can_change_these_later_in_settings"));
            section(ui, tr("theme"));
            small(ui, tr("follow_your_device_or_choose_light_or"));
            let modes: Vec<Option<ThemeMode>> = ThemeMode::ALL
                .into_iter()
                .map(Some)
                .chain(self.initial.custom_theme.then_some(None))
                .collect();
            let selected_mode = (!draft.custom_theme).then_some(draft.theme_mode);
            let labels = modes
                .iter()
                .map(|mode| {
                    tr(match mode {
                        Some(ThemeMode::System) => "system",
                        Some(ThemeMode::Light) => "light",
                        Some(ThemeMode::Dark) => "dark",
                        None => "custom",
                    })
                })
                .collect();
            let wizard = self.clone();
            chips(
                ui,
                labels,
                modes.iter().position(|&m| m == selected_mode).unwrap_or(0),
                inner,
                move |_, index| {
                    let mode = modes[index];
                    wizard.edit(|draft| {
                        draft.theme_mode = mode.unwrap_or(wizard.initial.theme_mode);
                        draft.custom_theme = mode.is_none();
                    });
                },
            );
            if draft.custom_theme {
                small(ui, tr("your_custom_palette_is_active_choose_a"));
            }
            ui.frame(Frame::new(Size::Fill, Size::Px(1.0), theme::border()));

            let two = inner >= 600.0;
            let card_width = if two { (inner - 12.0) / 2.0 } else { inner };
            let cards: [Box<dyn FnOnce(&mut Ui)>; 4] = [
                Box::new({
                    let wizard = self.clone();
                    move |ui| {
                        section(ui, tr("title_language"));
                        small(ui, tr("how_titles_appear_across_zanui"));
                        chips(
                            ui,
                            TitleLanguage::ALL
                                .iter()
                                .map(|language| {
                                    tr(match language {
                                        TitleLanguage::Preferred => "anilist_default",
                                        TitleLanguage::English => "english",
                                        TitleLanguage::Romaji => "japanese_romaji",
                                        TitleLanguage::Native => "japanese_native",
                                    })
                                })
                                .collect(),
                            TitleLanguage::ALL
                                .iter()
                                .position(|&l| l == draft.title_language)
                                .unwrap_or(0),
                            card_width,
                            move |_, index| {
                                wizard
                                    .edit(|draft| draft.title_language = TitleLanguage::ALL[index])
                            },
                        );
                    }
                }),
                Box::new({
                    let wizard = self.clone();
                    move |ui| {
                        section(ui, tr("adult_content"));
                        small(ui, tr("text_18_only_adult_results_still_require_opting"));
                        theme::checkbox(
                            tr("show_hentai_category_and_adult_content_filters"),
                            card_width,
                        )
                        .checked(draft.enable_hentai)
                        .on_change(move |_, checked| {
                            wizard.edit(|draft| draft.enable_hentai = checked)
                        })
                        .build(ui);
                    }
                }),
                Box::new({
                    let wizard = self.clone();
                    move |ui| {
                        section(ui, tr("page_appearance"));
                        small(ui, tr("choose_translucent_pages_or_the_classic_appearance"));
                        let edit = wizard.clone();
                        theme::checkbox(tr("glass_pages"), card_width)
                            .checked(draft.glass_home_page)
                            .on_change(move |_, checked| {
                                edit.edit(|draft| draft.glass_home_page = checked)
                            })
                            .build(ui);
                        let edit = wizard.clone();
                        theme::checkbox(tr("use_spotlight_banner_for_home_background"), card_width)
                            .checked(draft.spotlight_background)
                            .on_change(move |_, checked| {
                                edit.edit(|draft| draft.spotlight_background = checked)
                            })
                            .build(ui);
                        let edit = wizard.clone();
                        theme::checkbox(tr("show_glass_background_accent_tint"), card_width)
                            .checked(draft.glass_tint)
                            .on_change(move |_, checked| {
                                edit.edit(|draft| draft.glass_tint = checked)
                            })
                            .build(ui);
                    }
                }),
                Box::new({
                    let wizard = self.clone();
                    move |ui| {
                        section(ui, tr("cache_limit"));
                        small(ui, tr("artwork_and_public_catalog_data_only_your"));
                        cache_slider(
                            ui,
                            &wizard,
                            draft.cache_size_gib,
                            card_width,
                            tr("cache_size_infinite"),
                        );
                    }
                }),
            ];
            let mut cards = cards.into_iter();
            while let Some(first) = cards.next() {
                let second = if two { cards.next() } else { None };
                ui.stack(
                    StackLayout::horizontal(Size::Fill, Size::Auto).gap(12.0),
                    |ui| {
                        for card in std::iter::once(first).chain(second) {
                            ui.stack(
                                StackLayout::vertical(
                                    if two {
                                        Size::Px(card_width)
                                    } else {
                                        Size::Fill
                                    },
                                    Size::Auto,
                                )
                                .gap(6.0),
                                card,
                            );
                        }
                    },
                );
            }
        });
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
                    if draft.cache_size_gib != initial.cache_size_gib {
                        let bytes = cache_size_bytes(draft.cache_size_gib);
                        std::thread::spawn(move || {
                            let _ = zanui::backend::cache::storage::APP_STORAGE
                                .set_max_cache_bytes(bytes);
                        });
                    }
                    cx.modals.close(ui);
                    // The existing on-draw refresh applies the saved theme and
                    // locale to the retained shell after the page has closed.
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

/// One feature slide with a segment per slide to jump between them.
fn fill_slide(ui: &mut Ui, content: NodeId, slide: Rc<Cell<usize>>, language: UiLanguage) {
    let tr = move |key| i18n::translate(language, key);
    let slides = [
        (
            "fast_by_design",
            "less_waiting_more_watching",
            "cached_pages_appear_quickly_while_fresh_data",
        ),
        (
            "intro_your_library",
            "keep_your_place",
            "keep_your_anime_manga_and_progress_close",
        ),
        (
            "flexible_by_design",
            "your_space_your_rules",
            "choose_your_theme_language_and_filters",
        ),
        (
            "local_first",
            "bring_your_list_or_start_fresh",
            "connect_anilist_when_you_re_ready_or",
        ),
        (
            "native_not_a_browser",
            "an_app_not_a_bundled_browser",
            "a_native_rust_app_without_a_bundled",
        ),
    ];
    let current = slide.get().min(slides.len() - 1);
    let (category, title, body) = slides[current];
    ui.child_of(content, |ui| {
        theme::text(&tr(category).to_uppercase())
            .font_size(11.0)
            .bold()
            .color(theme::accent())
            .selectable(false)
            .build(ui);
        styled_text_block(ui, tr(title), 20.0, |text| text.bold());
        styled_text_block(ui, tr(body), 14.0, |text| text.color(theme::muted()));
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto).gap(0.0),
            |ui| {
                for index in 0..slides.len() {
                    let on = index == current;
                    let mut segment = Frame::new(Size::Px(38.0), Size::Px(22.0), CLEAR);
                    segment.cursor = Some(Cursor::Click);
                    let slide = slide.clone();
                    segment.set_on_click(move |ui, _| {
                        slide.set(index);
                        ui.clear_children(content);
                        fill_slide(ui, content, slide.clone(), language);
                    });
                    let segment = ui.frame(segment);
                    ui.child_of(segment, |ui| {
                        ui.frame(
                            Frame::new(
                                Size::Px(30.0),
                                Size::Px(4.0),
                                if on { theme::accent() } else { theme::border() },
                            )
                            .radius(2)
                            .at(Vec2::new(0.0, 9.0)),
                        );
                    });
                }
            },
        );
    });
}

fn chip_style(selected: bool) -> ButtonStyle {
    if selected {
        ButtonStyle {
            font_size: 13.0,
            ..modal::primary_style()
        }
    } else {
        theme::button()
    }
}

/// Single-choice buttons that wrap to the next row; the highlight follows the choice in place.
fn chips(
    ui: &mut Ui,
    labels: Vec<&'static str>,
    selected: usize,
    max_width: f32,
    on_pick: impl Fn(&mut Ui, usize) + 'static,
) {
    let handles: Rc<RefCell<Vec<ButtonHandle>>> = Rc::default();
    let on_pick = Rc::new(on_pick);
    let widths: Vec<f32> = labels
        .iter()
        .map(|name| ui.text_width(name, 13.0, Font::Default).unwrap_or(80.0) + 32.0)
        .collect();
    let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
    let mut used = 0.0;
    for (index, width) in widths.iter().enumerate() {
        if used > 0.0 && used + width > max_width {
            rows.push(Vec::new());
            used = 0.0;
        }
        rows.last_mut().expect("a row exists").push(index);
        used += width + 8.0;
    }
    ui.stack(
        StackLayout::vertical(Size::Auto, Size::Auto).gap(8.0),
        |ui| {
            for row in rows {
                ui.stack(
                    StackLayout::horizontal(Size::Auto, Size::Auto).gap(8.0),
                    |ui| {
                        for index in row {
                            let (all, pick) = (handles.clone(), on_pick.clone());
                            let button = Button::new(labels[index], widths[index], 34.0)
                                .style(chip_style(index == selected))
                                .on_click(move |ui| {
                                    for (position, handle) in all.borrow().iter().enumerate() {
                                        handle.set_style(ui, chip_style(position == index));
                                    }
                                    pick(ui, index);
                                })
                                .build(ui);
                            handles.borrow_mut().push(button);
                        }
                    },
                );
            }
        },
    );
}

fn cache_slider(ui: &mut Ui, wizard: &Wizard, gib: f64, width: f32, infinite: &'static str) {
    let span = INFINITE_CACHE_SIZE_GIB - MIN_CACHE_SIZE_GIB;
    let describe = move |gib: f64| {
        if gib >= INFINITE_CACHE_SIZE_GIB {
            infinite.to_owned()
        } else {
            let text = format!("{gib:.2}");
            format!("{} GiB", text.trim_end_matches('0').trim_end_matches('.'))
        }
    };
    let caption = label(ui, &describe(normalize_cache_size_gib(gib)), 12.0, false);
    let wizard = wizard.clone();
    Slider::new((width - 40.0).clamp(80.0, 360.0))
        .value(((normalize_cache_size_gib(gib) - MIN_CACHE_SIZE_GIB) / span) as f32)
        .style(SliderStyle {
            track: theme::border(),
            fill: theme::accent(),
            knob: theme::foreground(),
            ..SliderStyle::default()
        })
        .on_change(move |ui, value| {
            let gib = (MIN_CACHE_SIZE_GIB + f64::from(value) * span) / 0.25;
            let gib = normalize_cache_size_gib(gib.round() * 0.25);
            wizard.edit(|draft| draft.cache_size_gib = gib);
            Text::set_text(ui, caption, &describe(gib));
        })
        .build(ui);
}

fn panel(ui: &mut Ui, padding: f32, body: impl FnOnce(&mut Ui)) {
    let frame = ui.frame(
        Frame::new(Size::Fill, Size::Auto, theme::surface())
            .border(1.0, theme::border())
            .radius(10),
    );
    ui.child_of(frame, |ui| {
        ui.stack(
            StackLayout::vertical(Size::Fill, Size::Auto)
                .padding(padding)
                .gap(8.0),
            body,
        );
    });
}

fn eyebrow(ui: &mut Ui, text: &str) {
    styled_label(ui, text, 11.0, true, theme::accent());
}

fn small(ui: &mut Ui, text: &str) {
    styled_text_block(ui, text, 12.0, |text| text.color(theme::muted()));
}

fn label(ui: &mut Ui, text: &str, size: f32, bold: bool) -> NodeId {
    styled_label(ui, text, size, bold, theme::muted())
}

fn styled_label(
    ui: &mut Ui,
    text: &str,
    size: f32,
    bold: bool,
    color: yoru::utils::Color,
) -> NodeId {
    let mut line = theme::text(text)
        .font_size(size)
        .color(color)
        .width(Size::Auto)
        .wrap(yoru::utils::Wrap::None)
        .selectable(false);
    if bold {
        line = line.bold();
    }
    line.build(ui)
}

fn section(ui: &mut Ui, text: &str) {
    styled_text_block(ui, text, 14.0, |text| text.bold());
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
        let store = SettingsStore::at(path.join("settings.toml"));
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
