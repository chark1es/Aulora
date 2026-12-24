//! A database and a bucket of one's own.

use super::{Clock, Fake, Seeded, Shape};
use aulora_files::{Actor, Files, KeyProvider, Policy, S3};
use aulora_sync::{Engine, Setup};
use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, postgres::PgConnectOptions, postgres::PgPoolOptions};
use std::{
    sync::{Arc, atomic::AtomicU64, atomic::Ordering::SeqCst},
    time::Duration,
};
use zeroize::Zeroizing;

pub fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} must be set: see rust/files/README.md"))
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
}

#[derive(Clone)]
pub struct Base {
    pub pool: PgPool,
    pub files: Files<S3>,
    pub database: String,
    pub bucket: String,
    pub keys: Arc<Keys>,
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

async fn pool(database: &str) -> PgPool {
    PgPoolOptions::new()
        .max_connections(6)
        .connect_with(options(database))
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

impl Base {
    pub async fn new() -> Self {
        let admin = PgPool::connect(&var("AULORA_FILES_DATABASE_URL"))
            .await
            .unwrap();
        let database = format!("s{:032x}", rand::random::<u128>());
        // Only locally generated hexadecimal names are interpolated.
        sqlx::query(&format!("CREATE DATABASE {database}"))
            .execute(&admin)
            .await
            .unwrap();
        admin.close().await;
        let made = pool(&database).await;
        aulora_sync::migrate(&made).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO workspaces VALUES ('w');
             INSERT INTO members(name,workspace) VALUES ('mira','w'), ('theo','w'), ('vera','w');",
        )
        .execute(&made)
        .await
        .unwrap();
        made.close().await;
        let keys = Arc::new(Keys(rand::random()));
        Self::open(database, new_bucket().await, keys).await
    }

    /// Open a database and bucket that exist, as a restarted process does.
    pub async fn open(database: String, bucket: String, keys: Arc<Keys>) -> Self {
        let pool = pool(&database).await;
        let policy = Policy::new(None, Duration::from_secs(7 * 24 * 60 * 60)).unwrap();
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
        }
    }

    /// Another engine of the world, after those it has had.
    pub async fn engine(&self, world: &super::World, shape: Shape) -> Engine<Fake, S3> {
        let start = world.starts.fetch_add(1, SeqCst);
        self.engine_at(&world.fake, &world.clock, shape, start)
            .await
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
            chunk: shape.chunk,
        });
        match shape.bug {
            Some(bug) => engine.with_planted(bug),
            None => engine,
        }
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
             UPDATE drive_links SET status='stopped', reason=coalesce(reason,'set aside');
             UPDATE drive_sessions SET retired=true;",
        )
        .execute(&self.pool)
        .await
        .unwrap();
    }
}
