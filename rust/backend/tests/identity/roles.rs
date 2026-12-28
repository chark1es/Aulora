//! The guard on second factors, as the server's own database role meets it.
use crate::support::{KEY, NOW, ORIGIN};
use aulora_backend::{Clock, Env, Settings, modules, start};
use sqlx::{AssertSqlSafe, Executor, PgPool, postgres::PgConnectOptions};
use std::sync::{Arc, atomic::AtomicI64};

struct Database {
    admin: PgPool,
    owner: PgPool,
    /// Connects as a role that owns nothing.
    serving: PgPool,
    name: String,
}

impl Database {
    async fn new() -> Option<Self> {
        let url = std::env::var("AULORA_TEST_DATABASE_URL").ok()?;
        crate::support::watch();
        let admin = PgPool::connect(&url).await.unwrap();
        let name = format!("roles_{:032x}", rand::random::<u128>());
        // Only the generated hexadecimal name goes into the statements.
        for sql in [
            format!("CREATE DATABASE {name}"),
            format!("CREATE ROLE {name} LOGIN PASSWORD 'fixture'"),
        ] {
            admin.execute(AssertSqlSafe(sql)).await.unwrap();
        }
        let options: PgConnectOptions = url.parse().unwrap();
        let options = options.database(&name);
        let owner = PgPool::connect_with(options.clone()).await.unwrap();
        let serving = options.username(&name).password("fixture");
        let serving = PgPool::connect_with(serving).await.unwrap();
        Some(Self {
            admin,
            owner,
            serving,
            name,
        })
    }

    fn settings(&self, separate: bool) -> Settings {
        Settings {
            clock: Clock::Manual(Arc::new(AtomicI64::new(NOW))),
            env: Env::default().with("AULORA_ENCRYPTION_KEY", KEY),
            migrations: separate.then(|| self.owner.clone()),
            separate_roles: true,
            ..Settings::new(ORIGIN)
        }
    }

    async fn drop(self) {
        for pool in [&self.owner, &self.serving] {
            assert!(crate::support::close(pool).await);
        }
        for sql in [
            format!("DROP DATABASE {} WITH (FORCE)", self.name),
            format!("DROP ROLE {}", self.name),
        ] {
            self.admin.execute(AssertSqlSafe(sql)).await.unwrap();
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_serving_role_can_not_get_around_the_guard() {
    let Some(database) = Database::new().await else {
        return;
    };
    let serving = &database.serving;
    let settings = database.settings(true);
    drop(start(serving.clone(), settings, modules()).await.unwrap());
    // Everyday work is allowed, and a second start changes nothing.
    let settings = database.settings(true);
    drop(start(serving.clone(), settings, modules()).await.unwrap());
    for sql in [
        "INSERT INTO users (id, created_at) VALUES ('mira', 1)",
        "INSERT INTO factors (account, state, totp_secret, backup_codes, created_at)
         VALUES ('mira', 'pending', 'aulora-sse-v1.1.a.b', 'aulora-sse-v1.1.c.d', 1)",
        "UPDATE factors SET state = 'verified'",
        "INSERT INTO factor_verifications VALUES ('proof', 'mira', 'code', 1)",
        "INSERT INTO factor_removals (account, reason, actor, proof)
         VALUES ('mira', 'authorized_removal', 'mira', 'proof')",
    ] {
        serving.execute(sql).await.unwrap();
    }
    for sql in [
        "DELETE FROM factors",
        "UPDATE factors SET state = 'pending'",
        "TRUNCATE factors",
        "ALTER TABLE factors DISABLE TRIGGER guard_factor",
        "ALTER TABLE factors DISABLE TRIGGER ALL",
        "DROP TRIGGER guard_factor ON factors",
        "DROP TABLE factors CASCADE",
        "CREATE OR REPLACE FUNCTION guard_factor() RETURNS trigger LANGUAGE plpgsql AS
            $$ BEGIN RETURN OLD; END $$",
        "SET session_replication_role = 'replica'",
        "UPDATE factor_removals SET used_at = NULL",
        "UPDATE factor_removals SET expires_at = 'infinity'",
        "DELETE FROM factor_removals",
        "UPDATE factor_verifications SET kind = 'owner'",
        "DELETE FROM factor_verifications",
        "DELETE FROM _sqlx_migrations",
    ] {
        let error = serving.execute(sql).await.unwrap_err();
        let code = error.as_database_error().and_then(|e| e.code());
        assert_eq!(code.as_deref(), Some("42501"), "{sql}: {error}");
    }
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM factors WHERE state = 'verified'")
        .fetch_one(serving)
        .await
        .unwrap();
    assert_eq!(left, 1);
    database.drop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_does_not_start_as_the_owner_of_its_tables() {
    let Some(database) = Database::new().await else {
        return;
    };
    // One role for both.
    let settings = database.settings(false);
    let error = start(database.owner.clone(), settings, modules()).await;
    let error = error.err().unwrap().to_string();
    assert!(error.contains("AULORA_MIGRATION_DATABASE_URL"), "{error}");
    // Two addresses that lead to the same role don't help.
    let settings = database.settings(true);
    assert!(
        start(database.owner.clone(), settings, modules())
            .await
            .is_err()
    );
    // Nor does a role that may act as the owner.
    let owner: String = sqlx::query_scalar("SELECT current_user::text")
        .fetch_one(&database.owner)
        .await
        .unwrap();
    let member = format!("GRANT \"{owner}\" TO {}", database.name);
    database.admin.execute(AssertSqlSafe(member)).await.unwrap();
    let settings = database.settings(true);
    assert!(
        start(database.serving.clone(), settings, modules())
            .await
            .is_err()
    );
    database.drop().await;
}
