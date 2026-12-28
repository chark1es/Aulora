use crate::common::*;
use aulora_storage::*;

#[test]
fn only_one_store_can_use_a_profile() -> Result<()> {
    let device = Device::new();
    let first = device.open()?;
    assert!(matches!(device.open(), Err(Error::InUse)));
    // Another account on the same device is independent.
    let theo = SqliteBackend::open(&device.root, &account("theo"))?;
    drop(first);
    device.open()?;
    drop(theo);
    Ok(())
}

#[cfg(unix)]
#[test]
fn files_are_readable_by_their_owner_only() -> Result<()> {
    use std::{fs, os::unix::fs::PermissionsExt};
    let device = Device::new();
    let mode = |path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let mut store = device.open()?;
    store.enqueue(&submission("a", "design"))?;
    let dir = device.store_dir();
    let check = || {
        assert_eq!(mode(dir.clone()), 0o700);
        let mut files = 0;
        for file in fs::read_dir(&dir).unwrap() {
            assert_eq!(mode(file.unwrap().path()), 0o600);
            files += 1;
        }
        assert!(files >= 2);
    };
    check();
    drop(store);
    // Access that something else widened is narrowed again.
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    let db = dir.join("store.db");
    fs::set_permissions(db, fs::Permissions::from_mode(0o644)).unwrap();
    let _store = device.open()?;
    check();
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_linked_directory_is_refused() -> Result<()> {
    let device = Device::new();
    let elsewhere = device.root.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, device.store_dir()).unwrap();
    assert!(matches!(device.open(), Err(Error::Invalid(_))));
    Ok(())
}

#[cfg(windows)]
#[test]
fn files_are_readable_by_their_owner_only() -> Result<()> {
    let device = Device::new();
    let _store = device.open()?;
    for path in [device.store_dir(), device.store_dir().join("store.db")] {
        let output = std::process::Command::new("icacls").arg(&path).output();
        let rules = String::from_utf8_lossy(&output.unwrap().stdout).into_owned();
        assert!(rules.contains("OWNER RIGHTS"), "{rules}");
        for other in ["Everyone", "BUILTIN\\Users", "Authenticated Users"] {
            assert!(!rules.contains(other), "{rules}");
        }
    }
    Ok(())
}

#[test]
fn without_secure_storage_nothing_is_written() -> Result<()> {
    let device = Device::new();
    device.vault.lock(true);
    let mut store = device.open()?;
    let Persistence::MemoryOnly { waiting, .. } = store.persistence() else {
        panic!("expected a memory-only store");
    };
    assert!(!waiting);
    let saved = store.enqueue(&submission("a", "design"))?;
    assert_eq!(saved, Saved::MemoryOnly);
    assert_eq!(operation_ids(&store), ["a"]);
    // The profile stays reserved for this process.
    assert!(matches!(device.open(), Err(Error::InUse)));
    // There is no key and no stored data to clear, so this is honest.
    let result = store.sign_out(|| Ok::<_, ()>(()));
    drop(store);
    assert!(result.cleared.confirmed());
    device.vault.lock(false);
    let store = device.open()?;
    assert_eq!(store.persistence(), &Persistence::Durable);
    assert!(operation_ids(&store).is_empty());
    Ok(())
}

#[test]
fn a_locked_keyring_leaves_the_stored_outbox_for_later() -> Result<()> {
    let device = Device::new();
    let mut store = device.open()?;
    store.enqueue(&submission("a", "design"))?;
    drop(store);
    device.vault.lock(true);
    let mut store = device.open()?;
    let persistence = store.persistence().clone();
    assert!(matches!(
        persistence,
        Persistence::MemoryOnly { waiting: true, .. }
    ));
    assert!(operation_ids(&store).is_empty());
    // A purge can't reach the stored copy, so it isn't confirmed.
    assert!(!store.purge(&["design"]).confirmed);
    drop(store);
    device.vault.lock(false);
    assert_eq!(operation_ids(&device.open()?), ["a"]);
    Ok(())
}

/// Uses the real Keychain or Credential Manager. A Linux machine without a
/// desktop session has no Secret Service and has to say so.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
#[test]
fn the_system_keyring_keeps_a_key_or_reports_that_it_cannot() -> Result<()> {
    let device = Device::new();
    let id = format!("aulora-storage-test-{}", std::process::id());
    let open = || {
        Store::open(
            SqliteBackend::open(&device.root, &account(&id))?,
            VaultKeys(SystemVault),
            account(&id),
            Options::default(),
        )
    };
    let mut store = open()?;
    if let Persistence::MemoryOnly { reason, .. } = store.persistence() {
        if cfg!(target_os = "linux") {
            return Ok(());
        }
        panic!("this system always has a keyring: {reason}");
    }
    store.enqueue(&submission("a", "design"))?;
    drop(store);
    let mut store = open()?;
    assert_eq!(operation_ids(&store), ["a"]);
    assert!(store.sign_out(|| Ok::<_, ()>(())).cleared.confirmed());
    drop(store);
    assert!(operation_ids(&open()?).is_empty());
    let last = open()?.sign_out(|| Ok::<_, ()>(()));
    assert!(last.cleared.confirmed());
    Ok(())
}
