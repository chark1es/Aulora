//! Connections to LiveKit on systems where only the app can ask whom to trust.
//!
//! The SDK reads the system's certificate authorities from files. It knows no place for them on
//! Android and iOS, so there it finds none and refuses every `wss` address. The phones judge the
//! certificates of their server through the system instead, which also knows the authorities that
//! the person installed. This does the same for LiveKit.

use std::sync::Arc;

use async_trait::async_trait;
use futures_util::{
    SinkExt, StreamExt,
    stream::{SplitSink, SplitStream},
};
use livekit_net::{
    Header, HttpClient, HttpMethod, HttpResponse, TransportError, WsClient, WsConnectResult,
    WsConnection,
};
use reqwest::redirect::Policy;
use rustls::{
    ClientConfig,
    client::danger::ServerCertVerifier,
    crypto::{CryptoProvider, ring},
};
use tokio::{
    net::TcpStream,
    sync::Mutex,
    time::{Duration, timeout},
};
use tokio_tungstenite::{
    Connector, MaybeTlsStream, WebSocketStream, connect_async_tls_with_config,
    tungstenite::{
        Error, Message,
        client::IntoClientRequest,
        error::ProtocolError,
        http::{HeaderName, HeaderValue},
    },
};

/// Has a judge of the app's own look at every LiveKit from now on. `judge` makes it, for the same
/// cryptography that the connection to the server has. Call this before the first call. The first
/// one counts for as long as the process runs. False if there can be no connections this way, and
/// then the SDK goes on with its own.
#[must_use]
pub fn trust<T: ServerCertVerifier + 'static>(judge: impl FnOnce(&CryptoProvider) -> T) -> bool {
    let provider = provider();
    let judge = Arc::new(judge(&provider));
    let Some(client) = Client::new(provider, judge) else {
        return false;
    };
    let client = Arc::new(client);
    livekit_net::set_ws_client(client.clone());
    livekit_net::set_http_client(client);
    true
}

/// What the process already encrypts with, which is what the connection to the server chose. In a
/// process without one it is `ring`: that is what the apps ship, and what their licences name.
///
/// `rustls` marks `ring` as deprecated because it knows no key exchange that a quantum computer
/// can't break. Another provider is a change for every connection at once, and not only for this
/// one: see "Post-quantum key exchange for all connections" in `rust/BACKLOG.md`.
#[allow(deprecated, reason = "every connection of the apps has this provider")]
fn provider() -> Arc<CryptoProvider> {
    let present = CryptoProvider::get_default().cloned();
    present.unwrap_or_else(|| Arc::new(ring::default_provider()))
}

struct Client {
    tls: Arc<ClientConfig>,
    http: reqwest::Client,
}

impl Client {
    fn new(provider: Arc<CryptoProvider>, judge: Arc<dyn ServerCertVerifier>) -> Option<Self> {
        let tls = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .ok()?
            .dangerous()
            .with_custom_certificate_verifier(judge)
            .with_no_client_auth();
        let http = reqwest::Client::builder()
            .use_preconfigured_tls(tls.clone())
            // The requests have the token in them.
            .redirect(Policy::none())
            .no_proxy()
            .build()
            .ok()?;
        Some(Self {
            tls: Arc::new(tls),
            http,
        })
    }
}

fn failed(error: impl ToString) -> TransportError {
    TransportError::Connection(error.to_string())
}

#[async_trait]
impl WsClient for Client {
    async fn connect(
        &self,
        url: String,
        headers: Vec<Header>,
        timeout_ms: u64,
    ) -> Result<WsConnectResult, TransportError> {
        let mut request = url.into_client_request().map_err(failed)?;
        for header in headers {
            let name: HeaderName = header.name.parse().map_err(failed)?;
            let value: HeaderValue = header.value.parse().map_err(failed)?;
            request.headers_mut().insert(name, value);
        }
        let connector = Some(Connector::Rustls(self.tls.clone()));
        let connecting = connect_async_tls_with_config(request, None, true, connector);
        let connected = timeout(Duration::from_millis(timeout_ms), connecting).await;
        let (socket, _) = connected
            .map_err(|_| TransportError::Timeout)?
            .map_err(|error| match error {
                // The SDK then asks why, and learns whether the token was refused.
                Error::Http(answer) => TransportError::Http {
                    status: answer.status().as_u16(),
                },
                other => failed(other),
            })?;
        let (writer, reader) = socket.split();
        Ok(WsConnectResult {
            connection: Arc::new(Line {
                writer: Mutex::new(writer),
                reader: Mutex::new(reader),
            }),
        })
    }
}

#[async_trait]
impl HttpClient for Client {
    async fn request(
        &self,
        method: HttpMethod,
        url: String,
        headers: Vec<Header>,
        body: Option<Vec<u8>>,
    ) -> Result<HttpResponse, TransportError> {
        let mut request = match method {
            HttpMethod::Get => self.http.get(url),
            HttpMethod::Post => self.http.post(url),
        };
        for header in headers {
            request = request.header(header.name, header.value);
        }
        if let Some(body) = body {
            request = request.body(body);
        }
        let answer = request.send().await.map_err(failed)?;
        let status = answer.status().as_u16();
        let headers = answer.headers().iter().filter_map(|(name, value)| {
            Some(Header {
                name: name.as_str().into(),
                value: value.to_str().ok()?.into(),
            })
        });
        Ok(HttpResponse {
            status,
            headers: headers.collect(),
            body: answer.bytes().await.map_err(failed)?.to_vec(),
        })
    }
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct Line {
    writer: Mutex<SplitSink<Socket, Message>>,
    reader: Mutex<SplitStream<Socket>>,
}

#[async_trait]
impl WsConnection for Line {
    async fn send(&self, frame: Vec<u8>) -> Result<(), TransportError> {
        let mut writer = self.writer.lock().await;
        writer
            .send(Message::Binary(frame.into()))
            .await
            .map_err(failed)
    }

    async fn recv(&self) -> Result<Option<Vec<u8>>, TransportError> {
        let mut reader = self.reader.lock().await;
        loop {
            match reader.next().await {
                Some(Ok(Message::Binary(frame))) => return Ok(Some(frame.to_vec())),
                // The answer only waits until something is sent, and that can take long.
                Some(Ok(Message::Ping(_))) => {
                    let _ = self.writer.lock().await.flush().await;
                }
                Some(Ok(Message::Close(_))) | None => return Ok(None),
                Some(Ok(_)) => {}
                Some(Err(error)) if is_end(&error) => return Ok(None),
                Some(Err(error)) => return Err(failed(error)),
            }
        }
    }

    async fn close(&self) {
        let _ = self.writer.lock().await.close().await;
    }
}

/// Whether the other side is gone, politely or not.
fn is_end(error: &Error) -> bool {
    match error {
        Error::ConnectionClosed
        | Error::AlreadyClosed
        | Error::Protocol(ProtocolError::ResetWithoutClosingHandshake) => true,
        Error::Io(error) => error.kind() == std::io::ErrorKind::UnexpectedEof,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex as StdMutex;

    use ::ring::{
        rand::SystemRandom,
        signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair},
    };
    use rustls::{
        CertificateError, DigitallySignedStruct, ServerConfig, SignatureScheme,
        client::danger::{HandshakeSignatureValid, ServerCertVerified},
        pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
        sign::{CertifiedKey, SingleCertAndKey},
    };
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
        task::JoinHandle,
    };
    use tokio_rustls::{TlsAcceptor, server::TlsStream};

    use super::*;

    const CERTIFICATE: &[u8] = b"only the app's own judge looks at this";

    /// Stands for the phone's system. It remembers whom it was asked about.
    #[derive(Debug)]
    struct Judge {
        accepts: bool,
        asked: StdMutex<Vec<String>>,
    }

    impl Judge {
        fn new(accepts: bool) -> Arc<Self> {
            Arc::new(Self {
                accepts,
                asked: StdMutex::default(),
            })
        }
    }

    impl ServerCertVerifier for Judge {
        fn verify_server_cert(
            &self,
            end_entity: &CertificateDer<'_>,
            _: &[CertificateDer<'_>],
            server_name: &ServerName<'_>,
            _: &[u8],
            _: UnixTime,
        ) -> Result<ServerCertVerified, rustls::Error> {
            assert_eq!(end_entity.as_ref(), CERTIFICATE);
            let mut asked = self.asked.lock().unwrap();
            asked.push(server_name.to_str().into_owned());
            if self.accepts {
                Ok(ServerCertVerified::assertion())
            } else {
                Err(CertificateError::UnknownIssuer.into())
            }
        }

        fn verify_tls12_signature(
            &self,
            _: &[u8],
            _: &CertificateDer<'_>,
            _: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            Ok(HandshakeSignatureValid::assertion())
        }

        fn verify_tls13_signature(
            &self,
            _: &[u8],
            _: &CertificateDer<'_>,
            _: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            Ok(HandshakeSignatureValid::assertion())
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            let algorithms = provider().signature_verification_algorithms;
            algorithms.supported_schemes()
        }
    }

    /// A server with a key of its own, for one connection. Nothing if the other side ended it
    /// before the encryption stood.
    async fn server() -> (u16, JoinHandle<Option<TlsStream<TcpStream>>>) {
        let random = SystemRandom::new();
        let key = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &random).unwrap();
        let key = PrivateKeyDer::from(PrivatePkcs8KeyDer::from(key.as_ref().to_vec()));
        let key = ring::sign::any_ecdsa_type(&key).unwrap();
        let own = CertifiedKey::new(vec![CERTIFICATE.into()], key);
        let config = ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(SingleCertAndKey::from(own)));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepting = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let acceptor = TlsAcceptor::from(Arc::new(config));
            acceptor.accept(socket).await.ok()
        });
        (port, accepting)
    }

    /// Reads one request and refuses it. Returns what was asked.
    async fn refuse(stream: Option<TlsStream<TcpStream>>) -> String {
        let mut stream = stream.expect("a connection that is trusted");
        let mut request = vec![];
        while !request.ends_with(b"\r\n\r\n") {
            request.push(stream.read_u8().await.unwrap());
        }
        let answer = b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\n\r\n";
        stream.write_all(answer).await.unwrap();
        stream.shutdown().await.unwrap();
        String::from_utf8(request).unwrap()
    }

    fn token() -> Vec<Header> {
        vec![Header {
            name: "Authorization".into(),
            value: "Bearer synthetic".into(),
        }]
    }

    #[tokio::test]
    async fn frames_go_both_ways_once_the_phone_trusts_the_server() {
        let judge = Judge::new(true);
        let client = Client::new(provider(), judge.clone()).unwrap();
        let (port, accepting) = server().await;
        let echo = tokio::spawn(async move {
            let stream = accepting.await.unwrap().expect("a trusted connection");
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            socket.send(Message::Ping("?".into())).await.unwrap();
            let mut answers = vec![];
            while let Some(Ok(message)) = socket.next().await {
                match message {
                    Message::Pong(_) => answers.push("pong"),
                    Message::Binary(frame) => {
                        answers.push("frame");
                        socket.send(Message::Binary(frame)).await.unwrap();
                        socket.close(None).await.unwrap();
                    }
                    _ => {}
                }
            }
            answers
        });
        let url = format!("wss://localhost:{port}/livekit/rtc");
        let connected = client.connect(url, token(), 10_000).await;
        let Ok(WsConnectResult { connection: line }) = connected else {
            panic!("no connection");
        };
        line.send(vec![1, 2, 3]).await.unwrap();
        assert_eq!(line.recv().await.unwrap(), Some(vec![1, 2, 3]));
        assert_eq!(line.recv().await.unwrap(), None);
        line.close().await;
        assert!(echo.await.unwrap().contains(&"pong"));
        assert_eq!(*judge.asked.lock().unwrap(), ["localhost"]);
    }

    #[tokio::test]
    async fn a_server_that_the_phone_refuses_never_gets_the_token() {
        let client = Client::new(provider(), Judge::new(false)).unwrap();
        let (port, accepting) = server().await;
        let url = format!("wss://localhost:{port}/livekit/rtc");
        let connected = client.connect(url, token(), 10_000).await;
        assert!(matches!(connected, Err(TransportError::Connection(_))));
        assert!(accepting.await.unwrap().is_none());

        let (port, accepting) = server().await;
        let url = format!("https://localhost:{port}/livekit/rtc/validate");
        let asked = client.request(HttpMethod::Get, url, token(), None).await;
        assert!(matches!(asked, Err(TransportError::Connection(_))));
        assert!(accepting.await.unwrap().is_none());
    }

    /// The session gets a new grant after this one, and only waits after any other.
    #[tokio::test]
    async fn a_refused_token_is_told_from_a_server_that_is_away() {
        let client = Client::new(provider(), Judge::new(true)).unwrap();
        let (port, accepting) = server().await;
        let refusing = tokio::spawn(async move { refuse(accepting.await.unwrap()).await });
        let url = format!("wss://localhost:{port}/livekit/rtc");
        let connected = client.connect(url, token(), 10_000).await;
        assert!(matches!(
            connected,
            Err(TransportError::Http { status: 401 })
        ));
        assert!(refusing.await.unwrap().contains("Bearer synthetic"));

        let (port, accepting) = server().await;
        let refusing = tokio::spawn(async move { refuse(accepting.await.unwrap()).await });
        let url = format!("https://localhost:{port}/livekit/rtc/validate");
        let asked = client.request(HttpMethod::Get, url, token(), None).await;
        assert_eq!(asked.unwrap().status, 401);
        assert!(refusing.await.unwrap().contains("Bearer synthetic"));
    }
}
