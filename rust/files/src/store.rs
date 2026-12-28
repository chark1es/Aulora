/// Carries a status or a short reason, never a URL.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// There is already an object under this key, so nothing was written.
    #[error("object already exists")]
    Exists,
    /// The stored object is bigger than the reader allows.
    #[error("object is larger than allowed")]
    TooLarge,
    #[error("{0}")]
    Failed(String),
}

/// Object storage. It is trusted for nothing: every read is authenticated and
/// its digest checked, and no ETag is ever consulted.
pub trait ObjectStore: Send + Sync + 'static {
    /// Never overwrites: `Exists` when the key is taken.
    fn put(&self, key: &str, bytes: Vec<u8>)
    -> impl Future<Output = Result<(), StoreError>> + Send;

    /// `None` when there is no such object. `TooLarge` beyond `max` bytes.
    fn get(
        &self,
        key: &str,
        max: usize,
    ) -> impl Future<Output = Result<Option<Vec<u8>>, StoreError>> + Send;

    /// The bytes of an object from `from` on, at most `length` of them, and fewer only where it
    /// ends. `None` when there is no such object.
    fn get_part(
        &self,
        key: &str,
        from: usize,
        length: usize,
    ) -> impl Future<Output = Result<Option<Vec<u8>>, StoreError>> + Send;

    /// Deleting an absent object succeeds.
    fn delete(&self, key: &str) -> impl Future<Output = Result<(), StoreError>> + Send;

    fn list(&self, prefix: &str) -> impl Future<Output = Result<Vec<String>, StoreError>> + Send;
}
