use std::{sync::Arc, time::Instant};

use eframe::{egui, egui_wgpu};
mod allocator;
mod frontend;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let startup_started = Instant::now();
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
