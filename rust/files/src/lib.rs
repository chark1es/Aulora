//! The authoritative revision log for Office files and PDFs. See the README
//! for the schema, the lock order and the state machines.

mod apply;
mod auth;
mod collect;
mod commit;
mod crypto;
mod error;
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
mod store;
mod subscribe;
pub mod tx;
mod upload;

pub use aulora_documents::Format;
pub use auth::{Actor, Holder, revoke_grant};
pub use collect::{Collected, Swept};
pub use crypto::{Binding, KeyProvider, open, seal};
pub use error::Error;
pub use policy::{Clock, Policy, SystemClock};
pub use read::{Alert, ByteStream, Conflict, Revision};
pub use receipt::Receipt;
pub use restore::Restored;
pub use retention::{Expired, Hold, hold_in, lock_file, release_in};
pub use s3::S3;
pub use stage::{
    Capture, Choice, Command, Create, Fork, Import, Member, Resolve, Save, Side, Staged,
};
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

pub type Step<'a> = Pin<Box<dyn Future<Output = Result<(), Error>> + Send + 'a>>;

/// Rows of the caller's own that commit with a revision, or not at all.
pub trait Attach: Send + Sync {
    /// Lock rows that come after the file's head and before its objects in
    /// the lock order. Not called for a new file, whose rows nobody else sees.
    fn lock<'a>(&'a self, db: &'a mut sqlx::PgConnection) -> Step<'a>;
    /// Write, after the revision and its receipt. An error undoes both.
    fn record<'a>(&'a self, db: &'a mut sqlx::PgConnection, receipt: &'a Receipt) -> Step<'a>;
}

/// Apply the file tables on top of the server's schema, once.
pub async fn migrate(pool: &PgPool) -> Result<(), Error> {
    aulora_server::migrate(pool)
        .await
        .map_err(|e| Error::Migrate(e.to_string()))?;
    let mut tx = tx::read_committed(pool).await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('aulora-files-schema'))")
        .execute(&mut *tx)
        .await?;
    let applied = sqlx::query_scalar::<_, bool>("SELECT to_regclass('save_receipts') IS NOT NULL")
        .fetch_one(&mut *tx)
        .await?;
    if !applied {
        sqlx::raw_sql(include_str!("../migrations/0001_files.sql"))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub struct Files<S> {
    pool: PgPool,
    store: Arc<S>,
    keys: Arc<dyn KeyProvider>,
    clock: Arc<dyn Clock>,
    policy: Policy,
    probe: Option<Probe>,
    wake: watch::Receiver<()>,
}

impl<S> Clone for Files<S> {
    fn clone(&self) -> Self {
        Self {
            pool: self.pool.clone(),
            store: self.store.clone(),
            keys: self.keys.clone(),
            clock: self.clock.clone(),
            policy: self.policy,
            probe: self.probe.clone(),
            wake: self.wake.clone(),
        }
    }
}

impl<S: ObjectStore> Files<S> {
    /// The schema must already be migrated.
    pub async fn open(
        pool: PgPool,
        store: Arc<S>,
        keys: Arc<dyn KeyProvider>,
        clock: Arc<dyn Clock>,
        policy: Policy,
    ) -> Result<Self, Error> {
        let wake = listen(&pool).await?;
        Ok(Self {
            pool,
            store,
            keys,
            clock,
            policy,
            probe: None,
            wake,
        })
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
