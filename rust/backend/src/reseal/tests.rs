//! A change of the key on a server with content, while people and a second server work.
use super::*;
use crate::{
    Env, Settings,
    attachments::tests::{World, bucket::Fault, id, world},
    modules, run_next, start, support,
};
use aulora_api::{
    Query,
    access::{CreateInvite, Expiry, InviteKind, RedeemInvite},
    administration::{GetOverview, Level, Overview},
    attachments::Place,
    chat::{Edit, SendMessage},
    people::{GetNote, GetProfile, SetBio, WriteNote},
};
use aulora_crypto::KeyState;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nsynthetic picture";
const OLD: &str = "aulora-sse-v1.1.";
/// More than two looks at a table.
const MANY: usize = 2 * LOOK + 100;

/// The settings with the new key, and the same without the old one.
fn settings(state: &State) -> (Env, Env) {
    let new = STANDARD.encode([1; 32]);
    let retired = format!(r#"{{"1":{{"AULORA_ENCRYPTION_KEY":"{}"}}}}"#, support::KEY);
    let alone = state
        .env()
        .with("AULORA_ENCRYPTION_KEY", &new)
        .with("AULORA_ENCRYPTION_KEY_VERSION", "2");
    (alone.with("AULORA_RETIRED_KEYS", &retired), alone)
}

async fn another(state: &State, env: Env) -> State {
    let settings = Settings {
        env,
        ..state.settings().clone()
    };
    let started = start(state.pool().clone(), settings, modules()).await;
    started.unwrap().1
}

fn message(body: &str) -> SendMessage {
    SendMessage {
        channel: id("open"),
        body: body.into(),
        thread: None,
        reply_to: None,
        attachments: vec![],
        mentions: Default::default(),
    }
}

/// A history that is longer than one look, sealed with the first key.
async fn history(world: &World) {
    let state = &world.server.state;
    let context = Context::message("open");
    let seal = |n: usize| state.keys().seal_string(&context, &format!("old {n}"));
    let bodies: Vec<String> = (0..MANY).map(|n| seal(n).unwrap()).collect();
    sqlx::query(
        "INSERT INTO messages (id, channel_id, seq, author_id, created_at, body)
         SELECT 'old' || n, 'open', n, 'mira', 1, body
         FROM unnest($1::text[]) WITH ORDINALITY AS b(body, n)",
    )
    .bind(bodies)
    .execute(state.pool())
    .await
    .unwrap();
    world
        .sql(&format!(
            "INSERT INTO chat_channels VALUES ('open', {MANY}, 1)"
        ))
        .await;
}

/// Every message as this server reads it.
async fn read(state: &State) -> Vec<String> {
    let bodies: Vec<String> =
        sqlx::query_scalar("SELECT body FROM messages WHERE body IS NOT NULL ORDER BY seq")
            .fetch_all(state.pool())
            .await
            .unwrap();
    let context = Context::message("open");
    let open = |body: String| state.keys().open_string(&context, &body).unwrap();
    bodies.into_iter().map(open).collect()
}

/// The places that still have something of the first key and don't end by themselves.
async fn left(state: &State) -> Vec<String> {
    let uses = uses(state, "1").await.unwrap().into_iter();
    uses.filter(|one| !one.ends).map(|one| one.place).collect()
}

async fn known(state: &State) -> Older {
    let mut db = state.pool().acquire().await.unwrap();
    older(&mut db).await.unwrap().remove(0)
}

async fn overview(world: &World) -> Overview {
    let (owner, _) = world.server.sign_in("owner").await;
    world.ask(&owner, GetOverview {}).await.unwrap()
}

/// What owners read about older keys, all of it together.
fn told_about_older(overview: &Overview) -> String {
    let checks = overview.checks.iter();
    let checks = checks.filter(|check| check.what == "older encryption key");
    checks.map(|check| check.detail.as_str()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn everything_moves_to_the_new_key_while_people_and_two_servers_work() {
    let Some(world) = world().await else { return };
    let first = &world.server.state;
    history(&world).await;
    let bio = "Synthetic bio".to_owned();
    world.run("mira", SetBio { bio }).await.unwrap();
    let note = WriteNote {
        about: id("theo"),
        body: "Synthetic note".into(),
        seen: None,
    };
    world.run("mira", note).await.unwrap();
    let typed = CreateInvite {
        kind: InviteKind::Code,
        code: "welcome-team".into(),
        max_uses: Some(0),
        expires: Expiry::Never,
        email: None,
        note: None,
    };
    world.run("owner", typed).await.unwrap();
    let file = world.upload("mira", Place::Own, "image/png", PNG).await;
    let place = Place::Channel(id("open"));
    let files = std::slice::from_ref(&file);
    world.attach("mira", "m", place, files).await.unwrap();
    // A letter that gave up. Its seal is inside of the job.
    let letter = Context::new("mail.letter").record("letter-1");
    let letter = first.keys().seal_string(&letter, "{}").unwrap();
    sqlx::query(
        "INSERT INTO jobs (id, kind, payload, state, run_at, created_at)
         VALUES ('j', 'mail.send', $1, 'dead', 0, 0)",
    )
    .bind(serde_json::json!({"id": "letter-1", "sealed": letter}))
    .execute(first.pool())
    .await
    .unwrap();
    // The key of files with a history.
    let log = Context::new("file.log.key").record("1");
    let log = first.keys().seal_string(&log, &"ab".repeat(32)).unwrap();
    world
        .sql(&format!("INSERT INTO file_keys VALUES (1, '{log}')"))
        .await;
    let before = left(first).await;
    for place in [
        "messages.body",
        "profiles.bio",
        "member_notes.body",
        "invite_secret.sealed",
        "attachments.name",
        "jobs.payload",
        "file_keys.sealed",
        FILES,
    ] {
        assert!(before.contains(&place.to_owned()), "{place}: {before:?}");
    }
    assert!(!step(first, SLICE).await.unwrap(), "there is one key only");

    // One server knows the new key, and one goes on with the old one for a while.
    let (both, alone) = settings(first);
    let stale = another(first, first.env().clone()).await;
    keys::rotate_to(first, &both).await.unwrap();
    let second = another(first, both).await;
    let refused = remove(first, "1").await.unwrap_err();
    assert!(refused.to_string().contains("still in use"), "{refused}");
    let seen = overview(&world).await;
    let now = seen.resealing.as_ref().unwrap();
    assert_eq!((now.version.as_str(), now.finished, now.moved), ("2", 0, 0));
    assert!(
        told_about_older(&seen).contains("0 of"),
        "{:?}",
        seen.checks
    );
    assert!(
        !step(&stale, SLICE).await.unwrap(),
        "it seals nothing again"
    );

    // Short turns on alternating servers, as if each were restarted after a moment.
    // Meanwhile Mira changes old messages all over the channel.
    let work = async {
        let mut turns = 0;
        while step([first, &second][turns % 2], Duration::from_millis(1))
            .await
            .unwrap()
        {
            turns += 1;
            assert!(turns < 5000, "it never ends");
        }
        turns
    };
    let edits = async {
        for n in (1..=MANY).step_by(MANY / 20) {
            let edit = Edit {
                message: id(&format!("old{n}")),
                body: format!("new {n}"),
            };
            world.run("mira", edit).await.unwrap();
        }
    };
    let (turns, ()) = tokio::join!(work, edits);
    assert!(turns > 10, "{turns}");
    let stopped = "SELECT count(*) FROM reseal_cursors WHERE last_id <> ''";
    assert_eq!(world.count(stopped).await, 0);
    assert!(left(first).await.is_empty(), "{:?}", left(first).await);
    let bodies = read(&second).await;
    assert_eq!(bodies.len(), MANY);
    for (at, body) in bodies.iter().enumerate() {
        let edited = at % (MANY / 20) == 0;
        let expected = if edited {
            format!("new {}", at + 1)
        } else {
            format!("old {at}")
        };
        assert_eq!(*body, expected);
    }
    // One new object, and the old one waits to be deleted like any other.
    let states: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT state, key_version FROM attachment_objects ORDER BY state")
            .fetch_all(first.pool())
            .await
            .unwrap();
    let states: Vec<(&str, Option<&str>)> = states
        .iter()
        .map(|(state, version)| (state.as_str(), version.as_deref()))
        .collect();
    assert_eq!(states, [("doomed", Some("1")), ("stored", Some("2"))]);

    // Receipts name the key that made them, so it stays for a month.
    let key = known(first).await;
    assert_eq!(key.unused_since, None);
    assert!(key.used_by.iter().all(|one| one.ends), "{:?}", key.used_by);
    assert!(key.used_by.iter().any(|one| one.place == "receipts.digest"));
    // What the stale server sealed meanwhile is found and moved as well.
    send(&stale, &world, "from the stale one").await;
    assert_eq!(left(first).await, ["messages.body"]);
    for _ in 0..3 {
        world.server.advance(DAY_MS);
        step(&second, SLICE).await.unwrap();
    }
    assert!(left(first).await.is_empty());
    assert_eq!(read(&second).await.last().unwrap(), "from the stale one");

    world.server.advance(32 * DAY_MS);
    while run_next(first).await.unwrap() {}
    world.server.advance(DAY_MS);
    step(first, SLICE).await.unwrap();
    let key = known(first).await;
    assert_eq!(key.used_by, []);
    let since = key.unused_since.unwrap();
    let seen = overview(&world).await;
    assert_eq!(seen.resealing, None);
    let old = seen.keys.iter().find(|key| key.version == "1").unwrap();
    assert_eq!((old.active, old.unused_since), (false, Some(since)));
    // Whoever reads that a key can go reads about the backups in the same sentence.
    let said = told_about_older(&seen);
    for part in ["Backups from before", &day(since), "auloractl key remove 1"] {
        assert!(said.contains(part), "{said}");
    }
    assert!(!step(first, SLICE).await.unwrap(), "there is nothing left");
    let mut db = first.pool().acquire().await.unwrap();
    assert_eq!(progress(first, &mut db).await.unwrap(), None);
    drop(db);

    // A last look before it goes, because this can't be undone.
    send(&stale, &world, "too late").await;
    let refused = remove(first, "1").await.unwrap_err();
    assert!(
        refused.to_string().contains("1 in messages.body"),
        "{refused}"
    );
    assert_eq!(known(first).await.unused_since, None);
    for _ in 0..3 {
        step(first, SLICE).await.unwrap();
        world.server.advance(DAY_MS);
    }
    while run_next(first).await.unwrap() {}
    world.server.advance(32 * DAY_MS);
    while run_next(first).await.unwrap() {}
    world.server.advance(DAY_MS);
    step(first, SLICE).await.unwrap();
    assert!(remove(first, "1").await.unwrap() > since);
    // Asked again, it says the same.
    remove(first, "1").await.unwrap();
    assert!(remove(first, "2").await.is_err());
    assert!(remove(first, "3").await.is_err());

    // A server that has never heard of the old key reads everything.
    let new = another(first, alone).await;
    let ready = new.keys().readiness();
    assert_eq!((ready.len(), &ready[0].state), (1, &KeyState::Ready));
    assert_eq!(read(&new).await.len(), MANY + 2);
    let (mira, _) = world.server.sign_in("mira").await;
    let ask = async |name, args| {
        let answer = crate::query(&new, &mira, name, args).await;
        answer.unwrap()
    };
    let profile = ask(GetProfile::NAME, serde_json::json!({"user": "mira"}));
    assert_eq!(profile.await["bio"], "Synthetic bio");
    let note = ask(GetNote::NAME, serde_json::json!({"about": "theo"}));
    assert_eq!(note.await["body"], "Synthetic note");
    let redeem = RedeemInvite {
        code: "welcome-team".into(),
    };
    // Theo is in already, so `false` means that the code was found.
    assert!(!run_on(&new, &world, "theo", redeem).await.unwrap());
    let seen = world.see("mira", &file).await.unwrap();
    assert_eq!(world.get(&seen.url, None).await.body, PNG);
    world.server.close().await;
}

async fn run_on<C: aulora_api::Command>(
    state: &State,
    world: &World,
    user: &str,
    command: C,
) -> Result<C::Output> {
    let (caller, _) = world.server.sign_in(user).await;
    let op = format!("op-{}", rand::random::<u64>());
    let call = support::call(&op, world.server.now(), &command);
    let output = crate::execute(state, &caller, &call).await?;
    Ok(serde_json::from_value(output)?)
}

async fn send(state: &State, world: &World, body: &str) {
    run_on(state, world, "mira", message(body)).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_value_that_does_not_open_keeps_its_key_and_stops_nothing() {
    let Some(world) = world().await else { return };
    let state = &world.server.state;
    let file = world.upload("mira", Place::Own, "image/png", PNG).await;
    send(state, &world, "fine").await;
    // One is damaged, and one was sealed for something else.
    let other = Context::message("secret");
    let other = state.keys().seal_string(&other, "moved here").unwrap();
    world
        .sql(&format!(
            "INSERT INTO messages (id, channel_id, seq, author_id, created_at, body) VALUES
                ('m1', 'open', 91, 'mira', 1, '{OLD}AAAAAAAAAAAAAAAA.AAAAAAAAAAAAAAAAAAAAAAAA'),
                ('m2', 'open', 92, 'mira', 1, '{other}');"
        ))
        .await;
    let key = world.bucket.keys().remove(0);
    let bytes = world.bucket.object(&key).unwrap();
    world.bucket.lose(&key);

    let (both, _) = settings(state);
    keys::rotate_to(state, &both).await.unwrap();
    while step(state, SLICE).await.unwrap() {}
    let mut db = state.pool().acquire().await.unwrap();
    let now = progress(state, &mut db).await.unwrap().unwrap();
    drop(db);
    assert_eq!((now.failed, now.finished), (3, now.places));
    let seen = overview(&world).await;
    let warned = seen.checks.iter().any(|check| {
        check.level == Level::Warning && check.detail.starts_with("3 values can't be opened")
    });
    assert!(warned, "{:?}", seen.checks);
    assert_eq!(left(state).await, ["messages.body", FILES]);
    let kept = format!("SELECT count(*) FROM messages WHERE starts_with(body, '{OLD}')");
    assert_eq!(world.count(&kept).await, 2);
    assert!(remove(state, "1").await.is_err());

    // The bytes come back, for example from a backup. The next round moves them.
    world.bucket.change(&key, bytes);
    world.server.advance(DAY_MS);
    while step(state, SLICE).await.unwrap() {}
    assert_eq!(left(state).await, ["messages.body"]);
    let seen = world.see("mira", &file).await.unwrap();
    assert_eq!(world.get(&seen.url, None).await.body, PNG);
    world.server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_outage_of_the_storage_ends_nothing() {
    let Some(world) = world().await else { return };
    let state = &world.server.state;
    let file = world.upload("mira", Place::Own, "image/png", PNG).await;
    let (both, _) = settings(state);
    keys::rotate_to(state, &both).await.unwrap();
    let before = world.bucket.keys();
    world.bucket.fault("PUT", Fault::Refused);
    assert!(step(state, SLICE).await.is_err());
    // The other places are done, and the old bytes are where they were.
    assert_eq!(left(state).await, [FILES]);
    assert_eq!(world.bucket.keys(), before);
    let seen = world.see("mira", &file).await.unwrap();
    assert_eq!(world.get(&seen.url, None).await.body, PNG);
    while step(state, SLICE).await.unwrap() {}
    assert!(left(state).await.is_empty());
    assert_eq!(world.get(&seen.url, None).await.body, PNG);
    world.server.close().await;
}

/// The SQL of every place works, and no named place is a mistake.
#[tokio::test(flavor = "multi_thread")]
async fn every_named_place_exists_and_can_be_gone_through() {
    let Some(world) = world().await else { return };
    let state = &world.server.state;
    // What is there already was sealed with the first key, and moves to this one.
    let (both, _) = settings(state);
    keys::rotate_to(state, &both).await.unwrap();
    let catalog = catalog(state.pool()).await.unwrap();
    let until = Instant::now() + SLICE;
    for place in &state.registry().sealed {
        let there = catalog
            .iter()
            .any(|(table, column, _)| table == place.table && column == place.column);
        assert!(there, "{} doesn't exist", name(place));
        if matches!(place.holds, Holds::Text { .. }) {
            let column = Column::new(state, *place, "2", until).await.unwrap();
            let page = column.page(None, LOOK).await;
            page.unwrap_or_else(|e| panic!("{}: {e}", column.name));
            let after = primary_key(state, place.table).await.unwrap();
            let after: Vec<&str> = after
                .iter()
                .map(|(_, kind)| match kind.as_str() {
                    "text" => "x",
                    "boolean" => "true",
                    _ => "1",
                })
                .collect();
            let after = serde_json::json!(after).to_string();
            let page = column.page(Some(&after), LOOK).await;
            page.unwrap_or_else(|e| panic!("{} after a row: {e}", column.name));
            let none = column.replace(&after, "old", "new").await;
            assert!(!none.unwrap_or_else(|e| panic!("{}: {e}", column.name)));
        }
    }
    world.server.close().await;
}

/// Where a move stopped can name a row by a fingerprint of the old key. That holds the
/// key only until the place is done, or until the move goes to another key.
#[tokio::test(flavor = "multi_thread")]
async fn a_move_that_was_cut_short_does_not_hold_the_old_key() {
    let Some(world) = world().await else { return };
    let state = &world.server.state;
    let (second, _) = settings(state);
    keys::rotate_to(state, &second).await.unwrap();
    let row = state.keys().fingerprint("x", b"x").unwrap();
    let row = row.replacen("aulora-mac-v1.2.", "aulora-mac-v1.1.", 1);
    world
        .sql(&format!(
            "INSERT INTO reseal_cursors (sweep, version, last_id)
             VALUES ('github_cache.body', '2', '[\"c\", \"{row}\"]')"
        ))
        .await;
    let cursor = "reseal_cursors.last_id".to_owned();
    assert!(left(state).await.contains(&cursor));

    let third = STANDARD.encode([2; 32]);
    let older = format!(
        r#"{{"1":{{"AULORA_ENCRYPTION_KEY":"{}"}},"2":{{"AULORA_ENCRYPTION_KEY":"{}"}}}}"#,
        support::KEY,
        STANDARD.encode([1; 32])
    );
    let third = second
        .with("AULORA_ENCRYPTION_KEY", &third)
        .with("AULORA_ENCRYPTION_KEY_VERSION", "3")
        .with("AULORA_RETIRED_KEYS", &older);
    keys::rotate_to(state, &third).await.unwrap();
    assert!(!left(state).await.contains(&cursor));
    while step(state, SLICE).await.unwrap() {}
    assert!(left(state).await.is_empty(), "{:?}", left(state).await);
    world.server.close().await;
}

/// What makes every other test fail that seals something in a place without a name.
#[tokio::test(flavor = "multi_thread")]
async fn a_place_without_a_name_is_noticed() {
    let Some(world) = world().await else { return };
    let state = &world.server.state;
    let sealed = state.keys().seal_string(&Context::new("x"), "x").unwrap();
    let mark = state.keys().fingerprint("x", b"x").unwrap();
    world
        .sql(&format!(
            "CREATE TABLE later (id text PRIMARY KEY, body text, more jsonb, mark bytea);
             INSERT INTO later VALUES ('1', '{sealed}', '{{\"deep\": [\"{sealed}\"]}}', '{mark}');
             INSERT INTO jobs (id, kind, payload, state, run_at, created_at) VALUES ('j', 'x',
                '{{\"sealed\": \"{sealed}\", \"other\": \"{sealed}\"}}', 'dead', 0, 0);"
        ))
        .await;
    let found = unnamed_seals(state).await.unwrap();
    assert_eq!(
        found,
        ["jobs.payload", "later.body", "later.more", "later.mark"]
    );
    // And whatever isn't named keeps its key.
    let (both, _) = settings(state);
    keys::rotate_to(state, &both).await.unwrap();
    while step(state, SLICE).await.unwrap() {}
    let left = left(state).await;
    assert_eq!(
        left,
        ["jobs.payload", "later.body", "later.more", "later.mark"]
    );
    world
        .sql("DROP TABLE later; DELETE FROM jobs WHERE id = 'j'")
        .await;
    world.server.close().await;
}

/// The constants of a source file that are texts, by name.
fn texts(source: &str) -> BTreeMap<&str, &str> {
    source
        .split("const ")
        .skip(1)
        .filter_map(|rest| {
            let (head, value) = rest.split_once(" = \"")?;
            let (name, _) = head.split_once(':')?;
            let plain = name.bytes().all(|b| b.is_ascii_uppercase() || b == b'_');
            (plain && !head.contains(';')).then(|| (name, value.split('"').next().unwrap()))
        })
        .collect()
}

/// The source without its tests, by path.
fn source() -> BTreeMap<PathBuf, String> {
    let mut folders = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    let mut files = BTreeMap::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.ends_with("tests") || path.ends_with("tests.rs") {
                continue;
            }
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                let text = text.replace("\r\n", "\n");
                let text = text.split("#[cfg(test)]\nmod tests {").next().unwrap();
                files.insert(path, text.to_owned());
            }
        }
    }
    files
}

/// Finds a scope that is new in the source and that no module has named. The check at
/// the end of every test only knows what some test has stored.
#[test]
fn every_scope_has_a_place_or_a_reason() {
    const ELSEWHERE: [(&str, &str); 4] = [
        (
            "file.bytes",
            "objects in the bucket, see attachments/reseal.rs",
        ),
        ("file.link", "in addresses that end after minutes"),
        ("kanban.github", "the import leaves these tokens behind"),
        ("native-auth-handoff", "never imported"),
    ];
    let mut all = modules();
    all.push(crate::base::module());
    let named: BTreeSet<&str> = all
        .iter()
        .flat_map(|module| &module.sealed)
        .filter_map(|place| match place.holds {
            Holds::Text { scope, .. } => Some(scope),
            _ => None,
        })
        .collect();
    let crypto = include_str!("../../../crates/crypto/src/context.rs");
    let (_, crypto) = crypto.split_once("pub mod scope {").unwrap();
    let mut used: BTreeMap<&str, String> = texts(crypto)
        .into_values()
        .map(|scope| (scope, "the crypto crate".to_owned()))
        .collect();
    assert!(used.len() > 30, "{used:?}");

    let files = source();
    let known: BTreeMap<&PathBuf, _> = files.iter().map(|(p, text)| (p, texts(text))).collect();
    for (path, text) in &files {
        // A file has its own constants, and can use those of its module.
        let module = path.with_file_name("mod.rs");
        let find = |word: &str| {
            let of = |file: &PathBuf| known.get(file)?.get(word).copied();
            of(path).or_else(|| of(&module))
        };
        for call in ["Context::new(", "seal("] {
            for (at, _) in text.match_indices(call) {
                // Up to the end of the call, or a little less.
                let words = text[at + call.len()..].split([')', ';']).next().unwrap();
                let words = words.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
                for scope in words.filter_map(find) {
                    // Something else can be given to `seal` too, such as a record.
                    if call.starts_with("Context") || scope.contains('.') {
                        used.insert(scope, path.display().to_string());
                    }
                }
            }
        }
    }
    // The search still finds what it is for: in the file itself and in its module.
    for scope in ["calendar.draft", "file.google.edit", "connection.grant"] {
        assert!(used.contains_key(scope), "{scope}");
    }
    let elsewhere = |scope: &str| ELSEWHERE.iter().any(|(known, _)| *known == scope);
    used.retain(|scope, _| !named.contains(scope) && !elsewhere(scope));
    assert!(
        used.is_empty(),
        "name their columns with Module::sealed: {used:?}"
    );
}
