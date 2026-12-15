use super::super::{ACCOUNT_IO, LIBRARY_IO, Queue, completed, sync::Progress};
use std::{
    collections::BTreeMap,
    future::Future,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::{runtime::Handle, sync::oneshot};
use zanui::backend::{
    account::{AccountStore, SavedAccount, Token},
    community::{AccountClient, Viewer},
    library::{Entry, Library, LibraryStore, RemovalStamp},
};

pub(super) const CLIENT_ID: &str = "54801";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(70);

// The route's async work has no UI Context. Enqueue on the workspace's existing
// storage queues (and their drain), never on a second catalog writer.
async fn queued<T: Send + 'static>(
    queue: &'static Queue,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    completed(queue.submit(&Handle::current(), work)).await
}

fn store() -> Result<AccountStore, String> {
    Ok(AccountStore::at(
        LibraryStore::open()?.path().with_file_name("account.rkyv"),
    ))
}

#[derive(Clone)]
pub(super) struct Profile {
    pub(super) viewer: Arc<Viewer>,
    pub(super) storage_warning: Option<String>,
}

#[derive(Clone)]
struct Identity {
    client: AccountClient,
    profile: Profile,
}

#[derive(Default)]
enum Session {
    #[default]
    Unrestored,
    SignedOut,
    Connected(Identity),
}

static SESSION: Mutex<Session> = Mutex::new(Session::Unrestored);

fn session() -> MutexGuard<'static, Session> {
    SESSION.lock().unwrap_or_else(|error| error.into_inner())
}

impl Identity {
    fn new(client: AccountClient, viewer: Viewer, saved: Result<(), String>) -> Self {
        let storage_warning = saved.err().map(|error| format!(
            "Signed in for this session. Secure storage could not confirm the save: {error} No plaintext token was saved. A previous or partially saved sign-in may still exist."
        ));
        Self {
            client,
            profile: Profile {
                viewer: Arc::new(viewer),
                storage_warning,
            },
        }
    }
}

impl Session {
    fn identity(&self, owner: u32) -> Result<Identity, String> {
        match self {
            Self::Connected(identity) if identity.profile.viewer.id == owner => {
                Ok(identity.clone())
            }
            _ => Err("The AniList sign-in changed. Reopen the account page.".into()),
        }
    }

    fn update(&mut self, previous: &Profile, viewer: Viewer) -> Result<Profile, String> {
        if viewer.id != previous.viewer.id {
            return Err(
                "The credential belongs to a different AniList account. Sign out and reconnect."
                    .into(),
            );
        }
        match self {
            Self::Connected(current) if Arc::ptr_eq(&current.profile.viewer, &previous.viewer) => {
                current.profile.viewer = Arc::new(viewer);
                Ok(current.profile.clone())
            }
            _ => Err("The AniList profile changed while refreshing.".into()),
        }
    }
}

pub(super) fn current() -> Option<Profile> {
    match &*session() {
        Session::Connected(identity) => Some(identity.profile.clone()),
        _ => None,
    }
}

// The callers hold ACTIVE while restoring, replacing, or forgetting a session.
pub(super) async fn load() -> Result<Option<Profile>, String> {
    if !matches!(*session(), Session::Unrestored) {
        return Ok(current());
    }
    if let Some(saved) = queued(&ACCOUNT_IO, || store()?.load()).await? {
        let client = AccountClient::new(&saved.access_token)?;
        catalog(saved.viewer.id, |_| ((), false)).await?;
        *session() = Session::Connected(Identity::new(client, saved.viewer, Ok(())));
    } else {
        *session() = Session::SignedOut;
    }
    Ok(current())
}

pub(super) fn sign_out() {
    // Never fall back to disk after signing out in this process, even if deleting
    // a previously saved credential fails. The storage error still reaches the UI.
    *session() = Session::SignedOut;
}

pub(super) async fn forget() -> Result<(), String> {
    queued(&ACCOUNT_IO, || store()?.clear()).await
}

async fn request<T>(
    work: impl Future<Output = Result<T, String>>,
    failure: &'static str,
) -> Result<T, String> {
    tokio::time::timeout(REQUEST_TIMEOUT, work)
        .await
        .map_err(|_| "AniList did not respond in time")?
        .map_err(|_| failure.into())
}

pub(super) async fn refresh(profile: Profile) -> Result<Profile, String> {
    let identity = session().identity(profile.viewer.id)?;
    if !Arc::ptr_eq(&identity.profile.viewer, &profile.viewer) {
        return Err("The AniList profile changed before refreshing.".into());
    }
    let viewer = request(
        identity.client.viewer(),
        "Could not refresh the AniList profile.",
    )
    .await?;
    // Startup refresh doesn't hold ACTIVE across the network. A sign-out,
    // reconnect, or newer refresh must not be overwritten by a late reply.
    session().update(&profile, viewer)
}

pub(super) fn access_token(input: &str) -> Result<Token, String> {
    let input = input.trim();
    if input.contains("://") {
        let url = reqwest::Url::parse(input).map_err(|_| "Invalid authorization redirect URL.")?;
        let missing = "The redirect URL does not contain an access token.";
        let fragment = url.fragment().ok_or(missing)?;
        let params = reqwest::Url::parse(&format!("https://localhost/?{fragment}"))
            .map_err(|_| "Invalid authorization fragment.")?;
        params
            .query_pairs()
            .find(|(key, _)| key == "access_token")
            .filter(|(_, token)| !token.is_empty())
            .map(|(_, token)| Token::new(token.into_owned()))
            .ok_or_else(|| missing.into())
    } else if input.is_empty() {
        Err("Paste an AniList access token or authorization redirect URL first.".into())
    } else {
        Ok(input.into())
    }
}

pub(super) async fn sign_in(token: Token) -> Result<Profile, String> {
    let client = AccountClient::new(&token)?;
    let viewer = request(
        client.viewer(),
        "Could not verify the AniList sign-in. Check the access token and try again.",
    )
    .await?;
    // Persist ownership before saving the credential. As in egui, forgetting a
    // sign-in (or retrying after a credential-store failure) never unbinds the library.
    catalog(viewer.id, |_| ((), false)).await?;
    let profile = SavedAccount {
        access_token: token.into(),
        viewer: viewer.clone(),
        client_id: CLIENT_ID.into(),
    };
    let saved = queued(&ACCOUNT_IO, move || store()?.save(&profile)).await;
    let identity = Identity::new(client, viewer, saved);
    let profile = identity.profile.clone();
    *session() = Session::Connected(identity);
    Ok(profile)
}

// All binding, acknowledgement and merge writes are fresh read-modify-writes
// on the same FIFO as native library edits. No network request holds that FIFO.
async fn catalog<T: Send + 'static>(
    owner: u32,
    edit: impl FnOnce(&mut Library) -> (T, bool) + Send + 'static,
) -> Result<T, String> {
    queued(&LIBRARY_IO, move || {
        let store = LibraryStore::open()?;
        let mut library = store.load()?;
        let binding = library.owner_id.is_none();
        library.bind_owner(owner)?;
        let (value, changed) = edit(&mut library);
        if binding || changed {
            store.save(&library)?;
        }
        Ok(value)
    })
    .await
}

fn pending_at(library: &Library, id: u32, revision: u64) -> Option<&Entry> {
    library
        .entry(id)
        .filter(|entry| entry.pending_sync() && entry.revision == revision)
}

pub(in crate::yoru_frontend::workspace) type Removed = BTreeMap<u32, RemovalStamp>;

// Submit synchronously at the click, before cooldown or network work. FIFO
// order includes edits already submitted, but not removals submitted later.
pub(super) fn snapshot_removed(
    runtime: &Handle,
    owner: u32,
) -> oneshot::Receiver<Result<Removed, String>> {
    LIBRARY_IO.submit(runtime, move || {
        let mut library = LibraryStore::open()?.load()?;
        library.bind_owner(owner)?;
        Ok(library.removed)
    })
}

pub(super) async fn sync(
    owner: u32,
    push: bool,
    restore: Removed,
    progress: impl Fn(Progress),
) -> Result<usize, String> {
    let client = session().identity(owner)?.client;
    let pending = catalog(owner, move |library| {
        let entries = library
            .entries
            .iter()
            .filter(|entry| push && entry.pending_sync())
            .map(|entry| (entry.media_id, entry.revision))
            .collect::<Vec<_>>();
        (entries, false)
    })
    .await?;

    progress(Progress::Verifying);
    request(
        client.verify_owner(owner),
        "Could not verify the AniList sign-in. Refresh the profile or sign out and reconnect.",
    )
    .await?;
    let total = pending.len();
    for (index, (id, revision)) in pending.into_iter().enumerate() {
        progress(Progress::Uploading {
            current: index + 1,
            total,
        });
        // Recheck after previous requests: edits, exclusions, and removals can
        // invalidate a queued upload without stopping library writes.
        let entry = catalog(owner, move |library| {
            (pending_at(library, id, revision).cloned(), false)
        })
        .await?;
        let Some(entry) = entry else { continue };
        request(
            client.save_entry(&entry),
            "Could not upload a catalog edit. Unconfirmed edits remain pending.",
        )
        .await?;
        catalog(owner, move |library| {
            let unchanged = pending_at(library, id, revision).is_some();
            if unchanged {
                library.acknowledge(id, revision);
            }
            ((), unchanged)
        })
        .await?;
    }

    progress(Progress::Pulling);
    let remote = request(
        client.list(owner),
        "Could not pull the AniList lists. Pending local edits were not discarded.",
    )
    .await?;
    let count = remote.len();
    progress(Progress::Merging);
    catalog(owner, move |library| {
        // Merge only a completed pull, into the current catalog. The backend
        // compares removal stamps and preserves dirty and excluded entries.
        library.merge_remote_with_removed(remote, &restore);
        (count, true)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use zanui::backend::{cache::AnimePage, library::SyncFields};

    #[test]
    fn accepts_raw_token_and_oauth_fragment() {
        assert!(access_token(" abc ").unwrap() == "abc");
        assert!(
            access_token("https://example.com/#access_token=abc%2Bdef&token_type=Bearer").unwrap()
                == "abc+def"
        );
        assert!(access_token("https://example.com/?access_token=abc").is_err());
        assert!(access_token("https://example.com/#access_token=").is_err());
        assert!(access_token(" ").is_err());
    }

    #[test]
    fn changed_excluded_or_readded_entry_invalidates_queued_upload() {
        let page = AnimePage {
            id: 12,
            ..Default::default()
        };
        let mut library = Library::default();
        let original = library.add(&page).revision;
        assert!(pending_at(&library, 12, original).is_some());

        let entry = library.entry_mut(12).unwrap();
        entry.mark_dirty(SyncFields::PROGRESS);
        let edited = entry.revision;
        assert!(pending_at(&library, 12, original).is_none());
        assert!(pending_at(&library, 12, edited).is_some());

        let entry = library.entry_mut(12).unwrap();
        entry.set_sync_disabled(true);
        let excluded = entry.revision;
        assert!(pending_at(&library, 12, edited).is_none());
        assert!(pending_at(&library, 12, excluded).is_none());
        assert!(library.remove(12));
        library.add(&page);
        assert!(pending_at(&library, 12, original).is_none());
        assert!(pending_at(&library, 12, edited).is_none());
        assert!(pending_at(&library, 12, excluded).is_none());
    }

    #[test]
    fn session_only_sign_in_keeps_a_usable_session_for_sync_and_warns() {
        let viewer = Viewer {
            id: 7,
            name: "test".into(),
            avatar: String::new(),
            banner: String::new(),
            site_url: String::new(),
            anime_count: 0,
            episodes_watched: 0,
            minutes_watched: 0,
            mean_score: 0.0,
        };
        let client = AccountClient::new("token").unwrap();
        let identity = Identity::new(client, viewer, Err("keyring unavailable".into()));
        let warning = identity.profile.storage_warning.clone().unwrap();
        assert!(warning.contains("keyring unavailable"));
        assert!(warning.contains("No plaintext token was saved"));
        let session = Session::Connected(identity);
        // Manual and automatic sync both resolve their client through this lookup.
        assert!(session.identity(7).is_ok());
        assert!(session.identity(8).is_err());
        let saved = Identity::new(
            AccountClient::new("token").unwrap(),
            session.identity(7).unwrap().profile.viewer.as_ref().clone(),
            Ok(()),
        );
        assert!(saved.profile.storage_warning.is_none());
    }
}
