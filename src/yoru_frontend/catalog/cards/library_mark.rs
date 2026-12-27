//! Gives the cards of titles in the library another color.

use std::{cell::RefCell, sync::Arc};

use yoru::{NodeId, Ui, utils::Color};
use zanui::backend::{
    cache::AnimePage,
    library::{self, Statuses},
};

use super::{Context, media_id};
use crate::yoru_frontend::theme;

/// Cards that are gone are dropped once there are this many, or twice what was left.
const PRUNE_AT: usize = 256;

struct Mark {
    card: NodeId,
    id: u32,
    /// The colors of the card without a mark.
    plain: (Color, Color),
    shown: bool,
}

#[derive(Default)]
struct Marks {
    cards: Vec<Mark>,
    prune_at: usize,
    /// What the cards show.
    statuses: Option<Arc<Statuses>>,
}

thread_local! {
    static MARKS: RefCell<Marks> = RefCell::default();
}

pub(super) fn install(ui: &mut Ui, cx: &Context, card: NodeId, page: &AnimePage) {
    let Some(id) = media_id(page.id) else {
        return;
    };
    if !cx.settings.borrow().look.library_marks {
        return;
    }
    let Some(plain) = ui
        .frame_mut(card)
        .map(|frame| (frame.style.color, frame.style.border_color))
    else {
        return;
    };
    let mut mark = Mark {
        card,
        id,
        plain,
        shown: false,
    };
    MARKS.with_borrow_mut(|marks| {
        mark.update(ui, marks.statuses.as_deref());
        if marks.cards.len() >= marks.prune_at.max(PRUNE_AT) {
            marks.cards.retain(|mark| ui.root_of(mark.card).is_some());
            marks.prune_at = marks.cards.len() * 2;
        }
        marks.cards.push(mark);
    });
}

/// Updates the cards on screen after the library changed. Cheap if it did not.
pub(in crate::yoru_frontend) fn refresh(ui: &mut Ui) {
    let statuses = library::statuses();
    MARKS.with_borrow_mut(|marks| {
        if marks.statuses.as_ref().map(Arc::as_ptr) == statuses.as_ref().map(Arc::as_ptr) {
            return;
        }
        marks.cards.retain(|mark| ui.root_of(mark.card).is_some());
        for mark in &mut marks.cards {
            mark.update(ui, statuses.as_deref());
        }
        marks.statuses = statuses;
    });
}

impl Mark {
    fn update(&mut self, ui: &mut Ui, statuses: Option<&Statuses>) {
        let saved = statuses.is_some_and(|statuses| statuses.contains_key(&self.id));
        if self.shown == saved {
            return;
        }
        self.shown = saved;
        let (mut fill, mut edge) = self.plain;
        if saved {
            fill = fill.lerp(theme::accent(), 0.16);
            edge = theme::alpha(theme::accent(), 150);
        }
        if let Some(mut frame) = ui.frame_mut(self.card) {
            let style = frame.borrow_mut_style();
            style.color = fill;
            style.border_color = edge;
        }
    }
}
