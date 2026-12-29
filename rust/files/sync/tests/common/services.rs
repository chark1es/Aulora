//! A database and a bucket of one's own.

use super::{Clock, Fake, Seeded, Shape};
use aulora_drive_sync::{Delivery, Engine, Inbox, Notice, Setup, Unreached};
use aulora_files::{Actor, Files, KeyProvider, Policy, S3};
use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle};
use sha2::{Digest, Sha256};
use sqlx::{AssertSqlSafe, PgPool, postgres::PgConnectOptions, postgres::PgPoolOptions};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, atomic::AtomicU64, atomic::Ordering::SeqCst},
    time::Duration,
};
use tokio::sync::OnceCell;
use zeroize::Zeroizing;

pub fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} must be set: see rust/files/README.md"))
}

/// Everybody's inboxes, and whose cannot be reached.
#[derive(Default)]
pub struct Inboxes {
    entries: Mutex<BTreeMap<(String, String), Notice>>,
    pub broken: Mutex<BTreeSet<String>>,
}

impl Inboxes {
    /// What a member finds, by kind: the lines of each entry.
    pub fn of(&self, member: &str, kind: &str) -> Vec<Vec<String>> {
        let entries = self.entries.lock().unwrap();
        let own = entries
            .iter()
            .filter(|((to, _), n)| to == member && n.kind == kind);
        own.map(|(_, notice)| notice.lines.clone()).collect()
    }

    pub fn break_for(&self, member: &str) {
        self.broken.lock().unwrap().insert(member.into());
    }
}

impl Inbox for Inboxes {
    fn put<'a>(&'a self, member: &'a str, notice: &'a Notice) -> Delivery<'a> {
        Box::pin(async move {
            if self.broken.lock().unwrap().contains(member) {
                return Err(Unreached);
            }
            let key = (member.to_owned(), notice.id.clone());
            self.entries.lock().unwrap().insert(key, notice.clone());
            Ok(())
        })
    }
}

/// Generated per run.
pub struct Keys(pub [u8; 32]);

impl KeyProvider for Keys {
    fn current(&self) -> u32 {
        1
    }

    fn key(&self, version: u32) -> Option<Zeroizing<[u8; 32]>> {
        (version == 1).then(|| Zeroizing::new(self.0))
    }

    fn digest_key(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new([7; 32])
    }
}

#[derive(Clone)]
pub struct Base {
    pub pool: PgPool,
    pub files: Files<S3>,
    pub database: String,
    pub bucket: String,
    pub keys: Arc<Keys>,
    /// Kept outside the engines, as the server keeps them.
    pub inboxes: Arc<Inboxes>,
}

pub fn options(database: &str) -> PgConnectOptions {
    var("AULORA_FILES_DATABASE_URL")
        .parse::<PgConnectOptions>()
        .unwrap()
        .database(database)
        // Parallel plans over a long simulation's tables outgrow a
        // container's default 64 MB of shared memory.
        .options([("max_parallel_workers_per_gather", "0")])
}

async fn pool(database: &str, name: &str) -> PgPool {
    PgPoolOptions::new()
        // One is the listener's. A new one costs more than most of its queries.
        .max_connections(4)
        // A ping before each query would double what the simulations cost.
        .test_before_acquire(false)
        .connect_with(options(database).application_name(name))
        .await
        .unwrap()
}

fn s3(bucket: &str) -> S3 {
    S3::new(
        &var("AULORA_FILES_S3_ENDPOINT"),
        bucket,
        "us-east-1",
        &var("AULORA_FILES_S3_KEY_ID"),
        &var("AULORA_FILES_S3_SECRET"),
    )
    .unwrap()
}

async fn new_bucket() -> String {
    let name = format!("s{:032x}", rand::random::<u128>());
    let endpoint = var("AULORA_FILES_S3_ENDPOINT").parse().unwrap();
    let bucket = Bucket::new(endpoint, UrlStyle::Path, name.clone(), "us-east-1").unwrap();
    let id = var("AULORA_FILES_S3_KEY_ID");
    let credentials = Credentials::new(id, var("AULORA_FILES_S3_SECRET"));
    let url = bucket
        .create_bucket(&credentials)
        .sign(Duration::from_secs(60));
    let made = reqwest::Client::new().put(url).send().await.unwrap();
    assert!(made.status().is_success(), "bucket: {}", made.status());
    name
}

/// The log keeps its own clock: only the engine's runs ahead.
struct Steady;

impl aulora_files::Clock for Steady {
    fn now_ms(&self) -> i64 {
        super::START
    }
}

struct Aged;

impl aulora_files::Clock for Aged {
    fn now_ms(&self) -> i64 {
        super::START + 40 * super::DAY
    }
}

async fn create_database(how: &str) -> String {
    let admin = PgPool::connect(&var("AULORA_FILES_DATABASE_URL"))
        .await
        .unwrap();
    let database = format!("s{:032x}", rand::random::<u128>());
    // Only locally generated hexadecimal names are interpolated.
    sqlx::query(AssertSqlSafe(format!("CREATE DATABASE {database} {how}")))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
    database
}

async fn template() -> String {
    let database = create_database("").await;
    let made = pool(&database, "setup").await;
    aulora_drive_sync::migrate(&made).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO workspaces VALUES ('w');
         INSERT INTO members(name,workspace) VALUES ('mira','w'), ('theo','w'), ('vera','w');",
    )
    .execute(&made)
    .await
    .unwrap();
    // Nothing may be connected to a database while it is copied.
    made.close().await;
    database
}

impl Base {
    pub async fn new() -> Self {
        // One database is migrated for each test binary, and then copied.
        static TEMPLATE: OnceCell<String> = OnceCell::const_new();
        let template = TEMPLATE.get_or_init(template).await;
        let database = create_database(&format!("TEMPLATE {template}")).await;
        let keys = Arc::new(Keys(rand::random()));
        Self::open(database, new_bucket().await, keys).await
    }

    /// Open a database and bucket that exist, as a restarted process does.
    pub async fn open(database: String, bucket: String, keys: Arc<Keys>) -> Self {
        Self::open_as(database, bucket, keys, "main", None).await
    }

    /// The same database and bucket through connections of their own, which
    /// Postgres reports under `name`.
    pub async fn named(&self, name: &str) -> Self {
        let (database, bucket) = (self.database.clone(), self.bucket.clone());
        let opened = Self::open_as(database, bucket, self.keys.clone(), name, None).await;
        Self {
            inboxes: self.inboxes.clone(),
            ..opened
        }
    }

    /// The files forty days later, on a server that keeps no replaced version longer than thirty.
    pub async fn aged(&self) -> Files<S3> {
        let day = Duration::from_secs(24 * 60 * 60);
        let policy = Policy::new(Some(30 * day), 7 * day).unwrap();
        let pool = pool(&self.database, "aged").await;
        let (store, keys) = (Arc::new(s3(&self.bucket)), self.keys.clone());
        let files = Files::open(pool, store, keys, Arc::new(Aged), policy).await;
        files.unwrap()
    }

    /// The same, where no version may have more than so many bytes.
    pub async fn at_most(&self, bytes: usize) -> Self {
        let (database, bucket) = (self.database.clone(), self.bucket.clone());
        Self::open_as(database, bucket, self.keys.clone(), "small", Some(bytes)).await
    }

    async fn open_as(
        database: String,
        bucket: String,
        keys: Arc<Keys>,
        name: &str,
        most: Option<usize>,
    ) -> Self {
        let pool = pool(&database, name).await;
        let policy = Policy::new(None, Duration::from_secs(7 * 24 * 60 * 60)).unwrap();
        let policy = match most {
            Some(bytes) => policy.max_bytes(bytes),
            None => policy,
        };
        let store = Arc::new(s3(&bucket));
        let files = Files::open(pool.clone(), store, keys.clone(), Arc::new(Steady), policy)
            .await
            .unwrap();
        Self {
            pool,
            files,
            database,
            bucket,
            keys,
            inboxes: Arc::default(),
        }
    }

    /// Whether an engine can be made with this chunk size at all.
    pub fn accepts(&self, fake: &Arc<Fake>, clock: &Arc<Clock>, chunk: u64) -> bool {
        let ids = Seeded {
            seed: 0,
            next: AtomicU64::new(0),
        };
        Engine::new(Setup {
            pool: self.pool.clone(),
            files: self.files.clone(),
            drive: fake.clone(),
            time: clock.clone(),
            ids: Arc::new(ids),
            keys: self.keys.clone(),
            inbox: self.inboxes.clone(),
            chunk,
        })
        .is_ok()
    }

    /// Another engine of the world, after those it has had.
    pub async fn engine(&self, world: &super::World, shape: Shape) -> Engine<Fake, S3> {
        let start = world.starts.fetch_add(1, SeqCst);
        self.engine_at(&world.fake, &world.clock, shape, start)
            .await
    }

    pub fn engine_now(&self, world: &super::World) -> Engine<Fake, S3> {
        let start = world.starts.fetch_add(1, SeqCst);
        self.made(&world.fake, &world.clock, world.shape, start)
    }

    /// The `start`-th engine of a world. Each takes its IDs from a range of
    /// its own, the same in every replay of a seed.
    pub async fn engine_at(
        &self,
        fake: &Arc<Fake>,
        clock: &Arc<Clock>,
        shape: Shape,
        start: u64,
    ) -> Engine<Fake, S3> {
        self.made(fake, clock, shape, start)
    }

    fn made(
        &self,
        fake: &Arc<Fake>,
        clock: &Arc<Clock>,
        shape: Shape,
        start: u64,
    ) -> Engine<Fake, S3> {
        let ids = Seeded {
            seed: shape.seed,
            next: AtomicU64::new(start << 20),
        };
        let engine = Engine::new(Setup {
            pool: self.pool.clone(),
            files: self.files.clone(),
            drive: fake.clone(),
            time: clock.clone(),
            ids: Arc::new(ids),
            keys: self.keys.clone(),
            inbox: self.inboxes.clone(),
            chunk: shape.chunk,
        })
        .unwrap();
        match shape.bug {
            Some(bug) => engine.with_planted(bug),
            None => engine,
        }
    }

    /// End every connection made under this name, as the death of its process
    /// does. A query cut off half way would otherwise leave a transaction open
    /// on a connection that the next one is given.
    pub async fn die(self, by: &Self, name: &str) {
        let end = "SELECT count(pg_terminate_backend(pid, 20000)) FROM pg_stat_activity
             WHERE datname=current_database() AND application_name=$1";
        // Closed first, so that nothing connects again.
        let closing = tokio::spawn(async move { self.pool.close().await });
        for _ in 0..2 {
            sqlx::query(end).bind(name).execute(&by.pool).await.unwrap();
        }
        closing.await.unwrap();
    }

    /// Drop the database. Close every other pool on it first.
    pub async fn discard(self) {
        self.pool.close().await;
        let admin = PgPool::connect(&var("AULORA_FILES_DATABASE_URL"))
            .await
            .unwrap();
        // Only locally generated hexadecimal names are interpolated.
        sqlx::query(AssertSqlSafe(format!(
            "DROP DATABASE {} WITH (FORCE)",
            self.database
        )))
        .execute(&admin)
        .await
        .unwrap();
        admin.close().await;
    }

    pub async fn actor(&self, member: &str) -> Actor {
        // A session's epoch is its expiry second: never let two share one.
        static SESSIONS: AtomicU64 = AtomicU64::new(0);
        let token = format!("{:032x}", rand::random::<u128>());
        sqlx::query(
            "INSERT INTO sessions(token_hash,member,expires)
             VALUES ($1,$2,now()+interval '13 days'+make_interval(secs => $3))",
        )
        .bind(Sha256::digest(&token).to_vec())
        .bind(member)
        .bind(SESSIONS.fetch_add(2, SeqCst) as f64)
        .execute(&self.pool)
        .await
        .unwrap();
        Actor::authenticate(&self.pool, &token).await.unwrap()
    }

    /// Set aside everything a finished world left, before the next one.
    pub async fn retire_all(&self) {
        sqlx::raw_sql(
            "UPDATE drive_jobs SET state='done';
             UPDATE drive_owed SET closed_at=0 WHERE closed_at IS NULL;
             INSERT INTO drive_halts(link_id,state,reason,at) SELECT id,'stopped','set aside',0
               FROM drive_links ON CONFLICT DO NOTHING;
             UPDATE drive_sessions SET retired=true;
             UPDATE drive_divergences SET closed_at=0 WHERE closed_at IS NULL;
             UPDATE drive_copies SET look_at=9000000000000000;
             UPDATE drive_notice_entries SET failed_at=0;",
        )
        .execute(&self.pool)
        .await
        .unwrap();
    }
}
