use super::data::plain_text;
use super::listing::columns;
use super::*;
use eframe::egui::vec2;
use std::time::Duration;
use zanui::backend::cache::{ImageType, storage::CACHE_TTL};

mod cache_previews;
mod detail;
mod home;
mod listing;
mod requests;
mod shell;
mod smoke;

// Headless tests have no renderer to apply texture deltas, so these helpers clear them.
pub(crate) fn run_pass(
    ctx: &egui::Context,
    input: egui::RawInput,
    run: impl FnMut(&egui::Context),
) -> egui::FullOutput {
    let mut output = ctx.run_pass(input, run);
    output.textures_delta.clear();
    output
}

pub(crate) fn run_pass_with_texture_frees(
    ctx: &egui::Context,
    input: egui::RawInput,
    run: impl FnMut(&egui::Context),
) -> (egui::FullOutput, std::collections::HashSet<egui::TextureId>) {
    let mut output = ctx.run_pass(input, run);
    let frees = std::mem::take(&mut output.textures_delta.free);
    output.textures_delta.clear();
    (output, frees.into_iter().collect())
}

pub(crate) fn run_ui(
    ctx: &egui::Context,
    input: egui::RawInput,
    run: impl FnMut(&mut egui::Ui),
) -> egui::FullOutput {
    let mut output = ctx.run_ui(input, run);
    output.textures_delta.clear();
    output
}

fn shelf_app() -> Zanui {
    let runtime = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap(),
    );
    let mut app = Zanui::empty(runtime);
    for list in [List::Trending, List::Popular, List::Upcoming] {
        let state = app.listings.get_mut(&list).unwrap();
        state.items = (1..=24)
            .map(|id| {
                Arc::new(AnimePage {
                    id,
                    title: format!("Shelf anime {id}"),
                    ..Default::default()
                })
            })
            .collect();
    }
    app
}

fn render_shelf(
    app: &mut Zanui,
    ctx: &egui::Context,
    list: List,
    target: Option<f32>,
    events: Vec<egui::Event>,
) -> (egui::FullOutput, egui::scroll_area::ScrollAreaOutput<()>) {
    let mut shelf = None;
    let output = crate::frontend::tests::run_pass(
        &ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(720.0, 500.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let right = ui.max_rect().right();
                    shelf = Some(app.shelf(ui, list, 188.0, target));
                    assert!(
                        ui.min_rect().right() <= right + 1.0,
                        "Shelf must not widen the page"
                    );
                })
            });
        },
    );
    (output, shelf.unwrap())
}
