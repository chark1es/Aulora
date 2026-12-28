use crate::support::{Memory, providers, ring};
use aulora_crypto::{Error, Keyring, rotate};

const TEST: &str = "test";

#[tokio::test]
async fn a_fingerprint_is_the_documented_hmac() {
    // Computed apart from this crate, with Python's hmac module.
    let expected = "aulora-mac-v1.1.ehZSe6Bwiypx0STKycRGj_IXoK6ikyLr8w9FIQUITUU";
    let ring = ring().await;
    assert_eq!(ring.fingerprint(TEST, b"hello").as_deref(), Ok(expected));
    assert_eq!(ring.matches(TEST, b"hello", expected), Ok(true));
    assert_eq!(ring.matches(TEST, b"hello!", expected), Ok(false));
    assert_eq!(ring.matches("other", b"hello", expected), Ok(false));
    // A shorter tag would be easier to hit by chance.
    let short = &expected[..expected.len() - 4];
    assert_eq!(ring.matches(TEST, b"hello", short), Ok(false));
    for bad in [
        "",
        "aulora-mac-v1.1",
        "aulora-mac-v2.1.AAAA",
        "00ff",
        "a.b.c.d",
    ] {
        let refused = ring.matches(TEST, b"hello", bad);
        assert!(matches!(refused, Err(Error::Malformed(_))), "{bad}");
    }
}

#[tokio::test]
async fn a_fingerprint_outlives_a_rotation_and_never_turns_into_a_no() {
    let registry = Memory::default();
    let first = providers(("1", 1), &[]);
    let ring = Keyring::load(&first, &[]).await;
    rotate(&ring, &first, &registry).await.unwrap();
    let old = ring.fingerprint(TEST, b"hello").unwrap();
    let second = providers(("2", 2), &[("1", 1)]);
    rotate(&ring, &second, &registry).await.unwrap();
    let new = ring.fingerprint(TEST, b"hello").unwrap();
    assert!(old != new && new.starts_with("aulora-mac-v1.2."));
    let rows = registry.rows.lock().unwrap().clone();
    let restarted = Keyring::load(&second, &rows).await;
    for ring in [&ring, &restarted] {
        for made in [&old, &new] {
            assert_eq!(ring.matches(TEST, b"hello", made), Ok(true));
            assert_eq!(ring.matches(TEST, b"other", made), Ok(false));
        }
    }
    // Without the old key nobody knows, and nobody may guess.
    let forgetful = Keyring::load(&providers(("2", 2), &[]), &rows).await;
    assert_eq!(forgetful.matches(TEST, b"hello", &new), Ok(true));
    assert!(forgetful.matches(TEST, b"hello", &old).is_err());
}
