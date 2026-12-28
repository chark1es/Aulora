//! Real Postgres and MinIO, one database and bucket per test. There is no skip:
//! without the services every test fails.
#![allow(dead_code)]

mod faults;
mod pad;
mod pause;
pub mod proxy;

pub use faults::Faults;
#[allow(unused_imports)]
pub use pause::Pause;

use aulora_files::{
    Actor, Choice, Clock, Command, Create, Error, Files, Format, KeyProvider, Member, ObjectStore,
    Policy, Receipt, Resolve, S3, Save,
};
use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle};
use sha2::{Digest, Sha256};
use sqlx::{AssertSqlSafe, PgPool, postgres::PgConnectOptions};
use std::{
    io::Write,
    sync::{
        Arc,
        atomic::{AtomicI64, AtomicUsize, Ordering::SeqCst},
    },
    time::Duration,
};
use zeroize::Zeroizing;

// File IDs are 32 hex digits. `COPY` sorts before `F`.
pub const F: &str = "f0000000000000000000000000000000";
pub const G: &str = "e0000000000000000000000000000000";
pub const MISSING: &str = "d0000000000000000000000000000000";
pub const COPY: &str = "c0000000000000000000000000000000";
pub const TAKEN: &str = "b0000000000000000000000000000000";
pub const FREE: &str = "a0000000000000000000000000000000";

/// `assert!(matches!(..))` that says what it got.
#[macro_export]
macro_rules! assert_is {
    ($value:expr, $pattern:pat $(,)?) => {
        match &$value {
            $pattern => {}
            other => panic!("expected {}, got {other:?}", stringify!($pattern)),
        }
    };
}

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

    fn digest_key(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new([7; 32])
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
        sqlx::query(AssertSqlSafe(format!("CREATE DATABASE {database}")))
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
        sqlx::query_scalar(AssertSqlSafe(query))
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
                "SELECT count(*) FROM file_object_refs r JOIN file_objects o ON o.key=r.object_key
                 WHERE o.state<>'live'",
            )
            .await;
        assert_eq!(
            dangling, 0,
            "a reference names an unpublished or claimed key"
        );
        let referenced: Vec<String> = sqlx::query_scalar(
            "SELECT r.object_key FROM file_object_refs r JOIN file_revisions v ON v.id=r.revision_id
             WHERE v.save_id<>'pad'",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap();
        let stored = self.stored().await;
        for key in referenced {
            assert!(stored.contains(&key), "a referenced object is missing");
        }
    }

    pub async fn drop_database(self) {
        within(self.pool.close()).await;
        sqlx::query(AssertSqlSafe(format!(
            "DROP DATABASE {} WITH (FORCE)",
            self.database
        )))
        .execute(&self.admin)
        .await
        .unwrap();
    }
}

/// A fresh server session for `member`.
pub async fn session(pool: &PgPool, member: &str) -> String {
    // Each session gets its own expiry, so that a command carrying another
    // session's epoch fails every time rather than now and then.
    static SESSIONS: AtomicUsize = AtomicUsize::new(0);
    let token = format!("{:032x}", rand::random::<u128>());
    sqlx::query(
        "INSERT INTO sessions(token_hash,member,expires)
         VALUES ($1,$2,now()+interval '13 days'+make_interval(secs => $3))",
    )
    .bind(Sha256::digest(&token).to_vec())
    .bind(member)
    .bind((SESSIONS.fetch_add(2, SeqCst)) as f64)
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

/// A synthetic object name of our own shape.
pub fn object_name(number: u128) -> String {
    format!("o/{number:032x}")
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

pub const OFFICE_DOCUMENT: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";

/// Package relationships with one `officeDocument` pointing at `target`.
pub fn rels(target: &str) -> String {
    format!(
        "<Relationships><Relationship Id=\"rId1\" Type=\"{OFFICE_DOCUMENT}\" \
         Target=\"{target}\"/></Relationships>"
    )
}

/// A synthetic package with just enough for the type check.
pub fn office(kind: &str, main: &str, text: &str) -> Vec<u8> {
    let types = format!(
        "<Types><Override PartName=\"/{main}\" ContentType=\
         \"application/vnd.openxmlformats-officedocument.{kind}.main+xml\"/></Types>"
    );
    zip(&[
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", rels(main).as_bytes()),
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

/// An open conflict and the two tips an editor compared.
#[derive(Clone, Copy)]
pub struct At {
    pub conflict: i64,
    pub head: i64,
    pub tip: i64,
}

pub fn resolution(actor: &Actor, file: &str, save: &str, at: At, choice: Choice) -> Resolve {
    Resolve {
        file: file.into(),
        save: save.into(),
        epoch: actor.epoch,
        conflict: at.conflict,
        head: at.head,
        tip: at.tip,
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
    files.upload(actor, &staged, content).await.unwrap();
    staged
}

pub fn denied<T>(result: Result<T, Error>) {
    match result {
        Err(Error::Denied) => {}
        Err(other) => panic!("expected denial, got {other}"),
        Ok(_) => panic!("expected denial"),
    }
}
