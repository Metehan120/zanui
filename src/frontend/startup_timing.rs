use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use directories::ProjectDirs;
use tokio::runtime::Runtime;

pub(super) struct StartupTiming {
    started: Instant,
    init_started: Instant,
    init_finished: Instant,
}

impl StartupTiming {
    pub(super) fn new(started: Instant, init_started: Instant) -> Self {
        Self {
            started,
            init_started,
            init_finished: Instant::now(),
        }
    }

    pub(super) fn finish(self, ui_started: Instant, runtime: &Runtime) {
        let finished = Instant::now();
        let timestamp = SystemTime::now();
        runtime.spawn_blocking(move || {
            let Some(dirs) = ProjectDirs::from("dev", "zanui", "ZanUI") else {
                eprintln!("Could not write startup timing: local application data directory unavailable");
                return;
            };
            let directory = dirs.data_local_dir().join("profiling");
            let unix_ms = timestamp.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
            let ms = |start: Instant, end: Instant| end.duration_since(start).as_secs_f64() * 1000.0;
            let record = format!(
                "unix_ms={unix_ms} total_ms={:.3} pre_app_ms={:.3} app_init_ms={:.3} before_first_ui_ms={:.3} first_ui_ms={:.3}\n",
                ms(self.started, finished),
                ms(self.started, self.init_started),
                ms(self.init_started, self.init_finished),
                ms(self.init_finished, ui_started),
                ms(ui_started, finished),
            );
            if let Err(error) = append(&directory, &record) {
                eprintln!("Could not write startup timing: {error}");
            }
        });
    }
}

fn append(directory: &Path, record: &str) -> io::Result<()> {
    fs::create_dir_all(directory)?;
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join("startup_time.log"))?
        .write_all(record.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_log_and_preserves_previous_launches() {
        let mut random = [0; 8];
        getrandom::fill(&mut random).unwrap();
        let root = std::env::temp_dir().join(format!(
            "zanui-startup-test-{:016x}",
            u64::from_ne_bytes(random)
        ));
        let directory = root.join("profiling");
        append(&directory, "total_ms=12.000\n").unwrap();
        append(&directory, "total_ms=10.000\n").unwrap();
        let contents = fs::read_to_string(directory.join("startup_time.log")).unwrap();
        fs::remove_dir_all(root).unwrap();
        assert_eq!(contents, "total_ms=12.000\ntotal_ms=10.000\n");
    }
}
