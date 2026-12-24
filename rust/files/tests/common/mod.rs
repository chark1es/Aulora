//! Real Postgres and MinIO, one database and bucket per test. There is no skip:
//! without the services every test fails.
#![allow(dead_code)]

use aulora_files::{
    Actor, Choice, Clock, Command, Create, Error, Files, Format, KeyProvider, Member, ObjectStore,
    Policy, Probe, Receipt, Resolve, S3, Save, StoreError,
};
use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, postgres::PgConnectOptions};
use std::{
    io::Write,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering::SeqCst},
    },
    time::Duration,
};
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

pub const DAY: i64 = 24 * 60 * 60 * 1000;
pub const BACKUP_DAYS: i64 = 7;

pub fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} must be set: see rust/files/README.md"))
}

pub struct Manual(pub AtomicI64);

impl Manual {
    pub fn advance(&self, ms: i64) {
        self.0.fetch_add(ms, SeqCst);
    }
}

impl Clock for Manual {
    fn now_ms(&self) -> i64 {
        self.0.load(SeqCst)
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
}

/// MinIO with faults in front of it.
pub struct Faults {
    pub inner: S3,
    pub puts: AtomicUsize,
    pub fail_put: AtomicBool,
    pub fail_delete: AtomicBool,
    pub corrupt_get: AtomicBool,
    /// The next upload reports failure and lands only when `land` is called.
    pub delay_put: AtomicBool,
    delayed: Mutex<Option<(String, Vec<u8>)>>,
}

impl Faults {
    pub fn new(inner: S3) -> Self {
        Self {
            inner,
            puts: AtomicUsize::new(0),
            fail_put: AtomicBool::new(false),
            fail_delete: AtomicBool::new(false),
            corrupt_get: AtomicBool::new(false),
            delay_put: AtomicBool::new(false),
            delayed: Mutex::new(None),
        }
    }

    pub async fn land(&self) {
        let (key, bytes) = self.delayed.lock().unwrap().take().expect("a delayed put");
        self.inner.put(&key, bytes).await.unwrap();
    }
}

fn injected() -> StoreError {
    StoreError::Failed("injected".into())
}

impl ObjectStore for Faults {
    async fn put(&self, key: &str, bytes: Vec<u8>) -> Result<(), StoreError> {
        if self.fail_put.swap(false, SeqCst) {
            return Err(injected());
        }
        if self.delay_put.swap(false, SeqCst) {
            *self.delayed.lock().unwrap() = Some((key.into(), bytes));
            return Err(injected());
        }
        self.puts.fetch_add(1, SeqCst);
        self.inner.put(key, bytes).await
    }

    async fn get(&self, key: &str, max: usize) -> Result<Option<Vec<u8>>, StoreError> {
        let mut found = self.inner.get(key, max).await?;
        if self.corrupt_get.swap(false, SeqCst)
            && let Some(last) = found.as_mut().and_then(|b| b.last_mut())
        {
            *last ^= 1;
        }
        Ok(found)
    }

    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        if self.fail_delete.swap(false, SeqCst) {
            return Err(injected());
        }
        self.inner.delete(key).await
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        self.inner.list(prefix).await
    }
}

/// Stop a command at a named point until released, the first time only.
pub struct Pause {
    point: &'static str,
    armed: AtomicBool,
    reached: Semaphore,
    released: Semaphore,
}

impl Pause {
    pub fn at(point: &'static str) -> Arc<Self> {
        Arc::new(Self {
            point,
            armed: AtomicBool::new(true),
            reached: Semaphore::new(0),
            released: Semaphore::new(0),
        })
    }

    pub fn probe(self: &Arc<Self>) -> Probe {
        let pause = self.clone();
        Arc::new(move |point| {
            let pause = pause.clone();
            Box::pin(async move {
                if point == pause.point && pause.armed.swap(false, SeqCst) {
                    pause.reached.add_permits(1);
                    pause.released.acquire().await.unwrap().forget();
                }
            })
        })
    }

    pub async fn reached(&self) {
        within(self.reached.acquire()).await.unwrap().forget();
    }

    pub fn release(&self) {
        self.released.add_permits(1);
    }
}

/// A hang is a failure, not a stuck job.
pub async fn within<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(30), work)
        .await
        .expect("timed out")
}

pub struct Env {
    pub admin: PgPool,
    pub pool: PgPool,
    pub database: String,
    pub bucket: String,
    pub store: Arc<Faults>,
    pub keys: Arc<Keys>,
    pub clock: Arc<Manual>,
    pub files: Files<Faults>,
}

pub fn policy() -> Policy {
    Policy::new(
        Some(Duration::from_millis(30 * DAY as u64)),
        Duration::from_millis((BACKUP_DAYS * DAY) as u64),
    )
    .unwrap()
}

pub fn options(database: &str) -> PgConnectOptions {
    var("AULORA_FILES_DATABASE_URL")
        .parse::<PgConnectOptions>()
        .unwrap()
        .database(database)
        .application_name(database)
}

fn s3_bucket(name: &str) -> (Bucket, Credentials) {
    let endpoint = var("AULORA_FILES_S3_ENDPOINT").parse().unwrap();
    let bucket = Bucket::new(endpoint, UrlStyle::Path, name.to_owned(), "us-east-1").unwrap();
    let credentials =
        Credentials::new(var("AULORA_FILES_S3_KEY_ID"), var("AULORA_FILES_S3_SECRET"));
    (bucket, credentials)
}

pub fn s3(bucket: &str) -> S3 {
    S3::new(
        &var("AULORA_FILES_S3_ENDPOINT"),
        bucket,
        "us-east-1",
        &var("AULORA_FILES_S3_KEY_ID"),
        &var("AULORA_FILES_S3_SECRET"),
    )
    .unwrap()
}

pub async fn new_bucket() -> String {
    let name = format!("t{:032x}", rand::random::<u128>());
    let (bucket, credentials) = s3_bucket(&name);
    let url = bucket
        .create_bucket(&credentials)
        .sign(Duration::from_secs(60));
    let made = reqwest::Client::new().put(url).send().await.unwrap();
    assert!(made.status().is_success(), "bucket: {}", made.status());
    name
}

const SEED: &str = "
    INSERT INTO workspaces VALUES ('w'), ('elsewhere');
    INSERT INTO members(name,workspace) VALUES
        ('mira','w'), ('theo','w'), ('vera','w'), ('observer','w'), ('outsider','elsewhere');";

impl Env {
    pub async fn new() -> Self {
        Self::with(policy()).await
    }

    pub async fn with(policy: Policy) -> Self {
        let admin = PgPool::connect(&var("AULORA_FILES_DATABASE_URL"))
            .await
            .unwrap();
        let database = format!("t{:032x}", rand::random::<u128>());
        // Only locally generated hexadecimal names are interpolated.
        sqlx::query(&format!("CREATE DATABASE {database}"))
            .execute(&admin)
            .await
            .unwrap();
        let pool = PgPool::connect_with(options(&database)).await.unwrap();
        aulora_files::migrate(&pool).await.unwrap();
        sqlx::raw_sql(SEED).execute(&pool).await.unwrap();
        let bucket = new_bucket().await;
        let store = Arc::new(Faults::new(s3(&bucket)));
        let keys = Arc::new(Keys(rand::random()));
        let clock = Arc::new(Manual(AtomicI64::new(1_800_000_000_000)));
        let files = Files::open(
            pool.clone(),
            store.clone(),
            keys.clone(),
            clock.clone(),
            policy,
        )
        .await
        .unwrap();
        Self {
            admin,
            pool,
            database,
            bucket,
            store,
            keys,
            clock,
            files,
        }
    }

    /// Open the database again after its sessions were ended.
    pub async fn reconnect(&mut self) {
        self.pool = PgPool::connect_with(options(&self.database)).await.unwrap();
        self.files = Files::open(
            self.pool.clone(),
            self.store.clone(),
            self.keys.clone(),
            self.clock.clone(),
            policy(),
        )
        .await
        .unwrap();
    }

    pub async fn actor(&self, member: &str) -> Actor {
        actor(&self.pool, member).await
    }

    pub async fn count(&self, query: &str) -> i64 {
        sqlx::query_scalar(query)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    /// Every key MinIO holds.
    pub async fn stored(&self) -> Vec<String> {
        self.store.list("o/").await.unwrap()
    }

    /// Wait until some backend of this test is blocked on a lock.
    pub async fn blocked(&self) {
        within(async {
            loop {
                let waiting: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM pg_stat_activity
                     WHERE application_name=$1 AND wait_event_type='Lock'",
                )
                .bind(&self.database)
                .fetch_one(&self.admin)
                .await
                .unwrap();
                if waiting > 0 {
                    return;
                }
                tokio::task::yield_now().await;
            }
        })
        .await;
    }

    /// No claimed or deleted key is referenced, and every reference's object
    /// is live and present.
    pub async fn consistent(&self) {
        let dangling = self
            .count(
                "SELECT count(*) FROM object_refs r JOIN objects o ON o.key=r.object_key
                 WHERE o.state<>'live'",
            )
            .await;
        assert_eq!(
            dangling, 0,
            "a reference names an unpublished or claimed key"
        );
        let referenced: Vec<String> = sqlx::query_scalar("SELECT object_key FROM object_refs")
            .fetch_all(&self.pool)
            .await
            .unwrap();
        let stored = self.stored().await;
        for key in referenced {
            assert!(stored.contains(&key), "a referenced object is missing");
        }
    }

    pub async fn drop_database(self) {
        self.pool.close().await;
        sqlx::query(&format!("DROP DATABASE {} WITH (FORCE)", self.database))
            .execute(&self.admin)
            .await
            .unwrap();
    }
}

/// A fresh server session for `member`.
pub async fn session(pool: &PgPool, member: &str) -> String {
    let token = format!("{:032x}", rand::random::<u128>());
    sqlx::query("INSERT INTO sessions(token_hash,member) VALUES ($1,$2)")
        .bind(Sha256::digest(&token).to_vec())
        .bind(member)
        .execute(pool)
        .await
        .unwrap();
    token
}

pub async fn actor(pool: &PgPool, member: &str) -> Actor {
    Actor::authenticate(pool, &session(pool, member).await)
        .await
        .unwrap()
}

pub fn pdf(text: &str) -> Vec<u8> {
    format!("%PDF-1.7\n% {text}\n%%EOF\n").into_bytes()
}

pub fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, bytes) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// A synthetic package with just enough for the type check.
pub fn office(kind: &str, main: &str, text: &str) -> Vec<u8> {
    let types = format!(
        "<Types><Override PartName=\"/{main}\" ContentType=\
         \"application/vnd.openxmlformats-officedocument.{kind}.main+xml\"/></Types>"
    );
    zip(&[
        ("[Content_Types].xml", types.as_bytes()),
        (main, text.as_bytes()),
    ])
}

pub fn member(name: &str, editor: bool) -> Member {
    Member {
        member: name.into(),
        editor,
    }
}

/// mira and theo edit, vera reads.
pub fn shared() -> Vec<Member> {
    vec![
        member("mira", true),
        member("theo", true),
        member("vera", false),
    ]
}

pub fn new_file(actor: &Actor, file: &str) -> Create {
    Create {
        file: file.into(),
        save: format!("create-{file}"),
        epoch: actor.epoch,
        name: "Synthetic.pdf".into(),
        format: Format::Pdf,
        access: shared(),
    }
}

pub fn over(actor: &Actor, file: &str, save: &str, base: i64) -> Save {
    Save {
        file: file.into(),
        save: save.into(),
        epoch: actor.epoch,
        base,
    }
}

pub fn resolution(
    actor: &Actor,
    file: &str,
    save: &str,
    (conflict, head, tip): (i64, i64, i64),
    choice: Choice,
) -> Resolve {
    Resolve {
        file: file.into(),
        save: save.into(),
        epoch: actor.epoch,
        conflict,
        head,
        tip,
        choice,
    }
}

pub async fn create(files: &Files<Faults>, actor: &Actor, file: &str) -> i64 {
    files
        .create(actor, new_file(actor, file), &pdf(file))
        .await
        .unwrap()
        .revision
}

pub async fn save(
    files: &Files<Faults>,
    actor: &Actor,
    file: &str,
    base: i64,
    id: &str,
) -> Receipt {
    files
        .save(actor, over(actor, file, id, base), &pdf(id))
        .await
        .unwrap()
}

pub async fn bytes(files: &Files<Faults>, actor: &Actor, file: &str, revision: i64) -> Vec<u8> {
    let mut stream = files.bytes(actor, file, revision).await.unwrap();
    let mut all = Vec::new();
    while let Some(chunk) = stream.next().await.unwrap() {
        all.extend_from_slice(chunk);
    }
    all
}

/// Stage and upload without publishing.
pub async fn staged(
    files: &Files<Faults>,
    actor: &Actor,
    command: &Command,
    content: &[u8],
) -> aulora_files::Staged {
    let staged = files.stage(actor, command, content).await.unwrap();
    files.upload(&staged, content).await.unwrap();
    staged
}

pub fn denied<T>(result: Result<T, Error>) {
    match result {
        Err(Error::Denied) => {}
        Err(other) => panic!("expected denial, got {other}"),
        Ok(_) => panic!("expected denial"),
    }
}
