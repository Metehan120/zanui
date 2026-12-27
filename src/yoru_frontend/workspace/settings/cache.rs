use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use yoru::{
    NodeId, Ui, layout::StackLayout, raw_elements::frame::Frame, utils::Size,
    widgets::ScrollAreaHandle,
};
use zanui::backend::{
    cache::{ANIME_PAGE_CACHE, ClearScope, storage::APP_STORAGE},
    settings::{
        DEFAULT_CACHE_SIZE_GIB, INFINITE_CACHE_BYTES, INFINITE_CACHE_SIZE_GIB, MIN_CACHE_SIZE_GIB,
        SettingsStore, cache_size_bytes, normalize_cache_size_gib,
    },
};

use super::{
    Context, FIELD_WIDTH, Range, action, button, divider, number_and_unit, row, setting_row,
    slider, summary,
};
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

fn parse(text: &str) -> Option<f64> {
    if text.trim().to_lowercase() == tr("cache_size_infinite").to_lowercase() {
        return Some(INFINITE_CACHE_SIZE_GIB);
    }
    let (number, unit) = number_and_unit(text)?;
    let gib = match unit.as_str() {
        "" | "g" | "gb" | "gib" => number,
        "m" | "mb" | "mib" => number / 1024.0,
        _ => return None,
    };
    // As many digits as `describe` shows.
    Some(normalize_cache_size_gib((gib * 100.0).round() / 100.0))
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
        StackLayout::vertical(Size::Fill, Size::Auto).gap(12.0),
        |_| {},
    );
    let draft = saved_limit(cx);
    let section = Section {
        cx: cx.clone(),
        area,
        root,
        state: Rc::default(),
        draft: Rc::new(Cell::new(draft)),
    };
    section.draw(ui);
    section.inspect(ui);
}

fn saved_limit(cx: &Context) -> f64 {
    normalize_cache_size_gib(cx.settings.borrow().cache_size_gib)
}

impl Section {
    fn say(&self, ui: &mut Ui, message: impl Into<String>) {
        self.state.borrow_mut().status = message.into();
        self.draw(ui);
    }

    fn draw(&self, ui: &mut Ui) {
        ui.clear_children(self.root);
        ui.child_of(self.root, |ui| {
            let usage = self.state.borrow().usage;
            match usage {
                Some(usage) => show_usage(ui, usage),
                None => small(ui, tr("cache_checking")),
            }
            self.buttons(ui);
            let status = self.state.borrow().status.clone();
            if !status.is_empty() {
                small(ui, &status);
            }
            styled_text_block(
                ui,
                tr("your_library_notes_scores_and_favorites_will"),
                12.0,
                |text| text.color(theme::accent()),
            );
            divider(ui);
            self.limit(ui);
            divider(ui);
            // Without a file, the cache is in memory.
            if usage.is_none_or(|usage| usage.file.is_some()) {
                let section = self.clone();
                setting_row(
                    ui,
                    tr("cache_compact_title"),
                    tr("cache_compact_hint"),
                    |ui| {
                        action(ui, tr("cache_compact"), FIELD_WIDTH, move |ui| {
                            section.compact(ui)
                        });
                    },
                );
                divider(ui);
            }
            let section = self.clone();
            button(ui, tr("refresh_storage_details"), move |ui| {
                let shown = !section.state.borrow().details;
                section.state.borrow_mut().details = shown;
                section.draw(ui);
            });
            if self.state.borrow().details {
                small(ui, tr("cache_note"));
                small(ui, tr("cache_details"));
            }
        });
    }

    /// The size slider. Lowering the limit can drop cached data, so it waits for Apply.
    fn limit(&self, ui: &mut Ui) {
        fn span() -> f64 {
            INFINITE_CACHE_SIZE_GIB - MIN_CACHE_SIZE_GIB
        }
        setting_row(
            ui,
            tr("maximum_cached_data_size"),
            tr("cache_size_limit_hint"),
            |ui| {
                let apply = Rc::new(Cell::new(None));
                let (draft, target, cx) = (self.draft.clone(), apply.clone(), self.cx.clone());
                let changed = move |gib| gib != saved_limit(&cx);
                let differs = changed(self.draft.get());
                slider(
                    ui,
                    Range {
                        // Squared, as most limits are at the small end.
                        fraction: |gib: f64| ((gib - MIN_CACHE_SIZE_GIB) / span()).sqrt() as f32,
                        value: |fraction| {
                            let fraction = f64::from(fraction);
                            let gib = MIN_CACHE_SIZE_GIB + fraction * fraction * span();
                            normalize_cache_size_gib((gib / 0.25).round() * 0.25)
                        },
                        describe,
                        parse: Some(parse),
                        default: DEFAULT_CACHE_SIZE_GIB as f64,
                    },
                    self.draft.get(),
                    move |ui, gib| {
                        draft.set(gib);
                        if let Some(apply) = target.get()
                            && let Some(mut slot) = ui.stack_mut(apply)
                        {
                            slot.visible = changed(gib);
                        }
                    },
                );
                let section = self.clone();
                apply.set(Some(ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).visible(differs),
                    |ui| {
                        modal::primary(tr("apply_cache_limit"), FIELD_WIDTH)
                            .on_click(move |ui| section.apply(ui))
                            .build(ui);
                    },
                )));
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
                    SettingsStore::open()?.update(|settings| {
                        settings.cache_size_gib = gib;
                        Ok(())
                    })
                })
                .await
                .map_err(|error| error.to_string())?
            },
            move |ui, result| {
                section.state.borrow_mut().busy = false;
                match result {
                    Ok(()) => {
                        section.cx.settings.borrow_mut().cache_size_gib = gib;
                        section.say(ui, tr("cache_limit_set").replace("{limit}", &describe(gib)));
                        section.inspect(ui);
                    }
                    Err(error) => section.say(ui, error),
                }
            },
        );
    }

    fn compact(&self, ui: &mut Ui) {
        if std::mem::replace(&mut self.state.borrow_mut().busy, true) {
            return;
        }
        self.say(ui, tr("cache_compacting"));
        let section = self.clone();
        self.cx.task(
            ui,
            self.area.root,
            async {
                tokio::task::spawn_blocking(|| {
                    APP_STORAGE.compact().map_err(|error| error.to_string())
                })
                .await
                .map_err(|error| error.to_string())?
            },
            move |ui, result| {
                section.state.borrow_mut().busy = false;
                let message = match result {
                    Ok(freed) if freed as f64 >= 0.05 * MIB => tr("cache_compacted")
                        .replace("{mib}", &format!("{:.1}", freed as f64 / MIB)),
                    Ok(_) => tr("cache_compact_nothing").into(),
                    Err(error) => error,
                };
                section.say(ui, message);
                section.inspect(ui);
            },
        );
    }

    fn buttons(&self, ui: &mut Ui) {
        row(ui, |ui| {
            for (caption, scope, description) in [
                (
                    tr("clear_images"),
                    ClearScope::Images,
                    tr("cache_images_desc"),
                ),
                (
                    tr("clear_metadata"),
                    ClearScope::Metadata,
                    tr("cache_metadata_desc"),
                ),
                (tr("clear_all_cache"), ClearScope::All, tr("cache_all_desc")),
            ] {
                let section = self.clone();
                button(ui, caption, move |ui| {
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
        let dialog = self.cx.modals.show_wide(
            ui,
            &tr("cache_clear_title").replace("{what}", description),
            440.0,
            300.0,
        );
        dialog.body.add(ui, |ui| {
            summary(ui, tr("cache_clear_body"));
        });
        let section = self.clone();
        ui.child_of(dialog.footer, |ui| {
            row(ui, |ui| {
                let host = section.cx.modals.clone();
                let run = section.clone();
                modal::danger(tr("clear"), 120.0)
                    .on_click(move |ui| {
                        host.close(ui);
                        run.clear(ui, scope, description);
                    })
                    .build(ui);
                let host = section.cx.modals.clone();
                modal::cancel(ui, move |ui| host.close(ui));
            });
        });
    }

    fn clear(&self, ui: &mut Ui, scope: ClearScope, description: &'static str) {
        if std::mem::replace(&mut self.state.borrow_mut().busy, true) {
            return;
        }
        self.say(ui, tr("cache_clearing").replace("{what}", description));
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
                    result.map_or_else(
                        |error| error,
                        |()| tr("cache_cleared").replace("{what}", description),
                    ),
                );
                section.inspect(ui);
            },
        );
    }
}

fn show_usage(ui: &mut Ui, usage: Usage) {
    {
        row(ui, |ui| {
            theme::text(
                &tr("cache_cached_mib")
                    .replace("{mib}", &format!("{:.1}", usage.payload as f64 / MIB)),
            )
            .font_size(18.0)
            .bold()
            .width(Size::Auto)
            .selectable(false)
            .build(ui);
            let detail = match (usage.file, usage.limit) {
                (Some(file), Some(INFINITE_CACHE_BYTES)) => tr("cache_size_infinite_usage")
                    .replace("{mib}", &format!("{:.1}", file as f64 / MIB)),
                (Some(file), Some(limit)) => tr("cache_on_disk")
                    .replace("{file}", &format!("{:.1}", file as f64 / MIB))
                    .replace("{limit}", &format!("{:.0}", limit as f64 / MIB)),
                _ => tr("cache_memory_fallback").into(),
            };
            small(ui, &detail);
        });
        if usage.limit != Some(INFINITE_CACHE_BYTES) {
            let limit = usage.limit.unwrap_or(256 * 1024 * 1024).max(1);
            let fraction = (usage.payload as f64 / limit as f64).clamp(0.0, 1.0) as f32;
            let track = ui.frame(Frame::new(Size::Fill, Size::Px(4.0), theme::border()).radius(2));
            let mut fill = track;
            ui.child_of(track, |ui| {
                fill =
                    ui.frame(Frame::new(Size::Px(1.0), Size::Px(4.0), theme::accent()).radius(2));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_cache_limits_are_read_and_limited() {
        for (text, gib) in [
            ("7", Some(7.0)),
            ("1,5 GiB", Some(1.5)),
            ("512 MiB", Some(0.5)),
            ("0", Some(MIN_CACHE_SIZE_GIB)),
            ("500", Some(INFINITE_CACHE_SIZE_GIB)),
            (tr("cache_size_infinite"), Some(INFINITE_CACHE_SIZE_GIB)),
            ("", None),
            ("lots", None),
        ] {
            assert_eq!(parse(text), gib, "{text}");
        }
    }
}
