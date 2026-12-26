//! Installation and execution of sandboxed manga provider modules.
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use directories::ProjectDirs;
use reqwest::header::HeaderValue;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use wasmi::{
    Config, Engine, Instance, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder,
};

use super::{
    account::{CredentialBackend, CredentialError, OsCredentials},
    manga_pages::{CatalogFormat, catalog_url, fetch_catalog, public_hostname},
};
use zeroize::Zeroizing;

const OFFLINE_API_VERSION: u32 = 1;
pub const API_VERSION: u32 = 2;
const MAX_PLUGINS: usize = 32;
const MAX_MODULE_BYTES: usize = 2 * 1024 * 1024;
const MAX_MEMORY_BYTES: usize = 16 * 1024 * 1024;
const MAX_MANIFEST_BYTES: usize = 4096;
const MAX_REQUEST_BYTES: usize = 4096;
const MAX_RESPONSE_BYTES: usize = 256 * 1024;
const MAX_CATALOG_INPUT_BYTES: usize = 512 * 1024;
pub const MAX_API_KEY_BYTES: usize = 1024;
const CALL_FUEL: u64 = 2_000_000;
const CATALOG_RESPONSE_FUEL: u64 = 30_000_000;
// HTML parsing has more work per byte than JSON; only approved HTML responses get this budget.
const HTML_RESPONSE_FUEL: u64 = 120_000_000;

const FILE_PREFIX: &str = "provider-";
static STAGING_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub api_version: u32,
    #[serde(default)]
    pub catalog_host: Option<String>,
    #[serde(default)]
    pub api_key: bool,
    #[serde(default)]
    pub title_ratings: bool,
}

#[derive(Debug, Clone)]
pub struct InstalledPlugin {
    pub id: String,
    pub manifest: Result<PluginManifest, String>,
    pub trusted: bool,
    pub fingerprint: Option<[u8; 32]>,
}

#[derive(Debug, thiserror::Error)]
pub enum VerifiedLoadError {
    #[error("Manga provider has not been trusted for these bytes")]
    Unverified,
    #[error("{0}")]
    Other(String),
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TitleRating {
    AllAges,
    Teen,
    Adult,
    #[serde(other)]
    Restricted,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct ProviderTitle {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub rating: Option<TitleRating>,
}

/// The highest rating to list. Unknown and missing ratings are never listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TitleFilter {
    AllAges,
    Teen,
    Adult,
}

fn filter_titles(titles: &mut Vec<ProviderTitle>, rated_provider: bool, filter: TitleFilter) {
    titles.retain(|title| match title.rating {
        Some(TitleRating::AllAges) => true,
        Some(TitleRating::Teen) => rated_provider && filter >= TitleFilter::Teen,
        Some(TitleRating::Adult) => rated_provider && filter >= TitleFilter::Adult,
        Some(TitleRating::Restricted) | None => false,
    });
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct ProviderChapter {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct ProviderPage {
    pub url: String,
}

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request<'a> {
    Search { query: &'a str },
    Chapters { title_id: &'a str },
    Pages { chapter_id: &'a str },
}

impl Request<'_> {
    fn html_operation(&self) -> u8 {
        match self {
            Self::Search { .. } => b'S',
            Self::Chapters { .. } => b'C',
            Self::Pages { .. } => b'P',
        }
    }

    fn encode(&self) -> Result<Vec<u8>, String> {
        let input = match *self {
            Self::Search { query } => query,
            Self::Chapters { title_id } => title_id,
            Self::Pages { chapter_id } => chapter_id,
        };
        if !valid_text(input, 1024) {
            return Err("Invalid provider request input".into());
        }
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_REQUEST_BYTES {
            return Err("Provider request is too large".into());
        }
        Ok(bytes)
    }
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum CatalogRequest {
    Get {
        get: String,
        #[serde(default)]
        format: CatalogFormat,
    },
}

pub struct PluginStore {
    directory: PathBuf,
    credentials: Arc<dyn CredentialBackend>,
}

impl PluginStore {
    pub fn open() -> Result<Self, String> {
        let dirs = ProjectDirs::from("dev", "zanui", "ZanUI")
            .ok_or("Could not locate the app data directory")?;
        Ok(Self::at(dirs.data_local_dir().join("manga-providers")))
    }

    fn at(directory: PathBuf) -> Self {
        Self {
            directory,
            credentials: Arc::new(OsCredentials("zanui.manga-provider")),
        }
    }

    pub fn list(&self) -> Result<Vec<InstalledPlugin>, String> {
        Ok(self
            .installed_ids()?
            .into_iter()
            .map(|id| {
                let mut fingerprint = None;
                let manifest = self.module_path(&id).and_then(|path| {
                    let bytes = read_module(&path)?;
                    let plugin = Self::validate(&id, &bytes)?;
                    fingerprint = Some(Sha256::digest(&bytes).into());
                    Ok(plugin.manifest)
                });
                let trusted = fingerprint.is_some_and(|hash| {
                    self.approval_path(&id)
                        .is_ok_and(|path| read_approval(&path) == Some(hash))
                });
                InstalledPlugin {
                    id,
                    manifest,
                    trusted,
                    fingerprint,
                }
            })
            .collect())
    }

    /// Validates the module and reads its guest manifest without checking trust.
    pub fn load(&self, id: &str) -> Result<MangaPlugin, String> {
        Self::validate(id, &read_module(&self.module_path(id)?)?)
    }

    /// Checks approval before executing even the guest manifest export.
    pub fn load_verified(&self, id: &str) -> Result<MangaPlugin, VerifiedLoadError> {
        let module = self.module_path(id).map_err(VerifiedLoadError::Other)?;
        let approval = self.approval_path(id).map_err(VerifiedLoadError::Other)?;
        // Read the module first so a pre-uninstall approval cannot authorize a new copy.
        let bytes = read_module(&module).map_err(VerifiedLoadError::Other)?;
        let fingerprint = Sha256::digest(&bytes).into();
        if read_approval(&approval) != Some(fingerprint) {
            return Err(VerifiedLoadError::Unverified);
        }
        let mut plugin = Self::validate(id, &bytes).map_err(VerifiedLoadError::Other)?;
        if plugin.manifest.api_key {
            plugin.api_key_scope = Some(
                self.api_key_scope(id, fingerprint)
                    .map_err(VerifiedLoadError::Other)?,
            );
        }
        Ok(plugin)
    }

    fn validate(id: &str, bytes: &[u8]) -> Result<MangaPlugin, String> {
        let plugin = MangaPlugin::compile(bytes)?;
        if plugin.manifest.id != id {
            return Err("Plugin ID does not match the installed filename".into());
        }
        Ok(plugin)
    }

    pub fn install(&self, path: &Path) -> Result<InstalledPlugin, String> {
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wasm"))
        {
            return Err("Select a .wasm file".into());
        }
        let bytes = read_module(path)?;
        let manifest = MangaPlugin::compile(&bytes)?.manifest;
        let fingerprint = Some(Sha256::digest(&bytes).into());
        fs::create_dir_all(&self.directory)
            .map_err(|e| format!("Could not create the plugin directory: {e}"))?;
        let _lock = self.lock_mutations()?;
        let ids = self.installed_ids()?;
        if ids.contains(&manifest.id) {
            return Err(
                "A plugin with this ID is already installed; remove it before reinstalling".into(),
            );
        }
        if ids.len() >= MAX_PLUGINS {
            return Err(format!(
                "At most {MAX_PLUGINS} manga providers can be installed"
            ));
        }
        let id = manifest.id.clone();
        let target = self.module_path(&id)?;
        self.clear_saved_api_key(&id)?;
        clear_approval(&self.approval_path(&id)?)?;
        self.publish_staged(&bytes, |stage| {
            // Publish the complete copy without overwriting an existing plugin.
            fs::hard_link(stage, target).map_err(|e| format!("Could not install plugin: {e}"))
        })?;
        Ok(InstalledPlugin {
            id,
            manifest: Ok(manifest),
            trusted: false,
            fingerprint,
        })
    }

    pub fn trust(&self, id: &str, expected: [u8; 32]) -> Result<(), String> {
        let module = self.module_path(id)?;
        let approval = self.approval_path(id)?;
        let _lock = self.lock_mutations()?;
        let bytes = read_module(&module)?;
        let fingerprint: [u8; 32] = Sha256::digest(&bytes).into();
        if fingerprint != expected {
            return Err(
                "Plugin bytes changed; review the current plugin before trusting it".into(),
            );
        }
        Self::validate(id, &bytes)?;
        if read_module(&module)? != bytes {
            return Err(
                "Plugin bytes changed; review the current plugin before trusting it".into(),
            );
        }
        if self
            .saved_key_fingerprint(id)?
            .is_some_and(|previous| previous != fingerprint)
        {
            self.clear_saved_api_key(id)?;
        }
        self.publish_staged(&fingerprint, |stage| {
            // Replace the sidecar entry; never open it for writing or follow a symlink.
            fs::rename(stage, approval).map_err(|e| format!("Could not save plugin approval: {e}"))
        })
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let module = self.module_path(id)?;
        let approval = self.approval_path(id)?;
        let _lock = self.lock_mutations()?;
        self.clear_saved_api_key(id)?;
        fs::remove_file(module).map_err(|e| format!("Could not remove plugin: {e}"))?;
        clear_approval(&approval).map_err(|e| format!("Plugin was removed, but {e}"))
    }

    /// Store a key only for the reviewed, approved build. No key material is written to disk.
    pub fn set_api_key(&self, id: &str, expected: [u8; 32], key: &str) -> Result<(), String> {
        validate_api_key(key)?;
        let _lock = self.lock_mutations()?;
        let scope = self.approved_api_key_scope(id, expected)?;
        if self.saved_key_fingerprint(id)? != Some(expected) {
            self.clear_saved_api_key(id)?;
            // Publish only a lookup reference first, so even a failed keyring
            // write can be cleaned up on a later uninstall or reconfiguration.
            self.publish_staged(&expected, |stage| {
                fs::rename(stage, &scope.reference)
                    .map_err(|_| "Could not save the provider API key reference".into())
            })?;
        }
        #[cfg(unix)]
        File::open(&self.directory)
            .and_then(|directory| directory.sync_all())
            .map_err(|_| "Could not sync the provider API key reference")?;
        scope
            .credentials
            .set(&scope.key_id, key)
            .map_err(api_key_error)
    }

    pub fn clear_api_key(&self, id: &str, expected: [u8; 32]) -> Result<(), String> {
        let _lock = self.lock_mutations()?;
        self.approved_api_key_scope(id, expected)?;
        self.clear_saved_api_key(id)
    }

    fn approved_api_key_scope(&self, id: &str, expected: [u8; 32]) -> Result<ApiKeyScope, String> {
        let plugin = self.load_verified(id).map_err(|error| error.to_string())?;
        plugin
            .api_key_scope
            .filter(|scope| scope.fingerprint == expected)
            .ok_or_else(|| {
                "API keys can only be managed for the approved build that requested one".into()
            })
    }

    fn api_key_scope(&self, id: &str, fingerprint: [u8; 32]) -> Result<ApiKeyScope, String> {
        let directory = self
            .directory
            .canonicalize()
            .map_err(|_| "Could not identify the provider profile")?;
        let mut hash = Sha256::new();
        hash.update(directory.as_os_str().as_encoded_bytes());
        hash.update([0]);
        hash.update(id.as_bytes());
        hash.update(fingerprint);
        use std::fmt::Write as _;
        let mut key_id = format!("{id}:");
        for byte in hash.finalize() {
            write!(key_id, "{byte:02x}").expect("writing to a String cannot fail");
        }
        Ok(ApiKeyScope {
            key_id,
            credentials: Arc::clone(&self.credentials),
            fingerprint,
            approval: self.approval_path(id)?,
            reference: self.provider_path(id, "key-ref")?,
        })
    }

    fn saved_key_fingerprint(&self, id: &str) -> Result<Option<[u8; 32]>, String> {
        let path = self.provider_path(id, "key-ref")?;
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(_) => Err("Could not inspect the provider API key reference".into()),
            Ok(_) => read_approval(&path)
                .map(Some)
                .ok_or_else(|| "Invalid provider API key reference".into()),
        }
    }

    fn clear_saved_api_key(&self, id: &str) -> Result<(), String> {
        if let Some(fingerprint) = self.saved_key_fingerprint(id)? {
            let scope = self.api_key_scope(id, fingerprint)?;
            scope
                .credentials
                .delete(&scope.key_id)
                .map_err(api_key_error)?;
            clear_approval(&scope.reference)
                .map_err(|_| "Could not remove the provider API key reference")?;
        }
        Ok(())
    }

    // Serialize app writers across processes, particularly trust vs. same-byte reinstalls.
    fn lock_mutations(&self) -> Result<File, String> {
        let meta = fs::symlink_metadata(&self.directory)
            .map_err(|e| format!("Could not inspect plugin directory: {e}"))?;
        if !meta.is_dir() {
            return Err("Plugin directory must be a real directory".into());
        }
        let path = self.directory.join(".store.lock");
        let file = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                let meta = fs::symlink_metadata(&path)
                    .map_err(|e| format!("Could not inspect plugin store lock: {e}"))?;
                if !meta.is_file() {
                    return Err("Plugin store lock must be a regular file".into());
                }
                OpenOptions::new().write(true).open(&path)
            }
            result => result,
        }
        .map_err(|e| format!("Could not open plugin store lock: {e}"))?;
        file.lock()
            .map_err(|e| format!("Could not lock plugin store: {e}"))?;
        Ok(file)
    }

    fn publish_staged(
        &self,
        bytes: &[u8],
        publish: impl FnOnce(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        let stage = self.directory.join(format!(
            ".staging-{}-{}",
            std::process::id(),
            STAGING_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&stage)
            .map_err(|e| format!("Could not stage plugin: {e}"))?;
        let result = (|| {
            file.write_all(bytes)
                .and_then(|()| file.sync_all())
                .map_err(|e| format!("Could not save staged plugin data: {e}"))?;
            drop(file);
            publish(&stage)
        })();
        let _ = fs::remove_file(stage);
        result
    }

    fn module_path(&self, id: &str) -> Result<PathBuf, String> {
        self.provider_path(id, "wasm")
    }

    fn approval_path(&self, id: &str) -> Result<PathBuf, String> {
        self.provider_path(id, "trust")
    }

    fn provider_path(&self, id: &str, extension: &str) -> Result<PathBuf, String> {
        if !valid_id(id) {
            return Err("Invalid plugin ID".into());
        }
        Ok(self
            .directory
            .join(format!("{FILE_PREFIX}{id}.{extension}")))
    }

    fn installed_ids(&self) -> Result<Vec<String>, String> {
        let entries = match fs::read_dir(&self.directory) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(format!("Could not list manga providers: {e}")),
        };
        let mut ids = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| format!("Could not read plugin directory entry: {e}"))?;
            if let Some(id) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_prefix(FILE_PREFIX))
                .and_then(|name| name.strip_suffix(".wasm"))
                .filter(|id| valid_id(id))
            {
                ids.push(id.to_owned());
            }
        }
        ids.sort_unstable();
        Ok(ids)
    }
}

fn read_approval(path: &Path) -> Option<[u8; 32]> {
    let mut fingerprint = [0; 32];
    let mut file = crate::persistence::open_regular_import(path).ok()?;
    if file.metadata().ok()?.len() != fingerprint.len() as u64 {
        return None;
    }
    file.read_exact(&mut fingerprint).ok()?;
    (file.read(&mut [0]).ok()? == 0).then_some(fingerprint)
}

fn clear_approval(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("could not clear plugin approval: {e}")),
    }
}

fn valid_id(id: &str) -> bool {
    id.len() <= 64
        && id.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn valid_text(value: &str, max_bytes: usize) -> bool {
    value.len() <= max_bytes && !value.trim().is_empty() && !value.chars().any(char::is_control)
}

fn read_module(path: &Path) -> Result<Vec<u8>, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("Could not inspect plugin: {e}"))?;
    if !meta.is_file() || meta.len() > MAX_MODULE_BYTES as u64 {
        return Err("Plugin must be a regular file no larger than 2 MiB".into());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| {
            file.take((MAX_MODULE_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
        })
        .map_err(|e| format!("Could not read plugin: {e}"))?;
    if bytes.len() > MAX_MODULE_BYTES {
        return Err("Plugin is larger than 2 MiB".into());
    }
    Ok(bytes)
}

#[derive(Clone)]
struct ApiKeyScope {
    key_id: String,
    credentials: Arc<dyn CredentialBackend>,
    fingerprint: [u8; 32],
    approval: PathBuf,
    reference: PathBuf,
}

impl ApiKeyScope {
    fn load(&self) -> Result<HeaderValue, String> {
        if read_approval(&self.approval) != Some(self.fingerprint) {
            return Err("The manga provider is no longer approved for this API key".into());
        }
        if read_approval(&self.reference) != Some(self.fingerprint) {
            return Err(api_key_error(CredentialError::Missing));
        }
        let key = Zeroizing::new(self.credentials.get(&self.key_id).map_err(api_key_error)?);
        validate_api_key(key.as_str())?;
        let mut header =
            HeaderValue::from_str(&key).map_err(|_| api_key_error(CredentialError::Invalid))?;
        header.set_sensitive(true);
        Ok(header)
    }
}

fn validate_api_key(key: &str) -> Result<(), String> {
    if key.is_empty()
        || key.len() > MAX_API_KEY_BYTES
        || !key.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err("Use an API key of 1–1024 printable ASCII characters with no spaces".into());
    }
    Ok(())
}

fn api_key_error(error: CredentialError) -> String {
    match error {
        CredentialError::Missing => {
            "This provider needs an API key. Set one in Settings → Manga Providers."
        }
        CredentialError::Unavailable | CredentialError::Denied => {
            "The OS credential store is unavailable or locked. Unlock it and retry."
        }
        CredentialError::Invalid => {
            "The OS credential store rejected the provider API key or returned invalid data."
        }
    }
    .into()
}

#[derive(Clone)]
pub struct MangaPlugin {
    engine: Engine,
    module: Module,
    manifest: PluginManifest,
    api_key_scope: Option<ApiKeyScope>,
}

impl MangaPlugin {
    fn compile(bytes: &[u8]) -> Result<Self, String> {
        // Wasmi 2 runs the start function during instantiation, so reject it up front.
        for payload in wasmparser::Parser::new(0).parse_all(bytes) {
            if matches!(
                payload.map_err(|e| format!("Invalid WebAssembly module: {e}"))?,
                wasmparser::Payload::StartSection { .. }
            ) {
                return Err("Plugin must not have a start function".into());
            }
        }
        let mut config = Config::default();
        config
            .consume_fuel(true)
            .wasm_multi_memory(false)
            .enforced_limits(wasmi::EnforcedLimits::strict());
        let engine = Engine::new(&config);
        let module =
            Module::new(&engine, bytes).map_err(|e| format!("Invalid WebAssembly module: {e}"))?;
        if module.imports().next().is_some() {
            return Err("Manga provider plugins may not import host functions or WASI".into());
        }
        let (mut store, instance, memory) = Self::instantiate(&engine, &module)?;
        let manifest = instance
            .get_typed_func::<(), i64>(&store, "zanui_manifest")
            .map_err(|_| "Missing or invalid zanui_manifest export")?;
        instance
            .get_typed_func::<i32, i32>(&store, "zanui_alloc")
            .map_err(|_| "Missing or invalid zanui_alloc export")?;
        instance
            .get_typed_func::<(i32, i32), i64>(&store, "zanui_request")
            .map_err(|_| "Missing or invalid zanui_request export")?;
        let result = manifest
            .call(&mut store, ())
            .map_err(|e| format!("Plugin manifest call failed: {e}"))?;
        let manifest: PluginManifest = read_json(memory, &store, result, MAX_MANIFEST_BYTES)?;
        match manifest.api_version {
            OFFLINE_API_VERSION => {
                if manifest.catalog_host.is_some() || manifest.api_key {
                    return Err(
                        "API version 1 must not declare a catalog_host or request an API key"
                            .into(),
                    );
                }
            }
            API_VERSION => {
                if !manifest.catalog_host.as_deref().is_some_and(|host| {
                    public_hostname(host)
                        && reqwest::Url::parse(&format!("https://{host}/"))
                            .is_ok_and(|url| url.domain() == Some(host))
                }) {
                    return Err(
                        "API version 2 requires a bare canonical public catalog_host".into(),
                    );
                }
                instance
                    .get_typed_func::<(i32, i32), i64>(&store, "zanui_response")
                    .map_err(|_| "Missing or invalid zanui_response export")?;
            }
            version => {
                return Err(format!(
                    "Unsupported manga provider API version {version}; expected 1 or 2"
                ));
            }
        }
        if !valid_id(&manifest.id)
            || !valid_text(&manifest.name, 128)
            || !valid_text(&manifest.version, 64)
        {
            return Err("Invalid manga provider ID, name, or version".into());
        }
        Ok(Self {
            engine,
            module,
            manifest,
            api_key_scope: None,
        })
    }

    pub fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    pub fn search(&self, query: &str) -> Result<Vec<ProviderTitle>, String> {
        let mut titles = self.request(Request::Search { query })?;
        filter_titles(
            &mut titles,
            self.manifest.title_ratings,
            TitleFilter::AllAges,
        );
        Ok(titles)
    }

    pub fn chapters(&self, title_id: &str) -> Result<Vec<ProviderChapter>, String> {
        self.request(Request::Chapters { title_id })
    }

    /// Returns untrusted descriptors only; this does not fetch page URLs.
    pub fn pages(&self, chapter_id: &str) -> Result<Vec<ProviderPage>, String> {
        self.request(Request::Pages { chapter_id })
    }

    pub async fn search_online(
        &self,
        query: &str,
        approved_host: Option<&str>,
    ) -> Result<Vec<ProviderTitle>, String> {
        self.search_online_rated(query, approved_host, TitleFilter::AllAges)
            .await
    }

    pub async fn search_online_rated(
        &self,
        query: &str,
        approved_host: Option<&str>,
        filter: TitleFilter,
    ) -> Result<Vec<ProviderTitle>, String> {
        let mut titles = self
            .request_online(Request::Search { query }, approved_host)
            .await?;
        filter_titles(&mut titles, self.manifest.title_ratings, filter);
        Ok(titles)
    }

    pub async fn chapters_online(
        &self,
        title_id: &str,
        approved_host: Option<&str>,
    ) -> Result<Vec<ProviderChapter>, String> {
        self.request_online(Request::Chapters { title_id }, approved_host)
            .await
    }

    /// For v2 this may fetch catalog JSON, but never fetches the returned page URLs.
    pub async fn pages_online(
        &self,
        chapter_id: &str,
        approved_host: Option<&str>,
    ) -> Result<Vec<ProviderPage>, String> {
        self.request_online(Request::Pages { chapter_id }, approved_host)
            .await
    }

    async fn request_online<T: DeserializeOwned + Send + 'static>(
        &self,
        request: Request<'_>,
        approved_host: Option<&str>,
    ) -> Result<T, String> {
        self.request_online_with(request, approved_host, |host, url, format| async move {
            catalog_url(&host, &url)?;
            let key = self.catalog_api_key().await?;
            fetch_catalog(&host, &url, key, format).await
        })
        .await
    }

    async fn catalog_api_key(&self) -> Result<Option<HeaderValue>, String> {
        if !self.manifest.api_key {
            return Ok(None);
        }
        let scope = self
            .api_key_scope
            .clone()
            .ok_or("An approved provider build is required to use a saved API key")?;
        tokio::task::spawn_blocking(move || scope.load().map(Some))
            .await
            .map_err(|_| "Could not load the provider API key")?
    }

    async fn request_online_with<T, F>(
        &self,
        request: Request<'_>,
        approved_host: Option<&str>,
        fetch: impl FnOnce(String, String, CatalogFormat) -> F,
    ) -> Result<T, String>
    where
        T: DeserializeOwned + Send + 'static,
        F: Future<Output = Result<Vec<u8>, String>>,
    {
        if self.manifest.api_version == OFFLINE_API_VERSION {
            return self
                .call_guest_blocking("zanui_request", request.encode()?, CALL_FUEL)
                .await;
        }

        let host = self
            .manifest
            .catalog_host
            .as_deref()
            .filter(|host| Some(*host) == approved_host)
            .ok_or("Manga provider catalog host has not been approved")?;
        let CatalogRequest::Get { get, format } = self
            .call_guest_blocking("zanui_request", request.encode()?, CALL_FUEL)
            .await?;
        if format == CatalogFormat::Html && self.manifest.api_key {
            return Err("HTML catalog requests cannot use an API key".into());
        }
        let body = fetch(host.to_owned(), get, format).await?;
        let marker_len = usize::from(format == CatalogFormat::Html);
        if body.is_empty() || body.len() > MAX_CATALOG_INPUT_BYTES - marker_len {
            return Err("Catalog response is empty or exceeds the size limit".into());
        }
        let input = match format {
            CatalogFormat::Json => {
                // Keep the existing JSON ABI byte-for-byte.
                serde_json::from_slice::<serde_json::Value>(&body)
                    .map_err(|_| "Catalog response is not valid JSON")?;
                body
            }
            CatalogFormat::Html => {
                std::str::from_utf8(&body).map_err(|_| "Catalog HTML is not valid UTF-8")?;
                let mut input = Vec::with_capacity(body.len() + 1);
                input.push(request.html_operation());
                input.extend_from_slice(&body);
                input
            }
        };
        let fuel = match format {
            CatalogFormat::Json => CATALOG_RESPONSE_FUEL,
            CatalogFormat::Html => HTML_RESPONSE_FUEL,
        };
        self.call_guest_blocking("zanui_response", input, fuel)
            .await
    }

    async fn call_guest_blocking<T: DeserializeOwned + Send + 'static>(
        &self,
        export: &'static str,
        bytes: Vec<u8>,
        fuel: u64,
    ) -> Result<T, String> {
        let plugin = self.clone();
        tokio::task::spawn_blocking(move || plugin.call_guest(export, &bytes, fuel))
            .await
            .map_err(|e| format!("Plugin task failed: {e}"))?
    }

    fn instantiate(
        engine: &Engine,
        module: &Module,
    ) -> Result<(Store<StoreLimits>, Instance, Memory), String> {
        let limits = StoreLimitsBuilder::new()
            .memory_size(MAX_MEMORY_BYTES)
            .table_elements(4096)
            .instances(1)
            .memories(1)
            .tables(1)
            .build();
        let mut store = Store::new(engine, limits);
        store.limiter(|limits| limits);
        store.set_fuel(CALL_FUEL).map_err(|e| e.to_string())?;
        let instance = Linker::new(engine)
            .instantiate_and_start(&mut store, module)
            .map_err(|e| format!("Could not instantiate plugin: {e}"))?;
        let memory = instance
            .get_memory(&store, "memory")
            .ok_or("Plugin must export memory")?;
        Ok((store, instance, memory))
    }

    fn request<T: DeserializeOwned>(&self, request: Request<'_>) -> Result<T, String> {
        if self.manifest.api_version != OFFLINE_API_VERSION {
            return Err("API version 2 requires an approved online catalog request".into());
        }
        self.call_guest("zanui_request", &request.encode()?, CALL_FUEL)
    }

    fn call_guest<T: DeserializeOwned>(
        &self,
        export: &str,
        bytes: &[u8],
        fuel: u64,
    ) -> Result<T, String> {
        // Fresh instances keep calls independent and reclaim all guest allocations on return.
        let (mut store, instance, memory) = Self::instantiate(&self.engine, &self.module)?;
        store.set_fuel(fuel).map_err(|e| e.to_string())?;
        let alloc = instance
            .get_typed_func::<i32, i32>(&store, "zanui_alloc")
            .map_err(|e| e.to_string())?;
        let call = instance
            .get_typed_func::<(i32, i32), i64>(&store, export)
            .map_err(|e| e.to_string())?;
        let len = bytes.len() as i32;
        let ptr = alloc
            .call(&mut store, len)
            .map_err(|e| format!("Plugin allocation failed: {e}"))?;
        memory
            .write(&mut store, ptr as u32 as usize, bytes)
            .map_err(|_| "Plugin returned an invalid request buffer")?;
        let result = call
            .call(&mut store, (ptr, len))
            .map_err(|e| format!("Plugin {export} failed: {e}"))?;
        read_json(memory, &store, result, MAX_RESPONSE_BYTES)
    }
}

fn read_json<T: DeserializeOwned>(
    memory: Memory,
    store: &Store<StoreLimits>,
    packed: i64,
    max: usize,
) -> Result<T, String> {
    let packed = packed as u64;
    let ptr = (packed >> 32) as usize;
    let len = packed as u32 as usize;
    if len == 0 || len > max {
        return Err("Plugin JSON output is empty or exceeds the size limit".into());
    }
    let bytes = ptr
        .checked_add(len)
        .and_then(|end| memory.data(store).get(ptr..end))
        .ok_or("Plugin returned an out-of-bounds JSON buffer")?;
    serde_json::from_slice(bytes).map_err(|e| format!("Invalid plugin JSON: {e}"))
}

#[cfg(test)]
mod tests;
