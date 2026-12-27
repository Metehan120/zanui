//! Puts a page back where it was left. Going back builds the page again, and its titles arrive
//! over the next moments, so the position is held until there is enough to scroll to.

use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

use yoru::{
    HookId, NodeId, Ui,
    input::{ElementState, Key, KeyEvent, MouseEvent, MouseKind, NamedKey},
    utils::Vec2,
};

/// How long to wait for more content after the last that came.
const WAIT: Duration = Duration::from_secs(10);
/// Placeholders can still be replaced after the position was reached.
const SETTLE: Duration = Duration::from_secs(2);
/// The input that leaves a page may be seen here before the page is left.
const SAME_INPUT: Duration = Duration::from_millis(100);

struct Restore {
    viewport: NodeId,
    hook: HookId,
    hold: Hold,
    /// The click or key that opened the page is still being handled until the first layout.
    laid_out: bool,
    stopped: Option<Instant>,
}

struct Hold {
    target: f32,
    end: f32,
    reached: bool,
    until: Instant,
}

impl Hold {
    fn new(target: f32, now: Instant) -> Self {
        Self {
            target,
            end: 0.0,
            reached: false,
            until: now + WAIT,
        }
    }

    /// Where to scroll to with content that ends at `end`, or `None` when this is over.
    fn position(&mut self, end: f32, now: Instant) -> Option<f32> {
        if !self.reached {
            if end >= self.target {
                self.reached = true;
                self.until = now + SETTLE;
            } else if end > self.end + 0.5 {
                self.until = now + WAIT;
            }
        }
        self.end = self.end.max(end);
        (now < self.until).then(|| self.target.min(end))
    }
}

thread_local! {
    static RESTORE: RefCell<Option<Restore>> = const { RefCell::new(None) };
}

pub(super) fn restore(ui: &mut Ui, viewport: NodeId, target: f32) {
    stop(ui);
    if target <= 0.0 {
        return;
    }
    let hook = ui.add_on_layout(laid_out);
    RESTORE.set(Some(Restore {
        viewport,
        hook,
        hold: Hold::new(target, Instant::now()),
        laid_out: false,
        stopped: None,
    }));
}

fn laid_out(ui: &mut Ui) {
    let Some(viewport) = RESTORE.with_borrow_mut(|restore| {
        let restore = restore.as_mut()?;
        restore.laid_out = true;
        restore.stopped.is_none().then_some(restore.viewport)
    }) else {
        return stop(ui);
    };
    let Some(geometry) = ui.frame_mut(viewport).map(|frame| frame.geometry) else {
        return stop(ui);
    };
    if geometry.size.y() <= 0.0 {
        return;
    }
    let end = geometry.max_scroll().y();
    let position = RESTORE.with_borrow_mut(|restore| {
        restore
            .as_mut()
            .and_then(|restore| restore.hold.position(end, Instant::now()))
    });
    match position {
        Some(y) if (geometry.scroll.y() - y).abs() > 0.5 => {
            ui.set_scroll(viewport, Vec2::new(0.0, y));
        }
        Some(_) => {}
        None => stop(ui),
    }
}

pub(super) fn stop(ui: &mut Ui) {
    if let Some(restore) = RESTORE.take() {
        ui.remove_on_layout(restore.hook);
    }
}

/// Where a page is scrolled to, or is about to be.
pub(super) fn position(ui: &Ui, viewport: NodeId) -> f32 {
    RESTORE
        .with_borrow(|restore| {
            restore
                .as_ref()
                .filter(|restore| {
                    restore.viewport == viewport
                        && restore.stopped.is_none_or(|at| at.elapsed() < SAME_INPUT)
                })
                .map(|restore| restore.hold.target)
        })
        .or_else(|| ui.scroll_of(viewport).map(|scroll| scroll.y()))
        .unwrap_or(0.0)
}

/// The page is the reader's again as soon as they use it.
pub(super) fn install(ui: &mut Ui) {
    ui.on_mouse_event(|_, event: &MouseEvent| {
        if matches!(event.kind, MouseKind::Press(_) | MouseKind::Wheel { .. }) {
            used();
        }
    });
    ui.on_keyboard_event(|_, event: &KeyEvent| {
        let alone = matches!(
            event.logical_key,
            Key::Named(
                NamedKey::Alt
                    | NamedKey::AltGraph
                    | NamedKey::Control
                    | NamedKey::Shift
                    | NamedKey::Meta
            )
        );
        if event.state == ElementState::Pressed && !alone {
            used();
        }
    });
}

fn used() {
    RESTORE.with_borrow_mut(|restore| {
        if let Some(restore) = restore
            && restore.laid_out
        {
            restore.stopped.get_or_insert_with(Instant::now);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_is_held_while_the_page_grows_to_it() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut hold = Hold::new(3000.0, start);
        assert_eq!(hold.position(500.0, at(1)), Some(500.0));
        assert_eq!(hold.position(1800.0, at(9)), Some(1800.0));
        // More came at 9 seconds, so this is not over yet.
        assert_eq!(hold.position(1800.0, at(15)), Some(1800.0));
        assert_eq!(hold.position(3200.0, at(16)), Some(3000.0));
        // Placeholders gave way to something shorter for a moment.
        assert_eq!(hold.position(2000.0, at(17)), Some(2000.0));
        assert_eq!(hold.position(4000.0, at(17)), Some(3000.0));
        assert_eq!(hold.position(4000.0, at(18)), None);
    }

    #[test]
    fn a_page_that_stays_too_short_is_let_go() {
        let start = Instant::now();
        let mut hold = Hold::new(3000.0, start);
        assert_eq!(hold.position(500.0, start), Some(500.0));
        assert_eq!(hold.position(500.0, start + WAIT), None);
    }
}
