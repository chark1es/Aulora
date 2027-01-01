//! Requests and the live connection to one server, over a TLS that asks the app whom to
//! trust.

use std::{collections::BTreeSet, ops::Range, sync::Arc, time::Duration};

use aulora_api::{MAX_SERVER_FRAME, Server as Frame, SessionOver, attachments::MAX_THUMBNAIL};
use aulora_api_client::{Fetch, Origin, Reply, Secret, sign_in::Method};
use futures_util::{SinkExt as _, StreamExt as _};
use reqwest::{
    Body, Client, Response,
    header::{CONTENT_TYPE, RANGE},
    redirect::Policy,
};
use rustls::{ClientConfig, client::danger::ServerCertVerifier, crypto::CryptoProvider};
use serde_json::Value;
use tokio::{
    sync::{mpsc::UnboundedReceiver, oneshot, watch},
    time::timeout,
};
use tokio_tungstenite::{
    Connector, connect_async_tls_with_config,
    tungstenite::{
        Error, Message,
        client::IntoClientRequest as _,
        http::{HeaderValue, StatusCode, header::AUTHORIZATION},
        protocol::WebSocketConfig,
    },
};

use crate::{
    Ask, Bytes, Refusal,
    progress::{Moved, Pieces},
};

const CONNECT: Duration = Duration::from_secs(10);
const REQUEST: Duration = Duration::from_secs(20);
/// How long a part of a file may stand still. What has left can wait in the system for a
/// while on a slow line, and the server needs a moment to store it.
const SILENCE: Duration = Duration::from_secs(2 * 60);
/// For what has no other end than that.
const PATIENCE: Duration = Duration::from_secs(24 * 60 * 60);
/// Of an answer that says why there is no file.
const REASON: usize = 64 * 1024;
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
    /// With the reason, if the server said one.
    Unauthorized(Option<SessionOver>),
}

/// Somebody is about to leave, and can still change their mind. Until then no frame begins to go out.
pub struct Hold {
    /// The connections that wait.
    pub all: watch::Receiver<BTreeSet<u64>>,
    /// This one.
    pub socket: u64,
}

impl Hold {
    /// Ends at once if nobody holds this connection.
    async fn over(&mut self) {
        let socket = self.socket;
        let waited = self.all.wait_for(|all| !all.contains(&socket)).await;
        if waited.is_err() {
            // The app is gone, and so is this connection in a moment.
            std::future::pending::<()>().await;
        }
    }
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
        reply(request.send().await.ok()?).await
    }

    /// Sends a part of a file. The same goes for the answer.
    pub async fn put(&self, path: &str, bytes: Bytes, token: &Secret) -> Option<Reply> {
        let request = self.http.put(format!("{}{path}", self.origin));
        let request = request.bearer_auth(token.expose()).timeout(PATIENCE);
        let moved = Moved::default();
        let body = Body::wrap(Pieces::new(bytes.0, moved.clone()));
        let sent = async { reply(request.body(body).send().await.ok()?).await };
        moved.within(SILENCE, sent).await?
    }

    /// The bytes at a path, or this part of them, and the status. Never more than were asked
    /// for, or than a small picture has. An address of a file is good without a token, so none
    /// goes with it.
    pub async fn fetch(&self, path: &str, range: Option<Range<u64>>) -> Option<(u16, Bytes)> {
        let mut request = self.http.get(format!("{}{path}", self.origin));
        let mut most = MAX_THUMBNAIL;
        if let Some(range) = &range {
            let last = range.end.checked_sub(1)?;
            request = request.header(RANGE, format!("bytes={}-{last}", range.start));
            most = range.end - range.start;
        }
        let sent = request.timeout(PATIENCE).send();
        let answer = timeout(SILENCE, sent).await.ok()?.ok()?;
        let status = answer.status().as_u16();
        let most = usize::try_from(most).ok()?.max(REASON);
        Some((status, Bytes(read(answer, most).await?)))
    }

    /// Runs one live connection until it ends. Closes it once nobody can send any more
    /// frames. `received` gets each frame with its size in bytes, and ends the connection with
    /// false. While there is a `hold`, it listens and doesn't begin to send anything.
    pub async fn live(
        &self,
        token: &Secret,
        mut frames: UnboundedReceiver<String>,
        mut closed: oneshot::Receiver<()>,
        mut hold: Hold,
        received: impl Fn(Frame, usize) -> bool,
    ) -> End {
        let Ok(mut request) = self.origin.socket().into_client_request() else {
            return End::Closed(None);
        };
        let Ok(mut bearer) = HeaderValue::from_str(&format!("Bearer {}", token.expose())) else {
            return End::Unauthorized(None);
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
            _ = &mut closed => return End::Asked,
        };
        let mut socket = match connected {
            Ok(Ok((socket, _))) => socket,
            Ok(Err(Error::Http(answer))) if answer.status() == StatusCode::UNAUTHORIZED => {
                // As much of the body as came with the head, which is all of it or nothing. The
                // account asks once more without it.
                let body = answer.body().as_deref().unwrap_or_default();
                let body = serde_json::from_slice::<Value>(body).ok();
                return End::Unauthorized(body.as_ref().and_then(SessionOver::of));
            }
            _ => return End::Closed(self.refused()),
        };
        let mut next = None;
        loop {
            tokio::select! {
                // Ahead of the frames that still wait.
                biased;
                _ = &mut closed => {
                    let _ = timeout(GOODBYE, socket.close(None)).await;
                    return End::Asked;
                }
                frame = frames.recv(), if next.is_none() => match frame {
                    Some(text) => next = Some(text),
                    None => return End::Asked,
                },
                // Looked at again for each frame, right before it goes: somebody can have agreed to leave
                // while the one before it was stuck.
                () = hold.over(), if next.is_some() => {
                    let Some(text) = next.take() else {
                        continue;
                    };
                    let sent = tokio::select! {
                        biased;
                        // On a slow line this can take long. A polite end would send the rest of it
                        // first, and half a frame is nothing to the server.
                        _ = &mut closed => return End::Asked,
                        sent = socket.send(Message::text(text)) => sent,
                    };
                    if sent.is_err() {
                        return End::Closed(None);
                    }
                }
                message = socket.next() => match message {
                    Some(Ok(Message::Text(text))) => {
                        // A frame from a newer server that this can't read is skipped.
                        if let Ok(frame) = serde_json::from_str(&text)
                            && !received(frame, text.len())
                        {
                            return End::Closed(None);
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

/// Everything that an answer holds, or nothing if that is too much.
async fn read(mut answer: Response, most: usize) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    while let Some(part) = timeout(SILENCE, answer.chunk()).await.ok()?.ok()? {
        if data.len() + part.len() > most {
            return None;
        }
        data.extend_from_slice(&part);
    }
    Some(data)
}

async fn reply(answer: Response) -> Option<Reply> {
    let status = answer.status().as_u16();
    // As much as the server ever sends at once.
    let data = read(answer, MAX_SERVER_FRAME).await?;
    let body = String::from_utf8(data).ok()?;
    Some(Reply { status, body })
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
