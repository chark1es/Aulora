//! A workspace with channels, people and a LiveKit.
use crate::{
    livekit::{self, LiveKit, Net},
    support::{Fixture, call, server_with},
};
use aulora_api::{
    Code, Command, Id, Query,
    access::{Permission, Permissions},
    calls::*,
};
use aulora_backend::{
    Caller, Clock, Env, Module, Outbound, Result, Settings, State, execute, modules, query,
    run_next, start,
};
use serde_json::{Value, json};
use sqlx::AssertSqlSafe;
use std::sync::Arc;

pub const SECOND: i64 = 1000;
pub const MINUTE: i64 = 60 * SECOND;

pub fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

/// Someone on one device, with one sign-in.
#[derive(Clone)]
pub struct Person {
    pub caller: Caller,
    pub token: String,
    pub client: Id,
}

impl Person {
    pub fn user(&self) -> &Id {
        &self.caller.user
    }
    /// What tests call this person's seat, as `people` of the LiveKit does.
    pub fn seat(&self, generation: i64) -> String {
        format!("{}#{generation}", self.user())
    }
}

pub struct World {
    pub server: Fixture,
    pub livekit: Arc<LiveKit>,
    /// A second process on the same database. It has done nothing yet.
    pub other: State,
}

pub fn settings(env: &Env) -> Env {
    env.with("LIVEKIT_API_URL", livekit::API)
        .with("LIVEKIT_API_KEY", livekit::KEY)
        .with("LIVEKIT_API_SECRET", livekit::SECRET)
}

/// `owner` owns the workspace, `boss` can do everything that a moderator can,
/// `ears` may also mute people and `chair` may end calls. The others hold
/// nothing but what everyone has. Everyone sees the voice channels `voice` and
/// `other` and the text channel `text`. `den` is private to `mira`, `theo` and
/// `boss`. `dm` belongs to `mira` and `theo`, and `group` also to `sam`.
/// `stranger` isn't a member.
pub const PEOPLE: [&str; 8] = [
    "owner", "boss", "ears", "chair", "mira", "theo", "sam", "stranger",
];

async fn fill(server: &Fixture) {
    for name in PEOPLE {
        server.sign_in(name).await;
    }
    let bits = |list: &[Permission]| Permissions::of(list).bits();
    let everyone = bits(&[
        Permission::ViewChannel,
        Permission::ReadHistory,
        Permission::Connect,
        Permission::Speak,
        Permission::UseVideo,
        Permission::Stream,
    ]);
    let boss = bits(&[Permission::Administrator]);
    let ears = bits(&[Permission::ModerateAudio]);
    let chair = bits(&[Permission::MuteMembers]);
    let sql = format!(
        "UPDATE workspace SET id = 'w', claimed_at = 1;
         INSERT INTO roles (id, name, position, permissions) VALUES
            ('everyone', 'everyone', 0, {everyone}), ('chairs', 'chairs', 1, {chair}),
            ('ears', 'ears', 2, {ears}), ('bosses', 'bosses', 5, {boss});
         INSERT INTO members (user_id, owner, joined_at) VALUES
            ('owner', true, 1), ('boss', false, 2), ('ears', false, 3), ('chair', false, 4),
            ('mira', false, 5), ('theo', false, 6), ('sam', false, 7);
         INSERT INTO member_roles VALUES
            ('boss', 'bosses'), ('ears', 'ears'), ('chair', 'chairs');
         INSERT INTO channels (id, kind, private, dm_key, created_at) VALUES
            ('voice', 'voice', false, NULL, 1), ('other', 'voice', false, NULL, 1),
            ('text', 'text', false, NULL, 1), ('den', 'voice', true, NULL, 1),
            ('dm', 'dm', false, 'dm:mira:theo', 1),
            ('group', 'group_dm', false, 'group:mira:sam:theo', 1);
         INSERT INTO channel_members (channel_id, user_id, joined_at) VALUES
            ('den', 'mira', 1), ('den', 'theo', 1), ('den', 'boss', 1),
            ('dm', 'mira', 1), ('dm', 'theo', 1),
            ('group', 'mira', 1), ('group', 'theo', 1), ('group', 'sam', 1);"
    );
    sqlx::raw_sql(AssertSqlSafe(sql))
        .execute(server.state.pool())
        .await
        .unwrap();
}

impl World {
    pub async fn new() -> Option<Self> {
        Self::with(Vec::new, settings).await
    }

    /// With more features, and other variables.
    pub async fn with(
        features: impl Fn() -> Vec<Module>,
        env: impl Fn(&Env) -> Env,
    ) -> Option<Self> {
        let livekit = Arc::new(LiveKit::default());
        Self::build(features, livekit.clone(), |settings| {
            settings.env = env(&settings.env);
            settings.outbound = Outbound::new(Arc::new(Net(livekit.clone())));
            if let Clock::Manual(clock) = &settings.clock {
                livekit.follow(clock.clone());
            }
        })
        .await
    }

    pub async fn build(
        features: impl Fn() -> Vec<Module>,
        livekit: Arc<LiveKit>,
        change: impl FnOnce(&mut Settings),
    ) -> Option<Self> {
        let all = || {
            let mut all = modules();
            all.extend(features());
            all
        };
        let server = server_with(all(), change).await?;
        fill(&server).await;
        let pool = server.state.pool().clone();
        let same = server.state.settings().clone();
        let (_, other) = start(pool, same, all()).await.unwrap();
        let world = Self {
            server,
            livekit,
            other,
        };
        world.jobs().await;
        Some(world)
    }

    pub fn state(&self) -> &State {
        &self.server.state
    }

    /// Signs in on a new device.
    pub async fn person(&self, name: &str) -> Person {
        let (caller, token) = self.server.sign_in(name).await;
        let client = id(&format!("client-{}", rand::random::<u64>()));
        Person {
            caller,
            token,
            client,
        }
    }

    pub async fn run<C: Command>(&self, person: &Person, command: &C) -> Result<C::Output> {
        let op = format!("op-{}", rand::random::<u64>());
        let call = call(&op, self.state().now(), command);
        let output = execute(self.state(), &person.caller, &call).await?;
        Ok(serde_json::from_value(output)?)
    }

    pub async fn ask<Q: Query>(&self, person: &Person, question: &Q) -> Result<Q::Output> {
        let args = serde_json::to_value(question)?;
        let output = query(self.state(), &person.caller, Q::NAME, args).await?;
        Ok(serde_json::from_value(output)?)
    }

    /// Runs every job that is due, and those that they ask for.
    pub async fn jobs(&self) {
        self.jobs_of(self.state()).await;
    }

    pub async fn jobs_of(&self, state: &State) {
        for _ in 0..200 {
            if !run_next(state).await.unwrap() {
                return;
            }
        }
        panic!("the jobs never end");
    }

    /// Moves the clock in steps, so that everything periodic runs as it would.
    pub async fn pass(&self, ms: i64) {
        let mut left = ms;
        while left > 0 {
            let step = left.min(10 * SECOND);
            self.server.advance(step);
            self.jobs().await;
            left -= step;
        }
    }

    pub async fn sql(&self, text: &str) {
        sqlx::raw_sql(AssertSqlSafe(text))
            .execute(self.state().pool())
            .await
            .unwrap();
    }

    pub async fn count(&self, text: &str) -> i64 {
        sqlx::query_scalar(AssertSqlSafe(text))
            .fetch_one(self.state().pool())
            .await
            .unwrap()
    }

    pub async fn start(&self, person: &Person, channel: &str) -> (Call, i64) {
        joined(self.run(person, &voice(person, channel)).await.unwrap())
    }

    pub async fn join(&self, person: &Person, call: &Id) -> (Call, i64) {
        joined(self.run(person, &enter(person, call)).await.unwrap())
    }

    pub async fn grant(&self, person: &Person, call: &Id, generation: i64) -> Result<Granted> {
        let call = call.clone();
        self.ask(person, &GetGrant { call, generation }).await
    }

    /// Gets a grant and connects with it. Returns the token.
    pub async fn connect(&self, person: &Person, call: &Id, generation: i64) -> String {
        let granted = self.grant(person, call, generation).await.unwrap();
        let Granted::Grant { grant } = granted else {
            panic!("{granted:?}");
        };
        self.livekit.name(&grant.token, person.seat(generation));
        assert!(self.livekit.connect(&grant.token));
        grant.token
    }

    /// Enters the channel's call and connects.
    pub async fn arrive(&self, person: &Person, channel: &str) -> (Id, i64, String) {
        let (call, generation) = self.start(person, channel).await;
        let token = self.connect(person, &call.id, generation).await;
        (call.id, generation, token)
    }

    /// The call as someone sees it now.
    pub async fn see(&self, person: &Person, call: &Id) -> Call {
        let call = call.clone();
        self.ask(person, &GetCall { call }).await.unwrap()
    }

    /// What LiveKit would send, to the real route. Returns the status.
    pub async fn hook(&self, body: &Value, secret: &str) -> u16 {
        let body = body.to_string();
        let signature = livekit::signature(secret, &body, self.server.now());
        self.post(&body, &signature).await
    }

    pub async fn post(&self, body: &str, signature: &str) -> u16 {
        reqwest::Client::new()
            .post(format!("http://{}/v2/calls/livekit", self.server.address))
            .header("authorization", signature)
            .header("content-type", "application/webhook+json")
            .body(body.to_owned())
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    }

    pub async fn close(self) {
        self.server.close().await;
    }
}

pub fn event(name: &str, room: &str, identity: &str) -> Value {
    json!({
        "event": name, "id": "EV_1", "createdAt": "1",
        "room": {"name": room, "sid": "RM_1"}, "participant": {"identity": identity},
    })
}

pub fn voice(person: &Person, channel: &str) -> StartCall {
    StartCall {
        channel: id(channel),
        kind: CallKind::Voice,
        ring: None,
        client: person.client.clone(),
        takeover: false,
        decodes: vec![],
    }
}

pub fn enter(person: &Person, call: &Id) -> JoinCall {
    JoinCall {
        call: call.clone(),
        client: person.client.clone(),
        takeover: false,
        decodes: vec![],
    }
}

#[track_caller]
pub fn joined(entry: Entry) -> (Call, i64) {
    match entry {
        Entry::Joined {
            call, generation, ..
        } => (*call, generation),
        other => panic!("{other:?}"),
    }
}

pub fn media(call: &Id, generation: i64) -> SetMedia {
    SetMedia {
        call: call.clone(),
        generation,
        muted: None,
        deafened: None,
        camera: None,
    }
}

/// Begins the share with this name.
pub fn share(call: &Id, generation: i64, name: &str) -> ShareScreen {
    ShareScreen {
        call: call.clone(),
        generation,
        share: id(name),
        on: true,
    }
}

pub fn users(call: &Call) -> Vec<&str> {
    call.participants.iter().map(|p| p.user.as_str()).collect()
}

#[track_caller]
pub fn code<T: std::fmt::Debug>(result: Result<T>) -> Code {
    result.unwrap_err().code()
}
