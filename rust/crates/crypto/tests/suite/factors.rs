use crate::support::ring;
use aulora_crypto::{BackupCodes, Error, FactorError, LegacyFactor, Purpose, Secret};

#[tokio::test]
async fn envelopes_bind_account_and_purpose() {
    let ring = ring().await;
    let secret = Secret::from("JBSWY3DPEHPK3PXP");
    let sealed = ring.seal_totp_secret("a1", &secret).unwrap();
    assert!(sealed.starts_with("aulora-sse-v1.1."));
    let opened = ring.open_totp_secret("a1", &sealed).unwrap();
    assert_eq!(opened.expose(), secret.expose());

    let unauthentic = FactorError::Envelope(Error::Unauthentic {
        version: "1".into(),
        key_proven: true,
    });
    assert_eq!(
        ring.open_totp_secret("a2", &sealed).unwrap_err(),
        unauthentic
    );
    assert_eq!(
        ring.open_backup_codes("a1", &sealed).unwrap_err(),
        unauthentic
    );
    let codes = ring
        .seal_backup_codes("a1", &BackupCodes::new(vec!["one".into()]))
        .unwrap();
    assert_eq!(
        ring.open_totp_secret("a1", &codes).unwrap_err(),
        unauthentic
    );
    assert_eq!(
        ring.seal_totp_secret("a1", &Secret::new(vec![])),
        Err(FactorError::Content)
    );
}

#[tokio::test]
async fn backup_codes_work_once() {
    let ring = ring().await;
    let mut codes = BackupCodes::new(vec!["one".into(), "t\"w\\o".into(), "three".into()]);
    assert!(!codes.redeem("four"));
    assert!(!codes.redeem(""));
    assert!(codes.redeem("t\"w\\o"));
    let sealed = ring.seal_backup_codes("a1", &codes).unwrap();
    let mut codes = ring.open_backup_codes("a1", &sealed).unwrap();
    assert_eq!(codes.remaining(), 2);
    assert!(!codes.redeem("t\"w\\o"));
    assert!(codes.redeem("one") && codes.redeem("three"));
    assert_eq!(codes.remaining(), 0);
    let sealed = ring.seal_backup_codes("a1", &codes).unwrap();
    assert_eq!(
        ring.open_backup_codes("a1", &sealed).unwrap().remaining(),
        0
    );
    assert_eq!(
        format!("{:?}", BackupCodes::new(vec!["visible".into()])),
        "BackupCodes([redacted]; 1)"
    );
}

#[tokio::test]
async fn conversion_refuses_what_it_cannot_verify() {
    let ring = ring().await;
    let auth = Secret::from("secret");
    for (value, expected) in [
        ("", FactorError::Unsupported),
        ("zz", FactorError::Unsupported),
        ("$ba$1$00", FactorError::Unsupported),
        ("00".repeat(23).as_str(), FactorError::Unsupported),
        ("00".repeat(60).as_str(), FactorError::Legacy),
    ] {
        let legacy = LegacyFactor {
            secret: value,
            backup_codes: value,
        };
        assert_eq!(
            ring.convert_factor(&auth, "a1", legacy),
            Err(expected),
            "{value}"
        );
    }
    // Content that authenticates but isn't a list of codes.
    let sealed = ring
        .seal_string(&Purpose::BackupCodes.context("a1"), "{}")
        .unwrap();
    assert_eq!(
        ring.open_backup_codes("a1", &sealed).unwrap_err(),
        FactorError::Content
    );
}
