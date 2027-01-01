//! Against a real Postgres. Backups and restores need its tools, so
//! `deploy/test` runs them in the real containers.
use super::{
    archive::Manifest,
    backup, coolify, database, host, jobs, may_delete_objects,
    replaced::{comment_on, kept_mark, put_aside, set_aside},
    replaced_since,
    restore::{
        Mode, Report, Restore, end_own_run, exchange, quiet, renew_streams, returned,
        sealed_versions,
    },
    why_it_matters,
};
use crate::support::{Fixture, KEY, call, server_with};
use crate::{
    Caller, Clock, Ctx, Env, HttpClient, Module, Outbound, Reply, Request, Result, Sending,
    Settings, State, access,
    attachments::NoBackup,
    execute, installation,
    keys::{self, Away},
    modules, new_id, reseal, run_next, start, start_serving, token_hash,
    view::query,
};
use aulora_api::{
    Code, Command, Id, Query, SessionOver,
    administration::GetOverview,
    operations::{
        BackupState, Backups, GetUpdates, RequestBackup, RequestUpdate, UpdateAction, UpdatePhase,
        UpdateProvider,
    },
};
use aulora_operator::release;
use serde_json::json;
use sqlx::{AssertSqlSafe, PgPool};
use std::{
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

async fn claimed() -> Option<Fixture> {
    claimed_with(modules()).await
}

async fn claimed_with(modules: Vec<Module>) -> Option<Fixture> {
    claimed_as(modules, |_| {}).await
}

async fn claimed_as(modules: Vec<Module>, change: impl FnOnce(&mut Settings)) -> Option<Fixture> {
    let server = server_with(modules, change).await?;
    let owner = Id::new("owner").unwrap();
    server.sign_in("owner").await;
    let mut ctx = Ctx::begin(&server.state, None).await.unwrap();
    access::account_created(&mut ctx, &owner, "owner@example.com", true, &[])
        .await
        .unwrap();
    access::claim_owner(&mut ctx, &owner, "Team").await.unwrap();
    ctx.commit().await.unwrap();
    Some(server)
}

async fn run<C: Command>(server: &Fixture, user: &str, command: &C) -> Result<C::Output> {
    let (caller, _) = server.sign_in(user).await;
    let op = format!("op-{}", rand::random::<u64>());
    let output = execute(&server.state, &caller, &call(&op, server.now(), command)).await?;
    Ok(serde_json::from_value(output)?)
}

async fn ask<Q: Query>(server: &Fixture, user: &str, question: &Q) -> Result<Q::Output> {
    let (caller, _) = server.sign_in(user).await;
    let args = serde_json::to_value(question)?;
    let answer = query(&server.state, &caller, Q::NAME, args).await?;
    Ok(serde_json::from_value(answer)?)
}

/// Three roles and a database that nothing else uses.
struct Installation {
    env: Env,
    admin: PgPool,
    suffix: String,
    server: PgPool,
}

async fn installation() -> Option<Installation> {
    let url = std::env::var("AULORA_TEST_DATABASE_URL").ok()?;
    crate::support::watch();
    let suffix = format!("{:016x}", rand::random::<u64>());
    let address = |role: &str, database: &str| {
        let mut address: url::Url = url.parse().unwrap();
        if role != "admin" {
            address.set_username(&format!("{role}_{suffix}")).unwrap();
            address.set_password(Some("it's a secret@/")).unwrap();
            address.set_path(&format!("/{database}_{suffix}"));
        }
        address.to_string()
    };
    let env = Env::new([
        ("AULORA_ADMIN_DATABASE_URL", address("admin", "")),
        ("AULORA_MIGRATION_DATABASE_URL", address("owner", "db")),
        ("DATABASE_URL", address("server", "db")),
        ("AULORA_BACKUP_DATABASE_URL", address("backup", "db")),
        ("AULORA_ENCRYPTION_KEY", KEY.to_owned()),
    ]);
    database::setup(&env).await.unwrap();
    // It runs before every start, so a second time must change nothing.
    database::setup(&env).await.unwrap();
    let server = database::Connection::from_env(&env, "DATABASE_URL").unwrap();
    Some(Installation {
        admin: PgPool::connect(&url).await.unwrap(),
        server: server.pool().await.unwrap(),
        env,
        suffix,
    })
}

impl Installation {
    async fn remove(self) {
        assert!(crate::support::close(&self.server).await);
        let suffix = &self.suffix;
        for sql in [
            format!("DROP DATABASE db_{suffix} WITH (FORCE)"),
            format!("DROP ROLE owner_{suffix}, server_{suffix}, backup_{suffix}"),
        ] {
            sqlx::raw_sql(AssertSqlSafe(sql))
                .execute(&self.admin)
                .await
                .unwrap();
        }
    }

    async fn claim(&self) {
        sqlx::query("UPDATE workspace SET id = 'synthetic', claimed_at = 1")
            .execute(&self.server)
            .await
            .unwrap();
    }

    /// One server, as a process of its own would be: it has its own pool, and
    /// its listener keeps a connection until that pool is closed.
    async fn begin(&self, origin: &str) -> anyhow::Result<State> {
        let server = database::Connection::from_env(&self.env, "DATABASE_URL")?;
        let pool = server.pool().await?;
        match start(pool.clone(), self.settings(origin), modules()).await {
            Ok((_, state)) => Ok(state),
            Err(e) => {
                pool.close().await;
                Err(e)
            }
        }
    }

    fn settings(&self, origin: &str) -> Settings {
        Settings {
            env: self.env.clone(),
            clock: Clock::System,
            separate_roles: true,
            ..Settings::new(origin)
        }
    }
}

/// A Vault that answers with one status until it is open.
struct Vault {
    open: AtomicBool,
    status: u16,
}

impl Vault {
    fn closed(status: u16) -> Arc<Self> {
        let open = AtomicBool::new(false);
        Arc::new(Self { open, status })
    }
}

impl Installation {
    fn with_vault(&self, vault: &Arc<Vault>) -> Settings {
        let settings = self.settings("https://team.example");
        Settings {
            env: settings
                .env
                .with("AULORA_EKM_PROVIDER", "vault")
                .with("AULORA_EKM_KEY_ID", "aulora-kek")
                .with("AULORA_KEK_WRAPPED", "vault:v1:synthetic")
                .with("VAULT_ADDR", "https://vault.example")
                .with("VAULT_TOKEN", "synthetic"),
            outbound: Outbound::new(vault.clone()),
            ..settings
        }
    }

    async fn restore(&self) -> Restore<'_> {
        let settings = self.settings("https://team.example");
        Restore::with(&self.env, settings).await.unwrap()
    }

    /// With other keys than those of now.
    async fn restore_with(&self, env: &Env) -> Restore<'_> {
        let settings = Settings {
            env: env.clone(),
            ..self.settings("https://team.example")
        };
        Restore::with(&self.env, settings).await.unwrap()
    }

    async fn connect(&self) -> PgPool {
        let server = database::Connection::from_env(&self.env, "DATABASE_URL").unwrap();
        server.pool().await.unwrap()
    }

    /// As the owner of its tables, in one of the databases.
    async fn own(&self, database: &str) -> PgPool {
        let owner = database::Connection::from_env(&self.env, "AULORA_MIGRATION_DATABASE_URL");
        let owner = owner.unwrap().with_database(database);
        owner.pool().await.unwrap()
    }

    /// Somebody owns the server and sends it a command, so that there is a receipt.
    async fn use_it(&self, state: &State) {
        let (owner, now) = (Id::new("owner").unwrap(), state.now());
        let token = "token-synthetic";
        sqlx::query("INSERT INTO users (id, created_at) VALUES ('owner', $1)")
            .bind(now)
            .execute(state.pool())
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO sessions (id, user_id, token_hash, created_at, expires_at, proven_at,
                proven_by) VALUES ($1, 'owner', $2, $3, $3 + 86400000, $3, 'password')",
        )
        .bind(new_id(now).as_str())
        .bind(token_hash(token))
        .bind(now)
        .execute(state.pool())
        .await
        .unwrap();
        let mut ctx = Ctx::begin(state, None).await.unwrap();
        access::account_created(&mut ctx, &owner, "owner@example.com", true, &[])
            .await
            .unwrap();
        access::claim_owner(&mut ctx, &owner, "Team").await.unwrap();
        ctx.commit().await.unwrap();
        let mut db = state.pool().acquire().await.unwrap();
        let caller = Caller::authenticate(&mut db, token, now).await.unwrap();
        drop(db);
        let command = call("op-synthetic", now, &RequestBackup {});
        execute(state, &caller, &command).await.unwrap();
    }
}

impl HttpClient for Vault {
    fn send(&self, _: Request) -> Sending<'_> {
        let open = self.open.load(Ordering::SeqCst);
        let body = json!({"data": {"plaintext": KEY}}).to_string();
        Box::pin(async move {
            Ok(Reply {
                status: if open { 200 } else { self.status },
                location: None,
                body: if open { body.into_bytes() } else { vec![] },
            })
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sealed_vault_is_waited_for_and_a_wrong_token_is_not() {
    let Some(place) = installation().await else {
        return;
    };
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = free.local_addr().unwrap().to_string();
    drop(free);

    let refusing = place.with_vault(&Vault::closed(403));
    let pool = place.connect().await;
    let ended = start_serving(&pool, &refusing, modules, &address).await;
    let error = format!("{:#}", ended.err().unwrap());
    assert!(error.contains("status 403"), "{error}");

    let sealed = Vault::closed(503);
    let settings = place.with_vault(&sealed);
    let get = async |path: &str| {
        let reply = reqwest::get(format!("http://{address}{path}")).await.ok()?;
        Some((reply.status().as_u16(), reply.text().await.ok()?))
    };
    let meanwhile = async {
        let (status, why) = loop {
            if let Some(answer) = get("/health/ready").await {
                break answer;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(status, 503);
        assert!(why.contains("Vault is sealed"), "{why}");
        assert_eq!(get("/health/live").await.unwrap().0, 200);
        let (status, body) = get("/v2/config").await.unwrap();
        assert!(status == 503 && body.contains(r#""code":"unavailable""#));
        // A command works without the key.
        let command = Settings {
            without_keys: true,
            ..settings.clone()
        };
        let own = place.connect().await;
        let (_, state) = start(own.clone(), command, modules()).await.unwrap();
        assert_eq!(state.keys().active_version(), None);
        own.close().await;
        sealed.open.store(true, Ordering::SeqCst);
    };
    let serving = start_serving(&pool, &settings, modules, &address);
    let (started, ()) = tokio::join!(serving, meanwhile);
    let (router, state, listener) = started.unwrap().unwrap();
    assert_eq!(state.keys().active_version().as_deref(), Some("1"));
    let service = router.into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, service).await });
    assert_eq!(get("/health/ready").await.unwrap().0, 200);

    // The same with a key that is in use already.
    sealed.open.store(false, Ordering::SeqCst);
    let again = place.connect().await;
    let error = start(again.clone(), settings.clone(), modules()).await;
    assert!(error.err().unwrap().is::<Away>());
    again.close().await;
    pool.close().await;
    place.remove().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replaced_database_keeps_every_object() {
    let Some(place) = installation().await else {
        return;
    };
    let state = place.begin("https://team.example").await.unwrap();
    assert!(may_delete_objects(&state).await.unwrap());
    let since = async || {
        let mut db = state.pool().acquire().await.unwrap();
        replaced_since(&mut db).await.unwrap()
    };
    assert_eq!(since().await, None);
    let old = format!("db_{}_before_20261228t030000z", place.suffix);
    let admin = async |sql: String| {
        sqlx::raw_sql(AssertSqlSafe(sql))
            .execute(&place.admin)
            .await
            .unwrap()
    };
    admin(format!("CREATE DATABASE {old}")).await;
    assert!(!may_delete_objects(&state).await.unwrap());
    // Every cleanup asks here, so none of them has to know.
    assert!(NoBackup::hold(&state).await.unwrap().is_none());
    assert_eq!(since().await, Some(1_798_426_800_000));
    admin(format!("DROP DATABASE {old}")).await;
    assert!(may_delete_objects(&state).await.unwrap());
    let lock = NoBackup::hold(&state).await.unwrap().unwrap();
    lock.release().await;
    // What another installation in the same Postgres keeps is no concern of this one.
    let other = format!("other_{}_before_20261228t030000z", place.suffix);
    admin(format!("CREATE DATABASE {other}")).await;
    assert!(may_delete_objects(&state).await.unwrap());
    admin(format!("DROP DATABASE {other}")).await;
    let day = 24 * 60 * 60 * 1000;
    let text = why_it_matters(0, 15 * day);
    assert!(
        text.contains("15 days ago") && text.contains("--forget"),
        "{text}"
    );
    state.pool().close().await;

    // A copy at another address may share the real server's storage.
    let copy = place.begin("https://copy.example").await.unwrap();
    assert!(copy.held().is_some());
    assert!(!may_delete_objects(&copy).await.unwrap());
    copy.pool().close().await;
    place.remove().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_databases_change_places_together_or_not_at_all() {
    let Some(place) = installation().await else {
        return;
    };
    let live = format!("db_{}", place.suffix);
    let kept = format!("{live}_before_20261228t030000z");
    let copy = format!("aulora_restore_{}", place.suffix);
    let admin = async |sql: String| {
        sqlx::raw_sql(AssertSqlSafe(sql))
            .execute(&place.admin)
            .await
            .unwrap()
    };
    let there = async |name: &str| {
        let there = database::database_exists(&place.admin, name).await;
        there.unwrap()
    };
    // The second of the two names can't change, so the first may not either.
    assert!(exchange(&place.admin, &live, &copy, &kept).await.is_err());
    assert!(there(&live).await && !there(&kept).await);

    admin(format!(
        "CREATE DATABASE {copy} OWNER owner_{}",
        place.suffix
    ))
    .await;
    // Somebody is still connected to the old one, like a server that didn't stop.
    let connected = place.connect().await;
    exchange(&place.admin, &live, &copy, &kept).await.unwrap();
    connected.close().await;
    assert!(there(&live).await && there(&kept).await && !there(&copy).await);
    let said = async |name: &str| comment_on(&place.admin, name).await.unwrap();
    assert_eq!(
        (said(&kept).await, said(&live).await),
        (Some(kept_mark(&live)), None)
    );

    // Only the time that a restore writes makes it ours, and only the right owner.
    let prefix = format!("{live}_before_");
    let foreign = format!("{prefix}the_move");
    admin(format!("CREATE DATABASE {foreign}")).await;
    let owner = format!("owner_{}", place.suffix);
    let found = async |owner: &str| {
        let found = set_aside(&place.admin, &prefix, Some(owner)).await;
        found.unwrap()
    };
    assert_eq!(found(&owner).await, std::slice::from_ref(&kept));
    assert!(found("somebody").await.is_empty());
    admin(format!("DROP DATABASE {foreign}")).await;

    // An earlier version could stop between the names. A start must not hide that.
    admin(format!("DROP DATABASE {live} WITH (FORCE)")).await;
    let error = database::setup(&place.env).await.unwrap_err().to_string();
    assert!(error.contains(&kept) && error.contains("--undo"), "{error}");
    assert!(!there(&live).await);
    exchange(&place.admin, &live, &kept, "unused")
        .await
        .unwrap();
    assert_eq!(said(&live).await, None);
    database::setup(&place.env).await.unwrap();
    place.remove().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_restores_at_once_never_take_each_others_database() {
    let Some(place) = installation().await else {
        return;
    };
    let (one, two) = (place.restore().await, place.restore().await);
    // In the same second, and maybe of the same backup.
    let (first, second) = tokio::join!(one.scratch(), two.scratch());
    let (first, second) = (first.unwrap(), second.unwrap());
    assert_ne!(first.name, second.name);
    let there = async |name: &str| {
        let there = database::database_exists(&place.admin, name).await;
        there.unwrap()
    };
    // Whoever tidies up leaves both alone, what another installation has here, and what somebody
    // has made by hand under the name of a copy or of one that is kept.
    let others = [
        ("other", "restore"),
        ("db", "restore"),
        ("db", "before"),
        ("db", "failed"),
    ]
    .map(|(live, what)| format!("{live}_{}_{what}_20261228t030000z", place.suffix));
    let owner = format!("owner_{}", place.suffix);
    for other in &others {
        sqlx::raw_sql(AssertSqlSafe(format!(
            "CREATE DATABASE {other} OWNER {owner}"
        )))
        .execute(&place.admin)
        .await
        .unwrap();
    }
    let forget = async || place.restore().await.forget().await.unwrap();
    assert!(forget().await.is_empty());
    assert!(there(&first.name).await && there(&second.name).await);
    // The first one loses its power. What it left goes, and nothing else.
    let left = first.name.clone();
    drop(first);
    let gone = async {
        while forget().await != std::slice::from_ref(&left) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let gone = tokio::time::timeout(Duration::from_secs(20), gone).await;
    gone.expect("the rest of an interrupted restore stays");
    assert!(!there(&left).await && there(&second.name).await);
    // Nothing goes back to one that Aulora hasn't kept, neither.
    let error = one.undo(false).await.unwrap_err().to_string();
    assert!(error.contains("no database from before"), "{error}");
    // The second one takes the live one's place, and that one is kept until somebody forgets it.
    let live = format!("db_{}", place.suffix);
    let kept = format!("{live}_before_20261229t030000z");
    exchange(&place.admin, &live, &second.name, &kept)
        .await
        .unwrap();
    assert_eq!(forget().await, std::slice::from_ref(&kept));
    assert!(there(&live).await && !there(&kept).await);
    two.discard(second).await.unwrap();
    assert!(forget().await.is_empty());
    for other in &others {
        assert!(there(other).await, "{other} isn't ours");
        sqlx::raw_sql(AssertSqlSafe(format!("DROP DATABASE {other}")))
            .execute(&place.admin)
            .await
            .unwrap();
    }
    place.remove().await;
}

/// The key went once nothing in the live database needed it. The one from before a restore does.
#[tokio::test(flavor = "multi_thread")]
async fn the_way_back_from_a_restore_needs_the_key_of_then() {
    let Some(place) = installation().await else {
        return;
    };
    let origin = "https://team.example";
    // The first start notes a proof of the first key.
    let state = place.begin(origin).await.unwrap();
    let mut tx = state.pool().begin().await.unwrap();
    let events = vec![("synthetic", json!({})), ("synthetic", json!({}))];
    crate::command::publish(&mut tx, "old", events, 1)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    state.pool().close().await;
    let live = format!("db_{}", place.suffix);
    let kept = format!("{live}_before_20261228t030000z");
    let restore = place.restore().await;
    let copy = restore.scratch().await.unwrap();
    exchange(&place.admin, &live, &copy.name, &kept)
        .await
        .unwrap();
    restore.discard(copy).await.unwrap();
    // Whoever removes a key reads about it.
    let pool = place.connect().await;
    assert_eq!(put_aside(&pool).await.unwrap(), std::slice::from_ref(&kept));
    pool.close().await;

    let another = aulora_operator::install::random_key().unwrap();
    let without = place
        .env
        .with("AULORA_ENCRYPTION_KEY", &another)
        .with("AULORA_ENCRYPTION_KEY_VERSION", "2");
    let undo = async |env: Env, force: bool| {
        let settings = Settings {
            env,
            ..place.settings(origin)
        };
        let restore = Restore::with(&place.env, settings).await.unwrap();
        restore.undo(force).await.unwrap()
    };
    // Everything that a way back changes in the events.
    let streams = async |database: &str| -> (i64, i64, i64, i64) {
        let pool = place.own(database).await;
        let found = sqlx::query_as(
            "SELECT (SELECT count(*) FROM stream_events),
                (SELECT head FROM stream_heads WHERE stream = 'old'),
                (SELECT streams_from FROM installation),
                (SELECT last_value FROM file_revisions_id_seq)",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        pool.close().await;
        found
    };
    let before = streams(&kept).await;
    assert_eq!((before.0, before.1), (2, 2));
    // Also not by force, because no server starts without the active key.
    for force in [false, true] {
        let report = undo(without.clone(), force).await;
        assert!(!report.exchanged && report.locked, "{report:?}");
        assert!(
            report.problems.iter().any(|p| p.contains("key version 1")),
            "{report:?}"
        );
    }
    assert_eq!(streams(&kept).await, before, "nothing was changed");
    // With what `auloractl key remove` saved, it goes.
    let saved = json!({"1": {"AULORA_ENCRYPTION_KEY": KEY}}).to_string();
    let report = undo(without.with("AULORA_RETIRED_KEYS", &saved), false).await;
    assert!(report.exchanged, "{report:?}");
    let after = streams(&live).await;
    assert!(after.0 == 0 && after.1 > 2 && after.2 > before.2 && after.3 > before.3);
    let state = place.begin(origin).await.unwrap();
    assert_eq!(state.keys().active_version().as_deref(), Some("1"));
    state.pool().close().await;
    assert_eq!(place.restore().await.forget().await.unwrap().len(), 1);
    place.remove().await;
}

/// Everything else has moved to the new key. Without the old one a device that sends its command
/// once more gets no answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_receipt_alone_still_needs_the_key_that_made_it() {
    let Some(place) = installation().await else {
        return;
    };
    let origin = "https://team.example";
    let state = place.begin(origin).await.unwrap();
    place.use_it(&state).await;
    let another = aulora_operator::install::random_key().unwrap();
    let without = place
        .env
        .with("AULORA_ENCRYPTION_KEY", &another)
        .with("AULORA_ENCRYPTION_KEY_VERSION", "2");
    let old = json!({"1": {"AULORA_ENCRYPTION_KEY": KEY}}).to_string();
    let with = without.with("AULORA_RETIRED_KEYS", &old);
    keys::rotate_to(&state, &with).await.unwrap();
    let long = Duration::from_secs(40);
    while reseal::step(&state, long).await.unwrap() {}
    let left = reseal::uses(&state, "1").await.unwrap();
    assert!(left.iter().all(|one| one.ends), "{left:?}");
    assert!(left.iter().any(|one| one.place == "receipts.digest"));
    state.pool().close().await;

    let live = format!("db_{}", place.suffix);
    let kept = format!("{live}_before_20261228t030000z");
    // What a trial and a restore look at.
    let sha = "ab".repeat(32);
    let manifest: Manifest = serde_json::from_value(json!({
        "format": 1, "name": "20261228T030000Z", "createdAt": 0, "serverVersion": "2.0.0",
        "origin": origin, "migration": 1, "keys": [], "missing": [],
        "dump": {"sha256": sha, "bytes": 100}, "objects": {},
    }))
    .unwrap();
    let look = async |env: &Env| {
        let mut report = Report::default();
        let restore = place.restore_with(env).await;
        restore
            .inspect(&live, &manifest, &mut report)
            .await
            .unwrap();
        report
    };
    let needs = |report: &Report| report.problems.iter().any(|p| p.contains("key version 1"));
    let is_idle = |report: &Report| {
        let mut notes = report.notes.iter();
        notes.any(|note| note.contains("nothing in it needs key version 1"))
    };
    let report = look(&without).await;
    assert!(
        needs(&report) && !is_idle(&report) && !report.locked,
        "{report:?}"
    );
    let report = look(&with).await;
    assert!(report.passed(), "{report:?}");

    // The same database is the way back from a restore.
    let restore = place.restore().await;
    let copy = restore.scratch().await.unwrap();
    exchange(&place.admin, &live, &copy.name, &kept)
        .await
        .unwrap();
    restore.discard(copy).await.unwrap();
    let restore = place.restore_with(&without).await;
    let report = restore.undo(false).await.unwrap();
    assert!(
        !report.exchanged && needs(&report) && !is_idle(&report),
        "{report:?}"
    );
    let restore = place.restore_with(&with).await;
    let report = restore.undo(false).await.unwrap();
    assert!(report.exchanged, "{report:?}");

    // A month later it has ended, and then nothing needs the key.
    let pool = place.own(&live).await;
    for sql in ["DELETE FROM receipts", "DELETE FROM email_proofs"] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    pool.close().await;
    let report = look(&without).await;
    assert!(report.passed() && is_idle(&report), "{report:?}");
    assert_eq!(place.restore().await.forget().await.unwrap().len(), 1);
    place.remove().await;
}

/// It looks at neither files nor owners and keeps everybody signed in, so it is for nothing but the
/// end of an update that failed.
#[tokio::test(flavor = "multi_thread")]
async fn a_rewind_takes_only_the_backup_of_the_update_that_is_on_trial() {
    let Some(place) = installation().await else {
        return;
    };
    let state = place.begin("https://team.example").await.unwrap();
    place.claim().await;
    state.pool().close().await;
    let root = std::env::temp_dir().join(format!("aulora-{:032x}", rand::random::<u128>()));
    let env = place.env.with("BACKUP_DIR", root.to_str().unwrap());
    let restore = Restore::with(&env, place.settings("https://team.example"));
    let restore = restore.await.unwrap();
    let (earlier, right) = ("20261227T030000Z", "20261228T030000Z");
    let manifest = |name: &str, workspace: Option<&str>| -> Manifest {
        let sha = "ab".repeat(32);
        serde_json::from_value(json!({
            "format": 1, "name": name, "createdAt": 0, "serverVersion": "2.0.0",
            "origin": "https://other.example", "workspace": workspace, "migration": 1,
            "keys": [], "missing": [], "dump": {"sha256": sha, "bytes": 100}, "objects": {},
        }))
        .unwrap()
    };
    let refuses = async |name: &str, workspace: Option<&str>, word: &str| {
        let refused = restore.leads_back(&manifest(name, workspace)).await;
        let refused = format!("{:#}", refused.unwrap_err());
        assert!(
            refused.contains(word) && refused.contains("--replace"),
            "{refused}"
        );
    };
    // Two updates, and a backup by hand after them.
    for (at, name, trigger) in [
        (1_i64, earlier, "update"),
        (2, right, "update"),
        (3, "20261229T030000Z", "manual"),
    ] {
        sqlx::query(
            "INSERT INTO backup_runs (id, trigger, state, requested_at, name)
             VALUES ($1, $2, 'succeeded', $3, $1)",
        )
        .bind(name)
        .bind(trigger)
        .bind(at)
        .execute(&place.server)
        .await
        .unwrap();
    }
    // The last update was accepted, and people have written since.
    refuses(right, Some("synthetic"), "no update is on trial").await;
    installation::set_trial(&place.server, Some(1))
        .await
        .unwrap();
    for other in [earlier, "20261229T030000Z", "20261230T030000Z"] {
        refuses(other, Some("synthetic"), right).await;
    }
    for other in [Some("another"), None] {
        refuses(right, other, "another server").await;
    }
    let good = manifest(right, Some("synthetic"));
    restore.leads_back(&good).await.unwrap();

    // The command itself asks that first, and no force helps.
    for name in [earlier, right] {
        let run = root.join("runs").join(name);
        std::fs::create_dir_all(&run).unwrap();
        let text = serde_json::to_vec(&manifest(name, Some("synthetic"))).unwrap();
        std::fs::write(run.join("manifest.json"), text).unwrap();
    }
    let refused = restore.run(earlier, Mode::Rewind, true).await.unwrap_err();
    assert!(refused.to_string().contains(right), "{refused:#}");
    // The right one goes on, and here its dump is missing.
    let report = restore.run(right, Mode::Rewind, true).await.unwrap();
    assert!(
        !report.exchanged && report.problems[0].contains("dump"),
        "{report:?}"
    );

    // Without its key no server would start with the old data either.
    let live = format!("db_{}", place.suffix);
    let mut report = Report::default();
    restore.can_start(&live, &mut report).await.unwrap();
    assert!(report.passed() && !report.locked, "{report:?}");
    let another = aulora_operator::install::random_key().unwrap();
    let settings = Settings {
        env: place.env.with("AULORA_ENCRYPTION_KEY", &another),
        ..place.settings("https://team.example")
    };
    let wrong = Restore::with(&env, settings).await.unwrap();
    wrong.can_start(&live, &mut report).await.unwrap();
    assert!(report.locked, "{report:?}");
    std::fs::remove_dir_all(root).unwrap();
    place.remove().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backup_never_replaces_data_of_which_nobody_can_tell_whose_it_is() {
    let Some(place) = installation().await else {
        return;
    };
    let restore = place.restore().await;
    let foreign = async |workspace: Option<&str>| {
        let sha = "ab".repeat(32);
        let manifest: Manifest = serde_json::from_value(json!({
            "format": 1, "name": "20261218T030000Z", "createdAt": 0, "serverVersion": "2.0.0",
            "origin": "https://other.example", "workspace": workspace, "migration": 1,
            "keys": [], "missing": [], "dump": {"sha256": sha, "bytes": 100}, "objects": {},
        }))
        .unwrap();
        restore.foreign(&manifest).await
    };
    // It has no owner yet.
    assert_eq!(foreign(Some("another")).await, None);
    assert_eq!(foreign(None).await, None);
    place.claim().await;
    assert_eq!(foreign(Some("synthetic")).await, None);
    // The backup is from before anybody had claimed its server.
    let said = foreign(None).await.unwrap();
    assert!(said.contains("had no owner yet"), "{said}");
    let said = foreign(Some("another")).await.unwrap();
    assert!(
        said.contains("another server") && said.contains("other.example"),
        "{said}"
    );

    let owner = database::Connection::from_env(&place.env, "AULORA_MIGRATION_DATABASE_URL");
    let owner = owner.unwrap().pool().await.unwrap();
    let revoke = async |role: &str| {
        let sql = format!("REVOKE ALL ON workspace FROM {role}_{}", place.suffix);
        sqlx::raw_sql(AssertSqlSafe(sql))
            .execute(&owner)
            .await
            .unwrap()
    };
    // The serving role isn't the only one that can tell.
    revoke("server").await;
    assert_eq!(foreign(Some("synthetic")).await, None);
    revoke("owner").await;
    for workspace in [Some("synthetic"), Some("another"), None] {
        let said = foreign(workspace).await.unwrap();
        assert!(said.contains("can't be read"), "{said}");
    }
    owner.close().await;

    // A machine that lost its data has nothing to protect.
    let live = format!("db_{}", place.suffix);
    let gone = format!("gone_{}", place.suffix);
    exchange(&place.admin, &gone, &live, "unused")
        .await
        .unwrap();
    assert_eq!(foreign(Some("another")).await, None);
    exchange(&place.admin, &live, &gone, "unused")
        .await
        .unwrap();
    place.remove().await;
}

/// Coolify has no `auloractl` to say which backups lead back.
#[tokio::test(flavor = "multi_thread")]
async fn a_way_back_stays_until_the_next_version_has_proved_itself() {
    let Some(place) = installation().await else {
        return;
    };
    let root = std::env::temp_dir().join(format!("aulora-{:032x}", rand::random::<u128>()));
    let env = place
        .env
        .with("AULORA_SITE_URL", "https://team.example")
        .with("BACKUP_DIR", root.to_str().unwrap());
    let runner = backup::Runner::from_env(&env).await.unwrap();
    let names = [1, 2, 3, 4].map(|day| format!("2026120{day}T030000Z"));
    // One before each of two updates, one that somebody asked for, and one before a third.
    for (at, (name, trigger)) in names
        .iter()
        .zip(["update", "update", "manual", "update"])
        .enumerate()
    {
        let run = runner.archive.run(name);
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(run.join("manifest.json"), "{}").unwrap();
        sqlx::query(
            "INSERT INTO backup_runs (id, trigger, state, requested_at, name)
             VALUES ($1, $2, 'succeeded', $3, $1)",
        )
        .bind(name)
        .bind(trigger)
        .bind(at as i64)
        .execute(&place.server)
        .await
        .unwrap();
    }
    let accept = async |nth: usize| {
        sqlx::query("UPDATE backup_runs SET accepted_at = $2 WHERE id = $1")
            .bind(&names[nth])
            .bind(nth as i64 + 10)
            .execute(&place.server)
            .await
            .unwrap();
    };
    let pinned = || {
        let pinned = [0, 1, 2, 3].map(|nth| runner.archive.pinned(&names[nth]));
        pinned.map(u8::from)
    };
    // With `auloractl` nothing is ever accepted here, and its own pins stay.
    runner.archive.pin(&[names[2].as_str()]).unwrap();
    runner.follow_updates().await.unwrap();
    assert_eq!(pinned(), [0, 0, 1, 0]);
    accept(0).await;
    runner.follow_updates().await.unwrap();
    // The third update runs, and may still fail.
    assert_eq!(pinned(), [1, 0, 0, 1]);
    runner.keep_ways_back(Some(&names[3])).await.unwrap();
    assert_eq!(pinned(), [1, 0, 0, 1]);
    accept(3).await;
    runner.follow_updates().await.unwrap();
    assert_eq!(pinned(), [0, 0, 0, 1]);

    // Two more tries. The first deployment lands only while the second one makes its backup, so
    // that one has the new database already. Nobody knows yet which is the way back. The migration
    // of the new version has a lower number than the newest one, as 0804 had beside 1751.
    let tries = ["20261206T030000Z", "20261207T030000Z"];
    let owner = database::Connection::from_env(&place.env, "AULORA_MIGRATION_DATABASE_URL");
    let owner = owner.unwrap().pool().await.unwrap();
    let mut shapes = Vec::new();
    for (at, name) in tries.iter().enumerate() {
        if at == 1 {
            sqlx::raw_sql(
                "INSERT INTO _sqlx_migrations VALUES (2, 'lower', now(), true, '\\x00', 0)",
            )
            .execute(&owner)
            .await
            .unwrap();
        }
        let mut db = place.server.acquire().await.unwrap();
        shapes.push(installation::fingerprint(&mut db).await.unwrap());
        drop(db);
        let run = runner.archive.run(name);
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(run.join("manifest.json"), "{}").unwrap();
        sqlx::query(
            "INSERT INTO backup_runs (id, trigger, state, requested_at, name, update_to,
                dump_schema, dump_shape)
             VALUES ($1, 'update', 'succeeded', $2, $1, '2.1.0',
                (SELECT max(version) FROM _sqlx_migrations), $3)",
        )
        .bind(name)
        .bind(at as i64 + 6)
        .bind(&shapes[at])
        .execute(&place.server)
        .await
        .unwrap();
        runner.keep_ways_back(Some(name)).await.unwrap();
    }
    owner.close().await;
    assert_ne!(shapes[0], shapes[1]);
    let tried = || tries.map(|name| runner.archive.pinned(name));
    assert_eq!((pinned(), tried()), ([0, 0, 0, 1], [true, true]));
    let mut db = place.server.acquire().await.unwrap();
    coolify::proved(&mut db, "2.1.0", 100).await.unwrap();
    drop(db);
    let way_back: String = sqlx::query_scalar("SELECT id FROM backup_runs WHERE accepted_at = 100")
        .fetch_one(&place.server)
        .await
        .unwrap();
    assert_eq!(way_back, tries[0], "the other one has the new database");
    runner.follow_updates().await.unwrap();
    assert_eq!((pinned(), tried()[0]), ([0, 0, 0, 0], true));

    // After a restore none of them says any more which version ran before this one.
    quiet(&place.server, &names[0]).await.unwrap();
    runner.follow_updates().await.unwrap();
    assert_eq!((pinned(), tried()[0]), ([0, 0, 0, 0], true));
    drop(runner);
    std::fs::remove_dir_all(root).unwrap();
    place.remove().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_restore_no_cursor_fits_any_more() {
    let Some(server) = claimed().await else {
        return;
    };
    let pool = server.state.pool();
    let publish = async |stream: &str| {
        let mut tx = pool.begin().await.unwrap();
        let events = vec![("synthetic", json!({}))];
        crate::command::publish(&mut tx, stream, events, 1)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let head = sqlx::query_scalar::<_, i64>("SELECT head FROM stream_heads WHERE stream = $1");
        head.bind(stream).fetch_one(pool).await.unwrap()
    };
    assert_eq!((publish("old").await, publish("old").await), (1, 2));
    let before = Clock::System.now();
    renew_streams(pool).await.unwrap();
    // A client with cursor 2 is behind the new head, and finds a gap.
    let events = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM stream_events");
    assert_eq!(events.fetch_one(pool).await.unwrap(), 0);
    let first = publish("old").await;
    assert!(first > before, "{first}");
    // Also a stream that the backup doesn't know.
    assert!(publish("new").await > before);
    renew_streams(pool).await.unwrap();
    assert!(publish("old").await > first + 1);
    let version = "SELECT nextval('file_revisions_id_seq')";
    let version = sqlx::query_scalar::<_, i64>(version).fetch_one(pool);
    assert!(version.await.unwrap() > before);
    server.close().await;
}

/// It has heard of more than the backup knows. By the time that it asks again, new events have the
/// same places as those that it had.
#[tokio::test(flavor = "multi_thread")]
async fn a_bot_learns_that_a_backup_took_the_place_of_what_it_knew() {
    use crate::bots::poll;
    use aulora_api::{
        bots::{Ask, Happened},
        chat::{Mentions, SendMessage},
    };
    let Some(server) = claimed().await else {
        return;
    };
    let pool = server.state.pool();
    let (bot, _) = server.sign_in("bot_b").await;
    sqlx::raw_sql(
        "INSERT INTO members (user_id, joined_at, bot_grants)
            VALUES ('bot_b', 1, (1::bigint << 0) | (1::bigint << 21));
         INSERT INTO bots (id, user_id, name, created_by, created_at, revision, status_at)
            VALUES ('b', 'bot_b', 'Helper', 'owner', 1, 1, 1);
         INSERT INTO channels (id, kind, private, created_at) VALUES ('c', 'text', false, 1)",
    )
    .execute(pool)
    .await
    .unwrap();
    let say = async |body: &str| {
        let message = SendMessage {
            channel: Id::new("c").unwrap(),
            body: body.into(),
            thread: None,
            reply_to: None,
            attachments: vec![],
            mentions: Mentions::default(),
        };
        run(&server, "owner", &message).await.unwrap();
    };
    let hear = async |cursor: i64| {
        let ask = Ask {
            cursor: Some(cursor),
            limit: None,
        };
        let heard = poll(&server.state, &bot, ask).await.unwrap();
        let posted = heard
            .events
            .into_iter()
            .filter_map(|event| match event.what {
                Happened::Posted { message } => message.body,
                _ => None,
            });
        (posted.collect::<Vec<_>>(), heard.cursor, heard.missed)
    };
    say("in the backup").await;
    let (heard, last, missed) = hear(0).await;
    assert_eq!((heard, missed), (vec!["in the backup".to_owned()], false));
    renew_streams(pool).await.unwrap();
    for body in ["one", "two", "three"] {
        say(body).await;
    }
    // Two more came to it before the restore.
    let (heard, next, missed) = hear(last + 2).await;
    assert_eq!(
        (heard.join(" "), missed),
        ("one two three".to_owned(), true)
    );
    assert_eq!(hear(next).await, (vec![], next, false));
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restored_server_is_quiet_and_says_what_came_back() {
    let Some(server) = claimed().await else {
        return;
    };
    let pool = server.state.pool();
    let nothing = returned(pool, server.now()).await.unwrap();
    assert_eq!(nothing.len(), 2);
    assert!(nothing[1].contains("password") && nothing[1].contains("second factor"));
    // The backup before an update that Coolify was making.
    sqlx::raw_sql(
        "UPDATE host_updates SET phase = 'installing', step = 'Making a backup', started_at = 1;
         INSERT INTO users VALUES ('hook', 0);
         INSERT INTO invites (id, kind, code_mac, hint, created_by, created_at, max_uses, uses,
            expires_at, revoked_at) VALUES
            ('open', 'link', sha256('1'), 'h', 'owner', 0, 0, 7, NULL, NULL),
            ('used', 'link', sha256('2'), 'h', 'owner', 0, 1, 1, NULL, NULL),
            ('over', 'link', sha256('3'), 'h', 'owner', 0, 1, 0, 1, NULL),
            ('gone', 'link', sha256('4'), 'h', 'owner', 0, 1, 0, NULL, 1);
         INSERT INTO meetings (id, title, starts_at, lead_minutes, invite_only, created_by, status,
            created_at, updated_at)
            VALUES ('m', 'A meeting', 0, 0, true, 'owner', 'scheduled', 0, 0);
         INSERT INTO guest_links (id, code_hash, meeting_id, created_by, created_at, expires_at,
            max_uses, uses, revoked_at) VALUES
            ('a', sha256('1'), 'm', 'owner', 0, 9000000000000, 5, 1, NULL),
            ('b', sha256('2'), 'm', 'owner', 0, 9000000000000, 5, 0, NULL),
            ('c', sha256('3'), 'm', 'owner', 0, 9000000000000, 5, 5, NULL),
            ('d', sha256('4'), 'm', 'owner', 0, 1, 5, 0, NULL),
            ('e', sha256('5'), 'm', 'owner', 0, 9000000000000, 5, 0, 1);
         INSERT INTO webhooks (id, user_id, channel_id, name, token_hash, token_hint, created_by,
            created_at) VALUES ('w', 'hook', 'c', 'Synthetic', sha256('x'), 'hint', 'owner', 0)",
    )
    .execute(pool)
    .await
    .unwrap();
    quiet(pool, "20261228T030000Z").await.unwrap();
    let updates = ask(&server, "owner", &GetUpdates {}).await.unwrap();
    assert_eq!((updates.phase, updates.step), (UpdatePhase::Idle, None));
    assert!(updates.error.unwrap().contains("Check again"));
    let count = |table: &str| format!("SELECT count(*) FROM {table}");
    let tokens = sqlx::query_scalar::<_, i64>(AssertSqlSafe(count("mcp_tokens")))
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(tokens, 0);
    let said = returned(pool, server.now()).await.unwrap();
    assert_eq!(said.len(), 4, "{said:?}");
    assert!(
        said[2].contains("open: 1, links for guests: 2."),
        "{said:?}"
    );
    assert!(said[3].contains("Synthetic"), "{said:?}");
    server.close().await;
}

/// What owners read after a restore about the backup that it came from.
#[tokio::test(flavor = "multi_thread")]
async fn a_restored_backup_is_as_old_and_as_good_as_it_was() {
    let Some(server) = claimed().await else {
        return;
    };
    let pool = server.state.pool();
    let made = server.now() - 10 * 24 * 60 * 60 * 1000;
    let sha = "ab".repeat(32);
    let after = async |without_vault: bool, missing: &[&str], is_whole: Option<bool>| {
        // The dump has its own run like this.
        sqlx::raw_sql("DELETE FROM backup_runs")
            .execute(pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO backup_runs (id, trigger, state, requested_at, beat_at)
             VALUES ('own', 'scheduled', 'running', $1, $1)",
        )
        .bind(made - 1000)
        .execute(pool)
        .await
        .unwrap();
        let object = json!({"sha256": sha, "bytes": 5, "referenced": true});
        let manifest: Manifest = serde_json::from_value(json!({
            "format": 1, "name": "20261218T030000Z", "createdAt": made, "serverVersion": "2.0.0",
            "origin": "https://team.example", "migration": 1, "keys": [], "missing": missing,
            "dump": {"sha256": sha, "bytes": 100}, "withoutVault": without_vault,
            "objects": {"a/1": object, "a/2": object},
        }))
        .unwrap();
        end_own_run(pool, &manifest, is_whole).await.unwrap();
        quiet(pool, &manifest.name).await.unwrap();
        let seen = ask(&server, "owner", &GetOverview {}).await.unwrap();
        let checks = seen
            .checks
            .into_iter()
            .filter(|check| check.what == "backups");
        let said: Vec<String> = checks.map(|check| check.detail).collect();
        (seen.backups, said.join("\n"))
    };

    let (backups, said) = after(false, &[], Some(true)).await;
    let last = backups.last.unwrap();
    assert_eq!((last.at, last.state), (made, BackupState::Succeeded));
    assert_eq!((last.bytes, last.message), (Some(105), None));
    assert_eq!(backups.last_good_at, Some(made));
    assert!(
        said.contains("Backups have stopped") && said.contains("10 days ago"),
        "{said}"
    );

    // This machine still has Vault, and a trial would have failed.
    let (backups, said) = after(true, &[], Some(true)).await;
    assert_eq!(
        (backups.last_good_at, backups.last_checked_at),
        (None, None)
    );
    assert!(
        backups
            .last
            .unwrap()
            .message
            .unwrap()
            .contains("Vault's storage")
    );
    assert!(said.contains("doesn't have Vault's storage"), "{said}");

    let (backups, said) = after(false, &["a/3"], Some(false)).await;
    let last = backups.last.unwrap();
    assert_eq!((last.at, last.state), (made, BackupState::Incomplete));
    assert_eq!(
        (backups.last_good_at, backups.last_checked_at),
        (None, None)
    );
    assert!(said.contains("lost 1 stored files"), "{said}");

    // Damaged since, and put in place by force.
    let (backups, said) = after(false, &[], Some(false)).await;
    assert_eq!(backups.last_good_at, None);
    assert!(said.contains("failed its trial restore"), "{said}");
    // The way back from a failed update looks at no files, and says nothing about them.
    let (backups, _) = after(false, &[], None).await;
    assert_eq!(
        (backups.last_good_at, backups.last_checked_at),
        (Some(made), None)
    );
    server.close().await;
}

/// A device that takes a restore for a sign-out deletes what somebody wrote there.
#[tokio::test(flavor = "multi_thread")]
async fn a_restore_never_looks_as_if_somebody_was_signed_out() {
    let Some(server) = claimed().await else {
        return;
    };
    let pool = server.state.pool();
    // The second one never joined, and that is no reason to say more.
    let (_, owner) = server.sign_in("owner").await;
    let (_, visitor) = server.sign_in("visitor").await;
    let (gone, before) = server.sign_in("owner").await;
    sqlx::query("UPDATE sessions SET revoked_at = $2, reason = 'ended' WHERE id = $1")
        .bind(gone.session.as_str())
        .bind(server.now())
        .execute(pool)
        .await
        .unwrap();
    quiet(pool, "20261228T030000Z").await.unwrap();
    let why = async |token: &str| {
        let mut db = pool.acquire().await.unwrap();
        let caller = crate::Caller::authenticate(&mut db, token, server.now()).await;
        let refused = caller.unwrap_err();
        assert_eq!(refused.code(), Code::SignInRequired);
        refused.over()
    };
    assert_eq!(why(&owner).await, None);
    assert_eq!(why(&visitor).await, None);
    // Somebody had ended this one before the backup was made.
    assert_eq!(why(&before).await, Some(SessionOver::Ended));
    // Also much later, when all of them would have run out.
    server.advance(400 * 24 * 60 * 60 * 1000);
    assert_eq!(why(&owner).await, None);

    // Who was a member is as old as the backup. The visitor can have joined since, and written
    // something on the phone whose session had ended by itself before.
    renew_streams(pool).await.unwrap();
    let restored: i64 = sqlx::query_scalar("SELECT streams_from FROM installation")
        .fetch_one(pool)
        .await
        .unwrap();
    let (phone, token) = server.sign_in("visitor").await;
    let ended = async |at: i64, reason: SessionOver| {
        sqlx::query("UPDATE sessions SET revoked_at = $2, reason = $3 WHERE id = $1")
            .bind(phone.session.as_str())
            .bind(at)
            .bind(reason.name())
            .execute(pool)
            .await
            .unwrap();
        why(&token).await
    };
    for reason in [SessionOver::PasswordChanged, SessionOver::RanOut] {
        assert_eq!(ended(restored, reason).await, Some(reason));
        // After the restore it is known again who has no place here.
        let after = ended(restored + 1, reason).await;
        assert_eq!(after, Some(SessionOver::Ended));
    }
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_stops_for_files_that_were_lost_just_now() {
    let Some(server) = claimed().await else {
        return;
    };
    let pool = server.state.pool();
    let add = async |id: &str, state: &str, lost: i64, new: Option<i64>| {
        sqlx::query(
            "INSERT INTO backup_runs (id, trigger, state, requested_at, lost_files, newly_lost)
             VALUES ($1, 'update', $2, 1, $3, $4)",
        )
        .bind(id)
        .bind(state)
        .bind(lost)
        .bind(new)
        .execute(pool)
        .await
        .unwrap();
        let state = coolify::backed_up(pool, id).await.unwrap();
        state.unwrap()
    };
    assert_eq!(add("1", "incomplete", 1, Some(1)).await, "incomplete");
    assert_eq!(add("2", "incomplete", 1, Some(0)).await, "succeeded");
    // As many as before, but one of them came back and another one went.
    assert_eq!(add("3", "incomplete", 1, Some(1)).await, "incomplete");
    assert_eq!(add("4", "failed", 0, None).await, "failed");
    assert_eq!(add("5", "succeeded", 0, Some(0)).await, "succeeded");
    // Nobody has compared them.
    assert_eq!(add("6", "incomplete", 1, None).await, "incomplete");
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_version_on_trial_does_nothing_until_it_is_accepted() {
    let Some(place) = installation().await else {
        return;
    };
    let pool = place.connect().await;
    installation::set_trial(&pool, Some(1)).await.unwrap();
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = free.local_addr().unwrap().to_string();
    drop(free);
    let status = async |path: &str| {
        let reply = reqwest::get(format!("http://{address}{path}")).await.ok()?;
        Some(reply.status().as_u16())
    };
    let waiting = async || {
        let count = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM jobs");
        count.fetch_one(&place.server).await.unwrap()
    };
    let meanwhile = async {
        while status("/health/ready").await.is_none() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(status("/health/ready").await, Some(202));
        assert_eq!(status("/health/live").await, Some(200));
        for path in ["/v2/config", "/v2/setup", "/.well-known/aulora.json"] {
            assert_eq!(status(path).await, Some(503), "{path}");
        }
        assert_eq!(waiting().await, 0, "not even the regular jobs");
        installation::set_trial(&place.server, None).await.unwrap();
    };
    let settings = place.settings("https://team.example");
    let serving = start_serving(&pool, &settings, modules, &address);
    let (started, ()) = tokio::join!(serving, meanwhile);
    let (router, _, listener) = started.unwrap().unwrap();
    assert!(waiting().await > 0);
    let service = router.into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, service).await });
    assert_eq!(status("/health/ready").await, Some(200));
    assert_eq!(status("/v2/config").await, Some(200));
    pool.close().await;
    place.remove().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_key_in_a_sealed_vault_comes_back_without_a_restart() {
    let Some(place) = installation().await else {
        return;
    };
    let vault = Vault::closed(503);
    vault.open.store(true, Ordering::SeqCst);
    let context = || aulora_crypto::Context::new("test").record("1");
    let first = place.connect().await;
    let settings = place.with_vault(&vault);
    let (_, state) = start(first.clone(), settings, modules()).await.unwrap();
    let old = state.keys().seal_string(&context(), "old data").unwrap();
    first.close().await;
    let pool = place.connect().await;
    // Version 2 is local, and version 1 stays in Vault.
    let mut settings = place.with_vault(&vault);
    settings.env = settings
        .env
        .with("AULORA_EKM_PROVIDER", "local")
        .with("AULORA_ENCRYPTION_KEY_VERSION", "2")
        .with(
            "AULORA_RETIRED_KEYS",
            r#"{"1": {"AULORA_EKM_PROVIDER": "vault"}}"#,
        );
    keys::rotate_now(&pool, &settings).await.unwrap();

    vault.open.store(false, Ordering::SeqCst);
    let (_, state) = start(pool.clone(), settings, modules()).await.unwrap();
    let ring = state.keys();
    assert_eq!(ring.active_version().as_deref(), Some("2"));
    let new = ring.seal_string(&context(), "new data").unwrap();
    assert!(ring.open_string(&context(), &old).is_err());

    vault.open.store(true, Ordering::SeqCst);
    let opened = async {
        while ring.open_string(&context(), &old).is_err() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let opened = tokio::time::timeout(Duration::from_secs(20), opened).await;
    opened.expect("version 1 never came back");
    assert_eq!(ring.open_string(&context(), &old).unwrap(), "old data");
    assert_eq!(ring.open_string(&context(), &new).unwrap(), "new data");
    assert_eq!(ring.active_version().as_deref(), Some("2"));
    pool.close().await;
    place.remove().await;
}

async fn refused(pool: &PgPool, sql: &str) {
    let error = sqlx::raw_sql(AssertSqlSafe(sql))
        .execute(pool)
        .await
        .expect_err(sql);
    let sqlx::Error::Database(error) = error else {
        panic!("{sql}: {error}");
    };
    assert_eq!(error.code().as_deref(), Some("42501"), "{sql}: {error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_serving_role_cannot_touch_the_guard_or_the_schema() {
    let Some(place) = installation().await else {
        return;
    };
    let owner = format!("owner_{}", place.suffix);
    for sql in [
        "ALTER TABLE factors DISABLE TRIGGER ALL",
        "DROP TRIGGER guard_factor ON factors",
        "DROP FUNCTION guard_factor() CASCADE",
        "CREATE OR REPLACE FUNCTION guard_factor() RETURNS trigger LANGUAGE plpgsql
            AS $$ BEGIN RETURN OLD; END $$",
        "TRUNCATE factors",
        "UPDATE factor_removals SET used_at = NULL",
        "DELETE FROM factor_removals",
        "UPDATE factor_verifications SET kind = 'code'",
        "DELETE FROM encryption_keys",
        "DELETE FROM reseal_cursors",
        "DELETE FROM installation",
        "DELETE FROM _sqlx_migrations",
        "UPDATE _sqlx_migrations SET success = true",
        "CREATE TABLE mine (id int)",
        "SET session_replication_role = 'replica'",
        &format!("SET ROLE {owner}"),
    ] {
        refused(&place.server, sql).await;
    }
    for sql in [
        "SELECT * FROM factors",
        "SELECT * FROM _sqlx_migrations",
        "UPDATE encryption_keys SET kek_id = kek_id",
        "DELETE FROM jobs WHERE false",
    ] {
        sqlx::raw_sql(sql).execute(&place.server).await.expect(sql);
    }
    place.remove().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_backup_role_reads_everything_and_writes_only_its_history() {
    let Some(place) = installation().await else {
        return;
    };
    let backup = database::Connection::from_env(&place.env, "AULORA_BACKUP_DATABASE_URL");
    let backup = backup.unwrap().pool().await.unwrap();
    for sql in [
        "SELECT * FROM factors",
        "SELECT * FROM _sqlx_migrations",
        "DELETE FROM objects_given_up",
    ] {
        sqlx::raw_sql(sql).execute(&backup).await.expect(sql);
    }
    for sql in [
        "UPDATE installation SET held_since = NULL",
        "DELETE FROM backup_runs",
        "INSERT INTO objects_given_up VALUES ('x', 0)",
        "INSERT INTO users VALUES ('x', 0)",
        "DELETE FROM factors",
    ] {
        refused(&backup, sql).await;
    }
    backup.close().await;
    place.remove().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_the_owner_serves_only_its_own_version() {
    let Some(place) = installation().await else {
        return;
    };
    let origin = "https://team.example";
    let refusal = async || match place.begin(origin).await {
        Ok(state) => {
            state.pool().close().await;
            None
        }
        Err(e) => Some(e.to_string()),
    };
    assert_eq!(refusal().await, None, "the setup prepared everything");
    let owner = database::Connection::from_env(&place.env, "AULORA_MIGRATION_DATABASE_URL");
    let owner = owner.unwrap().pool().await.unwrap();
    let change = async |sql: &'static str| {
        sqlx::raw_sql(sql).execute(&owner).await.unwrap();
        refusal().await
    };
    let newer = "INSERT INTO _sqlx_migrations VALUES (99999, 'later', now(), true, '\\x00', 0)";
    assert!(change(newer).await.unwrap().contains("newer server"));
    // The setup before the start says so too, and changes nothing.
    let error = database::setup(&place.env).await.unwrap_err().to_string();
    assert!(error.contains("newer version"), "{error}");
    let gone = "DELETE FROM _sqlx_migrations WHERE version = 99999";
    assert_eq!(change(gone).await, None);
    let behind = "DELETE FROM _sqlx_migrations WHERE version = 1601";
    assert!(change(behind).await.unwrap().contains("behind"));
    owner.close().await;
    place.remove().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_at_another_address_sends_nothing_until_it_goes_live() {
    let Some(place) = installation().await else {
        return;
    };
    // Why a server at this address is held. It stops again at once.
    let held = async |origin: &str| {
        let state = place.begin(origin).await.unwrap();
        let reason = state.held().map(str::to_owned);
        let request = Request::get("https://hooks.example/");
        if reason.is_some() {
            assert!(state.outbound().send(request).await.is_err());
        }
        state.pool().close().await;
        reason
    };
    assert_eq!(held("https://team.example").await, None);
    let reason = held("https://copy.example").await;
    let reason = reason.expect("another address");
    assert!(reason.contains("https://team.example"), "{reason}");
    // It stays held, also back at the old address.
    assert!(held("https://team.example").await.is_some());
    let live = installation::go_live(&place.server, "https://copy.example").await;
    assert!(live.unwrap());
    assert_eq!(held("https://copy.example").await, None);
    place.remove().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_backups_of_a_rehearsal_stay_on_its_own_machine() {
    let Some(place) = installation().await else {
        return;
    };
    let env = place.env.with("AULORA_SITE_URL", "https://team.example");
    let runner = backup::Runner::from_env(&env).await.unwrap();
    // A new machine with the old settings has the real server's store, too.
    let why = runner.stays().await.unwrap().unwrap();
    assert!(why.contains("no owner"), "{why}");
    place.claim().await;
    assert_eq!(runner.stays().await.unwrap(), None);
    for rehearsal in [false, true] {
        sqlx::query(
            "INSERT INTO imports (digest, source_version, rehearsal, started_at)
             VALUES ('synthetic', '1.9.2', $1, 1)
             ON CONFLICT (singleton) DO UPDATE SET rehearsal = excluded.rehearsal",
        )
        .bind(rehearsal)
        .execute(&place.server)
        .await
        .unwrap();
        assert_eq!(runner.stays().await.unwrap().is_some(), rehearsal);
    }
    drop(runner);
    place.remove().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_night_without_a_backup_is_what_an_owner_or_the_deployment_wanted() {
    let Some(place) = installation().await else {
        return;
    };
    let planned = async |env: &Env| {
        sqlx::query("DELETE FROM backup_runs")
            .execute(&place.server)
            .await
            .unwrap();
        let runner = backup::Runner::from_env(env).await.unwrap();
        runner.schedule().await.unwrap();
        // Again within the same night it is no news.
        runner.schedule().await.unwrap();
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM backup_runs")
            .fetch_one(&place.server)
            .await
            .unwrap()
    };
    let owner = async |off: Option<i64>| {
        sqlx::query("UPDATE installation SET nights_off_since = $1")
            .bind(off)
            .execute(&place.server)
            .await
            .unwrap();
    };
    let env = place.env.with("AULORA_SITE_URL", "https://team.example");
    let never = env.with("BACKUP_ENABLED", "false");
    assert_eq!(planned(&env).await, 0, "nobody owns it yet");
    place.claim().await;
    assert_eq!(planned(&env).await, 1);
    assert_eq!(planned(&never).await, 0);
    owner(Some(1)).await;
    assert_eq!(planned(&env).await, 0);
    owner(None).await;
    // The deployment's word stays the last one.
    assert_eq!(planned(&never).await, 0);
    assert_eq!(planned(&env).await, 1);
    place.remove().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backup_by_hand_waits_for_the_nightly_one() {
    let Some(place) = installation().await else {
        return;
    };
    let env = place.env.with("AULORA_SITE_URL", "https://team.example");
    let runner = backup::Runner::from_env(&env).await.unwrap();
    let night = runner.begin("scheduled", Duration::ZERO).await.unwrap();
    let error = runner.begin("manual", Duration::ZERO).await.unwrap_err();
    assert!(error.to_string().contains("another backup"), "{error}");
    let ends = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        sqlx::query("UPDATE backup_runs SET state = 'succeeded' WHERE id = $1")
            .bind(&night)
            .execute(&place.server)
            .await
            .unwrap();
    };
    let by_hand = runner.begin("manual", Duration::from_secs(20));
    let (by_hand, ()) = tokio::join!(by_hand, ends);
    assert_ne!(by_hand.unwrap(), night);
    drop(runner);
    place.remove().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn owners_ask_for_backups_once() {
    let Some(server) = claimed().await else {
        return;
    };
    let denied = run(&server, "mira", &RequestBackup {}).await.unwrap_err();
    assert!(matches!(denied.code(), Code::Denied | Code::NotFound));
    assert!(ask(&server, "mira", &Backups {}).await.is_err());
    let first = run(&server, "owner", &RequestBackup {}).await.unwrap();
    let second = run(&server, "owner", &RequestBackup {}).await.unwrap();
    assert_eq!(first, second);
    let list = ask(&server, "owner", &Backups {}).await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].state, BackupState::Requested);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn owners_ask_the_host_for_one_fixed_thing_at_a_time() {
    let Some(server) = claimed().await else {
        return;
    };
    let pool = server.state.pool().clone();
    let request = |action| RequestUpdate {
        action,
        version: (action == UpdateAction::Install).then(|| "2.1.0".into()),
    };
    let code = async |user: &str, action| {
        let result = run(&server, user, &request(action)).await;
        result.err().map(|e| e.code())
    };
    // Nobody listens on the machine.
    assert_eq!(
        code("owner", UpdateAction::Check).await,
        Some(Code::Conflict)
    );
    assert_eq!(host::poll(&pool, server.now()).await.unwrap(), None);
    assert!(code("mira", UpdateAction::Check).await.is_some());
    assert_eq!(
        code("owner", UpdateAction::Install).await,
        Some(Code::Conflict)
    );
    assert_eq!(code("owner", UpdateAction::Check).await, None);
    assert_eq!(
        code("owner", UpdateAction::Check).await,
        Some(Code::Conflict)
    );
    // Under way from the first moment on, or the page would stop asking.
    let phase = async || {
        let updates = ask(&server, "owner", &GetUpdates {}).await.unwrap();
        updates.phase
    };
    assert_eq!(phase().await, UpdatePhase::Checking);
    let polled = host::poll(&pool, server.now()).await.unwrap();
    assert_eq!(polled.as_deref(), Some("check"));
    assert_eq!(phase().await, UpdatePhase::Checking);
    assert_eq!(host::poll(&pool, server.now()).await.unwrap(), None);
    assert_eq!(phase().await, UpdatePhase::Checking);
    let report = r#"{"phase":"ready","step":null,"latestVersion":"2.1.0","notes":"New",
        "error":null,"automatic":true,"checkedAt":5}"#;
    host::report(&pool, report, server.now()).await.unwrap();
    let updates = ask(&server, "owner", &GetUpdates {}).await.unwrap();
    assert_eq!(updates.provider, UpdateProvider::Host);
    assert_eq!(updates.phase, UpdatePhase::Ready);
    assert_eq!(updates.latest_version.as_deref(), Some("2.1.0"));
    assert!(updates.connected && updates.automatic);
    // Only the version that is offered, and only by its name.
    for version in [None, Some("2.0.9".to_owned())] {
        let refused = run(&server, "owner", &RequestUpdate::install(version)).await;
        assert_eq!(refused.unwrap_err().code(), Code::Conflict);
    }
    assert_eq!(code("owner", UpdateAction::Install).await, None);
    assert_eq!(phase().await, UpdatePhase::Installing);
    let approved = async || host::approved(&pool).await.unwrap();
    assert_eq!(approved().await.as_deref(), Some("2.1.0"));
    // The host finds another one before it hears of the request. Then it never hears of it.
    let newer = report.replace("2.1.0", "2.2.0");
    host::report(&pool, &newer, server.now()).await.unwrap();
    assert_eq!(host::poll(&pool, server.now()).await.unwrap(), None);
    let updates = ask(&server, "owner", &GetUpdates {}).await.unwrap();
    assert_eq!(updates.phase, UpdatePhase::Ready);
    assert!(updates.error.unwrap().contains("Another version"));
    host::report(&pool, report, server.now()).await.unwrap();
    assert_eq!(code("owner", UpdateAction::Install).await, None);
    let polled = host::poll(&pool, server.now()).await.unwrap();
    assert_eq!(polled.as_deref(), Some("install"));
    // The host asks which one, because what it reported last may never have arrived.
    assert_eq!(approved().await.as_deref(), Some("2.1.0"));
    server.advance(31_000);
    let updates = ask(&server, "owner", &GetUpdates {}).await.unwrap();
    assert!(!updates.connected);
    server.close().await;
}

/// The release page and Coolify, both pretended.
struct Outside {
    pages: Vec<(String, Vec<u8>)>,
    /// What Coolify says about each deployment.
    status: Mutex<&'static str>,
    /// The deployment that Coolify already has for this commit.
    known: Mutex<Option<String>>,
    calls: Mutex<Vec<String>>,
}

impl HttpClient for Outside {
    fn send(&self, request: Request) -> Sending<'_> {
        let page = self.pages.iter().find(|(url, _)| *url == request.url);
        let body = if let Some((_, bytes)) = page {
            bytes.clone()
        } else {
            let mut calls = self.calls.lock().unwrap();
            calls.push(format!("{} {}", request.method, request.url));
            let status = *self.status.lock().unwrap();
            let known = self.known.lock().unwrap().clone();
            let known: Vec<_> = known
                .iter()
                .map(|commit| json!({"deployment_uuid": "dep-1", "commit": commit, "status": "queued"}))
                .collect();
            let answer = if request.url.contains("/deploy?") {
                json!({"deployments": [{"resource_uuid": "app-1", "deployment_uuid": "dep-1"}]})
            } else if request.url.contains("/deployments/applications/") {
                json!({"count": known.len(), "deployments": known})
            } else {
                json!({"status": status})
            };
            answer.to_string().into_bytes()
        };
        Box::pin(async move {
            Ok(Reply {
                status: 200,
                location: None,
                body,
            })
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_through_coolify_ends_with_the_new_server_and_one_deployment() {
    const PAGE: &str = "https://releases.example/a.json";
    let (private, public) = release::new_key().unwrap();
    let release = release::example("2.1.0");
    let bytes = serde_json::to_vec(&release).unwrap();
    let signature = release::sign(&bytes, &private).unwrap().into_bytes();
    let outside = Arc::new(Outside {
        pages: vec![(PAGE.into(), bytes), (format!("{PAGE}.sig"), signature)],
        status: Mutex::new("in_progress"),
        known: Mutex::default(),
        calls: Mutex::default(),
    });
    let server = claimed_as(modules(), |settings| {
        settings.version = "2.0.0".into();
        settings.outbound = Outbound::new(outside.clone());
        for (name, value) in [
            ("AULORA_COOLIFY_URL", "https://c.example"),
            ("AULORA_COOLIFY_API_TOKEN", "synthetic"),
            ("AULORA_COOLIFY_APPLICATION_UUID", "app-1"),
            ("AULORA_UPDATE_MANIFEST_URL", PAGE),
            ("AULORA_RELEASE_PUBLIC_KEY", public.as_str()),
        ] {
            settings.env = settings.env.with(name, value);
        }
    });
    let Some(server) = server.await else {
        return;
    };
    let pool = server.state.pool();
    // Every job that is due, and those of ten seconds later with the next call.
    let work = async |state: &State| {
        server.advance(11_000);
        while run_next(state).await.unwrap() {}
    };
    let request = async |action| {
        let version = (action == UpdateAction::Install).then(|| "2.1.0".into());
        let asked = run(&server, "owner", &RequestUpdate { action, version }).await;
        asked.unwrap();
    };
    let shown = async || ask(&server, "owner", &GetUpdates {}).await.unwrap();
    let backed_up = async |state: &str| {
        let now = server.now();
        let done = sqlx::query(
            "UPDATE backup_runs SET state = $1, finished_at = $2 WHERE state = 'requested'",
        )
        .bind(state)
        .bind(now)
        .execute(pool)
        .await
        .unwrap();
        assert_eq!(done.rows_affected(), 1, "an update asks for a backup");
    };
    let deployed = || {
        let calls = outside.calls.lock().unwrap();
        calls
            .iter()
            .filter(|call| call.contains("/deploy?"))
            .count()
    };

    request(UpdateAction::Check).await;
    work(&server.state).await;
    let updates = shown().await;
    assert_eq!(updates.provider, UpdateProvider::Coolify);
    assert_eq!(updates.phase, UpdatePhase::Ready);
    assert_eq!(updates.latest_version.as_deref(), Some("2.1.0"));

    // Without a backup nothing goes to Coolify.
    request(UpdateAction::Install).await;
    work(&server.state).await;
    assert_eq!(shown().await.phase, UpdatePhase::Installing);
    backed_up("failed").await;
    work(&server.state).await;
    let updates = shown().await;
    assert_eq!(updates.phase, UpdatePhase::Idle);
    assert!(updates.error.unwrap().contains("backup"));
    let asked = |call: &String| call.contains("c.example");
    assert!(!outside.calls.lock().unwrap().iter().any(asked));

    // The server stopped after it had asked Coolify, and before it noted the answer.
    request(UpdateAction::Check).await;
    work(&server.state).await;
    // Somebody has asked for a backup, and it hasn't begun. It becomes the way back from the
    // update, or retention could remove it. Whoever asks for one afterwards changes nothing.
    let waiting = async || -> (String, String) {
        sqlx::query_as("SELECT id, trigger FROM backup_runs WHERE state = 'requested'")
            .fetch_one(pool)
            .await
            .unwrap()
    };
    let by_hand = run(&server, "owner", &RequestBackup {}).await.unwrap();
    assert_eq!(waiting().await, (by_hand.to_string(), "manual".into()));
    request(UpdateAction::Install).await;
    assert_eq!(waiting().await, (by_hand.to_string(), "update".into()));
    let again = run(&server, "owner", &RequestBackup {}).await.unwrap();
    assert_eq!(again, by_hand);
    assert_eq!(waiting().await.1, "update");
    backed_up("succeeded").await;
    sqlx::query("UPDATE host_updates SET deployment = '?'")
        .execute(pool)
        .await
        .unwrap();
    *outside.known.lock().unwrap() = Some(release.commit.clone());
    work(&server.state).await;
    assert_eq!(
        (deployed(), shown().await.phase),
        (0, UpdatePhase::Installing)
    );
    *outside.status.lock().unwrap() = "failed";
    work(&server.state).await;
    assert!(shown().await.error.unwrap().contains("deployment failed"));

    // And once as it should be.
    *outside.known.lock().unwrap() = None;
    *outside.status.lock().unwrap() = "in_progress";
    request(UpdateAction::Check).await;
    work(&server.state).await;
    request(UpdateAction::Install).await;
    backed_up("succeeded").await;
    let accepted = async || {
        let accepted = "SELECT accepted_at IS NOT NULL FROM backup_runs ORDER BY requested_at";
        let accepted = sqlx::query_scalar::<_, bool>(accepted).fetch_all(pool);
        accepted.await.unwrap()
    };
    work(&server.state).await;
    work(&server.state).await;
    assert_eq!(
        (deployed(), shown().await.phase),
        (1, UpdatePhase::Installing)
    );
    {
        let calls = outside.calls.lock().unwrap();
        let place = |part: &str| calls.iter().position(|call| call.contains(part)).unwrap();
        assert!(place("PATCH https://c.example/api/v1/applications/app-1") < place("/envs/bulk"));
        assert!(
            place("/envs/bulk") < place("/deploy?"),
            "the version comes first"
        );
    }
    // Coolify is done, but this is still the old server, so it doesn't claim success.
    *outside.status.lock().unwrap() = "finished";
    work(&server.state).await;
    assert_eq!(shown().await.phase, UpdatePhase::Installing);
    assert_eq!(accepted().await, [false, false, false]);
    let new = Settings {
        version: "2.1.0".into(),
        ..server.state.settings().clone()
    };
    let (_, new) = start(pool.clone(), new, modules()).await.unwrap();
    work(&new).await;
    let updates = shown().await;
    assert_eq!((updates.phase, updates.error), (UpdatePhase::Idle, None));
    assert_eq!(deployed(), 1);
    // Only now the backup from before this one takes over as the way back.
    assert_eq!(accepted().await, [false, false, true]);

    // The same after two hours in which Coolify never said that it was done.
    let forget = async || {
        sqlx::query("UPDATE backup_runs SET accepted_at = NULL")
            .execute(pool)
            .await
            .unwrap();
    };
    forget().await;
    *outside.status.lock().unwrap() = "in_progress";
    let mut ctx = Ctx::begin(&new, None).await.unwrap();
    sqlx::query("UPDATE host_updates SET phase = 'installing', started_at = $1")
        .bind(server.now() - 2 * 60 * 60 * 1000)
        .execute(ctx.db())
        .await
        .unwrap();
    let watch = coolify::Step::Watch {
        version: "2.1.0".into(),
    };
    ctx.enqueue(&watch, Some("coolify"), server.now())
        .await
        .unwrap();
    ctx.commit().await.unwrap();
    work(&new).await;
    let updates = shown().await;
    assert_eq!((updates.phase, updates.error), (UpdatePhase::Idle, None));
    assert_eq!(accepted().await, [false, false, true]);

    // And if nobody ever heard of it, the next update still finds out before it makes its own.
    forget().await;
    let mut db = pool.acquire().await.unwrap();
    coolify::proved(&mut db, "2.0.0", 5).await.unwrap();
    assert_eq!(
        accepted().await,
        [false, false, false],
        "it isn't the way back from that"
    );
    coolify::proved(&mut db, "2.1.0", 5).await.unwrap();
    assert_eq!(accepted().await, [false, false, true]);
    drop(db);
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn dead_jobs_can_be_seen_and_tried_again() {
    let Some(server) = claimed().await else {
        return;
    };
    let pool = server.state.pool();
    sqlx::raw_sql(
        "INSERT INTO jobs (id, kind, payload, state, run_at, attempts, error, created_at)
         VALUES ('a', 'x.send', '{\"secret\": 1}', 'dead', 0, 8, 'refused', 0),
            ('b', 'x.send', '{}', 'dead', 0, 8, 'refused', 1)",
    )
    .execute(pool)
    .await
    .unwrap();
    let dead = jobs::dead(pool).await.unwrap().join("\n");
    assert!(dead.contains("x.send  after 8 tries: refused") && !dead.contains("secret"));
    assert_eq!(jobs::discard(pool, "a").await.unwrap(), 1);
    assert_eq!(jobs::retry(pool, "x.send", server.now()).await.unwrap(), 1);
    assert!(jobs::retry(pool, "x.send", server.now()).await.is_err());
    let summary = jobs::summary(pool, server.now()).await.unwrap().join("\n");
    assert!(summary.contains("x.send"));
    server.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restore_finds_every_file_and_key_by_itself() {
    let things = Module::new()
        .sealed("things", "body", "test.thing", "key")
        .sealed("things", "extra", "test.thing", "key");
    let mut all = modules();
    all.push(things);
    let Some(server) = claimed_with(all).await else {
        return;
    };
    let pool = server.state.pool();
    sqlx::raw_sql(
        "CREATE TABLE things (body text, extra jsonb, key text, sha256 bytea, bytes bigint);
         CREATE VIEW stored_objects_things AS SELECT key, sha256, bytes FROM things;
         CREATE VIEW stored_other AS SELECT key FROM things;
         INSERT INTO things VALUES
            ('aulora-sse-v1.7.aa.bb', '{\"a\": \"aulora-sse-v1.8.aa.bb\", \"b\": [\"aulora-sse-v1.9.a.b\"]}',
             'files/1', '\\xab', 3),
            ('no aulora-sse-v1.6.aa.bb here', NULL, 'files/2', NULL, NULL)",
    )
    .execute(pool)
    .await
    .unwrap();
    // Two older keys that nothing needs, one of them removed. Their proofs ask nobody for them.
    sqlx::raw_sql(
        "INSERT INTO encryption_keys (version, provider, kek_id, status, key_check, retired_at,
            unused_since, removed_at) VALUES
            ('4', 'local', 'k', 'retired', 'aulora-sse-v1.4.aa.bb', now(), NULL, NULL),
            ('5', 'local', 'k', 'retired', 'aulora-sse-v1.5.aa.bb', now(), 1, 2)",
    )
    .execute(pool)
    .await
    .unwrap();
    let versions = sealed_versions(pool).await.unwrap();
    for version in ["1", "7", "8", "9"] {
        assert!(versions.contains(version), "{version}: {versions:?}");
    }
    assert!(
        !["4", "5", "6"]
            .iter()
            .any(|version| versions.contains(*version))
    );
    let mut db = pool.acquire().await.unwrap();
    let found = backup::references(&mut db).await.unwrap();
    assert_eq!(found.len(), 2);
    assert!(found["files/1"].matches("ab", 3));
    assert!(!found["files/1"].matches("ac", 3) && !found["files/1"].matches("ab", 4));
    // Nothing was recorded about this one, so any content will do.
    assert!(found["files/2"].matches("ac", 4));
    // Once somebody goes on without a file, no later backup misses it.
    for _ in 0..2 {
        let lost = ["files/1".to_owned()];
        backup::give_up(pool, &lost, server.now()).await.unwrap();
        let found = backup::references(&mut db).await.unwrap();
        assert!(found["files/1"].given_up && !found["files/2"].given_up);
    }
    // And if it comes back, somebody hears when it goes once more.
    let back = ["files/1".to_owned()];
    backup::take_back(pool, &back).await.unwrap();
    let found = backup::references(&mut db).await.unwrap();
    assert!(!found["files/1"].given_up);
    drop(db);
    server.close().await;
}
