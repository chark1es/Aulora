use crate::support::{Fault, Flaky, Memory, message, providers, root, unchecked};
use aulora_crypto::{
    Error, KeyState, Keyring, Local, ProviderError, Providers, RootKey, Rotation, RotationError,
    Status, attest, rotate,
};
use std::sync::Arc;

async fn first() -> (Keyring, Memory, String) {
    let registry = Memory::default();
    let providers = providers(("1", 1), &[]);
    let ring = Keyring::load(&providers, &[]).await;
    let rotation = rotate(&ring, &providers, &registry).await.unwrap();
    assert_eq!(
        rotation,
        Rotation {
            active: "1".into(),
            retired: None
        }
    );
    let sealed = ring.seal_string(&message("c"), "old").unwrap();
    (ring, registry, sealed)
}

fn blocked(error: RotationError) -> Vec<(String, KeyState)> {
    match error {
        RotationError::NotRecoverable(rows) => rows
            .into_iter()
            .map(|row| (row.version, row.state))
            .collect(),
        other => panic!("{other:?}"),
    }
}

/// What a restarted server sees.
async fn restart(providers: &Providers, registry: &Memory) -> Keyring {
    let rows = registry.rows.lock().unwrap().clone();
    Keyring::load(providers, &rows).await
}

#[tokio::test]
async fn rotation_keeps_history_and_can_be_undone() {
    let (ring, registry, old) = first().await;
    let to2 = providers(("2", 2), &[("1", 1)]);
    let rotation = rotate(&ring, &to2, &registry).await.unwrap();
    assert_eq!(rotation.retired.as_deref(), Some("1"));
    let new = ring.seal_string(&message("c"), "new").unwrap();
    assert!(new.starts_with("aulora-sse-v1.2."));
    for ring in [&ring, &restart(&to2, &registry).await] {
        assert_eq!(ring.open_string(&message("c"), &old).as_deref(), Ok("old"));
        assert_eq!(ring.open_string(&message("c"), &new).as_deref(), Ok("new"));
    }
    // Running it again changes nothing.
    let again = rotate(&ring, &to2, &registry).await.unwrap();
    assert_eq!(again.retired, None);

    let back = providers(("1", 1), &[("2", 2)]);
    let rotation = rotate(&ring, &back, &registry).await.unwrap();
    assert_eq!(rotation.retired.as_deref(), Some("2"));
    assert_eq!(registry.status("2"), Some(Status::Retired));
    let sealed = ring.seal_string(&message("c"), "x").unwrap();
    assert!(sealed.starts_with("aulora-sse-v1.1."));
    assert!(ring.open_string(&message("c"), &new).is_ok());
}

/// Stops at every registry call, before and after its write. The old version
/// must stay usable, and a second run must finish.
#[tokio::test]
async fn an_interrupted_rotation_finishes_when_run_again() {
    for fault in [
        Fault::Before("list"),
        Fault::Before("prepare"),
        Fault::After("prepare"),
        Fault::Before("activate"),
        Fault::After("activate"),
    ] {
        let (ring, registry, old) = first().await;
        let to2 = providers(("2", 2), &[("1", 1)]);
        *registry.fault.lock().unwrap() = Some(fault);
        assert!(
            matches!(
                rotate(&ring, &to2, &registry).await,
                Err(RotationError::Store(_))
            ),
            "{fault:?}"
        );
        // The running server continues, and so does one that restarts now.
        for ring in [&ring, &restart(&to2, &registry).await] {
            assert!(ring.open_string(&message("c"), &old).is_ok(), "{fault:?}");
            let sealed = ring.seal_string(&message("c"), "during").unwrap();
            let after = restart(&to2, &registry).await;
            assert!(after.open_string(&message("c"), &sealed).is_ok());
        }
        rotate(&ring, &to2, &registry).await.unwrap();
        assert_eq!(ring.active_version().as_deref(), Some("2"), "{fault:?}");
        assert_eq!(registry.status("1"), Some(Status::Retired));
        assert_eq!(registry.status("2"), Some(Status::Active));
        assert!(ring.open_string(&message("c"), &old).is_ok());
    }
}

/// The new key is fetched twice before it is activated: to seal its check and
/// to prove that a restart gets the same key.
#[tokio::test]
async fn a_manager_that_fails_stops_the_rotation() {
    for failure in [1, 2] {
        let (ring, registry, old) = first().await;
        let manager = Flaky::new(2, &[failure]);
        let to2 = Providers::new("2", "kek", manager).with_version(
            "1",
            "kek",
            Arc::new(Local::new(root(1))),
        );
        let cause = Error::KeyUnavailable {
            version: "2".into(),
            cause: ProviderError::Status(503),
        };
        let error = rotate(&ring, &to2, &registry).await.unwrap_err();
        if failure == 1 {
            assert!(matches!(error, RotationError::Key(key) if key == cause));
            assert_eq!(registry.status("2"), None);
        } else {
            assert_eq!(blocked(error), [("2".to_owned(), KeyState::Blocked(cause))]);
            assert_eq!(registry.status("2"), Some(Status::Pending));
        }
        assert_eq!(registry.status("1"), Some(Status::Active));
        assert_eq!(ring.active_version().as_deref(), Some("1"));
        assert!(ring.open_string(&message("c"), &old).is_ok());
        rotate(&ring, &to2, &registry).await.unwrap();
        assert_eq!(registry.status("2"), Some(Status::Active));
    }
}

#[tokio::test]
async fn history_that_a_restart_loses_blocks_rotation() {
    let (ring, registry, _) = first().await;
    // The running ring still holds version 1, but the new configuration doesn't.
    let wrong = providers(("2", 2), &[]);
    let error = rotate(&ring, &wrong, &registry).await.unwrap_err();
    assert_eq!(
        blocked(error),
        [(
            "1".to_owned(),
            KeyState::Blocked(Error::WrongKey("1".into()))
        )]
    );
    let missing = Providers::new("2", "kek", Flaky::new(2, &[]));
    let error = rotate(&ring, &missing, &registry).await.unwrap_err();
    assert_eq!(
        blocked(error),
        [(
            "1".to_owned(),
            KeyState::Blocked(Error::NotConfigured("1".into()))
        )]
    );
    assert_eq!(registry.status("1"), Some(Status::Active));
    assert!(ring.seal_string(&message("c"), "x").is_ok());
}

/// The key was changed in place, without a new version.
#[tokio::test]
async fn a_replaced_key_is_refused_under_the_same_version() {
    let (_, registry, _) = first().await;
    let changed = providers(("1", 9), &[]);
    let ring = restart(&changed, &registry).await;
    let wrong = [(
        "1".to_owned(),
        KeyState::Blocked(Error::WrongKey("1".into())),
    )];
    let error = rotate(&ring, &changed, &registry).await.unwrap_err();
    assert_eq!(blocked(error), wrong);
    assert_eq!(
        ring.seal_string(&message("c"), "x"),
        Err(Error::WrongKey("1".into()))
    );
}

/// Nothing was sealed under a pending version, so its key may still change.
#[tokio::test]
async fn an_abandoned_rotation_can_be_replaced() {
    let (ring, registry, _) = first().await;
    *registry.fault.lock().unwrap() = Some(Fault::Before("activate"));
    let abandoned = providers(("2", 2), &[("1", 1)]);
    assert!(rotate(&ring, &abandoned, &registry).await.is_err());
    let other_key = providers(("2", 5), &[("1", 1)]);
    rotate(&ring, &other_key, &registry).await.unwrap();
    assert_eq!(registry.status("2"), Some(Status::Active));

    *registry.fault.lock().unwrap() = Some(Fault::Before("activate"));
    let abandoned = providers(("3", 3), &[("1", 1), ("2", 5)]);
    assert!(rotate(&ring, &abandoned, &registry).await.is_err());
    // Version 3 stays pending with no usable key and blocks nothing.
    let next = providers(("4", 4), &[("1", 1), ("2", 5)]);
    rotate(&ring, &next, &registry).await.unwrap();
    assert_eq!(registry.status("3"), Some(Status::Pending));
    assert_eq!(registry.status("4"), Some(Status::Active));
}

#[tokio::test]
async fn new_versions_need_a_full_key() {
    let (ring, registry, _) = first().await;
    let short = RootKey::from_manager(vec![1; 16]).unwrap();
    let weak = Providers::new("2", "kek", Arc::new(Local::new(short)));
    assert!(matches!(
        rotate(&ring, &weak, &registry).await,
        Err(RotationError::WeakKey)
    ));
    assert_eq!(registry.status("2"), None);
}

#[tokio::test]
async fn concurrent_rotations_agree() {
    let (ring, registry, old) = first().await;
    let to2 = providers(("2", 2), &[("1", 1)]);
    let other = restart(&to2, &registry).await;
    let results = tokio::join!(
        rotate(&ring, &to2, &registry),
        rotate(&other, &to2, &registry)
    );
    // The loser may be told to run again.
    for (ring, result) in [(&ring, results.0), (&other, results.1)] {
        if let Err(error) = result {
            assert!(matches!(error, RotationError::Conflict), "{error:?}");
            rotate(ring, &to2, &registry).await.unwrap();
        }
        assert_eq!(ring.active_version().as_deref(), Some("2"));
        assert!(ring.open_string(&message("c"), &old).is_ok());
    }
}

#[tokio::test]
async fn an_outage_keeps_keys_that_are_already_loaded() {
    let manager = Flaky::new(1, &[4, 5, 6]);
    let providers = Providers::new("1", "kek", manager);
    let registry = Memory::default();
    let ring = Keyring::load(&providers, &[]).await;
    rotate(&ring, &providers, &registry).await.unwrap();
    let rows = registry.rows.lock().unwrap().clone();
    // Calls 1 to 3 were the rotation. The next three fail.
    ring.refresh(&providers, &rows).await;
    assert!(ring.seal_string(&message("c"), "x").is_ok());
    let cold = Keyring::load(&providers, &rows).await;
    assert!(matches!(
        cold.readiness()[0].state,
        KeyState::Blocked(Error::KeyUnavailable { .. })
    ));
    cold.refresh(&providers, &rows).await;
    assert_ne!(cold.readiness()[0].state, KeyState::Ready);
    cold.refresh(&providers, &rows).await;
    assert_eq!(cold.readiness()[0].state, KeyState::Ready);
}

#[tokio::test]
async fn one_version_can_be_tried_again_alone() {
    let manager = Flaky::new(1, &[4]);
    let providers = Providers::new("1", "kek", manager);
    let registry = Memory::default();
    let ring = Keyring::load(&providers, &[]).await;
    rotate(&ring, &providers, &registry).await.unwrap();
    let mut rows = registry.rows.lock().unwrap().clone();
    // The fourth call fails.
    let cold = Keyring::load(&providers, &rows).await;
    assert_ne!(cold.readiness()[0].state, KeyState::Ready);
    // What the registry says about the active version meanwhile isn't followed.
    rows[0].status = Status::Retired;
    cold.retry(&providers, &rows).await;
    assert_eq!(cold.readiness()[0].state, KeyState::Ready);
    assert_eq!(cold.active_version().as_deref(), Some("1"));
    cold.retry(&providers, &[]).await;
    assert_eq!(cold.readiness().len(), 1);
}

/// Versions from 1.x have no check. Rotation waits until real data proved them.
#[tokio::test]
async fn imported_versions_are_proven_before_rotation() {
    let (_, _, sealed) = first().await;
    let registry = Memory::with(vec![unchecked("1", Status::Active)]);
    let to2 = providers(("2", 2), &[("1", 1)]);
    let ring = restart(&to2, &registry).await;
    assert_eq!(attest(&ring, &registry).await.unwrap(), 0);
    let error = rotate(&ring, &to2, &registry).await.unwrap_err();
    assert_eq!(blocked(error), [("1".to_owned(), KeyState::Unproven)]);

    ring.open_string(&message("c"), &sealed).unwrap();
    assert_eq!(attest(&ring, &registry).await.unwrap(), 1);
    assert_eq!(attest(&ring, &registry).await.unwrap(), 0);
    rotate(&ring, &to2, &registry).await.unwrap();
    let cold = restart(&to2, &registry).await;
    assert!(
        cold.readiness()
            .iter()
            .all(|row| row.state == KeyState::Ready)
    );
}

/// The manager answers once and is away right after. The key that was checked is the one that
/// is used, so nobody is left without a key to seal with.
#[tokio::test]
async fn a_checked_ring_is_taken_over_without_asking_again() {
    let old = Arc::new(Local::new(root(1)));
    let from = Providers::new("1", "kek", old.clone());
    let registry = Memory::default();
    let ring = Keyring::load(&from, &[]).await;
    rotate(&ring, &from, &registry).await.unwrap();
    let rows = registry.rows.lock().unwrap().clone();
    let other = Keyring::load(&from, &rows).await;
    // Three calls are the rotation, which another process makes. The fourth is the check.
    let manager = Flaky::new(2, &[5]);
    let to = Providers::new("2", "kek", manager).with_version("1", "kek", old);
    rotate(&other, &to, &registry).await.unwrap();
    let rows = registry.rows.lock().unwrap().clone();
    let fresh = Keyring::load(&to, &rows).await;
    let ready = |ring: &Keyring| {
        let mut keys = ring.readiness().into_iter();
        keys.any(|key| key.version == "2" && key.state == KeyState::Ready)
    };
    assert!(ready(&fresh));
    ring.adopt(fresh);
    assert_eq!(ring.active_version().as_deref(), Some("2"));
    assert!(ring.seal_string(&message("c"), "x").is_ok());
    // Also when it is asked again and fails.
    ring.refresh(&to, &rows).await;
    assert!(ring.seal_string(&message("c"), "x").is_ok());
}
