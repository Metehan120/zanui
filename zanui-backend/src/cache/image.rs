use std::sync::{Arc, LazyLock};

use reqwest::{Client, Url, header::CONTENT_TYPE};
use tokio::{sync::Semaphore, task::spawn_blocking};

use super::{
    ImageType,
    service::CacheService,
    storage::{APP_STORAGE, CacheEpoch, Storage, StorageError, now},
};

const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;

fn is_anilist_artwork_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port_or_known_default() == Some(443)
        && url
            .host_str()
            .is_some_and(|host| host == "anilist.co" || host.ends_with(".anilist.co"))
}

#[derive(Debug, thiserror::Error)]
pub enum ImageCacheError {
    #[error("image request failed: {0}")]
    Request(#[from] reqwest::Error),
    #[error("image cache storage failed: {0}")]
    Storage(#[from] StorageError),
    #[error("image cache task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
    #[error("artwork URL must use HTTPS on an AniList host, without credentials or a custom port")]
    InvalidUrl,
    #[error("response is not an image")]
    NotAnImage,
    #[error("image exceeds the 16 MiB limit")]
    TooLarge,
}

pub struct ImageCache {
    storage: Option<Arc<Storage>>,
    client: Client,
    slots: Semaphore,
}

impl ImageCache {
    pub fn new(storage: Arc<Storage>) -> Self {
        Self::with_storage(Some(storage))
    }

    fn with_storage(storage: Option<Arc<Storage>>) -> Self {
        Self {
            storage,
            client: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("create image HTTP client"),
            slots: Semaphore::new(4),
        }
    }

    /// Loads fresh stored bytes or refreshes them, retaining stale bytes on a
    /// failed download. Successful downloads are returned even if storage fails
    /// or does not admit them.
    pub async fn load(&self, url: &str) -> Result<Vec<u8>, ImageCacheError> {
        self.load_with_timestamp(url).await.map(|(bytes, _)| bytes)
    }

    /// Returns bytes and their original Unix fetch timestamp, including for
    /// stale fallback bytes. Reading or decoding an image does not renew its TTL.
    pub async fn load_with_timestamp(&self, url: &str) -> Result<(Vec<u8>, u64), ImageCacheError> {
        self.load_entry(url, false, None)
            .await
            .map(|(bytes, fetched_at, _)| (bytes, fetched_at))
    }

    /// Downloads again even when stored bytes are fresh. On download failure,
    /// returns stored bytes with their original timestamp. The boolean reports
    /// whether the returned bytes have an admitted disk entry.
    pub async fn refresh(&self, url: &str) -> Result<(Vec<u8>, u64, bool), ImageCacheError> {
        self.load_entry(url, true, None).await
    }

    /// Reads fresh or stale stored bytes without networking or waiting for an
    /// in-flight refresh. The original fetch timestamp is never renewed.
    /// As with network loads, only fresh entries count as cache hits.
    pub async fn cached_with_timestamp(
        &self,
        url: &str,
    ) -> Result<Option<(Vec<u8>, u64)>, ImageCacheError> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Image);
        self.validate_url(url)?;
        let storage = self.storage.clone();
        let key = format!("image:{url}");
        let timing = crate::backend::timing::cache_lookup();
        let stored = spawn_blocking(move || {
            let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
            storage
                .unwrap_or_else(|| Arc::clone(&APP_STORAGE))
                .get(&key)
        })
        .await??;
        if stored.as_ref().is_some_and(|entry| entry.is_fresh()) {
            timing.hit();
        }
        Ok(stored.map(|entry| (entry.bytes, entry.fetched_at)))
    }

    pub async fn cache(&self, image: &mut ImageType) -> Result<(), ImageCacheError> {
        let (ImageType::ImageUrl(url) | ImageType::CachedImage(url)) = image else {
            return Ok(());
        };
        let url = url.clone();
        let (_, _, admitted) = self.load_entry(&url, false, None).await?;
        *image = if admitted {
            ImageType::CachedImage(url)
        } else {
            ImageType::ImageUrl(url)
        };
        Ok(())
    }

    fn validate_url(&self, url: &str) -> Result<Url, ImageCacheError> {
        let parsed = Url::parse(url).map_err(|_| ImageCacheError::InvalidUrl)?;
        let allowed = is_anilist_artwork_url(&parsed);
        if !allowed {
            return Err(ImageCacheError::InvalidUrl);
        }
        Ok(parsed)
    }

    /// The parent epoch must come from the same storage as this image cache.
    pub(crate) async fn load_for_parent(
        &self,
        url: &str,
        force: bool,
        epoch: CacheEpoch,
    ) -> Result<(Vec<u8>, u64, bool), ImageCacheError> {
        self.load_entry(url, force, Some(epoch)).await
    }

    async fn load_entry(
        &self,
        url: &str,
        force: bool,
        parent_epoch: Option<CacheEpoch>,
    ) -> Result<(Vec<u8>, u64, bool), ImageCacheError> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Image);
        let parsed = self.validate_url(url)?;
        let service = match &self.storage {
            Some(storage) => CacheService::new(Arc::clone(storage)),
            None => CacheService::shared().await?,
        };
        let key = format!("image:{url}");
        let lease = match parent_epoch {
            Some(epoch) => service.request_with_epoch(&key, epoch).await,
            None => service.request(&key).await,
        };
        let storage = Arc::clone(service.storage());
        let read_key = key.clone();
        let timing = crate::backend::timing::cache_lookup();
        let stored = spawn_blocking(move || {
            let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
            storage.get(&read_key)
        })
        .await?;

        let stored = match stored {
            Ok(Some(entry)) if !force && entry.is_fresh() => {
                timing.hit();
                return Ok((entry.bytes, entry.fetched_at, true));
            }
            Ok(stored) => stored,
            Err(error) => {
                eprintln!("Could not read image cache; downloading instead: {error}");
                None
            }
        };

        let bytes = match self.download(parsed).await {
            Ok(bytes) => bytes,
            Err(error) => {
                // Returning stale data must not extend its storage lifetime.
                return match stored {
                    Some(entry) => Ok((entry.bytes, entry.fetched_at, true)),
                    None => Err(error),
                };
            }
        };

        let fetched_at = now();
        // Retain usable bytes even when an invalidated lease skips the write.
        let bytes = Arc::new(bytes);
        let write_bytes = Arc::clone(&bytes);
        let admitted = match service
            .commit(lease, move |storage| {
                storage.put(&key, &write_bytes, fetched_at)
            })
            .await
        {
            Ok(Some(Ok(admitted))) => admitted,
            Ok(None) => false,
            Ok(Some(Err(error))) => {
                eprintln!("Could not store image cache; using downloaded bytes: {error}");
                false
            }
            Err(error) => {
                eprintln!("Could not finish storing image cache; using downloaded bytes: {error}");
                false
            }
        };
        Ok((Arc::unwrap_or_clone(bytes), fetched_at, admitted))
    }

    async fn download(&self, url: Url) -> Result<Vec<u8>, ImageCacheError> {
        let _permit = self.slots.acquire().await.expect("image semaphore is open");
        let mut response = self.client.get(url).send().await?.error_for_status()?;
        let is_image = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.to_ascii_lowercase().starts_with("image/"));
        if !is_image {
            return Err(ImageCacheError::NotAnImage);
        }
        if response
            .content_length()
            .is_some_and(|size| size > MAX_IMAGE_BYTES as u64)
        {
            return Err(ImageCacheError::TooLarge);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if chunk.len() > MAX_IMAGE_BYTES - bytes.len() {
                return Err(ImageCacheError::TooLarge);
            }
            bytes.extend_from_slice(&chunk);
        }
        if bytes.is_empty() {
            return Err(ImageCacheError::NotAnImage);
        }
        Ok(bytes)
    }
}

pub static IMAGE_CACHE: LazyLock<ImageCache> = LazyLock::new(|| ImageCache::with_storage(None));
