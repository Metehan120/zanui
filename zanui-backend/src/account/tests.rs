use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, AtomicUsize},
};

use super::*;

#[derive(Default)]
struct TestCredentials {
    entries: Mutex<HashMap<String, String>>,
    calls: AtomicUsize,
    deny_deletes: AtomicBool,
}

impl CredentialBackend for TestCredentials {
    fn get(&self, key: &str) -> Result<String, CredentialError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.entries
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or(CredentialError::Missing)
    }

    fn set(&self, key: &str, token: &str) -> Result<(), CredentialError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.entries
            .lock()
            .unwrap()
            .insert(key.into(), token.into());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), CredentialError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if self.deny_deletes.load(Ordering::Relaxed) {
            return Err(CredentialError::Denied);
        }
        self.entries.lock().unwrap().remove(key);
        Ok(())
    }
}

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        let mut random = [0; 16];
        getrandom::fill(&mut random).unwrap();
        let path = std::env::temp_dir().join(format!(
            "zanui-account-test-{}-{:032x}",
            std::process::id(),
            u128::from_ne_bytes(random)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn store(&self) -> (AccountStore, Arc<TestCredentials>) {
        let credentials = Arc::new(TestCredentials::default());
        let store = AccountStore::with_backend(self.0.join("account.rkyv"), credentials.clone());
        (store, credentials)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn account(token: &str) -> SavedAccount {
    SavedAccount {
        access_token: token.into(),
        viewer: Viewer {
            id: 7,
            name: "test viewer".into(),
            avatar: "avatar".into(),
            banner: "banner".into(),
            site_url: "https://anilist.co/user/example".into(),
            anime_count: 9,
            episodes_watched: 123,
            minutes_watched: 4_000_000_000,
            mean_score: 83.5,
        },
        client_id: " test-client ".into(),
    }
}

#[test]
fn unrelated_bytes_can_be_replaced_and_tokens_stay_in_the_keyring() {
    let directory = TestDirectory::new();
    let (store, credentials) = directory.store();
    fs::write(store.path(), b"not an account archive").unwrap();
    assert!(store.load().is_err());
    assert_eq!(credentials.calls.load(Ordering::Relaxed), 0);

    let token = "token-only-in-the-keyring";
    store.save(&account(token)).unwrap();
    let bytes = fs::read(store.path()).unwrap();
    assert!(bytes.starts_with(ACCOUNT_MAGIC));
    assert!(
        !bytes
            .windows(token.len())
            .any(|window| window == token.as_bytes())
    );

    let loaded = store.load().unwrap().unwrap();
    assert_eq!(loaded.access_token.as_str(), token);
    assert_eq!(loaded.client_id, "test-client");
    let expected = account(token).viewer;
    assert_eq!(loaded.viewer.id, expected.id);
    assert_eq!(loaded.viewer.name, expected.name);
    assert_eq!(loaded.viewer.avatar, expected.avatar);
    assert_eq!(loaded.viewer.banner, expected.banner);
    assert_eq!(loaded.viewer.site_url, expected.site_url);
    assert_eq!(loaded.viewer.anime_count, expected.anime_count);
    assert_eq!(loaded.viewer.episodes_watched, expected.episodes_watched);
    assert_eq!(loaded.viewer.minutes_watched, expected.minutes_watched);
    assert_eq!(loaded.viewer.mean_score, expected.mean_score);
}

#[test]
fn recognized_invalid_metadata_is_preserved_without_keyring_access() {
    let directory = TestDirectory::new();
    let (store, credentials) = directory.store();
    let account = account("test-token");
    let mut metadata = AccountMetadata {
        credential: "1".repeat(32),
        viewer: account.viewer.clone().into(),
        client_id: account.client_id.clone(),
        retired: vec![],
    };
    let mut corrupted = encode_metadata(&metadata).unwrap();
    corrupted[ACCOUNT_MAGIC.len() + 1] ^= 1;
    let mut unsupported = encode_metadata(&metadata).unwrap();
    unsupported[ACCOUNT_MAGIC.len()] = ACCOUNT_VERSION + 1;
    metadata.retired.push(metadata.credential.clone());
    let active_also_retired = encode_metadata(&metadata).unwrap();
    metadata.retired[0] = "not-a-credential-id".into();
    let invalid_reference = encode_metadata(&metadata).unwrap();
    let mut truncated = ACCOUNT_MAGIC.to_vec();
    truncated.extend_from_slice(&[ACCOUNT_VERSION, 0]);

    for bytes in [
        truncated,
        corrupted,
        unsupported,
        active_also_retired,
        invalid_reference,
    ] {
        fs::write(store.path(), &bytes).unwrap();
        assert!(store.load().is_err());
        assert!(store.save(&account).is_err());
        assert!(store.clear().is_err());
        assert_eq!(fs::read(store.path()).unwrap(), bytes);
    }
    assert_eq!(credentials.calls.load(Ordering::Relaxed), 0);
}

#[test]
fn rotation_preserves_retired_references_until_keyring_deletion_succeeds() {
    let directory = TestDirectory::new();
    let (store, credentials) = directory.store();
    store.save(&account("old-token")).unwrap();
    let read_metadata = || {
        store
            .decode_metadata(&fs::read(store.path()).unwrap())
            .unwrap()
    };
    let old_id = read_metadata().credential;

    credentials.deny_deletes.store(true, Ordering::Relaxed);
    assert!(store.save(&account("new-token")).is_err());
    let metadata = read_metadata();
    assert_ne!(metadata.credential, old_id);
    assert_eq!(metadata.retired, [old_id]);
    assert!(store.clear().is_err());
    assert_eq!(read_metadata().retired, metadata.retired);
    assert_eq!(credentials.entries.lock().unwrap().len(), 2);

    credentials.deny_deletes.store(false, Ordering::Relaxed);
    assert_eq!(
        store.load().unwrap().unwrap().access_token.as_str(),
        "new-token"
    );
    assert!(read_metadata().retired.is_empty());
    assert_eq!(credentials.entries.lock().unwrap().len(), 1);
    store.clear().unwrap();
    assert!(!store.path().exists());
    assert!(credentials.entries.lock().unwrap().is_empty());
}

struct BrokenCredentials;

impl CredentialBackend for BrokenCredentials {
    fn get(&self, _: &str) -> Result<String, CredentialError> {
        Err(CredentialError::Unavailable)
    }
    fn set(&self, _: &str, _: &str) -> Result<(), CredentialError> {
        Err(CredentialError::Unavailable)
    }
    fn delete(&self, _: &str) -> Result<(), CredentialError> {
        Err(CredentialError::Unavailable)
    }
}

#[test]
fn failed_credential_storage_reports_an_error_and_writes_no_token_to_disk() {
    let directory = TestDirectory::new();
    let store = AccountStore::with_backend(
        directory.0.join("account.rkyv"),
        Arc::new(BrokenCredentials),
    );
    let secret = "SECRET-TOKEN-0123456789";
    assert!(store.save(&account(secret)).is_err());
    for entry in fs::read_dir(&directory.0).unwrap() {
        let bytes = fs::read(entry.unwrap().path()).unwrap_or_default();
        assert!(
            !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
            "token reached disk"
        );
    }
}
