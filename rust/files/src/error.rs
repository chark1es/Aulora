use crate::{Loss, StoreError};

/// Messages never carry keys, plaintext or URLs.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Also the answer for a file that does not exist.
    #[error("denied")]
    Denied,
    #[error("save ID reused with a different payload")]
    Reused,
    #[error("retry epoch expired")]
    Expired,
    #[error("stage is no longer live, unclaimed and verified")]
    StageLost,
    #[error("the head or branch moved since it was read")]
    Moved,
    #[error("the revision's bytes are no longer retained")]
    Gone,
    #[error("the revision's bytes were lost before a restore")]
    Lost,
    /// A restore found these, and they were not all accepted. Nothing changed.
    #[error("{} stored objects are missing or altered", .0.len())]
    Losses(Vec<Loss>),
    /// The host has no room for these bytes, and says why.
    #[error("{0}")]
    Full(String),
    #[error("writes, sync and collection are disabled")]
    Closed,
    #[error("invalid input: {0}")]
    Invalid(&'static str),
    /// The command may or may not have committed. Send it again with the same
    /// save ID.
    #[error("outcome unknown: retry with the same save ID")]
    Unknown,
    #[error("stored object is missing")]
    Missing,
    #[error("stored object was altered or cannot be decrypted")]
    Altered,
    #[error("no encryption key for version {0}")]
    NoKey(u32),
    #[error("object storage: {0}")]
    Store(#[from] StoreError),
    #[error("database: {0}")]
    Db(#[from] sqlx::Error),
    /// The server around the log could not answer.
    #[error("host: {0}")]
    Host(String),
    #[error("migration: {0}")]
    Migrate(String),
}

impl Error {
    /// Whether a twin of the failed command could have committed all the same.
    pub(crate) fn may_hide_success(&self) -> bool {
        matches!(
            self,
            Self::StageLost
                | Self::Full(_)
                | Self::Missing
                | Self::Altered
                | Self::NoKey(_)
                | Self::Store(_)
                | Self::Db(_)
        )
    }

    /// A serialization failure or deadlock: run the transaction again.
    pub(crate) fn retryable(&self) -> bool {
        matches!(self, Self::Db(sqlx::Error::Database(e))
            if matches!(e.code().as_deref(), Some("40001" | "40P01")))
    }
}
