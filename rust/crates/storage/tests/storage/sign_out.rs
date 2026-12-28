//! The "Accepted M0b storage limit" in the architecture, on this store.
use crate::common::*;
use aulora_storage::*;
use std::fs;

fn seeded(device: &Device) -> Result<Store> {
    let mut store = device.open()?;
    store.snapshot("design", 1, &[message("m1", 1, "private")])?;
    store.enqueue(&submission("mine", "design"))?;
    Ok(store)
}

fn assert_empty(store: &mut Store) -> Result<()> {
    assert!(store.operations()?.is_empty());
    assert_eq!(store.cursor("design")?, None);
    assert!(bodies(store, "design").is_empty());
    assert!(hits(store, "private", &["design"]).is_empty());
    Ok(())
}

#[test]
fn denial_blocks_until_the_server_authorizes_again() -> Result<()> {
    let device = Device::new();
    let mut store = seeded(&device)?;
    assert!(store.deny().confirmed());
    for _ in 0..2 {
        assert!(store.denied());
        assert_eq!(store.operations(), Err(Error::Denied));
        assert_eq!(store.due(1), Err(Error::Denied));
        let blocked = store.enqueue(&submission("late", "design"));
        assert_eq!(blocked, Err(Error::Denied));
        let blocked = store.snapshot("design", 1, &[]);
        assert_eq!(blocked, Err(Error::Denied));
        assert_eq!(store.confirm_save(), Ok(false));
        drop(store);
        store = device.open()?;
    }
    store.authorize()?;
    assert_empty(&mut store)?;
    store.enqueue(&submission("new", "design"))?;
    drop(store);
    assert_eq!(operation_ids(&device.open()?), ["new"]);
    Ok(())
}

#[test]
fn signing_out_revokes_and_removes_everything() -> Result<()> {
    let device = Device::new();
    let mut store = seeded(&device)?;
    let dir = device.store_dir();
    let marker = dir.join("denied");
    let result = store.sign_out(|| {
        // The local data is already blocked if the app stops here.
        assert!(marker.exists());
        Err::<(), _>("offline")
    });
    drop(store);
    assert_eq!(result.revoked, Err("offline"));
    assert!(result.cleared.confirmed());
    let left: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|file| file.unwrap().file_name())
        .collect();
    assert_eq!(left, ["lock"]);
    assert_eq!(
        fs::read_dir(device.root.join("keyring")).unwrap().count(),
        0
    );
    let mut store = device.open()?;
    assert!(!store.denied());
    assert_empty(&mut store)
}

#[test]
fn any_failed_step_is_reported_and_the_data_still_stays_hidden() -> Result<()> {
    for steps in [
        &["marker"][..],
        &["marker sync"],
        &["erase"],
        &["scrub"],
        &["erase", "truncate"],
        &["marker", "erase"],
    ] {
        let device = Device::new();
        let mut store = seeded(&device)?;
        device.fail(steps);
        let result = store.sign_out(|| Ok::<_, ()>(()));
        drop(store);
        assert!(!result.cleared.confirmed(), "{steps:?}");
        device.fail(&[]);
        let mut store = device.open()?;
        if store.denied() {
            store.authorize()?;
        }
        assert_empty(&mut store)?;
    }
    Ok(())
}

#[test]
fn a_failed_removal_keeps_the_marker() -> Result<()> {
    for step in ["remove", "unmark"] {
        let device = Device::new();
        let mut store = seeded(&device)?;
        device.fail(&[step]);
        let result = store.sign_out(|| Ok::<_, ()>(()));
        drop(store);
        assert!(!result.cleared.confirmed());
        device.fail(&[]);
        let store = device.open()?;
        assert!(store.denied());
        assert!(store.cleared().is_some_and(|c| c.confirmed()));
    }
    Ok(())
}

#[test]
fn if_the_disk_refuses_every_write_the_destroyed_key_still_protects_the_data() -> Result<()> {
    let device = Device::new();
    let mut store = seeded(&device)?;
    device.fail(&["marker", "erase", "truncate"]);
    assert!(!store.sign_out(|| Ok::<_, ()>(())).cleared.confirmed());
    drop(store);
    device.fail(&[]);
    assert!(matches!(device.open(), Err(Error::KeyMissing)));
    Ok(())
}

#[test]
fn if_nothing_can_be_changed_the_failure_is_reported_and_the_data_survives() -> Result<()> {
    let device = Device::new();
    let mut store = seeded(&device)?;
    device.fail(&["marker", "erase", "truncate"]);
    device.vault.lock(true);
    let cleared = store.deny();
    assert!(!cleared.confirmed());
    assert!(cleared.marked.is_err());
    assert!(cleared.key_destroyed.is_err());
    assert!(cleared.erased.is_err());
    // This process stays blocked.
    assert_eq!(store.operations(), Err(Error::Denied));
    drop(store);
    device.fail(&[]);
    device.vault.lock(false);
    // The accepted limit: no durable sign of the denial could be stored.
    let store = device.open()?;
    assert!(!store.denied());
    assert_eq!(operation_ids(&store), ["mine"]);
    Ok(())
}

#[test]
fn an_undestroyed_key_is_destroyed_at_the_next_start() -> Result<()> {
    let device = Device::new();
    let mut store = seeded(&device)?;
    device.vault.lock(true);
    let result = store.sign_out(|| Ok::<_, ()>(()));
    drop(store);
    assert!(result.cleared.key_destroyed.is_err());
    assert!(result.cleared.erased.is_ok());
    device.vault.lock(false);
    let store = device.open()?;
    assert!(store.denied());
    assert!(store.cleared().is_some_and(|c| c.confirmed()));
    assert_eq!(
        fs::read_dir(device.root.join("keyring")).unwrap().count(),
        0
    );
    Ok(())
}

#[test]
fn signing_out_of_a_memory_session_clears_the_waiting_store() -> Result<()> {
    let device = Device::new();
    drop(seeded(&device)?);
    device.vault.lock(true);
    let result = device.open()?.sign_out(|| Ok::<_, ()>(()));
    // The key is out of reach, so this can't be confirmed.
    assert!(!result.cleared.confirmed());
    device.vault.lock(false);
    let mut store = device.open()?;
    assert!(store.denied());
    store.authorize()?;
    assert_empty(&mut store)
}
