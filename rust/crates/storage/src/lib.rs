//! Encrypted, transactional local data for one signed-in account. See
//! `README.md` for the format, what stays visible at rest and the limits.
mod account;
pub mod backend;
mod cipher;
mod clock;
mod codec;
mod deferred;
mod drafts;
mod error;
#[cfg(all(
    feature = "fixtures",
    feature = "unicode-tables",
    not(target_family = "wasm")
))]
pub mod fixtures;
mod keys;
mod lease;
mod long;
mod memory;
mod outbox;
#[cfg(not(target_family = "wasm"))]
mod private;
mod projection;
mod risk;
mod search;
mod settings;
#[cfg(not(target_family = "wasm"))]
mod sqlite;
mod store;
mod tokens;
mod unicode;

pub use account::Account;
pub use clock::Clock;
#[cfg(not(target_family = "wasm"))]
pub use clock::SystemClock;
pub use deferred::DeferredBackend;
pub use drafts::{Descriptor, Draft, DraftSave, Drafts, MAX_DRAFT, Window};
pub use error::{CLEAR_FAILED, Error, Result};
#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd"
))]
pub use keys::SystemVault;
pub use keys::{DataKey, KeyError, KeyProvider, SecretVault, VaultKeys};
pub use lease::LeaseState;
pub use memory::MemoryBackend;
pub use outbox::{
    MAX_PAYLOAD, MAX_RETRIES, Operation, OperationState, Outcome, Reply, Saved, Submission,
    Transmission,
};
pub use projection::{Applied, Change, Collection, Edge, Event, Purged, Record};
pub use risk::{Risk, Why};
pub use search::{
    ArchivePage, BackfillTask, Document, Hit, MAX_HITS, MAX_SEGMENT, MAX_WORK, Progress, Results,
    SearchText,
};
pub use settings::MAX_SETTING;
#[cfg(not(target_family = "wasm"))]
pub use sqlite::{SqliteBackend, StepHook};
pub use store::{Cleared, Options, Persistence, SignedOut, Store};
pub use tokens::matches;
pub use unicode::Unicode;
#[cfg(feature = "unicode-tables")]
pub use unicode::UnicodeTables;
