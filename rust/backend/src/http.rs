use crate::{
    Address, Caller, Error, Result, State, command,
    seats::{Broken, Seat, Sent, Who, collect},
    socket, view,
};
use aulora_api::{
    COMMAND, CONFIG, Call, Code, Config, DISCOVERY, Discovery, MAX_CLIENT_FRAME, MAX_LARGE_FRAME,
    QUERY, SYNC,
};
use axum::{
    Json, RequestExt as _, Router, body,
    extract::{
        DefaultBodyLimit, FromRequest, FromRequestParts, Path, Request, State as Shared,
        ws::WebSocketUpgrade,
    },
    http::{HeaderMap, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::de::DeserializeOwned;
use serde_json::Value;
use sqlx::Connection;
use tokio::{
    sync::Mutex,
    time::{Duration, timeout},
};

/// Health checks give up after four seconds or five, and this waits twice at most.
const PATIENCE: Duration = Duration::from_millis(1_500);

/// The browser's session. `__Host-` ties it to this origin over HTTPS.
pub const COOKIE: &str = "__Host-aulora";
const MAX_TOKEN: usize = 256;

/// How many requests that aren't small are taken in at once, and how many of them one person
/// has, or one address while nobody has said who they are. Those have as many places of their
/// own, so a stranger never keeps out people who have signed in. The largest has 8 MB.
pub(crate) const BODIES: usize = 16;
pub(crate) const BODIES_EACH: usize = 4;

pub(crate) fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(name)?.strip_prefix('='))
}

/// The token of a request. Native clients send it as a bearer. A browser sends
/// its cookie by itself, even for another site's page, so then the page's
/// origin must be ours.
fn token<'a>(headers: &'a HeaderMap, origin: &str) -> Option<&'a str> {
    let token = match headers.get(header::AUTHORIZATION) {
        Some(value) => value.to_str().ok()?.strip_prefix("Bearer ")?,
        None => {
            if headers.get(header::ORIGIN)?.to_str().ok()? != origin {
                return None;
            }
            cookie(headers, COOKIE)?
        }
    };
    (1..=MAX_TOKEN).contains(&token.len()).then_some(token)
}

/// Who sends a request, once [`Caller`] has proven it. Whatever comes after that can't ask again.
#[derive(Clone)]
struct Proven(String);

/// The JSON of a request. Every route takes it like this and not as `Json`, whose
/// refusal quotes what was sent, and which waits for a sender forever.
pub(crate) struct Body<T>(pub T);

impl<T: DeserializeOwned> FromRequest<State> for Body<T> {
    type Rejection = Error;

    async fn from_request(request: Request, state: &State) -> Result<Self> {
        let kept = Kept::from_request(request, state).await?;
        Ok(Self(kept.value))
    }
}

/// The same for a route that takes large ones, and can wait with one in hand. Hold the place
/// until it is done.
pub(crate) struct Kept<T> {
    pub value: T,
    pub place: Option<Seat>,
}

impl<T: DeserializeOwned> FromRequest<State> for Kept<T> {
    type Rejection = Error;

    async fn from_request(request: Request, state: &State) -> Result<Self> {
        // With the limit of the route.
        let (mut parts, body) = request.with_limited_body().into_parts();
        let Ok(address) = Address::from_request_parts(&mut parts, state).await;
        let who = match parts.extensions.get::<Proven>() {
            Some(Proven(name)) => Who::One(name),
            None => Who::From(&address),
        };
        let sent = collect(body, usize::MAX, state.bodies(), who).await?;
        let value = parse(&parts.headers, &sent.bytes)?;
        let place = sent.place;
        Ok(Self { value, place })
    }
}

fn parse<T: DeserializeOwned>(headers: &HeaderMap, bytes: &[u8]) -> Result<T> {
    let kind = headers.get(header::CONTENT_TYPE);
    let kind = kind.and_then(|kind| kind.to_str().ok()).unwrap_or_default();
    let kind = kind.split(';').next().unwrap_or_default().trim();
    let kind = kind.to_ascii_lowercase();
    let of = kind.strip_prefix("application/").unwrap_or_default();
    if of != "json" && !of.ends_with("+json") {
        return Err(Error::malformed());
    }
    // Serde's message can quote the input.
    serde_json::from_slice(bytes).map_err(|_| Error::malformed())
}

/// Takes in what another server sends, whose sender only its content proves.
pub(crate) async fn taken(
    state: &State,
    address: &Address,
    body: body::Body,
    most: usize,
) -> Result<Sent> {
    let sent = collect(body, most, state.bodies(), Who::From(address)).await;
    Ok(sent?)
}

impl FromRequestParts<State> for Caller {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, state: &State) -> Result<Self> {
        let token = token(&parts.headers, &state.settings().origin).ok_or_else(Error::sign_in)?;
        let mut db = state.pool().acquire().await?;
        let caller = Caller::authenticate(&mut db, token, state.now()).await;
        let caller = caller.map_err(|why| {
            // A browser sends the cookie of whoever used it before, also for the next person. So
            // that of an ended session is treated like one that was never any good.
            let is_browser = !parts.headers.contains_key(header::AUTHORIZATION);
            let is_over = is_browser && why.code() == Code::SignInRequired;
            if is_over { Error::sign_in() } else { why }
        })?;
        parts.extensions.insert(Proven(caller.places()));
        Ok(caller)
    }
}

/// Reads the body, and parses it only if it isn't too large for its command.
async fn run_command(Shared(state): Shared<State>, caller: Caller, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let name = caller.places();
    let sent = collect(body, MAX_LARGE_FRAME, state.bodies(), Who::One(&name)).await;
    // It keeps its place until the command is done.
    let sent = match sent {
        Ok(sent) if command::fits(&state, &sent.bytes) => sent,
        Err(Broken::Busy) => return Error::busy().into_response(),
        _ => {
            let failure = Json(Error::too_large().into_failure());
            return (StatusCode::PAYLOAD_TOO_LARGE, failure).into_response();
        }
    };
    match parse::<Call>(&parts.headers, &sent.bytes) {
        Ok(call) => command::execute(&state, &caller, &call)
            .await
            .map(Json)
            .into_response(),
        Err(refused) => refused.into_response(),
    }
}

async fn run_query(
    Shared(state): Shared<State>,
    caller: Caller,
    Path(name): Path<String>,
    Body(args): Body<Value>,
) -> Result<Json<Value>> {
    view::query(&state, &caller, &name, args).await.map(Json)
}

async fn sync(Shared(state): Shared<State>, caller: Caller, ws: WebSocketUpgrade) -> Response {
    match state.usage().socket(&caller.user) {
        Ok(place) => socket::upgrade(ws, state, caller, place),
        Err(refused) => refused.into_response(),
    }
}

async fn config(Shared(state): Shared<State>) -> Json<Config> {
    let settings = state.settings();
    let mut capabilities = state.registry().capabilities.clone();
    if !state.call_address().is_right() {
        capabilities.retain(|name| name != "calls");
    }
    Json(Config {
        api_version: aulora_api::API_VERSION,
        version: settings.version.clone(),
        min_client_version: settings.min_client_version.clone(),
        recommended_client_version: settings.recommended_client_version.clone(),
        capabilities,
    })
}

/// Ready means that the database answers. Migrations ran before this existed.
/// Busy is well: a server whose connections are all in use gets through that, and one that is
/// restarted in the middle doesn't. So it is ready as long as the database answers at all.
async fn ready(Shared(state): Shared<State>) -> (StatusCode, &'static str) {
    if crate::unwell() {
        return (StatusCode::SERVICE_UNAVAILABLE, "unwell");
    }
    let asked = sqlx::query("SELECT 1").execute(state.pool());
    match timeout(PATIENCE, asked).await {
        Ok(Ok(_)) => return (StatusCode::OK, "ready"),
        Ok(Err(sqlx::Error::PoolTimedOut)) | Err(_) => {}
        Ok(Err(_)) => return (StatusCode::SERVICE_UNAVAILABLE, "no database"),
    }
    // A connection beside the pool, and never more than one.
    static BESIDE: Mutex<()> = Mutex::const_new(());
    let Ok(_alone) = BESIDE.try_lock() else {
        return (StatusCode::OK, "busy");
    };
    let options = state.pool().connect_options();
    let answers = async {
        let mut db = sqlx::PgConnection::connect_with(&options).await?;
        sqlx::query("SELECT 1").execute(&mut db).await?;
        db.close().await
    };
    match timeout(PATIENCE, answers).await {
        Ok(Ok(())) => (StatusCode::OK, "busy"),
        _ => (StatusCode::SERVICE_UNAVAILABLE, "no database"),
    }
}

/// The same for a version on trial, which is well and lets nobody in yet.
pub(crate) async fn ready_on_trial(state: Shared<State>) -> (StatusCode, &'static str) {
    match ready(state).await {
        (StatusCode::OK, words) => (StatusCode::ACCEPTED, words),
        other => other,
    }
}

pub(crate) fn router() -> Router<State> {
    Router::new()
        .route(&format!("{QUERY}/{{name}}"), post(run_query))
        .layer(DefaultBodyLimit::max(MAX_CLIENT_FRAME))
        // Below the layer, because it has a limit of its own.
        .route(COMMAND, post(run_command))
        .route(DISCOVERY, get(async || Json(Discovery::default())))
        .route(CONFIG, get(config))
        .route(SYNC, get(sync))
        .route("/health/live", get(async || "ok"))
        .route("/health/ready", get(ready))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let parse = |(k, v): &(&str, &str)| -> (header::HeaderName, header::HeaderValue) {
            (k.parse().unwrap(), v.parse().unwrap())
        };
        pairs.iter().map(parse).collect()
    }

    #[test]
    fn a_cookie_counts_only_from_our_own_pages() {
        const ORIGIN: &str = "https://team.example";
        let with = |pairs: &[_]| token(&headers(pairs), ORIGIN).map(str::to_owned);
        let ours = ("origin", ORIGIN);
        assert_eq!(
            with(&[("authorization", "Bearer abc")]).as_deref(),
            Some("abc")
        );
        assert_eq!(
            with(&[ours, ("cookie", "a=b; __Host-aulora=abc")]).as_deref(),
            Some("abc")
        );
        assert_eq!(with(&[("cookie", "__Host-aulora=abc")]), None);
        assert_eq!(
            with(&[
                ("origin", "https://evil.example"),
                ("cookie", "__Host-aulora=abc")
            ]),
            None
        );
        assert_eq!(with(&[ours, ("cookie", "x__Host-aulora=abc")]), None);
        assert_eq!(with(&[ours, ("cookie", "__Host-aulora=")]), None);
        assert_eq!(with(&[("authorization", "Basic abc")]), None);
    }
}
