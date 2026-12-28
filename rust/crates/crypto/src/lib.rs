//! Server-side encryption for Aulora 2.0. See the crate README for formats,
//! rotation and the factor guard.
//!
//! The crate does no network or database work itself. The server injects an
//! [`HttpClient`] for key managers and implements [`Registry`] and
//! [`ResealStore`] over Postgres.
#![forbid(unsafe_code)]

mod chunked;
mod config;
mod context;
mod encoding;
mod envelope;
mod error;
mod factor;
mod fingerprint;
mod head;
mod key;
mod keyring;
pub mod password;
mod provider;
mod reseal;
mod rotation;
mod secret;
mod sigv4;
#[cfg(test)]
mod vectors;
mod whole;

pub use chunked::{ChunkOpener, ChunkSealer};
pub use config::{ConfigError, Providers};
pub use context::{Context, scope};
pub use envelope::is_sealed;
pub use error::Error;
pub use factor::{BackupCodes, FactorError, LegacyFactor, Purpose, SealedFactor};
pub use head::{ChunkedHead, FileHead, WholeHead};
pub use key::RootKey;
pub use keyring::{KeyState, Keyring, Readiness};
pub use provider::{
    AwsCredentials, AwsKms, BoxFuture, GcpKms, HttpClient, HttpProxy, HttpRequest, HttpResponse,
    KeyProvider, Local, ProviderError, ProviderKind, Remote, TransportFailed, VaultTransit,
};
pub use reseal::{Report, ResealError, ResealStore, SealedRow, reseal};
pub use rotation::{
    NewVersion, Registry, Rotation, RotationError, Status, StoreError, VersionRecord, attest,
    rotate,
};
pub use secret::Secret;
pub use whole::{WholeOpener, WholeVerifier};

/// Table and constraints for the version registry and re-seal cursors.
pub const REGISTRY_SQL: &str = include_str!("../sql/encryption_keys.sql");
/// Factor table and the guard against removing a second factor.
pub const FACTOR_GUARD_SQL: &str = include_str!("../sql/factor_guard.sql");
