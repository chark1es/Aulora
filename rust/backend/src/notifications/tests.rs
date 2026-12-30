//! Notices, from the transaction that sends one to the requests that leave.
use super::{Audience, Notice, notify, withdraw};
use crate::{
    Ctx, Delivering, HttpClient, Outbound, Reply, Request, Result, Sending, State, Undelivered,
    Unreachable, execute, modules, new_id,
    people::Connection,
    query, run_next,
    support::{Fixture, Socket, call, server_with},
};
use aulora_api::{
    Client, Code, Command, Id, Query, Server, access as rights, board, calls, chat,
    notifications::*, people,
};
use aulora_web_push::Receiver;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as URL};
use ring::{
    rand::SystemRandom,
    signature::{
        ECDSA_P256_SHA256_FIXED, ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair,
        UnparsedPublicKey,
    },
};
use serde_json::{Value, json};
use sqlx::AssertSqlSafe;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60 * MINUTE;
const RELAY: &str = "http://push-relay:8790/v1/wake";
/// What an owner enters later.
const OTHER: &str = "https://relay.example.com/push";

fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

/// What an address answers.
#[derive(Clone, Copy)]
enum Answer {
    Status(u16),
    /// The relay reports this status of the push service.
    Relayed(u16),
    /// The relay was asked with something that is no wake, as the checkup does.
    NoWake,
    NotSent,
    /// The connection breaks after the request has left.
    Broken,
    Silent,
    /// Accepts it, but only after this time.
    After(Duration),
    /// Agrees to whatever isn't a wake.
    Other,
}

struct Seen {
    url: String,
    to: String,
    headers: HashMap<&'static str, String>,
    body: Vec<u8>,
    public: bool,
}

/// Every push service and the relay. Whatever isn't set up accepts everything.
#[derive(Default)]
struct Services {
    seen: Mutex<Vec<Seen>>,
    answers: Mutex<HashMap<String, Answer>>,
}

impl Services {
    /// By the push address. For phones that is the token.
    fn set(&self, to: &str, answer: Answer) {
        self.answers.lock().unwrap().insert(to.into(), answer);
    }

    /// Whom requests went to since the last time, sorted.
    fn take(&self) -> Vec<String> {
        let mut to: Vec<String> = std::mem::take(&mut *self.seen.lock().unwrap())
            .into_iter()
            .map(|seen| seen.to)
            .collect();
        to.sort();
        to
    }

    fn note(&self, request: Request) -> Answer {
        let wake = request.url.ends_with("/v1/wake");
        // The checkup and the media server's rooms wake nobody.
        if !wake && !request.url.starts_with("https://push.example.com/") {
            return Answer::Other;
        }
        let mut to = request.url.clone();
        if wake {
            // In the order of `infra/push-relay`: first the token, then the body. It
            // wakes nobody, so it isn't noted. Anything else that is wrong stops the test.
            let token = if request.url == RELAY {
                "synthetic"
            } else {
                "owner-token"
            };
            let sign_in = ("authorization", format!("Bearer {token}"));
            assert!(request.headers.contains(&sign_in));
            let Ok(body) = serde_json::from_slice::<Value>(&request.body) else {
                return Answer::NoWake;
            };
            to = body["token"].as_str().unwrap().into();
        }
        let to = to
            .trim_start_matches("https://push.example.com/")
            .to_owned();
        let answer = self.answers.lock().unwrap().get(&to).copied();
        self.seen.lock().unwrap().push(Seen {
            url: request.url,
            to,
            headers: request.headers.into_iter().collect(),
            body: request.body,
            public: request.public,
        });
        answer.unwrap_or(Answer::Status(201))
    }
}

impl HttpClient for Services {
    fn send(&self, request: Request) -> Sending<'_> {
        Box::pin(async move { self.deliver(request).await.map_err(|_| Unreachable) })
    }

    fn deliver(&self, request: Request) -> Delivering<'_> {
        let answer = self.note(request);
        Box::pin(async move {
            let (status, body) = match answer {
                Answer::Status(status) => (status, String::new()),
                Answer::Relayed(status) => {
                    let body = json!({"error": "delivery-failed", "status": status});
                    (502, body.to_string())
                }
                Answer::NoWake => (400, json!({"error": "bad-request"}).to_string()),
                Answer::Other => (200, "{}".into()),
                Answer::NotSent => return Err(Undelivered::NotSent),
                Answer::Broken => return Err(Undelivered::Unknown),
                Answer::Silent => std::future::pending::<(u16, String)>().await,
                Answer::After(time) => {
                    tokio::time::sleep(time).await;
                    (201, String::new())
                }
            };
            Ok(Reply {
                status,
                location: None,
                body: body.into_bytes(),
            })
        })
    }
}

struct World {
    server: Fixture,
    services: Arc<Services>,
    /// The public half of the keys that this run made.
    key: Vec<u8>,
}

/// Keys that exist only for one test.
fn vapid_keys() -> (Vec<u8>, String) {
    let random = SystemRandom::new();
    let algorithm = &ECDSA_P256_SHA256_FIXED_SIGNING;
    let document = EcdsaKeyPair::generate_pkcs8(algorithm, &random).unwrap();
    let pair = EcdsaKeyPair::from_pkcs8(algorithm, document.as_ref(), &random).unwrap();
    // The secret number has a fixed place in what `ring` writes.
    let secret = URL.encode(&document.as_ref()[36..68]);
    (pair.public_key().as_ref().to_vec(), secret)
}

/// `owner`, `mira`, `theo` and `zoe` have joined `general`. `ada` is a member
/// who hasn't. `vault` is private to mira and theo, and `side` has only ada.
async fn world() -> Option<World> {
    let services = Arc::new(Services::default());
    let (key, secret) = vapid_keys();
    let server = server_with(modules(), |settings| {
        settings.outbound = Outbound::new(services.clone());
        settings.env = settings
            .env
            .with("VAPID_PUBLIC_KEY", &URL.encode(&key))
            .with("VAPID_PRIVATE_KEY", &secret)
            .with("PUSH_RELAY_URL", "http://push-relay:8790/")
            .with("PUSH_RELAY_TOKEN", "synthetic")
            .with("AULORA_SERVER_ID", "server-1")
            .with("LIVEKIT_API_URL", "http://livekit.example:7880")
            .with("LIVEKIT_API_KEY", "synthetic")
            .with("LIVEKIT_API_SECRET", "synthetic");
    })
    .await?;
    for name in ["owner", "mira", "theo", "zoe", "ada", "stranger"] {
        server.sign_in(name).await;
    }
    // ViewChannel and ReadHistory.
    let everyone = 1 | (1 << 21);
    sqlx::raw_sql(AssertSqlSafe(format!(
        "UPDATE workspace SET id = 'w', claimed_at = 1;
         INSERT INTO roles (id, name, position, permissions) VALUES
            ('everyone', 'everyone', 0, {everyone});
         INSERT INTO members (user_id, owner, joined_at) VALUES ('owner', true, 1),
            ('mira', false, 2), ('theo', false, 3), ('zoe', false, 4), ('ada', false, 5);
         INSERT INTO categories VALUES ('team', 'team', 0);
         INSERT INTO channels (id, kind, private, category_id, created_at) VALUES
            ('general', 'text', false, null, 1), ('vault', 'text', true, null, 1),
            ('side', 'text', false, 'team', 1);
         INSERT INTO channel_members VALUES ('general', 'owner', 1), ('general', 'mira', 1),
            ('general', 'theo', 1), ('general', 'zoe', 1), ('vault', 'mira', 1),
            ('vault', 'theo', 1), ('side', 'ada', 1);"
    )))
    .execute(server.state.pool())
    .await
    .unwrap();
    Some(World {
        server,
        services,
        key,
    })
}

fn web(name: &str) -> PushTarget {
    PushTarget::Web {
        endpoint: format!("https://push.example.com/{name}"),
        keys: Some(PushKeys {
            p256dh: "synthetic".into(),
            auth: "synthetic".into(),
        }),
    }
}

fn message(subject: &str, to: Audience) -> Notice {
    Notice {
        kind: NoticeKind::Message,
        subject: id(subject),
        channel: Some(id("general")),
        from: Some(id("owner")),
        to,
    }
}

fn members() -> Audience {
    Audience {
        members: true,
        ..Audience::default()
    }
}

fn naming(names: &[&str]) -> Audience {
    Audience {
        people: names.iter().map(|name| id(name)).collect(),
        ..members()
    }
}

fn everyone() -> Audience {
    Audience {
        everyone: true,
        ..members()
    }
}

async fn drain(state: &State) {
    while run_next(state).await.unwrap() {}
}

impl World {
    /// Registers a device in this session, and answers with its status and ID.
    async fn register(&self, token: &str, target: PushTarget) -> (u16, String) {
        self.register_beside(token, target, &[]).await
    }

    /// The same on a phone where these devices belong to other accounts.
    async fn register_beside(
        &self,
        token: &str,
        target: PushTarget,
        beside: &[&str],
    ) -> (u16, String) {
        let wire = RegisterDevice {
            platform: "test".into(),
            target,
            beside: beside.iter().map(|device| id(device)).collect(),
        };
        let reply = reqwest::Client::new()
            .post(format!("http://{}{REGISTER_DEVICE}", self.server.address))
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(serde_json::to_string(&wire).unwrap())
            .send()
            .await
            .unwrap();
        let status = reply.status().as_u16();
        let body: Value = serde_json::from_str(&reply.text().await.unwrap()).unwrap();
        let device = body["device"].as_str().unwrap_or_default().to_owned();
        (status, device)
    }

    /// Signs someone in on a device with an address, and returns the token.
    async fn device(&self, user: &str, target: PushTarget) -> String {
        let (_, token) = self.server.sign_in(user).await;
        assert_eq!(self.register(&token, target).await.0, 200);
        token
    }

    /// One browser for each of them, with their name as its address.
    async fn browsers(&self, users: &[&str]) {
        for user in users {
            self.device(user, web(user)).await;
        }
    }

    async fn send(&self, notice: Notice) {
        let mut ctx = Ctx::begin(&self.server.state, None).await.unwrap();
        notify(&mut ctx, &notice).await.unwrap();
        ctx.commit().await.unwrap();
    }

    /// Sends a notice, does all the work and tells who was woken.
    async fn wakes(&self, notice: Notice) -> Vec<String> {
        self.send(notice).await;
        drain(&self.server.state).await;
        self.services.take()
    }

    async fn run<C: Command>(&self, user: &str, command: C) -> Result<C::Output> {
        let (caller, _) = self.server.sign_in(user).await;
        let op = new_id(self.server.now()).to_string();
        let call = call(&op, self.server.now(), &command);
        let output = execute(&self.server.state, &caller, &call).await?;
        Ok(serde_json::from_value(output)?)
    }

    async fn ask<Q: Query>(&self, token: &str, question: Q) -> Result<Q::Output> {
        let mut db = self.server.state.pool().acquire().await?;
        let caller = crate::Caller::authenticate(&mut db, token, self.server.now()).await?;
        drop(db);
        let args = serde_json::to_value(question)?;
        let output = query(&self.server.state, &caller, Q::NAME, args).await?;
        Ok(serde_json::from_value(output)?)
    }

    /// What an owner saves in the app.
    async fn settings(&self, set: Value, clear: Value) {
        let (_, token) = self.server.sign_in("owner").await;
        let reply = reqwest::Client::new()
            .post(format!(
                "http://{}{}",
                self.server.address,
                aulora_api::administration::path::SETTINGS
            ))
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(json!({"set": set, "clear": clear}).to_string())
            .send()
            .await
            .unwrap();
        assert!(reply.status().is_success(), "{}", reply.status());
    }

    /// Where the relay's requests went since the last time, and with which token.
    fn relayed(&self) -> Vec<(String, String)> {
        std::mem::take(&mut *self.services.seen.lock().unwrap())
            .into_iter()
            .map(|seen| (seen.url, seen.headers["authorization"].clone()))
            .collect()
    }

    async fn sql(&self, text: &str) {
        sqlx::raw_sql(AssertSqlSafe(text))
            .execute(self.server.state.pool())
            .await
            .unwrap();
    }

    async fn count(&self, text: &str) -> i64 {
        sqlx::query_scalar(AssertSqlSafe(text))
            .fetch_one(self.server.state.pool())
            .await
            .unwrap()
    }
}

fn code<T: std::fmt::Debug>(result: Result<T>) -> Code {
    result.unwrap_err().code()
}

#[tokio::test(flavor = "multi_thread")]
async fn no_wake_says_what_happened() {
    let Some(world) = world().await else {
        return;
    };
    world.browsers(&["mira"]).await;
    let ios = PushTarget::Ios {
        token: "apns-1".into(),
    };
    world.device("theo", ios).await;
    world.device("zoe", unified("up-1")).await;
    world.send(message("secret-message", members())).await;
    drain(&world.server.state).await;
    let notice: String = sqlx::query_scalar("SELECT id FROM notices")
        .fetch_one(world.server.state.pool())
        .await
        .unwrap();
    let seen = std::mem::take(&mut *world.services.seen.lock().unwrap());
    assert_eq!(seen.len(), 3);
    for one in &seen {
        let headers: Vec<&String> = one.headers.values().collect();
        let all = format!(
            "{} {headers:?} {}",
            one.to,
            String::from_utf8_lossy(&one.body)
        );
        for private in ["secret-message", "general", "mira", "theo", "owner"] {
            assert!(
                one.to == private || !all.contains(private),
                "{private}: {all}"
            );
        }
    }
    let to = |name: &str| seen.iter().find(|one| one.to == name).unwrap();
    // A browser gets nothing but a proof of who sends it.
    let browser = to("mira");
    assert!(browser.body.is_empty() && browser.public);
    assert_eq!(browser.headers["content-length"], "0");
    let authorization = &browser.headers["authorization"];
    let (token, key) = authorization
        .strip_prefix("vapid t=")
        .and_then(|rest| rest.split_once(", k="))
        .unwrap();
    assert_eq!(key, URL.encode(&world.key));
    let (signed, signature) = token.rsplit_once('.').unwrap();
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &world.key)
        .verify(signed.as_bytes(), &URL.decode(signature).unwrap())
        .unwrap();
    let claims = URL.decode(signed.split_once('.').unwrap().1).unwrap();
    let claims: Value = serde_json::from_slice(&claims).unwrap();
    let expected = json!({
        "aud": "https://push.example.com",
        "exp": world.server.now() / 1000 + 12 * 60 * 60,
        "sub": crate::support::ORIGIN,
    });
    assert_eq!(claims, expected);
    // The relay refuses every field that isn't one of these.
    let phone = to("apns-1");
    assert_eq!(phone.headers["authorization"], "Bearer synthetic");
    let body: Value = serde_json::from_slice(&phone.body).unwrap();
    let expected = json!({
        "v": 2, "kind": "message", "serverId": "server-1", "channelId": "-",
        "messageId": notice, "platform": "ios", "token": "apns-1",
    });
    assert_eq!(body, expected);
    // Nobody stands between this server and the one that the phone named.
    let phone = to("up-1");
    assert_eq!(phone.url, "https://push.example.com/up-1");
    assert!(phone.public && !phone.headers.contains_key("authorization"));
    let body: Value = serde_json::from_slice(&phone.body).unwrap();
    let expected = json!({"kind": "message", "serverId": "server-1", "channelId": "-",
        "messageId": notice});
    assert_eq!(body, expected);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_notice_reaches_those_who_may_read_it_now() {
    let Some(world) = world().await else {
        return;
    };
    let all = ["owner", "mira", "theo", "zoe", "ada", "stranger"];
    world.browsers(&all).await;
    // Whoever has joined, without the author.
    assert_eq!(
        world.wakes(message("m1", members())).await,
        ["mira", "theo", "zoe"]
    );
    // Named without having joined, and never someone outside.
    let named = Audience {
        people: vec![id("ada"), id("stranger"), id("owner")],
        ..Audience::default()
    };
    assert_eq!(world.wakes(message("m2", named)).await, ["ada"]);
    let called = Audience {
        channels: vec![id("side")],
        ..Audience::default()
    };
    assert_eq!(world.wakes(message("m3", called)).await, ["ada"]);
    let called = Audience {
        categories: vec![id("team")],
        ..Audience::default()
    };
    assert_eq!(world.wakes(message("m4", called)).await, ["ada"]);
    let loud = world.wakes(message("m5", everyone())).await;
    assert_eq!(loud, ["ada", "mira", "theo", "zoe"]);
    // In a private channel, naming someone lets nobody in.
    let private = Notice {
        channel: Some(id("vault")),
        ..message(
            "m6",
            Audience {
                everyone: true,
                ..naming(&["ada", "zoe"])
            },
        )
    };
    assert_eq!(world.wakes(private).await, ["mira", "theo"]);

    // It counts who may read when it is delivered, not when it was sent.
    world.send(message("m7", members())).await;
    let kick = rights::Kick { user: id("mira") };
    world.run("owner", kick).await.unwrap();
    world
        .sql(
            "INSERT INTO overrides (channel_id, user_id, allow, deny)
        VALUES ('general', 'theo', 0, 1 << 21)",
        )
        .await;
    drain(&world.server.state).await;
    assert_eq!(world.services.take(), ["zoe"]);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_that_is_undone_wakes_nobody() {
    let Some(world) = world().await else {
        return;
    };
    world.browsers(&["mira"]).await;
    let mut ctx = Ctx::begin(&world.server.state, None).await.unwrap();
    notify(&mut ctx, &message("m1", members())).await.unwrap();
    drop(ctx);
    drain(&world.server.state).await;
    assert!(world.services.take().is_empty());
    assert_eq!(world.count("SELECT count(*) FROM notices").await, 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn preferences_decide_what_is_worth_a_wake() {
    let Some(world) = world().await else {
        return;
    };
    world.browsers(&["mira", "ada"]).await;
    let plain = || message("plain", members());
    let named = || message("named", naming(&["mira"]));
    let loud = || message("loud", everyone());
    let general = || Some(id("general"));
    let level = |channel, level| SetLevel { channel, level };
    let mute = |channel, mute| SetMute { channel, mute };

    world
        .run("mira", level(None, Some(Level::Mentions)))
        .await
        .unwrap();
    assert!(world.wakes(plain()).await.is_empty());
    assert_eq!(world.wakes(named()).await, ["mira"]);
    // The channel goes before the workspace, and follows it again without one.
    world
        .run("mira", level(general(), Some(Level::All)))
        .await
        .unwrap();
    assert_eq!(world.wakes(plain()).await, ["mira"]);
    world.run("mira", level(general(), None)).await.unwrap();
    assert!(world.wakes(plain()).await.is_empty());

    let until = Mute::Until(world.server.now() + MINUTE);
    world
        .run("mira", mute(general(), Some(until)))
        .await
        .unwrap();
    assert!(world.wakes(named()).await.is_empty());
    world.server.advance(MINUTE);
    // The level from before the mute is still there.
    assert_eq!(world.wakes(named()).await, ["mira"]);
    assert!(world.wakes(plain()).await.is_empty());
    world
        .run("mira", mute(None, Some(Mute::Forever)))
        .await
        .unwrap();
    assert!(world.wakes(named()).await.is_empty());
    world.run("mira", mute(None, None)).await.unwrap();

    let broadcasts = |channel, no_broadcasts| SetBroadcasts {
        channel,
        no_broadcasts,
    };
    world
        .run("mira", broadcasts(None, Some(true)))
        .await
        .unwrap();
    assert_eq!(world.wakes(loud()).await, ["ada"]);
    world
        .run("mira", broadcasts(general(), Some(false)))
        .await
        .unwrap();
    assert_eq!(world.wakes(loud()).await, ["ada", "mira"]);

    // Whoever is only in the mentioned channel hears of it by its preferences.
    let side = || Notice {
        to: Audience {
            channels: vec![id("side")],
            ..Audience::default()
        },
        ..plain()
    };
    world
        .run("ada", level(general(), Some(Level::Nothing)))
        .await
        .unwrap();
    assert_eq!(world.wakes(side()).await, ["ada"]);
    world
        .run("ada", level(Some(id("side")), Some(Level::Nothing)))
        .await
        .unwrap();
    assert!(world.wakes(side()).await.is_empty());

    let (_, token) = world.server.sign_in("mira").await;
    let own = world
        .ask(&token, GetPreferences { after: None })
        .await
        .unwrap();
    assert_eq!(own.workspace.level, Some(Level::Mentions));
    assert_eq!(own.channels.len(), 1);
    assert_eq!(own.channels[0].preference.no_broadcasts, Some(false));
    // Nobody learns about a channel by choosing something for it.
    let hidden = level(Some(id("vault")), Some(Level::All));
    assert_eq!(code(world.run("ada", hidden).await), Code::NotFound);
    let past = Mute::Until(world.server.now());
    let past = world.run("mira", mute(None, Some(past))).await;
    assert_eq!(code(past), Code::Invalid);
    let outside = world.run("stranger", level(None, None)).await;
    assert_eq!(code(outside), Code::Denied);
    world.server.close().await;
}

fn ring(names: &[&str]) -> Notice {
    Notice {
        kind: NoticeKind::Ring,
        from: Some(id("owner")),
        to: Audience {
            people: names.iter().map(|name| id(name)).collect(),
            ..Audience::default()
        },
        ..message("call-1", members())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn do_not_disturb_silences_what_was_chosen() {
    let Some(world) = world().await else {
        return;
    };
    world.browsers(&["mira"]).await;
    let choice = people::Choice::Dnd;
    world
        .run("mira", people::SetStatus { choice })
        .await
        .unwrap();
    let woken = async || {
        [
            world.wakes(message("m", naming(&["mira"]))).await.len(),
            world.wakes(message("m", everyone())).await.len(),
            world.wakes(ring(&["mira"])).await.len(),
        ]
    };
    assert_eq!(woken().await, [1, 0, 1]);
    for (silences, expected) in [
        (Dnd::AllButCalls, [0, 0, 1]),
        (Dnd::Everything, [0, 0, 0]),
        (Dnd::Broadcasts, [1, 0, 1]),
    ] {
        world.run("mira", SetDnd { silences }).await.unwrap();
        assert_eq!(woken().await, expected);
    }
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_is_at_a_device_is_left_alone() {
    let Some(world) = world().await else {
        return;
    };
    world.browsers(&["mira", "theo"]).await;
    let (_, token) = world.server.sign_in("mira").await;
    let mut socket = world.server.connect(&token).await;
    socket.send(&Client::Ping).await;
    assert_eq!(socket.next().await, Some(Server::Pong));
    let here = || {
        let to = Audience {
            here: true,
            ..Audience::default()
        };
        message("here", to)
    };
    assert_eq!(world.wakes(message("m1", members())).await, ["theo"]);
    assert!(world.wakes(here()).await.is_empty());
    // A call rings everywhere.
    assert_eq!(world.wakes(ring(&["mira"])).await, ["mira"]);
    // She walks away, and the browser stays open.
    socket.send(&Client::Activity { active: false }).await;
    let away = "SELECT count(*) FROM presence_connections WHERE user_id = 'mira' AND NOT active";
    for _ in 0..400 {
        if world.count(away).await == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(
        world.wakes(message("m2", members())).await,
        ["mira", "theo"]
    );
    assert_eq!(world.wakes(here()).await, ["mira"]);
    let choice = people::Choice::Invisible;
    world
        .run("mira", people::SetStatus { choice })
        .await
        .unwrap();
    assert!(world.wakes(here()).await.is_empty());
    world.server.close().await;
}

/// How many connections of someone the server believes in.
const MIRA_IS_OPEN: &str =
    "SELECT count(*) FROM presence_connections WHERE user_id = 'mira' AND gone_at IS NULL";
const MIRA_IS_THERE: &str = "SELECT count(*) FROM presence_connections WHERE user_id = 'mira'
    AND gone_at IS NULL AND active";

impl World {
    /// Someone opens the app, and is at that device.
    async fn opens(&self, user: &str) -> (Socket, String) {
        let (_, token) = self.server.sign_in(user).await;
        let mut socket = self.server.connect(&token).await;
        socket.send(&Client::Ping).await;
        assert_eq!(socket.next().await, Some(Server::Pong));
        (socket, token)
    }

    /// Waits until the server has written that down. It does so at most every three seconds.
    async fn until(&self, count: &str, expected: i64) {
        for _ in 0..400 {
            if self.count(count).await == expected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("still not {expected}: {count}");
    }

    /// Who is woken once it is certain who was there.
    async fn woken_later(&self) -> Vec<String> {
        self.server.advance(crate::people::BEHIND_MS);
        drain(&self.server.state).await;
        self.services.take()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_has_just_closed_the_app_is_woken_all_the_same() {
    let Some(world) = world().await else {
        return;
    };
    world.browsers(&["mira"]).await;
    let (mut socket, _) = world.opens("mira").await;
    // The server has just written that they came back. So it writes down only seconds later
    // that they are gone, and a message in between finds them there.
    socket.send(&Client::Activity { active: false }).await;
    world.until(MIRA_IS_THERE, 0).await;
    socket.send(&Client::Activity { active: true }).await;
    world.until(MIRA_IS_THERE, 1).await;
    drop(socket);
    let mut woken = world.wakes(message("m1", members())).await;
    world.until(MIRA_IS_OPEN, 0).await;
    woken.extend(world.woken_later().await);
    // Once, whenever the server heard of it.
    assert_eq!(woken, ["mira"]);
    assert!(world.woken_later().await.is_empty());
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_reads_it_in_the_app_is_not_woken_for_it_later() {
    let Some(world) = world().await else {
        return;
    };
    talkative(&world).await;
    // The phone lies in a pocket, and the laptop is open.
    world.browsers(&["mira"]).await;
    let (laptop, token) = world.opens("mira").await;
    let first = world.posted("one").await;
    world.reads(&token).await;
    drop(laptop);
    world.until(MIRA_IS_OPEN, 0).await;
    assert!(world.woken_later().await.is_empty());

    // The same for a reply in a thread, which has a mark of its own.
    let follow = chat::FollowThread {
        thread: first.clone(),
        following: true,
    };
    world.run("mira", follow).await.unwrap();
    for reads in [true, false] {
        let (laptop, _) = world.opens("mira").await;
        let reply = chat::SendMessage {
            thread: Some(first.clone()),
            ..say("general", "a reply", chat::Mentions::default())
        };
        let reply = world.run("theo", reply).await.unwrap();
        drain(&world.server.state).await;
        assert!(world.services.take().is_empty());
        if reads {
            let see = chat::SeeThread {
                thread: first.clone(),
                seq: reply.seq,
            };
            world.run("mira", see).await.unwrap();
        }
        drop(laptop);
        world.until(MIRA_IS_OPEN, 0).await;
        let expected: &[&str] = if reads { &[] } else { &["mira"] };
        assert_eq!(world.woken_later().await, expected, "reads: {reads}");
    }
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_stays_at_the_device_is_left_alone_for_good() {
    let Some(world) = world().await else {
        return;
    };
    talkative(&world).await;
    world.browsers(&["mira"]).await;
    let (socket, _) = world.opens("mira").await;
    world.posted("nobody reads this").await;
    assert!(world.woken_later().await.is_empty());
    // It was in front of them. That they leave afterwards doesn't bring it back.
    drop(socket);
    world.until(MIRA_IS_OPEN, 0).await;
    assert!(world.woken_later().await.is_empty());
    assert_eq!(world.count(WAITING).await, 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_open_device_speaks_for_all_and_so_does_one_that_reads() {
    let Some(world) = world().await else {
        return;
    };
    talkative(&world).await;
    let tablet = world.device("mira", web("tablet")).await;
    world.browsers(&["mira"]).await;
    // They close one, and are still at the other.
    let (laptop, _) = world.opens("mira").await;
    let (desk, _) = world.opens("mira").await;
    world.posted("one").await;
    drop(laptop);
    world.until(MIRA_IS_OPEN, 1).await;
    assert!(world.woken_later().await.is_empty());

    // They close that one too, and read it on a device that the server doesn't see open.
    world.posted("two").await;
    drop(desk);
    world.reads(&tablet).await;
    world.until(MIRA_IS_OPEN, 0).await;
    assert!(world.woken_later().await.is_empty());

    // Nobody reads the next one, so each device is woken, once.
    let (desk, _) = world.opens("mira").await;
    world.posted("three").await;
    assert!(world.services.take().is_empty());
    drop(desk);
    world.until(MIRA_IS_OPEN, 0).await;
    assert_eq!(world.woken_later().await, ["mira", "tablet"]);
    assert!(world.woken_later().await.is_empty());
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_card_that_was_seen_in_the_app_wakes_nobody_later() {
    let Some(world) = world().await else {
        return;
    };
    let (_, card) = with_a_card(&world).await;
    world.browsers(&["mira"]).await;
    for sees in [true, false] {
        let (socket, token) = world.opens("mira").await;
        world.run("owner", comment(&card, &["mira"])).await.unwrap();
        drain(&world.server.state).await;
        assert!(world.services.take().is_empty());
        if sees {
            let until = world.list(&token).await[0].at;
            let entries = None;
            world
                .run("mira", SeeForYou { entries, until })
                .await
                .unwrap();
        }
        drop(socket);
        world.until(MIRA_IS_OPEN, 0).await;
        // What was seen of the first comment doesn't count for the second.
        let expected: &[&str] = if sees { &[] } else { &["mira"] };
        assert_eq!(world.woken_later().await, expected, "sees: {sees}");
    }
    world.server.close().await;
}

const WAITING: &str = "SELECT count(*) FROM wakes WHERE state = 'waiting'";

impl World {
    /// Someone is at a device, whose connection the test ends by dropping it. It says goodbye
    /// only if it was heard just before.
    async fn sits(&self, user: &str) -> Connection {
        let (caller, _) = self.server.sign_in(user).await;
        let connection = Connection::new(&self.server.state, &caller);
        connection.open().await;
        connection
    }

    /// Who is woken once a lost connection could have come back.
    async fn woken_after_silence(&self) -> Vec<String> {
        self.server.advance(crate::people::GRACE_MS);
        drain(&self.server.state).await;
        self.services.take()
    }

    async fn sent(&self, subject: &Id) -> i64 {
        let sql = format!(
            "SELECT count(*) FROM wakes w JOIN notices n ON n.id = w.notice_id
             WHERE n.subject = '{subject}' AND w.state = 'sent'"
        );
        self.count(&sql).await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_came_after_the_last_sign_of_life_wakes_once_the_connection_ends() {
    let Some(world) = world().await else {
        return;
    };
    talkative(&world).await;
    world.browsers(&["mira"]).await;
    let (mut laptop, _) = world.opens("mira").await;
    let before = world.posted("in front of them").await;
    world.server.advance(3_000);
    laptop.send(&Client::Ping).await;
    assert_eq!(laptop.next().await, Some(Server::Pong));
    // The laptop falls asleep now, and nobody hears of it.
    world.server.advance(1_000);
    let after = world.posted("in front of nobody").await;
    assert!(world.woken_later().await.is_empty());
    world.server.advance(50_000);
    assert_eq!(world.count(WAITING).await, 0);
    drop(laptop);
    world.until(MIRA_IS_OPEN, 0).await;
    world.until(WAITING, 1).await;
    // Not at once, because it could come back.
    drain(&world.server.state).await;
    assert!(world.services.take().is_empty());
    assert_eq!(world.woken_after_silence().await, ["mira"]);
    let sent = [world.sent(&before).await, world.sent(&after).await];
    assert_eq!(sent, [0, 1]);
    assert!(world.woken_after_silence().await.is_empty());
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_is_back_or_has_read_it_is_not_woken_after_a_silence() {
    let Some(world) = world().await else {
        return;
    };
    talkative(&world).await;
    world.browsers(&["mira"]).await;
    // The network breaks for a moment. The app is back long before the server gives up the old
    // connection.
    let old = world.sits("mira").await;
    world.server.advance(1_000);
    world.posted("while it was broken").await;
    assert!(world.woken_later().await.is_empty());
    let new = world.sits("mira").await;
    world.server.advance(30_000);
    new.heard();
    drop(old);
    world.until(WAITING, 1).await;
    assert!(world.woken_after_silence().await.is_empty());
    // They had it in front of them, so nothing is left of it when they go.
    drop(new);
    world.until(MIRA_IS_OPEN, 0).await;
    assert!(world.woken_after_silence().await.is_empty());

    // Read on another device, before the server knows that this one is gone.
    let laptop = world.sits("mira").await;
    let (_, phone) = world.server.sign_in("mira").await;
    world.server.advance(1_000);
    world.posted("read on the phone").await;
    assert!(world.woken_later().await.is_empty());
    world.reads(&phone).await;
    drop(laptop);
    world.until(MIRA_IS_OPEN, 0).await;
    world.until(WAITING, 1).await;
    assert!(world.woken_after_silence().await.is_empty());
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_somebody_who_stays_has_seen_what_was_waiting() {
    for stays in [true, false] {
        let Some(world) = world().await else {
            return;
        };
        talkative(&world).await;
        world.browsers(&["mira"]).await;
        let laptop = world.sits("mira").await;
        world.server.advance(1_000);
        let missed = world.posted("missed").await;
        assert!(world.woken_later().await.is_empty());
        // Somebody opens the tablet and puts it away, or it only connects by itself.
        let tablet = world.sits("mira").await;
        if stays {
            world.server.advance(3_000);
        }
        tablet.active(false);
        world.server.advance(30_000);
        drop(laptop);
        world.until(MIRA_IS_THERE, 0).await;
        if !stays {
            world.until(WAITING, 1).await;
        }
        let expected: &[&str] = if stays { &[] } else { &["mira"] };
        assert_eq!(
            world.woken_after_silence().await,
            expected,
            "stays: {stays}"
        );
        assert_eq!(world.sent(&missed).await, i64::from(!stays));
        world.server.close().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_silence_ends_with_one_wake_for_each_channel() {
    let Some(world) = world().await else {
        return;
    };
    talkative(&world).await;
    world.browsers(&["mira"]).await;
    let open = rights::OpenDirect {
        users: vec![id("theo")],
        group: false,
    };
    let direct = world.run("mira", open).await.unwrap();
    let laptop = world.sits("mira").await;
    world.server.advance(1_000);
    let message = say(direct.as_str(), "are you there?", chat::Mentions::default());
    let asked = world.run("theo", message).await.unwrap().id;
    let mut last = asked.clone();
    for n in 0..5 {
        world.server.advance(10);
        last = world.posted(&format!("number {n}")).await;
    }
    assert!(world.woken_later().await.is_empty());
    world.server.advance(50_000);
    drop(laptop);
    world.until(MIRA_IS_OPEN, 0).await;
    world.until(WAITING, 2).await;
    assert_eq!(world.woken_after_silence().await, ["mira", "mira"]);
    let sent = [world.sent(&asked).await, world.sent(&last).await];
    assert_eq!(sent, [1, 1]);
    // Everything else waits in the app, and nothing comes later.
    assert!(world.woken_after_silence().await.is_empty());
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_large_broadcast_wakes_each_device_once_with_two_workers() {
    let Some(world) = world().await else {
        return;
    };
    // More than two pages, and some people have two devices.
    let state = &world.server.state;
    let mut ctx = Ctx::begin(state, None).await.unwrap();
    for n in 0..230 {
        let user = format!("u{n:03}");
        sqlx::query("INSERT INTO users (id, created_at) VALUES ($1, 1)")
            .bind(&user)
            .execute(ctx.db())
            .await
            .unwrap();
        sqlx::query("INSERT INTO members (user_id, joined_at) VALUES ($1, 9)")
            .bind(&user)
            .execute(ctx.db())
            .await
            .unwrap();
        for device in 0..=usize::from(n % 10 == 0) {
            let name = format!("{user}-{device}");
            let sealed = state
                .keys()
                .seal_string(
                    &super::devices::context(&name),
                    &format!("https://push.example.com/{name}"),
                )
                .unwrap();
            sqlx::query(
                "INSERT INTO devices (id, user_id, session_id, platform, kind, address,
                    address_hash, created_at, seen_at)
                 VALUES ($1, $2, $1, 'test', 'web', $3, sha256(convert_to($1, 'UTF8')), 1, $4)",
            )
            .bind(&name)
            .bind(&user)
            .bind(sealed)
            .bind(world.server.now())
            .execute(ctx.db())
            .await
            .unwrap();
        }
    }
    ctx.commit().await.unwrap();
    world.send(message("m1", everyone())).await;
    let worker = async || {
        // Two that find nothing at the same moment would stop too early.
        for _ in 0..200 {
            drain(state).await;
            if world
                .count("SELECT count(*) FROM notices WHERE NOT done")
                .await
                == 0
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the broadcast never ended");
    };
    tokio::join!(worker(), worker(), worker());
    let mut woken = world.services.take();
    assert_eq!(woken.len(), 253);
    woken.dedup();
    assert_eq!(woken.len(), 253);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_dies_repeats_nothing() {
    let Some(world) = world().await else {
        return;
    };
    world.browsers(&["mira", "theo"]).await;
    world.services.set("mira", Answer::Silent);
    world.services.set("theo", Answer::Silent);
    world.send(message("m1", members())).await;
    let state = world.server.state.clone();
    let first = tokio::spawn(async move {
        loop {
            if !run_next(&state).await.unwrap_or(true) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    });
    for _ in 0..400 {
        if world.services.seen.lock().unwrap().len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    first.abort();
    // Another worker takes the job over. The requests had left.
    world.server.advance(2 * MINUTE);
    drain(&world.server.state).await;
    assert_eq!(world.services.take(), ["mira", "theo"]);
    let open = "SELECT count(*) FROM notices WHERE NOT done";
    assert_eq!(world.count(open).await, 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_what_surely_failed_is_tried_again() {
    let Some(world) = world().await else {
        return;
    };
    world.browsers(&["mira", "theo", "zoe"]).await;
    world.services.set("mira", Answer::Status(503));
    world.services.set("theo", Answer::NotSent);
    world.services.set("zoe", Answer::Broken);
    let first = world.wakes(message("m1", members())).await;
    assert_eq!(first, ["mira", "theo", "zoe"]);
    // Not at once, but soon.
    drain(&world.server.state).await;
    assert!(world.services.take().is_empty());
    world.server.advance(3_000);
    drain(&world.server.state).await;
    assert_eq!(world.services.take(), ["mira", "theo"]);
    // Someone who lost access in between isn't tried again.
    let kick = rights::Kick { user: id("theo") };
    world.run("owner", kick).await.unwrap();
    world.services.set("mira", Answer::Status(201));
    world.server.advance(MINUTE);
    drain(&world.server.state).await;
    assert_eq!(world.services.take(), ["mira"]);
    world.server.advance(DAY / 2);
    drain(&world.server.state).await;
    assert!(world.services.take().is_empty());

    // It ends after a number of tries.
    world.services.set("mira", Answer::Status(503));
    world.services.set("zoe", Answer::Status(201));
    world.send(message("m2", members())).await;
    let mut tries = 0;
    for _ in 0..30 {
        drain(&world.server.state).await;
        let woken = world.services.take();
        tries += woken.iter().filter(|name| *name == "mira").count();
        world.server.advance(100 * MINUTE);
    }
    assert_eq!(tries, 12);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_address_that_is_gone_is_forgotten() {
    let Some(world) = world().await else {
        return;
    };
    world.browsers(&["mira", "theo"]).await;
    let android = |token: &str| PushTarget::Android {
        token: token.into(),
    };
    world.device("zoe", android("fcm-gone")).await;
    world.device("zoe", android("fcm-odd")).await;
    world.services.set("mira", Answer::Status(410));
    world.services.set("theo", Answer::Status(403));
    world.services.set("fcm-gone", Answer::Relayed(404));
    world.services.set("fcm-odd", Answer::Relayed(400));
    assert_eq!(world.wakes(message("m1", members())).await.len(), 4);
    // What is wrong with the server's own settings costs nobody their device.
    let again = world.wakes(message("m2", members())).await;
    assert_eq!(again, ["fcm-odd", "theo"]);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_ring_ends_with_its_call() {
    let Some(world) = world().await else {
        return;
    };
    let mira = world.device("mira", web("mira")).await;
    world.browsers(&["theo"]).await;
    world.send(ring(&["mira", "theo"])).await;
    // Theo answered on another device before anything left.
    let withdrawn = async |people: Option<&[Id]>| {
        let mut ctx = Ctx::begin(&world.server.state, None).await.unwrap();
        withdraw(&mut ctx, &[id("call-1")], people).await.unwrap();
        ctx.commit().await.unwrap();
    };
    withdrawn(Some(&[id("theo")])).await;
    drain(&world.server.state).await;
    let seen = std::mem::take(&mut *world.services.seen.lock().unwrap());
    assert_eq!(seen.len(), 1);
    assert_eq!(
        (seen[0].to.as_str(), &*seen[0].headers["ttl"]),
        ("mira", "60")
    );
    let asked = world.ask(&mira, GetWake { wake: None }).await.unwrap();
    let notice: String = sqlx::query_scalar("SELECT id FROM notices")
        .fetch_one(world.server.state.pool())
        .await
        .unwrap();
    let expected = Woken {
        wake: id(&notice),
        kind: NoticeKind::Ring,
        subject: id("call-1"),
        channel: Some(id("general")),
        at: world.server.now(),
    };
    assert_eq!(asked, Some(expected));
    withdrawn(None).await;
    assert_eq!(
        world.ask(&mira, GetWake { wake: None }).await.unwrap(),
        None
    );

    // A worker that comes too late lets it be.
    world.send(ring(&["mira"])).await;
    world.server.advance(MINUTE);
    drain(&world.server.state).await;
    assert!(world.services.take().is_empty());
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wake_tells_only_its_own_person_and_only_while_they_may_know() {
    let Some(world) = world().await else {
        return;
    };
    let mira = world.device("mira", web("mira")).await;
    let phone = PushTarget::Ios {
        token: "apns-1".into(),
    };
    let phone = world.device("mira", phone).await;
    let theo = world.device("theo", web("theo")).await;
    let to = Audience {
        people: vec![id("mira")],
        ..Audience::default()
    };
    world.wakes(message("m1", to)).await;
    let notice: String = sqlx::query_scalar("SELECT id FROM notices")
        .fetch_one(world.server.state.pool())
        .await
        .unwrap();
    let named = || GetWake {
        wake: Some(id(&notice)),
    };
    let found = world.ask(&phone, named()).await.unwrap().unwrap();
    assert_eq!((found.kind, found.subject), (NoticeKind::Message, id("m1")));
    assert_eq!(world.ask(&theo, named()).await.unwrap(), None);
    assert_eq!(
        world.ask(&theo, GetWake { wake: None }).await.unwrap(),
        None
    );
    assert!(
        world
            .ask(&mira, GetWake { wake: None })
            .await
            .unwrap()
            .is_some()
    );
    world
        .sql("UPDATE roles SET permissions = 1 WHERE id = 'everyone'")
        .await;
    assert_eq!(world.ask(&phone, named()).await.unwrap(), None);
    world.server.close().await;
}

async fn sign_out(world: &World, token: &str) {
    let reply = reqwest::Client::new()
        .post(format!(
            "http://{}{}",
            world.server.address,
            aulora_api::identity::path::SIGN_OUT
        ))
        .header("authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap();
    assert!(reply.status().is_success());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_old_notification_still_opens_the_right_place() {
    let Some(world) = world().await else {
        return;
    };
    let ios = || PushTarget::Ios {
        token: "apns-1".into(),
    };
    let phone = world.device("mira", ios()).await;
    let browser = world.device("mira", web("mira")).await;
    for subject in ["m1", "m2", "m3"] {
        world.wakes(message(subject, members())).await;
        world.server.advance(1_000);
    }
    let subject = async |token: &str, wake: Option<Id>| {
        let woken = world.ask(token, GetWake { wake }).await.unwrap();
        woken.map(|woken| (woken.wake, woken.subject.to_string()))
    };
    // The third push replaced the notification of the others in the browser.
    let (newest, third) = subject(&browser, None).await.unwrap();
    assert_eq!(third, "m3");
    // Its message is deleted, and the one before is still worth a look.
    let mut ctx = Ctx::begin(&world.server.state, None).await.unwrap();
    withdraw(&mut ctx, &[id("m3")], None).await.unwrap();
    ctx.commit().await.unwrap();
    assert_eq!(subject(&browser, Some(newest)).await, None);
    let (wake, second) = subject(&browser, None).await.unwrap();
    assert_eq!(second, "m2");

    // The phone was signed out, and someone taps the notification weeks later.
    sign_out(&world, &phone).await;
    world.server.advance(27 * DAY);
    drain(&world.server.state).await;
    let again = world.device("mira", ios()).await;
    let found = subject(&again, Some(wake.clone())).await;
    assert_eq!(found, Some((wake.clone(), "m2".into())));
    // Nothing woke the new session yet, and nobody else learns of it.
    assert_eq!(subject(&again, None).await, None);
    let (_, theo) = world.server.sign_in("theo").await;
    assert_eq!(subject(&theo, Some(wake)).await, None);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_belongs_to_one_session_and_ends_with_it() {
    let Some(world) = world().await else {
        return;
    };
    let mira = world.device("mira", web("shared")).await;
    let list = async |token: &str| world.ask(token, Devices {}).await.unwrap();
    let first = list(&mira).await;
    assert_eq!(first.len(), 1);
    assert!(first[0].current && first[0].push);
    // Again, as at every start of the app.
    world.server.advance(MINUTE);
    let (_, same) = world.register(&mira, web("shared")).await;
    let again = list(&mira).await;
    assert_eq!((again.len(), again[0].id.as_str()), (1, same.as_str()));
    assert_eq!(again[0].seen_at, world.server.now());
    assert_eq!(again[0].created_at, first[0].created_at);
    let stored: String = sqlx::query_scalar("SELECT address FROM devices")
        .fetch_one(world.server.state.pool())
        .await
        .unwrap();
    assert!(aulora_crypto::is_sealed(&stored));

    // Theo signs in on the same browser. Mira's news don't go there any more.
    let theo = world.device("theo", web("shared")).await;
    assert!(list(&mira).await.is_empty());
    assert_eq!(
        world.wakes(message("m1", naming(&["mira"]))).await,
        ["shared"]
    );
    let named = Audience {
        people: vec![id("mira")],
        ..Audience::default()
    };
    assert!(world.wakes(message("m2", named)).await.is_empty());

    let device = list(&theo).await.remove(0).id;
    let revoke = || RevokeDevice {
        device: device.clone(),
    };
    assert_eq!(code(world.run("mira", revoke()).await), Code::NotFound);
    world.run("theo", revoke()).await.unwrap();
    assert!(list(&theo).await.is_empty());

    // Signing out ends it, also in the middle of a delivery.
    assert_eq!(world.register(&theo, web("shared")).await.0, 200);
    world.send(message("m3", members())).await;
    sign_out(&world, &theo).await;
    drain(&world.server.state).await;
    assert!(world.services.take().is_empty());
    let open = "SELECT count(*) FROM notices WHERE NOT done";
    assert_eq!(world.count(open).await, 0);
    assert_eq!(world.register(&theo, web("shared")).await.0, 401);
    world.server.close().await;
}

/// Mira and Theo are both signed in on one phone. Returns their tokens.
async fn one_phone(world: &World, target: PushTarget) -> [String; 2] {
    let (_, mira) = world.server.sign_in("mira").await;
    let (_, theo) = world.server.sign_in("theo").await;
    let (_, first) = world.register(&mira, target.clone()).await;
    let (_, second) = world
        .register_beside(&theo, target.clone(), &[&first])
        .await;
    // As at every start of the app.
    let again = world.register_beside(&mira, target, &[&second]).await;
    assert_eq!(again, (200, first));
    [mira, theo]
}

#[tokio::test(flavor = "multi_thread")]
async fn two_accounts_on_one_phone_are_both_reached() {
    let Some(world) = world().await else {
        return;
    };
    let ios = PushTarget::Ios {
        token: "ios-shared".into(),
    };
    for (n, target) in [android("fcm-shared"), unified("shared"), ios]
        .into_iter()
        .enumerate()
    {
        let [mira, theo] = one_phone(&world, target).await;
        assert_eq!(world.count("SELECT count(*) FROM devices").await, 2);
        for name in ["mira", "theo"] {
            let own = only(&format!("{name}-{n}"), name);
            assert_eq!(world.wakes(own).await.len(), 1, "{name}");
        }
        // One message for both wakes the phone once, and it can ask for each of them.
        world.send(message(&format!("both-{n}"), members())).await;
        drain(&world.server.state).await;
        let seen = std::mem::take(&mut *world.services.seen.lock().unwrap());
        assert_eq!(seen.len(), 1);
        let body: Value = serde_json::from_slice(&seen[0].body).unwrap();
        let wake = Some(id(body["messageId"].as_str().unwrap()));
        for token in [&mira, &theo] {
            let ask = GetWake { wake: wake.clone() };
            let woken = world.ask(token, ask).await.unwrap().unwrap();
            assert_eq!(woken.subject, id(&format!("both-{n}")));
        }

        // One of them signs out, and the other goes on as before.
        sign_out(&world, &mira).await;
        assert!(world.wakes(only("gone", "mira")).await.is_empty());
        let both = message(&format!("later-{n}"), members());
        assert_eq!(world.wakes(both).await.len(), 1);
        sign_out(&world, &theo).await;
        assert_eq!(world.count("SELECT count(*) FROM devices").await, 0);
    }
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_has_left_a_phone_gets_nothing_there_any_more() {
    let Some(world) = world().await else {
        return;
    };
    let [_, theo] = one_phone(&world, android("fcm-shared")).await;
    // Mira signs out without a network, so nobody tells the server. Theo's app names itself
    // again, and doesn't name Mira.
    assert_eq!(world.register(&theo, android("fcm-shared")).await.0, 200);
    assert!(world.wakes(only("m1", "mira")).await.is_empty());
    assert_eq!(world.wakes(only("m2", "theo")).await, ["fcm-shared"]);
    // The phone goes to Zoe, and nothing for the others comes along.
    let zoe = world.device("zoe", android("fcm-shared")).await;
    assert!(world.wakes(only("m3", "theo")).await.is_empty());
    assert_eq!(world.wakes(message("m4", members())).await, ["fcm-shared"]);

    // A browser has only one account, whatever it says.
    let first = world.register(&zoe, web("shared")).await.1;
    let (_, mira) = world.server.sign_in("mira").await;
    let browser = world.register_beside(&mira, web("shared"), &[&first]).await;
    assert_eq!(browser.0, 200);
    assert_eq!(world.count("SELECT count(*) FROM devices").await, 1);
    let many: Vec<String> = (0..51).map(|n| format!("d{n}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let refused = world.register_beside(&mira, android("a"), &many).await;
    assert_eq!(refused.0, 400);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_try_and_the_end_of_an_address_count_for_every_account_on_a_phone() {
    let Some(world) = world().await else {
        return;
    };
    let [mira, _] = one_phone(&world, android("fcm-shared")).await;
    world.services.set("fcm-shared", Answer::Status(503));
    assert_eq!(world.wakes(message("m1", members())).await, ["fcm-shared"]);
    // Whoever signs out before the next try takes nobody else's wake along.
    sign_out(&world, &mira).await;
    world.services.set("fcm-shared", Answer::Status(202));
    world.server.advance(3_000);
    drain(&world.server.state).await;
    assert_eq!(world.services.take(), ["fcm-shared"]);

    // Google says that a phone is gone. Theo has another one.
    one_phone(&world, android("fcm-gone")).await;
    world.services.set("fcm-gone", Answer::Relayed(404));
    let woken = world.wakes(message("m2", members())).await;
    assert_eq!(woken, ["fcm-gone", "fcm-shared"]);
    assert_eq!(world.wakes(message("m3", members())).await, ["fcm-shared"]);
    assert_eq!(world.count("SELECT count(*) FROM devices").await, 1);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_with_accounts_on_two_pages_of_people_is_woken_once() {
    let Some(world) = world().await else {
        return;
    };
    one_phone(&world, android("fcm-shared")).await;
    // More people than fit on a page stand between Mira and Theo. Their phones are left alone.
    world
        .sql(
            "INSERT INTO users (id, created_at) SELECT 'n' || n, 1 FROM generate_series(100, 249) n;
             INSERT INTO members (user_id, joined_at)
                SELECT 'n' || n, 9 FROM generate_series(100, 249) n;
             INSERT INTO devices (id, user_id, session_id, platform, kind, address, address_hash,
                    created_at, seen_at, silent_until)
                SELECT 'n' || n, 'n' || n, 'n' || n, 'test', 'android', 'none',
                    sha256(convert_to('n' || n, 'UTF8')), 1, 9000000000000000, 9000000000000000
                FROM generate_series(100, 249) n",
        )
        .await;
    world.send(message("m1", everyone())).await;
    drain(&world.server.state).await;
    let mut woken = world.services.take();
    world.server.advance(2_000);
    drain(&world.server.state).await;
    woken.extend(world.services.take());
    assert_eq!(woken, ["fcm-shared"]);
    let sent = "SELECT count(*) FROM wakes WHERE state = 'sent'";
    assert_eq!(world.count(sent).await, 2);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_registrations_at_once_leave_one_device() {
    let Some(world) = world().await else {
        return;
    };
    let (_, mira) = world.server.sign_in("mira").await;
    let (_, theo) = world.server.sign_in("theo").await;
    let answers = tokio::join!(
        world.register(&mira, web("shared")),
        world.register(&mira, web("shared")),
        world.register(&theo, web("shared")),
        world.register(&theo, web("other")),
    );
    let answers = [answers.0.0, answers.1.0, answers.2.0, answers.3.0];
    assert_eq!(answers, [200; 4]);
    let shared = "SELECT count(*) - count(DISTINCT session_id) FROM devices";
    assert_eq!(world.count(shared).await, 0);
    assert!(world.count("SELECT count(*) FROM devices").await <= 2);
    let inside = PushTarget::Web {
        endpoint: "https://10.0.0.1/x".into(),
        keys: None,
    };
    assert_eq!(world.register(&mira, inside).await.0, 400);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_sweep_revives_and_forgets() {
    let Some(world) = world().await else {
        return;
    };
    world.browsers(&["mira"]).await;
    world.send(message("m1", members())).await;
    // The job gave up, for example because the database was away.
    world
        .sql("UPDATE jobs SET state = 'dead' WHERE kind = 'notifications.deliver'")
        .await;
    drain(&world.server.state).await;
    assert!(world.services.take().is_empty());
    world.server.advance(5 * MINUTE);
    drain(&world.server.state).await;
    assert_eq!(world.services.take(), ["mira"]);
    // A phone that was off can still get the wake, so it can still be asked about.
    world.server.advance(28 * DAY);
    drain(&world.server.state).await;
    assert_eq!(world.count("SELECT count(*) FROM notices").await, 1);
    world.server.advance(DAY);
    drain(&world.server.state).await;
    assert_eq!(world.count("SELECT count(*) FROM notices").await, 0);
    assert_eq!(world.count("SELECT count(*) FROM wakes").await, 0);
    assert_eq!(world.count("SELECT count(*) FROM devices").await, 1);
    world.server.advance(180 * DAY);
    drain(&world.server.state).await;
    assert_eq!(world.count("SELECT count(*) FROM devices").await, 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_any_way_to_wake_nothing_is_kept_or_promised() {
    let started = server_with(modules(), |settings| {
        settings.env = settings.env.with("UNIFIEDPUSH_ENABLED", "false");
    });
    let Some(server) = started.await else {
        return;
    };
    let mut ctx = Ctx::begin(&server.state, None).await.unwrap();
    notify(&mut ctx, &message("m1", Audience::default()))
        .await
        .unwrap();
    ctx.commit().await.unwrap();
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM notices")
        .fetch_one(server.state.pool())
        .await
        .unwrap();
    assert_eq!(kept, 0);
    let (caller, _) = server.sign_in("mira").await;
    let settings = query(&server.state, &caller, GetPushSettings::NAME, json!({}))
        .await
        .unwrap();
    let expected = json!({"webKey": null, "relay": false, "unifiedPush": false,
        "server": crate::support::ORIGIN});
    assert_eq!(settings, expected);
    server.close().await;
}

/// Boards had no notices in 1.x. What is meant for someone wakes them, and the
/// comments on a card that they follow stay quiet.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_wakes_whom_it_is_for_and_hardly_anyone_else() {
    const HOUR: i64 = 60 * MINUTE;
    let Some(world) = world().await else {
        return;
    };
    // They look at boards, edit cards and comment.
    let rights: i64 = (1 << 30) | (1 << 31) | (1 << 32);
    world
        .sql(&format!(
            "UPDATE roles SET permissions = permissions | {rights};
             UPDATE workspace SET settings = '{{\"addons\":[\"kanban\"]}}'"
        ))
        .await;
    world.browsers(&["owner", "mira", "theo", "zoe"]).await;
    let new = board::CreateBoard {
        name: "Launch".into(),
        private: true,
        members: vec![id("mira"), id("theo")],
    };
    let on = world.run("owner", new).await.unwrap();
    let new = board::CreateCard {
        board: on.clone(),
        column: "todo".into(),
        title: "Secret".into(),
        github_link: None,
    };
    let card = world.run("theo", new).await.unwrap();
    let woken = async || {
        drain(&world.server.state).await;
        world.services.take()
    };
    let nobody: [&str; 0] = [];
    let assign = |revision, users: &[&str]| board::UpdateCard {
        assignees: Some(users.iter().map(|user| id(user)).collect()),
        ..board::UpdateCard::new(card.clone(), revision)
    };
    let say = |mentions: &[&str]| board::AddComment {
        card: card.clone(),
        body: "Secret".into(),
        mentions: mentions.iter().map(|user| id(user)).collect(),
    };
    world
        .run("theo", assign(0, &["mira", "theo"]))
        .await
        .unwrap();
    assert_eq!(woken().await, ["mira"]);

    // One comment is heard, the next ones within the hour aren't. Another
    // person's hour is their own.
    world.run("theo", say(&[])).await.unwrap();
    assert_eq!(woken().await, ["mira"]);
    world.run("owner", say(&[])).await.unwrap();
    assert_eq!(woken().await, ["theo"]);
    world.run("owner", say(&[])).await.unwrap();
    assert_eq!(woken().await, nobody);
    // A mention doesn't wait, and nobody hears of a board that they can't see.
    world.run("owner", say(&["mira", "zoe"])).await.unwrap();
    assert_eq!(woken().await, ["mira"]);
    world.server.advance(HOUR);
    world.run("owner", say(&[])).await.unwrap();
    assert_eq!(woken().await, ["mira", "theo"]);

    // Do Not Disturb silences comments without any setting. So does the level
    // for mentions.
    let choice = people::Choice::Dnd;
    world
        .run("mira", people::SetStatus { choice })
        .await
        .unwrap();
    let level = SetLevel {
        channel: None,
        level: Some(Level::Mentions),
    };
    world.run("theo", level).await.unwrap();
    world.server.advance(HOUR);
    world.run("owner", say(&[])).await.unwrap();
    assert_eq!(woken().await, nobody);
    world.run("owner", say(&["mira", "theo"])).await.unwrap();
    assert_eq!(woken().await, ["mira", "theo"]);

    // What isn't true any more when the wake would leave doesn't wake.
    world.run("owner", say(&["mira", "theo"])).await.unwrap();
    let share = board::ShareBoard {
        board: on,
        revision: 0,
        private: true,
        members: vec![id("theo")],
    };
    world.run("owner", share).await.unwrap();
    assert_eq!(woken().await, ["theo"]);
    world.run("owner", say(&["theo"])).await.unwrap();
    world
        .run(
            "owner",
            board::DeleteCard {
                card: card.clone(),
                revision: None,
                changes: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(woken().await, nobody);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wake_about_a_card_opens_it_only_while_one_may_see_it() {
    let Some(world) = world().await else {
        return;
    };
    let rights: i64 = (1 << 30) | (1 << 31) | (1 << 32);
    world
        .sql(&format!(
            "UPDATE roles SET permissions = permissions | {rights};
             UPDATE workspace SET settings = '{{\"addons\":[\"kanban\"]}}'"
        ))
        .await;
    let token = world.device("mira", web("mira")).await;
    let new = board::CreateBoard {
        name: "Launch".into(),
        private: true,
        members: vec![id("mira")],
    };
    let on = world.run("owner", new).await.unwrap();
    let new = board::CreateCard {
        board: on.clone(),
        column: "todo".into(),
        title: "x".into(),
        github_link: None,
    };
    let card = world.run("owner", new).await.unwrap();
    let assign = board::UpdateCard {
        assignees: Some(vec![id("mira")]),
        ..board::UpdateCard::new(card.clone(), 0)
    };
    world.run("owner", assign).await.unwrap();
    drain(&world.server.state).await;
    let ask = async || world.ask(&token, GetWake { wake: None }).await.unwrap();
    let woken = ask().await.unwrap();
    assert_eq!((woken.kind, woken.subject), (NoticeKind::Card, card));
    let share = board::ShareBoard {
        board: on,
        revision: 0,
        private: true,
        members: vec![],
    };
    world.run("owner", share).await.unwrap();
    assert_eq!(ask().await, None);
    world.server.close().await;
}

/// Mira and theo have a private board with one card, and nobody else sees it.
async fn with_a_card(world: &World) -> (Id, Id) {
    let rights: i64 = (1 << 30) | (1 << 31) | (1 << 32);
    world
        .sql(&format!(
            "UPDATE roles SET permissions = permissions | {rights};
             UPDATE workspace SET settings = '{{\"addons\":[\"kanban\"]}}'"
        ))
        .await;
    let new = board::CreateBoard {
        name: "Launch".into(),
        private: true,
        members: vec![id("mira"), id("theo")],
    };
    let on = world.run("owner", new).await.unwrap();
    let new = board::CreateCard {
        board: on.clone(),
        column: "todo".into(),
        title: "Secret".into(),
        github_link: None,
    };
    let card = world.run("owner", new).await.unwrap();
    (on, card)
}

fn comment(card: &Id, mentions: &[&str]) -> board::AddComment {
    board::AddComment {
        card: card.clone(),
        body: "Secret".into(),
        mentions: mentions.iter().map(|user| id(user)).collect(),
    }
}

impl World {
    async fn list(&self, token: &str) -> Vec<Waits> {
        self.ask(token, GetForYou {}).await.unwrap().entries
    }

    /// What someone did to each thing, and whether it was seen.
    async fn deeds(&self, token: &str) -> Vec<(Deed, bool)> {
        let all = self.list(token).await.into_iter();
        all.map(|entry| (entry.deed, entry.seen)).collect()
    }
}

/// It works without any push settings, and without a device that can be woken.
#[tokio::test(flavor = "multi_thread")]
async fn what_waits_is_the_same_on_every_device() {
    let Some(world) = world().await else {
        return;
    };
    let (_, card) = with_a_card(&world).await;
    let (_, phone) = world.server.sign_in("mira").await;
    let (_, laptop) = world.server.sign_in("mira").await;
    assert!(world.list(&phone).await.is_empty());
    world
        .run("owner", comment(&card, &["mira", "zoe"]))
        .await
        .unwrap();
    for token in [&phone, &laptop] {
        let all = world.list(token).await;
        assert_eq!(all.len(), 1);
        assert_eq!(
            (all[0].kind, all[0].deed),
            (NoticeKind::Card, Deed::Mentioned)
        );
        assert_eq!((&all[0].subject, &all[0].by), (&card, &Some(id("owner"))));
        assert!(!all[0].seen);
    }
    // Whoever did it hasn't it on their own list, and neither has who can't see the board.
    for user in ["owner", "zoe"] {
        let (_, token) = world.server.sign_in(user).await;
        assert!(world.list(&token).await.is_empty(), "{user}");
    }

    // Seen on one device is seen on the other. Something new came while it was on the way.
    let first = world.list(&phone).await.remove(0);
    let see = |entries, until| SeeForYou { entries, until };
    world.server.advance(1);
    world.run("owner", comment(&card, &["mira"])).await.unwrap();
    let late = see(Some(vec![first.id.clone()]), first.at);
    world.run("mira", late).await.unwrap();
    assert_eq!(world.deeds(&laptop).await, [(Deed::Mentioned, false)]);
    let again = world.list(&phone).await.remove(0);
    assert_eq!(again.id, first.id, "one entry for one card");
    let now = see(Some(vec![again.id.clone()]), again.at);
    world.run("mira", now).await.unwrap();
    assert_eq!(world.deeds(&laptop).await, [(Deed::Mentioned, true)]);

    // All of them, up to a time.
    world.server.advance(1);
    world.run("owner", comment(&card, &["mira"])).await.unwrap();
    world.run("mira", see(None, again.at)).await.unwrap();
    assert_eq!(world.deeds(&phone).await, [(Deed::Mentioned, false)]);
    world.run("mira", see(None, again.at + 1)).await.unwrap();
    assert_eq!(world.deeds(&phone).await, [(Deed::Mentioned, true)]);
    // Nobody marks what is another person's.
    world.server.advance(1);
    world.run("owner", comment(&card, &["mira"])).await.unwrap();
    let foreign = see(Some(vec![again.id.clone()]), i64::MAX);
    world.run("theo", foreign).await.unwrap();
    assert_eq!(world.deeds(&phone).await, [(Deed::Mentioned, false)]);
    let many = see(Some(vec![again.id; MAX_FOR_YOU + 1]), 1);
    assert_eq!(code(world.run("mira", many).await), Code::Invalid);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_of_one_person_in_one_place_are_one_entry() {
    let Some(world) = world().await else {
        return;
    };
    let (_, token) = world.server.sign_in("mira").await;
    let missed = async |call: &str, by: &str, channel: &str| {
        world.server.advance(1);
        let mut ctx = Ctx::begin(&world.server.state, None).await.unwrap();
        let entry = super::Entry {
            kind: NoticeKind::MissedCall,
            subject: &id(call),
            channel: Some(&id(channel)),
            deed: Deed::Missed,
            by: Some(&id(by)),
        };
        super::wait_for(&mut ctx, &entry, &[id("mira")])
            .await
            .unwrap();
        ctx.commit().await.unwrap();
    };
    let calls = async || {
        let all = world.list(&token).await.into_iter();
        all.map(|one| (one.subject.to_string(), one.count, one.seen))
            .collect::<Vec<_>>()
    };
    let is = |call: &str, count: u32, seen: bool| (call.to_owned(), count, seen);
    for call in ["call-1", "call-2", "call-3"] {
        missed(call, "theo", "general").await;
    }
    // It is told of once more, and is still the same call.
    missed("call-3", "theo", "general").await;
    let first = world.list(&token).await.remove(0).id;
    missed("call-4", "zoe", "general").await;
    missed("call-5", "theo", "vault").await;
    let expected = [
        is("call-5", 1, false),
        is("call-4", 1, false),
        is("call-3", 3, false),
    ];
    assert_eq!(calls().await, expected);
    // It counts from the last time that she looked.
    let see = SeeForYou {
        entries: None,
        until: world.server.now(),
    };
    world.run("mira", see).await.unwrap();
    missed("call-6", "theo", "general").await;
    let expected = [
        is("call-6", 1, false),
        is("call-5", 1, true),
        is("call-4", 1, true),
    ];
    assert_eq!(calls().await, expected);
    assert_eq!(world.list(&token).await[0].id, first);
    // Nobody can call back who has no account any more.
    let mut ctx = Ctx::begin(&world.server.state, None).await.unwrap();
    ctx.account_ended(&id("theo")).await.unwrap();
    ctx.commit().await.unwrap();
    assert_eq!(calls().await, [is("call-4", 1, true)]);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_list_has_only_what_someone_may_see_now() {
    let Some(world) = world().await else {
        return;
    };
    let (on, card) = with_a_card(&world).await;
    let (_, token) = world.server.sign_in("mira").await;
    world.run("owner", comment(&card, &["mira"])).await.unwrap();
    // A call that she missed, in a channel that is private.
    let call = async |channel: &str| {
        let mut ctx = Ctx::begin(&world.server.state, None).await.unwrap();
        let entry = super::Entry {
            kind: NoticeKind::MissedCall,
            subject: &id("call-1"),
            channel: Some(&id(channel)),
            deed: Deed::Missed,
            by: Some(&id("theo")),
        };
        let people = [id("mira"), id("theo"), id("nobody")];
        super::wait_for(&mut ctx, &entry, &people).await.unwrap();
        ctx.commit().await.unwrap();
    };
    world.server.advance(1);
    call("vault").await;
    let both = [(Deed::Missed, false), (Deed::Mentioned, false)];
    assert_eq!(world.deeds(&token).await, both);

    // First she leaves the channel, and then she loses the board.
    let mut socket = world.server.connect(&token).await;
    let stream = "for_you:mira".to_owned();
    let subscribe = Client::Subscribe {
        stream: stream.clone(),
        cursor: None,
    };
    socket.send(&subscribe).await;
    let Some(Server::Snapshot { data, .. }) = socket.next().await else {
        panic!("no snapshot");
    };
    assert_eq!(data["entries"].as_array().unwrap().len(), 2);
    assert!(matches!(socket.next().await, Some(Server::Ready { .. })));
    let leave = rights::LeaveChannel {
        channel: id("vault"),
    };
    world.run("mira", leave).await.unwrap();
    assert_eq!(world.deeds(&token).await, [(Deed::Mentioned, false)]);
    let share = |members| board::ShareBoard {
        board: on.clone(),
        revision: 0,
        private: true,
        members,
    };
    world.run("owner", share(vec![id("theo")])).await.unwrap();
    assert!(world.list(&token).await.is_empty());
    // Her open list hears of it at once.
    let empty = json!({"entries": []});
    loop {
        match socket.next().await {
            Some(Server::Event { kind, data, .. })
                if kind == "list" && data == Some(empty.clone()) =>
            {
                break;
            }
            Some(_) => {}
            None => panic!("the list never became empty"),
        }
    }

    // Another person's list isn't there, whoever asks.
    let foreign = Client::Subscribe {
        stream: "for_you:theo".into(),
        cursor: None,
    };
    socket.send(&foreign).await;
    loop {
        match socket.next().await {
            Some(Server::Closed { stream, error }) if stream == "for_you:theo" => {
                assert_eq!(error.code, Code::NotFound);
                break;
            }
            Some(Server::Snapshot { stream, .. }) => panic!("{stream}"),
            Some(_) => {}
            None => panic!("no answer"),
        }
    }
    // Whoever isn't in the workspace has no list.
    let (_, stranger) = world.server.sign_in("stranger").await;
    assert!(world.ask(&stranger, GetForYou {}).await.is_err());
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_arrives_alone_and_a_deleted_card_goes() {
    let Some(world) = world().await else {
        return;
    };
    let (_, card) = with_a_card(&world).await;
    let (_, token) = world.server.sign_in("mira").await;
    let mut socket = world.server.connect(&token).await;
    let subscribe = Client::Subscribe {
        stream: "for_you:mira".into(),
        cursor: None,
    };
    socket.send(&subscribe).await;
    let mut event = async || loop {
        match socket.next().await {
            Some(Server::Event { kind, data, .. }) => break (kind, data.unwrap()),
            Some(_) => {}
            None => panic!("the connection ended"),
        }
    };
    world.run("owner", comment(&card, &["mira"])).await.unwrap();
    let (kind, data) = event().await;
    assert_eq!(kind, "entry");
    let change: WaitsChange = serde_json::from_value(data).unwrap();
    let entry = change.entry.unwrap();
    assert_eq!((&entry.subject, entry.seen), (&card, false));
    // The title is the board's to tell.
    assert!(!serde_json::to_string(&entry).unwrap().contains("Secret"));
    let see = SeeForYou {
        entries: None,
        until: entry.at,
    };
    world.run("mira", see).await.unwrap();
    let (kind, data) = event().await;
    assert_eq!((kind.as_str(), &data["until"]), ("seen", &json!(entry.at)));
    world
        .run(
            "owner",
            board::DeleteCard {
                card,
                revision: None,
                changes: None,
            },
        )
        .await
        .unwrap();
    let (kind, data) = event().await;
    assert_eq!(kind, "entry");
    let change: WaitsChange = serde_json::from_value(data).unwrap();
    assert_eq!((change.id, change.entry), (entry.id, None));
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_list_keeps_the_newest_and_not_forever() {
    let Some(world) = world().await else {
        return;
    };
    let now = world.server.now();
    let fill = |user: &str, count: usize| {
        format!(
            "INSERT INTO for_you (id, user_id, kind, subject, channel_id, deed, actor, at)
             SELECT '{user}-' || n, '{user}', 'missed_call', 'call-' || n, 'general', 'missed',
                'caller-' || n, {now} + n FROM generate_series(1, {count}) n"
        )
    };
    let most = MAX_FOR_YOU;
    world.sql(&fill("mira", most + 3)).await;
    world.sql(&fill("theo", 2)).await;
    let (_, token) = world.server.sign_in("mira").await;
    assert_eq!(world.list(&token).await.len(), most);
    let count = async |user: &str| {
        let sql = format!("SELECT count(*) FROM for_you WHERE user_id = '{user}'");
        world.count(&sql).await
    };
    world.server.advance(60 * MINUTE);
    drain(&world.server.state).await;
    assert_eq!((count("mira").await, count("theo").await), (most as i64, 2));
    // The oldest went.
    let gone = "SELECT count(*) FROM for_you WHERE id IN ('mira-1', 'mira-3')";
    assert_eq!(world.count(gone).await, 0);
    world.server.advance(90 * DAY);
    let (_, token) = world.server.sign_in("mira").await;
    assert!(world.list(&token).await.is_empty());
    drain(&world.server.state).await;
    assert_eq!((count("mira").await, count("theo").await), (0, 0));
    world.server.close().await;
}

fn say(channel: &str, body: &str, mentions: chat::Mentions) -> chat::SendMessage {
    chat::SendMessage {
        channel: id(channel),
        body: body.into(),
        thread: None,
        reply_to: None,
        attachments: vec![],
        mentions,
    }
}

/// Lets everyone write, mention everybody and call.
async fn talkative(world: &World) {
    use rights::Permission::{
        Connect, CreateThreads, MentionEveryone, PinMessages, ReadHistory, SendInThreads,
        SendMessages, Speak, ViewChannel,
    };
    let bits = rights::Permissions::of(&[
        ViewChannel,
        ReadHistory,
        SendMessages,
        CreateThreads,
        SendInThreads,
        MentionEveryone,
        PinMessages,
        Connect,
        Speak,
    ])
    .bits();
    let sql = format!("UPDATE roles SET permissions = {bits} WHERE id = 'everyone'");
    world.sql(&sql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_real_message_wakes_and_a_deleted_one_does_not() {
    let Some(world) = world().await else {
        return;
    };
    talkative(&world).await;
    world.browsers(&["mira", "theo", "zoe", "ada"]).await;
    let woken = async || {
        drain(&world.server.state).await;
        world.services.take()
    };
    let nobody = chat::Mentions::default;
    let sent = world.run("mira", say("general", "hello", nobody())).await;
    let first = sent.unwrap().id;
    assert_eq!(woken().await, ["theo", "zoe"]);
    let named = chat::Mentions {
        users: vec![id("ada")],
        ..nobody()
    };
    world
        .run("mira", say("general", "@ada", named))
        .await
        .unwrap();
    assert_eq!(woken().await, ["ada", "theo", "zoe"]);
    let called = chat::Mentions {
        everyone: true,
        ..nobody()
    };
    // Only if the text really says it, which chat decides.
    world
        .run("mira", say("general", "hi", called.clone()))
        .await
        .unwrap();
    assert_eq!(woken().await, ["theo", "zoe"]);
    world
        .run("mira", say("general", "@everyone", called))
        .await
        .unwrap();
    assert_eq!(woken().await, ["ada", "theo", "zoe"]);
    let reply = chat::SendMessage {
        thread: Some(first.clone()),
        ..say("general", "a reply", nobody())
    };
    world.run("theo", reply).await.unwrap();
    // Mira began the thread. Zoe doesn't follow it, and hears only of what is in the channel.
    assert_eq!(woken().await, ["mira"]);
    // The line about a pin and an edit are quiet.
    let pin = chat::Pin {
        message: first.clone(),
        pinned: true,
    };
    world.run("mira", pin).await.unwrap();
    let edit = chat::Edit {
        message: first,
        body: "hello again".into(),
    };
    world.run("mira", edit).await.unwrap();
    assert!(woken().await.is_empty());
    let sent = world.run("mira", say("general", "oops", nobody())).await;
    let message = sent.unwrap().id;
    world.run("mira", chat::Delete { message }).await.unwrap();
    assert!(woken().await.is_empty());
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_real_call_rings_and_is_missed() {
    let Some(world) = world().await else {
        return;
    };
    talkative(&world).await;
    let theo = world.device("theo", web("theo")).await;
    world.browsers(&["mira", "zoe"]).await;
    let open = rights::OpenDirect {
        users: vec![id("theo"), id("zoe")],
        group: true,
    };
    let channel = world.run("mira", open).await.unwrap();
    let start = calls::StartCall {
        channel: channel.clone(),
        kind: calls::CallKind::Voice,
        ring: None,
        client: id("client-1"),
        takeover: false,
        decodes: vec![],
    };
    let about = async || {
        let woken = world.ask(&theo, GetWake { wake: None }).await.unwrap();
        woken.map(|woken| (woken.kind, woken.subject, woken.channel))
    };
    let calls::Entry::Joined { call, .. } = world.run("mira", start).await.unwrap() else {
        panic!("nothing keeps her from calling");
    };
    let call = call.id;
    // Zoe declines before anything has left.
    world
        .run("zoe", calls::DeclineCall { call: call.clone() })
        .await
        .unwrap();
    drain(&world.server.state).await;
    assert_eq!(world.services.take(), ["theo"]);
    let ringing = (NoticeKind::Ring, call.clone(), Some(channel.clone()));
    assert_eq!(about().await, Some(ringing));
    world
        .run("mira", calls::EndCall { call: call.clone() })
        .await
        .unwrap();
    drain(&world.server.state).await;
    // Whoever declined didn't miss it.
    assert_eq!(world.services.take(), ["theo"]);
    let missed = (NoticeKind::MissedCall, call, Some(channel.clone()));
    assert_eq!(about().await, Some(missed));
    assert_eq!(world.deeds(&theo).await, [(Deed::Missed, false)]);
    let (_, zoe) = world.server.sign_in("zoe").await;
    assert!(world.list(&zoe).await.is_empty());
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_wants_all_messages_of_a_channel_hears_of_its_replies_too() {
    let Some(world) = world().await else {
        return;
    };
    talkative(&world).await;
    world.browsers(&["mira", "theo", "zoe"]).await;
    let post = say("general", "root", chat::Mentions::default());
    let thread = world.run("mira", post).await.unwrap().id;
    drain(&world.server.state).await;
    world.services.take();
    let woken = async || {
        let reply = chat::SendMessage {
            thread: Some(thread.clone()),
            ..say("general", "a reply", chat::Mentions::default())
        };
        world.run("theo", reply).await.unwrap();
        drain(&world.server.state).await;
        world.services.take()
    };
    let level = async |channel: Option<&str>, level: Option<Level>| {
        let channel = channel.map(id);
        let set = SetLevel { channel, level };
        world.run("zoe", set).await.unwrap();
    };
    // What applies everywhere isn't a choice for this channel.
    level(None, Some(Level::All)).await;
    assert_eq!(woken().await, ["mira"]);
    level(Some("general"), Some(Level::All)).await;
    assert_eq!(woken().await, ["mira", "zoe"]);
    // Of this one thread she has had enough.
    let leave = chat::FollowThread {
        thread: thread.clone(),
        following: false,
    };
    world.run("zoe", leave).await.unwrap();
    assert_eq!(woken().await, ["mira"]);
    let back = chat::FollowThread {
        thread: thread.clone(),
        following: true,
    };
    world.run("zoe", back).await.unwrap();
    level(Some("general"), Some(Level::Mentions)).await;
    assert_eq!(woken().await, ["mira"]);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_wants_everything_of_a_channel_joins_it_with_that() {
    let Some(world) = world().await else {
        return;
    };
    world.browsers(&["ada", "theo"]).await;
    let level = |channel: &str, level| SetLevel {
        channel: Some(id(channel)),
        level,
    };
    let plain = || message("plain", members());
    let inside = async |user: &str, channel: &str| {
        let sql = format!(
            "SELECT count(*) FROM channel_members WHERE user_id = '{user}'
             AND channel_id = '{channel}'"
        );
        world.count(&sql).await
    };
    // Ada sees the channel and isn't in it. Less than everything needs no joining.
    world
        .run("ada", level("general", Some(Level::Mentions)))
        .await
        .unwrap();
    assert_eq!(inside("ada", "general").await, 0);
    assert_eq!(world.wakes(plain()).await, ["theo"]);
    world
        .run("ada", level("general", Some(Level::All)))
        .await
        .unwrap();
    assert_eq!(inside("ada", "general").await, 1);
    assert_eq!(world.wakes(plain()).await, ["ada", "theo"]);

    // Leaving takes it back, so nobody is shown a choice that does nothing.
    let chosen = async |user: &str, channel: &str| {
        let sql = format!(
            "SELECT count(*) FROM notification_preferences WHERE user_id = '{user}'
             AND channel_id = '{channel}' AND level IS NOT NULL"
        );
        world.count(&sql).await
    };
    let leave = |channel: &str| rights::LeaveChannel {
        channel: id(channel),
    };
    world.run("ada", leave("general")).await.unwrap();
    assert_eq!(chosen("ada", "general").await, 0);
    assert_eq!(world.wakes(plain()).await, ["theo"]);
    // But it makes nothing louder.
    world
        .run("theo", level("general", Some(Level::Nothing)))
        .await
        .unwrap();
    world.run("theo", leave("general")).await.unwrap();
    assert_eq!(chosen("theo", "general").await, 1);

    // Somebody in a timeout can't join, so nothing of the choice stays either.
    let until = world.server.now() + MINUTE;
    let sql = format!("UPDATE members SET timeout_until = {until} WHERE user_id = 'theo'");
    world.sql(&sql).await;
    let refused = world.run("theo", level("side", Some(Level::All))).await;
    assert_eq!(code(refused), Code::Denied);
    assert_eq!(inside("theo", "side").await, 0);
    assert_eq!(chosen("theo", "side").await, 0);
    // Where they are already, they choose as before.
    world
        .run("theo", level("vault", Some(Level::All)))
        .await
        .unwrap();
    // Whoever is taken out of the workspace begins anew when they come back.
    let kick = rights::Kick { user: id("theo") };
    world.run("owner", kick).await.unwrap();
    assert_eq!(chosen("theo", "vault").await, 0);
    assert_eq!(chosen("theo", "general").await, 1);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_followed_thread_needs_no_joined_channel() {
    let Some(world) = world().await else {
        return;
    };
    talkative(&world).await;
    world.browsers(&["ada"]).await;
    let root = say("general", "root", chat::Mentions::default());
    let thread = world.run("mira", root).await.unwrap().id;
    let woken = async |thread: Option<&Id>| {
        let message = chat::SendMessage {
            thread: thread.cloned(),
            ..say("general", "more", chat::Mentions::default())
        };
        world.run("theo", message).await.unwrap();
        drain(&world.server.state).await;
        world.services.take()
    };
    let follow = async |following: bool| {
        let follow = chat::FollowThread {
            thread: thread.clone(),
            following,
        };
        world.run("ada", follow).await.unwrap();
    };
    assert!(woken(Some(&thread)).await.is_empty());
    follow(true).await;
    assert_eq!(woken(Some(&thread)).await, ["ada"]);
    // It is for this thread, and the channel around it stays quiet.
    assert!(woken(None).await.is_empty());
    follow(false).await;
    assert!(woken(Some(&thread)).await.is_empty());
    // Following isn't being in it. So whoever can't read the channel any more hears nothing of
    // its threads either, and goes on where they were once they can.
    follow(true).await;
    let private = |private: bool| rights::SetPrivate {
        channel: id("general"),
        private,
        members: vec![],
    };
    world.run("owner", private(true)).await.unwrap();
    assert!(woken(Some(&thread)).await.is_empty());
    world.run("owner", private(false)).await.unwrap();
    assert_eq!(woken(Some(&thread)).await, ["ada"]);
    world.server.close().await;
}

/// Who hears of which message. The clients' test has the same table, so that a phone in a pocket
/// and an open app agree.
const HEARD: &str = include_str!("../../../crates/api/fixtures/heard.json");

#[tokio::test(flavor = "multi_thread")]
async fn a_message_wakes_as_the_table_says() {
    let Some(world) = world().await else {
        return;
    };
    talkative(&world).await;
    world.browsers(&["mira"]).await;
    let open = |users: &[&str], group| rights::OpenDirect {
        users: users.iter().map(|user| id(user)).collect(),
        group,
    };
    let dm = world.run("mira", open(&["theo"], false)).await.unwrap();
    let group = open(&["theo", "zoe"], true);
    let group = world.run("mira", group).await.unwrap();
    let rows: Vec<Value> = serde_json::from_str(HEARD).unwrap();
    for row in rows {
        // So that no limit is in the way of so many choices.
        world.server.advance(MINUTE);
        let place = match row["where"].as_str().unwrap() {
            "dm" => dm.clone(),
            "group" => group.clone(),
            _ => id("general"),
        };
        let level = |channel, level: &Value| SetLevel {
            channel,
            level: serde_json::from_value(level.clone()).unwrap(),
        };
        let everywhere = level(None, &row["everywhere"]);
        world.run("mira", everywhere).await.unwrap();
        let here = level(Some(place.clone()), &row["here"]);
        world.run("mira", here).await.unwrap();
        let mute = SetMute {
            channel: Some(place.clone()),
            mute: (row["muted"] == true).then_some(Mute::Forever),
        };
        world.run("mira", mute).await.unwrap();
        let dnd: Option<Dnd> = serde_json::from_value(row["dnd"].clone()).unwrap();
        let choice = match dnd {
            Some(_) => people::Choice::Dnd,
            None => people::Choice::Automatic,
        };
        let status = people::SetStatus { choice };
        world.run("mira", status).await.unwrap();
        let silences = dnd.unwrap_or_default();
        world.run("mira", SetDnd { silences }).await.unwrap();

        let say = |mentions| say(place.as_str(), "hi", mentions);
        let mut message = say(chat::Mentions::default());
        if row["named"] == true {
            message.mentions.users = vec![id("mira")];
        }
        if row["thread"] == true {
            // Whoever began it follows it.
            let root = world.run("mira", say(chat::Mentions::default())).await;
            message.thread = Some(root.unwrap().id);
        }
        world.run("theo", message).await.unwrap();
        drain(&world.server.state).await;
        let heard: &[&str] = if row["heard"] == true { &["mira"] } else { &[] };
        assert_eq!(world.services.take(), heard, "{row}");

        // The next one begins without what was chosen for this place.
        let own = level(Some(place.clone()), &Value::Null);
        world.run("mira", own).await.unwrap();
        let mute = SetMute {
            channel: Some(place),
            mute: None,
        };
        world.run("mira", mute).await.unwrap();
    }
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reply_wakes_whom_it_names_and_whoever_follows_the_thread() {
    let Some(world) = world().await else {
        return;
    };
    talkative(&world).await;
    world
        .sql(
            "INSERT INTO roles (id, name, position, permissions, mentionable)
                VALUES ('crew', 'crew', 1, 0, true);
             INSERT INTO member_roles VALUES ('zoe', 'crew');",
        )
        .await;
    world.browsers(&["mira", "theo", "zoe"]).await;
    let nobody = chat::Mentions::default;
    let root = world.run("mira", say("general", "root", nobody())).await;
    let thread = root.unwrap().id;
    drain(&world.server.state).await;
    world.services.take();
    let reply = async |mentions: chat::Mentions| {
        let reply = chat::SendMessage {
            thread: Some(thread.clone()),
            ..say("general", "a reply", mentions)
        };
        world.run("theo", reply).await.unwrap();
    };
    let woken = async || {
        drain(&world.server.state).await;
        world.services.take()
    };
    let follow = async |following: bool| {
        let follow = chat::FollowThread {
            thread: thread.clone(),
            following,
        };
        world.run("zoe", follow).await.unwrap();
    };
    // Mira began it. Zoe has only joined the channel, and hears of its other messages.
    reply(nobody()).await;
    assert_eq!(woken().await, ["mira"]);
    follow(true).await;
    reply(nobody()).await;
    assert_eq!(woken().await, ["mira", "zoe"]);
    // It counts what she chose when the wake would leave.
    reply(nobody()).await;
    follow(false).await;
    assert_eq!(woken().await, ["mira"]);
    // Calling the whole channel isn't calling her.
    let channel = chat::Mentions {
        channels: vec![id("general")],
        ..nobody()
    };
    reply(channel).await;
    assert_eq!(woken().await, ["mira"]);
    // The rest of the channel goes on as before.
    let other = say("general", "something else", nobody());
    world.run("theo", other).await.unwrap();
    assert_eq!(woken().await, ["mira", "zoe"]);
    let by_name = chat::Mentions {
        users: vec![id("zoe")],
        ..nobody()
    };
    let by_role = chat::Mentions {
        roles: vec![id("crew")],
        ..nobody()
    };
    for mentions in [by_name, by_role] {
        reply(mentions).await;
        assert_eq!(woken().await, ["mira", "zoe"]);
        follow(false).await;
        reply(nobody()).await;
        assert_eq!(woken().await, ["mira"]);
    }
    follow(true).await;
    reply(nobody()).await;
    assert_eq!(woken().await, ["mira", "zoe"]);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_that_an_owner_changes_counts_from_the_next_wake() {
    let Some(world) = world().await else {
        return;
    };
    let ios = PushTarget::Ios {
        token: "apns-1".into(),
    };
    let phone = world.device("mira", ios).await;
    let deployed = [(RELAY.to_owned(), "Bearer synthetic".to_owned())];
    let owned = [(format!("{OTHER}/v1/wake"), "Bearer owner-token".to_owned())];
    world.services.set("apns-1", Answer::Status(503));
    world.send(message("m1", members())).await;
    drain(&world.server.state).await;
    assert_eq!(world.relayed(), deployed);

    // The wake is still waiting for its second try. Another process makes it.
    world.services.set("apns-1", Answer::Status(202));
    let set = json!([
        ["PUSH_RELAY_URL", OTHER],
        ["PUSH_RELAY_TOKEN", "owner-token"],
        ["AULORA_SERVER_ID", "server-2"],
    ]);
    world.settings(set, json!([])).await;
    let settings = world.server.state.settings().clone();
    let pool = world.server.state.pool().clone();
    let (_, other) = crate::start(pool, settings, modules()).await.unwrap();
    world.server.advance(3_000);
    drain(&other).await;
    assert_eq!(world.relayed(), owned);
    let told = world.ask(&phone, GetPushSettings {}).await.unwrap();
    assert_eq!((told.relay, told.server.as_str()), (true, "server-2"));

    // Turned off, also for what is on its way.
    world.send(message("m2", members())).await;
    let off = json!([["PUSH_RELAY_ENABLED", "false"]]);
    world.settings(off, json!([])).await;
    drain(&world.server.state).await;
    assert!(world.relayed().is_empty());
    let told = world.ask(&phone, GetPushSettings {}).await.unwrap();
    assert!(!told.relay && told.web_key.is_some());

    // Back to what the deployment says.
    let all = json!([
        "PUSH_RELAY_ENABLED",
        "PUSH_RELAY_URL",
        "PUSH_RELAY_TOKEN",
        "AULORA_SERVER_ID"
    ]);
    world.settings(json!([]), all).await;
    world.send(message("m3", members())).await;
    drain(&world.server.state).await;
    assert_eq!(world.relayed(), deployed);
    world.server.close().await;
}

/// Each silent push since the last time: to whom, and its kind. The other wakes are left out.
fn hushed(world: &World) -> Vec<(String, String)> {
    let seen = std::mem::take(&mut *world.services.seen.lock().unwrap());
    let kinds = seen.into_iter().filter_map(|seen| {
        let body: Value = serde_json::from_slice(&seen.body).ok()?;
        let kind = body["kind"].as_str()?.to_owned();
        assert_eq!(body["channelId"], "-");
        if seen.url.ends_with("/v1/wake") {
            // The relay refuses these kinds from an older server.
            assert_eq!(body["v"], 2);
        }
        (kind == "seen" || kind == "ended").then_some((seen.to, kind))
    });
    let mut kinds: Vec<_> = kinds.collect();
    kinds.sort();
    kinds
}

fn android(token: &str) -> PushTarget {
    PushTarget::Android {
        token: token.into(),
    }
}

fn unified(name: &str) -> PushTarget {
    PushTarget::UnifiedPush {
        endpoint: format!("https://push.example.com/{name}"),
        keys: None,
    }
}

fn silent(to: &str, kind: &str) -> (String, String) {
    (to.into(), kind.into())
}

impl World {
    /// Theo writes this into `general`, and every wake leaves.
    async fn posted(&self, body: &str) -> Id {
        let post = say("general", body, chat::Mentions::default());
        let sent = self.run("theo", post).await.unwrap().id;
        drain(&self.server.state).await;
        sent
    }

    /// The owner of this token has read everything in `general`.
    async fn reads(&self, token: &str) {
        let mut db = self.server.state.pool().acquire().await.unwrap();
        let now = self.server.now();
        let caller = crate::Caller::authenticate(&mut db, token, now).await;
        drop(db);
        let seq = "SELECT coalesce(max(seq), 0) FROM messages WHERE channel_id = 'general'";
        let mark = chat::MarkRead {
            channel: id("general"),
            seq: self.count(seq).await,
        };
        let call = call(new_id(now).as_str(), now, &mark);
        let state = &self.server.state;
        execute(state, &caller.unwrap(), &call).await.unwrap();
    }

    async fn after(&self, ms: i64) -> Vec<(String, String)> {
        self.server.advance(ms);
        drain(&self.server.state).await;
        hushed(self)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_hears_once_that_its_notices_were_read_elsewhere() {
    let Some(world) = world().await else {
        return;
    };
    talkative(&world).await;
    let phone = world.device("mira", android("fcm-mira")).await;
    let other = world.device("mira", android("fcm-tablet")).await;
    let desk = world.device("mira", web("mira")).await;
    let zoe = world.device("zoe", android("fcm-zoe")).await;
    // Nobody shows anything yet.
    world.reads(&desk).await;
    assert!(world.after(MINUTE).await.is_empty());

    let first = world.posted("one").await;
    world.reads(&desk).await;
    let second = world.posted("two").await;
    world.reads(&desk).await;
    // Not before it has waited, and then both together. Zoe hasn't read them, and the
    // browser is no phone.
    assert!(world.after(5_000).await.is_empty());
    let both = [silent("fcm-mira", "seen"), silent("fcm-tablet", "seen")];
    assert_eq!(world.after(6_000).await, both);
    let mut gone = world.ask(&phone, SeenNotices {}).await.unwrap();
    gone.sort_by(|a, b| a.subject.as_str().cmp(b.subject.as_str()));
    let mut expected = [first, second].map(|subject| GoneNotice {
        kind: NoticeKind::Message,
        subject,
    });
    expected.sort_by(|a, b| a.subject.as_str().cmp(b.subject.as_str()));
    assert_eq!(gone, expected);
    assert!(world.ask(&zoe, SeenNotices {}).await.unwrap().is_empty());
    assert!(world.ask(&desk, SeenNotices {}).await.unwrap().is_empty());

    // The device on which it was read knows. The other one has to wait, because it had one.
    world.posted("three").await;
    world.reads(&phone).await;
    assert!(world.after(11_000).await.is_empty());
    assert_eq!(
        world.after(5 * MINUTE).await,
        [silent("fcm-tablet", "seen")]
    );
    assert!(world.after(10 * MINUTE).await.is_empty());
    assert_eq!(world.ask(&other, SeenNotices {}).await.unwrap().len(), 3);

    world.server.advance(8 * DAY);
    drain(&world.server.state).await;
    assert_eq!(world.count("SELECT count(*) FROM gone_notices").await, 0);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_in_a_pause_hears_nothing_before_it_ends() {
    let Some(world) = world().await else {
        return;
    };
    talkative(&world).await;
    let phone = world.device("mira", android("fcm-mira")).await;
    let desk = world.device("mira", web("mira")).await;
    let quiet = async |quiet: Option<Quiet>| {
        let now = world.server.now();
        let mut db = world.server.state.pool().acquire().await.unwrap();
        let caller = crate::Caller::authenticate(&mut db, &phone, now).await;
        drop(db);
        let call = call(new_id(now).as_str(), now, &DeviceQuiet { quiet });
        execute(&world.server.state, &caller.unwrap(), &call).await
    };
    let pause = Quiet {
        until: Some(world.server.now() + 60 * MINUTE),
        ..Quiet::default()
    };
    quiet(Some(pause)).await.unwrap();
    world.posted("one").await;
    world.reads(&desk).await;
    assert!(world.after(30 * MINUTE).await.is_empty());
    assert_eq!(world.after(31 * MINUTE).await, [silent("fcm-mira", "seen")]);

    // Do Not Disturb counts too, although nobody knows when it ends.
    quiet(None).await.unwrap();
    world.posted("two").await;
    world.reads(&desk).await;
    let choice = people::Choice::Dnd;
    let status = people::SetStatus { choice };
    world.run("mira", status).await.unwrap();
    assert!(world.after(20 * MINUTE).await.is_empty());
    let choice = people::Choice::Automatic;
    let status = people::SetStatus { choice };
    world.run("mira", status).await.unwrap();
    assert_eq!(world.after(31 * MINUTE).await, [silent("fcm-mira", "seen")]);

    let wrong = Quiet {
        hours: Some(QuietHours {
            days: 127,
            from: 24 * 60,
            to: 0,
        }),
        ..Quiet::default()
    };
    assert_eq!(code(quiet(Some(wrong)).await), Code::Invalid);
    // Someone without a device here has nothing to keep quiet.
    let nothing = world.run("ada", DeviceQuiet { quiet: None }).await;
    assert_eq!(code(nothing), Code::NotFound);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_that_stopped_ringing_does_not_wait() {
    let Some(world) = world().await else {
        return;
    };
    let mira = world.device("mira", android("fcm-mira")).await;
    let theo = world.device("theo", android("fcm-theo")).await;
    let withdrawn = async |call: &str, people: Option<&[Id]>| {
        let mut ctx = Ctx::begin(&world.server.state, None).await.unwrap();
        withdraw(&mut ctx, &[id(call)], people).await.unwrap();
        ctx.commit().await.unwrap();
    };
    world.wakes(ring(&["mira", "theo"])).await;
    // Theo answered elsewhere, and later the call was over.
    withdrawn("call-1", Some(&[id("theo")])).await;
    assert_eq!(world.after(0).await, [silent("fcm-theo", "ended")]);
    withdrawn("call-1", None).await;
    assert_eq!(world.after(0).await, [silent("fcm-mira", "ended")]);
    let gone = GoneNotice {
        kind: NoticeKind::Ring,
        subject: id("call-1"),
    };
    for token in [&mira, &theo] {
        let told = world.ask(token, SeenNotices {}).await.unwrap();
        assert_eq!(told, std::slice::from_ref(&gone));
    }
    // The next one doesn't wait for the five minutes either. A deleted message does.
    world.wakes(ring(&["mira"])).await;
    withdrawn("call-1", None).await;
    assert_eq!(world.after(1_000).await, [silent("fcm-mira", "ended")]);
    world.wakes(message("m1", naming(&["mira"]))).await;
    withdrawn("m1", None).await;
    assert!(
        world
            .after(MINUTE)
            .await
            .iter()
            .all(|to| to.0 != "fcm-mira")
    );
    let later = world.after(5 * MINUTE).await;
    assert!(later.contains(&silent("fcm-mira", "seen")), "{later:?}");
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_that_knows_no_silent_push_is_left_alone_for_a_day() {
    let Some(world) = world().await else {
        return;
    };
    talkative(&world).await;
    world.device("mira", android("fcm-mira")).await;
    let desk = world.device("mira", web("mira")).await;
    world.posted("one").await;
    world.reads(&desk).await;
    world.services.set("fcm-mira", Answer::Status(400));
    assert_eq!(world.after(11_000).await, [silent("fcm-mira", "seen")]);
    world.services.set("fcm-mira", Answer::Status(202));
    world.posted("two").await;
    world.reads(&desk).await;
    // The first one isn't sent again, and the second waits for tomorrow.
    assert!(world.after(23 * 60 * MINUTE).await.is_empty());
    assert_eq!(
        world.after(2 * 60 * MINUTE).await,
        [silent("fcm-mira", "seen")]
    );

    // What a push service refuses is about one phone.
    world.posted("three").await;
    world.reads(&desk).await;
    world.services.set("fcm-mira", Answer::Relayed(400));
    assert_eq!(world.after(6 * MINUTE).await, [silent("fcm-mira", "seen")]);
    let off = "SELECT count(*) FROM silent_relay WHERE off_until > ";
    let off = world.count(&format!("{off}{}", world.server.now())).await;
    assert_eq!(off, 0);
    world.server.close().await;
}

/// An operator without keys of Apple and Google has no relay, and needs none for these.
#[tokio::test(flavor = "multi_thread")]
async fn a_phone_with_its_own_push_server_needs_no_relay() {
    let Some(world) = world().await else {
        return;
    };
    talkative(&world).await;
    let off = json!([["PUSH_RELAY_ENABLED", "false"]]);
    world.settings(off, json!([])).await;
    let phone = world.device("mira", unified("up-mira")).await;
    let desk = world.device("mira", web("mira")).await;
    let told = world.ask(&phone, GetPushSettings {}).await.unwrap();
    assert!(told.unified_push && !told.relay);
    world.posted("one").await;
    assert_eq!(world.services.take(), ["mira", "up-mira"]);

    // It also hears that the notice is over. What its server says to that is about no relay.
    world.reads(&desk).await;
    world.services.set("up-mira", Answer::Status(400));
    assert_eq!(world.after(11_000).await, [silent("up-mira", "seen")]);
    let paused = "SELECT count(*) FROM silent_relay";
    assert_eq!(world.count(paused).await, 0);
    // Nor does the pause of an old relay concern it.
    let until = world.server.now() + DAY;
    let sql = format!("INSERT INTO silent_relay (off_until) VALUES ({until})");
    world.sql(&sql).await;
    world.services.set("up-mira", Answer::Status(200));
    world.posted("two").await;
    world.reads(&desk).await;
    assert_eq!(world.after(6 * MINUTE).await, [silent("up-mira", "seen")]);

    // One that its server has forgotten is forgotten here.
    world.services.set("up-mira", Answer::Status(404));
    world.posted("three").await;
    let phones = "SELECT count(*) FROM devices WHERE kind = 'unified_push'";
    assert_eq!(world.count(phones).await, 0);
    world.server.close().await;
}

/// Some push servers take nothing else.
#[tokio::test(flavor = "multi_thread")]
async fn a_phone_with_keys_gets_what_only_it_can_read() {
    let Some(world) = world().await else {
        return;
    };
    talkative(&world).await;
    let with = |own: &Receiver| {
        let own = own.recipient();
        PushTarget::UnifiedPush {
            endpoint: "https://push.example.com/up-mira".into(),
            keys: Some(PushKeys {
                p256dh: own.p256dh(),
                auth: own.auth(),
            }),
        }
    };
    let opened = |own: &Receiver, seen: &Seen| {
        let text = own.open(&seen.body)?;
        Some(serde_json::from_slice::<Value>(&text).unwrap())
    };
    let seen = || std::mem::take(&mut *world.services.seen.lock().unwrap());
    let (first, second) = (Receiver::new().unwrap(), Receiver::new().unwrap());
    let phone = world.device("mira", with(&first)).await;
    world.posted("one").await;
    let message = seen().remove(0);
    assert_eq!(message.url, "https://push.example.com/up-mira");
    assert!(message.public);
    assert_eq!(message.headers["content-encoding"], "aes128gcm");
    assert_eq!(message.headers["content-type"], "application/octet-stream");
    // The push service learns who sends it, as with a browser, and nothing more.
    let proof = &message.headers["authorization"];
    let key = format!(", k={}", URL.encode(&world.key));
    assert!(proof.starts_with("vapid t=") && proof.ends_with(&key));
    let named = |bytes: &[u8]| bytes.windows(8).any(|part| part == b"server-1");
    assert!(!named(&message.body));
    let text = opened(&first, &message).unwrap();
    assert_eq!(
        (&text["kind"], &text["serverId"]),
        (&json!("message"), &json!("server-1"))
    );
    // A call has the same size.
    world.send(ring(&["mira"])).await;
    drain(&world.server.state).await;
    let call = seen().remove(0);
    assert_eq!(opened(&first, &call).unwrap()["kind"], "call");
    assert_eq!(call.body.len(), message.body.len());

    // The app has made others. It is still one phone.
    assert_eq!(world.register(&phone, with(&second)).await.0, 200);
    let phones = "SELECT count(*) FROM devices WHERE kind = 'unified_push'";
    assert_eq!(world.count(phones).await, 1);
    world.posted("two").await;
    let next = seen().remove(0);
    assert!(opened(&first, &next).is_none() && opened(&second, &next).is_some());
    // What is stored doesn't show them.
    let open = format!(
        "SELECT count(*) FROM devices WHERE address LIKE '%{}%'",
        second.recipient().auth()
    );
    assert_eq!(world.count(&open).await, 0);
    let bad = PushTarget::UnifiedPush {
        endpoint: "https://push.example.com/up-mira".into(),
        keys: Some(PushKeys {
            p256dh: "synthetic".into(),
            auth: "synthetic".into(),
        }),
    };
    assert_ne!(world.register(&phone, bad).await.0, 200);
    world.server.close().await;
}

/// Each such wake takes a worker's time from everybody else's.
#[tokio::test(flavor = "multi_thread")]
async fn a_browser_that_never_answers_is_left_alone_for_a_while() {
    left_alone(web("zoe")).await;
}

/// People name these addresses, too.
#[tokio::test(flavor = "multi_thread")]
async fn a_push_server_that_never_answers_is_left_alone_as_well() {
    left_alone(unified("zoe")).await;
}

async fn left_alone(target: PushTarget) {
    let Some(world) = world().await else {
        return;
    };
    world.device("zoe", target).await;
    world.services.set("zoe", Answer::Broken);
    for subject in ["m1", "m2", "m3"] {
        assert_eq!(world.wakes(message(subject, members())).await, ["zoe"]);
    }
    assert!(world.wakes(message("m4", members())).await.is_empty());
    // It gets another chance, and once it answers it counts as well again.
    world.server.advance(15 * MINUTE);
    world.services.set("zoe", Answer::Status(201));
    assert_eq!(world.wakes(message("m5", members())).await, ["zoe"]);
    world.services.set("zoe", Answer::Broken);
    for subject in ["m6", "m7", "m8"] {
        assert_eq!(world.wakes(message(subject, members())).await, ["zoe"]);
    }
    assert!(world.wakes(message("m9", members())).await.is_empty());
    world.server.close().await;
}

fn only(subject: &str, name: &str) -> Notice {
    let to = Audience {
        people: vec![id(name)],
        ..Audience::default()
    };
    message(subject, to)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_address_that_takes_its_time_is_left_alone_too() {
    let Some(world) = world().await else {
        return;
    };
    world.browsers(&["zoe"]).await;
    let late = "SELECT unanswered::bigint FROM devices WHERE user_id = 'zoe'";
    // The answer comes after the job has ended.
    let slow = async |subject: &str, times: i64| {
        world
            .services
            .set("zoe", Answer::After(Duration::from_millis(3_200)));
        assert_eq!(world.wakes(only(subject, "zoe")).await, ["zoe"]);
        for _ in 0..400 {
            if world.count(late).await == times {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the late answer to {subject} was never written down");
    };
    // One bad moment harms nobody.
    slow("m1", 1).await;
    world.services.set("zoe", Answer::Status(201));
    assert_eq!(world.wakes(only("m2", "zoe")).await, ["zoe"]);
    assert_eq!(world.count(late).await, 0);
    for (subject, times) in [("m3", 1), ("m4", 2), ("m5", 3)] {
        slow(subject, times).await;
    }
    assert!(world.wakes(only("m6", "zoe")).await.is_empty());
    assert!(world.wakes(ring(&["zoe"])).await.is_empty());
    world.server.advance(15 * MINUTE);
    world.services.set("zoe", Answer::Status(201));
    assert_eq!(world.wakes(only("m7", "zoe")).await, ["zoe"]);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_address_holds_up_nobody_else() {
    let Some(world) = world().await else {
        return;
    };
    world.browsers(&["mira", "theo", "zoe"]).await;
    let nine = Duration::from_secs(9);
    world.services.set("zoe", Answer::After(nine));
    let started = std::time::Instant::now();
    // With one worker for each until it is answered, these would take a minute and a half.
    for n in 0..40 {
        world.send(only(&format!("m{n}"), "zoe")).await;
    }
    world.send(ring(&["mira"])).await;
    world.send(only("last", "theo")).await;
    crate::spawn_workers(&world.server.state);
    let woken = loop {
        let woken: Vec<String> = {
            let seen = world.services.seen.lock().unwrap();
            seen.iter().map(|one| one.to.clone()).collect()
        };
        if ["mira", "theo"]
            .iter()
            .all(|name| woken.iter().any(|to| to == name))
        {
            break woken;
        }
        assert!(started.elapsed() < nine, "only these were woken: {woken:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let zoe = woken.iter().filter(|to| *to == "zoe").count();
    assert!(
        zoe <= super::room::EACH,
        "{zoe} are under way for one person"
    );
    world.server.close().await;
}
