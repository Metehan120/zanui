use crate::frontend::data::entry_page;
use crate::frontend::i18n::tr;
use crate::frontend::widgets::button as feedback_button;
use crate::frontend::widgets::menu_button;
use eframe::egui::{self, RichText, vec2};
use std::collections::HashSet;
use zanui::backend::library::{Entry, Library};

use super::{CollectionAction, widgets::custom_list_row};
use crate::frontend::{
    ACCENT, BORDER, GOLD, MUTED, SURFACE, TEXT,
    images::Images,
    primary,
    title_match::TitleQuery,
    widgets::{
        self, Icon, action, confirmation, contextual_panel, eyebrow, icon_button, secondary,
    },
};

#[derive(Default)]
pub(super) struct ListUi {
    selected: Option<u64>,
    dialog: Option<Dialog>,
    adding: bool,
    query: String,
    visible_body: Option<(u64, bool)>,
    title_cache: Option<TitleCache>,
}

struct TitleCache {
    list: u64,
    query: String,
    indices: Vec<usize>,
    entries: usize,
    members: usize,
}

enum Dialog {
    Name {
        target: Option<u64>,
        name: String,
        error: Option<String>,
    },
    Delete {
        id: u64,
        name: String,
    },
}

impl ListUi {
    pub(super) fn invalidate_title_cache(&mut self) {
        self.title_cache = None;
    }

    fn matching_titles(&mut self, id: u64, library: &Library, members: &HashSet<u32>) -> &[usize] {
        if !self.title_cache.as_ref().is_some_and(|cache| {
            cache.list == id
                && cache.query == self.query
                && cache.entries == library.entries.len()
                && cache.members == members.len()
        }) {
            let query = TitleQuery::new(&self.query);
            let mut matches: Vec<_> = library
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| !members.contains(&entry.media_id))
                .filter_map(|(index, entry)| Some((query.entry_rank(entry)?, index)))
                .collect();
            matches.sort_unstable();
            self.title_cache = Some(TitleCache {
                list: id,
                query: self.query.clone(),
                indices: matches
                    .into_iter()
                    .take(21)
                    .map(|(_, index)| index)
                    .collect(),
                entries: library.entries.len(),
                members: members.len(),
            });
        }
        &self.title_cache.as_ref().unwrap().indices
    }

    fn new_list(&mut self) {
        self.dialog = Some(Dialog::Name {
            target: None,
            name: String::new(),
            error: None,
        });
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        library: &mut Library,
        images: &mut Images,
    ) -> CollectionAction {
        let mut result = CollectionAction::default();
        if self
            .selected
            .is_none_or(|id| !library.custom_lists.iter().any(|list| list.id == id))
        {
            self.selected = library.custom_lists.first().map(|list| list.id);
            self.adding = false;
        }
        ui.push_id("my-lists", |ui| {
            let width = ui.available_width();
            ui.allocate_ui_with_layout(
                vec2(width, 0.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    ui.set_max_width(width);
                    if library.custom_lists.is_empty() {
                        self.empty_collection(ui);
                    } else if width >= 690.0 {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 16.0;
                            ui.allocate_ui_with_layout(
                                vec2(210.0, 0.0),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| self.navigator(ui, library),
                            );
                            ui.allocate_ui_with_layout(
                                vec2(width - 226.0, 0.0),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| self.contents(ui, library, images, &mut result),
                            );
                        });
                    } else {
                        self.navigator(ui, library);
                        ui.add_space(12.0);
                        self.contents(ui, library, images, &mut result);
                    }
                },
            );
            self.show_dialog(ui.ctx(), library, &mut result);
        });
        result
    }

    fn empty_collection(&mut self, ui: &mut egui::Ui) {
        contextual_panel(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            eyebrow(ui, tr!(your_lists));
            ui.add_space(8.0);
            ui.heading(RichText::new(tr!(make_your_first_list)).size(23.0));
            ui.label(RichText::new(tr!(group_favorites_build_a_watch_order_or)).color(MUTED()));
            ui.add_space(14.0);
            if action(ui, Icon::Plus, tr!(new_list), true).clicked() {
                self.new_list();
            }
        });
    }

    fn navigator(&mut self, ui: &mut egui::Ui, library: &Library) {
        widgets::toolbar_panel(ui).show(ui, |ui| {
            let width = ui.available_width();
            ui.set_min_width(width);
            let (header, _) = ui.allocate_exact_size(vec2(width, 36.0), egui::Sense::hover());
            let button = egui::Rect::from_min_size(
                egui::pos2(header.right() - 36.0, header.top()),
                vec2(36.0, 36.0),
            );
            let mut controls = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("list-tools")
                    .max_rect(button),
            );
            if icon_button(&mut controls, Icon::Plus, tr!(new_list)).clicked() {
                self.new_list();
            }
            ui.painter().text(
                header.left_center(),
                egui::Align2::LEFT_CENTER,
                tr!(your_lists),
                egui::FontId::proportional(15.0),
                TEXT(),
            );
            ui.add_space(8.0);
            widgets::divider(ui);
            ui.add_space(7.0);
            for list in &library.custom_lists {
                ui.push_id(list.id, |ui| {
                    if navigator_row(
                        ui,
                        &list.name,
                        list.media_ids.len(),
                        self.selected == Some(list.id),
                    )
                    .clicked()
                        && self.selected != Some(list.id)
                    {
                        self.selected = Some(list.id);
                        self.adding = false;
                        self.query.clear();
                    }
                });
            }
        });
    }

    fn contents(
        &mut self,
        ui: &mut egui::Ui,
        library: &mut Library,
        images: &mut Images,
        result: &mut CollectionAction,
    ) {
        let Some(list) = library
            .custom_lists
            .iter()
            .find(|list| Some(list.id) == self.selected)
        else {
            return;
        };
        let id = list.id;
        let members: HashSet<_> = list.media_ids.iter().copied().collect();
        let mut change = None;
        contextual_panel(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            eyebrow(
                ui,
                &format!(
                    "{} {} · Local list",
                    members.len(),
                    if members.len() == 1 {
                        "title"
                    } else {
                        "titles"
                    }
                ),
            );
            ui.add_space(6.0);
            widgets::clamped_heading(ui, &list.name, 26.0, 2).on_hover_text(&list.name);
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                if (self.adding || !members.is_empty())
                    && action(
                        ui,
                        if self.adding { Icon::Left } else { Icon::Plus },
                        if self.adding {
                            tr!(done)
                        } else {
                            tr!(add_titles)
                        },
                        !self.adding,
                    )
                    .clicked()
                {
                    self.adding = !self.adding;
                    self.query.clear();
                }
                if !self.adding {
                    menu_button(ui, tr!(manage_list), |ui| {
                        if feedback_button(ui, tr!(rename)).clicked() {
                            self.dialog = Some(Dialog::Name {
                                target: Some(id),
                                name: list.name.clone(),
                                error: None,
                            });
                            ui.close();
                        }
                        if feedback_button(ui, tr!(delete_list)).clicked() {
                            self.dialog = Some(Dialog::Delete {
                                id,
                                name: list.name.clone(),
                            });
                            ui.close();
                        }
                    });
                }
            });
            ui.add_space(12.0);
            widgets::divider(ui);
            ui.add_space(10.0);
            let body = (id, self.adding);
            let changed = self
                .visible_body
                .replace(body)
                .is_some_and(|old| old != body);
            let opacity = body_opacity(ui.ctx(), ui.make_persistent_id("list-body"), changed);
            ui.multiply_opacity(opacity);
            if self.adding {
                ui.add_sized(
                    [ui.available_width().min(520.0), 36.0],
                    egui::TextEdit::singleline(&mut self.query).hint_text(tr!(search_your_library)),
                );
                ui.add_space(12.0);
                let indices = self.matching_titles(id, library, &members);
                if indices.is_empty() {
                    ui.label(
                        RichText::new(tr!(no_available_titles_match_this_search)).color(MUTED()),
                    );
                }
                for &index in indices.iter().take(20) {
                    let entry = &library.entries[index];
                    if render_row(ui, images, entry, true, result) {
                        change = Some((entry.media_id, true));
                    }
                }
                if indices.len() > 20 {
                    ui.label(
                        RichText::new(tr!(showing_the_first_20_matches_search_to))
                            .small()
                            .color(MUTED()),
                    );
                }
            } else if members.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(tr!(nothing_in_this_list_yet))
                        .size(18.0)
                        .strong(),
                );
                ui.label(RichText::new(tr!(add_anime_or_manga_you_already_have)).color(MUTED()));
                ui.add_space(12.0);
                if action(ui, Icon::Plus, tr!(browse_library_titles), true).clicked() {
                    self.adding = true;
                }
            } else {
                for entry in library
                    .entries
                    .iter()
                    .filter(|entry| members.contains(&entry.media_id))
                {
                    if render_row(ui, images, entry, false, result) {
                        change = Some((entry.media_id, false));
                    }
                }
            }
        });
        if let Some((media_id, member)) = change {
            if library.set_custom_list_membership(id, media_id, member) {
                self.invalidate_title_cache();
                result.local_changed = true;
            }
        }
    }

    fn show_dialog(
        &mut self,
        ctx: &egui::Context,
        library: &mut Library,
        result: &mut CollectionAction,
    ) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        let modal =
            confirmation::show(
                ctx,
                egui::Id::unique("custom-list-dialog"),
                |ui, width| match dialog {
                    Dialog::Name {
                        target,
                        name,
                        error,
                    } => {
                        eyebrow(ui, tr!(my_lists));
                        ui.heading(if target.is_some() {
                            tr!(rename_list)
                        } else {
                            tr!(new_list)
                        });
                        ui.add_space(10.0);
                        let first = ui.memory(|memory| memory.focused().is_none());
                        let field = ui.add_sized(
                            [width, 36.0],
                            egui::TextEdit::singleline(name)
                                .hint_text(tr!(list_name))
                                .char_limit(80),
                        );
                        if first && !ui.is_sizing_pass() {
                            field.request_focus();
                        }
                        if let Some(error) = error {
                            ui.colored_label(GOLD(), error.as_str());
                        }
                        confirmation::actions(ui, 12.0, |ui| {
                            let save = (field.lost_focus()
                                && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                                || primary(
                                    ui,
                                    if target.is_some() {
                                        tr!(save_name)
                                    } else {
                                        tr!(create_list)
                                    },
                                )
                                .clicked();
                            (save, secondary(ui, tr!(cancel)).clicked())
                        })
                    }
                    Dialog::Delete { name, .. } => {
                        eyebrow(ui, tr!(my_lists));
                        ui.heading(tr!(custom_lists_delete_list));
                        ui.label(format!(
                            "“{name}” will be deleted. Its titles will stay in your library."
                        ));
                        confirmation::actions(ui, 12.0, |ui| {
                            (
                                secondary(ui, tr!(custom_lists_delete_list_2)).clicked(),
                                primary(ui, tr!(keep_list)).clicked(),
                            )
                        })
                    }
                },
            );
        let (apply, cancel) = modal.inner;
        if cancel || modal.should_close() {
            self.dialog = None;
        } else if apply {
            match dialog {
                Dialog::Name {
                    target,
                    name,
                    error,
                } => {
                    let saved = match *target {
                        Some(id) => library.rename_custom_list(id, name).map(|()| id),
                        None => library.create_custom_list(name),
                    };
                    match saved {
                        Ok(id) => {
                            self.selected = Some(id);
                            self.adding = false;
                            self.dialog = None;
                            result.local_changed = true;
                        }
                        Err(reason) => *error = Some(reason),
                    }
                }
                Dialog::Delete { id, .. } => {
                    result.local_changed |= library.remove_custom_list(*id);
                    self.selected = None;
                    self.adding = false;
                    self.dialog = None;
                }
            }
        }
    }
}

fn body_opacity(ctx: &egui::Context, id: egui::Id, changed: bool) -> f32 {
    if changed && !widgets::reduced_motion(ctx) {
        ctx.animate_bool_with_time(id, false, 0.0);
    }
    let progress = widgets::animate_bool(ctx, id, true, 0.18);
    0.68 + 0.32 * progress
}

fn navigator_row(ui: &mut egui::Ui, name: &str, count: usize, selected: bool) -> egui::Response {
    let response = ui
        .add_sized(
            [ui.available_width(), 38.0],
            egui::Button::new("").frame(false).selected(selected),
        )
        .on_hover_text(format!(
            "{name} · {count} {}",
            if count == 1 { "title" } else { "titles" }
        ))
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), name));
    if ui.is_rect_visible(response.rect) {
        let rect = response.rect;
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
        let selection =
            widgets::animate_bool(ui.ctx(), response.id.with("selection"), selected, 0.18);
        let hover = widgets::animate_bool(
            ui.ctx(),
            response.id.with("hover"),
            response.hovered(),
            0.12,
        );
        let emphasis = selection.max(hover * 0.46);
        let focused = response.has_focus();
        if emphasis > 0.0 || focused {
            painter.rect(
                rect,
                8,
                ACCENT().gamma_multiply(0.13 * emphasis),
                egui::Stroke::new(
                    1.0,
                    if focused {
                        ACCENT()
                    } else {
                        BORDER().gamma_multiply(emphasis)
                    },
                ),
                egui::StrokeKind::Inside,
            );
        }
        if selection > 0.0 {
            painter.rect_filled(
                egui::Rect::from_center_size(rect.left_center() + vec2(3.0, 0.0), vec2(2.0, 16.0)),
                1,
                ACCENT().gamma_multiply(selection),
            );
        }
        let count = painter.layout_no_wrap(
            count.to_string(),
            egui::FontId::proportional(11.0),
            MUTED().lerp_to_gamma(ACCENT(), selection),
        );
        let badge = egui::Rect::from_center_size(
            egui::pos2(rect.right() - 20.0, rect.center().y),
            vec2((count.size().x + 10.0).max(22.0), 20.0),
        );
        painter.rect_filled(
            badge,
            6,
            SURFACE().lerp_to_gamma(ACCENT().gamma_multiply(0.12), selection),
        );
        let count_pos = badge.center() - count.size() * 0.5;
        painter.galley(count_pos, count, MUTED());
        let mut job = egui::text::LayoutJob::simple(
            name.to_owned(),
            egui::FontId::proportional(13.0),
            TEXT().lerp_to_gamma(ACCENT(), selection),
            (badge.left() - rect.left() - 21.0).max(1.0),
        );
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        job.wrap.overflow_character = Some('…');
        let label = painter.layout_job(job);
        let label_pos = egui::pos2(rect.left() + 12.0, rect.center().y - label.size().y / 2.0);
        painter.galley(label_pos, label, TEXT());
    }
    response
}

fn render_row(
    ui: &mut egui::Ui,
    images: &mut Images,
    entry: &Entry,
    adding: bool,
    result: &mut CollectionAction,
) -> bool {
    ui.push_id((adding, entry.media_id), |ui| {
        let (open, change) = custom_list_row(ui, images, entry, adding);
        if open {
            result.open = Some(entry_page(entry));
        }
        ui.add_space(4.0);
        change
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::{Zanui, configure_style, tests::run_ui};
    use std::sync::Arc;
    use zanui::backend::cache::AnimePage;

    #[test]
    fn body_fade_settles_and_respects_reduced_motion() {
        let ctx = egui::Context::default();
        let id = egui::Id::unique("test-list-body");
        for (time, changed, reduced) in [
            (0.0, false, false),
            (0.016, true, false),
            (0.35, false, false),
            (0.37, true, true),
        ] {
            let mut opacity = 0.0;
            crate::frontend::tests::run_pass(
                &ctx,
                egui::RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |ctx| {
                    ctx.data_mut(|data| {
                        data.insert_temp(egui::Id::unique("zanui-reduced-motion"), reduced)
                    });
                    opacity = body_opacity(ctx, id, changed);
                },
            );
            if changed && !reduced {
                assert!(
                    (0.68..1.0).contains(&opacity),
                    "unexpected entrance opacity: {opacity}"
                );
            } else {
                assert_eq!(opacity, 1.0);
            }
        }
    }

    #[test]
    fn row_actions_stay_at_the_right_edge_for_short_and_long_titles() {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let mut app = Zanui::empty(runtime);
        app.images.set_paused(true);
        for (title, adding) in [
            ("A short title", true),
            (
                "A deliberately long anime title that must not move the membership action",
                false,
            ),
        ] {
            let ctx = egui::Context::default();
            configure_style(&ctx);
            let mut library = Library::default();
            library.add(&AnimePage {
                id: 1,
                title: title.into(),
                ..Default::default()
            });
            let entry = library.entry(1).unwrap();
            let mut pos = egui::Pos2::ZERO;
            let mut clicked = false;
            let mut render = |events| {
                run_ui(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(420.0, 200.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        pos = ui.next_widget_position() + vec2(ui.available_width() - 28.0, 36.0);
                        let (open, changed) = custom_list_row(ui, &mut app.images, entry, adding);
                        assert!(!open);
                        clicked |= changed;
                    },
                );
                pos
            };
            render(vec![]);
            let pointer = render(vec![]);
            for pressed in [true, false] {
                render(vec![
                    egui::Event::PointerMoved(pointer),
                    egui::Event::PointerButton {
                        pos: pointer,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
            assert!(clicked, "right-edge action did not respond for {title}");
        }
    }

    #[test]
    fn my_lists_and_picker_fit_wide_and_narrow_windows() {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let mut app = Zanui::empty(runtime);
        app.images.set_paused(true);
        let mut library = Library::default();
        let list = library
            .create_custom_list("A deliberately long name for a custom anime and manga list")
            .unwrap();
        for id in [1, 2] {
            library.add(&AnimePage { id, title: "A deliberately long library title that should not push the row action out of the pane".into(), ..Default::default() });
        }
        library.set_custom_list_membership(list, 1, true);
        for width in [320.0, 1280.0] {
            let ctx = egui::Context::default();
            configure_style(&ctx);
            for adding in [false, true] {
                let mut state = ListUi {
                    selected: Some(list),
                    adding,
                    ..Default::default()
                };
                for _ in 0..2 {
                    run_ui(
                        &ctx,
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                vec2(width, 700.0),
                            )),
                            ..Default::default()
                        },
                        |ui| {
                            let right = ui.max_rect().right();
                            let result = state.show(ui, &mut library, &mut app.images);
                            assert!(!result.local_changed);
                            assert!(
                                (ui.min_rect().right() - right).abs() <= 1.0,
                                "My Lists should reach the right edge at {width}px (adding: {adding}): {:?}, expected right edge {right}",
                                ui.min_rect()
                            );
                        },
                    );
                }
            }
        }
    }
}
