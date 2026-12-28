use crate::{
    Context, Error, ProviderKind, Providers, Status, VersionRecord,
    envelope::{open_text, parse_text, seal_text},
    key::{VersionKey, random},
};
use std::{
    collections::BTreeMap,
    sync::{Arc, PoisonError, RwLock},
};

const CHECK_TEXT: &str = "aulora key check";

/// A sealed constant that only the version's own root opens. The registry
/// stores it, so a cold start can tell a wrong key from damaged data.
pub(crate) fn make_check(key: &VersionKey) -> Result<String, Error> {
    seal_text(key, &check_context(&key.version), &random()?, CHECK_TEXT)
}

fn check_context(version: &str) -> Context {
    Context::new("key.check").record(version)
}

/// Marks the key as proven if `check` opens under it.
fn passes(key: &VersionKey, check: &str) -> bool {
    parse_text(check)
        .ok()
        .filter(|envelope| envelope.version == key.version)
        .and_then(|envelope| open_text(key, &check_context(&key.version), envelope).ok())
        .is_some_and(|text| text == CHECK_TEXT)
}

/// Whether one version's data can be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyState {
    /// The key was obtained and has opened something sealed under its version.
    Ready,
    /// A key was obtained, but nothing shows that it is the right one. Opening
    /// any real value of the version proves it.
    Unproven,
    /// The version can't be read. The error says why.
    Blocked(Error),
}

/// Status of one version for the owner panel. Holds no key material.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Readiness {
    pub version: String,
    pub status: Status,
    pub provider: ProviderKind,
    pub kek_id: String,
    pub state: KeyState,
}

struct Slot {
    status: Status,
    provider: ProviderKind,
    kek_id: String,
    key: Result<Arc<VersionKey>, Error>,
}

impl Slot {
    /// Keeps a key that works over a later failure to fetch it again.
    fn outlives(&self, next: &Self) -> bool {
        let Ok(held) = &self.key else { return false };
        match &next.key {
            Ok(key) => held.is_proven() && !key.is_proven() && held.same_root(key),
            Err(Error::WrongKey(_)) => false,
            Err(_) => true,
        }
    }
}

#[derive(Default)]
struct Slots {
    active: Option<String>,
    versions: BTreeMap<String, Slot>,
}

/// The primed keys of every registered version. Sealing uses the active one
/// and opening uses the version that the value names.
pub struct Keyring(RwLock<Slots>);

impl Keyring {
    /// Obtains and checks the key of every registered version. A version that
    /// fails is reported by [`Self::readiness`] and does not stop the others.
    pub async fn load(providers: &Providers, records: &[VersionRecord]) -> Self {
        Self(RwLock::new(fetch(providers, records).await))
    }

    /// Loads versions that are new or failed before, and follows a change of
    /// active version. Keys that already work stay if their manager is down.
    pub async fn refresh(&self, providers: &Providers, records: &[VersionRecord]) {
        self.merge(fetch(providers, records).await);
    }

    /// Obtains only these versions again, for example because their manager was
    /// away. The others and the choice of the active one stay as they are.
    pub async fn retry(&self, providers: &Providers, records: &[VersionRecord]) {
        let mut fresh = fetch(providers, records).await;
        fresh.active = self.active_version();
        self.merge(fresh);
    }

    /// Takes over the keys of a ring that was loaded and checked already. Unlike
    /// [`Self::refresh`] it asks no manager again, which could fail this time.
    pub fn adopt(&self, fresh: Self) {
        self.merge(fresh.0.into_inner().unwrap_or_else(PoisonError::into_inner));
    }

    fn merge(&self, fresh: Slots) {
        let mut slots = self.0.write().unwrap_or_else(PoisonError::into_inner);
        slots.active = fresh.active;
        for (version, next) in fresh.versions {
            match slots.versions.get_mut(&version) {
                Some(held) if held.outlives(&next) => held.status = next.status,
                _ => {
                    slots.versions.insert(version, next);
                }
            }
        }
    }

    pub fn readiness(&self) -> Vec<Readiness> {
        let slots = self.0.read().unwrap_or_else(PoisonError::into_inner);
        slots
            .versions
            .iter()
            .map(|(version, slot)| Readiness {
                version: version.clone(),
                status: slot.status,
                provider: slot.provider,
                kek_id: slot.kek_id.clone(),
                state: match &slot.key {
                    Ok(key) if key.is_proven() => KeyState::Ready,
                    Ok(_) => KeyState::Unproven,
                    Err(error) => KeyState::Blocked(error.clone()),
                },
            })
            .collect()
    }

    pub fn active_version(&self) -> Option<String> {
        let slots = self.0.read().unwrap_or_else(PoisonError::into_inner);
        slots.active.clone()
    }

    pub(crate) fn key(&self, version: &str) -> Result<Arc<VersionKey>, Error> {
        let slots = self.0.read().unwrap_or_else(PoisonError::into_inner);
        match slots.versions.get(version) {
            Some(slot) => slot.key.clone(),
            None => Err(Error::UnknownVersion(version.to_owned())),
        }
    }

    /// The key to seal with. A key that hasn't been proven is refused, because
    /// data sealed with a wrong key could be unreadable after a restart.
    pub(crate) fn active_key(&self) -> Result<Arc<VersionKey>, Error> {
        let version = self.active_version().ok_or(Error::NoActiveKey)?;
        let key = self.key(&version)?;
        if key.is_proven() {
            Ok(key)
        } else {
            Err(Error::Unproven(version))
        }
    }
}

async fn fetch(providers: &Providers, records: &[VersionRecord]) -> Slots {
    let mut slots = Slots::default();
    for record in records {
        let key = match providers.unwrap(&record.version).await {
            Ok(key) => match &record.check {
                Some(check) if !passes(&key, check) => Err(Error::WrongKey(key.version)),
                _ => Ok(Arc::new(key)),
            },
            Err(error) => Err(error),
        };
        if record.status == Status::Active {
            slots.active = Some(record.version.clone());
        }
        slots.versions.insert(
            record.version.clone(),
            Slot {
                status: record.status,
                provider: record.provider,
                kek_id: record.kek_id.clone(),
                key,
            },
        );
    }
    slots
}
