//! The workspace of the tests for calls, with the addons on, a transcriber and a
//! service that writes summaries.
use crate::{
    livekit::{self, LiveKit, Net},
    signal,
    support::{Socket, call},
    world::{MINUTE, Person, World, id, settings},
};
use aulora_api::{
    Command, Id, Server,
    access::{Permission, Permissions},
    calls::{Call, Entry},
    guests::{AdmitGuest, CreateGuestLink, GetLobby, GuestView, LobbyGuest, path},
    meetings::{CreateMeeting, JoinMeeting, MeetingEntry},
    transcripts::StartTranscript,
};
use aulora_backend::{
    Ctx, Env, Error, HttpClient, MeetingCopy, MeetingInfo, MeetingMoment, MeetingWatch, Module,
    Outbound, Reply, Request, Result, Sending, Unreachable, execute,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sqlx::AssertSqlSafe;
use std::{
    collections::VecDeque,
    ops::Deref,
    sync::{Arc, Mutex},
};

pub const TRANSCRIBER: &str = "http://transcriber.example:8787";
/// Public test material.
pub const SHARED: &str = "synthetic-transcriber";
pub const WRITER: &str = "https://llm.example/v1";
pub const MODEL: &str = "parakeet-tdt-0.6b-v3";

/// Everything outside the server that isn't LiveKit.
#[derive(Default)]
pub struct Outside {
    /// URL, bearer and body of each request.
    asked: Mutex<Vec<(String, String, Value)>>,
    /// Whether each request may go only to a public address, or to a listed one.
    guarded: Mutex<Vec<(bool, bool)>>,
    /// The next answers, with their status. Without one, a request finds nobody.
    answers: Mutex<VecDeque<(u16, String)>>,
}

impl Outside {
    pub fn asked(&self) -> Vec<(String, String, Value)> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
    /// Drops the answers that nobody asked for.
    pub fn forget(&self) {
        self.answers.lock().unwrap().clear();
    }
    pub fn guarded(&self) -> Vec<(bool, bool)> {
        std::mem::take(&mut *self.guarded.lock().unwrap())
    }
    pub fn answer(&self, status: u16, body: impl Into<String>) {
        let mut answers = self.answers.lock().unwrap();
        answers.push_back((status, body.into()));
    }
    /// An answer of a chat model with this text.
    pub fn say(&self, text: &str) {
        let body = json!({"choices": [{"message": {"role": "assistant", "content": text}}]});
        self.answer(200, body.to_string());
    }

    fn take(&self, request: &Request) -> Result<Reply, Unreachable> {
        let bearer = request
            .headers
            .iter()
            .find(|(name, _)| *name == "authorization");
        let bearer = bearer.map(|(_, value)| value.clone()).unwrap_or_default();
        let body = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        self.guarded
            .lock()
            .unwrap()
            .push((request.public, request.listed));
        self.asked
            .lock()
            .unwrap()
            .push((request.url.clone(), bearer, body));
        let (status, body) = self
            .answers
            .lock()
            .unwrap()
            .pop_front()
            .ok_or(Unreachable)?;
        Ok(Reply {
            status,
            location: None,
            body: body.into_bytes(),
        })
    }
}

struct Everything {
    livekit: Net,
    outside: Arc<Outside>,
}

impl HttpClient for Everything {
    fn send(&self, request: Request) -> Sending<'_> {
        if request.url.starts_with(livekit::API) {
            return self.livekit.send(request);
        }
        let answer = self.outside.take(&request);
        Box::pin(async move { answer })
    }
}

/// Stands for notifications and calendars. Everyone but `sam` has a calendar.
struct Notes;

async fn note(ctx: &mut Ctx, meeting: &Id, what: String) -> Result<()> {
    sqlx::query("INSERT INTO moments (meeting, what) VALUES ($1, $2)")
        .bind(meeting.as_str())
        .bind(what)
        .execute(ctx.db())
        .await?;
    Ok(())
}

fn names(people: &[Id]) -> String {
    let people: Vec<&str> = people.iter().map(Id::as_str).collect();
    people.join(",")
}

impl MeetingWatch for Notes {
    async fn moment(ctx: &mut Ctx, meeting: &MeetingInfo, moment: &MeetingMoment) -> Result<()> {
        let broken: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM moments WHERE broken)")
            .fetch_one(ctx.db())
            .await?;
        if broken {
            return Err(Error::conflict("Not now."));
        }
        let what = match moment {
            MeetingMoment::Planned { people } => format!("planned {}", names(people)),
            MeetingMoment::Changed { people } => format!("changed {}", names(people)),
            MeetingMoment::Opened { people } => format!("opened {}", names(people)),
            MeetingMoment::Cancelled { people } => format!("cancelled {}", names(people)),
            // Only says that older notices are out of date.
            MeetingMoment::Ended => return Ok(()),
            MeetingMoment::Knocked { by, hosts } => format!("{by} knocked {}", names(hosts)),
        };
        note(ctx, &meeting.id, what).await
    }

    async fn copy(ctx: &mut Ctx, user: &Id, copy: &MeetingCopy) -> Result<bool> {
        if user.as_str() == "sam" {
            return Ok(false);
        }
        let what = format!("copy {user} {} {}", copy.title, copy.zone);
        note(ctx, &copy.meeting, what).await?;
        Ok(true)
    }

    async fn drop_copy(ctx: &mut Ctx, meeting: &Id, user: Option<&Id>) -> Result<()> {
        let whose = user.map_or("everyone", Id::as_str);
        note(ctx, meeting, format!("drop {whose}")).await
    }
}

pub struct Hall {
    pub world: World,
    pub outside: Arc<Outside>,
}

impl Deref for Hall {
    type Target = World;
    fn deref(&self) -> &World {
        &self.world
    }
}

/// `mira` may plan, invite guests, and start and read transcripts. `theo` may read
/// transcripts. Everyone may see meetings.
async fn prepare(world: &World) {
    let bits = |list: &[Permission]| Permissions::of(list).bits();
    let everyone = bits(&[Permission::ViewScheduledCalls]);
    let planner = bits(&[
        Permission::ScheduleCalls,
        Permission::CreateGuestLinks,
        Permission::StartTranscription,
    ]);
    let reader = bits(&[Permission::ViewTranscripts]);
    world
        .sql(&format!(
            "UPDATE workspace SET settings =
                '{{\"addons\": [\"scheduledCalls\", \"guestCalls\", \"transcription\"]}}';
             UPDATE roles SET permissions = permissions | {everyone} WHERE id = 'everyone';
             INSERT INTO roles (id, name, position, permissions) VALUES
                ('planners', 'planners', 3, {planner}), ('readers', 'readers', 4, {reader});
             INSERT INTO member_roles VALUES
                ('mira', 'planners'), ('mira', 'readers'), ('theo', 'readers');
             INSERT INTO accounts (user_id, email, name, created_at)
             SELECT id, id || '@example.org', initcap(id), 1 FROM users;
             UPDATE transcription SET speech_status = 'ready', loaded = true,
                seen_at = {};",
            world.server.now()
        ))
        .await;
}

impl Hall {
    pub async fn new() -> Option<Self> {
        Self::with(Vec::new).await
    }

    pub async fn with(features: impl Fn() -> Vec<Module>) -> Option<Self> {
        Self::build(features, Env::clone).await
    }

    /// With other variables too.
    pub async fn build(
        features: impl Fn() -> Vec<Module>,
        env: impl Fn(&Env) -> Env,
    ) -> Option<Self> {
        let (livekit, outside) = (Arc::new(LiveKit::default()), Arc::new(Outside::default()));
        let everything = Everything {
            livekit: Net(livekit.clone()),
            outside: outside.clone(),
        };
        let notes = || {
            let table = "CREATE TABLE moments (at bigserial PRIMARY KEY, meeting text, what text,
                broken boolean NOT NULL DEFAULT false);";
            let module = Module::new().migration(90_800, "notes", table);
            let mut all = vec![module.watch_meetings::<Notes>()];
            all.extend(features());
            all
        };
        let world = World::build(notes, livekit.clone(), |changed| {
            changed.env = settings(&changed.env)
                .with("TRANSCRIBER_TOKEN", SHARED)
                .with("TRANSCRIBER_URL", TRANSCRIBER)
                .with("SUMMARY_ALLOWED_HOSTS", "llm.home:8080");
            changed.env = env(&changed.env);
            changed.outbound = Outbound::new(Arc::new(everything));
            if let aulora_backend::Clock::Manual(clock) = &changed.clock {
                livekit.follow(clock.clone());
            }
        })
        .await?;
        prepare(&world).await;
        Some(Self { world, outside })
    }

    /// Against the real LiveKit, at the real time, with nothing else outside.
    pub async fn live() -> Self {
        let world = World::build(Vec::new, Arc::default(), signal::real).await;
        let world = world.expect("AULORA_TEST_DATABASE_URL isn't set");
        signal::take_hooks(&world).await;
        prepare(&world).await;
        let outside = Arc::default();
        Self { world, outside }
    }

    pub fn now(&self) -> i64 {
        self.state().now()
    }

    /// What the watch has seen since the last call.
    pub async fn moments(&self) -> Vec<String> {
        sqlx::query_scalar(
            "WITH gone AS (DELETE FROM moments RETURNING at, what)
             SELECT what FROM gone WHERE what IS NOT NULL ORDER BY at",
        )
        .fetch_all(self.state().pool())
        .await
        .unwrap()
    }

    pub async fn text(&self, sql: &str) -> Option<String> {
        sqlx::query_scalar(AssertSqlSafe(sql))
            .fetch_one(self.state().pool())
            .await
            .unwrap()
    }

    /// The same operation, sent to both servers at once.
    pub async fn twice<C: Command>(&self, person: &Person, command: &C) -> Vec<Result<Value>> {
        let op = format!("op-{}", rand::random::<u64>());
        let call = call(&op, self.now(), command);
        let (one, two) = tokio::join!(
            execute(self.state(), &person.caller, &call),
            execute(&self.other, &person.caller, &call),
        );
        vec![one, two]
    }

    /// Both servers work at the same time.
    pub async fn both(&self) {
        tokio::join!(self.jobs_of(self.state()), self.jobs_of(&self.other));
    }

    /// Switches an addon, without the wait that the command has for sockets.
    pub async fn addon(&self, name: &str, on: bool) {
        let change = match on {
            true => format!("(settings->'addons') || '[\"{name}\"]'"),
            false => format!("(settings->'addons') - '{name}'"),
        };
        self.sql(&format!(
            "UPDATE workspace SET settings = jsonb_set(settings, '{{addons}}', {change})"
        ))
        .await;
    }

    /// Plans a meeting that begins in some minutes, and opens five before that.
    pub async fn plan(&self, person: &Person, change: impl FnOnce(&mut CreateMeeting)) -> Id {
        let plan = self.wish(change);
        self.run(person, &plan).await.unwrap()
    }

    pub fn wish(&self, change: impl FnOnce(&mut CreateMeeting)) -> CreateMeeting {
        let mut plan = CreateMeeting {
            title: "Plan".into(),
            description: String::new(),
            starts_at: self.now() + 10 * MINUTE,
            duration_minutes: Some(30),
            lead_minutes: None,
            channel: Some(id("voice")),
            people: Vec::new(),
            roles: Vec::new(),
            invite_only: false,
        };
        change(&mut plan);
        plan
    }

    pub async fn try_join(&self, person: &Person, meeting: &Id) -> Result<MeetingEntry> {
        let join = JoinMeeting {
            meeting: meeting.clone(),
            client: person.client.clone(),
            takeover: false,
            decodes: vec![],
            claim: None,
        };
        self.run(person, &join).await
    }

    #[track_caller]
    pub fn entered(entry: MeetingEntry) -> (Call, i64) {
        match entry {
            MeetingEntry::Entered {
                entry: Entry::Joined {
                    call, generation, ..
                },
            } => (*call, generation),
            other => panic!("{other:?}"),
        }
    }

    pub async fn enter(&self, person: &Person, meeting: &Id) -> (Call, i64) {
        Self::entered(self.try_join(person, meeting).await.unwrap())
    }

    /// Sends JSON to a route and returns its status and answer.
    pub async fn post(&self, path: &str, bearer: &str, body: &Value) -> (u16, Value) {
        let reply = reqwest::Client::new()
            .post(format!("http://{}{path}", self.server.address))
            .bearer_auth(bearer)
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .unwrap();
        if reply.status().is_success() {
            assert_eq!(reply.headers()["cache-control"], "no-store", "{path}");
        }
        let status = reply.status().as_u16();
        let text = reply.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    /// Starts a transcript as `person`, who is in the call.
    pub async fn transcribe(&self, person: &Person, call: &Id) -> Id {
        let call = call.clone();
        self.run(person, &StartTranscript { call }).await.unwrap()
    }

    /// Sends lines as the transcriber does. Each has a number, a start and an end
    /// in milliseconds, and a text.
    pub async fn hear(
        &self,
        transcript: &Id,
        speaker: &str,
        lines: &[(i64, i64, i64, &str)],
    ) -> (u16, Value) {
        let segments: Vec<Value> = lines
            .iter()
            .map(|(seq, start, end, text)| {
                json!({"seq": seq, "startMs": start, "endMs": end, "text": text})
            })
            .collect();
        let body = json!({"sessionId": transcript, "speakerKey": speaker, "segments": segments});
        self.post("/transcription/ingest", SHARED, &body).await
    }

    pub async fn close(self) {
        self.world.close().await;
    }
}

/// A code or a token, as a browser makes it.
pub fn secret(prefix: &str) -> String {
    format!(
        "{prefix}{:032x}{:032x}",
        rand::random::<u128>(),
        rand::random::<u128>()
    )
}

/// Someone without an account, in one browser.
#[derive(Clone)]
pub struct Guest {
    pub token: String,
    pub client: Id,
    pub name: &'static str,
}

impl Guest {
    pub fn new(name: &'static str) -> Self {
        Self {
            token: secret("ags_"),
            client: id(&format!("browser-{}", rand::random::<u64>())),
            name,
        }
    }

    pub async fn knock(&self, hall: &Hall, code: &str) -> (u16, Value) {
        let body = json!({"code": code, "name": self.name, "client": self.client});
        hall.post(path::KNOCK, &self.token, &body).await
    }

    pub async fn send<A: DeserializeOwned>(
        &self,
        hall: &Hall,
        path: &str,
        body: impl Serialize,
    ) -> A {
        let body = serde_json::to_value(body).unwrap();
        let (status, answer) = hall.post(path, &self.token, &body).await;
        assert_eq!(status, 200, "{path} {answer}");
        serde_json::from_value(answer).unwrap()
    }

    pub async fn look(&self, hall: &Hall) -> GuestView {
        self.send(hall, path::WATCH, json!({})).await
    }
}

impl Hall {
    pub async fn link(&self, person: &Person, change: impl FnOnce(&mut CreateGuestLink)) -> String {
        let code = secret("agu_");
        let mut link = CreateGuestLink {
            code: code.clone(),
            channel: Some(id("voice")),
            meeting: None,
            label: None,
            life_ms: None,
            max_uses: None,
        };
        change(&mut link);
        self.run(person, &link).await.unwrap();
        code
    }

    pub async fn lobby(&self, person: &Person, call: &Id) -> Vec<LobbyGuest> {
        let call = call.clone();
        let lobby = self.ask(person, &GetLobby { call }).await.unwrap();
        lobby.unwrap().pending
    }

    /// Lets a guest in through the lobby. Returns their ID.
    pub async fn receive(&self, host: &Person, call: &Id, code: &str, guest: &Guest) -> Id {
        assert_eq!(guest.knock(self, code).await.0, 200);
        let pending = self.lobby(host, call).await;
        let own = pending
            .into_iter()
            .find(|waiting| waiting.name == guest.name);
        let guest = own.unwrap().guest;
        let admit = AdmitGuest {
            guest: guest.clone(),
        };
        self.run(host, &admit).await.unwrap();
        guest
    }
}

/// Subscribes and returns the snapshot.
pub async fn open<T: DeserializeOwned>(socket: &mut Socket, stream: &str) -> T {
    socket.subscribe(stream, None).await;
    let mut snapshot = None;
    loop {
        match socket.next().await.unwrap() {
            Server::Snapshot { data, .. } => {
                snapshot = Some(serde_json::from_value(data).unwrap());
            }
            Server::Ready { .. } => return snapshot.unwrap(),
            other => panic!("{other:?}"),
        }
    }
}

/// The next event of this kind that the account may see.
pub async fn event<T: DeserializeOwned>(socket: &mut Socket, wanted: &str) -> T {
    loop {
        match socket.next().await.unwrap() {
            Server::Event {
                kind,
                data: Some(data),
                ..
            } if kind == wanted => return serde_json::from_value(data).unwrap(),
            Server::Event { .. } => {}
            other => panic!("{other:?}"),
        }
    }
}
