// Without this, Windows opens a console beside the app. Debug builds keep it for logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{error::Error, sync::Arc};

use yoru::App;

mod allocator;
mod single_instance;
mod title_matching;
mod yoru_frontend;

fn main() -> Result<(), Box<dyn Error>> {
    let started = std::time::Instant::now();
    env_logger::builder()
        .filter_level(log::LevelFilter::Warn)
        .init();

    let Some(_profile_lock) = single_instance::try_acquire_profile()? else {
        let mut app = App::new()
            .set_app_title("ZanUI — Already running")
            .set_window_size(450.0, 170.0)
            .set_resizable(false);
        app.setup(yoru_frontend::instance_warning);
        return app.run();
    };

    let runtime = Arc::new(tokio::runtime::Runtime::new()?);
    yoru_frontend::run(runtime, started)
}
