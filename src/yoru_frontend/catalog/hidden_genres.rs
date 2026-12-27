//! Genres the user never wants to see, unless they look for a title by name.

use std::{cell::RefCell, rc::Rc};

use yoru::{
    Ui,
    layout::{GridLayout, StackLayout},
    utils::Size,
};
use zanui::backend::{cache::AnimePage, settings::Settings};

use super::{Context, browser, replace, slot, wrapped};
use crate::yoru_frontend::{
    i18n::{genre_name, tr},
    modal, theme, workspace,
};

/// Shown and hidden by the adult setting instead.
const ADULT: &str = "Hentai";

pub(super) fn of(settings: &Settings) -> Vec<&'static str> {
    let hidden = &settings.look.hidden_genres;
    browser::GENRES
        .iter()
        .copied()
        .filter(|genre| hidden.contains(*genre))
        .collect()
}

pub(super) fn hides(hidden: &[&str], page: &AnimePage) -> bool {
    page.genres
        .iter()
        .any(|genre| hidden.contains(&genre.as_str()))
}

/// The dialog that chooses them. Calls `saved` when they changed.
pub(in crate::yoru_frontend) fn choose(
    ui: &mut Ui,
    cx: &Context,
    mut saved: impl FnMut(&mut Ui) + 'static,
) {
    let dialog = cx.modals.show(ui, None, tr("hidden_genres"), 560.0);
    let hidden = Rc::new(RefCell::new(
        cx.settings.borrow().look.hidden_genres.clone(),
    ));
    dialog.body.add(ui, |ui| {
        wrapped(ui, tr("hidden_genres_hint"));
        ui.grid(
            GridLayout::new(Size::Fill, Size::Auto)
                .min_cell(150.0)
                .gap(12.0),
            |ui| {
                for &genre in browser::GENRES.iter().filter(|genre| **genre != ADULT) {
                    let state = hidden.clone();
                    theme::checkbox(genre_name(genre), 150.0)
                        .checked(hidden.borrow().contains(genre))
                        .on_change(move |_, on| {
                            let mut hidden = state.borrow_mut();
                            if on {
                                hidden.insert(genre.to_owned());
                            } else {
                                hidden.remove(genre);
                            }
                        })
                        .build(ui);
                }
            },
        );
    });
    ui.child_of(dialog.footer, |ui| {
        let notice = slot(ui);
        let cx = cx.clone();
        ui.stack(StackLayout::vertical(Size::Fill, Size::Auto), |ui| {
            modal::primary(tr("apply_changes"), 140.0)
                .on_click(move |ui| {
                    let before = cx.settings.borrow().clone();
                    let mut after = before.clone();
                    after.look.hidden_genres = hidden.borrow().clone();
                    match workspace::save_settings(&cx, &before, &after) {
                        Ok(_) => {
                            cx.modals.close(ui);
                            saved(ui);
                        }
                        Err(error) => replace(ui, notice, |ui| wrapped(ui, &error)),
                    }
                })
                .build(ui);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_is_hidden_by_any_of_its_genres() {
        let mut settings = Settings::default();
        settings.look.hidden_genres = ["Horror", "Not a genre"].map(String::from).into();
        let hidden = of(&settings);
        assert_eq!(hidden, ["Horror"]);
        let page = |genres: &[&str]| AnimePage {
            genres: genres.iter().map(|genre| genre.to_string()).collect(),
            ..Default::default()
        };
        assert!(hides(&hidden, &page(&["Drama", "Horror"])));
        assert!(!hides(&hidden, &page(&["Drama"])));
        assert!(!hides(&[], &page(&["Horror"])));
    }
}
