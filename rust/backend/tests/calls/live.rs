//! The same rules against a real LiveKit, which [`livekit`](crate::livekit) only
//! imitates. CI runs this in a job of its own, with `livekit.yaml` beside this
//! file. Without media nobody gets further than the signalling connection, which
//! is where LiveKit checks tokens.
use crate::{
    livekit::{KEY, SECRET, claims, sign},
    world::{Person, World},
};
use aulora_api::{Id, calls::*};
use aulora_backend::{Clock, Outbound};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Error, Message},
};

const HTTP: &str = "http://127.0.0.1:7880";
const HOOKS: &str = "127.0.0.1:38299";

type Signal = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Connects as an app does. `None` if LiveKit refuses the token.
async fn connect(token: &str) -> Option<Signal> {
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
async fn is_ended(mut signal: Signal) -> bool {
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

async fn admin(method: &str, room: &str) -> Value {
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

async fn token(world: &World, person: &Person, call: &Id, generation: i64) -> String {
    let granted = world.grant(person, call, generation).await.unwrap();
    let Granted::Grant { grant } = granted else {
        panic!("{granted:?}");
    };
    assert_eq!(grant.url, "ws://127.0.0.1:7880");
    grant.token
}

/// Runs the jobs until something is true, for ten seconds at most. The sweep
/// comes only every thirty.
async fn until(world: &World, what: &str, mut done: impl AsyncFnMut() -> bool) {
    for _ in 0..100 {
        world.jobs().await;
        if done().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{what} never happened");
}

async fn live() -> World {
    let world = World::build(Vec::new, Arc::default(), |settings| {
        settings.clock = Clock::System;
        settings.outbound = Outbound::system();
        settings.env = settings
            .env
            .with("LIVEKIT_API_URL", HTTP)
            .with("LIVEKIT_URL", "ws://127.0.0.1:7880")
            .with("LIVEKIT_API_KEY", KEY)
            .with("LIVEKIT_API_SECRET", SECRET);
    })
    .await
    .expect("AULORA_TEST_DATABASE_URL isn't set");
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
    world
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the LiveKit server of the calls job in CI"]
async fn a_real_livekit_follows_the_same_rules() {
    let world = live().await;
    let (mira, theo) = (world.person("mira").await, world.person("theo").await);
    let (sam, ears) = (world.person("sam").await, world.person("ears").await);
    let (call, first) = world.start(&mira, "voice").await;
    let room = format!("w_{}_1", call.id);
    let mira_token = token(&world, &mira, &call.id, first).await;
    let _mira = connect(&mira_token).await.expect("a fresh token works");

    // Its webhook got through, was believed, and made the server look.
    let looked = "SELECT count(*) FROM calls WHERE checked_at > started_at";
    until(&world, "the webhook", async || {
        world.count(looked).await == 1
    })
    .await;
    // A token that nobody signed, or that has run out.
    let now = world.state().now() / 1000;
    let forged = |exp: i64| {
        json!({
            "iss": KEY, "sub": "mira#9", "nbf": exp - 600, "exp": exp,
            "video": {"room": room, "roomJoin": true},
        })
    };
    assert!(
        connect(&sign("another-secret", &forged(now + 600)))
            .await
            .is_none()
    );
    assert!(connect(&sign(SECRET, &forged(now - 120))).await.is_none());

    // Someone leaves. Their connection ends, and their token is worth nothing.
    let (_, second) = world.join(&theo, &call.id).await;
    let theo_token = token(&world, &theo, &call.id, second).await;
    let signal = connect(&theo_token).await.expect("a fresh token works");
    let leave = LeaveCall {
        call: call.id.clone(),
        generation: second,
    };
    world.run(&theo, &leave).await.unwrap();
    world.jobs().await;
    assert!(is_ended(signal).await);
    assert!(connect(&theo_token).await.is_none());

    // The same for a token that was never used, from this very second.
    let (_, third) = world.join(&sam, &call.id).await;
    let sam_token = token(&world, &sam, &call.id, third).await;
    let leave = LeaveCall {
        call: call.id.clone(),
        generation: third,
    };
    world.run(&sam, &leave).await.unwrap();
    world.jobs().await;
    assert!(connect(&sam_token).await.is_none());
    // A new seat isn't affected by the end of the old one.
    let (_, fourth) = world.join(&sam, &call.id).await;
    let sam_token = token(&world, &sam, &call.id, fourth).await;
    let _sam = connect(&sam_token).await.expect("a new seat works");

    // A moderator takes the microphone away from a running connection.
    let silence = Silence {
        call: call.id.clone(),
        user: sam.user().clone(),
        silenced: true,
    };
    world.run(&ears, &silence).await.unwrap();
    let identity = claims(&sam_token)["sub"].clone();
    until(&world, "the silence", async || {
        let listed = admin("ListParticipants", &room).await;
        let people = listed["participants"].as_array().unwrap().clone();
        let seat = people.iter().find(|p| p["identity"] == identity);
        let sources = seat.map(|p| p["permission"]["can_publish_sources"].clone());
        sources == Some(json!(["CAMERA", "SCREEN_SHARE", "SCREEN_SHARE_AUDIO"]))
    })
    .await;

    let end = EndCall {
        call: call.id.clone(),
    };
    world.run(&mira, &end).await.unwrap();
    until(&world, "the end of the room", async || {
        let listed = admin("ListRooms", &room).await;
        let rooms = listed["rooms"].as_array().unwrap().clone();
        rooms.iter().all(|other| other["name"] != room.as_str())
    })
    .await;
    assert!(connect(&mira_token).await.is_none());
    world.close().await;
}
