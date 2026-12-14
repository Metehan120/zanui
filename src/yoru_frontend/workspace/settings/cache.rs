use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use yoru::{
    NodeId, Ui,
    layout::{Align, StackLayout},
    raw_elements::frame::Frame,
    utils::Size,
    widgets::{ScrollAreaHandle, Slider, SliderStyle, Text},
};
use zanui::backend::{
    cache::{ANIME_PAGE_CACHE, ClearScope, storage::APP_STORAGE},
    settings::{
        DEFAULT_CACHE_SIZE_GIB, INFINITE_CACHE_BYTES, INFINITE_CACHE_SIZE_GIB,
        MIN_CACHE_SIZE_GIB, SettingsStore, cache_size_bytes, normalize_cache_size_gib,
    },
};

use super::{Context, action, field_heading, row, summary};
use crate::yoru_frontend::{catalog::styled_text_block, i18n::tr, modal, theme};

const MIB: f64 = 1024.0 * 1024.0;

#[derive(Clone, Copy)]
struct Usage {
    payload: u64,
    file: Option<u64>,
    limit: Option<u64>,
}

fn describe(gib: f64) -> String {
    if gib >= INFINITE_CACHE_SIZE_GIB {
        tr("cache_size_infinite").to_owned()
    } else {
        let text = format!("{gib:.2}");
        format!("{} GiB", text.trim_end_matches('0').trim_end_matches('.'))
    }
}

fn small(ui: &mut Ui, text: &str) {
    // Wrapped text needs its height measured, or a long note is clipped to one line.
    styled_text_block(ui, text, 12.0, |text| text.color(theme::muted()));
}

/// What the section shows; every change redraws the whole section from this.
#[derive(Default)]
struct State {
    status: String,
    usage: Option<Usage>,
    details: bool,
    busy: bool,
}

#[derive(Clone)]
struct Section {
    cx: Context,
    area: ScrollAreaHandle,
    root: NodeId,
    state: Rc<RefCell<State>>,
    draft: Rc<Cell<f64>>,
}

pub(super) fn controls(ui: &mut Ui, cx: &Context, area: ScrollAreaHandle) {
    let root = ui.stack(
        StackLayout::vertical(Size::Fill, Size::Auto).gap(8.0),
        |_| {},
    );
    let draft = normalize_cache_size_gib(cx.settings.borrow().cache_size_gib);
    let section = Section {
        cx: cx.clone(),
        area,
        root,
        state: Rc::default(),
        draft: Rc::new(Cell::new(draft)),
    };
    section.draw(ui);
}

impl Section {
    fn say(&self, ui: &mut Ui, message: impl Into<String>) {
        self.state.borrow_mut().status = message.into();
        self.draw(ui);
    }

    fn draw(&self, ui: &mut Ui) {
        ui.clear_children(self.root);
        ui.child_of(self.root, |ui| {
            summary(ui, tr("keep_frequently_used_artwork_and_anime_data"));
            field_heading(ui, tr("maximum_cached_data_size"));
            self.limit(ui);
            small(ui, tr("cache_size_limit_hint"));
            let usage = self.state.borrow().usage;
            match usage {
                Some(usage) => show_usage(ui, usage),
                None => {
                    small(ui, tr("check_storage_usage_when_you_need_it"));
                }
            }
            self.buttons(ui);
            small(
                ui,
                "Images usually take up more cache space; clearing metadata typically has a smaller effect. The database file may not shrink immediately.",
            );
            styled_text_block(
                ui,
                tr("your_library_notes_scores_and_favorites_will"),
                12.0,
                |text| text.color(theme::accent()),
            );
            if self.state.borrow().details {
                small(
                    ui,
                    "Search results refresh after 15 minutes. Catalog feeds, anime details, characters and artwork refresh after 7 minutes 30 seconds. Cached content appears immediately, stays visible while refreshing, and is kept if an update fails. Refreshing does not renew the old record's timestamp. When cached data reaches the limit, all cached images are cleared rather than individual oldest records. Metadata reaching 25% of the limit clears both groups. Database overhead is not included in the cached data limit. Cleared pages are reused, so the file may not shrink. Already displayed artwork stays visible; missing cached artwork is downloaded again when needed.",
                );
            }
            let section = self.clone();
            action(ui, tr("refresh_storage_details"), 190.0, move |ui| {
                let shown = !section.state.borrow().details;
                section.state.borrow_mut().details = shown;
                section.draw(ui);
            });
            let status = self.state.borrow().status.clone();
            if !status.is_empty() {
                small(ui, &status);
            }
        });
    }

    /// The size slider with its value, Apply and Default.
    fn limit(&self, ui: &mut Ui) {
        let span = INFINITE_CACHE_SIZE_GIB - MIN_CACHE_SIZE_GIB;
        let position = |gib: f64| ((gib - MIN_CACHE_SIZE_GIB) / span) as f32;
        let current = self.draft.get();
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .gap(12.0)
                .align(Align::Center),
            |ui| {
                let value = theme::text(&describe(current))
                    .font_size(13.0)
                    .width(Size::Px(96.0))
                    .selectable(false)
                    .build(ui);
                let draft = self.draft.clone();
                let slider = Slider::new(260.0)
                    .value(position(current))
                    .style(SliderStyle {
                        track: theme::border(),
                        fill: theme::accent(),
                        knob: theme::foreground(),
                        ..SliderStyle::default()
                    })
                    .on_change(move |ui, fraction| {
                        let gib = MIN_CACHE_SIZE_GIB + f64::from(fraction) * span;
                        let gib = normalize_cache_size_gib((gib / 0.25).round() * 0.25);
                        draft.set(gib);
                        // Only the value changes while dragging, so the slider is not rebuilt under the pointer.
                        Text::set_text(ui, value, &describe(gib));
                    })
                    .build(ui);
                let _ = slider;
                let section = self.clone();
                action(ui, tr("apply_cache_limit"), 150.0, move |ui| section.apply(ui));
                let section = self.clone();
                action(ui, tr("default_5_gib"), 110.0, move |ui| {
                    section.draft.set(DEFAULT_CACHE_SIZE_GIB as f64);
                    section.draw(ui);
                });
            },
        );
    }

    fn apply(&self, ui: &mut Ui) {
        if std::mem::replace(&mut self.state.borrow_mut().busy, true) {
            return;
        }
        let gib = normalize_cache_size_gib(self.draft.get());
        self.say(ui, tr("applying_cache_limit"));
        let section = self.clone();
        self.cx.task(
            ui,
            self.area.root,
            async move {
                tokio::task::spawn_blocking(move || {
                    APP_STORAGE
                        .set_max_cache_bytes(cache_size_bytes(gib))
                        .map_err(|error| error.to_string())?;
                    let store = SettingsStore::open()?;
                    let mut settings = store.load()?;
                    settings.cache_size_gib = gib;
                    store.save(&settings)
                })
                .await
                .map_err(|error| error.to_string())?
            },
            move |ui, result| {
                section.state.borrow_mut().busy = false;
                match result {
                    Ok(()) => {
                        section.cx.settings.borrow_mut().cache_size_gib = gib;
                        section.say(ui, format!("Cache limit set to {}.", describe(gib)));
                    }
                    Err(error) => section.say(ui, error),
                }
            },
        );
    }

    fn buttons(&self, ui: &mut Ui) {
        row(ui, |ui| {
            let section = self.clone();
            action(ui, tr("inspect_cache_usage"), 168.0, move |ui| section.inspect(ui));
            for (caption, scope, description) in [
                (tr("clear_images"), ClearScope::Images, "cached images"),
                (tr("clear_metadata"), ClearScope::Metadata, "cached metadata"),
                (
                    tr("clear_all_cache"),
                    ClearScope::All,
                    "all cached images and metadata",
                ),
            ] {
                let section = self.clone();
                action(ui, caption, 132.0, move |ui| {
                    if !section.state.borrow().busy {
                        section.confirm(ui, scope, description);
                    }
                });
            }
        });
    }

    fn inspect(&self, ui: &mut Ui) {
        if std::mem::replace(&mut self.state.borrow_mut().busy, true) {
            return;
        }
        self.say(ui, "Checking cache usage…");
        let section = self.clone();
        self.cx.task(
            ui,
            self.area.root,
            async {
                tokio::task::spawn_blocking(|| {
                    let payload = APP_STORAGE
                        .size_bytes()
                        .map_err(|error| error.to_string())?;
                    let file = APP_STORAGE
                        .file_size_bytes()
                        .map_err(|error| error.to_string())?;
                    Ok::<_, String>(Usage {
                        payload,
                        file,
                        limit: APP_STORAGE.max_cache_bytes(),
                    })
                })
                .await
                .map_err(|error| error.to_string())?
            },
            move |ui, result| {
                {
                    let mut state = section.state.borrow_mut();
                    state.busy = false;
                    state.status.clear();
                    match result {
                        Ok(found) => state.usage = Some(found),
                        Err(error) => state.status = error,
                    }
                }
                section.draw(ui);
            },
        );
    }

    fn confirm(&self, ui: &mut Ui, scope: ClearScope, description: &'static str) {
        let dialog = self
            .cx
            .modals
            .show_wide(ui, &format!("Clear {description}?"), 440.0, 300.0);
        dialog.body.add(ui, |ui| {
            summary(
                ui,
                "Your library, notes, scores and favorites are not affected. Cached artwork and catalog data are downloaded again when needed.",
            );
        });
        let section = self.clone();
        ui.child_of(dialog.footer, |ui| {
            row(ui, |ui| {
                let host = section.cx.modals.clone();
                let run = section.clone();
                modal::danger("Clear", 120.0)
                    .on_click(move |ui| {
                        host.close(ui);
                        run.clear(ui, scope, description);
                    })
                    .build(ui);
                let host = section.cx.modals.clone();
                action(ui, "Cancel", 88.0, move |ui| host.close(ui));
            });
        });
    }

    fn clear(&self, ui: &mut Ui, scope: ClearScope, description: &'static str) {
        if std::mem::replace(&mut self.state.borrow_mut().busy, true) {
            return;
        }
        self.say(ui, format!("Clearing {description}…"));
        let section = self.clone();
        self.cx.task(
            ui,
            self.area.root,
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
                section.state.borrow_mut().busy = false;
                section.say(
                    ui,
                    result.map_or_else(|error| error, |()| format!("Cleared {description}.")),
                );
            },
        );
    }
}

fn show_usage(ui: &mut Ui, usage: Usage) {
    {
        row(ui, |ui| {
            theme::text(&format!("{:.1} MiB cached", usage.payload as f64 / MIB))
                .font_size(18.0)
                .bold()
                .width(Size::Px(150.0))
                .selectable(false)
                .build(ui);
            let detail = match (usage.file, usage.limit) {
                (Some(file), Some(INFINITE_CACHE_BYTES)) => tr("cache_size_infinite_usage")
                    .replace("{mib}", &format!("{:.1}", file as f64 / MIB)),
                (Some(file), Some(limit)) => format!(
                    "{:.1} MiB on disk · {:.0} MiB cached data limit",
                    file as f64 / MIB,
                    limit as f64 / MIB
                ),
                _ => "Memory fallback · 256 MiB cached data limit".into(),
            };
            small(ui, &detail);
        });
        if usage.limit != Some(INFINITE_CACHE_BYTES) {
            let limit = usage.limit.unwrap_or(256 * 1024 * 1024).max(1);
            let fraction = (usage.payload as f64 / limit as f64).clamp(0.0, 1.0) as f32;
            let track = ui.frame(Frame::new(Size::Fill, Size::Px(4.0), theme::border()).radius(2));
            let mut fill = track;
            ui.child_of(track, |ui| {
                fill = ui.frame(Frame::new(Size::Px(1.0), Size::Px(4.0), theme::accent()).radius(2));
            });
            ui.on_update(track, move |ui, track| {
                let Some(total) = ui.frame_mut(track).map(|frame| frame.geometry.size.x()) else {
                    return;
                };
                if let Some(mut frame) = ui.frame_mut(fill)
                    && (frame.geometry.size.x() - total * fraction).abs() > 0.5
                {
                    frame.geometry.set_px((total * fraction).max(1.0), 4.0);
                }
            });
        }
    }
}
