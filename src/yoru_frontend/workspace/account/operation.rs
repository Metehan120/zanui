use super::super::{ACCOUNT_IO, Job, LIBRARY_IO, Queue, completed};
use std::{collections::VecDeque, future::Future, time::Duration};
use tokio::{runtime::Handle, sync::oneshot};
use zanui::backend::{
    account::{AccountStore, SavedAccount, Token},
    community::{AccountClient, Viewer},
    library::{Entry, Library, LibraryStore},
};

pub(super) const CLIENT_ID: &str = "54801";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(70);

// The route's async work has no UI Context. Enqueue on the workspace's existing
// storage queues (and their drain), never on a second catalog writer.
async fn queued<T: Send + 'static>(
    queue: &'static Queue,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (send, receive) = oneshot::channel();
    let job: Job = Box::new(move || {
        let _ = send.send(work());
    });
    {
        let mut jobs = queue.0.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(jobs) = jobs.as_mut() {
            jobs.push_back(job);
        } else {
            *jobs = Some(VecDeque::from([job]));
            Handle::current().spawn_blocking(move || queue.drain());
        }
    }
    completed(receive).await
}

fn store() -> Result<AccountStore, String> {
    Ok(AccountStore::at(
        LibraryStore::open()?.path().with_file_name("account.rkyv"),
    ))
}

pub(super) async fn load() -> Result<Option<Viewer>, String> {
    queued(&ACCOUNT_IO, || {
        Ok(store()?.load()?.map(|profile| profile.viewer))
    })
    .await
}

pub(super) async fn forget() -> Result<(), String> {
    queued(&ACCOUNT_IO, || store()?.clear()).await
}

async fn client(owner: u32) -> Result<AccountClient, String> {
    queued(&ACCOUNT_IO, move || {
        let profile = store()?
            .load()?
            .filter(|profile| profile.viewer.id == owner)
            .ok_or("The saved sign-in changed. Reopen the account page.")?;
        AccountClient::new(&profile.access_token)
    })
    .await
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

pub(super) async fn refresh(owner: u32) -> Result<Viewer, String> {
    let client = client(owner).await?;
    let viewer = request(
        client.viewer(),
        "Could not refresh the saved AniList profile.",
    )
    .await?;
    if viewer.id != owner {
        return Err(
            "The saved credential belongs to a different AniList account. Sign out and reconnect."
                .into(),
        );
    }
    Ok(viewer)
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

pub(super) async fn sign_in(token: Token) -> Result<(), String> {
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
        viewer,
        client_id: CLIENT_ID.into(),
    };
    queued(&ACCOUNT_IO, move || {
        store()?.save(&profile).map_err(|error| {
            format!("The catalog is bound to account #{}, but saving the sign-in reported an error: {error}", profile.viewer.id)
        })
    }).await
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

pub(super) async fn sync(owner: u32, push: bool) -> Result<usize, String> {
    let client = client(owner).await?;
    request(client.verify_owner(owner), "Could not verify the saved AniList sign-in. Refresh the profile or sign out and reconnect.").await?;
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

    for (id, revision) in pending {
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

    let remote = request(
        client.list(owner),
        "Could not pull the AniList lists. Pending local edits were not discarded.",
    )
    .await?;
    let count = remote.len();
    catalog(owner, move |library| {
        // Merge into the current catalog, not the upload snapshot. Use ordinary
        // pull semantics: never restore a locally removed title implicitly.
        library.merge_remote(remote);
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
}
