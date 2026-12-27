use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs::{self, File, Metadata, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use rkyv::{
    Archive,
    api::high::{HighDeserializer, HighSerializer, HighValidator},
    bytecheck::CheckBytes,
    rancor::Error as ArchiveError,
    ser::allocator::ArenaHandle,
    util::AlignedVec,
};

use super::{DiscoverPreset, SearchPreset, Settings, SettingsStore};

const SETTINGS_HEADER: &[u8; 16] = b"ZANUI-SETTINGS02";
const DISCOVER_PRESETS_HEADER: &[u8; 16] = b"ZANUI-DISCOVER02";
const SEARCH_PRESETS_HEADER: &[u8; 16] = b"ZANUI-SEARCH--02";
const FAVORITES_HEADER: &[u8; 16] = b"ZANUI-FAVORIT-01";
const MAX_SETTINGS_BYTES: u64 = 64 * 1024;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
static UPDATES: Mutex<()> = Mutex::new(());

#[derive(Default, PartialEq, Eq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
struct Favorites {
    studios: BTreeSet<u32>,
    characters: BTreeSet<u32>,
}

impl Favorites {
    fn take(settings: &mut Settings) -> Self {
        Self {
            studios: std::mem::take(&mut settings.favorite_studios),
            characters: std::mem::take(&mut settings.favorite_characters),
        }
    }

    fn is_empty(&self) -> bool {
        self.studios.is_empty() && self.characters.is_empty()
    }
}

impl SettingsStore {
    pub fn open() -> Result<Self, String> {
        let directories = directories::ProjectDirs::from("dev", "zanui", "ZanUI")
            .ok_or_else(|| "Local application data directory is unavailable".to_string())?;
        Ok(Self::at(directories.data_local_dir().join("settings.toml")))
    }

    /// Choose a path without touching the filesystem until load/save.
    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<Settings, String> {
        self.load_existing().map(Option::unwrap_or_default)
    }

    fn preset_stores(&self) -> (Self, Self) {
        (
            Self::at(self.path.with_file_name("discover-presets.rkyv")),
            Self::at(self.path.with_file_name("search-presets.rkyv")),
        )
    }

    fn favorites_store(&self) -> Self {
        Self::at(self.path.with_file_name("favorites.rkyv"))
    }

    pub fn load_existing(&self) -> Result<Option<Settings>, String> {
        let (discover, search) = self.preset_stores();
        let (settings, _) = self.read_settings()?;
        let discover = discover.read_archive::<Vec<DiscoverPreset>>(DISCOVER_PRESETS_HEADER)?;
        let search = search.read_archive::<Vec<SearchPreset>>(SEARCH_PRESETS_HEADER)?;
        let favorites = self
            .favorites_store()
            .read_archive::<Favorites>(FAVORITES_HEADER)?;
        if settings.is_none() && discover.is_none() && search.is_none() && favorites.is_none() {
            return Ok(None);
        }
        let mut settings = settings.unwrap_or_default();
        settings.discover_presets = discover.unwrap_or_default();
        settings.search_presets = search.unwrap_or_default();
        if let Some(favorites) = favorites {
            settings.favorite_studios = favorites.studios;
            settings.favorite_characters = favorites.characters;
        }
        Ok(Some(settings.normalized()))
    }

    /// Changes what is saved, one caller at a time, so that none undoes another's change.
    /// Nothing is written if `edit` fails or changes nothing. It must not update settings itself.
    pub fn update<T>(
        &self,
        edit: impl FnOnce(&mut Settings) -> Result<T, String>,
    ) -> Result<T, String> {
        let _updates = UPDATES.lock().unwrap_or_else(PoisonError::into_inner);
        let before = self.load()?;
        let mut settings = before.clone();
        let value = edit(&mut settings)?;
        if settings != before {
            self.save(&settings)?;
        }
        Ok(value)
    }

    /// Replaces all settings. Use `update` to change some of them.
    /// Preserve unreadable files rather than overwriting a failed load.
    pub fn save(&self, settings: &Settings) -> Result<(), String> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Persistence);
        let (discover_store, search_store) = self.preset_stores();
        let (mut previous, legacy) = self.read_settings()?;
        let embedded = previous.as_mut().map(Favorites::take).unwrap_or_default();
        let favorites_store = self.favorites_store();
        let old_favorites = favorites_store.read_archive::<Favorites>(FAVORITES_HEADER)?;
        let old_discover: Option<Vec<DiscoverPreset>> =
            discover_store.read_archive(DISCOVER_PRESETS_HEADER)?;
        let old_search: Option<Vec<SearchPreset>> =
            search_store.read_archive(SEARCH_PRESETS_HEADER)?;
        let mut settings = settings.clone().normalized();
        let favorites = Favorites::take(&mut settings);
        let favorites_changed = old_favorites
            .as_ref()
            .map_or(!embedded.is_empty() || !favorites.is_empty(), |old| {
                old != &favorites
            });
        let discover = std::mem::take(&mut settings.discover_presets);
        let search = std::mem::take(&mut settings.search_presets);
        let discover_changed = old_discover
            .as_ref()
            .map_or(!discover.is_empty(), |old| old != &discover);
        let search_changed = old_search
            .as_ref()
            .map_or(!search.is_empty(), |old| old != &search);
        let sidecar_only = !legacy
            && embedded.is_empty()
            && (discover_changed || search_changed || favorites_changed)
            && previous.as_ref() == Some(&settings);
        let clean_settings = (!sidecar_only)
            .then(|| self.encode_settings(&settings))
            .transpose()?;
        if discover_changed {
            discover_store
                .write_bytes(&discover_store.encode(DISCOVER_PRESETS_HEADER, &discover)?)?;
        }
        if search_changed {
            search_store.write_bytes(&search_store.encode(SEARCH_PRESETS_HEADER, &search)?)?;
        }
        if favorites_changed {
            favorites_store.write_bytes(&favorites_store.encode(FAVORITES_HEADER, &favorites)?)?;
        }
        if let Some(bytes) = clean_settings {
            self.write_bytes(bytes.as_bytes())?;
        }
        Ok(())
    }

    // Prefer TOML, even when it is damaged. The legacy archive is only a fallback
    // for an absent TOML file and is left untouched on migration.
    fn read_settings(&self) -> Result<(Option<Settings>, bool), String> {
        if let Some(bytes) = self.read_bytes().map_err(|error| self.describe(error))? {
            let text = std::str::from_utf8(&bytes).map_err(|error| self.describe(error))?;
            let settings = toml::from_str(text)
                .map_err(|error: toml::de::Error| self.describe(error.message()))?;
            return Ok((Some(settings), false));
        }
        if self.path.extension().is_some_and(|ext| ext == "toml") {
            let old = Self::at(self.path.with_extension("rkyv"));
            let settings = old.read_archive(SETTINGS_HEADER)?;
            let legacy = settings.is_some();
            return Ok((settings, legacy));
        }
        Ok((None, false))
    }

    fn encode_settings(&self, settings: &Settings) -> Result<String, String> {
        let text = toml::to_string_pretty(settings).map_err(|error| self.describe(error))?;
        if text.len() as u64 > MAX_SETTINGS_BYTES {
            return Err(self.describe("File exceeds the 64 KiB size limit"));
        }
        Ok(text)
    }

    fn describe(&self, error: impl std::fmt::Display) -> String {
        format!("{}: {error}", self.path.display())
    }

    fn read_archive<T: Archive>(&self, header: &[u8; 16]) -> Result<Option<T>, String>
    where
        T::Archived: for<'a> CheckBytes<HighValidator<'a, ArchiveError>>
            + rkyv::Deserialize<T, HighDeserializer<ArchiveError>>,
    {
        self.read_archive_inner(header)
            .map_err(|error| self.describe(error))
    }

    fn read_archive_inner<T: Archive>(&self, header: &[u8; 16]) -> Result<Option<T>, String>
    where
        T::Archived: for<'a> CheckBytes<HighValidator<'a, ArchiveError>>
            + rkyv::Deserialize<T, HighDeserializer<ArchiveError>>,
    {
        let Some(bytes) = self.read_bytes()? else {
            return Ok(None);
        };
        let payload = bytes
            .strip_prefix(header)
            .ok_or("Unsupported settings archive")?;
        let payload = crate::persistence::verified_payload(payload)?;
        let archived = rkyv::access::<T::Archived, ArchiveError>(payload)
            .map_err(|_| "Invalid settings archive")?;
        rkyv::deserialize::<T, ArchiveError>(archived)
            .map(Some)
            .map_err(|_| "Invalid archived settings data".into())
    }

    fn read_bytes(&self) -> Result<Option<AlignedVec>, String> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Persistence);
        let Some(metadata) = regular_metadata(&self.path)? else {
            return Ok(None);
        };
        let mut options = OpenOptions::new();
        options.read(true);
        // Prevent a substituted symlink or FIFO from being followed or blocking.
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(0x20000 | 0x800); // O_NOFOLLOW | O_NONBLOCK
        }
        let file = options
            .open(&self.path)
            .map_err(|_| "Could not open settings file".to_string())?;
        let opened = file
            .metadata()
            .map_err(|_| "Could not inspect settings file".to_string())?;
        let current = regular_metadata(&self.path)?
            .ok_or_else(|| "Settings file changed while opening".to_string())?;
        if !opened.is_file() || !same_file(&metadata, &opened) || !same_file(&current, &opened) {
            return Err("Settings file changed while opening".into());
        }
        if opened.len() > MAX_SETTINGS_BYTES {
            return Err("Settings file exceeds the 64 KiB size limit".into());
        }
        let mut bytes = AlignedVec::<16>::new();
        std::io::copy(&mut file.take(MAX_SETTINGS_BYTES + 1), &mut bytes)
            .map_err(|_| "Could not read settings file".to_string())?;
        if bytes.len() as u64 > MAX_SETTINGS_BYTES {
            return Err("Settings file exceeds the 64 KiB size limit".into());
        }
        Ok(Some(bytes))
    }

    fn encode(
        &self,
        header: &[u8; 16],
        value: &impl for<'a> rkyv::Serialize<HighSerializer<AlignedVec, ArenaHandle<'a>, ArchiveError>>,
    ) -> Result<AlignedVec, String> {
        let mut bytes = AlignedVec::<16>::new();
        bytes.extend_from_slice(header);
        bytes.extend_from_slice(&[0; crate::persistence::DIGEST_LEN]);
        let mut bytes = rkyv::api::high::to_bytes_in::<_, ArchiveError>(value, bytes)
            .map_err(|_| self.describe("Could not encode settings archive"))?;
        if bytes.len() as u64 > MAX_SETTINGS_BYTES {
            return Err(self.describe("File exceeds the 64 KiB size limit"));
        }
        let payload_start = header.len() + crate::persistence::DIGEST_LEN;
        let digest = crate::persistence::digest(&bytes[payload_start..]);
        bytes[header.len()..payload_start].copy_from_slice(&digest);
        Ok(bytes)
    }

    fn write_bytes(&self, bytes: &[u8]) -> Result<(), String> {
        self.write_bytes_inner(bytes)
            .map_err(|error| self.describe(error))
    }

    fn write_bytes_inner(&self, bytes: &[u8]) -> Result<(), String> {
        fs::create_dir_all(self.parent())
            .map_err(|_| "Could not create settings directory".to_string())?;
        let (temp_path, mut temp_file) = self.create_temp()?;
        let result = (|| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                temp_file
                    .set_permissions(fs::Permissions::from_mode(0o600))
                    .map_err(|_| "Could not secure settings file permissions".to_string())?;
            }
            temp_file
                .write_all(bytes)
                .and_then(|()| temp_file.sync_all())
                .map_err(|_| "Could not write settings file".to_string())?;
            drop(temp_file);
            regular_metadata(&self.path)?;
            fs::rename(&temp_path, &self.path)
                .map_err(|_| "Could not replace settings file".to_string())?;
            #[cfg(unix)]
            File::open(self.parent())
                .and_then(|directory| directory.sync_all())
                .map_err(|_| "Could not sync settings directory".to_string())?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp_path);
        }
        result
    }

    fn parent(&self) -> &Path {
        self.path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    }

    fn create_temp(&self) -> Result<(PathBuf, File), String> {
        let filename = self
            .path
            .file_name()
            .ok_or_else(|| "Settings path must name a file".to_string())?;
        for _ in 0..128 {
            let mut name = OsString::from(".");
            name.push(filename);
            name.push(format!(
                ".{}.{}.tmp",
                std::process::id(),
                TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
            let path = self.parent().join(name);
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(&path) {
                Ok(file) => return Ok((path, file)),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(_) => return Err("Could not create temporary settings file".into()),
            }
        }
        Err("Could not create a unique temporary settings file".into())
    }
}

fn regular_metadata(path: &Path) -> Result<Option<Metadata>, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(Some(metadata)),
        Ok(_) => Err("Settings path must be a regular file, not a symlink or directory".into()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(_) => Err("Could not inspect settings path".into()),
    }
}

fn same_file(first: &Metadata, second: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        first.dev() == second.dev() && first.ino() == second.ino()
    }
    #[cfg(not(unix))]
    {
        let _ = (first, second);
        true
    }
}

pub(super) mod shortcut_table {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

    use crate::backend::shortcuts::{Binding, Shortcuts};

    // TOML has no null. Use false for explicitly unbound actions, which must
    // stay distinct from missing entries that get their default binding.
    #[derive(Serialize, Deserialize)]
    #[serde(untagged)]
    enum Entry<T> {
        Binding(T),
        Unbound(bool),
    }

    pub fn serialize<S: Serializer>(value: &Shortcuts, serializer: S) -> Result<S::Ok, S::Error> {
        value
            .0
            .iter()
            .map(|(action, binding)| {
                (
                    action,
                    binding
                        .as_ref()
                        .map_or(Entry::Unbound(false), Entry::Binding),
                )
            })
            .collect::<BTreeMap<_, _>>()
            .serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Shortcuts, D::Error> {
        let entries = BTreeMap::<String, Entry<Binding>>::deserialize(deserializer)?;
        let bindings = entries
            .into_iter()
            .map(|(action, entry)| {
                let binding = match entry {
                    Entry::Binding(binding) => Some(binding),
                    Entry::Unbound(false) => None,
                    Entry::Unbound(true) => {
                        return Err(D::Error::custom("an unbound shortcut must be false"));
                    }
                };
                Ok((action, binding))
            })
            .collect::<Result<_, _>>()?;
        Ok(Shortcuts(bindings))
    }
}

#[cfg(test)]
mod integrity_tests {
    use super::*;

    #[test]
    fn legacy_settings_migrate_on_save_without_losing_unbound_shortcuts() {
        use crate::backend::shortcuts::Action;

        let directory = tempfile::tempdir().unwrap();
        let legacy = SettingsStore::at(directory.path().join("settings.rkyv"));
        let store = SettingsStore::at(directory.path().join("settings.toml"));
        let mut settings = Settings {
            interface_scale: 1.25,
            favorite_characters: BTreeSet::from([42]),
            ..Settings::default()
        };
        settings.shortcuts.set(Action::Refresh, None).unwrap();
        let archive = legacy.encode(SETTINGS_HEADER, &settings).unwrap();
        legacy.write_bytes(&archive).unwrap();
        assert_eq!(store.load().unwrap(), settings);
        assert!(!store.path().exists());

        settings.interface_scale = 1.5;
        store.save(&settings).unwrap();
        assert_eq!(store.load().unwrap(), settings);
        assert!(
            fs::read_to_string(store.path())
                .unwrap()
                .contains("refresh = false")
        );
        assert_eq!(fs::read(legacy.path()).unwrap(), archive.as_slice());

        fs::write(store.path(), b"invalid settings").unwrap();
        assert!(store.load().is_err());
        assert!(store.save(&settings).is_err());
        assert_eq!(fs::read(store.path()).unwrap(), b"invalid settings");
    }

    #[test]
    fn favorites_migrate_and_can_be_cleared_without_rewriting_settings() {
        let directory = tempfile::tempdir().unwrap();
        let store = SettingsStore::at(directory.path().join("settings.toml"));
        let embedded =
            "interface_scale = 1.25\nfavorite_studios = [12]\nfavorite_characters = [34]\n";
        fs::write(store.path(), embedded).unwrap();
        let mut settings = store.load().unwrap();
        assert_eq!(settings.favorite_studios, BTreeSet::from([12]));
        assert_eq!(settings.favorite_characters, BTreeSet::from([34]));
        store.save(&settings).unwrap();
        let toml = fs::read_to_string(store.path()).unwrap();
        assert!(!toml.contains("favorite_"));
        assert_eq!(store.load().unwrap(), settings);

        settings.favorite_studios.clear();
        settings.favorite_characters.clear();
        store.save(&settings).unwrap();
        assert_eq!(fs::read_to_string(store.path()).unwrap(), toml);
        fs::write(store.path(), embedded).unwrap();
        assert_eq!(store.load().unwrap(), settings);

        let favorites = store.favorites_store();
        fs::write(favorites.path(), b"broken archive").unwrap();
        assert!(store.load().unwrap_err().contains("favorites.rkyv"));
        assert!(store.save(&settings).is_err());
        assert_eq!(fs::read(favorites.path()).unwrap(), b"broken archive");
    }

    #[test]
    fn simultaneous_updates_keep_each_others_changes() {
        let mut random = [0; 8];
        getrandom::fill(&mut random).unwrap();
        let dir =
            std::env::temp_dir().join(format!("zanui-updates-{:x}", u64::from_ne_bytes(random)));
        fs::create_dir_all(&dir).unwrap();
        let store = SettingsStore::at(dir.join("settings.toml"));
        std::thread::scope(|scope| {
            for id in 1..=8 {
                let store = &store;
                scope.spawn(move || {
                    store
                        .update(|settings| {
                            settings.favorite_studios.insert(id);
                            Ok(())
                        })
                        .unwrap()
                });
            }
        });
        let saved = store.load().unwrap().favorite_studios;
        fs::remove_dir_all(&dir).unwrap();
        assert!(saved.into_iter().eq(1..=8));
    }

    #[test]
    fn partial_toml_uses_defaults() {
        let directory = tempfile::tempdir().unwrap();
        let store = SettingsStore::at(directory.path().join("settings.toml"));
        fs::write(store.path(), "interface_scale = 1.25\n").unwrap();
        assert_eq!(
            store.load().unwrap(),
            Settings {
                interface_scale: 1.25,
                ..Settings::default()
            }
        );
    }

    #[test]
    fn both_preset_files_reject_checksum_damage() {
        let directory = tempfile::tempdir().unwrap();
        let store = SettingsStore::at(directory.path().join("settings.toml"));
        let settings = Settings {
            discover_presets: vec![DiscoverPreset {
                name: "Discover".into(),
                ..Default::default()
            }],
            search_presets: vec![SearchPreset {
                name: "Search".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        store.save(&settings).unwrap();
        let (discover, search) = store.preset_stores();
        for file in [&discover, &search] {
            let valid = fs::read(file.path()).unwrap();
            let mut corrupted = valid.clone();
            corrupted[SETTINGS_HEADER.len()] ^= 1;
            fs::write(file.path(), &corrupted).unwrap();
            assert!(store.load().unwrap_err().contains("checksum mismatch"));
            assert!(store.save(&settings).is_err());
            assert_eq!(fs::read(file.path()).unwrap(), corrupted);
            fs::write(file.path(), valid).unwrap();
        }
    }
}
