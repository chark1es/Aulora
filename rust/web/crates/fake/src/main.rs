//! A stand-in for the server, for browser tests only. It speaks `aulora-api`
//! and serves the built client with its real headers. Its one stream, command
//! and query are called `demo`: they are not product types.
//!
//! `POST /test/<name>` changes what it does. Nothing here is a security model.
mod scripted;
mod tls;
mod transcriber;

use aulora_api::{
    CONFIG, Call, Client, Code, Config, DISCOVERY, Discovery, Failure, Id, QUERY, Query, SYNC,
    Server,
    identity::{GetMe, Me},
};
use axum::{
    Json, Router,
    extract::{
        Path as UrlPath, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::broadcast;

const ROOM: &str = "demo:room";
const COOKIE: &str = "__Host-aulora";
const TAIL: usize = 100;

#[derive(Clone, Copy, PartialEq, Deserialize, Debug)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Modern,
    /// Answers only the 1.x discovery document.
    Old,
    Broken,
}

#[derive(Clone)]
enum Wake {
    Posted,
    Drop,
    SignedOut,
    /// Ends the stream for this reason.
    Close(Code),
    /// Something in a stream that a test plays: see [`scripted`].
    Played(Server),
}

struct World {
    kind: Kind,
    minimum: String,
    sessions: BTreeSet<String>,
    messages: Vec<Value>,
    /// The answer of every committed command, by ID.
    receipts: BTreeMap<Id, (String, Value, Value)>,
    lose_next_answer: bool,
    log: Vec<Value>,
    next_session: u64,
    /// Makes the service worker differ, as a new release would.
    release: u32,
    /// Only the files of the client are there, as with a proxy whose server is away.
    outage: bool,
    script: scripted::Script,
    transcriber: transcriber::Heard,
}

impl World {
    fn new() -> Self {
        Self {
            kind: Kind::Modern,
            minimum: "2.0.0".into(),
            sessions: BTreeSet::new(),
            messages: (1..=10_000).map(message).collect(),
            receipts: BTreeMap::new(),
            lose_next_answer: false,
            log: vec![],
            next_session: 1,
            release: 0,
            outage: false,
            script: scripted::Script::default(),
            transcriber: transcriber::Heard::default(),
        }
    }
    fn head(&self) -> i64 {
        self.messages.len() as i64
    }
    fn post(&mut self, author: &str, body: &Value) -> i64 {
        let seq = self.head() + 1;
        self.messages
            .push(json!({"seq": seq, "author": author, "body": body}));
        seq
    }
}

fn message(seq: i64) -> Value {
    const BODIES: [&str; 4] = [
        "Looks good!",
        "I updated the route labels and moved the legend below the map.",
        "Packing list:\n1. Paper map\n2. Spare batteries\n3. Water filter",
        "The elevation profile is easier to follow now. The little switchbacks above the lake are still hard to read on a phone, especially in bright sunlight.",
    ];
    json!({"seq": seq, "author": "Mira Solen", "body": BODIES[(seq * 7 % 11 % 4) as usize]})
}

struct Shared {
    world: Mutex<World>,
    wakes: broadcast::Sender<Wake>,
    dist: PathBuf,
    /// Path to headers, as `aulora-web-bundle` wrote it.
    headers: BTreeMap<String, BTreeMap<String, String>>,
}

impl Shared {
    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().expect("no handler panics")
    }
}

type App = State<Arc<Shared>>;

fn session(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(COOKIE)?.strip_prefix('='))
        .map(str::to_owned)
}

/// Like the server: a cookie counts only for a page of this origin.
fn signed_in(shared: &Shared, headers: &HeaderMap) -> bool {
    let text = |name| {
        headers
            .get(name)
            .and_then(|v: &HeaderValue| v.to_str().ok())
    };
    let (Some(origin), Some(host)) = (text(header::ORIGIN), text(header::HOST)) else {
        return false;
    };
    let ours = origin.split_once("://").is_some_and(|(_, h)| h == host);
    ours && session(headers).is_some_and(|s| shared.world().sessions.contains(&s))
}

fn refuse(status: StatusCode, code: Code, message: &str) -> Response {
    let failure = Failure {
        code,
        message: message.into(),
        retry_after_ms: None,
    };
    (status, Json(failure)).into_response()
}

fn sign_in_first() -> Response {
    refuse(
        StatusCode::UNAUTHORIZED,
        Code::SignInRequired,
        "Sign in again to continue.",
    )
}

fn away() -> Response {
    StatusCode::BAD_GATEWAY.into_response()
}

async fn discovery(State(shared): App) -> Response {
    if shared.world().outage {
        return away();
    }
    match shared.world().kind {
        Kind::Modern => Json(Discovery::default()).into_response(),
        Kind::Old => StatusCode::NOT_FOUND.into_response(),
        Kind::Broken => "<!doctype html>".into_response(),
    }
}

async fn legacy(State(shared): App) -> Response {
    if shared.world().outage {
        return away();
    }
    let version = match shared.world().kind {
        Kind::Old => "1.9.1",
        Kind::Modern => "2.0.0",
        Kind::Broken => return StatusCode::NOT_FOUND.into_response(),
    };
    Json(json!({
        "apiVersion": 1, "version": version, "name": "Ridgeline", "iconSeed": "ridgeline",
        "siteUrl": "https://localhost", "convexUrl": "https://localhost/convex",
        "auth": {"local": {"enabled": true, "signup": false}},
    }))
    .into_response()
}

async fn config(State(shared): App) -> Response {
    // Locked once. Twice in one expression, and the second waits for the first.
    let world = shared.world();
    if world.outage {
        return away();
    }
    Json(Config {
        api_version: aulora_api::API_VERSION,
        version: "2.0.0".into(),
        min_client_version: world.minimum.clone(),
        recommended_client_version: None,
        capabilities: world.script.capabilities(),
    })
    .into_response()
}

async fn query(
    State(shared): App,
    UrlPath(name): UrlPath<String>,
    headers: HeaderMap,
    Json(args): Json<Value>,
) -> Response {
    if shared.world().outage {
        return away();
    }
    let cookie = session(&headers).is_some();
    shared
        .world()
        .log
        .push(json!({"query": name, "cookie": cookie}));
    if !signed_in(&shared, &headers) {
        return sign_in_first();
    }
    if name == GetMe::NAME {
        return Json(Me {
            user: Id::new("eli").expect("a valid ID"),
            email: "eli@example.test".into(),
            email_verified: true,
            name: "Eli Rowan".into(),
            has_password: true,
            providers: vec![],
            factor: false,
            backup_codes_left: 0,
        })
        .into_response();
    }
    if let Some(answer) = shared.world().script.answer(&name) {
        return match answer {
            Ok(output) => Json(output).into_response(),
            Err(failure) => (StatusCode::BAD_REQUEST, Json(failure)).into_response(),
        };
    }
    if name != "demo.page" {
        return refuse(StatusCode::NOT_FOUND, Code::NotFound, "Unknown query.");
    }
    let before = args["before"].as_u64().unwrap_or(u64::MAX) as usize;
    let world = shared.world();
    let end = before.saturating_sub(1).min(world.messages.len());
    let start = end.saturating_sub(TAIL);
    Json(json!({"messages": world.messages[start..end]})).into_response()
}

/// The routes of guests, with what a test has said about `guest.<name>`. Like the
/// server, `watch` waits until its answer is another one.
async fn guest(
    State(shared): App,
    UrlPath(name): UrlPath<String>,
    headers: HeaderMap,
    Json(args): Json<Value>,
) -> Response {
    if shared.world().outage {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let cookie = session(&headers).is_some();
    shared
        .world()
        .log
        .push(json!({"guest": name, "cookie": cookie, "bearer": bearer, "args": args}));
    for _ in 0..250 {
        let answer = shared.world().script.answer(&format!("guest.{name}"));
        match answer {
            Some(Ok(output)) if name == "watch" && output["version"] == args["known"] => {}
            Some(Ok(output)) => return Json(output).into_response(),
            Some(Err(failure)) => {
                return (StatusCode::BAD_REQUEST, Json(failure)).into_response();
            }
            None => return refuse(StatusCode::NOT_FOUND, Code::NotFound, "Nothing here."),
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    StatusCode::GATEWAY_TIMEOUT.into_response()
}

async fn sync(State(shared): App, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if shared.world().outage {
        return away();
    }
    if !signed_in(&shared, &headers) {
        return sign_in_first();
    }
    ws.on_upgrade(move |socket| async move {
        // An error only means that the page is gone.
        let _ = serve(socket, &shared).await;
    })
}

/// Routes that take a secret, and so are no commands. A test answers them by the name
/// `transcription.<name>`.
async fn transcription(
    State(shared): App,
    UrlPath(name): UrlPath<String>,
    headers: HeaderMap,
    Json(args): Json<Value>,
) -> Response {
    if !signed_in(&shared, &headers) {
        return sign_in_first();
    }
    let mut world = shared.world();
    let name = format!("transcription.{name}");
    world.log.push(json!({"route": name, "args": args}));
    match world.script.answer(&name) {
        Some(Ok(output)) => Json(output).into_response(),
        Some(Err(failure)) => (StatusCode::BAD_REQUEST, Json(failure)).into_response(),
        None => refuse(StatusCode::NOT_FOUND, Code::NotFound, "Nothing here."),
    }
}

async fn transcribe(State(shared): App, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| transcriber::serve(socket, shared))
}

async fn send(socket: &mut WebSocket, frame: &Server) -> Result<(), axum::Error> {
    let text = serde_json::to_string(frame).expect("a frame is valid JSON");
    socket.send(Message::Text(text.into())).await
}

fn event(message: &Value) -> Server {
    Server::Event {
        stream: ROOM.into(),
        seq: message["seq"].as_i64().unwrap_or(0),
        kind: "posted".into(),
        data: Some(message.clone()),
    }
}

/// Frames that bring a subscriber from `cursor` up to date.
fn catch_up(world: &World, cursor: Option<i64>) -> Vec<Server> {
    let head = world.head();
    match cursor {
        Some(at) if (0..=head).contains(&at) => {
            world.messages[at as usize..].iter().map(event).collect()
        }
        _ => {
            let start = world.messages.len().saturating_sub(TAIL);
            vec![Server::Snapshot {
                stream: ROOM.into(),
                head,
                data: json!({"messages": world.messages[start..]}),
            }]
        }
    }
}

async fn serve(mut socket: WebSocket, shared: &Shared) -> Result<(), axum::Error> {
    let mut wakes = shared.wakes.subscribe();
    let epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |d| d.as_millis() as i64);
    let id = |text: &str| Id::new(text).expect("a valid ID");
    let welcome = Server::Welcome {
        epoch,
        user: id("eli"),
        session: id("session"),
    };
    send(&mut socket, &welcome).await?;
    let mut cursor = None::<i64>;
    let mut played = BTreeSet::<String>::new();
    loop {
        tokio::select! {
            wake = wakes.recv() => match wake {
                Ok(Wake::Posted) => {
                    let Some(at) = cursor else { continue };
                    let frames = catch_up(&shared.world(), Some(at));
                    for frame in &frames {
                        send(&mut socket, frame).await?;
                    }
                    cursor = Some(at + frames.len() as i64);
                }
                Ok(Wake::Close(code)) => {
                    cursor = None;
                    let error = Failure {
                        code,
                        message: "The server couldn't finish that. Try again.".into(),
                        retry_after_ms: None,
                    };
                    let stream = ROOM.into();
                    send(&mut socket, &Server::Closed { stream, error }).await?;
                }
                Ok(Wake::Played(frame)) => {
                    if scripted::stream(&frame).is_some_and(|name| played.contains(name)) {
                        send(&mut socket, &frame).await?;
                    }
                }
                Ok(Wake::SignedOut) => return send(&mut socket, &Server::SignInRequired { reason: None }).await,
                _ => return Ok(()),
            },
            input = socket.recv() => {
                let Some(Ok(input)) = input else { return Ok(()) };
                let Message::Text(text) = input else { continue };
                let Ok(frame) = serde_json::from_str::<Client>(&text) else {
                    send(&mut socket, &Server::Invalid).await?;
                    continue;
                };
                shared.world().log.push(json!({"frame": &frame}));
                match frame {
                    Client::Subscribe { stream, cursor: from } if stream == ROOM => {
                        let (frames, head) = {
                            let world = shared.world();
                            (catch_up(&world, from), world.head())
                        };
                        for frame in &frames {
                            send(&mut socket, frame).await?;
                        }
                        cursor = Some(head);
                        let ready = Server::Ready { stream, cursor: head };
                        send(&mut socket, &ready).await?;
                    }
                    Client::Subscribe { stream, cursor: from }
                        if shared.world().script.has(&stream) =>
                    {
                        let frames = shared.world().script.open(&stream, from);
                        played.insert(stream);
                        for frame in &frames {
                            send(&mut socket, frame).await?;
                        }
                    }
                    Client::Subscribe { stream, .. } => {
                        let error = Failure {
                            code: Code::NotFound,
                            message: "That doesn't exist, or you can't see it.".into(),
                            retry_after_ms: None,
                        };
                        send(&mut socket, &Server::Closed { stream, error }).await?;
                    }
                    Client::Unsubscribe { stream } => {
                        if !played.remove(&stream) {
                            cursor = None;
                        }
                    }
                    Client::Ping => send(&mut socket, &Server::Pong).await?,
                    Client::Signal { .. } | Client::Activity { .. } => {}
                    Client::Check(call) => {
                        send(&mut socket, &Server::Absent { op: call.op }).await?;
                    }
                    Client::Command(call) => {
                        let (reply, lose) = {
                            let mut world = shared.world();
                            let lose = std::mem::take(&mut world.lose_next_answer);
                            (run(&mut world, call), lose)
                        };
                        let _ = shared.wakes.send(Wake::Posted);
                        if lose {
                            return Ok(());
                        }
                        send(&mut socket, &reply).await?;
                    }
                }
            }
        }
    }
}

/// Commits at most once for each ID, like the server.
fn run(world: &mut World, call: Call) -> Server {
    let Call { op, name, args, .. } = call;
    let fail = |op, code, message: &str| Server::Failed {
        op,
        error: Failure {
            code,
            message: message.into(),
            retry_after_ms: None,
        },
    };
    if let Some((earlier, content, output)) = world.receipts.get(&op) {
        return if (earlier, content) == (&name, &args) {
            let output = output.clone();
            Server::Done { op, output }
        } else {
            fail(op, Code::Conflict, "That ID was used for something else.")
        };
    }
    if let Some(answer) = world.script.answer(&name) {
        return match answer {
            Ok(output) => {
                let receipt = (name, args, output.clone());
                world.receipts.insert(op.clone(), receipt);
                Server::Done { op, output }
            }
            Err(error) => Server::Failed { op, error },
        };
    }
    if name != "demo.send" || !args["body"].is_string() {
        return fail(op, Code::Invalid, "Unknown command.");
    }
    let output = json!(world.post("Eli Rowan", &args["body"]));
    world
        .receipts
        .insert(op.clone(), (name, args, output.clone()));
    Server::Done { op, output }
}

async fn control(
    State(shared): App,
    UrlPath(name): UrlPath<String>,
    headers: HeaderMap,
    body: String,
) -> Response {
    let args: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    let mut world = shared.world();
    match name.as_str() {
        "reset" => *world = World::new(),
        "server" => {
            if let Ok(kind) = serde_json::from_value(args["kind"].clone()) {
                world.kind = kind;
            }
            if let Some(minimum) = args["minimum"].as_str() {
                world.minimum = minimum.into();
            }
        }
        "sign-in" => {
            let token = format!("fixture-{}", world.next_session);
            world.next_session += 1;
            world.sessions.insert(token.clone());
            let cookie = format!("{COOKIE}={token}; Path=/; Secure; HttpOnly; SameSite=Lax");
            return ([(header::SET_COOKIE, cookie)], "ok").into_response();
        }
        "sign-out" => {
            world.sessions.clear();
            let _ = shared.wakes.send(Wake::SignedOut);
        }
        "post" => {
            world.post("Theo Park", &args["body"]);
            let _ = shared.wakes.send(Wake::Posted);
        }
        "drop" => {
            let _ = shared.wakes.send(Wake::Drop);
        }
        "close" => {
            let Ok(code) = serde_json::from_value(args["code"].clone()) else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            let _ = shared.wakes.send(Wake::Close(code));
        }
        "lose-next-answer" => world.lose_next_answer = true,
        "release" => world.release += 1,
        "play" => {
            if let Some(frame) = world.script.play(&args) {
                let _ = shared.wakes.send(Wake::Played(frame));
            }
        }
        "answer" => {
            if !world.script.expect(&args) {
                return StatusCode::BAD_REQUEST.into_response();
            }
        }
        "outage" => {
            world.outage = args["on"] == json!(true);
            let _ = shared.wakes.send(Wake::Drop);
        }
        "log" => {
            let messages = world.messages.len();
            let log = std::mem::take(&mut world.log);
            return Json(json!({"log": log, "messages": messages})).into_response();
        }
        "transcriber" => {
            world.transcriber.set(&args);
            return Json(json!(world.transcriber)).into_response();
        }
        // Whether a request arrived with a member's session.
        "cookie" => return Json(json!(session(&headers).is_some())).into_response(),
        _ => return StatusCode::NOT_FOUND.into_response(),
    }
    "ok".into_response()
}

/// A script of the page's own origin that tries to run text as code. A test
/// tool's script doesn't count, because some browsers exempt it.
async fn evaluate() -> Response {
    const SCRIPT: &str = "window.evaluated = [];
const attempt = (name, run) => {
  try { run(); window.evaluated.push(name); } catch {}
};
attempt('Function', () => new Function('return 1')());
attempt('eval', () => (0, eval)('1'));
setTimeout(\"window.evaluated.push('timer')\", 0);
setTimeout(() => { window.tried = true; }, 100);
";
    let headers = [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")];
    (headers, SCRIPT).into_response()
}

fn mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ttf") => "font/ttf",
        Some("txt") => "text/plain; charset=utf-8",
        Some("webmanifest") => "application/manifest+json",
        _ => "application/octet-stream",
    }
}

/// The routing that the installer has to copy: files as they are, guests to
/// their own page, and every other address to the client.
async fn page(State(shared): App, uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let plain = Path::new(path)
        .components()
        .all(|c| matches!(c, Component::Normal(_)));
    let mut file = shared.dist.join(path);
    if !plain || path.is_empty() || !file.is_file() {
        if path
            .rsplit('/')
            .next()
            .is_some_and(|name| name.contains('.'))
        {
            return StatusCode::NOT_FOUND.into_response();
        }
        file = shared.dist.join(if path == "call/guest" {
            "guest.html"
        } else {
            "index.html"
        });
    }
    let Ok(mut body) = tokio::fs::read(&file).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if path == "sw.js" {
        body.extend(format!("// Release {}\n", shared.world().release).into_bytes());
    }
    let mut response = body.into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime(&file)));
    let name = file.strip_prefix(&shared.dist).unwrap_or(&file);
    let name = name.to_string_lossy();
    let group = if name.starts_with("assets/") {
        "assets/"
    } else {
        &*name
    };
    for (key, value) in shared.headers.get(group).into_iter().flatten() {
        if let (Ok(key), Ok(value)) = (key.parse::<HeaderName>(), HeaderValue::from_str(value)) {
            headers.insert(key, value);
        }
    }
    response
}

#[tokio::main]
async fn main() {
    // Local test arguments: the built client, a certificate and its key.
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [dist, certificate, key] = &args[..] else {
        panic!("usage: aulora-web-fake <dist> <certificate.pem> <key.pem>");
    };
    let headers = std::fs::read(dist.join("headers.json")).expect("a built client");
    let shared = Arc::new(Shared {
        world: Mutex::new(World::new()),
        wakes: broadcast::channel(256).0,
        dist: dist.clone(),
        headers: serde_json::from_slice(&headers).expect("headers.json"),
    });
    let app = Router::new()
        .route(DISCOVERY, get(discovery))
        .route("/.well-known/aulora.json", get(legacy))
        .route(CONFIG, get(config))
        .route(&format!("{QUERY}/{{name}}"), post(query))
        .route(SYNC, get(sync))
        .route("/v2/guest/{name}", post(guest))
        .route("/v2/transcription/{name}", post(transcription))
        .route(aulora_api::transcripts::SOCKET, get(transcribe))
        .route("/test/evaluate.js", get(evaluate))
        .route("/test/{name}", post(control))
        .fallback(get(page))
        .with_state(shared);
    // Service workers need an origin whose certificate no browser doubts, and
    // that is only plain localhost. Everything else runs over HTTPS.
    let plain = tokio::net::TcpListener::bind(("127.0.0.1", 38300))
        .await
        .expect("port 38300");
    let secure = tls::listen(("127.0.0.1", 38443), certificate, key).await;
    let limit = Duration::from_secs(60 * 60);
    let serve = async {
        tokio::join!(async { axum::serve(plain, app.clone()).await }, async {
            axum::serve(secure, app.clone()).await
        },)
    };
    let _ = tokio::time::timeout(limit, serve).await;
}
