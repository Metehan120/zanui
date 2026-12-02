use std::sync::Arc;

use redb::{TableDefinition, TableHandle, TypeName, Value};

use super::{
    AnimePage,
    storage::{APP_STORAGE, Storage, now},
};

pub type CacheResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

// AnimePage's archived layout changed. Never interpret older payloads as this schema.
pub(super) const METADATA_HEADER: &[u8] = b"ZANUI-METADATA-5";

pub(super) fn versioned_payload(bytes: &[u8]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(METADATA_HEADER.len() + bytes.len());
    payload.extend_from_slice(METADATA_HEADER);
    payload.extend_from_slice(bytes);
    payload
}

impl Value for DBOperation {
    type SelfType<'a> = Self;
    type AsBytes<'a> = Vec<u8>;

    fn fixed_width() -> Option<usize> {
        None
    }

    fn from_bytes<'a>(data: &'a [u8]) -> Self::SelfType<'a>
    where
        Self: 'a,
    {
        decode(data).expect("DBRead Failed")
    }

    fn as_bytes<'a, 'b: 'a>(value: &'a Self::SelfType<'b>) -> Self::AsBytes<'a> {
        versioned_payload(&rkyv::to_bytes::<rkyv::rancor::Error>(value).expect("DBWrite Failed"))
    }

    fn type_name() -> TypeName {
        TypeName::new("DBAnimePageV5")
    }
}

#[derive(Debug, rkyv::Archive, rkyv::Deserialize, rkyv::Serialize)]
pub struct DBOperation {
    pub id: u64,
    pub page: AnimePage,
}

pub(super) fn decode(bytes: &[u8]) -> CacheResult<DBOperation> {
    let bytes = bytes
        .strip_prefix(METADATA_HEADER)
        .ok_or("Unsupported metadata cache schema")?;

    if bytes.as_ptr().addr().is_multiple_of(16) {
        return Ok(rkyv::from_bytes::<DBOperation, rkyv::rancor::Error>(bytes)?);
    }

    let mut aligned = rkyv::util::AlignedVec::<16>::with_capacity(bytes.len());
    aligned.extend_from_slice(bytes);
    Ok(rkyv::from_bytes::<DBOperation, rkyv::rancor::Error>(
        &aligned,
    )?)
}

pub struct DatabaseCache<'a> {
    pub storage: Arc<Storage>,
    pub disk_cache: TableDefinition<'a, u64, DBOperation>,
}

impl<'a> DatabaseCache<'a> {
    pub fn new(disk_cache: TableDefinition<'a, u64, DBOperation>) -> Self {
        Self::with_storage(Arc::clone(&APP_STORAGE), disk_cache)
    }

    pub fn with_storage(
        storage: Arc<Storage>,
        disk_cache: TableDefinition<'a, u64, DBOperation>,
    ) -> Self {
        Self {
            storage,
            disk_cache,
        }
    }

    fn key(&self, key: u64) -> String {
        format!("page:{}:{key}", self.disk_cache.name())
    }

    pub fn write(&self, key: u64, value: AnimePage) -> CacheResult<bool> {
        self.write_at(key, value, now())
    }

    pub fn write_at(&self, key: u64, mut value: AnimePage, fetched_at: u64) -> CacheResult<bool> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        value.fetched_at = fetched_at;
        let record = DBOperation {
            id: key,
            page: value,
        };
        let bytes = rkyv::to_bytes::<rkyv::rancor::Error>(&record)?;
        let page = &record.page;
        Ok(self.storage.put_media(
            &self.key(key),
            &versioned_payload(&bytes),
            fetched_at,
            std::slice::from_ref(page),
        )?)
    }

    pub fn write_if_absent(&self, key: u64, value: AnimePage) -> CacheResult<bool> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        if self
            .storage
            .get(&self.key(key))?
            .is_some_and(|entry| entry.is_fresh())
        {
            return Ok(false);
        }
        self.write(key, value)
    }

    /// The shared budget covers page, query, and image records, so clearing it
    /// removes every persistent cache tier rather than leaving artwork behind.
    pub fn clear(&self) -> CacheResult<()> {
        self.storage.clear()?;
        Ok(())
    }

    pub fn read_entry(&self, key: u64) -> CacheResult<Option<(DBOperation, u64)>> {
        Self::read_entry_from(&self.storage, &self.key(key))
    }

    pub(super) async fn read_entry_async(&self, key: u64) -> Option<(DBOperation, u64)> {
        let storage = Arc::clone(&self.storage);
        let key = self.key(key);
        tokio::task::spawn_blocking(move || Self::read_entry_from(&storage, &key))
            .await
            .ok()?
            .ok()?
    }

    fn read_entry_from(storage: &Storage, key: &str) -> CacheResult<Option<(DBOperation, u64)>> {
        let _activity = crate::backend::timing::span(crate::backend::timing::Category::Cache);
        storage
            .get(key)?
            .map(|entry| decode(&entry.bytes).map(|value| (value, entry.fetched_at)))
            .transpose()
    }

    pub fn read(&self, key: u64) -> CacheResult<Option<DBOperation>> {
        Ok(self.read_entry(key)?.map(|(value, _)| value))
    }
}
