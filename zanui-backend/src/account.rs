//! Persistent credentials, independent of the expiring cache.
//!
//! The caller chooses a path in the application's persistent data directory.
//! Tokens live in the OS credential store; the archive holds only profile
//! metadata and credential references.
//! Operations are serialized within this process (the UI also has one writer).
//! A crash between credential creation and metadata publication can leave an
//! unreferenced OS entry, but never destroys the previously saved sign-in.

use std::{
    ffi::OsString,
    fs::{self, File, Metadata, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use rkyv::{Archive, Deserialize, Serialize, rancor::Error, util::AlignedVec};
use sha2::{Digest, Sha256};

use super::community::Viewer;

#[cfg(test)]
mod tests;
mod token;
pub use token::*;

const ACCOUNT_MAGIC: &[u8] = b"ZANUI-ACCOUNT\0";
const ACCOUNT_VERSION: u8 = 2;
const MAX_ACCOUNT_BYTES: u64 = 1024 * 1024;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

// No Debug: this value contains a bearer credential.
#[derive(Clone)]
pub struct SavedAccount {
    pub access_token: ArcToken,
    pub viewer: Viewer,
    pub client_id: String,
}

/// Provider errors deliberately carry no backend strings, which may contain secrets.
#[derive(Clone, Copy, Debug)]
pub enum CredentialError {
    Missing,
    Unavailable,
    Denied,
    Invalid,
}

impl CredentialError {
    fn message(self) -> String {
        match self {
            Self::Missing => "Saved token is missing from the OS credential store. Sign in again.",
            Self::Unavailable => "OS credential store is unavailable or locked. Unlock it and retry; on Linux, enable a Secret Service provider such as GNOME Keyring or KWallet with Secret Service support.",
            Self::Denied => "OS credential store access was denied. Allow ZanUI access, unlock the store, and retry.",
            Self::Invalid => "OS credential store rejected the entry or returned invalid data. Check its configuration and sign in again.",
        }.into()
    }
}

/// Injectable for embedders and deterministic tests; implementations must not log secrets.
pub trait CredentialBackend: Send + Sync {
    fn get(&self, key: &str) -> Result<String, CredentialError>;
    fn set(&self, key: &str, token: &str) -> Result<(), CredentialError>;
    /// Deletion must be idempotent when an entry is already absent.
    fn delete(&self, key: &str) -> Result<(), CredentialError>;
}

pub(super) struct OsCredentials(pub(super) &'static str);

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn provider_error(error: keyring::Error) -> CredentialError {
    match error {
        keyring::Error::NoEntry => CredentialError::Missing,
        keyring::Error::NoStorageAccess(_) => CredentialError::Denied,
        keyring::Error::PlatformFailure(_) => CredentialError::Unavailable,
        _ => CredentialError::Invalid,
    }
}

impl CredentialBackend for OsCredentials {
    fn get(&self, key: &str) -> Result<String, CredentialError> {
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        return keyring::Entry::new(self.0, key)
            .map_err(provider_error)?
            .get_password()
            .map_err(provider_error);
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            let _ = key;
            Err(CredentialError::Unavailable)
        }
    }

    fn set(&self, key: &str, token: &str) -> Result<(), CredentialError> {
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        return keyring::Entry::new(self.0, key)
            .map_err(provider_error)?
            .set_password(token)
            .map_err(provider_error);
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            let _ = (key, token);
            Err(CredentialError::Unavailable)
        }
    }

    fn delete(&self, key: &str) -> Result<(), CredentialError> {
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
        return match keyring::Entry::new(self.0, key)
            .map_err(provider_error)?
            .delete_credential()
        {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(provider_error(error)),
        };
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            let _ = key;
            Err(CredentialError::Unavailable)
        }
    }
}

#[derive(Archive, Deserialize, Serialize)]
struct AccountMetadata {
    credential: String,
    viewer: AccountViewer,
    client_id: String,
    retired: Vec<String>,
}

// Keep the on-disk profile schema independent of the AniList JSON model.
#[derive(Archive, Deserialize, Serialize)]
struct AccountViewer {
    id: u32,
    name: String,
    avatar: String,
    banner: String,
    site_url: String,
    anime_count: u32,
    episodes_watched: u32,
    minutes_watched: u64,
    mean_score: f32,
}

impl From<Viewer> for AccountViewer {
    fn from(viewer: Viewer) -> Self {
        let Viewer {
            id,
            name,
            avatar,
            banner,
            site_url,
            anime_count,
            episodes_watched,
            minutes_watched,
            mean_score,
        } = viewer;
        Self {
            id,
            name,
            avatar,
            banner,
            site_url,
            anime_count,
            episodes_watched,
            minutes_watched,
            mean_score,
        }
    }
}

impl From<&AccountViewer> for Viewer {
    fn from(viewer: &AccountViewer) -> Self {
        Self {
            id: viewer.id,
            name: viewer.name.clone(),
            avatar: viewer.avatar.clone(),
            banner: viewer.banner.clone(),
            site_url: viewer.site_url.clone(),
            anime_count: viewer.anime_count,
            episodes_watched: viewer.episodes_watched,
            minutes_watched: viewer.minutes_watched,
            mean_score: viewer.mean_score,
        }
    }
}

static OPERATIONS: Mutex<()> = Mutex::new(());

#[derive(Clone)]
pub struct AccountStore {
    path: PathBuf,
    credentials: Arc<dyn CredentialBackend>,
}

impl std::fmt::Debug for AccountStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountStore").finish_non_exhaustive()
    }
}

impl AccountStore {
    pub fn at(path: PathBuf) -> Self {
        Self::with_backend(path, Arc::new(OsCredentials("zanui.anilist")))
    }

    pub fn with_backend(path: PathBuf, credentials: Arc<dyn CredentialBackend>) -> Self {
        Self { path, credentials }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read(&self) -> Result<Option<Vec<u8>>, String> {
        let Some(metadata) = regular_metadata(&self.path)? else {
            return Ok(None);
        };
        let mut options = OpenOptions::new();
        options.read(true);
        // Do not follow a substituted symlink or block on a substituted FIFO.
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(0x20000 | 0x800); // O_NOFOLLOW | O_NONBLOCK
        }
        let file = options
            .open(&self.path)
            .map_err(|_| "Could not open saved account".to_string())?;
        let opened = file
            .metadata()
            .map_err(|_| "Could not inspect saved account".to_string())?;
        if !opened.is_file() || !same_file(&metadata, &opened) {
            return Err("Saved account file changed while opening".into());
        }
        // Check the path again before changing permissions or reading metadata.
        let current = regular_metadata(&self.path)?
            .ok_or_else(|| "Saved account file changed while opening".to_string())?;
        if !same_file(&current, &opened) {
            return Err("Saved account file changed while opening".into());
        }
        make_private(&file)?;
        if opened.len() > MAX_ACCOUNT_BYTES {
            return Err("Saved account exceeds the 1 MiB size limit".into());
        }
        let mut bytes = Vec::new();
        file.take(MAX_ACCOUNT_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Could not read saved account".to_string())?;
        if bytes.len() as u64 > MAX_ACCOUNT_BYTES {
            return Err("Saved account exceeds the 1 MiB size limit".into());
        }
        Ok(Some(bytes))
    }

    pub fn load(&self) -> Result<Option<SavedAccount>, String> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Persistence);
        let _guard = OPERATIONS
            .lock()
            .map_err(|_| "Account storage lock failed")?;
        let Some(bytes) = self.read()? else {
            return Ok(None);
        };

        let mut metadata = self.decode_metadata(&bytes)?;
        let token = self
            .credentials
            .get(&self.key(&metadata.credential)?)
            .map_err(CredentialError::message)?;
        let account = normalize(&SavedAccount {
            access_token: token.into(),
            viewer: (&metadata.viewer).into(),
            client_id: metadata.client_id.clone(),
        })?;
        self.cleanup(&mut metadata)?;
        Ok(Some(account))
    }

    /// An explicit sign-in may replace invalid account contents when there
    /// are no recognized credential references, but never a non-file.
    pub fn save(&self, account: &SavedAccount) -> Result<(), String> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Persistence);
        let _guard = OPERATIONS
            .lock()
            .map_err(|_| "Account storage lock failed")?;
        let account = normalize(account)?;
        let mut retired = Vec::new();
        if let Some(bytes) = self.read()?
            && let Some(old) = self.decode_for_explicit_change(&bytes)?
        {
            retired = old.retired;
            retired.push(old.credential);
        }
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| "Could not generate credential identifier")?;
        let credential = random.iter().map(|b| format!("{b:02x}")).collect();
        let mut metadata = AccountMetadata {
            credential,
            viewer: account.viewer.into(),
            client_id: account.client_id,
            retired,
        };
        // Validate and stage metadata before creating a credential. No token is serialized.
        let bytes = encode_metadata(&metadata)?;
        regular_metadata(&self.path)?;
        fs::create_dir_all(self.parent()).map_err(|_| "Could not create account directory")?;
        let key = self.key(&metadata.credential)?;
        self.credentials
            .set(&key, &account.access_token)
            .map_err(CredentialError::message)?;
        // Once rename succeeds, this credential belongs to the committed metadata,
        // even if the subsequent directory sync fails. Never roll it back then.
        let mut published = false;
        if let Err(error) = self.write(&bytes, &mut published) {
            if !published && self.credentials.delete(&key).is_err() {
                return Err(format!(
                    "{error}. An unused OS credential could not be removed; remove ZanUI entries in your credential manager if needed."
                ));
            }
            return Err(error);
        }
        self.cleanup(&mut metadata)
    }

    fn decode_metadata(&self, bytes: &[u8]) -> Result<AccountMetadata, String> {
        const INVALID: &str = "Saved account metadata is invalid; restore it before retrying";
        let (version, payload) = bytes
            .strip_prefix(ACCOUNT_MAGIC)
            .and_then(|bytes| bytes.split_first())
            .ok_or(INVALID)?;
        if *version != ACCOUNT_VERSION {
            return Err("Saved account metadata version is unsupported".into());
        }

        let payload = crate::persistence::verified_payload(payload)?;

        // The header does not preserve the file buffer's alignment.
        let mut aligned = AlignedVec::<16>::with_capacity(payload.len());
        aligned.extend_from_slice(payload);

        let metadata = rkyv::from_bytes::<AccountMetadata, Error>(&aligned).map_err(|_| INVALID)?;
        let valid_id = |id: &str| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit());
        if !valid_id(&metadata.credential)
            || metadata
                .retired
                .iter()
                .any(|id| !valid_id(id) || id == &metadata.credential)
        {
            return Err("Saved account credential references are invalid".into());
        }
        Ok(metadata)
    }

    fn decode_for_explicit_change(&self, bytes: &[u8]) -> Result<Option<AccountMetadata>, String> {
        // Recognize account files independently of archive validity or version so
        // an explicit change cannot silently discard their credential references.
        if bytes.starts_with(ACCOUNT_MAGIC) {
            return self.decode_metadata(bytes).map(Some);
        }
        Ok(None)
    }

    fn key(&self, credential: &str) -> Result<String, String> {
        // Hash the canonical parent plus the native filename without lossy Unicode
        // conversion. Copied metadata cannot retrieve or delete another path's token.
        let parent =
            fs::canonicalize(self.parent()).map_err(|_| "Could not resolve account directory")?;
        let path = parent.join(
            self.path
                .file_name()
                .ok_or("Account path must name a file")?,
        );
        let scope = Sha256::digest(path.as_os_str().as_encoded_bytes());
        let scope: String = scope.iter().map(|byte| format!("{byte:02x}")).collect();
        Ok(format!("{scope}:{credential}"))
    }

    fn cleanup(&self, metadata: &mut AccountMetadata) -> Result<(), String> {
        if metadata.retired.is_empty() {
            return Ok(());
        }
        for id in &metadata.retired {
            self.credentials.delete(&self.key(id)?).map_err(|e| format!(
                "Sign-in metadata was saved, but old OS credentials could not be removed. Retry saving or sign out. {}", e.message()))?;
        }
        // Keep references on disk until all deletions succeed; retries are idempotent.
        metadata.retired.clear();
        self.write(&encode_metadata(metadata)?, &mut false)
    }

    fn write(&self, bytes: &[u8], published: &mut bool) -> Result<(), String> {
        if bytes.len() as u64 > MAX_ACCOUNT_BYTES {
            return Err("Saved account exceeds the 1 MiB size limit".into());
        }
        regular_metadata(&self.path)?;
        let parent = self.parent();
        fs::create_dir_all(parent).map_err(|_| "Could not create account directory".to_string())?;
        let (temp_path, mut temp_file) = self.create_temp()?;
        let result = (|| {
            make_private(&temp_file)?;
            temp_file
                .write_all(&bytes)
                .and_then(|()| temp_file.sync_all())
                .map_err(|_| "Could not write saved account".to_string())?;
            regular_metadata(&self.path)?;
            // Rename replaces the directory entry, never follows the destination.
            fs::rename(&temp_path, &self.path)
                .map_err(|_| "Could not replace saved account".to_string())?;
            *published = true;
            sync_directory(parent)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp_path);
        }
        result
    }

    pub fn clear(&self) -> Result<(), String> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Persistence);
        let _guard = OPERATIONS
            .lock()
            .map_err(|_| "Account storage lock failed")?;
        let Some(bytes) = self.read()? else {
            return Ok(());
        };
        if let Some(metadata) = self.decode_for_explicit_change(&bytes)? {
            for id in std::iter::once(&metadata.credential).chain(&metadata.retired) {
                self.credentials
                    .delete(&self.key(id)?)
                    .map_err(CredentialError::message)?;
            }
        }
        // Never remove the only credential references before deletion succeeds.
        match fs::remove_file(&self.path) {
            Ok(()) => sync_directory(self.parent()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(_) => Err("Could not remove saved account".into()),
        }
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
            .ok_or_else(|| "Account path must name a file".to_string())?;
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
                Err(_) => return Err("Could not create temporary account file".into()),
            }
        }
        Err("Could not create a unique temporary account file".into())
    }
}

fn encode_metadata(metadata: &AccountMetadata) -> Result<Vec<u8>, String> {
    let payload =
        rkyv::to_bytes::<Error>(metadata).map_err(|_| "Could not encode account metadata")?;
    let len = ACCOUNT_MAGIC.len() + 1 + crate::persistence::DIGEST_LEN + payload.len();
    if len as u64 > MAX_ACCOUNT_BYTES {
        return Err("Saved account exceeds the 1 MiB size limit".into());
    }
    let mut bytes = Vec::with_capacity(len);
    bytes.extend_from_slice(ACCOUNT_MAGIC);
    bytes.push(ACCOUNT_VERSION);
    bytes.extend_from_slice(&crate::persistence::digest(&payload));
    bytes.extend_from_slice(&payload);
    Ok(bytes)
}

fn normalize(account: &SavedAccount) -> Result<SavedAccount, String> {
    let input = account.access_token.as_str();
    if input.contains(['\r', '\n']) {
        return Err("Saved account has an invalid access token".into());
    }
    let token = input.trim();
    let token = match token.split_once(char::is_whitespace) {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("Bearer") => rest.trim(),
        _ => token,
    };
    let body = token.trim_end_matches('=');
    if body.is_empty()
        || token.eq_ignore_ascii_case("Bearer")
        || !body
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._~+/".contains(&byte))
    {
        return Err("Saved account has an invalid access token".into());
    }
    if account.viewer.id == 0 || account.viewer.id > i32::MAX as u32 {
        return Err("Saved account viewer ID must be a positive GraphQL Int".into());
    }
    if account.viewer.name.trim().is_empty() || !account.viewer.mean_score.is_finite() {
        return Err("Saved account has an invalid viewer profile".into());
    }
    let mut account = account.clone();
    if token != input {
        account.access_token = token.into();
    }

    account.client_id = account.client_id.trim().to_string();
    Ok(account)
}

fn regular_metadata(path: &Path) -> Result<Option<Metadata>, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(Some(metadata)),
        Ok(_) => Err("Account path must be a regular file, not a symlink or directory".into()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(_) => Err("Could not inspect account path".into()),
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

fn make_private(file: &File) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .and_then(|()| file.sync_all())
            .map_err(|_| "Could not secure account file permissions".to_string())?;
    }
    #[cfg(not(unix))]
    let _ = file;
    Ok(())
}

fn sync_directory(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(|_| "Could not sync account directory".to_string())?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
