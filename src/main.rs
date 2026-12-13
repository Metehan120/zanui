use std::{sync::Arc, time::Instant};

use eframe::{egui, egui_wgpu};
mod allocator;
mod frontend;
mod single_instance;
mod title_matching;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let startup_started = Instant::now();
    let Some(_profile_lock) = single_instance::try_acquire_profile()? else {
        show_instance_warning()?;
        return Ok(());
    };
    let runtime = Arc::new(tokio::runtime::Runtime::new()?);

    env_logger::builder()
        .filter_level(log::LevelFilter::Warn)
        .init();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 900.0])
            .with_min_inner_size([960.0, 700.0]),
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: egui_wgpu::WgpuConfiguration {
            surface: egui_wgpu::SurfaceConfig::LOW_LATENCY,
            ..Default::default()
        },
        ..Default::default()
    };

    eframe::run_native(
        frontend::DEFAULT_WINDOW_TITLE,
        options,
        Box::new(move |context| {
            Ok(Box::new(frontend::Zanui::new(
                &context.egui_ctx,
                Arc::clone(&runtime),
                startup_started,
            )))
        }),
    )?;
    Ok(())
}

fn show_instance_warning() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([320.0, 112.0])
            .with_resizable(false),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "ZanUI — Already running",
        options,
        Box::new(|_| Ok(Box::new(InstanceWarning))),
    )
}

struct InstanceWarning;

impl eframe::App for InstanceWarning {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(12.0);
                ui.heading("Only one isntance allowed");
                ui.add_space(12.0);
                if ui.button("OK").clicked()
                    || ui.input(|input| input.key_pressed(egui::Key::Escape))
                {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
        });
    }
}
