//! The authoritative revision log for Office files and PDFs. See the README
//! for the schema, the lock order and the state machines.

mod apply;
mod auth;
mod collect;
mod commit;
mod crypto;
mod detect;
mod digest;
mod error;
mod format;
mod host;
mod log;
mod newfile;
mod payload;
mod policy;
mod read;
mod receipt;
mod resolve;
mod restore;
mod retention;
mod s3;
mod stage;
#[cfg(feature = "standalone")]
mod standalone;
mod store;
mod subscribe;
pub mod tx;
mod upload;

pub use auth::{Actor, Holder};
pub use collect::{Collected, Swept};
pub use crypto::{Binding, KeyProvider, open, seal};
pub use detect::detect;
pub use digest::Digests;
pub use error::Error;
pub use format::Format;
pub use host::{Access, Change, Host, NewFile};
pub use policy::{Clock, Policy, SystemClock};
pub use read::{Alert, ByteStream, Conflict, PartStream, Revision};
pub use receipt::Receipt;
pub use restore::{Loss, Restored, mark_restored};
pub use retention::{Expired, Hold, hold_in, lock_file, release_in};
pub use s3::{S3, why_failed};
pub use stage::{
    Capture, Choice, Command, Create, Fork, Import, Member, Resolve, Save, Side, Staged,
    fitting_name, settled,
};
#[cfg(feature = "standalone")]
pub use standalone::{Standalone, migrate, revoke_grant};
pub use store::{ObjectStore, StoreError};
pub use subscribe::{Event, EventKind, Subscription};

use sqlx::{PgPool, postgres::PgListener};
use std::{pin::Pin, sync::Arc};
use tokio::sync::watch;

/// The NOTIFY channel. It only wakes readers, who then read durable events.
const CHANNEL: &str = "aulora_files";

/// Called at named points so tests can pause or kill a command there.
pub type Probe =
    Arc<dyn Fn(&'static str) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

pub type Step<'a, T = ()> = Pin<Box<dyn Future<Output = Result<T, Error>> + Send + 'a>>;

/// Rows of the caller's own that commit with a revision, or not at all.
pub trait Attach: Send + Sync {
    /// Lock rows that come after the file's head and before its objects in
    /// the lock order. Not called for a new file, whose rows nobody else sees.
    fn lock<'a>(&'a self, db: &'a mut sqlx::PgConnection) -> Step<'a>;
    /// Write, after the revision and its receipt. An error undoes both.
    fn record<'a>(&'a self, db: &'a mut sqlx::PgConnection, receipt: &'a Receipt) -> Step<'a>;
}

/// The log's tables. A host that has migrations of its own applies this, and adds
/// what says who may use a file.
pub const SCHEMA: &str = include_str!("../migrations/0001_files.sql");

/// What films, sounds and other files need, on top of [`SCHEMA`].
pub const ANY_FILE: &str = include_str!("../migrations/0002_any_file.sql");

pub struct Files<S> {
    pool: PgPool,
    host: Arc<dyn Host>,
    store: Arc<S>,
    keys: Arc<dyn KeyProvider>,
    digests: Digests,
    clock: Arc<dyn Clock>,
    policy: Policy,
    probe: Option<Probe>,
    wake: watch::Receiver<()>,
}

impl<S> Clone for Files<S> {
    fn clone(&self) -> Self {
        Self {
            pool: self.pool.clone(),
            host: self.host.clone(),
            store: self.store.clone(),
            keys: self.keys.clone(),
            digests: self.digests.clone(),
            clock: self.clock.clone(),
            policy: self.policy,
            probe: self.probe.clone(),
            wake: self.wake.clone(),
        }
    }
}

impl<S: ObjectStore> Files<S> {
    /// The log on its own tables of members and grants, already migrated.
    #[cfg(feature = "standalone")]
    pub async fn open(
        pool: PgPool,
        store: Arc<S>,
        keys: Arc<dyn KeyProvider>,
        clock: Arc<dyn Clock>,
        policy: Policy,
    ) -> Result<Self, Error> {
        Self::hosted(pool, Arc::new(Standalone), store, keys, clock, policy).await
    }

    /// The log inside a server that says who may use a file. [`SCHEMA`] must have
    /// been applied.
    pub async fn hosted(
        pool: PgPool,
        host: Arc<dyn Host>,
        store: Arc<S>,
        keys: Arc<dyn KeyProvider>,
        clock: Arc<dyn Clock>,
        policy: Policy,
    ) -> Result<Self, Error> {
        let wake = listen(&pool).await?;
        Ok(Self {
            pool,
            host,
            store,
            digests: Digests::new(keys.digest_key()),
            keys,
            clock,
            policy,
            probe: None,
            wake,
        })
    }

    pub fn host(&self) -> &dyn Host {
        &*self.host
    }

    /// What a revision's digest is made with.
    pub fn digests(&self) -> &Digests {
        &self.digests
    }

    /// The largest file a save or an import may hold.
    pub fn max_bytes(&self) -> usize {
        self.policy.max_bytes
    }

    pub fn with_probe(mut self, probe: Probe) -> Self {
        self.probe = Some(probe);
        self
    }

    async fn probe(&self, point: &'static str) {
        if let Some(probe) = &self.probe {
            probe(point).await;
        }
    }
}

async fn listen(pool: &PgPool) -> Result<watch::Receiver<()>, Error> {
    let mut listener = PgListener::connect_with(pool).await?;
    listener.listen(CHANNEL).await?;
    let (notify, wake) = watch::channel(());
    tokio::spawn(async move {
        loop {
            tokio::select! {
                received = listener.recv() => {
                    match received {
                        // Holding on would keep `PgPool::close` waiting.
                        Err(sqlx::Error::PoolClosed) => break,
                        Err(_) => tokio::time::sleep(std::time::Duration::from_secs(1)).await,
                        Ok(_) => {}
                    }
                    notify.send_replace(());
                }
                () = notify.closed() => break,
            }
        }
    });
    Ok(wake)
}
