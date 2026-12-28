//! Against a real Postgres. Backups and restores need its tools, so
//! `deploy/test` runs them in the real containers.
use super::{backup, database, host, jobs, restore::sealed_versions};
use crate::support::{Fixture, KEY, call, server_with};
use crate::{
    Clock, Ctx, Env, Request, Result, Settings, State, access, execute, installation, modules,
    start, view::query,
};
use aulora_api::{
    Code, Command, Id, Query,
    operations::{
        BackupState, Backups, GetUpdates, RequestBackup, RequestUpdate, UpdateAction, UpdatePhase,
        UpdateProvider,
    },
};
use sqlx::PgPool;

async fn claimed() -> Option<Fixture> {
    let server = server_with(modules(), |_| {}).await?;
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
        self.server.close().await;
        let suffix = &self.suffix;
        for sql in [
            format!("DROP DATABASE db_{suffix} WITH (FORCE)"),
            format!("DROP ROLE owner_{suffix}, server_{suffix}, backup_{suffix}"),
        ] {
            sqlx::raw_sql(&sql).execute(&self.admin).await.unwrap();
        }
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

async fn refused(pool: &PgPool, sql: &str) {
    let error = sqlx::raw_sql(sql).execute(pool).await.expect_err(sql);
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
    for sql in ["SELECT * FROM factors", "SELECT * FROM _sqlx_migrations"] {
        sqlx::raw_sql(sql).execute(&backup).await.expect(sql);
    }
    for sql in [
        "UPDATE installation SET held_since = NULL",
        "DELETE FROM backup_runs",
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
    let change = async |sql: &str| {
        sqlx::raw_sql(sql).execute(&owner).await.unwrap();
        refusal().await
    };
    let newer = "INSERT INTO _sqlx_migrations VALUES (99999, 'later', now(), true, '\\x00', 0)";
    assert!(change(newer).await.unwrap().contains("newer server"));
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
    let request = |action| RequestUpdate { action };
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
    let polled = host::poll(&pool, server.now()).await.unwrap();
    assert_eq!(polled.as_deref(), Some("check"));
    assert_eq!(host::poll(&pool, server.now()).await.unwrap(), None);
    let report = r#"{"phase":"ready","step":null,"latestVersion":"2.1.0","notes":"New",
        "error":null,"automatic":true,"checkedAt":5}"#;
    host::report(&pool, report, server.now()).await.unwrap();
    let updates = ask(&server, "owner", &GetUpdates {}).await.unwrap();
    assert_eq!(updates.provider, UpdateProvider::Host);
    assert_eq!(updates.phase, UpdatePhase::Ready);
    assert_eq!(updates.latest_version.as_deref(), Some("2.1.0"));
    assert!(updates.connected && updates.automatic);
    assert_eq!(code("owner", UpdateAction::Install).await, None);
    server.advance(31_000);
    let updates = ask(&server, "owner", &GetUpdates {}).await.unwrap();
    assert!(!updates.connected);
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
    let Some(server) = claimed().await else {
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
    let versions = sealed_versions(pool).await.unwrap();
    for version in ["7", "8", "9"] {
        assert!(versions.contains(version), "{version}: {versions:?}");
    }
    assert!(!versions.contains("6"));
    let mut db = pool.acquire().await.unwrap();
    let found = backup::references(&mut db).await.unwrap();
    assert_eq!(found.len(), 2);
    assert!(found["files/1"].matches("ab", 3));
    assert!(!found["files/1"].matches("ac", 3) && !found["files/1"].matches("ab", 4));
    // Nothing was recorded about this one, so any content will do.
    assert!(found["files/2"].matches("ac", 4));
    drop(db);
    server.close().await;
}
