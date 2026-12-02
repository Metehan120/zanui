use super::*;
use crate::frontend::preview::{NavigationResponse, Target, take_request};

#[test]
fn preview_character_cards_middle_and_modifier_clicks_keep_heart_separate() {
    for (button, modifiers) in [
        (egui::PointerButton::Middle, egui::Modifiers::NONE),
        (egui::PointerButton::Primary, egui::Modifiers::NONE),
        (egui::PointerButton::Primary, egui::Modifiers::ALT),
        (egui::PointerButton::Primary, egui::Modifiers::SHIFT),
    ] {
        for hit_heart in [false, true] {
            let mut browser = navigation_browser();
            let mut images = Images::new(Arc::clone(&browser.runtime));
            images.set_paused(true);
            let ctx = egui::Context::default();
            let mut favorites = BTreeSet::new();
            let mut rect = egui::Rect::NOTHING;
            let mut frame = |events| {
                crate::frontend::tests::run_ui(
                    &ctx,
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let card = portrait_card(
                            ui,
                            &mut images,
                            ("character", 42),
                            200.0,
                            "Character",
                            "",
                            "",
                            "10 favourites",
                        );
                        let heart = super::super::widgets::favorite_in_rect(
                            ui,
                            &mut favorites,
                            42,
                            card.rect,
                        );
                        rect = if hit_heart { heart.rect } else { card.rect };
                        if card.navigation_clicked() && !heart.contains_pointer() {
                            browser.open(ui.ctx(), character(42));
                        }
                    },
                );
                rect.center()
            };
            frame(vec![]);
            let pos = frame(vec![]);
            frame(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(vec![
                    egui::Event::ModifiersChanged(modifiers),
                    egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers,
                    },
                ]);
            }
            drop(frame);
            let queued = take_request(&ctx);
            if hit_heart {
                assert!(queued.is_none());
                assert!(browser.detail.is_none());
                assert_eq!(
                    favorites.contains(&42),
                    button == egui::PointerButton::Primary
                );
            } else if button == egui::PointerButton::Middle || modifiers.alt || modifiers.shift {
                assert!(matches!(queued, Some(Target::Character(character)) if character.id == 42));
                assert!(browser.detail.is_none());
            } else {
                assert!(queued.is_none());
                assert_eq!(browser.detail.as_ref().unwrap().character.id, 42);
            }
        }
    }
}
