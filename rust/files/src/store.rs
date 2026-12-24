/// Carries a status or a short reason, never a URL.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The stored object is bigger than the reader allows.
    #[error("object is larger than allowed")]
    TooLarge,
    #[error("{0}")]
    Failed(String),
}

/// Object storage. It is trusted for nothing: every read is authenticated and
/// its digest checked, and no ETag is ever consulted.
pub trait ObjectStore: Send + Sync + 'static {
    fn put(&self, key: &str, bytes: Vec<u8>)
    -> impl Future<Output = Result<(), StoreError>> + Send;

    /// `None` when there is no such object. `TooLarge` beyond `max` bytes.
    fn get(
        &self,
        key: &str,
        max: usize,
    ) -> impl Future<Output = Result<Option<Vec<u8>>, StoreError>> + Send;

    /// Deleting an absent object succeeds.
    fn delete(&self, key: &str) -> impl Future<Output = Result<(), StoreError>> + Send;

    fn list(&self, prefix: &str) -> impl Future<Output = Result<Vec<String>, StoreError>> + Send;
}
