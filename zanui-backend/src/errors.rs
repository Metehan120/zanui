#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    #[error("Cache does not exist")]
    DoesNotExist,
}
