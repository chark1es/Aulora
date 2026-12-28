//! Compiled in CI for wasm32-unknown-unknown. It proves that a store accepts
//! browser handles, which can't be sent to another thread. It isn't run,
//! because randomness needs a browser. `storage/deferred.rs` tests the
//! behavior in native code.
#![cfg(target_family = "wasm")]
use aulora_storage::*;
use std::{rc::Rc, time::Duration};

/// `Rc` stands in for a JavaScript value.
struct Page(Rc<()>);

impl Clock for Page {
    fn unix_ms(&self) -> u64 {
        1_800_000_000_000
    }
    fn monotonic(&self) -> Duration {
        Duration::from_secs(Rc::strong_count(&self.0) as u64)
    }
}

impl KeyProvider for Page {
    fn wrap(&self, _: &Account, _: &DataKey) -> Result<Vec<u8>, KeyError> {
        Err(KeyError::Unavailable("not in a browser".into()))
    }
    fn unwrap(&self, _: &Account, _: &[u8]) -> Result<DataKey, KeyError> {
        Err(KeyError::Missing)
    }
    fn destroy(&self, _: &Account) -> Result<(), KeyError> {
        Ok(())
    }
}

#[test]
fn a_store_opens_with_browser_handles() -> Result<()> {
    let handle = Rc::new(());
    let store = Store::open_with_clock(
        DeferredBackend::load([]),
        Page(handle.clone()),
        Account::new("https://fixture.test", "mira")?,
        Options::default(),
        Page(handle),
    )?;
    assert_eq!(store.pending_writes(), None);
    Ok(())
}
