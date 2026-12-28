//! Moves stored text envelopes to the active key version.
use crate::{Context, Error, Keyring, StoreError, envelope::parse_text};
use std::future::Future;

/// One sealed column. `id` orders the sweep and must not change.
#[derive(Clone, Debug)]
pub struct SealedRow {
    pub id: String,
    pub context: Context,
    pub sealed: String,
}

/// Storage for one sweep, such as all message bodies.
pub trait ResealStore: Sync {
    /// Where the sweep towards `version` stopped. A different version must
    /// start from the beginning.
    fn cursor(
        &self,
        version: &str,
    ) -> impl Future<Output = Result<Option<String>, StoreError>> + Send;

    /// The next rows with an ID after `after`, in ID order.
    fn page(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<SealedRow>, StoreError>> + Send;

    /// Replaces `old` with `new`. `false` if the row no longer holds `old`.
    fn replace(
        &self,
        id: &str,
        old: &str,
        new: &str,
    ) -> impl Future<Output = Result<bool, StoreError>> + Send;

    fn save_cursor(
        &self,
        version: &str,
        after: &str,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;
}

#[derive(Debug, thiserror::Error)]
pub enum ResealError {
    #[error("the store failed")]
    Store(#[source] StoreError),
    #[error(transparent)]
    Key(#[from] Error),
    /// The sweep stops here and the row keeps its old envelope.
    #[error("row {id:?} was not re-sealed: {error}")]
    Row { id: String, error: Error },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub resealed: u64,
    /// Rows that already used the active version.
    pub current: u64,
    /// Rows that changed during the sweep. A new value uses the active version.
    pub superseded: u64,
}

/// Re-seals every row under the active version, resuming where an earlier
/// sweep to that version stopped.
///
/// A row is replaced only after its old envelope has been opened and the new
/// one opens to the same text. The first row that fails stops the sweep. Old
/// key versions stay readable, so a stopped sweep leaves nothing unreadable.
pub async fn reseal<S: ResealStore>(
    ring: &Keyring,
    store: &S,
    page: usize,
) -> Result<Report, ResealError> {
    let version = ring.active_key()?.version.clone();
    let mut after = store.cursor(&version).await.map_err(ResealError::Store)?;
    let mut report = Report::default();
    loop {
        let rows = store
            .page(after.as_deref(), page.max(1))
            .await
            .map_err(ResealError::Store)?;
        let Some(last) = rows.last().map(|row| row.id.clone()) else {
            return Ok(report);
        };
        for row in rows {
            let new = renewed(ring, &version, &row).map_err(|error| ResealError::Row {
                id: row.id.clone(),
                error,
            })?;
            let Some(new) = new else {
                report.current += 1;
                continue;
            };
            let replaced = store.replace(&row.id, &row.sealed, &new).await;
            if replaced.map_err(ResealError::Store)? {
                report.resealed += 1;
            } else {
                report.superseded += 1;
            }
        }
        store
            .save_cursor(&version, &last)
            .await
            .map_err(ResealError::Store)?;
        after = Some(last);
    }
}

fn renewed(ring: &Keyring, version: &str, row: &SealedRow) -> Result<Option<String>, Error> {
    if parse_text(&row.sealed)?.version == version {
        return Ok(None);
    }
    let text = zeroize::Zeroizing::new(ring.open_string(&row.context, &row.sealed)?);
    let new = ring.seal_string(&row.context, &text)?;
    if zeroize::Zeroizing::new(ring.open_string(&row.context, &new)?) != text {
        return Err(Error::Malformed(
            "the new envelope opened to different text",
        ));
    }
    Ok(Some(new))
}
