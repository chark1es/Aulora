//! MinIO with faults injected in front of it.

use aulora_files::{ObjectStore, S3, StoreError};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
};

/// MinIO with faults in front of it.
pub struct Faults {
    pub inner: S3,
    pub puts: AtomicUsize,
    pub fail_put: AtomicBool,
    pub fail_delete: AtomicBool,
    pub corrupt_get: AtomicBool,
    /// The most that somebody asked for at once with `get_part`.
    pub largest_part: AtomicUsize,
    /// The next upload reports failure and lands only when `land` is called.
    pub delay_put: AtomicBool,
    /// The next upload lands and then reports failure.
    pub lose_ack: AtomicBool,
    delayed: Mutex<Option<(String, Vec<u8>)>>,
}

impl Faults {
    pub fn new(inner: S3) -> Self {
        Self {
            inner,
            puts: AtomicUsize::new(0),
            fail_put: AtomicBool::new(false),
            fail_delete: AtomicBool::new(false),
            corrupt_get: AtomicBool::new(false),
            largest_part: AtomicUsize::new(0),
            delay_put: AtomicBool::new(false),
            lose_ack: AtomicBool::new(false),
            delayed: Mutex::new(None),
        }
    }

    pub async fn land(&self) {
        let (key, bytes) = self.delayed.lock().unwrap().take().expect("a delayed put");
        self.inner.put(&key, bytes).await.unwrap();
    }
}

fn injected() -> StoreError {
    StoreError::Failed("injected".into())
}

impl ObjectStore for Faults {
    async fn put(&self, key: &str, bytes: Vec<u8>) -> Result<(), StoreError> {
        if self.fail_put.swap(false, SeqCst) {
            return Err(injected());
        }
        if self.delay_put.swap(false, SeqCst) {
            *self.delayed.lock().unwrap() = Some((key.into(), bytes));
            return Err(injected());
        }
        self.puts.fetch_add(1, SeqCst);
        self.inner.put(key, bytes).await?;
        if self.lose_ack.swap(false, SeqCst) {
            return Err(injected());
        }
        Ok(())
    }

    async fn get(&self, key: &str, max: usize) -> Result<Option<Vec<u8>>, StoreError> {
        let mut found = self.inner.get(key, max).await?;
        if self.corrupt_get.swap(false, SeqCst)
            && let Some(last) = found.as_mut().and_then(|b| b.last_mut())
        {
            *last ^= 1;
        }
        Ok(found)
    }

    async fn get_part(
        &self,
        key: &str,
        from: usize,
        length: usize,
    ) -> Result<Option<Vec<u8>>, StoreError> {
        self.largest_part.fetch_max(length, SeqCst);
        let mut found = self.inner.get_part(key, from, length).await?;
        if self.corrupt_get.swap(false, SeqCst)
            && let Some(first) = found.as_mut().and_then(|b| b.first_mut())
        {
            *first ^= 1;
        }
        Ok(found)
    }

    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        if self.fail_delete.swap(false, SeqCst) {
            return Err(injected());
        }
        self.inner.delete(key).await
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        self.inner.list(prefix).await
    }
}
