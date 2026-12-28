//! Requests and the live connection to one server, over a TLS that asks the app whom to
//! trust.

use std::{sync::Arc, time::Duration};

use aulora_api::{MAX_SERVER_FRAME, Server as Frame};
use aulora_api_client::{Fetch, Origin, Reply, Secret, sign_in::Method};
use futures_util::{SinkExt as _, StreamExt as _};
use reqwest::{Client, header::CONTENT_TYPE, redirect::Policy};
use rustls::{ClientConfig, client::danger::ServerCertVerifier, crypto::CryptoProvider};
use tokio::{sync::mpsc::UnboundedReceiver, time::timeout};
use tokio_tungstenite::{
    Connector, connect_async_tls_with_config,
    tungstenite::{
        Error, Message,
        client::IntoClientRequest as _,
        http::{HeaderValue, StatusCode, header::AUTHORIZATION},
        protocol::WebSocketConfig,
    },
};

use crate::{Ask, Refusal};

const CONNECT: Duration = Duration::from_secs(10);
const REQUEST: Duration = Duration::from_secs(20);
/// How long a connection may take to close politely.
const GOODBYE: Duration = Duration::from_secs(2);

/// The system's own judgement of certificates. Never one that is less strict than what
/// other apps on the device do.
pub trait Trust: ServerCertVerifier {
    /// Why the last certificate was refused since the last call, if it was. `rustls` only
    /// passes on that it was.
    fn refused(&self) -> Option<Refusal>;
}

pub struct Server {
    origin: Origin,
    http: Client,
    tls: Arc<ClientConfig>,
    trust: Arc<dyn Trust>,
}

/// How a live connection ended.
pub enum End {
    /// The app closed it.
    Asked,
    Closed(Option<Refusal>),
    Unauthorized,
}

impl Server {
    /// `agent` names the app and its version. `trust` makes the judge for this server.
    pub fn new<T: Trust + 'static>(
        origin: Origin,
        agent: &str,
        trust: impl FnOnce(&CryptoProvider) -> T,
    ) -> Option<Self> {
        let builder = ClientConfig::builder();
        let trust = Arc::new(trust(builder.crypto_provider()));
        let tls = builder
            .dangerous()
            // Not less strict: see `Trust`.
            .with_custom_certificate_verifier(trust.clone())
            .with_no_client_auth();
        let http = Client::builder()
            .use_preconfigured_tls(tls.clone())
            // It would lead a password or token to a server that nobody named.
            .redirect(Policy::none())
            .connect_timeout(CONNECT)
            .timeout(REQUEST)
            .user_agent(agent)
            .build()
            .ok()?;
        Some(Self {
            origin,
            http,
            tls: Arc::new(tls),
            trust,
        })
    }

    /// Why the system refused the certificate since the last call, if it did.
    pub fn refused(&self) -> Option<Refusal> {
        self.trust.refused()
    }

    /// `None` if nobody answered, or nobody that makes sense.
    pub async fn ask(&self, ask: &Ask, token: Option<&Secret>) -> Option<Reply> {
        let url = format!("{}{}", self.origin, ask.path);
        let mut request = match ask.method {
            Method::Get => self.http.get(url),
            Method::Post => self.http.post(url),
        };
        if let Some(token) = token {
            request = request.bearer_auth(token.expose());
        }
        if let Some(body) = &ask.body {
            request = request
                .header(CONTENT_TYPE, "application/json")
                .body(body.expose().to_owned());
        }
        let mut answer = request.send().await.ok()?;
        let mut data = Vec::new();
        while let Some(part) = answer.chunk().await.ok()? {
            // As much as the server ever sends at once.
            if data.len() + part.len() > MAX_SERVER_FRAME {
                return None;
            }
            data.extend_from_slice(&part);
        }
        Some(Reply {
            status: answer.status().as_u16(),
            body: String::from_utf8(data).ok()?,
        })
    }

    /// Runs one live connection until it ends. Closes it once nobody can send any more
    /// frames.
    pub async fn live(
        &self,
        token: &Secret,
        mut frames: UnboundedReceiver<String>,
        received: impl Fn(Frame),
    ) -> End {
        let Ok(mut request) = self.origin.socket().into_client_request() else {
            return End::Closed(None);
        };
        let Ok(mut bearer) = HeaderValue::from_str(&format!("Bearer {}", token.expose())) else {
            return End::Unauthorized;
        };
        bearer.set_sensitive(true);
        request.headers_mut().insert(AUTHORIZATION, bearer);
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_SERVER_FRAME))
            .max_frame_size(Some(MAX_SERVER_FRAME));
        let connector = Some(Connector::Rustls(self.tls.clone()));
        let connecting = connect_async_tls_with_config(request, Some(config), true, connector);
        let connected = tokio::select! {
            connected = timeout(CONNECT, connecting) => connected,
            // Nobody sends a frame before it is open, so this only ends with the app's
            // patience.
            None = frames.recv() => return End::Asked,
        };
        let mut socket = match connected {
            Ok(Ok((socket, _))) => socket,
            Ok(Err(Error::Http(answer))) if answer.status() == StatusCode::UNAUTHORIZED => {
                return End::Unauthorized;
            }
            _ => return End::Closed(self.refused()),
        };
        loop {
            tokio::select! {
                frame = frames.recv() => match frame {
                    Some(text) => {
                        if socket.send(Message::text(text)).await.is_err() {
                            return End::Closed(None);
                        }
                    }
                    None => {
                        let _ = timeout(GOODBYE, socket.close(None)).await;
                        return End::Asked;
                    }
                },
                message = socket.next() => match message {
                    Some(Ok(Message::Text(text))) => {
                        // A frame from a newer server that this can't read is skipped.
                        if let Ok(frame) = serde_json::from_str(&text) {
                            received(frame);
                        }
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => return End::Closed(None),
                    // The library answers pings by itself.
                    Some(Ok(_)) => {}
                },
            }
        }
    }
}

impl Fetch for Server {
    async fn get(&self, path: &str) -> Option<Reply> {
        let ask = Ask {
            method: Method::Get,
            path: path.to_owned(),
            body: None,
        };
        self.ask(&ask, None).await
    }
}
