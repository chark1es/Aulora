mod support;

use aulora_legacy::{Door, Invalid, Limits, PublicConfig, REFUSED, router};
use axum::http::request::Parts;
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::Arc, time::Duration};
use support::{config, settings};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{Semaphore, watch},
    time::{sleep, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Error, Message},
};

const WAIT: Duration = Duration::from_secs(10);

struct Server {
    address: String,
    config: watch::Sender<Arc<PublicConfig>>,
}

impl Server {
    async fn start(name: &str, limits: Limits) -> Self {
        Self::behind(Arc::new(Semaphore::new(16)), name, limits).await
    }

    async fn behind(door: impl Door, name: &str, limits: Limits) -> Self {
        let (sender, receiver) = watch::channel(config(name));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let app = router(&receiver, door, limits);
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            address,
            config: sender,
        }
    }

    async fn socket(&self) -> Socket {
        Socket(self.try_socket().await.unwrap())
    }

    async fn try_socket(&self) -> Result<WebSocketStream<MaybeTlsStream<TcpStream>>, Error> {
        connect_async(format!("ws://{}/api/1.48.0/sync", self.address))
            .await
            .map(|(socket, _)| socket)
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    async fn post(&self, path: &str, body: &Value) -> (u16, Value) {
        let response = reqwest::Client::new()
            .post(self.url(path))
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let body = response.text().await.unwrap();
        (status, serde_json::from_str(&body).unwrap_or(Value::Null))
    }
}

struct Socket(WebSocketStream<MaybeTlsStream<TcpStream>>);

impl Socket {
    async fn send(&mut self, message: Value) {
        self.0
            .send(Message::text(message.to_string()))
            .await
            .unwrap();
    }

    /// The next protocol message, or the reason why the server closed the socket.
    async fn next(&mut self) -> Result<Value, String> {
        loop {
            match timeout(WAIT, self.0.next()).await.expect("no message") {
                Some(Ok(Message::Text(text))) => {
                    return Ok(serde_json::from_str(&text).unwrap());
                }
                Some(Ok(Message::Close(frame))) => {
                    return Err(frame.map_or(String::new(), |frame| frame.reason.to_string()));
                }
                Some(Ok(_)) => {}
                Some(Err(error)) => return Err(error.to_string()),
                None => return Err("ended".into()),
            }
        }
    }

    async fn ask(&mut self, message: Value) -> Value {
        self.send(message).await;
        self.next().await.unwrap()
    }

    async fn connect(&mut self) {
        self.send(json!({
            "type": "Connect", "sessionId": "synthetic", "connectionCount": 0,
            "lastCloseReason": "InitialConnect", "clientTs": 0,
        }))
        .await;
    }
}

fn add(id: u32, path: &str) -> Value {
    json!({"type": "Add", "queryId": id, "udfPath": path, "args": [{}]})
}

fn modify(base: u32, modifications: Value) -> Value {
    json!({
        "type": "ModifyQuerySet", "baseVersion": base, "newVersion": base + 1,
        "modifications": modifications,
    })
}

fn timestamp(version: &Value) -> u64 {
    let bytes = STANDARD.decode(version["ts"].as_str().unwrap()).unwrap();
    u64::from_le_bytes(bytes.try_into().unwrap())
}

fn keys(value: &Value) -> BTreeSet<&str> {
    let object = value.as_object().unwrap();
    object.keys().map(String::as_str).collect()
}

#[tokio::test]
async fn discovery_has_only_the_keys_that_strict_parsers_accept() {
    let server = Server::start("Harbor", Limits::default()).await;
    let response = reqwest::get(server.url("/.well-known/aulora.json"))
        .await
        .unwrap();
    assert_eq!(response.headers()["cache-control"], "no-store");
    let body: Value = serde_json::from_str(&response.text().await.unwrap()).unwrap();
    assert_eq!(
        body,
        json!({
            "name": "Harbor",
            "version": "2.0.0",
            "apiVersion": 1,
            "convexUrl": "http://localhost",
            "siteUrl": "http://localhost",
            "iconSeed": "aulora:server:synthetic",
            "auth": {
                "local": {"enabled": true, "signup": false},
                "providers": [
                    {"id": "github", "type": "oauth", "displayName": "GitHub"},
                    {
                        "id": "synthetic", "type": "oidc", "displayName": "Synthetic ID",
                        "issuer": "https://id.example.test",
                        "discoveryUrl": "https://id.example.test/.well-known/openid-configuration",
                        "clientId": "synthetic-client", "scopes": ["openid", "email"],
                    },
                ],
            },
            "encryption": {
                "mode": "server", "algorithm": "AES-256-GCM", "keyVersion": "1",
                "provider": "local",
            },
        })
    );
}

#[tokio::test]
async fn settings_that_would_strand_a_client_are_refused_or_left_out() {
    let invalid = |change: fn(&mut aulora_legacy::Settings)| {
        let mut settings = settings("Harbor");
        change(&mut settings);
        PublicConfig::new(settings).unwrap_err()
    };
    assert_eq!(invalid(|s| s.version = " ".into()), Invalid("version"));
    assert_eq!(invalid(|s| s.site_url = "".into()), Invalid("site_url"));
    for origin in [
        "",
        "convex.example.test",
        "ftp://convex.example.test",
        "https://user@convex.example.test",
        "https://convex.example.test/api",
        "https://convex.example.test?key=value",
        "https://convex.example.test/#fragment",
    ] {
        let mut settings = settings("Harbor");
        settings.legacy_origin = Some(origin.into());
        let error = PublicConfig::new(settings).unwrap_err();
        assert_eq!(error, Invalid("legacy_origin"), "{origin}");
    }

    let mut settings = settings(" ");
    settings.legacy_origin = Some("https://convex.example.test:8443/".into());
    settings.icon_seed.clear();
    settings.encryption.as_mut().unwrap().provider.clear();
    settings.providers.push(aulora_legacy::Provider::OAuth {
        id: "nameless".into(),
        display_name: "".into(),
    });
    let server = Server::start("Harbor", Limits::default()).await;
    server
        .config
        .send_replace(Arc::new(PublicConfig::new(settings).unwrap()));
    let body = reqwest::get(server.url("/.well-known/aulora.json"))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["name"], "Aulora");
    assert_eq!(body["iconSeed"], "aulora:server:default");
    assert_eq!(body["convexUrl"], "https://convex.example.test:8443");
    assert_eq!(body["auth"]["providers"].as_array().unwrap().len(), 2);
    assert!(body.get("encryption").is_none());
}

#[tokio::test]
async fn http_serves_only_the_public_config() {
    let server = Server::start("Harbor", Limits::default()).await;
    for args in [json!([{}]), json!({}), json!([])] {
        let call = json!({"path": "server:publicConfig", "format": "json", "args": args});
        let (status, body) = server.post("/api/query", &call).await;
        assert_eq!((status, &body["status"]), (200, &json!("success")));
        let value = &body["value"];
        assert_eq!(value["clientVersion"]["minClientVersion"], "2.0.0");
        assert_eq!(value["version"], "2.0.0");
        assert_eq!(
            keys(&value["features"]),
            BTreeSet::from([
                "disableAutoDegrade",
                "disableNewCallTransport",
                "disablePipVideo"
            ])
        );
        assert_eq!(value["voice"]["iceServers"], json!([]));
        assert_eq!(
            keys(value),
            BTreeSet::from([
                "addons",
                "apiVersion",
                "auth",
                "capabilities",
                "clientVersion",
                "convexUrl",
                "description",
                "encryption",
                "features",
                "iconSeed",
                "inviteOnly",
                "logoUrl",
                "name",
                "pushRelay",
                "setupRequired",
                "signupEnabled",
                "siteUrl",
                "uploads",
                "version",
                "voice",
                "webPush"
            ])
        );
    }
    let public = json!({"path": "server:publicConfig", "args": [{}]});
    for (path, call) in [
        (
            "/api/query",
            json!({"path": "server:settings", "args": [{}]}),
        ),
        (
            "/api/query",
            json!({"path": "server:publicConfig", "args": [{"id": 1}]}),
        ),
        (
            "/api/query",
            json!({"path": "server:publicConfig", "args": [{}], "componentPath": "betterAuth"}),
        ),
        ("/api/mutation", public.clone()),
        ("/api/action", public.clone()),
        ("/api/function", public),
    ] {
        let (status, body) = server.post(path, &call).await;
        assert_eq!((status, &body["status"]), (560, &json!("error")), "{path}");
        assert_eq!(body["errorData"], REFUSED);
        assert!(body.get("value").is_none());
    }
}

#[tokio::test]
async fn a_client_on_another_origin_can_read_the_401() {
    let server = Server::start("Harbor", Limits::default()).await;
    let client = reqwest::Client::new();
    for path in ["/api/auth/get-session", "/api/auth/convex/token"] {
        let preflight = client
            .request(reqwest::Method::OPTIONS, server.url(path))
            .header("origin", "tauri://localhost")
            .header("access-control-request-method", "GET")
            .header("access-control-request-headers", "authorization")
            .send()
            .await
            .unwrap();
        assert!(preflight.status().is_success());
        let headers = preflight.headers();
        assert_eq!(headers["access-control-allow-headers"], "authorization");
        assert_eq!(headers["access-control-allow-origin"], "tauri://localhost");
        assert_eq!(headers["access-control-allow-credentials"], "true");

        for request in [client.get(server.url(path)), client.post(server.url(path))] {
            let response = request
                .header("origin", "tauri://localhost")
                .header("authorization", "Bearer synthetic")
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 401);
            let headers = response.headers();
            assert_eq!(headers["access-control-allow-origin"], "tauri://localhost");
            assert_eq!(headers["access-control-allow-credentials"], "true");
            assert_eq!(headers["cache-control"], "no-store");
        }
    }
}

#[tokio::test]
async fn each_refusal_leaves_the_socket_and_its_subscription_working() {
    let server = Server::start("Harbor", Limits::default()).await;
    let mut socket = server.socket().await;
    socket.connect().await;
    let first = socket
        .ask(modify(
            0,
            json!([
                add(0, "messages:list"),
                add(1, "server:publicConfig"),
                add(2, "server:get"),
            ]),
        ))
        .await;
    assert_eq!(
        first["startVersion"],
        json!({"querySet": 0, "identity": 0, "ts": "AAAAAAAAAAA="})
    );
    assert_eq!(first["endVersion"]["querySet"], 1);
    let results = first["modifications"].as_array().unwrap();
    let kinds: Vec<_> = results.iter().map(|result| &result["type"]).collect();
    assert_eq!(kinds, ["QueryFailed", "QueryUpdated", "QueryFailed"]);
    assert_eq!(results[0]["errorData"], REFUSED);

    for (kind, response) in [
        ("Mutation", "MutationResponse"),
        ("Action", "ActionResponse"),
    ] {
        // Even the readable query is refused as a write.
        let reply = socket
            .ask(json!({
                "type": kind, "requestId": 7, "udfPath": "server:publicConfig", "args": [{}],
            }))
            .await;
        assert_eq!(
            reply,
            json!({
                "type": response, "requestId": 7, "success": false, "result": REFUSED,
                "errorData": REFUSED, "logLines": [],
            })
        );
    }
    socket
        .send(json!({"type": "Event", "eventType": "ClientConnect", "event": []}))
        .await;

    server.config.send_replace(config("Harbor renamed"));
    let changed = socket.next().await.unwrap();
    assert_eq!(changed["startVersion"], first["endVersion"]);
    assert!(timestamp(&changed["endVersion"]) > timestamp(&first["endVersion"]));
    let results = changed["modifications"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["queryId"], 1);
    assert_eq!(results[0]["value"]["name"], "Harbor renamed");

    let removed = socket
        .ask(modify(1, json!([{"type": "Remove", "queryId": 1}])))
        .await;
    assert_eq!(
        removed["modifications"],
        json!([{"type": "QueryRemoved", "queryId": 1}])
    );
    // Nothing is subscribed now, so the next message answers the next request.
    server.config.send_replace(config("Unseen"));
    sleep(Duration::from_millis(100)).await;
    let empty = socket.ask(modify(2, json!([]))).await;
    assert_eq!(empty["startVersion"], removed["endVersion"]);
    assert_eq!(empty["modifications"], json!([]));
}

#[tokio::test]
async fn an_old_token_is_refused_and_anonymous_reads_continue() {
    let server = Server::start("Harbor", Limits::default()).await;
    let mut socket = server.socket().await;
    socket.connect().await;
    for kind in ["User", "Admin"] {
        let reply = socket
            .ask(json!({
                "type": "Authenticate", "tokenType": kind, "value": "synthetic", "baseVersion": 0,
            }))
            .await;
        assert_eq!(
            reply,
            json!({
                "type": "AuthError", "error": REFUSED, "baseVersion": 0,
                "authUpdateAttempted": true,
            })
        );
    }
    let read = socket
        .ask(modify(0, json!([add(0, "server:publicConfig")])))
        .await;
    assert_eq!(read["modifications"][0]["type"], "QueryUpdated");
    assert_eq!(read["endVersion"]["identity"], 0);
    let cleared = socket
        .ask(json!({"type": "Authenticate", "tokenType": "None", "baseVersion": 0}))
        .await;
    assert_eq!(cleared["startVersion"], read["endVersion"]);
    assert_eq!(cleared["endVersion"]["identity"], 1);
}

#[tokio::test]
async fn time_never_runs_behind_what_the_client_already_saw() {
    let server = Server::start("Harbor", Limits::default()).await;
    let mut socket = server.socket().await;
    let future = u64::MAX / 4;
    socket
        .send(json!({
            "type": "Connect", "sessionId": "synthetic", "connectionCount": 1,
            "lastCloseReason": null, "clientTs": 0,
            "maxObservedTimestamp": STANDARD.encode(future.to_le_bytes()),
        }))
        .await;
    let first = socket.ask(modify(0, json!([]))).await;
    assert_eq!(timestamp(&first["startVersion"]), 0);
    assert_eq!(timestamp(&first["endVersion"]), future);
    let second = socket.ask(modify(1, json!([]))).await;
    assert_eq!(timestamp(&second["endVersion"]), future + 1);
}

#[tokio::test]
async fn a_client_that_lost_track_is_told_to_reconnect() {
    let server = Server::start("Harbor", Limits::default()).await;
    let connect = json!({"type": "Connect", "sessionId": "synthetic"});
    for (messages, reason) in [
        (vec![modify(0, json!([]))], "Connect must be sent first"),
        (
            vec![connect.clone(), connect.clone()],
            "Connect must be sent first",
        ),
        (
            vec![connect.clone(), modify(3, json!([]))],
            "Query set version",
        ),
        (
            vec![
                connect.clone(),
                json!({"type": "Authenticate", "tokenType": "None", "baseVersion": 2}),
            ],
            "Identity version",
        ),
        (
            vec![connect.clone(), json!({"type": "Upload"})],
            "Unknown message",
        ),
    ] {
        let mut socket = server.socket().await;
        for message in messages {
            socket.send(message).await;
        }
        let closed = socket.next().await.unwrap_err();
        assert!(closed.starts_with(reason), "{closed}");
    }
}

/// Never has a place.
#[derive(Clone)]
struct Full;

impl Door for Full {
    type Place = ();

    async fn enter(&self, _: Parts) -> Option<()> {
        None
    }
}

#[tokio::test]
async fn whoever_gets_no_place_is_told_to_come_back() {
    let server = Server::behind(Full, "Harbor", Limits::default()).await;
    match server.try_socket().await.unwrap_err() {
        Error::Http(response) => assert_eq!(response.status(), 503),
        error => panic!("{error}"),
    }
    // It is only about sockets.
    let call = json!({"path": "server:publicConfig", "args": [{}]});
    assert_eq!(server.post("/api/query", &call).await.0, 200);
}

#[tokio::test]
async fn the_first_message_is_small_and_a_whole_query_set_still_fits() {
    let server = Server::start("Harbor", Limits::default()).await;
    let mut socket = server.socket().await;
    let padded = json!({"type": "Connect", "sessionId": "x".repeat(5 * 1024)});
    socket.send(padded).await;
    assert_eq!(socket.next().await.unwrap_err(), "Connect is too large");

    // An app that was open in a large workspace: 60 queries, and three lists of 300 people.
    let mut queries: Vec<Value> = (0..60).map(|id| add(id, "messages:list")).collect();
    let people: Vec<String> = (0..300).map(|n| format!("{n:032}")).collect();
    for id in 60..63 {
        let mut query = add(id, "members:brief");
        query["args"] = json!([{"userIds": people}]);
        queries.push(query);
    }
    queries.push(add(63, "server:publicConfig"));
    let all = modify(0, json!(queries));
    let size = all.to_string().len();
    assert!((32 * 1024..64 * 1024).contains(&size), "{size}");
    let mut socket = server.socket().await;
    socket.connect().await;
    let answer = socket.ask(all).await;
    let results = answer["modifications"].as_array().unwrap();
    assert_eq!(results.last().unwrap()["type"], "QueryUpdated");
    // The server can hang up before all of it is sent.
    let large = json!({"type": "Event", "event": "x".repeat(65 * 1024)});
    let _ = socket.0.send(Message::text(large.to_string())).await;
    socket.next().await.unwrap_err();
}

#[tokio::test]
async fn connections_queries_and_message_sizes_are_bounded() {
    let limits = Limits {
        queries: 2,
        message: 2048,
        ..Limits::default()
    };
    let server = Server::behind(Arc::new(Semaphore::new(1)), "Harbor", limits).await;
    let mut socket = server.socket().await;
    let mut second = Box::pin(server.socket());
    let soon = timeout(Duration::from_millis(200), &mut second).await;
    assert!(soon.is_err(), "it waits, and isn't refused");
    socket.connect().await;
    let public = "server:publicConfig";
    let reply = socket
        .ask(modify(
            0,
            json!([add(0, public), add(1, public), add(2, public)]),
        ))
        .await;
    let results = reply["modifications"].as_array().unwrap();
    let kinds: Vec<_> = results.iter().map(|result| &result["type"]).collect();
    assert_eq!(kinds, ["QueryUpdated", "QueryUpdated", "QueryFailed"]);

    let large = json!({"type": "Event", "event": "x".repeat(4096)});
    assert_eq!(server.post("/api/query", &large).await.0, 413);
    socket.send(large).await;
    socket.next().await.unwrap_err();
    // Its place goes to the one that waits.
    timeout(WAIT, second).await.unwrap().connect().await;
}

#[tokio::test]
async fn a_live_socket_also_leaves_its_place_after_a_while() {
    let limits = Limits {
        ping: Duration::from_millis(100),
        whole: Duration::from_millis(1000),
        ..Limits::default()
    };
    let server = Server::behind(Arc::new(Semaphore::new(1)), "Harbor", limits).await;
    let mut first = server.socket().await;
    first.connect().await;
    let mut second = Box::pin(server.socket());
    let soon = Duration::from_millis(200);
    assert!(timeout(soon, &mut second).await.is_err(), "it waits");
    // It answers every ping, because it reads.
    let reason = loop {
        match first.next().await {
            Ok(message) => assert_eq!(message, json!({"type": "Ping"})),
            Err(reason) => break reason,
        }
    };
    assert_eq!(reason, "Connect again");
    timeout(WAIT, second).await.unwrap().connect().await;
}

#[tokio::test]
async fn silent_sockets_close_and_live_ones_are_pinged() {
    let limits = Limits {
        handshake: Duration::from_millis(300),
        ping: Duration::from_millis(100),
        idle: Duration::from_millis(1000),
        ..Limits::default()
    };
    let server = Server::start("Harbor", limits).await;

    // Pongs alone do not extend the handshake.
    let mut waiting = server.socket().await;
    let reason = loop {
        match waiting.next().await {
            Ok(message) => assert_eq!(message, json!({"type": "Ping"})),
            Err(reason) => break reason,
        }
    };
    assert_eq!(reason, "Idle");

    // This client answers pings while it reads, well past the idle limit.
    let mut live = server.socket().await;
    live.connect().await;
    for _ in 0..20 {
        assert_eq!(live.next().await.unwrap(), json!({"type": "Ping"}));
    }

    // This one connects and then never answers.
    let mut silent = server.socket().await;
    silent.connect().await;
    sleep(Duration::from_millis(1500)).await;
    let mut pings = 0;
    let reason = loop {
        match silent.next().await {
            Ok(_) => pings += 1,
            Err(reason) => break reason,
        }
    };
    assert!(pings < 14, "closed after {pings} pings: {reason}");
}
