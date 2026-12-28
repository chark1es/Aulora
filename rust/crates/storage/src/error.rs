use std::fmt;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Shown when any purge, marker or key step failed, even if a fallback worked.
pub const CLEAR_FAILED: &str = "Couldn't confirm local data was cleared";

/// No variant carries record content, keys, account names or file paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Another process or window owns this account's store.
    InUse,
    /// The wrapping key is gone, so the stored records can't be read again.
    KeyMissing,
    /// Secure storage answered with a key that doesn't open this store.
    WrongKey,
    /// Secure storage couldn't be used for this operation.
    KeyUnavailable(String),
    /// A record is corrupt, was edited or was moved from another place.
    Damaged(&'static str),
    /// A newer Aulora wrote this store. Nothing was changed.
    NewerSchema {
        found: u32,
        supported: u32,
    },
    /// Cached content is hidden until the server authorizes this account again.
    LeaseExpired,
    /// Access was denied or signed out. Only `authorize` can reopen the store.
    Denied,
    /// The response was read before the snapshot that replaced this stream.
    Stale,
    /// The outbox already holds its limit of unresolved operations.
    Full,
    Invalid(&'static str),
    Storage(String),
    /// The caller hasn't reported the write as stored yet.
    Unconfirmed,
    /// See [`CLEAR_FAILED`].
    ClearFailed,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InUse => f.write_str("this account is already open in another process"),
            Self::KeyMissing => f.write_str("the local encryption key is missing"),
            Self::WrongKey => f.write_str("the local encryption key doesn't match this store"),
            Self::KeyUnavailable(why) => write!(f, "secure storage is unavailable: {why}"),
            Self::Damaged(what) => write!(f, "damaged local data: {what}"),
            Self::NewerSchema { found, supported } => write!(
                f,
                "local data has format {found}, but this version supports up to {supported}"
            ),
            Self::LeaseExpired => f.write_str("reconnect to view cached content"),
            Self::Denied => f.write_str("access to this account was removed"),
            Self::Stale => f.write_str("the response is older than the current snapshot"),
            Self::Full => f.write_str("too many unsent operations"),
            Self::Invalid(what) => write!(f, "invalid {what}"),
            Self::Storage(why) => write!(f, "local storage failed: {why}"),
            Self::Unconfirmed => f.write_str("local storage hasn't confirmed the write yet"),
            Self::ClearFailed => f.write_str(CLEAR_FAILED),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        // The kind and OS code never name a file.
        Self::Storage(match error.raw_os_error() {
            Some(code) => format!("{:?} (os error {code})", error.kind()),
            None => format!("{:?}", error.kind()),
        })
    }
}
