use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use yoru::{
    NodeId, Ui,
    layout::{GridLayout, StackLayout},
    utils::Size,
};
use zanui::backend::{
    anilist::RelationKind,
    cache::{AnimePage, MediaKind, SearchPage},
};

use super::super::{cards, format_name, home, kind_name, media_id, poster, title};
use super::{Context, PageTarget, Update, detail_hero, replace, section_note, slot};
use crate::yoru_frontend::{
    cancel, failure,
    i18n::tr,
    jumps::{Anchor, Jump},
    skeleton::Skeleton,
    theme,
};

const COLUMN: f32 = 380.0;
const MAX_CARD: f32 = 420.0;
const GAP: f32 = 16.0;
const KINDS: [RelationKind; 2] = [RelationKind::Prequel, RelationKind::Sequel];

#[derive(Default)]
struct ResultRow {
    data: Option<SearchPage>,
    busy: bool,
    error: Option<String>,
}

#[derive(Clone)]
struct Relations {
    cx: Context,
    destination: NodeId,
    requests: [NodeId; 2],
    source: u32,
    include_adult: bool,
    anchor: Anchor,
    has_banner: Rc<Cell<bool>>,
    rows: Rc<RefCell<[ResultRow; 2]>>,
}

pub(super) fn mount(
    ui: &mut Ui,
    cx: &Context,
    root: NodeId,
    anchor: Anchor,
    source: u32,
    include_adult: bool,
    has_banner: Rc<Cell<bool>>,
) {
    ui.child_of(root, |ui| {
        let view = Relations {
            cx: cx.clone(),
            requests: [slot(ui), slot(ui)],
            destination: slot(ui),
            source,
            include_adult,
            anchor,
            has_banner,
            rows: Default::default(),
        };
        for index in 0..KINDS.len() {
            view.load(ui, index);
        }
    });
}

impl Relations {
    fn load(&self, ui: &mut Ui, index: usize) {
        {
            let mut rows = self.rows.borrow_mut();
            let row = &mut rows[index];
            if row.busy {
                return;
            }
            row.busy = true;
            row.error = None;
        }
        self.draw(ui);
        let request = PageTarget::Related {
            id: self.source,
            kind: KINDS[index],
            include_adult: self.include_adult,
        };
        let view = self.clone();
        crate::yoru_frontend::catalog::cache_first(
            ui,
            &self.cx,
            self.requests[index],
            request.clone().cached(1, Vec::new()),
            request.fetch(1, false, Vec::new()),
            move |ui, update| {
                {
                    let mut rows = view.rows.borrow_mut();
                    let row = &mut rows[index];
                    match update {
                        Update::Preview(data) => row.data = Some(data),
                        Update::Finished(result) => {
                            row.busy = false;
                            match result {
                                Ok(data) => row.data = Some(data),
                                // What was saved is still there.
                                Err(error) if cancel::is(&error) && row.data.is_some() => (),
                                Err(error) => row.error = Some(error),
                            }
                        }
                    }
                }
                view.draw(ui);
            },
        );
    }

    fn draw(&self, ui: &mut Ui) {
        let rows = self.rows.borrow();
        let cards = rows
            .iter()
            .enumerate()
            .flat_map(|(kind, row)| {
                row.data
                    .iter()
                    .flat_map(|data| &data.items)
                    .filter(|page| {
                        media_id(page.id).is_some()
                            && (self.include_adult || page.is_adult != Some(true))
                    })
                    .map(move |page| (kind, page))
            })
            .collect::<Vec<_>>();
        let loading = rows.iter().any(|row| row.busy);
        if cards.is_empty() && !loading && rows.iter().all(|row| row.error.is_none()) {
            ui.clear_children(self.destination);
            self.cx.jumps.borrow_mut().remove(Jump::DetailRelations);
            return;
        }
        let no_cards = cards.is_empty();
        let anchor = self.anchor.clone();
        crate::yoru_frontend::jumps::register(
            ui,
            &self.cx,
            Jump::DetailRelations,
            self.destination,
            move |ui, _| anchor.reveal(ui),
        );
        replace(ui, self.destination, |ui| {
            detail_hero::spacer(ui, 2.0);
            detail_hero::divider(ui);
            detail_hero::section_heading(ui, tr("prequels_sequels"));
            if !cards.is_empty() {
                section_note(ui, tr("direct_story_connections_from_anilist"));
                let width = detail_hero::body_width(ui, self.has_banner.get());
                let (columns, used) = grid_size(width);
                let grid = ui.grid(
                    GridLayout::new(Size::Px(used), Size::Auto)
                        .columns(columns)
                        .gap(GAP),
                    |ui| {
                        for (kind, page) in cards {
                            card(ui, &self.cx, page, kind);
                        }
                    },
                );
                let banner = self.has_banner.clone();
                ui.on_update(grid, move |ui, grid| {
                    let (columns, used) = grid_size(detail_hero::body_width(ui, banner.get()));
                    if let Some(mut layout) = ui.grid_mut(grid)
                        && (layout.geometry.width != Size::Px(used)
                            || layout.columns_for(used) != columns)
                    {
                        layout.geometry.width = Size::Px(used);
                        layout.columns = columns;
                    }
                });
            }
            if loading && no_cards {
                let used = grid_size(detail_hero::body_width(ui, self.has_banner.get())).1;
                placeholder(ui, &self.cx, used.min(MAX_CARD));
            } else if loading {
                section_note(ui, tr("loading_story_connections"));
            }
            // One line for all of them, which asks again for each that failed.
            if let Some(error) = rows.iter().find_map(|row| row.error.as_ref()) {
                let failed: Vec<_> = (0..rows.len())
                    .filter(|&index| rows[index].error.is_some())
                    .collect();
                let view = self.clone();
                failure::note(ui, tr("story_connections_unavailable"), error, |ui| {
                    failure::retry(ui, false, move |ui| {
                        for &index in &failed {
                            view.load(ui, index);
                        }
                    })
                });
            }
        });
    }
}

fn grid_size(available: f32) -> (usize, f32) {
    let columns = ((available + GAP) / COLUMN).floor().max(1.0);
    let gap = (columns - 1.0) * GAP;
    let cell = ((available - gap) / columns).floor().clamp(1.0, MAX_CARD);
    (columns as usize, cell * columns + gap)
}

/// A connection card without its title.
fn placeholder(ui: &mut Ui, cx: &Context, width: f32) {
    let mut skeleton = Skeleton::default();
    let panel = ui.frame(crate::yoru_frontend::page::card(
        Size::Px(width),
        Size::Auto,
    ));
    ui.child_of(panel, |ui| {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .padding(12.0)
                .gap(12.0),
            |ui| {
                skeleton.block(ui, Size::Px(72.0), 103.0, 10);
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(10.0),
                    |ui| {
                        for percent in [25.0, 80.0, 40.0] {
                            skeleton.block(ui, Size::Percent(percent), 10.0, 3);
                        }
                    },
                );
            },
        );
    });
    skeleton.pulse(ui, panel, &cx.settings, |_| true);
}

fn card(ui: &mut Ui, cx: &Context, page: &AnimePage, kind: usize) {
    let panel = ui.frame(crate::yoru_frontend::page::card(Size::Fill, Size::Auto));
    if let Some(id) = media_id(page.id) {
        home::open_on_click(ui, panel, cx, id);
        crate::yoru_frontend::motion::poster_hover(ui, panel, &cx.settings);
        cards::install_context_menu(ui, cx, panel, page);
    }
    ui.child_of(panel, |ui| {
        ui.stack(
            StackLayout::horizontal(Size::Fill, Size::Auto)
                .padding(12.0)
                .gap(12.0),
            |ui| {
                let art = poster(ui, cx, page.image.as_deref(), 72.0, 103.0);
                if let Some(mut frame) = ui.frame_mut(art) {
                    frame.style.radius = yoru::utils::Corners::from(theme::radius(10));
                }
                cards::adult_badge(ui, art, page);
                ui.stack(
                    StackLayout::vertical(Size::Fill, Size::Auto).gap(5.0),
                    |ui| {
                        theme::text(if kind == 0 {
                            tr("relations_prequel")
                        } else {
                            tr("relations_sequel")
                        })
                        .font_size(10.0)
                        .color(theme::accent())
                        .bold()
                        .selectable(false)
                        .build(ui);
                        theme::text(title(page, cx.settings.borrow().title_language))
                            .font_size(14.0)
                            .height(Size::Px(53.0))
                            .max_lines(3)
                            .ellipsis()
                            .selectable(false)
                            .build(ui);
                        let format = page.format.map_or_else(|| kind_name(page), format_name);
                        let metadata = page
                            .season_year
                            .filter(|_| page.media_type != Some(MediaKind::Manga))
                            .map_or_else(|| format.to_owned(), |year| format!("{format} · {year}"));
                        theme::text(&metadata)
                            .font_size(11.0)
                            .color(theme::muted())
                            .selectable(false)
                            .build(ui);
                    },
                );
            },
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_cards_follow_the_legacy_column_threshold_and_width_cap() {
        assert_eq!(grid_size(370.0), (1, 370.0));
        assert_eq!(grid_size(743.0), (1, 420.0));
        assert_eq!(grid_size(744.0), (2, 744.0));
        assert_eq!(grid_size(1100.0), (2, 856.0));
    }
}
