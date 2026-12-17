use anyhow::{Result, ensure};
use aulora_protocol::{CONFIG, DISCOVERY, MAX_FRAME, SYNC, config, discovery};
use reqwest::{Client, Url};
use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{CertificateDer, pem::PemObject},
};
use std::{sync::Arc, time::Duration};
use tokio_tungstenite::{
    Connector, MaybeTlsStream, WebSocketStream, connect_async_tls_with_config,
    tungstenite::{client::IntoClientRequest, protocol::WebSocketConfig},
};

pub type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;
struct Credential(reqwest::header::HeaderValue);

fn session_credential() -> Result<Credential> {
    let value = std::env::var("M0B_TOKEN")?;
    let mut header = reqwest::header::HeaderValue::from_str(&format!("Bearer {value}"))?;
    header.set_sensitive(true);
    Ok(Credential(header))
}

pub struct Endpoint {
    origin: Url,
    credential: Credential,
    http: Client,
    tls: Arc<ClientConfig>,
    pub author: String,
}

fn origin(url: &str) -> Result<Url> {
    let u = Url::parse(url)?;
    ensure!(
        u.scheme() == "https"
            && u.username().is_empty()
            && u.password().is_none()
            && u.path() == "/"
            && u.query().is_none()
            && u.fragment().is_none()
    );
    Ok(u)
}

impl Endpoint {
    pub fn load(url: &str) -> Result<Self> {
        let origin = origin(url)?;
        let author = std::env::var("M0B_MEMBER")?;
        ensure!(matches!(author.as_str(), "mira" | "theo" | "observer"));
        let pem = std::fs::read(std::env::var("M0B_CA")?)?;
        let mut roots = RootCertStore::empty();
        roots.add(CertificateDer::from_pem_slice(&pem)?)?;
        let tls = ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let http = Client::builder()
            .use_preconfigured_tls(tls.clone())
            .redirect(reqwest::redirect::Policy::none())
            .https_only(true)
            .timeout(Duration::from_secs(5))
            .build()?;
        Ok(Self {
            origin,
            credential: session_credential()?,
            http,
            tls: Arc::new(tls),
            author,
        })
    }
    async fn check(&self, path: &str, expected: serde_json::Value) -> Result<()> {
        let mut response = self
            .http
            .get(self.origin.join(path)?)
            .send()
            .await?
            .error_for_status()?;
        ensure!(response.status() == 200);
        let mut data = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(data.len() + chunk.len() <= 8192);
            data.extend_from_slice(&chunk);
        }
        ensure!(serde_json::from_slice::<serde_json::Value>(&data)? == expected);
        Ok(())
    }
    pub async fn connect(&self) -> Result<Socket> {
        self.check(DISCOVERY, discovery()).await?;
        self.check(CONFIG, config()).await?;
        self.socket(SYNC).await
    }
    pub async fn socket(&self, path: &str) -> Result<Socket> {
        let mut target = self.origin.join(path)?;
        target
            .set_scheme("wss")
            .map_err(|_| anyhow::anyhow!("bad scheme"))?;
        let mut req = target.as_str().into_client_request()?;
        req.headers_mut()
            .insert("Authorization", self.credential.0.clone());
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_FRAME))
            .max_frame_size(Some(MAX_FRAME))
            .write_buffer_size(0)
            .max_write_buffer_size(65536);
        let connector = Some(Connector::Rustls(self.tls.clone()));
        Ok(
            connect_async_tls_with_config(req, Some(config), true, connector)
                .await?
                .0,
        )
    }
}

#[test]
fn only_https_origins() {
    for url in [
        "http://host",
        "https://host/sync",
        "https://host?x",
        "https://user@host",
    ] {
        assert!(origin(url).is_err());
    }
    assert!(origin("https://localhost:38443").is_ok());
}

pub fn auth_failure(error: &anyhow::Error) -> Option<super::Update> {
    use tokio_tungstenite::tungstenite::Error;
    let Error::Http(response) = error.downcast_ref::<Error>()? else {
        return None;
    };
    if !matches!(response.status().as_u16(), 401 | 403) {
        return None;
    }
    match response
        .headers()
        .get(aulora_protocol::AUTH_REASON)?
        .to_str()
        .ok()?
    {
        "revoked" => Some(super::Update::Denied),
        "expired" | "invalid" => Some(super::Update::SignInRequired),
        _ => None,
    }
}

#[test]
fn only_explicit_revocation_purges() {
    use tokio_tungstenite::tungstenite::{Error, http::Response};
    for code in [401, 403] {
        let failure = |reason: &str| {
            let response = Response::builder()
                .status(code)
                .header(aulora_protocol::AUTH_REASON, reason)
                .body(None)
                .unwrap();
            auth_failure(&Error::Http(Box::new(response)).into())
        };
        assert!(failure("").is_none());
        assert!(matches!(
            failure("expired"),
            Some(super::Update::SignInRequired)
        ));
        assert!(matches!(failure("revoked"), Some(super::Update::Denied)));
    }
}
