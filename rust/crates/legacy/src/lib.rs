//! Keeps 1.x clients informed for the whole of 2.x. They can read the public
//! configuration, which tells them to update, and nothing else.
#![recursion_limit = "256"]
mod config;
mod sync;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State, ws::WebSocketUpgrade},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{any, get, post},
};
pub use config::{Encryption, Invalid, MIN_CLIENT_VERSION, Provider, PublicConfig, Settings};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::{Semaphore, watch};
use tower_http::{cors::CorsLayer, set_header::SetResponseHeaderLayer};

/// What 1.x clients show when anything but the public configuration is refused.
pub const REFUSED: &str = "This workspace now runs Aulora 2.0. Update Aulora to continue.";
/// Convex's status for a function that failed. 1.x HTTP clients read its JSON body.
const FUNCTION_FAILED: u16 = 560;
/// Bytes in one HTTP request. The only function that is still there takes no arguments.
const MAX_REQUEST: usize = 64 * 1024;

/// Supplies the public configuration. [`router`] subscribes once and drops its
/// reference, so the adapter only ever holds already public values.
pub trait ConfigSource {
    fn subscribe(&self) -> watch::Receiver<Arc<PublicConfig>>;
}

impl ConfigSource for watch::Receiver<Arc<PublicConfig>> {
    fn subscribe(&self) -> watch::Receiver<Arc<PublicConfig>> {
        self.clone()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Open sync sockets. Further upgrades get HTTP 503 and the client backs off.
    pub connections: usize,
    /// Bytes in one WebSocket message. A reconnecting 1.x client
    /// sends its whole query set in one message.
    pub message: usize,
    /// Configuration subscriptions per socket. Refused queries are not stored.
    pub queries: usize,
    /// Time to send `Connect`. A client waiting for its token opens the socket first.
    pub handshake: Duration,
    /// 1.x clients reconnect after 60 seconds without a message.
    pub ping: Duration,
    /// Silence, including missing pongs, before a socket is closed.
    pub idle: Duration,
    /// Time for one message to reach a slow reader.
    pub send: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connections: 1024,
            message: 1024 * 1024,
            queries: 32,
            handshake: Duration::from_secs(30),
            ping: Duration::from_secs(15),
            idle: Duration::from_secs(60),
            send: Duration::from_secs(10),
        }
    }
}

#[derive(Clone)]
struct Adapter {
    config: watch::Receiver<Arc<PublicConfig>>,
    slots: Arc<Semaphore>,
    limits: Limits,
}

/// Merge this into the server's router. Every origin that 1.x ever advertised
/// for the site, Convex or auth must reach it.
pub fn router(source: &impl ConfigSource, limits: Limits) -> Router {
    Router::new()
        .route("/.well-known/aulora.json", get(discovery))
        .route("/api/{version}/sync", any(upgrade))
        .route("/api/query", post(query))
        .route("/api/mutation", post(refuse))
        .route("/api/action", post(refuse))
        .route("/api/function", post(refuse))
        .route("/api/auth/get-session", any(unauthorized))
        .route("/api/auth/convex/token", any(unauthorized))
        // Desktop clients call from their own origin and send credentials. Without
        // these headers the browser hides the 401 and the client keeps retrying.
        // Every answer is public, so any origin may read it.
        .route_layer(CorsLayer::very_permissive())
        .route_layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
        .route_layer(DefaultBodyLimit::max(limits.message.min(MAX_REQUEST)))
        .with_state(Adapter {
            config: source.subscribe(),
            slots: Arc::new(Semaphore::new(limits.connections)),
            limits,
        })
}

async fn discovery(State(adapter): State<Adapter>) -> Json<Value> {
    Json(adapter.config.borrow().discovery().clone())
}

async fn upgrade(State(adapter): State<Adapter>, ws: WebSocketUpgrade) -> Response {
    let Ok(slot) = adapter.slots.try_acquire_owned() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    ws.max_message_size(adapter.limits.message)
        .max_frame_size(adapter.limits.message)
        .on_upgrade(move |socket| async move {
            sync::serve(socket, adapter.config, adapter.limits).await;
            drop(slot);
        })
}

/// One function call, as sent over HTTP or in a query set.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Call {
    #[serde(alias = "udfPath")]
    path: String,
    #[serde(default)]
    args: Value,
    component_path: Option<String>,
}

impl Call {
    /// The one function that 1.x clients may still call. It takes no arguments.
    fn is_public_config(&self) -> bool {
        let empty = |value: &Value| value.as_object().is_some_and(|object| object.is_empty());
        let no_args = match &self.args {
            Value::Null => true,
            Value::Array(args) => args.iter().all(empty),
            args => empty(args),
        };
        let path = self.path.as_str();
        no_args
            && self.component_path.as_deref().unwrap_or("").is_empty()
            && matches!(path, "server:publicConfig" | "server.js:publicConfig")
    }
}

async fn query(State(adapter): State<Adapter>, Json(call): Json<Call>) -> Response {
    if !call.is_public_config() {
        return refuse().await;
    }
    let value = adapter.config.borrow().query().clone();
    Json(json!({"status": "success", "value": value, "logLines": []})).into_response()
}

async fn refuse() -> Response {
    let status = StatusCode::from_u16(FUNCTION_FAILED).expect("a valid status");
    let body = json!({
        "status": "error", "errorMessage": REFUSED, "errorData": REFUSED, "logLines": [],
    });
    (status, Json(body)).into_response()
}

async fn unauthorized() -> Response {
    let body = json!({"code": "UNAUTHORIZED", "message": REFUSED});
    (StatusCode::UNAUTHORIZED, Json(body)).into_response()
}
