//! The part of the Convex sync protocol that 1.x clients need to read one query.
use crate::{Call, Limits, PublicConfig, REFUSED};
use axum::extract::ws::{CloseFrame, Message, WebSocket, close_code};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::watch,
    time::{Instant, MissedTickBehavior, interval_at, sleep_until, timeout},
};

#[derive(Deserialize)]
#[serde(tag = "type", rename_all_fields = "camelCase")]
enum Request {
    Connect {
        max_observed_timestamp: Option<String>,
    },
    Authenticate {
        base_version: u32,
        token_type: TokenType,
    },
    ModifyQuerySet {
        base_version: u32,
        new_version: u32,
        modifications: Vec<Change>,
    },
    Mutation {
        request_id: u32,
    },
    Action {
        request_id: u32,
    },
    Event,
}

#[derive(Deserialize)]
enum TokenType {
    None,
    User,
    Admin,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all_fields = "camelCase")]
enum Change {
    Add {
        query_id: u32,
        #[serde(flatten)]
        call: Call,
    },
    Remove {
        query_id: u32,
    },
}

/// A message the client could only send if it lost track of this socket. Closing
/// makes it reconnect and start again from version zero.
type Desync = &'static str;

/// The versions both sides count, and the subscriptions to the configuration.
#[derive(Default)]
struct Session {
    connected: bool,
    query_set: u32,
    identity: u32,
    timestamp: u64,
    /// The newest timestamp this client saw on an earlier socket.
    observed: u64,
    subscribed: BTreeSet<u32>,
}

impl Session {
    fn handle(
        &mut self,
        message: &str,
        config: &PublicConfig,
        queries: usize,
    ) -> Result<Option<Value>, Desync> {
        let request = serde_json::from_str(message).map_err(|_| "Unknown message")?;
        if self.connected == matches!(request, Request::Connect { .. }) {
            return Err("Connect must be sent first and only once");
        }
        Ok(match request {
            Request::Connect {
                max_observed_timestamp,
            } => {
                self.connected = true;
                self.observed = max_observed_timestamp
                    .and_then(|encoded| STANDARD.decode(encoded).ok()?.try_into().ok())
                    .map_or(0, u64::from_le_bytes);
                None
            }
            Request::Authenticate { base_version, .. } if base_version != self.identity => {
                return Err("Identity version mismatch");
            }
            Request::Authenticate {
                token_type: TokenType::None,
                ..
            } => {
                let identity = self.identity.saturating_add(1);
                Some(self.transition(self.query_set, identity, vec![]))
            }
            // The client then asks for a new token, gets a 401 and continues anonymously.
            Request::Authenticate { base_version, .. } => Some(json!({
                "type": "AuthError",
                "error": REFUSED,
                "baseVersion": base_version,
                "authUpdateAttempted": true,
            })),
            Request::ModifyQuerySet {
                base_version,
                new_version,
                modifications,
            } => {
                if base_version != self.query_set || new_version <= base_version {
                    return Err("Query set version mismatch");
                }
                let results = modifications
                    .into_iter()
                    .map(|change| self.change(change, config, queries))
                    .collect();
                Some(self.transition(new_version, self.identity, results))
            }
            Request::Mutation { request_id } => Some(refused("MutationResponse", request_id)),
            Request::Action { request_id } => Some(refused("ActionResponse", request_id)),
            Request::Event => None,
        })
    }

    fn change(&mut self, change: Change, config: &PublicConfig, queries: usize) -> Value {
        match change {
            Change::Add { query_id, call } => {
                if call.is_public_config()
                    && (self.subscribed.len() < queries || self.subscribed.contains(&query_id))
                {
                    self.subscribed.insert(query_id);
                    return updated(query_id, config);
                }
                json!({
                    "type": "QueryFailed",
                    "queryId": query_id,
                    "errorMessage": REFUSED,
                    "errorData": REFUSED,
                    "logLines": [],
                    "journal": null,
                })
            }
            Change::Remove { query_id } => {
                self.subscribed.remove(&query_id);
                json!({"type": "QueryRemoved", "queryId": query_id})
            }
        }
    }

    /// Sends a changed configuration to whoever still subscribes to it.
    fn refresh(&mut self, config: &PublicConfig) -> Option<Value> {
        let results: Vec<_> = self
            .subscribed
            .iter()
            .map(|id| updated(*id, config))
            .collect();
        (!results.is_empty()).then(|| self.transition(self.query_set, self.identity, results))
    }

    fn transition(&mut self, query_set: u32, identity: u32, modifications: Vec<Value>) -> Value {
        let start = self.version();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos() as u64);
        self.query_set = query_set;
        self.identity = identity;
        // A write that Convex accepted before the cutover settles in the client only
        // once it sees a timestamp at least as new.
        self.timestamp = now.max(self.observed).max(self.timestamp.saturating_add(1));
        json!({
            "type": "Transition",
            "startVersion": start,
            "endVersion": self.version(),
            "modifications": modifications,
        })
    }

    fn version(&self) -> Value {
        json!({
            "querySet": self.query_set,
            "identity": self.identity,
            "ts": STANDARD.encode(self.timestamp.to_le_bytes()),
        })
    }
}

fn updated(query_id: u32, config: &PublicConfig) -> Value {
    json!({
        "type": "QueryUpdated",
        "queryId": query_id,
        "value": config.query(),
        "logLines": [],
        "journal": null,
    })
}

fn refused(kind: &str, request_id: u32) -> Value {
    json!({
        "type": kind,
        "requestId": request_id,
        "success": false,
        "result": REFUSED,
        "errorData": REFUSED,
        "logLines": [],
    })
}

/// Runs one socket until the client leaves, falls silent or loses track.
pub(crate) async fn serve(
    mut socket: WebSocket,
    mut config: watch::Receiver<Arc<PublicConfig>>,
    limits: Limits,
) {
    let mut session = Session::default();
    let opened = Instant::now();
    let end = opened + limits.whole;
    let mut heard = opened;
    let mut ping = interval_at(opened + limits.ping, limits.ping);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    config.mark_unchanged();
    let mut changing = true;
    let (code, reason) = loop {
        let deadline = if session.connected {
            heard + limits.idle
        } else {
            opened + limits.handshake
        };
        let reply = tokio::select! {
            message = socket.recv() => {
                heard = Instant::now();
                match message {
                    Some(Ok(Message::Text(text)))
                        if !session.connected && text.len() > limits.first =>
                    {
                        break (close_code::SIZE, "Connect is too large");
                    }
                    Some(Ok(Message::Text(text))) => {
                        let current = config.borrow().clone();
                        match session.handle(&text, &current, limits.queries) {
                            Ok(reply) => reply,
                            Err(reason) => break (close_code::POLICY, reason),
                        }
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => None,
                    Some(Ok(Message::Binary(_))) => break (close_code::UNSUPPORTED, "Text only"),
                    Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                }
            }
            changed = config.changed(), if changing => {
                changing = changed.is_ok();
                let current = config.borrow().clone();
                if changing { session.refresh(&current) } else { None }
            }
            _ = ping.tick() => {
                // The message keeps the client from giving up, and the frame makes it
                // answer, since 1.x never replies to the message.
                if !send(&mut socket, Message::Ping(Default::default()), limits.send).await {
                    return;
                }
                Some(json!({"type": "Ping"}))
            }
            () = sleep_until(deadline) => break (close_code::AWAY, "Idle"),
            () = sleep_until(end) => break (close_code::AWAY, "Connect again"),
        };
        if let Some(reply) = reply
            && !send(
                &mut socket,
                Message::Text(reply.to_string().into()),
                limits.send,
            )
            .await
        {
            return;
        }
    };
    let close = CloseFrame {
        code,
        reason: reason.into(),
    };
    send(&mut socket, Message::Close(Some(close)), limits.send).await;
}

async fn send(socket: &mut WebSocket, message: Message, limit: Duration) -> bool {
    matches!(timeout(limit, socket.send(message)).await, Ok(Ok(())))
}
