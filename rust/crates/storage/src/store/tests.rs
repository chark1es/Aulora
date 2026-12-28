use super::*;
use crate::{KeyError, SecretVault, VaultKeys};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use zeroize::Zeroizing;

#[derive(Clone, Default)]
struct Vault(Arc<Mutex<HashMap<String, Vec<u8>>>>);

impl SecretVault for Vault {
    fn read(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeyError> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(name)
            .cloned()
            .map(Zeroizing::new))
    }
    fn write(&self, name: &str, secret: &[u8]) -> Result<(), KeyError> {
        self.0.lock().unwrap().insert(name.into(), secret.into());
        Ok(())
    }
    fn delete(&self, name: &str) -> Result<(), KeyError> {
        self.0.lock().unwrap().remove(name);
        Ok(())
    }
}

fn store() -> Result<Store> {
    Store::open(
        MemoryBackend::default(),
        VaultKeys(Vault::default()),
        Account::new("https://fixture.test", "mira")?,
        Options::default(),
    )
}

fn note(store: &Store, name: &str, text: &str) -> Result<Write> {
    let at = store.address(META, store.scope("device", "")?, name)?;
    store.put(at, 0, text.as_bytes())
}

fn noted(store: &Store, name: &str) -> Result<Option<String>> {
    let at = store.address(META, store.scope("device", "")?, name)?;
    let record = store.read(&at)?;
    Ok(record.map(|(_, text)| String::from_utf8(text).unwrap()))
}

fn first(store: &Store) -> Result<Vec<Write>> {
    Ok(vec![note(store, "first", "from 1")?])
}

fn second(store: &Store) -> Result<Vec<Write>> {
    // Sees the result of the step before it.
    let seen = noted(store, "first")?.unwrap();
    Ok(vec![note(store, "second", &format!("{seen}, from 2"))?])
}

fn broken(_: &Store) -> Result<Vec<Write>> {
    Err(Error::Storage("stopped".into()))
}

fn version(store: &Store) -> Vec<u8> {
    let cell = store.backend.get(&meta(SCHEMA_CELL)).unwrap();
    cell.unwrap().value
}

#[test]
fn migrations_run_once_in_order_and_resume_after_a_failure() -> Result<()> {
    let mut store = store()?;
    assert_eq!(version(&store), [0, 0, 0, 1]);
    // The second step fails, as after a crash. The first one is kept.
    assert!(store.unlock(&[first, broken]).is_err());
    assert_eq!(version(&store), [0, 0, 0, 2]);
    // It isn't repeated, or this would fail.
    store.unlock(&[broken, second])?;
    assert_eq!(version(&store), [0, 0, 0, 3]);
    assert_eq!(noted(&store, "second")?.unwrap(), "from 1, from 2");
    store.unlock(&[broken, broken])
}

#[test]
fn a_newer_schema_is_refused_before_anything_changes() -> Result<()> {
    let mut store = store()?;
    store.unlock(&[first])?;
    let refused = Err(Error::NewerSchema {
        found: 2,
        supported: 1,
    });
    assert_eq!(store.unlock(&[]), refused);
    assert_eq!(version(&store), [0, 0, 0, 2]);
    assert_eq!(noted(&store, "first")?.unwrap(), "from 1");
    Ok(())
}

#[test]
fn a_record_from_a_later_schema_is_damage() -> Result<()> {
    let mut store = store()?;
    store.schema = 9;
    let write = note(&store, "later", "text")?;
    store.commit(vec![write])?;
    store.schema = 1;
    assert!(matches!(noted(&store, "later"), Err(Error::Damaged(_))));
    Ok(())
}
