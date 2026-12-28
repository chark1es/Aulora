//! The shipped SQL against Postgres. Skipped without a database, as in the
//! server's tests. The crypto workflow and the quick job provide one.
use crate::support::{message, providers, ring};
use aulora_crypto::{
    BackupCodes, FACTOR_GUARD_SQL, Keyring, NewVersion, ProviderKind, REGISTRY_SQL, Registry,
    RotationError, Secret, Status, StoreError, VersionRecord, attest, rotate,
};
use sqlx::{AssertSqlSafe, Executor, PgPool, Row, postgres::PgConnectOptions, query, query_scalar};

struct Database {
    admin: PgPool,
    owner: PgPool,
    /// Connected as a role that owns nothing, like the server.
    server: PgPool,
    name: String,
}

impl Database {
    async fn new(name: &str) -> Option<Self> {
        let url = std::env::var("AULORA_TEST_DATABASE_URL").ok()?;
        let admin = PgPool::connect(&url).await.unwrap();
        let name = format!("crypto_{name}_{}", std::process::id());
        // Only locally generated identifiers are interpolated.
        for statement in [
            format!("CREATE SCHEMA {name}"),
            format!("CREATE ROLE {name} LOGIN PASSWORD 'fixture'"),
            format!("GRANT USAGE ON SCHEMA {name} TO {name}"),
        ] {
            admin.execute(AssertSqlSafe(statement)).await.unwrap();
        }
        let options: PgConnectOptions = url.parse().unwrap();
        let options = options.options([("search_path", name.as_str())]);
        let owner = PgPool::connect_with(options.clone()).await.unwrap();
        let server = PgPool::connect_with(options.username(&name).password("fixture"))
            .await
            .unwrap();
        Some(Self {
            admin,
            owner,
            server,
            name,
        })
    }

    async fn drop(self) {
        self.owner.close().await;
        self.server.close().await;
        for statement in [
            format!("DROP SCHEMA {} CASCADE", self.name),
            format!("DROP ROLE {}", self.name),
        ] {
            self.admin.execute(AssertSqlSafe(statement)).await.unwrap();
        }
    }
}

struct PgRegistry(PgPool);

impl PgRegistry {
    async fn changed(&self, sql: &'static str, values: &[&str]) -> Result<bool, StoreError> {
        let mut statement = query(sql);
        for value in values {
            statement = statement.bind(*value);
        }
        Ok(statement.execute(&self.0).await?.rows_affected() == 1)
    }
}

impl Registry for PgRegistry {
    async fn list(&self) -> Result<Vec<VersionRecord>, StoreError> {
        let rows =
            query("SELECT version, provider, kek_id, status, key_check FROM encryption_keys")
                .fetch_all(&self.0)
                .await?;
        rows.iter()
            .map(|row| {
                let status: &str = row.try_get("status")?;
                Ok(VersionRecord {
                    version: row.try_get("version")?,
                    provider: ProviderKind::parse(row.try_get("provider")?).ok_or("provider")?,
                    kek_id: row.try_get("kek_id")?,
                    status: match status {
                        "pending" => Status::Pending,
                        "active" => Status::Active,
                        _ => Status::Retired,
                    },
                    check: row.try_get("key_check")?,
                })
            })
            .collect()
    }

    async fn prepare(&self, new: &NewVersion) -> Result<bool, StoreError> {
        self.changed(
            "INSERT INTO encryption_keys (version, provider, kek_id, status, key_check)
             VALUES ($1, $2, $3, 'pending', $4)
             ON CONFLICT (version) DO UPDATE SET provider = excluded.provider,
                 kek_id = excluded.kek_id, key_check = excluded.key_check
             WHERE encryption_keys.status = 'pending'",
            &[&new.version, new.provider.as_str(), &new.kek_id, &new.check],
        )
        .await
    }

    async fn activate(
        &self,
        version: &str,
        check: &str,
        expected: Option<&str>,
    ) -> Result<bool, StoreError> {
        let mut transaction = self.0.begin().await?;
        query("LOCK TABLE encryption_keys IN SHARE ROW EXCLUSIVE MODE")
            .execute(&mut *transaction)
            .await?;
        let active: Option<String> =
            query_scalar("SELECT version FROM encryption_keys WHERE status = 'active'")
                .fetch_optional(&mut *transaction)
                .await?;
        if active.as_deref() != expected {
            return Ok(false);
        }
        query(
            "UPDATE encryption_keys SET status = 'retired', retired_at = now()
             WHERE status = 'active' AND version <> $1",
        )
        .bind(version)
        .execute(&mut *transaction)
        .await?;
        let activated = query(
            "UPDATE encryption_keys SET status = 'active', retired_at = NULL
             WHERE version = $1 AND key_check = $2",
        )
        .bind(version)
        .bind(check)
        .execute(&mut *transaction)
        .await?
        .rows_affected()
            == 1;
        if activated {
            transaction.commit().await?;
        }
        Ok(activated)
    }

    async fn attest(&self, version: &str, check: &str) -> Result<bool, StoreError> {
        self.changed(
            "UPDATE encryption_keys SET key_check = $2 WHERE version = $1 AND key_check IS NULL",
            &[version, check],
        )
        .await
    }
}

#[tokio::test]
async fn the_registry_schema_supports_rotation() {
    let Some(database) = Database::new("keys").await else {
        return;
    };
    database.owner.execute(REGISTRY_SQL).await.unwrap();
    // The rights that the README tells the installer to give.
    let grant = format!(
        "GRANT SELECT, INSERT, UPDATE ON encryption_keys, reseal_cursors TO {}",
        database.name
    );
    database.owner.execute(AssertSqlSafe(grant)).await.unwrap();
    let registry = PgRegistry(database.server.clone());
    let old = ring().await.seal_string(&message("c"), "old").unwrap();
    query(
        "INSERT INTO encryption_keys (version, provider, kek_id, status)
         VALUES ('1', 'local', 'aulora-kek', 'active')",
    )
    .execute(&database.owner)
    .await
    .unwrap();

    let to2 = providers(("2", 2), &[("1", 1)]);
    let rings = [
        Keyring::load(&to2, &registry.list().await.unwrap()).await,
        Keyring::load(&to2, &registry.list().await.unwrap()).await,
    ];
    rings[0].open_string(&message("c"), &old).unwrap();
    assert_eq!(attest(&rings[0], &registry).await.unwrap(), 1);
    let results = tokio::join!(
        rotate(&rings[0], &to2, &registry),
        rotate(&rings[1], &to2, &registry)
    );
    for (ring, result) in rings.iter().zip([results.0, results.1]) {
        if let Err(error) = result {
            assert!(matches!(error, RotationError::Conflict), "{error:?}");
            rotate(ring, &to2, &registry).await.unwrap();
        }
        assert_eq!(ring.active_version().as_deref(), Some("2"));
        assert!(ring.open_string(&message("c"), &old).is_ok());
    }
    let row = query(
        "SELECT status, retired_at IS NOT NULL AS dated FROM encryption_keys WHERE version = '1'",
    )
    .fetch_one(&database.owner)
    .await
    .unwrap();
    assert_eq!(row.get::<&str, _>("status"), "retired");
    assert!(row.get::<bool, _>("dated"));

    for refused in [
        "INSERT INTO encryption_keys (version, provider, kek_id, status) VALUES ('3','local','k','active')",
        "INSERT INTO encryption_keys (version, provider, kek_id, status) VALUES ('3','local','k','pending')",
        "INSERT INTO encryption_keys (version, provider, kek_id, status, retired_at) VALUES ('1.2','local','k','retired', now())",
        "UPDATE encryption_keys SET key_check = 'raw key' WHERE version = '1'",
    ] {
        assert!(database.owner.execute(refused).await.is_err(), "{refused}");
    }
    database.drop().await;
}

const DENIED: &str = "42501";

/// Runs statements in one transaction as the server and returns the SQLSTATE
/// of the first that fails.
async fn attempt(pool: &PgPool, statements: &[&str]) -> Result<(), String> {
    let mut transaction = pool.begin().await.unwrap();
    for statement in statements {
        if let Err(error) = (&mut *transaction).execute(AssertSqlSafe(*statement)).await {
            let code = error
                .as_database_error()
                .and_then(|error| error.code().map(|code| code.into_owned()));
            return Err(code.unwrap_or_else(|| error.to_string()));
        }
    }
    transaction.commit().await.unwrap();
    Ok(())
}

async fn grant(pool: &PgPool, account: &str, reason: &str) -> String {
    let id: String = query_scalar(
        "INSERT INTO factor_removals (account, reason, actor, proof, expires_at)
         VALUES ($1, $2, 'actor', 'proof', now() + interval '10 years') RETURNING id::text",
    )
    .bind(account)
    .bind(reason)
    .fetch_one(pool)
    .await
    .unwrap();
    format!("SELECT set_config('aulora.factor_removal', '{id}', true)")
}

#[tokio::test]
async fn factors_are_removed_only_with_a_grant() {
    let Some(database) = Database::new("factors").await else {
        return;
    };
    database.owner.execute(FACTOR_GUARD_SQL).await.unwrap();
    let role = &database.name;
    for statement in [
        format!("GRANT SELECT, INSERT, UPDATE, DELETE ON factors TO {role}"),
        format!("GRANT SELECT, INSERT ON factor_removals TO {role}"),
    ] {
        database
            .owner
            .execute(AssertSqlSafe(statement))
            .await
            .unwrap();
    }
    let ring = ring().await;
    let secret = ring
        .seal_totp_secret("a", &Secret::from("synthetic"))
        .unwrap();
    let codes = ring
        .seal_backup_codes("a", &BackupCodes::new(vec!["one".into()]))
        .unwrap();
    for (account, state) in [
        ("a", "verified"),
        ("b", "verified"),
        ("pending", "pending"),
        ("lost", "recovery_required"),
    ] {
        query("INSERT INTO factors (account, state, totp_secret, backup_codes) VALUES ($1, $2, $3, $4)")
            .bind(account)
            .bind(state)
            .bind(&secret)
            .bind(&codes)
            .execute(&database.server)
            .await
            .unwrap();
    }

    weakening_is_denied(&database, &ring).await;
    ordinary_changes_pass(&database, &ring).await;
    grants_work_once(&database).await;
    database.drop().await;
}

async fn weakening_is_denied(database: &Database, ring: &Keyring) {
    let denied = Err(DENIED.to_owned());
    let replacement = ring.seal_totp_secret("a", &Secret::from("other")).unwrap();
    let swap = format!("UPDATE factors SET totp_secret = '{replacement}' WHERE account = 'a'");
    let upsert = format!(
        "INSERT INTO factors (account, state, totp_secret, backup_codes)
         VALUES ('a', 'pending', '{replacement}', '{replacement}')
         ON CONFLICT (account) DO UPDATE SET state = excluded.state"
    );
    for statement in [
        "DELETE FROM factors WHERE account = 'a'",
        "DELETE FROM factors",
        "DELETE FROM factors WHERE account = 'lost'",
        "UPDATE factors SET state = 'pending' WHERE account = 'a'",
        "UPDATE factors SET account = 'c' WHERE account = 'a'",
        "UPDATE factors SET state = 'verified' WHERE account = 'lost'",
        "UPDATE factors SET state = 'recovery_required', totp_secret = NULL WHERE account = 'a'",
        "UPDATE factors SET state = 'recovery_required', backup_codes = NULL WHERE account = 'a'",
        swap.as_str(),
        upsert.as_str(),
    ] {
        // The owner is held to the same rules. Only removing the trigger, which
        // the server's role can't do, gets past them.
        for pool in [&database.server, &database.owner] {
            assert_eq!(attempt(pool, &[statement]).await, denied, "{statement}");
        }
    }
    let replica = [
        "SET LOCAL session_replication_role = replica",
        "DELETE FROM factors",
    ];
    assert_eq!(attempt(&database.owner, &replica).await, denied);
    assert_eq!(
        attempt(&database.owner, &["TRUNCATE factors"]).await,
        denied
    );
    for statement in [
        "TRUNCATE factors",
        "ALTER TABLE factors DISABLE TRIGGER guard_factor",
        "DROP TRIGGER guard_factor ON factors",
        "UPDATE factor_removals SET used_at = NULL",
        "DELETE FROM factor_removals",
    ] {
        assert_eq!(
            attempt(&database.server, &[statement]).await,
            denied,
            "{statement}"
        );
    }
}

async fn ordinary_changes_pass(database: &Database, ring: &Keyring) {
    let fewer = ring
        .seal_backup_codes("a", &BackupCodes::new(vec![]))
        .unwrap();
    // A re-seal names another key version.
    let resealed = ring
        .seal_totp_secret("a", &Secret::from("synthetic"))
        .unwrap()
        .replacen(".1.", ".2.", 1);
    for statement in [
        "UPDATE factors SET failures = failures + 1, locked_until = now() WHERE account = 'a'".into(),
        format!("UPDATE factors SET backup_codes = '{fewer}' WHERE account = 'a'"),
        format!("UPDATE factors SET totp_secret = '{resealed}' WHERE account = 'a'"),
        "UPDATE factors SET state = 'recovery_required' WHERE account = 'b'".into(),
        "UPDATE factors SET state = 'verified' WHERE account = 'pending'".into(),
        "INSERT INTO factors SELECT 'draft', 'pending', totp_secret, backup_codes FROM factors WHERE account = 'a'".into(),
        "DELETE FROM factors WHERE account = 'draft'".into(),
    ] {
        assert_eq!(attempt(&database.server, &[statement.as_str()]).await, Ok(()), "{statement}");
    }
}

async fn grants_work_once(database: &Database) {
    let server = &database.server;
    let denied = Err(DENIED.to_owned());
    let remove = "DELETE FROM factors WHERE account = 'a'";

    // A grant counts only in the transaction that names it, and for its account.
    let allow = grant(server, "a", "authorized_removal").await;
    assert_eq!(attempt(server, &[remove]).await, denied);
    let other = grant(server, "b", "authorized_removal").await;
    assert_eq!(attempt(server, &[&other, remove]).await, denied);
    assert_eq!(attempt(server, &[&allow, remove]).await, Ok(()));

    // Its removal used it up, also for a factor that is enrolled later.
    let again = "INSERT INTO factors SELECT 'a', 'verified', totp_secret, backup_codes FROM factors WHERE account = 'pending'";
    assert_eq!(attempt(server, &[again]).await, Ok(()));
    assert_eq!(attempt(server, &[&allow, remove]).await, denied);

    // The inserting role can't extend a grant, but time can still pass.
    let expired = grant(server, "a", "authorized_removal").await;
    let kept: bool = query_scalar(
        "SELECT bool_and(expires_at <= clock_timestamp() + interval '10 minutes') FROM factor_removals",
    )
    .fetch_one(server)
    .await
    .unwrap();
    assert!(kept);
    query("UPDATE factor_removals SET expires_at = clock_timestamp() WHERE used_at IS NULL")
        .execute(&database.owner)
        .await
        .unwrap();
    assert_eq!(attempt(server, &[&expired, remove]).await, denied);

    // Leaving recovery needs a recovery, not an ordinary removal.
    let recover = "UPDATE factors SET state = 'verified' WHERE account = 'lost'";
    let wrong = grant(server, "lost", "authorized_removal").await;
    assert_eq!(attempt(server, &[&wrong, recover]).await, denied);
    let right = grant(server, "lost", "verified_recovery").await;
    assert_eq!(attempt(server, &[&right, recover]).await, Ok(()));

    // Two transactions that share a grant can't both use it.
    let shared = grant(server, "a", "authorized_removal").await;
    let statements = [shared.as_str(), remove];
    let results = tokio::join!(attempt(server, &statements), attempt(server, &statements));
    assert_eq!((results.0, results.1), (Ok(()), Ok(())));
    let used: i64 = query_scalar(
        "SELECT count(*) FROM factor_removals WHERE account = 'a' AND used_at IS NOT NULL",
    )
    .fetch_one(server)
    .await
    .unwrap();
    assert_eq!(used, 2);
}
