use std::{
    error::Error,
    fs::{self, File, OpenOptions, TryLockError},
    io,
    path::Path,
};

use zanui::backend::library::LibraryStore;

pub(crate) fn try_acquire_profile() -> Result<Option<File>, Box<dyn Error>> {
    let library = LibraryStore::open()?;
    let path = library.path().with_file_name("zanui-instance.lock");
    try_acquire(&path).map_err(|error| {
        format!(
            "Could not lock the ZanUI profile ({}): {error}",
            path.display()
        )
        .into()
    })
}

fn try_acquire(path: &Path) -> io::Result<Option<File>> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(0x20000 | 0x800); // O_NOFOLLOW | O_NONBLOCK
    }

    // Keep the file on disk so every launch uses the same lock, even after a crash.
    let file = options.open(path)?;
    if !file.metadata()?.is_file() || !fs::symlink_metadata(path)?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Profile lock must be a regular file",
        ));
    }
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, process::Command};

    #[test]
    fn profile_lock_is_exclusive_and_reusable() {
        const PROBE_PATH: &str = "ZANUI_TEST_INSTANCE_LOCK_PATH";
        const PROBE_EXPECT: &str = "ZANUI_TEST_INSTANCE_LOCK_EXPECT";
        if let Some(path) = env::var_os(PROBE_PATH) {
            let acquired = try_acquire(Path::new(&path)).unwrap().is_some();
            assert_eq!(acquired, env::var(PROBE_EXPECT).unwrap() == "available");
            return;
        }

        let mut random = [0; 16];
        getrandom::fill(&mut random).unwrap();
        let dir = env::temp_dir().join(format!(
            "zanui-instance-{:032x}",
            u128::from_ne_bytes(random)
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("instance.lock");
        let probe = |expected| {
            let output = Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "single_instance::tests::profile_lock_is_exclusive_and_reusable",
                ])
                .env(PROBE_PATH, &path)
                .env(PROBE_EXPECT, expected)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stdout)
            );
        };

        let lock = try_acquire(&path).unwrap().unwrap();
        probe("busy");
        drop(lock);
        assert!(path.is_file());
        probe("available");
        fs::remove_dir_all(dir).unwrap();
    }
}
