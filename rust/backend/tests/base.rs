//! The rules that every feature relies on, shown with a small feature.
mod support;

use aulora_api::{Call, Client, Code, Command, EPOCH_MS, Id, Query, Server};
use aulora_backend::{
    Answer, Ctx, Error, Event, Handle, Job, Lane, Module, Result, Run, SETTLE, Stream, View, check,
    execute, limit, query, run_next, spawn_workers, start,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use std::{
    future::poll_fn,
    sync::atomic::{AtomicUsize, Ordering},
    task::Poll,
    time::{Duration, Instant},
};
use support::{Fixture, Socket, call, server};

const TABLES: &str = "
    CREATE TABLE readers (list text, user_id text, PRIMARY KEY (list, user_id));
    CREATE TABLE items (id text PRIMARY KEY, list text NOT NULL, body text NOT NULL);
    CREATE TABLE runs (name text PRIMARY KEY, count integer NOT NULL);
";

#[derive(Serialize, Deserialize)]
struct Add {
    lists: Vec<String>,
    body: String,
}
impl Command for Add {
    const NAME: &'static str = "test.add";
    type Output = Vec<Id>;
}
impl Handle for Add {
    async fn run(self, ctx: &mut Ctx) -> Result<Vec<Id>> {
        let mut ids = Vec::new();
        for list in &self.lists {
            let user = ctx.user()?;
            may_read(ctx.db(), list, &user).await?;
            let id = ctx.new_id();
            sqlx::query("INSERT INTO items VALUES ($1, $2, $3)")
                .bind(id.as_str())
                .bind(list)
                .bind(&self.body)
                .execute(ctx.db())
                .await?;
            ctx.emit(format!("list:{list}"), "added", json!({"id": id}));
            ids.push(id);
        }
        if self.body == "refuse" {
            return Err(Error::conflict("Refused after writing."));
        }
        Ok(ids)
    }
}

#[derive(Serialize, Deserialize)]
struct Remove {
    list: String,
    user: Id,
}
impl Command for Remove {
    const NAME: &'static str = "test.remove";
    type Output = ();
}
impl Handle for Remove {
    const REVOKES: bool = true;
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        sqlx::query("DELETE FROM readers WHERE list = $1 AND user_id = $2")
            .bind(&self.list)
            .bind(self.user.as_str())
            .execute(ctx.db())
            .await?;
        ctx.access_changed(Some(&self.user));
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct CountItems {}
impl Query for CountItems {
    const NAME: &'static str = "test.count";
    type Output = i64;
}
impl Answer for CountItems {
    async fn run(self, view: &mut View) -> Result<i64> {
        Ok(sqlx::query_scalar("SELECT count(*) FROM items")
            .fetch_one(view.db())
            .await?)
    }
}

async fn may_read(db: &mut sqlx::PgConnection, list: &str, user: &Id) -> Result<()> {
    sqlx::query("SELECT 1 FROM readers WHERE list = $1 AND user_id = $2")
        .bind(list)
        .bind(user.as_str())
        .fetch_optional(db)
        .await?
        .map(|_| ())
        .ok_or_else(Error::not_found)
}

struct List;
impl Stream for List {
    const PREFIX: &'static str = "list";
    async fn authorize(view: &mut View, key: &str) -> Result<()> {
        let user = view.caller.user.clone();
        may_read(view.db(), key, &user).await
    }
    async fn snapshot(view: &mut View, key: &str) -> Result<Value> {
        let bodies: Vec<String> =
            sqlx::query_scalar("SELECT body FROM items WHERE list = $1 ORDER BY id")
                .bind(key)
                .fetch_all(view.db())
                .await?;
        Ok(json!(bodies))
    }
    async fn hydrate(view: &mut View, _: &str, events: &[Event]) -> Result<Vec<Option<Value>>> {
        let mut data = Vec::new();
        for event in events {
            let body: Option<String> = sqlx::query_scalar("SELECT body FROM items WHERE id = $1")
                .bind(event.data["id"].as_str())
                .fetch_optional(view.db())
                .await?;
            data.push(body.filter(|b| b != "hidden").map(Value::from));
        }
        Ok(data)
    }
    async fn signal(_: &mut View, _: &str, kind: &str, _: Value) -> Result<Value> {
        match kind {
            "typing" => Ok(json!({"typing": true})),
            _ => Err(Error::invalid("Unknown signal.")),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Tally {
    name: String,
}
impl Job for Tally {
    const KIND: &'static str = "test.tally";
    const ATTEMPTS: i32 = 3;
    async fn run(self, run: &Run) -> Result<()> {
        let mut ctx = run.begin().await?;
        let count: i32 = sqlx::query_scalar(
            "INSERT INTO runs AS r VALUES ($1, 1)
             ON CONFLICT (name) DO UPDATE SET count = r.count + 1 RETURNING count",
        )
        .bind(&self.name)
        .fetch_one(ctx.db())
        .await?;
        match self.name.as_str() {
            "fails" => return Err(Error::conflict("It never works.")),
            "panics" => panic!("a planted panic"),
            // Asked for again while it runs.
            "again" if count == 1 => {
                let now = ctx.now;
                ctx.enqueue(&self, Some("again"), now).await?;
            }
            _ => {}
        }
        ctx.commit().await
    }
}

fn feature() -> Module {
    Module::new()
        .migration(90_001, "test tables", TABLES)
        .command::<Add>()
        .command::<Remove>()
        .query::<CountItems>()
        .stream::<List>()
        .job::<Tally>()
}

async fn allow(server: &Fixture, list: &str, user: &str) {
    sqlx::query("INSERT INTO readers VALUES ($1, $2)")
        .bind(list)
        .bind(user)
        .execute(server.state.pool())
        .await
        .unwrap();
}

fn add(lists: &[&str], body: &str) -> Add {
    Add {
        lists: lists.iter().map(|l| l.to_string()).collect(),
        body: body.into(),
    }
}

async fn items(server: &Fixture) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM items")
        .fetch_one(server.state.pool())
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_operation_commits_once_whatever_its_epoch() {
    let Some(server) = server(vec![feature()]).await else {
        return;
    };
    allow(&server, "a", "mira").await;
    let (mira, _) = server.sign_in("mira").await;
    let state = &server.state;
    let first = call("op", server.now(), &add(&["a"], "hello"));
    // Two copies at once.
    let (one, two) = tokio::join!(execute(state, &mira, &first), execute(state, &mira, &first));
    let output = one.unwrap();
    assert_eq!(output, two.unwrap());
    server.advance(60_000);
    let later = call("op", server.now(), &add(&["a"], "hello"));
    assert_eq!(output, execute(state, &mira, &later).await.unwrap());
    assert_eq!(check(state, &mira, &later).await.unwrap(), Some(output));
    let changed = call("op", server.now(), &add(&["a"], "goodbye"));
    for result in [
        execute(state, &mira, &changed).await.map(drop),
        check(state, &mira, &changed).await.map(drop),
    ] {
        assert_eq!(result.unwrap_err().code(), Code::Conflict);
    }
    // Another account's operation of the same name is its own.
    allow(&server, "a", "theo").await;
    let (theo, _) = server.sign_in("theo").await;
    execute(state, &theo, &changed).await.unwrap();
    assert_eq!(items(&server).await, 2);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_command_leaves_nothing_and_can_be_sent_again() {
    let Some(server) = server(vec![feature()]).await else {
        return;
    };
    let (mira, _) = server.sign_in("mira").await;
    let state = &server.state;
    let command = call("op", server.now(), &add(&["a"], "hello"));
    let denied = execute(state, &mira, &command).await.unwrap_err();
    assert_eq!(denied.code(), Code::NotFound);
    allow(&server, "a", "mira").await;
    let refused = call("other", server.now(), &add(&["a"], "refuse"));
    assert!(execute(state, &mira, &refused).await.is_err());
    assert_eq!(items(&server).await, 0);
    let events: i64 = sqlx::query_scalar("SELECT count(*) FROM stream_events")
        .fetch_one(state.pool())
        .await
        .unwrap();
    assert_eq!(events, 0);
    execute(state, &mira, &command).await.unwrap();
    server.close().await;
}

/// The open M2 decision on late commits: `Absent` must be the last word.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_from_an_older_epoch_commits_after_absent() {
    let Some(server) = server(vec![feature()]).await else {
        return;
    };
    allow(&server, "a", "mira").await;
    let (mira, _) = server.sign_in("mira").await;
    let state = &server.state;
    let old = call("late", server.now(), &add(&["a"], "hello"));
    server.advance(5_000);
    let new = call("late", server.now(), &add(&["a"], "hello"));
    assert_eq!(check(state, &mira, &new).await.unwrap(), None);
    let late = execute(state, &mira, &old).await.unwrap_err();
    assert_eq!(late.code(), Code::Expired);
    assert_eq!(items(&server).await, 0);
    let output = execute(state, &mira, &new).await.unwrap();
    // The other order: the old copy is told what happened.
    assert_eq!(execute(state, &mira, &old).await.unwrap(), output);

    // A copy that is still running makes the check wait for its result.
    let slow = call("slow", old.epoch, &add(&["a"], "slow"));
    let mut blocker = state.pool().begin().await.unwrap();
    sqlx::query("LOCK TABLE items IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *blocker)
        .await
        .unwrap();
    let running = tokio::spawn({
        let (state, mira, slow) = (state.clone(), mira.clone(), slow.clone());
        async move { execute(&state, &mira, &slow).await }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    let asked = tokio::spawn({
        let (state, mira) = (state.clone(), mira.clone());
        let again = call("slow", new.epoch, &add(&["a"], "slow"));
        async move { check(&state, &mira, &again).await }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!asked.is_finished());
    blocker.rollback().await.unwrap();
    let output = running.await.unwrap().unwrap();
    assert_eq!(asked.await.unwrap().unwrap(), Some(output));
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn epochs_and_sessions_end() {
    let Some(server) = server(vec![feature()]).await else {
        return;
    };
    allow(&server, "a", "mira").await;
    let (mira, token) = server.sign_in("mira").await;
    let state = &server.state;
    let old = call("op", server.now(), &add(&["a"], "hello"));
    server.advance(EPOCH_MS);
    let ended = execute(state, &mira, &old).await.unwrap_err();
    assert_eq!(ended.code(), Code::Expired);
    let fresh = call("op", server.now(), &add(&["a"], "hello"));
    execute(state, &mira, &fresh).await.unwrap();

    let mut socket = server.connect(&token).await;
    sqlx::query("UPDATE sessions SET revoked_at = 1")
        .execute(state.pool())
        .await
        .unwrap();
    let signed_out = execute(state, &mira, &fresh).await.unwrap_err();
    assert_eq!(signed_out.code(), Code::SignInRequired);
    let counted = query(state, &mira, "test.count", json!({})).await;
    assert_eq!(counted.unwrap_err().code(), Code::SignInRequired);
    socket.send(&Client::Command(fresh)).await;
    assert_eq!(
        socket.next().await,
        Some(Server::SignInRequired { reason: None })
    );
    assert_eq!(socket.next().await, None);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn streams_stay_whole_under_commands_that_cross() {
    let Some(server) = server(vec![feature()]).await else {
        return;
    };
    for list in ["a", "b"] {
        allow(&server, list, "mira").await;
    }
    let (mira, _) = server.sign_in("mira").await;
    let mut tasks = Vec::new();
    for i in 0..60 {
        let (state, mira) = (server.state.clone(), mira.clone());
        let lists = if i % 2 == 0 { ["a", "b"] } else { ["b", "a"] };
        let command = call(&format!("op-{i}"), server.now(), &add(&lists, "x"));
        tasks.push(tokio::spawn(async move {
            execute(&state, &mira, &command).await
        }));
    }
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    for stream in ["list:a", "list:b"] {
        let (count, first, last, head) = sqlx::query_as::<_, (i64, i64, i64, i64)>(
            "SELECT count(*), min(seq), max(seq), (SELECT head FROM stream_heads WHERE stream = $1)
             FROM stream_events WHERE stream = $1",
        )
        .bind(stream)
        .fetch_one(server.state.pool())
        .await
        .unwrap();
        assert_eq!((count, first, last, head), (60, 1, 60, 60));
    }
    server.close().await;
}

fn event(seq: i64, data: Option<&str>) -> Option<Server> {
    Some(Server::Event {
        stream: "list:a".into(),
        seq,
        kind: "added".into(),
        data: data.map(Value::from),
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_socket_follows_resumes_and_starts_over_after_a_gap() {
    let Some(server) = server(vec![feature()]).await else {
        return;
    };
    allow(&server, "a", "mira").await;
    let (mira, token) = server.sign_in("mira").await;
    let state = &server.state;
    let mut socket = server.connect(&token).await;
    socket.subscribe("list:a", None).await;
    let stream = || "list:a".to_string();
    let snapshot = |head, data| {
        Some(Server::Snapshot {
            stream: stream(),
            head,
            data,
        })
    };
    let ready = |cursor| {
        Some(Server::Ready {
            stream: stream(),
            cursor,
        })
    };
    assert_eq!(socket.next().await, snapshot(0, json!([])));
    assert_eq!(socket.next().await, ready(0));

    let send = call("one", socket.epoch, &add(&["a"], "one"));
    socket.send(&Client::Command(send)).await;
    assert!(matches!(socket.next().await, Some(Server::Done { .. })));
    assert_eq!(socket.next().await, event(1, Some("one")));
    // Hidden from this reader, and still counted.
    server.advance(1);
    let hidden = call("two", server.now(), &add(&["a"], "hidden"));
    execute(state, &mira, &hidden).await.unwrap();
    assert_eq!(socket.next().await, event(2, None));

    let mut other = server.connect(&token).await;
    other.subscribe("list:a", Some(1)).await;
    assert_eq!(other.next().await, event(2, None));
    assert_eq!(other.next().await, ready(2));

    sqlx::query("DELETE FROM stream_events WHERE seq = 1")
        .execute(state.pool())
        .await
        .unwrap();
    // From before the gap, from the future, and from a position that is current.
    for (cursor, first) in [
        (Some(0), snapshot(2, json!(["one", "hidden"]))),
        (Some(9), snapshot(2, json!(["one", "hidden"]))),
        (Some(2), ready(2)),
    ] {
        let mut socket = server.connect(&token).await;
        socket.subscribe("list:a", cursor).await;
        assert_eq!(socket.next().await, first, "{cursor:?}");
    }
    socket.send(&Client::Ping).await;
    assert_eq!(socket.next().await, Some(Server::Pong));
    socket.subscribe("nothing:a", None).await;
    let Some(Server::Closed { error, .. }) = socket.next().await else {
        panic!()
    };
    assert_eq!(error.code, Code::NotFound);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_arrives_once_a_revocation_has_answered() {
    let Some(server) = server(vec![feature()]).await else {
        return;
    };
    for user in ["mira", "theo"] {
        allow(&server, "a", user).await;
    }
    let (mira, _) = server.sign_in("mira").await;
    let (_, token) = server.sign_in("theo").await;
    let state = &server.state;
    let mut theo = server.connect(&token).await;
    theo.subscribe("list:a", None).await;
    theo.next().await;
    theo.next().await;
    let remove = Remove {
        list: "a".into(),
        user: Id::new("theo").unwrap(),
    };
    let started = Instant::now();
    execute(state, &mira, &call("remove", server.now(), &remove))
        .await
        .unwrap();
    assert!(started.elapsed() >= SETTLE);
    let after = call("after", server.now(), &add(&["a"], "secret"));
    execute(state, &mira, &after).await.unwrap();
    let Some(Server::Closed { error, .. }) = theo.next().await else {
        panic!()
    };
    assert_eq!(error.code, Code::NotFound);
    assert!(theo.quiet(Duration::from_secs(1)).await);
    theo.subscribe("list:a", Some(0)).await;
    assert!(matches!(theo.next().await, Some(Server::Closed { .. })));
    server.close().await;
}

fn done(op: &str, output: Value) -> Option<Server> {
    let op = Id::new(op).unwrap();
    Some(Server::Done { op, output })
}

/// Mira's socket, which follows list a, and Theo's, which follows list b.
async fn mira_and_theo(server: &Fixture) -> [Socket; 2] {
    let mut sockets = Vec::new();
    for (user, list) in [("mira", "a"), ("theo", "b")] {
        allow(server, list, user).await;
        let (_, token) = server.sign_in(user).await;
        let mut socket = server.connect(&token).await;
        socket.subscribe(&format!("list:{list}"), None).await;
        socket.next().await;
        assert!(matches!(socket.next().await, Some(Server::Ready { .. })));
        sockets.push(socket);
    }
    sockets.try_into().ok().unwrap()
}

fn without_theo(op: &str, epoch: i64) -> Call {
    let remove = Remove {
        list: "b".into(),
        user: Id::new("theo").unwrap(),
    };
    call(op, epoch, &remove)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_socket_goes_on_while_its_revoking_command_waits() {
    let Some(server) = server(vec![feature()]).await else {
        return;
    };
    let [mut mira, mut theo] = mira_and_theo(&server).await;
    allow(&server, "a", "zoe").await;
    allow(&server, "b", "zoe").await;
    let (zoe, _) = server.sign_in("zoe").await;
    let state = &server.state;

    let remove = without_theo("remove", mira.epoch);
    let started = Instant::now();
    mira.send(&Client::Command(remove.clone())).await;
    // So it is committed, and its answer waits from here on.
    assert!(matches!(theo.next().await, Some(Server::Closed { .. })));

    let written = Instant::now();
    let hello = call("hello", server.now(), &add(&["a"], "hello"));
    execute(state, &zoe, &hello).await.unwrap();
    assert_eq!(mira.next().await, event(1, Some("hello")));
    assert!(written.elapsed() < Duration::from_secs(1));
    // Asking what became of it doesn't bring the answer any earlier.
    let asked = Instant::now();
    mira.send(&Client::Check(remove)).await;
    mira.send(&Client::Ping).await;
    assert_eq!(mira.next().await, Some(Server::Pong));
    let own = call("own", mira.epoch, &add(&["a"], "own"));
    mira.send(&Client::Command(own)).await;
    let Some(Server::Done { op, .. }) = mira.next().await else {
        panic!("the second command wasn't answered");
    };
    assert_eq!(op.as_str(), "own");
    assert_eq!(mira.next().await, event(2, Some("own")));

    for since in [started, asked] {
        assert_eq!(mira.next().await, done("remove", Value::Null));
        assert!(since.elapsed() >= SETTLE);
    }
    let secret = call("secret", server.now(), &add(&["b"], "secret"));
    execute(state, &zoe, &secret).await.unwrap();
    assert!(theo.quiet(Duration::from_secs(1)).await);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_socket_with_many_waiting_answers_reads_on_later() {
    let Some(server) = server(vec![feature()]).await else {
        return;
    };
    let [mut mira, _theo] = mira_and_theo(&server).await;
    let started = Instant::now();
    let ops: Vec<String> = (0..20).map(|i| format!("remove-{i}")).collect();
    for op in &ops {
        let remove = without_theo(op, mira.epoch);
        mira.send(&Client::Command(remove)).await;
    }
    // Everyone is answered, in turn and not too early.
    for op in &ops {
        assert_eq!(mira.next().await, done(op, Value::Null));
        assert!(started.elapsed() >= SETTLE);
    }
    // The last four were read only after the first answers had left.
    assert!(started.elapsed() >= 2 * SETTLE);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_waits_is_dropped_with_its_session() {
    let Some(server) = server(vec![feature()]).await else {
        return;
    };
    let [mut mira, mut theo] = mira_and_theo(&server).await;
    let remove = without_theo("remove", mira.epoch);
    mira.send(&Client::Command(remove.clone())).await;
    assert!(matches!(theo.next().await, Some(Server::Closed { .. })));
    // Without a wake, so that only the check before the answer can notice.
    sqlx::query("UPDATE sessions SET revoked_at = 1 WHERE user_id = 'mira'")
        .execute(server.state.pool())
        .await
        .unwrap();
    assert_eq!(
        mira.next().await,
        Some(Server::SignInRequired { reason: None })
    );
    assert_eq!(mira.next().await, None);
    // The command stays done, and the next connection can ask about it.
    server.advance(1);
    let (_, token) = server.sign_in("mira").await;
    let mut again = server.connect(&token).await;
    again.send(&Client::Check(remove)).await;
    assert_eq!(again.next().await, done("remove", Value::Null));
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn signals_reach_the_others_and_only_readers() {
    let Some(server) = server(vec![feature()]).await else {
        return;
    };
    let mut sockets = Vec::new();
    for user in ["mira", "theo"] {
        allow(&server, "a", user).await;
        let (_, token) = server.sign_in(user).await;
        let mut socket = server.connect(&token).await;
        socket.subscribe("list:a", None).await;
        socket.next().await;
        socket.next().await;
        sockets.push(socket);
    }
    let (_, token) = server.sign_in("eve").await;
    let mut eve = server.connect(&token).await;
    let typing = |kind: &str| Client::Signal {
        stream: "list:a".into(),
        kind: kind.into(),
        data: json!({"forged": true}),
    };
    eve.send(&typing("typing")).await;
    assert!(sockets[1].quiet(Duration::from_millis(500)).await);
    sockets[0].send(&typing("unknown")).await;
    sockets[0].send(&typing("typing")).await;
    let expected = Server::Signal {
        stream: "list:a".into(),
        kind: "typing".into(),
        data: json!({"typing": true}),
    };
    assert_eq!(sockets[1].next().await, Some(expected));
    assert!(sockets[0].quiet(Duration::from_millis(500)).await);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn all_sockets_of_an_account_share_its_signals() {
    const SOCKETS: usize = 5;
    const EACH: usize = 20;
    let Some(server) = server(vec![feature()]).await else {
        return;
    };
    for user in ["mira", "theo"] {
        allow(&server, "a", user).await;
    }
    let follow = async |user: &str| {
        let (_, token) = server.sign_in(user).await;
        let mut socket = server.connect(&token).await;
        socket.subscribe("list:a", None).await;
        socket.next().await;
        socket.next().await;
        socket
    };
    let mut theo = follow("theo").await;
    let mut mira = Vec::new();
    for _ in 0..SOCKETS {
        mira.push(follow("mira").await);
    }
    let typing = || Client::Signal {
        stream: "list:a".into(),
        kind: "typing".into(),
        data: json!({}),
    };
    let typing: Vec<Client> = (0..EACH).map(|_| typing()).collect();
    let started = Instant::now();
    for socket in &mut mira {
        socket.send_all(&typing).await;
    }
    let mut heard = 0;
    while let Ok(frame) = tokio::time::timeout(Duration::from_secs(1), theo.next()).await {
        assert!(matches!(frame, Some(Server::Signal { .. })), "{frame:?}");
        heard += 1;
    }
    // 20 at once, and 20 more each second. Each socket for itself would have sent all of them.
    let most = 20 + 20 * (started.elapsed().as_secs() as usize + 1);
    assert!((20..=most).contains(&heard), "{heard} of at most {most}");
    server.close().await;
}

async fn enqueue(server: &Fixture, name: &str, key: Option<&str>) {
    sqlx::query(
        "INSERT INTO jobs (id, kind, key, payload, run_at, created_at)
         VALUES ($1, 'test.tally', $2, $3, $4, $4)",
    )
    .bind(aulora_backend::new_id(server.now()).as_str())
    .bind(key)
    .bind(json!({"name": name}))
    .bind(server.now())
    .execute(server.state.pool())
    .await
    .unwrap();
}

async fn runs(server: &Fixture, name: &str) -> i32 {
    sqlx::query_scalar("SELECT coalesce((SELECT count FROM runs WHERE name = $1), 0)")
        .bind(name)
        .fetch_one(server.state.pool())
        .await
        .unwrap()
}

async fn drain(server: &Fixture) {
    while run_next(&server.state).await.unwrap() {}
}

#[tokio::test(flavor = "multi_thread")]
async fn jobs_finish_repeat_retry_and_end_visibly() {
    let Some(server) = server(vec![feature()]).await else {
        return;
    };
    drain(&server).await;
    enqueue(&server, "works", None).await;
    enqueue(&server, "again", Some("again")).await;
    for name in ["fails", "panics"] {
        enqueue(&server, name, None).await;
    }
    // Two workers never run one job together.
    tokio::join!(drain(&server), drain(&server));
    assert_eq!(runs(&server, "works").await, 1);
    assert_eq!(runs(&server, "again").await, 2);
    for _ in 0..5 {
        server.advance(60_000);
        drain(&server).await;
    }
    // A try that fails takes its writes back.
    assert_eq!(runs(&server, "fails").await, 0);
    let left: Vec<(String, i32, String)> = sqlx::query_as(
        "SELECT payload->>'name', attempts, state FROM jobs WHERE kind = 'test.tally' ORDER BY 1",
    )
    .fetch_all(server.state.pool())
    .await
    .unwrap();
    let dead = |name: &str| (name.to_string(), 3, "dead".to_string());
    assert_eq!(left, [dead("fails"), dead("panics")]);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_job_moves_on_when_its_worker_dies() {
    let Some(server) = server(vec![feature()]).await else {
        return;
    };
    drain(&server).await;
    enqueue(&server, "works", None).await;
    // A worker that took the job and stopped.
    sqlx::query(
        "UPDATE jobs SET state = 'running', lease = 'gone', lease_until = $1, attempts = 1
         WHERE kind = 'test.tally'",
    )
    .bind(server.now() + 60_000)
    .execute(server.state.pool())
    .await
    .unwrap();
    drain(&server).await;
    assert_eq!(runs(&server, "works").await, 0);
    server.advance(60_000);
    drain(&server).await;
    assert_eq!(runs(&server, "works").await, 1);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bucket_refills_with_time() {
    let Some(server) = server(vec![]).await else {
        return;
    };
    let mut db = server.state.pool().acquire().await.unwrap();
    let now = server.now();
    for _ in 0..3 {
        limit::take(&mut db, now, "k", 3, 60).await.unwrap();
    }
    let refused = limit::take(&mut db, now, "k", 3, 60).await.unwrap_err();
    assert_eq!(refused.code(), Code::RateLimited);
    limit::take(&mut db, now, "other", 3, 60).await.unwrap();
    limit::take(&mut db, now + 1_000, "k", 3, 60).await.unwrap();
    assert!(limit::take(&mut db, now + 1_000, "k", 3, 60).await.is_err());
    drop(db);
    server.close().await;
}

/// Works only once somebody has written "well".
#[derive(Serialize, Deserialize)]
struct Beat {}
impl Job for Beat {
    const KIND: &'static str = "test.beat";
    const ATTEMPTS: i32 = 2;
    const EVERY: Option<Duration> = Some(Duration::from_secs(60));
    fn periodic() -> Option<Self> {
        Some(Self {})
    }
    async fn run(self, run: &Run) -> Result<()> {
        let done = sqlx::query(
            "INSERT INTO runs AS r SELECT 'beat', 1 FROM runs WHERE name = 'well'
             ON CONFLICT (name) DO UPDATE SET count = r.count + 1",
        )
        .execute(run.state.pool())
        .await?;
        match done.rows_affected() {
            0 => Err(Error::conflict("Not well yet.")),
            _ => Ok(()),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_periodic_job_gets_its_next_turn_whatever_went_wrong() {
    let Some(server) = server(vec![feature().job::<Beat>()]).await else {
        return;
    };
    // Far more often than it is tried.
    for _ in 0..10 {
        drain(&server).await;
        server.advance(60_000);
    }
    let (state, error) = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT state, error FROM jobs WHERE kind = 'test.beat'",
    )
    .fetch_one(server.state.pool())
    .await
    .unwrap();
    assert_eq!(
        (state.as_str(), error.as_deref()),
        ("queued", Some("Not well yet."))
    );
    sqlx::query("INSERT INTO runs VALUES ('well', 1)")
        .execute(server.state.pool())
        .await
        .unwrap();
    server.advance(60_000);
    drain(&server).await;
    assert_eq!(runs(&server, "beat").await, 1);
    server.close().await;
}

/// As a summary with a model that takes its time.
#[derive(Serialize, Deserialize)]
struct Slow {}
impl Job for Slow {
    const KIND: &'static str = "test.slow";
    const LANE: Lane = Lane::Models;
    async fn run(self, _: &Run) -> Result<()> {
        tokio::time::sleep(Duration::from_secs(120)).await;
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn slow_jobs_hold_up_only_their_own_kind() {
    let Some(server) = server(vec![feature().job::<Slow>()]).await else {
        return;
    };
    for i in 0..20 {
        sqlx::query(
            "INSERT INTO jobs (id, kind, payload, run_at, created_at)
             VALUES ($1, 'test.slow', '{}', 0, 0)",
        )
        .bind(format!("slow-{i}"))
        .execute(server.state.pool())
        .await
        .unwrap();
    }
    enqueue(&server, "works", None).await;
    spawn_workers(&server.state);
    let end = Instant::now() + Duration::from_secs(20);
    while runs(&server, "works").await == 0 {
        assert!(Instant::now() < end, "it waits for the slow ones");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let running = "SELECT count(*) FROM jobs WHERE kind = 'test.slow' AND state = 'running'";
    let running: i64 = sqlx::query_scalar(running)
        .fetch_one(server.state.pool())
        .await
        .unwrap();
    assert!(running < 5, "{running} at once");
    server.close().await;
}

/// `Absent` counts for two weeks of epochs, so the receipt behind it has to stay as long,
/// also if the first question about it is old.
#[tokio::test(flavor = "multi_thread")]
async fn a_fence_outlives_every_epoch_that_it_is_for() {
    let Some(server) = server(vec![feature()]).await else {
        return;
    };
    const DAY: i64 = 24 * 60 * 60 * 1000;
    allow(&server, "a", "mira").await;
    let (mira, _) = server.sign_in("mira").await;
    let state = &server.state;
    let hello = |epoch| call("late", epoch, &add(&["a"], "hello"));
    assert_eq!(
        check(state, &mira, &hello(server.now())).await.unwrap(),
        None
    );
    server.advance(29 * DAY);
    let late = hello(server.now());
    server.advance(DAY);
    assert_eq!(
        check(state, &mira, &hello(server.now())).await.unwrap(),
        None
    );
    // Old receipts are cleaned up meanwhile.
    server.advance(2 * DAY);
    drain(&server).await;
    let refused = execute(state, &mira, &late).await.unwrap_err();
    assert_eq!(refused.code(), Code::Expired);
    assert_eq!(items(&server).await, 0);
    execute(state, &mira, &hello(server.now())).await.unwrap();
    server.close().await;
}

/// So many events that nobody hears of, because their items aren't there.
async fn events(server: &Fixture, list: &str, count: i64) {
    for sql in [
        "INSERT INTO stream_events SELECT $1, n, 'added', '{}'::jsonb, $3
         FROM generate_series(1, $2::bigint) n",
        "INSERT INTO stream_heads (stream, head) SELECT $1, $2 WHERE $3::bigint > 0",
    ] {
        sqlx::query(sql)
            .bind(format!("list:{list}"))
            .bind(count)
            .bind(server.now())
            .execute(server.state.pool())
            .await
            .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_absence_in_one_stream_holds_up_nothing_else() {
    let Some(server) = server(vec![feature()]).await else {
        return;
    };
    for list in ["a", "b", "c"] {
        allow(&server, list, "mira").await;
    }
    events(&server, "a", 4_000).await;
    events(&server, "c", 5_001).await;
    let (_, token) = server.sign_in("mira").await;
    let mut socket = server.connect(&token).await;
    socket.subscribe("list:a", Some(0)).await;
    let own = call("own", socket.epoch, &add(&["b"], "own"));
    socket.send(&Client::Command(own)).await;
    socket.subscribe("list:b", None).await;
    let (mut seen, mut order) = (0, Vec::new());
    while order.len() < 3 {
        match socket.next().await.unwrap() {
            Server::Event { stream, seq, .. } if stream == "list:a" => {
                assert_eq!(seq, seen + 1);
                seen = seq;
            }
            Server::Done { .. } => order.push("done"),
            Server::Ready { stream, .. } if stream == "list:a" => order.push("a"),
            Server::Ready { stream, .. } if stream == "list:b" => order.push("b"),
            Server::Snapshot { stream, .. } => assert_eq!(stream, "list:b"),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!((seen, order), (4_000, vec!["done", "b", "a"]));
    // Too far behind: it starts over.
    socket.subscribe("list:c", Some(0)).await;
    let Some(Server::Snapshot { head, .. }) = socket.next().await else {
        panic!("it was read out");
    };
    assert_eq!(head, 5_001);
    server.close().await;
}

/// How often [`Counts`] was asked, for however many lists.
static ASKED: AtomicUsize = AtomicUsize::new(0);

/// How many items a list has. Nobody looks at it by itself.
struct Counts;
impl Stream for Counts {
    const PREFIX: &'static str = "count";
    const BESIDE: bool = true;
    async fn authorize(view: &mut View, key: &str) -> Result<()> {
        List::authorize(view, key).await
    }
    async fn allowed(view: &mut View, keys: &[String]) -> Result<Vec<bool>> {
        ASKED.fetch_add(1, Ordering::SeqCst);
        let user = view.caller.user.clone();
        let lists: Vec<String> = sqlx::query_scalar("SELECT list FROM readers WHERE user_id = $1")
            .bind(user.as_str())
            .fetch_all(view.db())
            .await?;
        Ok(keys.iter().map(|key| lists.contains(key)).collect())
    }
    async fn snapshot(_: &mut View, _: &str) -> Result<Value> {
        panic!("they are read together")
    }
    async fn snapshots(view: &mut View, keys: &[String]) -> Result<Vec<Value>> {
        ASKED.fetch_add(1, Ordering::SeqCst);
        let counts: Vec<i64> = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM items WHERE list = w.key)
             FROM unnest($1::text[]) WITH ORDINALITY AS w(key, place) ORDER BY w.place",
        )
        .bind(keys)
        .fetch_all(view.db())
        .await?;
        Ok(counts.into_iter().map(Value::from).collect())
    }
}

fn follow(stream: &str, cursor: Option<i64>) -> Client {
    Client::Subscribe {
        stream: stream.into(),
        cursor,
    }
}

/// A device asks for everything when it connects, in the order of the names.
#[tokio::test(flavor = "multi_thread")]
async fn what_arrives_together_is_opened_together_and_the_screen_comes_first() {
    let Some(server) = server(vec![feature().stream::<Counts>()]).await else {
        return;
    };
    for list in ["a", "b", "c"] {
        allow(&server, list, "mira").await;
    }
    let (mira, token) = server.sign_in("mira").await;
    let wanted = call("one", server.now(), &add(&["a", "b", "b"], "one"));
    execute(&server.state, &mira, &wanted).await.unwrap();
    let mut socket = server.connect(&token).await;
    let asked = ASKED.load(Ordering::SeqCst);
    socket
        .send_all(&[
            follow("count:a", None),
            follow("count:b", None),
            follow("count:hidden", None),
            follow("count:c", Some(0)),
            follow("list:a", None),
            follow("list:b", Some(1)),
            Client::Ping,
        ])
        .await;
    let mut found = Vec::new();
    loop {
        found.push(match socket.next().await.unwrap() {
            Server::Snapshot { stream, data, .. } => format!("{stream} is {data}"),
            Server::Event { stream, seq, .. } => format!("{stream} has {seq}"),
            Server::Ready { stream, cursor } => format!("{stream} is ready at {cursor}"),
            Server::Closed { stream, error } => format!("{stream}: {:?}", error.code),
            Server::Pong => break,
            other => panic!("{other:?}"),
        });
    }
    let expected = [
        r#"list:a is ["one"]"#,
        "list:a is ready at 1",
        "list:b has 2",
        "list:b is ready at 2",
        "count:a is 1",
        "count:a is ready at 0",
        "count:b is 2",
        "count:b is ready at 0",
        "count:hidden: NotFound",
        // This device had everything already.
        "count:c is ready at 0",
    ];
    assert_eq!(found, expected);
    // Once for who may see them, and once for what they are.
    assert_eq!(ASKED.load(Ordering::SeqCst) - asked, 2);

    // Whoever asks twice hears it twice, and afterwards each change once.
    let again = [follow("list:c", None), follow("list:c", None)];
    socket.send_all(&again).await;
    for _ in 0..2 {
        assert!(matches!(socket.next().await, Some(Server::Snapshot { .. })));
        assert!(matches!(socket.next().await, Some(Server::Ready { .. })));
    }
    let more = call("two", server.now(), &add(&["c"], "two"));
    execute(&server.state, &mira, &more).await.unwrap();
    assert!(matches!(
        socket.next().await,
        Some(Server::Event { seq: 1, .. })
    ));
    assert!(socket.quiet(Duration::from_millis(300)).await);
    server.close().await;
}

/// In how many transactions [`Heavy`] was read, because each asks once who may follow it.
static READ: AtomicUsize = AtomicUsize::new(0);

/// Like [`Counts`], with events that say much.
struct Heavy;
impl Stream for Heavy {
    const PREFIX: &'static str = "heavy";
    const BESIDE: bool = true;
    async fn authorize(_: &mut View, _: &str) -> Result<()> {
        Ok(())
    }
    async fn allowed(_: &mut View, keys: &[String]) -> Result<Vec<bool>> {
        READ.fetch_add(1, Ordering::SeqCst);
        Ok(vec![true; keys.len()])
    }
    async fn snapshot(_: &mut View, _: &str) -> Result<Value> {
        panic!("nobody starts over")
    }
}

/// All that one transaction read has to be written within two seconds, also to a phone.
#[tokio::test(flavor = "multi_thread")]
async fn much_to_catch_up_on_beside_the_screen_takes_more_than_one_transaction() {
    let Some(server) = server(vec![feature().stream::<Heavy>()]).await else {
        return;
    };
    let streams = ["heavy:a", "heavy:b", "heavy:c"];
    for stream in streams {
        for sql in [
            "INSERT INTO stream_events
             SELECT $1::text, n, 'added', jsonb_build_object('text', repeat('x', 1000)), 1
             FROM generate_series(1, 100) n",
            "INSERT INTO stream_heads (stream, head) VALUES ($1, 100)",
        ] {
            let pool = server.state.pool();
            sqlx::query(sql).bind(stream).execute(pool).await.unwrap();
        }
    }
    let (_, token) = server.sign_in("mira").await;
    let mut socket = server.connect(&token).await;
    socket
        .send_all(&streams.map(|stream| follow(stream, Some(0))))
        .await;
    for stream in streams {
        for n in 1..=100 {
            let Some(Server::Event {
                stream: of, seq, ..
            }) = socket.next().await
            else {
                panic!("{stream} lacks {n}");
            };
            assert_eq!((of.as_str(), seq), (stream, n));
        }
        let ready = Server::Ready {
            stream: stream.into(),
            cursor: 100,
        };
        assert_eq!(socket.next().await, Some(ready));
    }
    // Each has 100 KB, which is enough for one.
    assert_eq!(READ.load(Ordering::SeqCst), streams.len());
    server.close().await;
}

/// A question that takes its time.
#[derive(Serialize, Deserialize)]
struct Ponder {
    seconds: f64,
}
impl Query for Ponder {
    const NAME: &'static str = "test.ponder";
    type Output = ();
}
impl Answer for Ponder {
    async fn run(self, view: &mut View) -> Result<()> {
        sqlx::query("SELECT pg_sleep($1)")
            .bind(self.seconds)
            .execute(view.db())
            .await?;
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn one_account_leaves_room_for_the_others() {
    let Some(server) = server(vec![feature().query::<Ponder>()]).await else {
        return;
    };
    let (mira, token) = server.sign_in("mira").await;
    let (theo, _) = server.sign_in("theo").await;
    let mut asked = tokio::task::JoinSet::new();
    for _ in 0..24 {
        let (state, mira) = (server.state.clone(), mira.clone());
        let args = json!({"seconds": 1.0});
        asked.spawn(async move { query(&state, &mira, "test.ponder", args).await });
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let started = Instant::now();
    let counted = query(&server.state, &theo, "test.count", json!({})).await;
    assert_eq!(counted.unwrap(), 0);
    assert!(started.elapsed() < Duration::from_millis(700));
    // Hers wait for each other, and all are answered.
    for answer in asked.join_all().await {
        answer.unwrap();
    }

    let mut sockets = Vec::new();
    for _ in 0..64 {
        sockets.push(server.connect(&token).await);
    }
    let sync = format!("http://{}/v2/sync", server.address);
    let one_more = async || {
        let request = reqwest::Client::new().get(&sync).bearer_auth(&token);
        let request = request
            .header("connection", "upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", "AAAAAAAAAAAAAAAAAAAAAA==");
        request.send().await.unwrap().status().as_u16()
    };
    assert_eq!(one_more().await, 429);
    drop(sockets);
    // The server notices each closed socket in a moment.
    let end = Instant::now() + Duration::from_secs(20);
    while one_more().await != 101 {
        assert!(Instant::now() < end, "the places never came back");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_answer_doesnt_arrive_after_a_revocation_has_answered() {
    let Some(server) = server(vec![feature().query::<Ponder>()]).await else {
        return;
    };
    allow(&server, "a", "theo").await;
    let mut people = Vec::new();
    for user in ["mira", "theo", "zoe"] {
        people.push(server.sign_in(user).await.0);
    }
    let state = &server.state;
    let slow = async |who: usize| {
        let args = json!({"seconds": 3.5});
        query(state, &people[who], "test.ponder", args).await
    };
    let remove = Remove {
        list: "a".into(),
        user: Id::new("theo").unwrap(),
    };
    let remove = call("remove", server.now(), &remove);
    let revoked = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        execute(state, &people[0], &remove).await.unwrap();
    };
    let (theo, zoe, ()) = tokio::join!(slow(1), slow(2), revoked);
    // He asks again and gets what he may see now. Nothing has changed for her.
    assert_eq!(theo.unwrap_err().code(), Code::Unavailable);
    zoe.unwrap();
    server.close().await;
}

/// All subscriptions are checked at once. What has no news stays silent, what was missed
/// still arrives, and what is refused is closed.
#[tokio::test(flavor = "multi_thread")]
async fn a_check_of_everything_finds_what_was_missed_and_what_is_over() {
    let Some(server) = server(vec![feature()]).await else {
        return;
    };
    for list in ["a", "b", "c", "d"] {
        allow(&server, list, "theo").await;
    }
    let (mira, _) = server.sign_in("mira").await;
    let (_, token) = server.sign_in("theo").await;
    let mut theo = server.connect(&token).await;
    for list in ["a", "b", "c"] {
        theo.subscribe(&format!("list:{list}"), None).await;
        theo.next().await;
        assert!(matches!(theo.next().await, Some(Server::Ready { .. })));
    }
    // Without a wake, as if Postgres had lost it.
    events(&server, "b", 1).await;
    sqlx::query("DELETE FROM readers WHERE list = 'c' AND user_id = 'theo'")
        .execute(server.state.pool())
        .await
        .unwrap();
    assert!(theo.quiet(Duration::from_millis(500)).await);
    // His access changes somewhere else, which this socket doesn't follow.
    let remove = Remove {
        list: "d".into(),
        user: Id::new("theo").unwrap(),
    };
    let started = Instant::now();
    let remove = call("remove", server.now(), &remove);
    let news = async { (theo.next().await, started.elapsed()) };
    let (answered, (first, waited)) = tokio::join!(execute(&server.state, &mira, &remove), news);
    answered.unwrap();
    let Some(Server::Event { stream, seq, .. }) = first else {
        panic!("{first:?}");
    };
    assert_eq!((stream.as_str(), seq), ("list:b", 1));
    assert!(waited < Duration::from_secs(1), "{waited:?}");
    let Some(Server::Closed { stream, .. }) = theo.next().await else {
        panic!("it goes on");
    };
    assert_eq!(stream, "list:c");
    assert!(theo.quiet(Duration::from_millis(500)).await);
    server.close().await;
}

/// Gives up on this at the moment when it waits for the `times`th time, as when a connection
/// closes or a timeout passes. Nothing if it was done before that.
async fn broken_off<F: Future>(future: F, times: usize) -> Option<F::Output> {
    let mut future = Box::pin(future);
    let mut waited = 0;
    poll_fn(move |cx| match future.as_mut().poll(cx) {
        Poll::Ready(output) => Poll::Ready(Some(output)),
        Poll::Pending => {
            waited += 1;
            if waited < times {
                Poll::Pending
            } else {
                Poll::Ready(None)
            }
        }
    })
    .await
}

/// A person can close a page at any moment. The next one gets the same connection, and what
/// they write would be in a transaction that nobody commits.
#[tokio::test(flavor = "multi_thread")]
async fn whoever_breaks_off_leaves_no_transaction_to_the_next_one() {
    const NAME: &str = "broken off";
    let Some(server) = server(vec![feature()]).await else {
        return;
    };
    allow(&server, "a", "mira").await;
    let (mira, _) = server.sign_in("mira").await;
    // The same server with few connections. One of them listens, so two are for requests.
    let options = sqlx::postgres::PgConnectOptions::clone(&server.state.pool().connect_options());
    let pool = PgPoolOptions::new()
        .max_connections(3)
        .connect_with(options.application_name(NAME))
        .await
        .unwrap();
    let settings = server.state.settings().clone();
    let (_, state) = start(pool, settings, vec![feature()]).await.unwrap();
    let pool = state.pool();

    let mut saved = 0;
    for what in ["begin", "query", "command"] {
        for times in 1.. {
            assert!(times < 1_000, "{what} never ends");
            let done = match what {
                "begin" => broken_off(pool.begin(), times).await.is_some(),
                "query" => {
                    let count = query(&state, &mira, CountItems::NAME, json!({}));
                    broken_off(count, times).await.is_some()
                }
                _ => {
                    let op = format!("op-{times}");
                    let command = call(&op, server.now(), &add(&["a"], "hello"));
                    let run = execute(&state, &mira, &command);
                    broken_off(run, times).await.is_some()
                }
            };
            // Both of them, whichever had the request.
            let mut both = [pool.acquire().await.unwrap(), pool.acquire().await.unwrap()];
            for db in &mut both {
                sqlx::query("INSERT INTO runs VALUES ($1, 1)")
                    .bind(format!("kept-{saved}"))
                    .execute(&mut **db)
                    .await
                    .unwrap();
                saved += 1;
            }
            // Seen from a connection of the other server.
            let (open, there): (i64, i64) = sqlx::query_as(
                "SELECT (SELECT count(*) FROM pg_stat_activity WHERE application_name = $1
                        AND datname = current_database() AND state LIKE 'idle in transaction%'),
                    (SELECT count(*) FROM runs)",
            )
            .bind(NAME)
            .fetch_one(server.state.pool())
            .await
            .unwrap();
            assert_eq!(
                (open, there),
                (0, saved),
                "open transactions and saved rows, after {what} was broken off at wait {times}"
            );
            if done {
                break;
            }
        }
    }
    pool.close().await;
    server.close().await;
}
