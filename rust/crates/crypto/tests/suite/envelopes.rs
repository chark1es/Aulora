use crate::support::{message, providers, ring, unchecked};
use aulora_crypto::{Context, Error, KeyState, Keyring, RootKey, Status, is_sealed, rotate, scope};

#[tokio::test]
async fn every_failure_has_its_own_error() {
    let ring = ring().await;
    let context = message("c1");
    let sealed = ring.seal_string(&context, "hello").unwrap();
    assert!(is_sealed(&sealed));
    assert_eq!(ring.open_string(&context, &sealed).as_deref(), Ok("hello"));

    let open = |value: &str| ring.open_string(&context, value).unwrap_err();
    assert!(!is_sealed("plain text"));
    assert_eq!(open("plain text"), Error::NotSealed);
    assert_eq!(open(""), Error::NotSealed);
    assert_eq!(open("aulora-sse-v9.1.a.b"), Error::UnknownFormat);
    assert_eq!(
        open(&sealed.replacen(".1.", ".9.", 1)),
        Error::UnknownVersion("9".into())
    );
    for broken in [
        "aulora-sse-v1".into(),
        "aulora-sse-v1.1.a".into(),
        format!("{sealed}.x"),
        "aulora-sse-v1..AAAAAAAAAAAAAAAA.AAAA".into(),
        "aulora-sse-v1.1..AAAA".into(),
        "aulora-sse-v1.1.AAAAAAAAAAAAAAAA.".into(),
        "aulora-sse-v1.1.AAAA.AAAA".into(),
        "aulora-sse-v1.1.AAAAAAAAAAAAAAAA.A$AA".into(),
    ] {
        assert!(matches!(open(&broken), Error::Malformed(_)), "{broken}");
    }
    // Shorter than a tag.
    assert!(matches!(
        open("aulora-sse-v1.1.AAAAAAAAAAAAAAAA.AAAA"),
        Error::Unauthentic { .. }
    ));
}

#[tokio::test]
async fn diagnosis_separates_a_moved_value_from_a_changed_one() {
    let ring = ring().await;
    let (here, there) = (message("c1"), message("c2"));
    let sealed = ring.seal_string(&here, "hello").unwrap();
    assert_eq!(ring.diagnose(&here, &sealed, &[]), None);
    assert_eq!(
        ring.diagnose(&there, &sealed, &[message("c3"), here.clone()]),
        Some(Error::WrongContext("1".into()))
    );
    let mut parts: Vec<_> = sealed.split('.').collect();
    let flipped = if parts[3].starts_with('A') { "B" } else { "A" };
    let changed = format!("{flipped}{}", &parts[3][1..]);
    parts[3] = &changed;
    let changed = parts.join(".");
    assert_eq!(
        ring.diagnose(&here, &changed, std::slice::from_ref(&there)),
        Some(Error::Tampered("1".into()))
    );

    let file = Context::file("u1");
    let mut blob = ring.seal_bytes(&file, b"bytes").unwrap();
    assert_eq!(ring.diagnose_bytes(&file, &blob, &[]), None);
    assert_eq!(
        ring.diagnose_bytes(
            &Context::thumbnail("u1"),
            &blob,
            std::slice::from_ref(&file)
        ),
        Some(Error::WrongContext("1".into()))
    );
    *blob.last_mut().unwrap() ^= 1;
    assert_eq!(
        ring.diagnose_bytes(&file, &blob, &[Context::thumbnail("u1")]),
        Some(Error::Tampered("1".into()))
    );
}

/// Without a recorded check, an authentication failure doesn't prove that the
/// data changed: the key might be wrong.
#[tokio::test]
async fn an_unproven_key_seals_nothing_and_blames_nothing() {
    let sealed = ring().await.seal_string(&message("c1"), "hello").unwrap();
    let active = [unchecked("1", Status::Active)];

    let wrong = Keyring::load(&providers(("1", 2), &[]), &active).await;
    let error = Error::Unauthentic {
        version: "1".into(),
        key_proven: false,
    };
    assert_eq!(
        wrong.open_string(&message("c1"), &sealed),
        Err(error.clone())
    );
    assert_eq!(wrong.diagnose(&message("c1"), &sealed, &[]), Some(error));
    assert_eq!(
        wrong.seal_string(&message("c1"), "x"),
        Err(Error::Unproven("1".into()))
    );

    let right = Keyring::load(&providers(("1", 1), &[]), &active).await;
    assert_eq!(right.readiness()[0].state, KeyState::Unproven);
    assert!(right.open_string(&message("c1"), &sealed).is_ok());
    assert_eq!(right.readiness()[0].state, KeyState::Ready);
    assert!(right.seal_string(&message("c1"), "x").is_ok());
}

#[tokio::test]
async fn a_wrong_key_is_named_before_any_data_is_read() {
    let (ring, registry) = (
        Keyring::load(&providers(("1", 1), &[]), &[]).await,
        crate::support::Memory::default(),
    );
    assert_eq!(
        ring.seal_string(&message("c1"), "x"),
        Err(Error::NoActiveKey)
    );
    rotate(&ring, &providers(("1", 1), &[]), &registry)
        .await
        .unwrap();
    let sealed = ring.seal_string(&message("c1"), "x").unwrap();
    let rows = registry.rows.lock().unwrap().clone();
    let wrong = Keyring::load(&providers(("1", 2), &[]), &rows).await;
    let error = Error::WrongKey("1".into());
    assert_eq!(wrong.readiness()[0].state, KeyState::Blocked(error.clone()));
    assert_eq!(
        wrong.open_string(&message("c1"), &sealed),
        Err(error.clone())
    );
    assert_eq!(wrong.seal_string(&message("c1"), "x"), Err(error));
}

#[test]
fn contexts_match_1x_ids() {
    assert_eq!(
        Context::thumbnail("u1"),
        Context::new(scope::FILE_BYTES).record("u1:thumb")
    );
    assert_eq!(
        Context::user_note("a:b", "c"),
        Context::new(scope::USER_NOTE).record("3:a:b:c")
    );
    assert_ne!(
        Context::user_note("a:b", "c"),
        Context::user_note("a", "b:c")
    );
}

#[test]
fn keys_are_validated_and_never_printed() {
    for bad in ["", "AAAA", "not base64!", "A".repeat(44).as_str()] {
        assert!(RootKey::from_encryption_key(bad).is_none(), "{bad}");
    }
    assert!(RootKey::from_instance_secret("").is_none());
    assert!(RootKey::from_manager(vec![]).is_none());
    let root = RootKey::from_instance_secret("visible-secret").unwrap();
    assert_eq!(format!("{root:?}"), "RootKey([redacted])");
}
