//! The version registry and rotation to a new key version.
use crate::{Error, KeyState, Keyring, ProviderKind, Providers, Readiness, keyring::make_check};
use std::future::Future;

pub type StoreError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Recorded by a rotation that hasn't finished. Nothing is sealed with it.
    Pending,
    Active,
    Retired,
}

/// One row of the registry. Never holds key material.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionRecord {
    pub version: String,
    pub provider: ProviderKind,
    pub kek_id: String,
    pub status: Status,
    /// A sealed constant that proves the key. Missing for versions imported
    /// from 1.x until [`attest`] adds it.
    pub check: Option<String>,
}

#[derive(Clone, Debug)]
pub struct NewVersion {
    pub version: String,
    pub provider: ProviderKind,
    pub kek_id: String,
    pub check: String,
}

/// Storage for the registry. Each method is one durable transaction.
pub trait Registry: Sync {
    fn list(&self) -> impl Future<Output = Result<Vec<VersionRecord>, StoreError>> + Send;

    /// Inserts a pending version, or replaces one that is still pending.
    /// `false` if the version exists and isn't pending.
    fn prepare(&self, new: &NewVersion) -> impl Future<Output = Result<bool, StoreError>> + Send;

    /// Makes `version` active and retires the previous one. `false`, without a
    /// change, unless the active version is still `expected` and the row still
    /// holds `check`.
    fn activate(
        &self,
        version: &str,
        check: &str,
        expected: Option<&str>,
    ) -> impl Future<Output = Result<bool, StoreError>> + Send;

    /// Stores a check for a version that has none. `false` if it has one.
    fn attest(
        &self,
        version: &str,
        check: &str,
    ) -> impl Future<Output = Result<bool, StoreError>> + Send;
}

#[derive(Debug, thiserror::Error)]
pub enum RotationError {
    #[error("the version registry failed")]
    Store(#[source] StoreError),
    #[error(transparent)]
    Key(#[from] Error),
    /// A restart could not read these versions, so nothing was activated.
    #[error("some key versions can't be recovered after a restart")]
    NotRecoverable(Vec<Readiness>),
    #[error("a new version needs a 32-byte key")]
    WeakKey,
    #[error("another rotation changed the registry; run it again")]
    Conflict,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rotation {
    pub active: String,
    /// The version that was retired. `None` on the first activation, or if the
    /// configured version was already active.
    pub retired: Option<String>,
}

/// Activates the configured version, and does nothing if it is already active.
///
/// Before activation, every registered version is obtained again from its
/// provider and must open its recorded check, as after a restart. An
/// interrupted rotation is finished by calling this again. Until activation
/// commits, the old version stays active. A retired version can be activated
/// again, which undoes a rotation.
pub async fn rotate<R: Registry>(
    ring: &Keyring,
    providers: &Providers,
    registry: &R,
) -> Result<Rotation, RotationError> {
    let target = providers.current_version();
    let records = registry.list().await.map_err(RotationError::Store)?;
    let previous = active(&records);
    if previous.as_deref() == Some(target) {
        ring.refresh(providers, &records).await;
        recoverable(ring.readiness(), target)?;
        return Ok(Rotation {
            active: target.to_owned(),
            retired: None,
        });
    }
    if !records
        .iter()
        .any(|row| row.version == target && row.status == Status::Retired)
    {
        prepare(providers, registry, target).await?;
    }

    let records = registry.list().await.map_err(RotationError::Store)?;
    let cold = Keyring::load(providers, &records).await;
    recoverable(cold.readiness(), target)?;
    let check = records
        .iter()
        .find(|row| row.version == target)
        .and_then(|row| row.check.as_deref())
        .ok_or(RotationError::Conflict)?;
    let activated = registry
        .activate(target, check, previous.as_deref())
        .await
        .map_err(RotationError::Store)?;

    let records = registry.list().await.map_err(RotationError::Store)?;
    // Another worker may have finished the same rotation first.
    if active(&records).as_deref() != Some(target) {
        return Err(RotationError::Conflict);
    }
    ring.adopt(cold);
    ring.refresh(providers, &records).await;
    recoverable(ring.readiness(), target)?;
    Ok(Rotation {
        active: target.to_owned(),
        retired: previous.filter(|_| activated),
    })
}

async fn prepare<R: Registry>(
    providers: &Providers,
    registry: &R,
    target: &str,
) -> Result<(), RotationError> {
    let key = providers.unwrap(target).await?;
    if !key.full_strength() {
        return Err(RotationError::WeakKey);
    }
    let (provider, kek_id) = providers
        .describe(target)
        .ok_or_else(|| Error::NotConfigured(target.to_owned()))?;
    let new = NewVersion {
        version: target.to_owned(),
        provider,
        kek_id: kek_id.to_owned(),
        check: make_check(&key)?,
    };
    if registry.prepare(&new).await.map_err(RotationError::Store)? {
        Ok(())
    } else {
        Err(RotationError::Conflict)
    }
}

fn active(records: &[VersionRecord]) -> Option<String> {
    records
        .iter()
        .find(|row| row.status == Status::Active)
        .map(|row| row.version.clone())
}

/// An abandoned pending version sealed nothing, so it can't block a rotation.
fn recoverable(versions: Vec<Readiness>, target: &str) -> Result<(), RotationError> {
    let blocked: Vec<_> = versions
        .into_iter()
        .filter(|row| row.status != Status::Pending || row.version == target)
        .filter(|row| row.state != KeyState::Ready)
        .collect();
    if blocked.is_empty() {
        Ok(())
    } else {
        Err(RotationError::NotRecoverable(blocked))
    }
}

/// Records a check for each version that has none but whose key has opened real
/// data. The importer calls this after it has verified the 1.x records, and
/// rotation is refused until it has. Returns how many checks were added.
pub async fn attest<R: Registry>(ring: &Keyring, registry: &R) -> Result<usize, RotationError> {
    let mut added = 0;
    for row in registry.list().await.map_err(RotationError::Store)? {
        if row.check.is_some() {
            continue;
        }
        let Ok(key) = ring.key(&row.version) else {
            continue;
        };
        if key.is_proven() {
            let check = make_check(&key)?;
            let stored = registry.attest(&row.version, &check).await;
            added += usize::from(stored.map_err(RotationError::Store)?);
        }
    }
    Ok(added)
}
