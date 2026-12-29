//! Real Postgres and MinIO, the fake Drive and a virtual clock. There is no
//! skip: without the services every test fails.
#![allow(dead_code)]

pub mod check;
mod conflict;
pub mod fake;
mod hold;
pub mod runner;
pub mod services;
mod story;

#[allow(unused_imports)]
pub use conflict::{copied, delivered, reaches_copy, user};
#[allow(unused_imports)]
pub use fake::{
    Effect, Failure, Fake, Fate, Kind, Lie, PinRequest, Side, State, Write, Writer, rfc3339,
};
#[allow(unused_imports)]
pub use hold::Hold;
#[allow(unused_imports)]
pub use services::{Base, Keys};

use aulora_drive_sync::{Engine, Ids, JobKind, LinkStatus, Outcome, Pick, Time};
use aulora_files::{Actor, Member, S3, Save};
use sqlx::AssertSqlSafe;
use std::{
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicI64, AtomicU64, Ordering::SeqCst},
    },
};

pub const START: i64 = 1_800_000_000_000;
pub const MINUTE: i64 = 60_000;
pub const DAY: i64 = 24 * 60 * MINUTE;
pub const GRANT: &str = "grant-mira";
pub const SHARED: &str = "syn-sd-01";
/// Small enough that the synthetic files take several chunks.
pub const CHUNK: u64 = 16;

pub struct Clock(pub AtomicI64, AtomicU64);

impl Clock {
    pub fn at(now: i64) -> Arc<Self> {
        Arc::new(Self(AtomicI64::new(now), AtomicU64::new(0)))
    }

    pub fn now(&self) -> i64 {
        self.0.load(SeqCst)
    }

    pub fn advance(&self, ms: i64) {
        self.0.fetch_add(ms, SeqCst);
    }

    /// Hold virtual waits still while the fake does real work, so that how
    /// long a database query takes never changes what happens. Held from now,
    /// until the guard is dropped, wherever that is.
    pub fn hold(self: &Arc<Self>) -> Held {
        self.1.fetch_add(1, SeqCst);
        Held(self.clone())
    }
}

pub struct Held(Arc<Clock>);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.1.fetch_sub(1, SeqCst);
    }
}

impl aulora_files::Clock for Clock {
    fn now_ms(&self) -> i64 {
        self.now()
    }
}

impl Time for Clock {
    fn sleep(&self, ms: i64) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            while self.1.load(SeqCst) > 0 {
                tokio::task::yield_now().await;
            }
            self.advance(ms);
            tokio::task::yield_now().await;
        })
    }
}

/// IDs and jitter from a seed, so that a run repeats.
pub struct Seeded {
    pub seed: u64,
    pub next: AtomicU64,
}

impl Ids for Seeded {
    fn next(&self) -> u128 {
        let n = self.next.fetch_add(1, SeqCst);
        let mixed =
            (self.seed ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        (u128::from(self.seed) << 64) | (u128::from(n) << 40) | u128::from(mixed >> 24)
    }
}

pub fn pdf(text: &str) -> Vec<u8> {
    format!("%PDF-1.7\n% {text}\n%%EOF\n").into_bytes()
}

/// A test for each drive type, named after its case.
#[macro_export]
macro_rules! both {
    ($name:ident, |$shared:ident| $body:block) => {
        mod $name {
            use super::*;
            async fn case($shared: bool) $body
            #[tokio::test]
            async fn my_drive() {
                case(false).await;
            }
            #[tokio::test]
            async fn shared_drive() {
                case(true).await;
            }
        }
    };
}

/// One link from a picked Drive file to an Aulora file.
pub struct World {
    pub base: Base,
    pub fake: Arc<Fake>,
    pub clock: Arc<Clock>,
    pub engine: Engine<Fake, S3>,
    pub mira: Actor,
    pub shared: bool,
    pub shape: Shape,
    pub drive_file: String,
    pub file: String,
    pub link: String,
    pub grant: String,
    saves: AtomicU64,
    /// Engines this world has had.
    pub starts: Arc<AtomicU64>,
}

/// How a world is made.
#[derive(Clone, Copy)]
pub struct Shape {
    pub shared: bool,
    pub chunk: u64,
    pub seed: u64,
    /// A planted bug, to show that the simulation catches it.
    pub bug: Option<aulora_drive_sync::Planted>,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            shared: false,
            chunk: CHUNK,
            seed: 1,
            bug: None,
        }
    }
}

impl World {
    pub async fn new(shared: bool) -> Self {
        let shape = Shape {
            shared,
            ..Shape::default()
        };
        Self::shaped(Base::new().await, shape).await
    }

    /// A new file in Drive, linked, on a database that may hold earlier ones.
    pub async fn shaped(base: Base, shape: Shape) -> Self {
        Self::prepared(base, shape, |_| {}).await
    }

    pub async fn prepared(base: Base, shape: Shape, prepare: impl FnOnce(&Fake)) -> Self {
        let clock = Clock::at(START);
        let fake = Arc::new(Fake::new(clock.clone()));
        fake.audit_with(base.pool.clone());
        // Worlds on one database have a seed each.
        fake.state().drive = shape.seed;
        let drive_file = format!(
            "syn-{}-file-{}",
            if shape.shared { "sd" } else { "md" },
            shape.seed
        );
        let drive = shape.shared.then_some(SHARED);
        fake.create(&drive_file, drive, GRANT, &pdf("synthetic-P"));
        prepare(&fake);
        let engine = base.engine_at(&fake, &clock, shape, 0).await;
        let mira = base.actor("mira").await;
        let grant = engine.add_grant(&mira, GRANT).await.unwrap();
        let file = format!("{:032x}", (u128::from(shape.seed) << 8) | 0xf1);
        let access = ["mira", "theo"].map(|m| Member {
            member: m.into(),
            editor: true,
        });
        let pick = Pick {
            grant: grant.clone(),
            drive_file: drive_file.clone(),
            file: file.clone(),
            access: access.to_vec(),
        };
        let link = engine.pick(&mira, pick).await.unwrap();
        Self {
            base,
            fake,
            clock,
            engine,
            mira,
            shared: shape.shared,
            shape,
            drive_file,
            file,
            link,
            grant,
            saves: AtomicU64::new(0),
            starts: Arc::new(AtomicU64::new(1)),
        }
    }

    /// A second link of the same grant, so on the same Changes log.
    pub async fn sibling(&self) -> World {
        let start = self.starts.fetch_add(1, SeqCst);
        let drive_file = format!("{}-twin-{start}", self.drive_file);
        let drive = self.shared.then_some(SHARED);
        self.fake
            .create(&drive_file, drive, GRANT, &pdf("synthetic-twin"));
        let engine = self.base.engine(self, self.shape).await;
        let file = format!(
            "{:032x}",
            (u128::from(self.shape.seed) << 32) | u128::from(start)
        );
        let access = ["mira", "theo"].map(|m| Member {
            member: m.into(),
            editor: true,
        });
        let pick = Pick {
            grant: self.grant.clone(),
            drive_file: drive_file.clone(),
            file: file.clone(),
            access: access.to_vec(),
        };
        let link = engine.pick(&self.mira, pick).await.unwrap();
        World {
            base: self.base.clone(),
            fake: self.fake.clone(),
            clock: self.clock.clone(),
            engine,
            mira: self.mira.clone(),
            shared: self.shared,
            shape: self.shape,
            drive_file,
            file,
            link,
            grant: self.grant.clone(),
            saves: AtomicU64::new(0),
            starts: self.starts.clone(),
        }
    }

    /// Another link of the same history, as its world.
    pub fn beside(&self, link: String, drive_file: String) -> World {
        World {
            base: self.base.clone(),
            fake: self.fake.clone(),
            clock: self.clock.clone(),
            engine: self.base.engine_now(self),
            mira: self.mira.clone(),
            shared: false,
            shape: self.shape,
            drive_file,
            file: self.file.clone(),
            link,
            grant: self.grant.clone(),
            saves: AtomicU64::new(1 << 32),
            starts: self.starts.clone(),
        }
    }

    /// One chunk holds the whole of a synthetic file.
    pub async fn single(shared: bool) -> Self {
        let shape = Shape {
            shared,
            chunk: 4096,
            ..Shape::default()
        };
        Self::shaped(Base::new().await, shape).await
    }

    /// Run until the engine reaches `point` for the `nth` time (from 0), drop
    /// it there as a dead process, and start another. False if never reached.
    pub async fn die_at(&mut self, point: &'static str, nth: usize) -> bool {
        let seen = AtomicU64::new(0);
        self.die_when(move |here| here == point && seen.fetch_add(1, SeqCst) == nth as u64)
            .await
    }

    /// Die at the `index`-th probe point of any name.
    pub async fn die_at_index(&mut self, index: u64) -> bool {
        let seen = AtomicU64::new(0);
        self.die_when(move |_| seen.fetch_add(1, SeqCst) == index)
            .await
    }

    pub async fn die_when(
        &mut self,
        stop: impl Fn(&'static str) -> bool + Send + Sync + 'static,
    ) -> bool {
        let died = Arc::new(tokio::sync::Notify::new());
        let at = died.clone();
        let probe: aulora_files::Probe = Arc::new(move |here| {
            let stop = stop(here);
            let at = at.clone();
            Box::pin(async move {
                if stop {
                    at.notify_one();
                    std::future::pending::<()>().await;
                }
            })
        });
        let dying = self.base.named("dying").await;
        let engine = dying.engine(self, self.shape).await;
        self.engine = engine.with_probe(probe);
        // Death comes first: a chunk's head reads would otherwise go on beside
        // the point.
        let reached = tokio::select! {
            biased;
            () = died.notified() => true,
            _ = self.run() => false,
        };
        self.restart().await;
        dying.die(&self.base, "dying").await;
        self.forget().await;
        reached
    }

    /// What a dead process was told and never wrote down is lost with it: only
    /// what the ledger has can be asked of Aulora.
    pub async fn forget(&self) {
        // Another history on this database may have used the same IDs.
        let files: Vec<String> = self.fake.state().files.keys().cloned().collect();
        let written: Vec<String> = sqlx::query_scalar(
            "SELECT r.revision_id FROM drive_revisions r JOIN drive_links l ON l.id=r.link_id
             WHERE l.drive_file_id=ANY($1)",
        )
        .bind(files)
        .fetch_all(&self.base.pool)
        .await
        .unwrap();
        let mut state = self.fake.state();
        state.disclosed.retain(|r| written.contains(r));
    }

    /// The names of the probe points a run passes.
    pub async fn points(&mut self) -> Vec<&'static str> {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let into = seen.clone();
        let probe: aulora_files::Probe = Arc::new(move |here| {
            into.lock().unwrap().push(here);
            Box::pin(async {})
        });
        let engine = self.base.engine(self, self.shape).await;
        self.engine = engine.with_probe(probe);
        self.run().await;
        self.restart().await;
        seen.lock().unwrap().clone()
    }

    /// Take up the fake a dead process left in a file.
    pub async fn reload(&mut self, path: &std::path::Path) {
        self.fake = Arc::new(Fake::load(self.clock.clone(), path.to_path_buf()));
        self.fake.audit_with(self.base.pool.clone());
        self.restart().await;
    }

    pub async fn restart(&mut self) {
        self.engine = self.base.engine(self, self.shape).await;
    }

    /// Run `hook` once, on the first call of `kind` on the given side.
    pub fn when(&self, kind: Kind, side: Side, hook: impl FnOnce(&Fake) + Send + 'static) {
        let hook = std::sync::Mutex::new(Some(hook));
        self.fake.set_hook(move |fake, k, s| {
            if (k, s) == (kind, side)
                && let Some(hook) = hook.lock().unwrap().take()
            {
                hook(fake);
            }
        });
    }

    /// Edit the Drive file as another user when `kind` is next called.
    pub fn edit_when(&self, kind: Kind, side: Side, text: &str) {
        let (file, bytes) = (self.drive_file.clone(), pdf(text));
        self.when(kind, side, move |fake| {
            fake.edit(&file, &bytes);
        });
    }

    /// Run past the watch, so that retirement is due.
    pub async fn after_the_watch(&self) {
        self.clock.advance(8 * DAY);
        self.sync().await;
    }

    /// Save `text` and run the push.
    pub async fn push(&self, text: &str) -> i64 {
        let revision = self.save(&pdf(text)).await;
        self.run().await;
        revision
    }

    /// A save in Aulora off the head an editor sees. Returns the revision.
    pub async fn save(&self, bytes: &[u8]) -> i64 {
        let head = self.base.files.head(&self.mira, &self.file).await.unwrap();
        self.save_off(head.id, bytes).await
    }

    pub async fn save_off(&self, base: i64, bytes: &[u8]) -> i64 {
        let save = Save {
            file: self.file.clone(),
            save: format!("s{}", self.saves.fetch_add(1, SeqCst)),
            epoch: self.mira.epoch,
            base,
        };
        let files = &self.base.files;
        let revision = files.save(&self.mira, save, bytes).await.unwrap().revision;
        runner::tell(|| format!("  Aulora has {revision}, saved over {base}"));
        revision
    }

    /// Run queued jobs, waiting on the virtual clock for those due within
    /// twenty minutes, until none is left.
    pub async fn run(&self) -> Vec<(JobKind, Outcome)> {
        let mut ran = Vec::new();
        for _ in 0..400 {
            self.engine.schedule().await.unwrap();
            if let Some(step) = self.engine.run_next("worker-a").await.unwrap() {
                runner::tell(|| format!("  job {step:?} at {}", self.clock.now()));
                ran.push(step);
                continue;
            }
            match self.engine.next_due().await.unwrap() {
                Some(at) if at <= self.clock.now() + 20 * MINUTE => {
                    self.clock.0.fetch_max(at, SeqCst);
                }
                _ => return ran,
            }
        }
        if std::env::var_os("SIM_SEED").is_some() {
            check::dump(self).await;
        }
        panic!("the jobs never settled: {ran:?}");
    }

    /// Discover what changed in Drive, then run.
    pub async fn sync(&self) -> Vec<(JobKind, Outcome)> {
        self.engine.poll().await.unwrap();
        self.run().await
    }

    pub async fn status(&self) -> LinkStatus {
        self.engine.status(&self.mira, &self.link).await.unwrap()
    }

    pub async fn head_bytes(&self) -> Vec<u8> {
        let head = self.base.files.head(&self.mira, &self.file).await.unwrap();
        self.bytes(head.id).await
    }

    pub async fn bytes(&self, revision: i64) -> Vec<u8> {
        let mut stream = self
            .base
            .files
            .bytes(&self.mira, &self.file, revision)
            .await
            .unwrap();
        let mut bytes = Vec::new();
        while let Some(chunk) = stream.next().await.unwrap() {
            bytes.extend_from_slice(chunk);
        }
        bytes
    }

    pub async fn count(&self, query: &str) -> i64 {
        sqlx::query_scalar(AssertSqlSafe(query))
            .bind(&self.link)
            .fetch_one(&self.base.pool)
            .await
            .unwrap()
    }

    pub async fn texts(&self, query: &str) -> Vec<String> {
        sqlx::query_scalar(AssertSqlSafe(query))
            .bind(&self.link)
            .fetch_all(&self.base.pool)
            .await
            .unwrap()
    }

    pub async fn session_states(&self) -> Vec<String> {
        self.texts("SELECT state FROM drive_sessions WHERE link_id=$1 ORDER BY created_at,id")
            .await
    }

    pub async fn gaps(&self) -> Vec<String> {
        self.texts("SELECT reason || ' ' || detail FROM drive_gaps WHERE link_id=$1 ORDER BY id")
            .await
    }

    pub async fn owed(&self) -> Vec<String> {
        self.texts("SELECT kind FROM drive_owed WHERE link_id=$1 AND closed_at IS NULL ORDER BY id")
            .await
    }

    pub async fn check(&self) {
        if let Err(broken) = check::invariants(self).await {
            panic!("invariant broken: {broken}");
        }
    }
}
