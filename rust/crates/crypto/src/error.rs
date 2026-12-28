use crate::ProviderError;

/// Why a value could not be sealed or opened. Carries versions, never content.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// A legacy row that was never encrypted. The caller must decide what it means.
    #[error("the value is not sealed")]
    NotSealed,
    #[error("malformed envelope: {0}")]
    Malformed(&'static str),
    #[error("unsupported envelope format")]
    UnknownFormat,
    #[error("key version {0:?} is not registered")]
    UnknownVersion(String),
    #[error("key version {0:?} has no configured key")]
    NotConfigured(String),
    #[error("key version {version:?} is unavailable: {cause}")]
    KeyUnavailable {
        version: String,
        cause: ProviderError,
    },
    /// The configured key failed the version's recorded check.
    #[error("the configured key for version {0:?} is not the one that sealed its data")]
    WrongKey(String),
    /// AES-GCM rejected the value. With `key_proven` the key is right, so the
    /// context is wrong or the bytes changed; [`crate::Keyring::diagnose`]
    /// tells those apart. Without it the key itself is also in doubt.
    #[error("version {version:?} failed authentication (key proven: {key_proven})")]
    Unauthentic { version: String, key_proven: bool },
    /// The value is intact but belongs to a different record or scope.
    #[error("the version {0:?} value belongs to a different context")]
    WrongContext(String),
    /// The key is right and no context the caller named opens the value.
    #[error("the version {0:?} value was altered")]
    Tampered(String),
    #[error("the sealed file ends early")]
    Truncated,
    /// The stored object differs from the one that was verified.
    #[error("the sealed file changed after it was verified")]
    Changed,
    #[error("no key version is active")]
    NoActiveKey,
    /// Sealing is refused until the active key has passed its check.
    #[error("the key for version {0:?} has not been proven")]
    Unproven(String),
    #[error("the value is too large for one envelope")]
    TooLarge,
    #[error("the system random source failed")]
    Random,
}
