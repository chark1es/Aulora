//! Requests that the server makes. Every feature sends them through
//! [`State::outbound`](crate::State::outbound), so a test can answer them.
use crate::address::is_public;
use axum::http::{HeaderMap, Method};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use std::{
    fmt,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    sync::{Arc, OnceLock},
    time::Duration,
};

pub type Sending<'a> = Pin<Box<dyn Future<Output = Result<Reply, Unreachable>> + Send + 'a>>;
pub type Delivering<'a> = Pin<Box<dyn Future<Output = Result<Reply, Undelivered>> + Send + 'a>>;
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
    /// Goes only to an HTTPS address in the public Internet. Set it with
    /// [`Request::public`] when a person chose the address.
    pub public: bool,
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
            public: false,
        }
    }
    /// For an address that a person chose, such as a push endpoint. It can't
    /// lead into the network of the server, also not through its name.
    #[must_use]
    pub fn public(mut self) -> Self {
        self.public = true;
        self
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

/// Why there is no complete reply, for what must not arrive twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Undelivered {
    /// No connection was made, so nothing was sent.
    NotSent,
    /// It may have arrived.
    Unknown,
}

/// Checks TLS certificates and follows no redirect.
pub trait HttpClient: Send + Sync {
    fn send(&self, request: Request) -> Sending<'_>;

    /// [`HttpClient::send`] for a client that can tell whether it sent anything.
    fn deliver(&self, request: Request) -> Delivering<'_> {
        Box::pin(async move { self.send(request).await.map_err(|_| Undelivered::Unknown) })
    }

    /// [`HttpClient::send`] with the reply's headers, for services that put
    /// limits, pages and versions there.
    fn exchange(&self, request: Request) -> Exchanging<'_> {
        let sending = self.send(request);
        Box::pin(async move { Ok((sending.await?, HeaderMap::new())) })
    }
}

/// An HTTPS address outside of the server's own network, as far as its text
/// tells. The addresses behind its name are checked when it is connected.
pub(crate) fn public_url(text: &str) -> Option<url::Url> {
    let url = url::Url::parse(text).ok()?;
    let outside = match url.host()? {
        url::Host::Domain(name) => {
            let name = name.trim_end_matches('.');
            let last = name.rsplit_once('.').map(|(_, last)| last);
            last.is_some_and(|last| !["localhost", "local", "internal"].contains(&last))
        }
        url::Host::Ipv4(ip) => is_public(IpAddr::V4(ip)),
        url::Host::Ipv6(ip) => is_public(IpAddr::V6(ip)),
    };
    let plain = url.username().is_empty() && url.password().is_none();
    (url.scheme() == "https" && outside && plain).then_some(url)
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

    /// Reaches nothing. A restored copy gets this one.
    pub(crate) fn held() -> Self {
        Self(Arc::new(Held))
    }

    pub async fn send(&self, request: Request) -> Result<Reply, Unreachable> {
        if request.public && public_url(&request.url).is_none() {
            return Err(Unreachable);
        }
        let (timeout, max) = (request.timeout, request.max_reply);
        match tokio::time::timeout(timeout, self.0.send(request)).await {
            Ok(Ok(reply)) if reply.body.len() <= max => Ok(reply),
            _ => Err(Unreachable),
        }
    }

    /// Like [`Outbound::send`], and says after a failure whether the request
    /// can be repeated without arriving twice.
    pub async fn deliver(&self, request: Request) -> Result<Reply, Undelivered> {
        if request.public && public_url(&request.url).is_none() {
            return Err(Undelivered::NotSent);
        }
        let (timeout, max) = (request.timeout, request.max_reply);
        match tokio::time::timeout(timeout, self.0.deliver(request)).await {
            Ok(Ok(reply)) if reply.body.len() <= max => Ok(reply),
            Ok(Err(e)) => Err(e),
            _ => Err(Undelivered::Unknown),
        }
    }

    /// [`Outbound::send`] with the reply's headers.
    pub async fn exchange(&self, request: Request) -> Result<(Reply, HeaderMap), Unreachable> {
        if request.public && public_url(&request.url).is_none() {
            return Err(Unreachable);
        }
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

/// Finds only public addresses. The check and the connection use the same
/// answer, so a name can't change in between.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .filter(|address| is_public(address.ip()))
                .collect();
            if found.is_empty() {
                return Err("the name has no public address".into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

struct Held;

impl HttpClient for Held {
    fn send(&self, _: Request) -> Sending<'_> {
        Box::pin(async { Err(Unreachable) })
    }
}

/// Built on first use, because it reads the certificate store.
#[derive(Default)]
struct System {
    any: OnceLock<Option<reqwest::Client>>,
    public: OnceLock<Option<reqwest::Client>>,
}

impl System {
    fn client(&self, public: bool) -> Result<&reqwest::Client, Undelivered> {
        let client = if public { &self.public } else { &self.any };
        client
            .get_or_init(|| {
                let mut builder = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .user_agent("Aulora");
                if public {
                    // A proxy would look the name up by itself.
                    builder = builder
                        .no_proxy()
                        .dns_resolver(Arc::new(PublicOnly))
                        .connect_timeout(Duration::from_secs(5));
                }
                builder
                    .build()
                    .inspect_err(|_| eprintln!("the HTTP client couldn't be built"))
                    .ok()
            })
            .as_ref()
            .ok_or(Undelivered::NotSent)
    }

    /// The one place where a request leaves. The other methods drop what their
    /// callers don't ask for.
    async fn round_trip(&self, request: Request) -> Result<(Reply, HeaderMap), Undelivered> {
        let client = self.client(request.public)?;
        let mut call = client.request(request.method, request.url);
        for (name, value) in request.headers {
            call = call.header(name, value);
        }
        if !request.body.is_empty() {
            call = call.body(request.body);
        }
        let mut reply = call.send().await.map_err(|e| {
            if e.is_connect() || e.is_builder() {
                Undelivered::NotSent
            } else {
                Undelivered::Unknown
            }
        })?;
        let location = reply
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let headers = reply.headers().clone();
        let mut body = Vec::new();
        while let Some(chunk) = reply.chunk().await.map_err(|_| Undelivered::Unknown)? {
            if body.len() + chunk.len() > request.max_reply {
                return Err(Undelivered::Unknown);
            }
            body.extend_from_slice(&chunk);
        }
        let reply = Reply {
            status: reply.status().as_u16(),
            location,
            body,
        };
        Ok((reply, headers))
    }
}

impl HttpClient for System {
    fn send(&self, request: Request) -> Sending<'_> {
        Box::pin(async move { Ok(self.exchange(request).await?.0) })
    }

    fn deliver(&self, request: Request) -> Delivering<'_> {
        Box::pin(async move { Ok(self.round_trip(request).await?.0) })
    }

    fn exchange(&self, request: Request) -> Exchanging<'_> {
        Box::pin(async move { self.round_trip(request).await.map_err(|_| Unreachable) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_public_address_is_https_and_outside() {
        for good in [
            "https://push.example.com/a?b=c",
            "https://push.example.com:8443/a",
            "https://9.9.9.9/a",
        ] {
            assert!(public_url(good).is_some(), "{good}");
        }
        for bad in [
            "http://push.example.com/a",
            "https://localhost/a",
            "https://push.localhost/a",
            "https://postgres/a",
            "https://metadata.google.internal/a",
            "https://printer.local./a",
            "https://127.0.0.1/a",
            "https://2130706433/a",
            "https://0x7f.1/a",
            "https://[::1]/a",
            "https://[::ffff:10.0.0.1]/a",
            "https://user@push.example.com/a",
            "https://user:secret@push.example.com/a",
            "ftp://push.example.com/a",
            "push.example.com",
            "",
        ] {
            assert!(public_url(bad).is_none(), "{bad}");
        }
    }

    #[tokio::test]
    async fn a_name_that_leads_inside_is_never_connected() {
        // The hosts file of every system has this name, without a public address.
        let Ok(name) = "localhost".parse::<Name>() else {
            panic!("the name is valid");
        };
        assert!(PublicOnly.resolve(name).await.is_err());
        let system = Outbound::system();
        let inside = Request::get("https://127.0.0.1/").public();
        let result = system.deliver(inside).await;
        assert_eq!(result.err(), Some(Undelivered::NotSent));
        let inside = Request::get("https://127.0.0.1/").public();
        assert_eq!(system.send(inside).await.err(), Some(Unreachable));
        let inside = Request::get("https://127.0.0.1/").public();
        assert_eq!(system.exchange(inside).await.err(), Some(Unreachable));
    }

    /// Everything else goes through [`Outbound`], which a restored copy replaces. So a
    /// file belongs here only if it asks `State::held` first, or if only an operator
    /// or an owner starts it. Say which.
    #[test]
    fn only_these_files_connect_by_themselves() {
        const KNOWN: [(&str, &str); 9] = [
            ("files/drive.rs", "asks held()"),
            (
                "files/engines/guard.rs",
                "tries whether a worker is closed in",
            ),
            ("lib.rs", "the client that a copy replaces"),
            ("mail/send.rs", "asks held() before a letter"),
            ("operations/cli.rs", "the health check of this machine"),
            ("operations/doctor.rs", "somebody asked, or it isn't a copy"),
            ("operations/relay.rs", "for doctor"),
            ("operations/store.rs", "for doctor, backups and restores"),
            ("outbound.rs", "this file"),
        ];
        const SIGNS: [&str; 10] = [
            "reqwest::Client",
            "reqwest::get",
            "TcpStream::connect",
            "TcpSocket",
            "UdpSocket::bind",
            "UnixStream::connect",
            "connect_async(",
            "AsyncSmtp",
            "GoogleDrive::new(",
            "Outbound::system()",
        ];
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let (mut folders, mut found) = (vec![root.clone()], Vec::new());
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.ends_with("tests") || path.ends_with("tests.rs") {
                    continue;
                }
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                if path.extension().is_none_or(|extension| extension != "rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&path)
                    .unwrap()
                    .replace("\r\n", "\n");
                let text = text.split("#[cfg(test)]\nmod tests").next().unwrap();
                if SIGNS.iter().any(|sign| text.contains(sign)) {
                    let name = path.strip_prefix(&root).unwrap().to_str().unwrap();
                    found.push(name.replace('\\', "/"));
                }
            }
        }
        found.sort();
        assert_eq!(found, KNOWN.map(|(file, _)| file));
    }

    #[tokio::test]
    async fn a_refused_connection_sent_nothing() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let request = Request::get(format!("http://{address}/"));
        let result = Outbound::system().deliver(request).await;
        assert_eq!(result.err(), Some(Undelivered::NotSent));
    }

    #[tokio::test]
    async fn a_connection_that_breaks_may_have_delivered() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let mut byte = [0];
                socket.readable().await.unwrap();
                let _ = socket.try_read(&mut byte);
            }
        });
        let request = Request::post(format!("http://{address}/"), "text/plain", "x");
        let result = Outbound::system().deliver(request).await;
        assert_eq!(result.err(), Some(Undelivered::Unknown));
    }
}
