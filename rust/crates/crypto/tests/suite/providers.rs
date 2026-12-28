use crate::support::{FakeHttp, message, unchecked};
use aulora_crypto::{
    ConfigError, Error, HttpRequest, HttpResponse, KeyState, Keyring, ProviderError, Providers,
    Remote, Status, TransportFailed,
};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

/// Base64 of 32 bytes of 1.
const KEY: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";
const TOKEN: &str = "visible-token";

fn vault() -> HashMap<&'static str, String> {
    [
        ("AULORA_EKM_PROVIDER", "vault"),
        ("VAULT_ADDR", "https://vault.example.test"),
        ("VAULT_TOKEN", TOKEN),
        ("AULORA_KEK_WRAPPED", "vault:v1:x"),
    ]
    .map(|(name, value)| (name, value.to_owned()))
    .into()
}

fn configure(
    env: &HashMap<&'static str, String>,
    http: Arc<FakeHttp>,
) -> Result<Providers, ConfigError> {
    let remote = Remote::new(http, Duration::from_millis(50));
    Providers::from_env(&|name| env.get(name).cloned(), &remote)
}

fn silent() -> Arc<FakeHttp> {
    FakeHttp::new(|_| None)
}

fn answer(request: &HttpRequest, status: u16, body: &str) -> HttpResponse {
    HttpResponse {
        url: request.url.clone(),
        status,
        location: None,
        body: body.into(),
    }
}

fn vault_body() -> String {
    format!(r#"{{"data":{{"plaintext":"{KEY}"}}}}"#)
}

async fn outcome(env: &HashMap<&'static str, String>, http: Arc<FakeHttp>) -> KeyState {
    let providers = configure(env, http).unwrap();
    let ring = Keyring::load(&providers, &[unchecked("1", Status::Active)]).await;
    assert!(!format!("{:?}", ring.readiness()).contains(TOKEN));
    ring.readiness().remove(0).state
}

fn blocked(cause: ProviderError) -> KeyState {
    KeyState::Blocked(Error::KeyUnavailable {
        version: "1".into(),
        cause,
    })
}

#[tokio::test]
async fn responses_that_give_no_key_are_told_apart() {
    for (status, body, cause) in [
        (403, "visible-token denied", ProviderError::Status(403)),
        (500, "", ProviderError::Status(500)),
        (301, "", ProviderError::Redirected),
        (307, "", ProviderError::Redirected),
        (200, "not json", ProviderError::Malformed),
        (200, "{}", ProviderError::Malformed),
        (200, r#"{"data":{"plaintext":7}}"#, ProviderError::Malformed),
        (
            200,
            r#"{"data":{"plaintext":""}}"#,
            ProviderError::Malformed,
        ),
        (
            200,
            r#"{"data":{"plaintext":"!"}}"#,
            ProviderError::Malformed,
        ),
        (200, " ".repeat(70_000).as_str(), ProviderError::Malformed),
    ] {
        let body = body.to_owned();
        let http = FakeHttp::new(move |request| Some(Ok(answer(request, status, &body))));
        assert_eq!(outcome(&vault(), http).await, blocked(cause), "{status}");
    }
    let http = FakeHttp::new(|_| Some(Err(TransportFailed)));
    assert_eq!(
        outcome(&vault(), http).await,
        blocked(ProviderError::Transport)
    );
}

#[tokio::test]
async fn a_silent_manager_times_out() {
    let started = Instant::now();
    assert_eq!(
        outcome(&vault(), silent()).await,
        blocked(ProviderError::Timeout)
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn redirects_stay_on_the_origin() {
    const HOME: &str = "https://vault.example.test/v1/transit/decrypt/aulora-kek";
    for (location, allowed) in [
        ("/v1/moved", true),
        ("https://vault.example.test:443/v1/moved", true),
        ("https://other.example.test/v1/moved", false),
        ("https://vault.example.test:8443/v1/moved", false),
        ("http://vault.example.test/v1/moved", false),
        ("//other.example.test/", false),
    ] {
        let http = FakeHttp::new(move |request| {
            Some(Ok(if request.url == HOME {
                HttpResponse {
                    location: Some(location.into()),
                    ..answer(request, 307, "")
                }
            } else {
                answer(request, 200, &vault_body())
            }))
        });
        let state = outcome(&vault(), http.clone()).await;
        if allowed {
            assert_eq!(state, KeyState::Unproven, "{location}");
            assert_eq!(http.urls(), [HOME, "https://vault.example.test/v1/moved"]);
        } else {
            assert_eq!(state, blocked(ProviderError::Redirected), "{location}");
            assert_eq!(http.urls(), [HOME], "{location}");
        }
    }

    let looping = FakeHttp::new(|request| {
        Some(Ok(HttpResponse {
            location: Some("/again".into()),
            ..answer(request, 308, "")
        }))
    });
    assert_eq!(
        outcome(&vault(), looping.clone()).await,
        blocked(ProviderError::Redirected)
    );
    assert_eq!(looping.urls().len(), 4);

    // A client that follows redirects itself is noticed.
    let followed = FakeHttp::new(|request| {
        Some(Ok(HttpResponse {
            url: "https://other.example.test/".into(),
            ..answer(request, 200, &vault_body())
        }))
    });
    assert_eq!(
        outcome(&vault(), followed).await,
        blocked(ProviderError::Redirected)
    );
}

#[tokio::test]
async fn aws_requests_are_signed_and_never_redirected() {
    let env: HashMap<_, _> = [
        ("AULORA_EKM_PROVIDER", "aws-kms"),
        ("AWS_REGION", "eu-west-1"),
        ("AWS_KMS_KEY_ID", "key"),
        ("AWS_ACCESS_KEY_ID", "AKIDEXAMPLE"),
        ("AWS_SECRET_ACCESS_KEY", "synthetic"),
        ("AWS_SESSION_TOKEN", "session"),
        ("AULORA_KEK_WRAPPED", "eA=="),
    ]
    .map(|(name, value)| (name, value.to_owned()))
    .into();
    let http = FakeHttp::new(|request| {
        Some(Ok(HttpResponse {
            location: Some("/elsewhere".into()),
            ..answer(request, 307, "")
        }))
    });
    assert_eq!(
        outcome(&env, http.clone()).await,
        blocked(ProviderError::Redirected)
    );
    let requests = http.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].url, "https://kms.eu-west-1.amazonaws.com/");
    let header = |wanted: &str| {
        let (_, value) = requests[0]
            .headers
            .iter()
            .find(|(name, _)| *name == wanted)
            .unwrap();
        String::from_utf8(value.expose().to_vec()).unwrap()
    };
    assert_eq!(header("x-amz-security-token"), "session");
    let date = header("x-amz-date");
    let day = &date[..8];
    let authorization = header("authorization");
    assert!(authorization.starts_with(&format!(
        "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/{day}/eu-west-1/kms/aws4_request, \
         SignedHeaders=content-type;host;x-amz-date;x-amz-security-token;x-amz-target, Signature="
    )));
    assert!(!format!("{requests:?}").contains("session"));
}

#[test]
fn configuration_mistakes_never_fall_back() {
    let missing = |name| ConfigError::Missing {
        version: "1".into(),
        name,
    };
    let invalid = |name| ConfigError::Invalid {
        version: "1".into(),
        name,
    };
    let check = |env: &[(&'static str, &str)], expected: ConfigError| {
        let env: HashMap<_, _> = env.iter().map(|(n, v)| (*n, (*v).to_owned())).collect();
        let error = configure(&env, silent()).err();
        assert_eq!(error, Some(expected), "{env:?}");
    };
    let secret = ("INSTANCE_SECRET", "secret");
    check(&[], missing("AULORA_ENCRYPTION_KEY or INSTANCE_SECRET"));
    check(
        &[("AULORA_EKM_PROVIDER", "valut"), secret],
        invalid("AULORA_EKM_PROVIDER"),
    );
    check(
        &[("AULORA_ENCRYPTION_KEY", "AAAA"), secret],
        invalid("AULORA_ENCRYPTION_KEY"),
    );
    check(
        &[("AULORA_EKM_PROVIDER", "vault"), secret],
        missing("VAULT_ADDR"),
    );
    check(
        &[
            ("AULORA_EKM_PROVIDER", "http"),
            ("EKM_PROXY_URL", "ftp://x"),
        ],
        invalid("EKM_PROXY_URL"),
    );
    check(
        &[
            ("AULORA_EKM_PROVIDER", "gcp-kms"),
            ("GCP_KMS_KEY_NAME", "http://cloudkms.googleapis.com/v1/k"),
        ],
        invalid("GCP_KMS_KEY_NAME"),
    );
    check(
        &[
            ("AULORA_EKM_PROVIDER", "aws-kms"),
            ("AWS_REGION", "x.example.test/"),
        ],
        invalid("AWS_REGION"),
    );
    check(
        &[("AULORA_ENCRYPTION_KEY_VERSION", "1.2"), secret],
        ConfigError::Invalid {
            version: "1.2".into(),
            name: "AULORA_ENCRYPTION_KEY_VERSION",
        },
    );
    for retired in ["[]", "{", r#"{"0":"x"}"#, r#"{"1":{}}"#] {
        check(
            &[secret, ("AULORA_RETIRED_KEYS", retired)],
            ConfigError::Retired,
        );
    }
}

#[tokio::test]
async fn gcp_accepts_a_resource_name() {
    let env: HashMap<_, _> = [
        ("AULORA_EKM_PROVIDER", "gcp-kms"),
        ("GCP_KMS_KEY_NAME", "projects/p/cryptoKeys/k"),
        ("AULORA_KEK_WRAPPED", "eA=="),
    ]
    .map(|(name, value)| (name, value.to_owned()))
    .into();
    let http = FakeHttp::new(|request| {
        Some(Ok(answer(
            request,
            200,
            &format!(r#"{{"plaintext":"{KEY}"}}"#),
        )))
    });
    assert_eq!(outcome(&env, http.clone()).await, KeyState::Unproven);
    assert_eq!(
        http.urls(),
        ["https://cloudkms.googleapis.com/v1/projects/p/cryptoKeys/k:decrypt"]
    );
}

/// Moving a local key into Vault changes the root, because 1.x used an
/// unwrapped key directly but derived a local one. The old version therefore
/// needs its own entry.
#[tokio::test]
async fn retired_versions_keep_their_own_configuration() {
    let local = [("AULORA_ENCRYPTION_KEY", KEY.to_owned())].into();
    let before = configure(&local, silent()).unwrap();
    let registry = crate::support::Memory::default();
    let ring = Keyring::load(&before, &[]).await;
    aulora_crypto::rotate(&ring, &before, &registry)
        .await
        .unwrap();
    let sealed = ring.seal_string(&message("c"), "old").unwrap();

    let http = || FakeHttp::new(|request| Some(Ok(answer(request, 200, &vault_body()))));
    let mut env = vault();
    env.insert("AULORA_ENCRYPTION_KEY_VERSION", "2".into());
    let rows = registry.rows.lock().unwrap().clone();
    let ring = Keyring::load(&configure(&env, http()).unwrap(), &rows).await;
    assert_eq!(
        ring.open_string(&message("c"), &sealed),
        Err(Error::NotConfigured("1".into()))
    );

    // Vault holds the same 32 bytes, which are still the wrong root.
    env.insert("AULORA_RETIRED_KEYS", r#"{"1":{}}"#.into());
    let ring = Keyring::load(&configure(&env, http()).unwrap(), &rows).await;
    assert_eq!(
        ring.open_string(&message("c"), &sealed),
        Err(Error::WrongKey("1".into()))
    );

    env.insert(
        "AULORA_RETIRED_KEYS",
        format!(r#"{{"1":{{"AULORA_EKM_PROVIDER":"local","AULORA_ENCRYPTION_KEY":"{KEY}"}}}}"#),
    );
    let ring = Keyring::load(&configure(&env, http()).unwrap(), &rows).await;
    assert_eq!(
        ring.open_string(&message("c"), &sealed).as_deref(),
        Ok("old")
    );
}

/// 1.x derived every version from one local key, so versions that the
/// configuration doesn't list still open.
#[tokio::test]
async fn unlisted_local_versions_use_the_current_key() {
    let mut env: HashMap<_, _> = [("INSTANCE_SECRET", "secret".to_owned())].into();
    let first = configure(&env, silent()).unwrap();
    let registry = crate::support::Memory::default();
    let ring = Keyring::load(&first, &[]).await;
    aulora_crypto::rotate(&ring, &first, &registry)
        .await
        .unwrap();
    let sealed = ring.seal_string(&message("c"), "old").unwrap();
    env.insert("AULORA_ENCRYPTION_KEY_VERSION", "2".into());
    let second = configure(&env, silent()).unwrap();
    aulora_crypto::rotate(&ring, &second, &registry)
        .await
        .unwrap();
    assert_eq!(ring.active_version().as_deref(), Some("2"));
    let rows = registry.rows.lock().unwrap().clone();
    let cold = Keyring::load(&second, &rows).await;
    assert!(cold.open_string(&message("c"), &sealed).is_ok());

    // An empty override unsets a variable, which brings back an older secret.
    env.insert("AULORA_ENCRYPTION_KEY", KEY.into());
    env.insert("AULORA_ENCRYPTION_KEY_VERSION", "3".into());
    let versions = r#"{"1":{"AULORA_ENCRYPTION_KEY":""},"2":{"AULORA_ENCRYPTION_KEY":""}}"#;
    env.insert("AULORA_RETIRED_KEYS", versions.into());
    let third = configure(&env, silent()).unwrap();
    aulora_crypto::rotate(&ring, &third, &registry)
        .await
        .unwrap();
    let rows = registry.rows.lock().unwrap().clone();
    let cold = Keyring::load(&third, &rows).await;
    assert!(cold.open_string(&message("c"), &sealed).is_ok());
}
