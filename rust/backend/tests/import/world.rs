//! An empty database, an export beside it, and the server that comes of both.
use crate::{bucket::Bucket, export::FROZEN, support::KEY};
use aulora_backend::{
    Caller, Clock, Env, Module, Settings, State,
    import::{self, Options, Release, Report},
    modules, new_id, start, token_hash,
};
use serde_json::Value;
use sqlx::{AssertSqlSafe, PgPool, postgres::PgPoolOptions};
use std::{
    collections::BTreeMap,
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
    },
};

/// Every feature of the server, and none without its importer.
pub fn everything() -> Vec<Module> {
    let all = modules();
    assert!(import::missing(&all).unwrap().is_empty());
    all
}

pub fn release() -> Release {
    Release {
        version: crate::export::VERSION.into(),
        revision: crate::export::REVISION.into(),
    }
}

/// Whoever reads the table has to find every row of 1.x in one of its columns. One that is
/// in none looks lost. Only a changed database may lack one, and the report says so then.
fn adds_up(report: &Report) {
    if report.of_kind("difference").any(|note| note.id == "all") {
        return;
    }
    let text = report.to_string();
    let lines = text.lines().skip_while(|line| !line.starts_with("Table "));
    let lines: Vec<_> = lines.take_while(|line| !line.is_empty()).skip(1).collect();
    let tables = report.tables.iter().filter(|table| table.rows > 0);
    assert_eq!(lines.len(), tables.count(), "{text}");
    for line in lines {
        let numbers = line.split_whitespace().rev().take(5);
        let numbers: Vec<u64> = numbers.map(|number| number.parse().unwrap()).collect();
        let (rows, columns) = numbers.split_last().unwrap();
        assert_eq!(columns.iter().sum::<u64>(), *rows, "{line}");
    }
}

/// The options of a real move.
pub fn real(digest: &str) -> Options {
    Options {
        release: Some(release()),
        ..Options::new(digest)
    }
}

pub fn rehearsal(digest: &str) -> Options {
    Options {
        rehearsal: true,
        ..Options::new(digest)
    }
}

pub struct World {
    pub pool: PgPool,
    pub settings: Settings,
    pub directory: PathBuf,
    /// The new server's storage, and its only network.
    pub bucket: Arc<Bucket>,
    clock: Arc<AtomicI64>,
    admin: PgPool,
    database: String,
}

impl World {
    /// `None` without a test database. CI's quick job always has one.
    pub async fn new() -> Option<Self> {
        let Ok(url) = std::env::var("AULORA_TEST_DATABASE_URL") else {
            eprintln!("skipped: AULORA_TEST_DATABASE_URL isn't set");
            return None;
        };
        crate::support::watch();
        let admin = PgPool::connect(&url).await.unwrap();
        let database = format!("test_import_{:032x}", rand::random::<u128>());
        // Only the generated hexadecimal name goes into the statement.
        sqlx::query(AssertSqlSafe(format!("CREATE DATABASE {database}")))
            .execute(&admin)
            .await
            .unwrap();
        let options = url
            .parse::<sqlx::postgres::PgConnectOptions>()
            .unwrap()
            .database(&database);
        let pool = PgPoolOptions::new()
            .max_connections(8)
            .connect_with(options)
            .await
            .unwrap();
        let clock = Arc::new(AtomicI64::new(FROZEN + 60_000));
        let recorded = crate::content::fixtures();
        let mut settings = Settings {
            clock: Clock::Manual(clock.clone()),
            env: Env::new([
                ("AULORA_ENCRYPTION_KEY", KEY),
                ("AULORA_ENCRYPTION_KEY_VERSION", "2"),
                (
                    "BETTER_AUTH_SECRET",
                    recorded["factor"]["authSecret"].as_str().unwrap(),
                ),
                ("GITHUB_CLIENT_ID", "synthetic"),
                ("GITHUB_CLIENT_SECRET", "synthetic"),
                ("AUDIT_LOG_RETENTION_DAYS", "90"),
                // Two browsers of the export were woken with it.
                ("VAPID_PUBLIC_KEY", "synthetic"),
            ]),
            ..Settings::new(crate::support::ORIGIN)
        };
        let bucket = Arc::new(Bucket::default());
        bucket.install(&mut settings);
        Some(Self {
            bucket,
            pool,
            settings,
            directory: std::env::temp_dir().join(&database),
            clock,
            admin,
            database,
        })
    }

    pub fn set(&mut self, name: &str, value: &str) {
        self.settings.env = self.settings.env.with(name, value);
    }
    pub fn at(&self, now: i64) {
        self.clock.store(now, Ordering::SeqCst);
    }

    pub async fn import(&self, options: &Options) -> anyhow::Result<Report> {
        let features = if options.rehearsal {
            modules()
        } else {
            everything()
        };
        import::run(
            &self.pool,
            &self.settings,
            features,
            &self.directory,
            options,
        )
        .await
        .inspect(adds_up)
    }

    /// With the features that the import had.
    pub async fn verify(&self, accepted: u64) -> anyhow::Result<Report> {
        let rehearsal = !self.untouched().await && self.count("imports WHERE rehearsal").await == 1;
        let features = if rehearsal { modules() } else { everything() };
        import::verify(
            &self.pool,
            &self.settings,
            features,
            &self.directory,
            accepted,
        )
        .await
        .inspect(adds_up)
    }

    pub async fn sql(&self, sql: &str) {
        sqlx::raw_sql(AssertSqlSafe(sql))
            .execute(&self.pool)
            .await
            .unwrap();
    }
    pub async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(AssertSqlSafe(format!("SELECT count(*) FROM {sql}")))
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    /// Whether the export has left any trace in the database.
    pub async fn untouched(&self) -> bool {
        sqlx::query_scalar("SELECT to_regclass('imports') IS NULL")
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    /// Every table, without what is random or sealed anew each time.
    pub async fn dump(&self) -> BTreeMap<String, Value> {
        let tables: Vec<String> = sqlx::query_scalar(
            "SELECT relname::text FROM pg_class WHERE relkind = 'r'
             AND relnamespace = current_schema()::text::regnamespace AND relname <> '_sqlx_migrations'",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap();
        let mut dump = BTreeMap::new();
        for table in tables {
            let random = match table.as_str() {
                "factors" => "- 'totp_secret' - 'backup_codes'",
                "encryption_keys" => "- 'key_check'",
                "channels" => "- 'name'",
                "attachments" => "- 'mime' - 'detected'",
                "attachment_objects" => "- 'key' - 'sha256'",
                "attachment_parts" => "- 'key'",
                "attachment_import_name" => "- 'salt'",
                "invites" => "- 'code_mac'",
                "invite_secret" => "- 'sealed'",
                // A sequence goes on after a batch that was thrown away.
                "bot_logs" => "- 'n'",
                "notes" => "- 'preview'",
                // Counts on after a batch that was undone.
                "card_files" => "- 'place'",
                "license" => "- 'key_sealed'",
                "devices" => "- 'address'",
                _ => "",
            };
            let rows: Value = sqlx::query_scalar(AssertSqlSafe(format!(
                "SELECT coalesce(jsonb_agg(item ORDER BY item::text), '[]')
                 FROM (SELECT to_jsonb(t) {random} AS item FROM {table} t) items"
            )))
            .fetch_one(&self.pool)
            .await
            .unwrap();
            dump.insert(table, rows);
        }
        dump
    }

    /// Starts the server as its operator would.
    pub async fn serve(&self) -> anyhow::Result<Server> {
        let (router, state) = start(self.pool.clone(), self.settings.clone(), everything()).await?;
        // What came along sealed has to be named too, or a new key would never reach it.
        let unnamed = aulora_backend::unnamed_seals(&state).await;
        assert_eq!(unnamed.unwrap(), Vec::<String>::new(), "name these places");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?.to_string();
        let service = router.into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
        Ok(Server { state, address })
    }

    pub async fn close(self) {
        // Missing if the test never wrote an export.
        drop(std::fs::remove_dir_all(&self.directory));
        assert!(
            crate::support::close(&self.pool).await,
            "something in this test still has a connection of the pool"
        );
        sqlx::query(AssertSqlSafe(format!(
            "DROP DATABASE {} WITH (FORCE)",
            self.database
        )))
        .execute(&self.admin)
        .await
        .unwrap();
    }
}

pub struct Server {
    pub state: State,
    pub address: String,
}

impl Server {
    pub async fn post(&self, path: &str, body: &Value) -> Value {
        let response = reqwest::Client::new()
            .post(format!("http://{}{path}", self.address))
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .unwrap();
        serde_json::from_str(&response.text().await.unwrap()).unwrap()
    }

    /// A session for someone, without signing in.
    pub async fn caller(&self, user: &str) -> Caller {
        let now = self.state.now();
        let session = new_id(now);
        let token = format!("token-{session}");
        sqlx::query(
            "INSERT INTO sessions (id, user_id, token_hash, created_at, expires_at)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(session.as_str())
        .bind(user)
        .bind(token_hash(&token))
        .bind(now)
        .bind(now + 86_400_000)
        .execute(self.state.pool())
        .await
        .unwrap();
        let mut db = self.state.pool().acquire().await.unwrap();
        Caller::authenticate(&mut db, &token, now).await.unwrap()
    }
}
