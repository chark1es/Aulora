//! A real LiveKit, as an app and an administrator reach it. The live tests of calls
//! and of meetings share this. Without media nobody gets further than the
//! signalling connection, which is where LiveKit checks tokens.
use crate::{
    livekit::{KEY, SECRET, sign},
    world::{Person, World},
};
use aulora_api::{Id, calls::Granted};
use aulora_backend::{Clock, Outbound, Settings};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Error, Message},
};

const HTTP: &str = "http://127.0.0.1:7880";
/// Where `livekit.yaml` sends webhooks.
const HOOKS: &str = "127.0.0.1:38299";

type Signal = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Connects as an app does. `None` if LiveKit refuses the token.
pub async fn connect(token: &str) -> Option<Signal> {
    let url = format!(
        "{}/rtc?access_token={token}&protocol=15&auto_subscribe=0&sdk=rust",
        HTTP.replacen("http", "ws", 1)
    );
    match connect_async(url).await {
        Ok((socket, _)) => Some(socket),
        Err(Error::Http(answer)) => {
            assert_eq!(answer.status().as_u16(), 401);
            None
        }
        Err(e) => panic!("LiveKit can't be reached: {e}"),
    }
}

/// Whether LiveKit ends the connection by itself, soon.
pub async fn is_ended(mut signal: Signal) -> bool {
    let end = async {
        while let Some(Ok(message)) = signal.next().await {
            if matches!(message, Message::Close(_)) {
                return;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), end)
        .await
        .is_ok()
}

pub async fn admin(method: &str, room: &str) -> Value {
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
    let claims = json!({
        "iss": KEY, "nbf": now, "exp": now + 60,
        "video": {"room": room, "roomAdmin": true, "roomList": true},
    });
    let reply = reqwest::Client::new()
        .post(format!("{HTTP}/twirp/livekit.RoomService/{method}"))
        .header("authorization", format!("Bearer {}", sign(SECRET, &claims)))
        .header("content-type", "application/json")
        .body(json!({"room": room}).to_string())
        .send()
        .await
        .unwrap();
    serde_json::from_slice(&reply.bytes().await.unwrap()).unwrap()
}

pub async fn token(world: &World, person: &Person, call: &Id, generation: i64) -> String {
    let granted = world.grant(person, call, generation).await.unwrap();
    let Granted::Grant { grant } = granted else {
        panic!("{granted:?}");
    };
    assert_eq!(grant.url, "ws://127.0.0.1:7880");
    grant.token
}

/// Runs the jobs until something is true, for ten seconds at most. The sweep
/// comes only every thirty.
pub async fn until(world: &World, what: &str, mut done: impl AsyncFnMut() -> bool) {
    for _ in 0..100 {
        world.jobs().await;
        if done().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{what} never happened");
}

/// The settings of a server that uses the real one, at the real time.
pub fn real(settings: &mut Settings) {
    settings.clock = Clock::System;
    settings.outbound = Outbound::system();
    settings.env = settings
        .env
        .with("LIVEKIT_API_URL", HTTP)
        .with("LIVEKIT_URL", "ws://127.0.0.1:7880")
        .with("LIVEKIT_API_KEY", KEY)
        .with("LIVEKIT_API_SECRET", SECRET);
}

/// Passes LiveKit's webhooks on to this server until the test ends. One test at a
/// time can do that.
pub async fn take_hooks(world: &World) {
    let hooks = TcpListener::bind(HOOKS).await.unwrap();
    let server = world.server.address.clone();
    tokio::spawn(async move {
        while let Ok((mut from, _)) = hooks.accept().await {
            let server = server.clone();
            tokio::spawn(async move {
                let mut to = TcpStream::connect(server).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut from, &mut to).await;
            });
        }
    });
}
