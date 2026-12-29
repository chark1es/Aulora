//! Profiles, notes and presence, over real sockets where they matter.
use super::{
    presence::{APART, GRACE_MS, LEASE_MS, renew, shown},
    standings,
};
use crate::{
    Result, State, execute, modules, new_id, query, run_next, start,
    support::{Fixture, Socket, call, server},
};
use aulora_api::{
    Client, Code, Command, Id, Query, Server,
    access::{Kick, SetNickname, TimeOut},
    people::*,
};
use sqlx::AssertSqlSafe;
use std::time::Duration;

const MINUTE: i64 = 60_000;

fn id(name: &str) -> Id {
    Id::new(name).unwrap()
}

async fn sql(server: &Fixture, text: &str) {
    sqlx::raw_sql(AssertSqlSafe(text))
        .execute(server.state.pool())
        .await
        .unwrap();
}

/// `owner`, `mira`, `theo` and `zoe` are members, `stranger` isn't. Zoe holds
/// two roles that are shown separately.
async fn workspace() -> Option<Fixture> {
    let server = server(modules()).await?;
    for name in ["owner", "mira", "theo", "zoe", "stranger"] {
        server.sign_in(name).await;
    }
    // 1025 is ViewChannel and ChangeOwnNickname, 128 is Kick.
    sql(
        &server,
        "UPDATE workspace SET id = 'w', claimed_at = 1;
         INSERT INTO roles (id, name, position, permissions, hoisted) VALUES
            ('everyone', 'everyone', 0, 1025, true), ('plain', 'plain', 9, 0, false),
            ('crew', 'crew', 3, 0, true), ('leads', 'leads', 5, 128, true);
         INSERT INTO members (user_id, owner, joined_at) VALUES ('owner', true, 1),
            ('mira', false, 2), ('theo', false, 3), ('zoe', false, 4);
         INSERT INTO member_roles VALUES ('zoe', 'crew'), ('zoe', 'leads'), ('mira', 'plain');
         INSERT INTO accounts (user_id, email, name, created_at) VALUES
            ('owner', 'owner@example.com', 'Olive', 1), ('mira', 'mira@example.com', 'Mira', 1),
            ('theo', 'theo@example.com', 'Theo', 1), ('zoe', 'zoe@example.com', 'Zoe', 1),
            ('stranger', 'stranger@example.com', 'Sam', 1);",
    )
    .await;
    Some(server)
}

async fn run<C: Command>(server: &Fixture, user: &str, command: C) -> Result<C::Output> {
    let (caller, _) = server.sign_in(user).await;
    let op = new_id(server.now()).to_string();
    let output = execute(&server.state, &caller, &call(&op, server.now(), &command)).await?;
    Ok(serde_json::from_value(output)?)
}

async fn ask<Q: Query>(server: &Fixture, user: &str, question: Q) -> Result<Q::Output> {
    let (caller, _) = server.sign_in(user).await;
    let args = serde_json::to_value(question)?;
    let output = query(&server.state, &caller, Q::NAME, args).await?;
    Ok(serde_json::from_value(output)?)
}

fn code<T: std::fmt::Debug>(result: Result<T>) -> Code {
    result.unwrap_err().code()
}

async fn drain(state: &State) {
    while run_next(state).await.unwrap() {}
}

async fn status(server: &Fixture, asks: &str, about: &str) -> Status {
    let users = vec![id(about)];
    let found = ask(server, asks, GetPresence { users }).await.unwrap();
    found[0].status
}

/// Waits for something that happens beside the test, such as a closing socket.
async fn until(server: &Fixture, condition: &str) {
    // Longer than two writes of the same account are apart.
    for _ in 0..600 {
        let done: bool = sqlx::query_scalar(AssertSqlSafe(condition))
            .fetch_one(server.state.pool())
            .await
            .unwrap();
        if done {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("this never came true: {condition}");
}

async fn connect(server: &Fixture, user: &str) -> Socket {
    let (_, token) = server.sign_in(user).await;
    let mut socket = server.connect(&token).await;
    // The answer comes after the connection was written down.
    socket.send(&Client::Ping).await;
    assert_eq!(socket.next().await, Some(Server::Pong));
    socket
}

/// The next change of presence on a subscribed socket.
async fn change(socket: &mut Socket) -> Vec<(String, Status)> {
    loop {
        match socket.next().await.expect("the socket closed") {
            Server::Event {
                kind,
                data: Some(data),
                ..
            } if kind == "presence" => {
                let list: Vec<Presence> = serde_json::from_value(data).unwrap();
                return list
                    .into_iter()
                    .map(|one| (one.user.to_string(), one.status))
                    .collect();
            }
            Server::Closed { error, .. } => panic!("closed: {error:?}"),
            _ => {}
        }
    }
}

async fn follow(server: &Fixture, user: &str) -> Socket {
    let mut socket = connect(server, user).await;
    socket.subscribe("people", None).await;
    loop {
        if let Some(Server::Ready { .. }) = socket.next().await {
            return socket;
        }
    }
}

#[test]
fn a_choice_goes_before_the_devices() {
    use Choice::{Automatic, Dnd, Idle, Invisible};
    for (choice, gone, idle, active) in [
        (Automatic, Status::Offline, Status::Idle, Status::Online),
        (Idle, Status::Idle, Status::Idle, Status::Idle),
        (Dnd, Status::Dnd, Status::Dnd, Status::Dnd),
        (Invisible, Status::Offline, Status::Offline, Status::Offline),
    ] {
        assert_eq!(shown(choice, false, false), gone);
        assert_eq!(shown(choice, true, false), idle);
        assert_eq!(shown(choice, true, true), active);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn profiles_are_sealed_and_only_for_members() {
    let Some(server) = workspace().await else {
        return;
    };
    let bio = |text: &str| SetBio { bio: text.into() };
    run(&server, "mira", bio("  Climbs\nmountains "))
        .await
        .unwrap();
    let name = |name: &str| SetName { name: name.into() };
    run(&server, "mira", name("Mira  Vale")).await.unwrap();
    let get = |user: &str| GetProfile { user: id(user) };
    let profile = ask(&server, "theo", get("mira")).await.unwrap();
    assert_eq!(profile.bio.as_deref(), Some("Climbs\nmountains"));
    assert_eq!(profile.person.name.as_deref(), Some("Mira Vale"));
    let stored: String = sqlx::query_scalar("SELECT bio FROM profiles WHERE user_id = 'mira'")
        .fetch_one(server.state.pool())
        .await
        .unwrap();
    assert!(aulora_crypto::is_sealed(&stored));

    assert_eq!(
        code(ask(&server, "stranger", get("mira")).await),
        Code::Denied
    );
    assert_eq!(
        code(ask(&server, "theo", get("stranger")).await),
        Code::NotFound
    );
    assert_eq!(code(run(&server, "stranger", bio("x")).await), Code::Denied);
    assert_eq!(
        code(run(&server, "mira", bio(&"x".repeat(501))).await),
        Code::Invalid
    );
    assert_eq!(code(run(&server, "mira", name(" ")).await), Code::Invalid);
    run(&server, "mira", bio(" ")).await.unwrap();
    assert_eq!(ask(&server, "theo", get("mira")).await.unwrap().bio, None);

    // The right for nicknames also covers the account's name.
    sql(
        &server,
        "UPDATE roles SET permissions = 1 WHERE id = 'everyone'",
    )
    .await;
    assert_eq!(
        code(run(&server, "mira", name("Other")).await),
        Code::Denied
    );
    run(&server, "mira", bio("still fine")).await.unwrap();
    let quiet = TimeOut {
        user: id("mira"),
        duration_ms: Some(MINUTE),
    };
    run(&server, "owner", quiet).await.unwrap();
    assert_eq!(code(run(&server, "mira", bio("x")).await), Code::Denied);
    assert_eq!(
        code(run(&server, "mira", RemoveAvatar {}).await),
        Code::Denied
    );
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn people_who_left_are_named_only_to_moderators() {
    let Some(server) = workspace().await else {
        return;
    };
    let both = || PeopleById {
        users: vec![id("stranger"), id("mira"), id("mira"), id("nobody")],
    };
    let names = |people: Vec<Person>| -> Vec<Option<String>> {
        people.into_iter().map(|person| person.name).collect()
    };
    let seen = names(ask(&server, "theo", both()).await.unwrap());
    assert_eq!(seen, [Some("Mira".to_owned())]);
    let seen = names(ask(&server, "owner", both()).await.unwrap());
    assert_eq!(seen, [Some("Sam".to_owned()), Some("Mira".to_owned())]);
    let many = PeopleById {
        users: (0..=MAX_LOOKUP).map(|n| id(&format!("u{n}"))).collect(),
    };
    assert_eq!(code(ask(&server, "theo", many).await), Code::Invalid);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_directory_has_everyone_once_and_finds_them() {
    let Some(server) = workspace().await else {
        return;
    };
    let list = async |section: Section, search: Option<&str>| -> Vec<String> {
        let question = Directory {
            section,
            search: search.map(str::to_owned),
            after: None,
        };
        let page = ask(&server, "mira", question).await.unwrap();
        assert!(page.next.is_none());
        page.items.iter().map(|p| p.user.to_string()).collect()
    };
    let _zoe = connect(&server, "zoe").await;
    let _theo = connect(&server, "theo").await;
    let nickname = SetNickname {
        user: id("theo"),
        nickname: Some("Ämil".into()),
        before: None,
    };
    run(&server, "theo", nickname).await.unwrap();
    // The highest of the roles that are shown, and only while online.
    assert_eq!(list(Section::Role(id("leads")), None).await, ["zoe"]);
    assert!(list(Section::Role(id("crew")), None).await.is_empty());
    assert_eq!(list(Section::Online, None).await, ["theo"]);
    assert_eq!(list(Section::Offline, None).await, ["mira", "owner"]);
    assert_eq!(list(Section::All, None).await.len(), 4);
    let counts = ask(&server, "mira", Sections {}).await.unwrap();
    let count = |section, count| SectionCount { section, count };
    assert_eq!(
        counts,
        [
            count(Section::Role(id("leads")), 1),
            count(Section::Online, 1),
            count(Section::Offline, 2),
        ]
    );
    // By nickname and by name, in any case, and nothing is a pattern.
    assert_eq!(list(Section::All, Some("MIL")).await, ["theo"]);
    assert_eq!(list(Section::All, Some("theo")).await, ["theo"]);
    assert!(list(Section::All, Some("%")).await.is_empty());
    let hidden = ask(&server, "stranger", Sections {}).await;
    assert_eq!(code(hidden), Code::Denied);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_directory_is_paged_without_gaps() {
    let Some(server) = workspace().await else {
        return;
    };
    // Many share a name, so the ID has to decide between them.
    sql(
        &server,
        "INSERT INTO users (id, created_at) SELECT 'p' || n, 1 FROM generate_series(1, 230) n;
         INSERT INTO members (user_id, joined_at, nickname)
            SELECT 'p' || n, 5, 'Sam ' || n % 3 FROM generate_series(1, 230) n;",
    )
    .await;
    let mut seen = std::collections::BTreeSet::new();
    let (mut after, mut total) = (None, 0);
    loop {
        let question = Directory {
            section: Section::All,
            search: None,
            after,
        };
        let page = ask(&server, "mira", question).await.unwrap();
        total += page.items.len();
        seen.extend(page.items.into_iter().map(|person| person.user));
        after = page.next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!((total, seen.len()), (234, 234));
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_note_is_for_its_author_alone() {
    let Some(server) = workspace().await else {
        return;
    };
    let write = |body: &str, seen: Option<i64>| WriteNote {
        about: id("theo"),
        body: body.into(),
        seen,
    };
    let about = |user: &str| GetNote { about: id(user) };
    let first = run(&server, "mira", write("likes tea", None))
        .await
        .unwrap();
    let second = write("likes coffee", first);
    let second = run(&server, "mira", second).await.unwrap();
    // At the same millisecond it is another version, too.
    assert!(second > first);
    let note = ask(&server, "mira", about("theo")).await.unwrap().unwrap();
    assert_eq!(Some(note.updated_at), second);
    assert_eq!(note.body.as_deref(), Some("likes coffee"));
    for other in ["theo", "owner"] {
        assert_eq!(ask(&server, other, about("theo")).await.unwrap(), None);
        let all = ask(&server, other, Notes { after: None }).await.unwrap();
        assert!(all.items.is_empty());
    }
    let stored: String = sqlx::query_scalar("SELECT body FROM member_notes")
        .fetch_one(server.state.pool())
        .await
        .unwrap();
    // In exactly the envelope and under the name that 1.x used.
    let context = aulora_crypto::Context::user_note("mira", "theo");
    let opened = server.state.keys().open_string(&context, &stored);
    assert_eq!(opened.ok().as_deref(), Some("likes coffee"));
    let long = write(&"x".repeat(MAX_NOTE + 1), second);
    assert_eq!(code(run(&server, "mira", long).await), Code::Invalid);
    let nobody = WriteNote {
        about: id("nobody"),
        body: "x".into(),
        seen: None,
    };
    assert_eq!(code(run(&server, "mira", nobody).await), Code::NotFound);
    let gone = run(&server, "mira", write("", second)).await.unwrap();
    assert_eq!(gone, None);
    assert_eq!(ask(&server, "mira", about("theo")).await.unwrap(), None);
    server.close().await;
}

/// Neither of them loses words that it hasn't seen.
#[tokio::test(flavor = "multi_thread")]
async fn two_devices_dont_overwrite_each_other_s_note() {
    let Some(server) = workspace().await else {
        return;
    };
    let write = async |body: &str, seen: Option<i64>| {
        let note = WriteNote {
            about: id("theo"),
            body: body.into(),
            seen,
        };
        run(&server, "mira", note).await
    };
    let body = async || {
        let about = id("theo");
        let note = ask(&server, "mira", GetNote { about }).await.unwrap();
        note.and_then(|note| note.body)
    };
    // Both begin with none, at the same moment.
    let (one, two) = tokio::join!(write("one", None), write("two", None));
    let (first, words, refused) = match (one, two) {
        (Ok(first), refused) => (first, "one", refused),
        (refused, two) => (two.unwrap(), "two", refused),
    };
    assert_eq!(code(refused), Code::Conflict);
    assert_eq!(body().await.as_deref(), Some(words));
    // Both change the same one.
    let (one, two) = tokio::join!(write("three", first), write("four", first));
    assert!(one.is_ok() != two.is_ok());
    let second = one.or(two).unwrap();
    let now = body().await;
    // One can't remove what it hasn't seen, or put something there again.
    assert_eq!(code(write("", first).await), Code::Conflict);
    assert_eq!(code(write("", None).await), Code::Conflict);
    assert_eq!(body().await, now);
    assert_eq!(write(" ", second).await.unwrap(), None);
    assert_eq!(code(write("five", second).await), Code::Conflict);
    // Both removed it, and that is no difference.
    assert_eq!(write("", second).await.unwrap(), None);
    assert_eq!(body().await, None);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_is_there_while_one_device_is() {
    let Some(server) = workspace().await else {
        return;
    };
    let mut theo = follow(&server, "theo").await;
    let mut laptop = connect(&server, "mira").await;
    assert_eq!(change(&mut theo).await, [("mira".into(), Status::Online)]);
    let phone = connect(&server, "mira").await;
    // Idle only when nobody is at any of them.
    laptop.send(&Client::Activity { active: false }).await;
    until(
        &server,
        "SELECT count(*) = 1 FROM presence_connections WHERE user_id = 'mira' AND NOT active",
    )
    .await;
    assert_eq!(status(&server, "theo", "mira").await, Status::Online);
    drop(phone);
    let gone = "SELECT count(*) = 1 FROM presence_connections WHERE gone_at IS NOT NULL";
    until(&server, gone).await;
    server.advance(GRACE_MS);
    drain(&server.state).await;
    assert_eq!(change(&mut theo).await, [("mira".into(), Status::Idle)]);
    laptop.send(&Client::Activity { active: true }).await;
    assert_eq!(change(&mut theo).await, [("mira".into(), Status::Online)]);

    // Someone who is back within moments never left.
    drop(laptop);
    until(&server, gone).await;
    let left_at = server.now();
    drain(&server.state).await;
    let again = connect(&server, "mira").await;
    server.advance(GRACE_MS);
    drain(&server.state).await;
    assert_eq!(status(&server, "theo", "mira").await, Status::Online);
    drop(again);
    until(&server, gone).await;
    server.advance(GRACE_MS);
    drain(&server.state).await;
    assert_eq!(change(&mut theo).await, [("mira".into(), Status::Offline)]);
    let user = id("mira");
    let profile = ask(&server, "theo", GetProfile { user }).await.unwrap();
    assert_eq!(profile.last_online_at, Some(left_at + GRACE_MS));
    server.close().await;
}

/// Every socket of one account wants to change the same row.
#[tokio::test(flavor = "multi_thread")]
async fn many_devices_of_one_person_hold_up_nobody_else() {
    let Some(server) = workspace().await else {
        return;
    };
    let mut theo = follow(&server, "theo").await;
    let (_, token) = server.sign_in("mira").await;
    let mut sockets = Vec::new();
    for _ in 0..64 {
        sockets.push(server.connect(&token).await);
    }
    until(&server, "SELECT count(*) = 65 FROM presence_connections").await;
    assert_eq!(change(&mut theo).await, [("mira".into(), Status::Online)]);
    let events = async || -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM stream_events WHERE stream = 'people'")
            .fetch_one(server.state.pool())
            .await
            .unwrap()
    };
    let before = events().await;

    // As if the database were very slow with this one row.
    let mut held = server.state.pool().begin().await.unwrap();
    sqlx::query("SELECT 1 FROM presence WHERE user_id = 'mira' FOR UPDATE")
        .execute(&mut *held)
        .await
        .unwrap();
    for turn in 0..30 {
        for socket in &mut sockets {
            let active = turn % 2 == 1;
            socket.send(&Client::Activity { active }).await;
        }
    }
    // Their frames have all been read, and none of them waits for the database.
    for socket in &mut sockets {
        socket.send(&Client::Ping).await;
        assert_eq!(socket.next().await, Some(Server::Pong));
    }
    let waiting: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_stat_activity
         WHERE datname = current_database() AND wait_event_type = 'Lock'",
    )
    .fetch_one(server.state.pool())
    .await
    .unwrap();
    assert!(waiting <= 1, "{waiting} connections wait for one person");
    for _ in 0..20 {
        let asked = tokio::time::timeout(Duration::from_secs(3), status(&server, "theo", "zoe"));
        assert_eq!(asked.await.expect("it took too long"), Status::Offline);
    }
    let started = std::time::Instant::now();
    held.rollback().await.unwrap();

    // The last thing they say counts, however much came before it.
    for turn in 0..31 {
        for socket in &mut sockets {
            let active = turn % 2 == 1;
            socket.send(&Client::Activity { active }).await;
        }
    }
    for socket in &mut sockets {
        socket.send(&Client::Ping).await;
        assert_eq!(socket.next().await, Some(Server::Pong));
    }
    // A write that began before that can still say something older.
    tokio::time::sleep(APART + Duration::from_secs(1)).await;
    let idle = "SELECT count(*) = 64 FROM presence_connections
        WHERE user_id = 'mira' AND NOT active";
    until(&server, idle).await;
    assert_eq!(status(&server, "theo", "mira").await, Status::Idle);
    let most = started.elapsed().as_secs() / APART.as_secs() + 2;
    let told = events().await - before;
    assert!(told as u64 <= most, "{told} events, and {most} are enough");
    sockets[0].send(&Client::Activity { active: true }).await;
    let one = "SELECT count(*) = 1 FROM presence_connections WHERE user_id = 'mira' AND active";
    until(&server, one).await;
    assert_eq!(status(&server, "theo", "mira").await, Status::Online);

    // Whoever has used up their changes goes offline all the same.
    while server.state.usage().change(&id("mira")).is_ok() {}
    drop(sockets);
    let gone = "SELECT count(*) = 64 FROM presence_connections WHERE gone_at IS NOT NULL";
    until(&server, gone).await;
    server.advance(GRACE_MS);
    drain(&server.state).await;
    assert_eq!(status(&server, "theo", "mira").await, Status::Offline);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_members_have_a_presence() {
    let Some(server) = workspace().await else {
        return;
    };
    let mut theo = follow(&server, "theo").await;
    let mut sam = connect(&server, "stranger").await;
    for active in [false, true, false] {
        sam.send(&Client::Activity { active }).await;
    }
    sam.send(&Client::Ping).await;
    assert_eq!(sam.next().await, Some(Server::Pong));
    let choice = Choice::Dnd;
    let refused = run(&server, "stranger", SetStatus { choice }).await;
    assert_eq!(code(refused), Code::Denied);
    assert!(theo.quiet(Duration::from_millis(500)).await);
    let count = async |text: &'static str| -> i64 {
        sqlx::query_scalar(text)
            .fetch_one(server.state.pool())
            .await
            .unwrap()
    };
    let rows = "SELECT count(*) FROM presence WHERE user_id = 'stranger'";
    assert_eq!(count(rows).await, 0);

    // Whoever joins is there at once, with the socket that is open already.
    let member = "INSERT INTO members (user_id, owner, joined_at) VALUES ('stranger', false, 5)";
    sqlx::query(member)
        .execute(server.state.pool())
        .await
        .unwrap();
    let joined = crate::hub::Wake::Access(Some(id("stranger")));
    let mut db = server.state.pool().acquire().await.unwrap();
    crate::hub::notify(&mut db, &joined).await.unwrap();
    drop(db);
    assert_eq!(change(&mut theo).await, [("stranger".into(), Status::Idle)]);

    // And whoever was put out changes nothing for the others any more.
    let user = id("stranger");
    run(&server, "owner", Kick { user }).await.unwrap();
    let events = "SELECT count(*) FROM stream_events WHERE stream = 'people'";
    let before = count(events).await;
    sam.send(&Client::Activity { active: true }).await;
    tokio::time::sleep(APART + Duration::from_secs(1)).await;
    assert_eq!(count(events).await, before);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_of_life_writes_one_row_for_everyone() {
    let Some(server) = workspace().await else {
        return;
    };
    let _sockets = (
        connect(&server, "mira").await,
        connect(&server, "mira").await,
        connect(&server, "theo").await,
    );
    let versions = async || -> Vec<String> {
        sqlx::query_scalar(
            "SELECT xmin::text FROM presence UNION ALL SELECT xmin::text FROM presence_connections
             UNION ALL SELECT xmin::text FROM stream_events ORDER BY 1",
        )
        .fetch_all(server.state.pool())
        .await
        .unwrap()
    };
    let before = versions().await;
    server.advance(LEASE_MS / 2);
    renew(&server.state).await.unwrap();
    assert_eq!(versions().await, before);
    let renewed: Vec<i64> = sqlx::query_scalar("SELECT renewed_at FROM presence_servers")
        .fetch_all(server.state.pool())
        .await
        .unwrap();
    assert_eq!(renewed, [server.now()]);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_people_of_a_crashed_server_go_offline() {
    let Some(server) = workspace().await else {
        return;
    };
    let _here = connect(&server, "theo").await;
    // Another process had mira twice and theo once, and then died.
    let died_at = server.now();
    sql(
        &server,
        &format!(
            "INSERT INTO presence (user_id, status) VALUES ('mira', 'online');
             INSERT INTO presence_servers VALUES ('dead', {died_at});
             INSERT INTO presence_connections (id, server_id, user_id, active) VALUES
                ('d1', 'dead', 'mira', true), ('d2', 'dead', 'mira', false),
                ('d3', 'dead', 'theo', true);"
        ),
    )
    .await;
    server.advance(LEASE_MS - 1);
    renew(&server.state).await.unwrap();
    drain(&server.state).await;
    assert_eq!(status(&server, "theo", "mira").await, Status::Online);
    server.advance(30_000);
    renew(&server.state).await.unwrap();
    let mut db = server.state.pool().acquire().await.unwrap();
    let users = ["mira".to_owned(), "theo".to_owned()];
    // Even before anyone cleaned up, nobody is held for being at a dead device.
    let now = standings(&mut db, &users, server.now()).await.unwrap();
    assert!(!now[&id("mira")].at_device && now[&id("theo")].at_device);
    drop(db);
    tokio::join!(drain(&server.state), drain(&server.state));
    assert_eq!(status(&server, "theo", "mira").await, Status::Offline);
    assert_eq!(status(&server, "mira", "theo").await, Status::Online);
    let user = id("mira");
    let profile = ask(&server, "theo", GetProfile { user }).await.unwrap();
    assert_eq!(profile.last_online_at, Some(died_at));
    until(&server, "SELECT count(*) = 1 FROM presence_servers").await;
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_was_only_paused_brings_its_people_back() {
    let Some(server) = workspace().await else {
        return;
    };
    let _mira = connect(&server, "mira").await;
    server.advance(LEASE_MS);
    // A second process on the same database finds it silent.
    let settings = server.state.settings().clone();
    let pool = server.state.pool().clone();
    let (_, other) = start(pool, settings, modules()).await.unwrap();
    drain(&other).await;
    assert_eq!(status(&server, "theo", "mira").await, Status::Offline);
    renew(&server.state).await.unwrap();
    assert_eq!(status(&server, "theo", "mira").await, Status::Online);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn invisible_looks_exactly_like_offline() {
    let Some(server) = workspace().await else {
        return;
    };
    let set = |choice| SetStatus { choice };
    let mut mira = connect(&server, "mira").await;
    let mut theo = follow(&server, "theo").await;
    let hidden_at = server.now();
    run(&server, "mira", set(Choice::Invisible)).await.unwrap();
    assert_eq!(change(&mut theo).await, [("mira".into(), Status::Offline)]);
    server.advance(MINUTE);
    let question = || GetPresence {
        users: vec![id("mira")],
    };
    let before = ask(&server, "theo", question()).await.unwrap();
    // Nothing that happens on the devices shows, not even in the version.
    mira.send(&Client::Activity { active: false }).await;
    drop(connect(&server, "mira").await);
    drop(mira);
    let gone = "SELECT count(*) = 2 FROM presence_connections WHERE gone_at IS NOT NULL";
    until(&server, gone).await;
    server.advance(GRACE_MS);
    drain(&server.state).await;
    assert_eq!(ask(&server, "theo", question()).await.unwrap(), before);
    assert!(theo.quiet(Duration::from_millis(300)).await);
    let user = id("mira");
    let profile = ask(&server, "theo", GetProfile { user }).await.unwrap();
    assert_eq!(profile.last_online_at, Some(hidden_at));
    let own = ask(&server, "mira", GetStatus {}).await.unwrap();
    assert_eq!(own.choice, Choice::Invisible);
    // Do Not Disturb stays, also without a device.
    run(&server, "mira", set(Choice::Dnd)).await.unwrap();
    assert_eq!(status(&server, "theo", "mira").await, Status::Dnd);
    run(&server, "mira", set(Choice::Automatic)).await.unwrap();
    assert_eq!(status(&server, "theo", "mira").await, Status::Offline);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_status_text_is_sealed_and_ends() {
    let Some(server) = workspace().await else {
        return;
    };
    let until = server.now() + MINUTE;
    let text = |text: &str, until| SetStatusText {
        text: Some(text.into()),
        until,
    };
    run(&server, "mira", text("On a train", Some(until)))
        .await
        .unwrap();
    let shown = async || {
        let users = vec![id("mira")];
        let mut list = ask(&server, "theo", GetPresence { users }).await.unwrap();
        list.remove(0).text
    };
    let expected = StatusText {
        text: "On a train".into(),
        until: Some(until),
    };
    assert_eq!(shown().await, Some(expected));
    let stored = async || -> Option<String> {
        sqlx::query_scalar("SELECT text FROM presence WHERE user_id = 'mira'")
            .fetch_one(server.state.pool())
            .await
            .unwrap()
    };
    assert!(aulora_crypto::is_sealed(&stored().await.unwrap()));
    server.advance(MINUTE);
    assert_eq!(shown().await, None);
    drain(&server.state).await;
    assert_eq!(stored().await, None);
    let past = text("x", Some(server.now()));
    assert_eq!(code(run(&server, "mira", past).await), Code::Invalid);
    let long = text(&"x".repeat(MAX_STATUS_TEXT + 1), None);
    assert_eq!(code(run(&server, "mira", long).await), Code::Invalid);
    assert_eq!(
        code(run(&server, "stranger", text("x", None)).await),
        Code::Denied
    );
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_is_kicked_hears_nothing_more() {
    let Some(server) = workspace().await else {
        return;
    };
    let mut mira = follow(&server, "mira").await;
    let mut theo = follow(&server, "theo").await;
    run(&server, "owner", Kick { user: id("mira") })
        .await
        .unwrap();
    let _zoe = connect(&server, "zoe").await;
    let closed = loop {
        match mira.next().await.expect("the socket closed") {
            Server::Closed { stream, error } => break (stream, error.code),
            Server::Event { kind, data, .. } if kind == "presence" => {
                let text = data.map(|data| data.to_string()).unwrap_or_default();
                assert!(!text.contains("zoe"), "{text}");
            }
            _ => {}
        }
    };
    assert_eq!(closed, ("people".into(), Code::Denied));
    let users = vec![id("theo")];
    let refused = ask(&server, "mira", GetPresence { users }).await;
    assert_eq!(code(refused), Code::Denied);
    // The other direction: her socket is still open, and nobody is told.
    let users = vec![id("mira")];
    let list = ask(&server, "theo", GetPresence { users }).await.unwrap();
    assert!(list.is_empty());
    loop {
        let changed = change(&mut theo).await;
        assert!(
            changed.iter().all(|(user, _)| user != "mira"),
            "{changed:?}"
        );
        if changed.iter().any(|(user, _)| user == "zoe") {
            break;
        }
    }
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_account_leaves_nothing_behind() {
    let Some(server) = workspace().await else {
        return;
    };
    let mira = connect(&server, "mira").await;
    let note = |about: &str| WriteNote {
        about: id(about),
        body: "x".into(),
        seen: None,
    };
    run(&server, "mira", note("theo")).await.unwrap();
    run(&server, "theo", note("mira")).await.unwrap();
    run(&server, "theo", note("zoe")).await.unwrap();
    let bio = SetBio { bio: "x".into() };
    run(&server, "mira", bio).await.unwrap();
    let delete = aulora_api::identity::DeleteAccount {};
    run(&server, "mira", delete).await.unwrap();
    drop(mira);
    renew(&server.state).await.unwrap();
    server.advance(GRACE_MS);
    drain(&server.state).await;
    until(
        &server,
        "SELECT NOT EXISTS (SELECT 1 FROM presence WHERE user_id = 'mira')
         AND NOT EXISTS (SELECT 1 FROM presence_connections WHERE user_id = 'mira')
         AND NOT EXISTS (SELECT 1 FROM profiles WHERE user_id = 'mira')
         AND (SELECT count(*) = 1 FROM member_notes)",
    )
    .await;
    server.close().await;
}
