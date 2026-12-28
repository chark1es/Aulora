//! Where root keys come from. Remote managers only ever unwrap.
use crate::{RootKey, Secret, encoding, sigv4};
use serde_json::Value;
use std::{
    fmt,
    future::Future,
    pin::Pin,
    sync::Arc,
    time::{Duration, SystemTime},
};
use url::Url;
use zeroize::Zeroizing;

type Headers = Vec<(&'static str, Secret)>;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Far above any unwrap response.
const MAX_RESPONSE: usize = 64 * 1024;
const MAX_REDIRECTS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderKind {
    Local,
    Vault,
    AwsKms,
    GcpKms,
    Http,
}

impl ProviderKind {
    /// The name used by `AULORA_EKM_PROVIDER` and the version registry.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Vault => "vault",
            Self::AwsKms => "aws-kms",
            Self::GcpKms => "gcp-kms",
            Self::Http => "http",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        [
            Self::Local,
            Self::Vault,
            Self::AwsKms,
            Self::GcpKms,
            Self::Http,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == name)
    }
}

impl fmt::Display for ProviderKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why a key manager gave no key. Never holds a URL, header or response body.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ProviderError {
    #[error("the key manager did not answer in time")]
    Timeout,
    #[error("the key manager could not be reached")]
    Transport,
    #[error("the key manager answered with a redirect that is not followed")]
    Redirected,
    #[error("the key manager answered with status {0}")]
    Status(u16),
    #[error("the key manager's response was malformed")]
    Malformed,
    #[error("the configured key is not base64 of 32 bytes")]
    InvalidKey,
}

/// A `POST` to a key manager.
#[derive(Debug)]
pub struct HttpRequest {
    pub url: String,
    pub headers: Vec<(&'static str, Secret)>,
    pub body: Secret,
    /// Stop reading the response body after this many bytes.
    pub max_response_bytes: usize,
}

#[derive(Debug)]
pub struct HttpResponse {
    /// The URL that answered. A different one means a followed redirect.
    pub url: String,
    pub status: u16,
    /// The `Location` header, if there was one.
    pub location: Option<String>,
    pub body: Secret,
}

/// The request failed before a response arrived. Carries no detail, because
/// HTTP libraries put URLs in their messages.
#[derive(Debug)]
pub struct TransportFailed;

/// The server's HTTP client. It must verify TLS certificates and must not
/// follow redirects: [`Remote`] decides about those. It needs no timeout.
pub trait HttpClient: Send + Sync {
    fn post(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, TransportFailed>>;
}

/// Source of one version's root key.
pub trait KeyProvider: Send + Sync {
    fn kind(&self) -> ProviderKind;
    fn unwrap_root(&self) -> BoxFuture<'_, Result<RootKey, ProviderError>>;
}

/// Derives the key in process from deployment configuration.
pub struct Local(RootKey);

impl Local {
    pub fn new(root: RootKey) -> Self {
        Self(root)
    }
}

impl KeyProvider for Local {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Local
    }

    fn unwrap_root(&self) -> BoxFuture<'_, Result<RootKey, ProviderError>> {
        Box::pin(async { Ok(self.0.clone()) })
    }
}

/// Applies the timeout, redirect and size rules to every key manager request.
#[derive(Clone)]
pub struct Remote {
    client: Arc<dyn HttpClient>,
    timeout: Duration,
}

impl Remote {
    /// `timeout` covers one whole unwrap, including redirects.
    pub fn new(client: Arc<dyn HttpClient>, timeout: Duration) -> Self {
        Self { client, timeout }
    }

    async fn unwrap(
        &self,
        url: &Url,
        headers: Headers,
        body: String,
        redirects: usize,
        field: &[&str],
    ) -> Result<RootKey, ProviderError> {
        let body = Secret::from(body);
        let answer = tokio::time::timeout(
            self.timeout,
            self.exchange(url.clone(), headers, body, redirects),
        )
        .await
        .map_err(|_| ProviderError::Timeout)??;
        root_from(&answer, field)
    }

    async fn exchange(
        &self,
        mut url: Url,
        headers: Headers,
        body: Secret,
        redirects: usize,
    ) -> Result<Secret, ProviderError> {
        let origin = url.origin();
        for _ in 0..=redirects {
            let response = self
                .client
                .post(HttpRequest {
                    url: url.to_string(),
                    headers: headers.clone(),
                    body: body.clone(),
                    max_response_bytes: MAX_RESPONSE,
                })
                .await
                .map_err(|TransportFailed| ProviderError::Transport)?;
            // A client that followed a redirect itself has already sent the
            // credentials on, so at least refuse the key that came back.
            if Url::parse(&response.url).map(|url| url.origin()) != Ok(origin.clone()) {
                return Err(ProviderError::Redirected);
            }
            match response.status {
                200..=299 if response.body.expose().len() <= MAX_RESPONSE => {
                    return Ok(response.body);
                }
                200..=299 => return Err(ProviderError::Malformed),
                // Only these keep the method and body.
                307 | 308 => {
                    url = response
                        .location
                        .and_then(|location| url.join(&location).ok())
                        .filter(|next| next.origin() == origin)
                        .ok_or(ProviderError::Redirected)?;
                }
                300..=399 => return Err(ProviderError::Redirected),
                status => return Err(ProviderError::Status(status)),
            }
        }
        Err(ProviderError::Redirected)
    }
}

/// Reads one base64 field of a JSON response.
fn root_from(answer: &Secret, field: &[&str]) -> Result<RootKey, ProviderError> {
    let mut value: Value =
        serde_json::from_slice(answer.expose()).map_err(|_| ProviderError::Malformed)?;
    for name in field {
        value = value
            .get_mut(name)
            .map(Value::take)
            .ok_or(ProviderError::Malformed)?;
    }
    let Value::String(encoded) = value else {
        return Err(ProviderError::Malformed);
    };
    let encoded = Zeroizing::new(encoded);
    encoding::decode(&encoded)
        .and_then(RootKey::from_manager)
        .ok_or(ProviderError::Malformed)
}

const JSON: &str = "application/json";

fn bearer(token: &Secret) -> Secret {
    Secret::new([b"Bearer ".as_slice(), token.expose()].concat())
}

/// Vault Transit: `POST /v1/<mount>/decrypt/<key>`.
pub struct VaultTransit {
    pub remote: Remote,
    /// The complete decrypt URL.
    pub url: Url,
    pub token: Secret,
    pub namespace: Option<String>,
    pub wrapped: String,
}

impl KeyProvider for VaultTransit {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Vault
    }

    fn unwrap_root(&self) -> BoxFuture<'_, Result<RootKey, ProviderError>> {
        let mut headers = vec![
            ("content-type", JSON.into()),
            ("x-vault-token", self.token.clone()),
        ];
        if let Some(namespace) = &self.namespace {
            headers.push(("x-vault-namespace", namespace.as_str().into()));
        }
        let body = format!(r#"{{"ciphertext":{}}}"#, encoding::json(&self.wrapped));
        Box::pin(async move {
            let field = ["data", "plaintext"];
            self.remote
                .unwrap(&self.url, headers, body, MAX_REDIRECTS, &field)
                .await
        })
    }
}

/// An operator's own unwrap service: `POST <base>/v1/unwrap`.
pub struct HttpProxy {
    pub remote: Remote,
    /// The complete unwrap URL.
    pub url: Url,
    pub token: Option<Secret>,
    pub kek_id: String,
    pub wrapped: String,
}

impl KeyProvider for HttpProxy {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Http
    }

    fn unwrap_root(&self) -> BoxFuture<'_, Result<RootKey, ProviderError>> {
        let mut headers = vec![("content-type", JSON.into())];
        if let Some(token) = &self.token {
            headers.push(("authorization", bearer(token)));
        }
        let body = format!(
            r#"{{"wrappedKey":{},"kekId":{}}}"#,
            encoding::json(&self.wrapped),
            encoding::json(&self.kek_id)
        );
        Box::pin(async move {
            self.remote
                .unwrap(&self.url, headers, body, MAX_REDIRECTS, &["key"])
                .await
        })
    }
}

/// Google Cloud KMS: `POST <key name>:decrypt` with an access token.
pub struct GcpKms {
    pub remote: Remote,
    /// The complete decrypt URL.
    pub url: Url,
    pub token: Option<Secret>,
    pub wrapped: String,
}

impl KeyProvider for GcpKms {
    fn kind(&self) -> ProviderKind {
        ProviderKind::GcpKms
    }

    fn unwrap_root(&self) -> BoxFuture<'_, Result<RootKey, ProviderError>> {
        let mut headers = vec![("content-type", JSON.into())];
        if let Some(token) = &self.token {
            headers.push(("authorization", bearer(token)));
        }
        let body = format!(r#"{{"ciphertext":{}}}"#, encoding::json(&self.wrapped));
        Box::pin(async move {
            self.remote
                .unwrap(&self.url, headers, body, MAX_REDIRECTS, &["plaintext"])
                .await
        })
    }
}

#[derive(Clone, Debug)]
pub struct AwsCredentials {
    pub access_key_id: String,
    pub secret_access_key: Secret,
    pub session_token: Option<Secret>,
}

/// AWS KMS `Decrypt`, signed with Signature Version 4.
pub struct AwsKms {
    pub remote: Remote,
    pub region: String,
    pub key_id: String,
    pub credentials: AwsCredentials,
    pub wrapped: String,
    pub clock: fn() -> SystemTime,
}

impl AwsKms {
    fn request(&self) -> Option<(Url, Headers, String)> {
        let host = format!("kms.{}.amazonaws.com", self.region);
        let url = Url::parse(&format!("https://{host}/")).ok()?;
        // Anything else in the region would change where the request goes.
        if url.host_str() != Some(host.as_str()) || url.path() != "/" {
            return None;
        }
        let body = format!(
            r#"{{"CiphertextBlob":{},"KeyId":{}}}"#,
            encoding::json(&self.wrapped),
            encoding::json(&self.key_id)
        );
        let mut headers = vec![
            ("content-type", "application/x-amz-json-1.1".into()),
            ("x-amz-target", "TrentService.Decrypt".into()),
        ];
        sigv4::sign(
            &sigv4::Request {
                method: "POST",
                host: &host,
                body: body.as_bytes(),
                region: &self.region,
                service: "kms",
                time: (self.clock)(),
            },
            &self.credentials,
            &mut headers,
        );
        Some((url, headers, body))
    }
}

impl KeyProvider for AwsKms {
    fn kind(&self) -> ProviderKind {
        ProviderKind::AwsKms
    }

    fn unwrap_root(&self) -> BoxFuture<'_, Result<RootKey, ProviderError>> {
        Box::pin(async move {
            let (url, headers, body) = self.request().ok_or(ProviderError::Transport)?;
            // The signature covers one URL, so no redirect is followed.
            self.remote
                .unwrap(&url, headers, body, 0, &["Plaintext"])
                .await
        })
    }
}
