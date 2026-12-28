//! Requests that the server makes. Every feature sends them through
//! [`State::outbound`](crate::State::outbound), so a test can answer them.
use axum::http::{HeaderMap, Method};
use std::{
    fmt,
    pin::Pin,
    sync::{Arc, OnceLock},
    time::Duration,
};

pub type Sending<'a> = Pin<Box<dyn Future<Output = Result<Reply, Unreachable>> + Send + 'a>>;
pub type Exchanging<'a> =
    Pin<Box<dyn Future<Output = Result<(Reply, HeaderMap), Unreachable>> + Send + 'a>>;

/// Can hold secrets in every field, so it has no `Debug`.
pub struct Request {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
    /// For the whole exchange.
    pub timeout: Duration,
    /// A larger reply counts as a failure.
    pub max_reply: usize,
}

impl Request {
    pub fn new(method: Method, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            headers: Vec::new(),
            body: Vec::new(),
            timeout: Duration::from_secs(10),
            max_reply: 1024 * 1024,
        }
    }
    pub fn get(url: impl Into<String>) -> Self {
        Self::new(Method::GET, url)
    }
    pub fn post(url: impl Into<String>, content_type: &str, body: impl Into<Vec<u8>>) -> Self {
        let mut request = Self::new(Method::POST, url).header("content-type", content_type);
        request.body = body.into();
        request
    }
    #[must_use]
    pub fn header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }
}

pub struct Reply {
    pub status: u16,
    /// Where a redirect points. It isn't followed.
    pub location: Option<String>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// No complete reply arrived. It says no more, because HTTP libraries put the
/// URL into their messages, and a URL can hold a secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unreachable;

/// Checks TLS certificates and follows no redirect.
pub trait HttpClient: Send + Sync {
    fn send(&self, request: Request) -> Sending<'_>;

    /// The same with the reply's headers, for services that put limits, pages
    /// and versions there.
    fn exchange(&self, request: Request) -> Exchanging<'_> {
        let sending = self.send(request);
        Box::pin(async move { Ok((sending.await?, HeaderMap::new())) })
    }
}

/// An address that the server may send secrets to: HTTPS, or HTTP on this
/// machine. Not a link-local one, where clouds keep their credentials.
pub(crate) fn https_url(text: &str) -> Option<url::Url> {
    let url = url::Url::parse(text).ok()?;
    let (local, reachable) = match url.host()? {
        url::Host::Domain(name) => (name == "localhost", true),
        url::Host::Ipv4(ip) => (ip.is_loopback(), !ip.is_link_local()),
        url::Host::Ipv6(ip) => (ip.is_loopback(), !ip.is_unicast_link_local()),
    };
    let safe = url.scheme() == "https" || (url.scheme() == "http" && local);
    (safe && reachable && url.username().is_empty() && url.password().is_none()).then_some(url)
}

#[derive(Clone)]
pub struct Outbound(Arc<dyn HttpClient>);

impl Outbound {
    pub fn new(client: Arc<dyn HttpClient>) -> Self {
        Self(client)
    }

    /// The real network, with the system's certificate authorities.
    pub fn system() -> Self {
        Self(Arc::new(System::default()))
    }

    pub async fn send(&self, request: Request) -> Result<Reply, Unreachable> {
        let (timeout, max) = (request.timeout, request.max_reply);
        match tokio::time::timeout(timeout, self.0.send(request)).await {
            Ok(Ok(reply)) if reply.body.len() <= max => Ok(reply),
            _ => Err(Unreachable),
        }
    }

    /// [`Self::send`] with the reply's headers.
    pub async fn exchange(&self, request: Request) -> Result<(Reply, HeaderMap), Unreachable> {
        let (timeout, max) = (request.timeout, request.max_reply);
        match tokio::time::timeout(timeout, self.0.exchange(request)).await {
            Ok(Ok(answer)) if answer.0.body.len() <= max => Ok(answer),
            _ => Err(Unreachable),
        }
    }
}

impl fmt::Debug for Outbound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Outbound")
    }
}

/// Built on first use, because it reads the certificate store.
#[derive(Default)]
struct System(OnceLock<Option<reqwest::Client>>);

impl System {
    fn client(&self) -> Result<&reqwest::Client, Unreachable> {
        self.0
            .get_or_init(|| {
                reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .user_agent("Aulora")
                    .build()
                    .inspect_err(|_| eprintln!("the HTTP client couldn't be built"))
                    .ok()
            })
            .as_ref()
            .ok_or(Unreachable)
    }
}

impl HttpClient for System {
    fn send(&self, request: Request) -> Sending<'_> {
        Box::pin(async move { Ok(self.exchange(request).await?.0) })
    }

    fn exchange(&self, request: Request) -> Exchanging<'_> {
        Box::pin(async move {
            let mut call = self.client()?.request(request.method, request.url);
            for (name, value) in request.headers {
                call = call.header(name, value);
            }
            if !request.body.is_empty() {
                call = call.body(request.body);
            }
            let mut reply = call.send().await.map_err(|_| Unreachable)?;
            let location = reply
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned);
            let headers = reply.headers().clone();
            let mut body = Vec::new();
            while let Some(chunk) = reply.chunk().await.map_err(|_| Unreachable)? {
                if body.len() + chunk.len() > request.max_reply {
                    return Err(Unreachable);
                }
                body.extend_from_slice(&chunk);
            }
            let reply = Reply {
                status: reply.status().as_u16(),
                location,
                body,
            };
            Ok((reply, headers))
        })
    }
}
